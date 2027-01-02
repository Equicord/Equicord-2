use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

pub(super) const MAX_SECONDS: u32 = 600;
pub(super) const SAMPLE_RATE: u32 = 16_000;

pub(super) struct Samples {
    rate: f64,
    data: Vec<i16>,
}

// Both paths read the first channel of a bounded, local stream. Probe one
// extra second so a truncated preview never becomes a full waveform.
pub(super) fn decoder(ffmpeg: &Path, opus: bool) -> std::process::Command {
    let mut command = std::process::Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.args(["-nostdin", "-xerror", "-v", "error", "-protocol_whitelist", "pipe"]);
    if opus {
        command.args([
            "-max_alloc",
            &super::voice::FILE_LIMIT.to_string(),
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-f",
            "ogg",
            "-c:a",
            "opus",
        ]);
    }
    command.args([
        "-i",
        "pipe:0",
        "-map",
        "0:a:0",
        "-t",
        &(MAX_SECONDS + 1).to_string(),
        "-af",
        "pan=mono|c0=c0",
        "-ac",
        "1",
        "-ar",
        &SAMPLE_RATE.to_string(),
        "-f",
        "s16le",
        "pipe:1",
    ]);
    command.stderr(std::process::Stdio::null());
    command
}

impl Samples {
    fn open(path: &Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        if path.extension()? == "wav"
            && file.metadata().ok()?.len() <= 16 << 20
            && let Some((rate, data)) = decode(&std::fs::read(path).ok()?)
        {
            return Some(Self { rate, data });
        }
        let output = decoder(&crate::utils::find_ffmpeg()?, false)
            .stdin(std::process::Stdio::from(file))
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Self::from_pcm(&output.stdout)
    }

    pub(super) fn from_pcm(bytes: &[u8]) -> Option<Self> {
        let (frames, tail) = bytes.as_chunks::<2>();
        if frames.is_empty() || !tail.is_empty() {
            return None;
        }
        let data = frames.iter().copied().map(i16::from_le_bytes).collect();
        Some(Self {
            rate: f64::from(SAMPLE_RATE),
            data,
        })
    }

    pub(super) fn at(&self, time: f64) -> Option<&[i16]> {
        let start = (time * self.rate) as usize;
        self.data.get(start..)?.get(..128)
    }

    pub(super) fn waveform(&self) -> Option<String> {
        let samples = self.data.len();
        let seconds = samples as f64 / self.rate;
        if samples == 0 || !(0.0..=f64::from(MAX_SECONDS)).contains(&seconds) {
            return None;
        }
        let count = ((seconds * 10.0) as usize).clamp(32.min(samples), 256);
        let mut bins = Vec::with_capacity(count);
        for index in 0..count {
            let window = &self.data[index * samples / count..(index + 1) * samples / count];
            let power: f64 = window.iter().map(|&sample| f64::from(sample).powi(2)).sum();
            let rms = (power / window.len() as f64).sqrt() / 32768.0;
            bins.push((rms * 255.0) as u8);
        }
        let peak = f64::from(*bins.iter().max()?);
        if peak > 0.0 {
            let easing = (100.0 * (peak / 255.0).powi(3)).min(1.0);
            let gain = 1.0 + (255.0 / peak - 1.0) * easing;
            for bin in &mut bins {
                *bin = (f64::from(*bin) * gain) as u8;
            }
        }
        Some(crate::api::local_net::base64_encode(&bins))
    }
}

pub(super) struct Opened {
    pub(super) os: super::os::Player,
    _mix: Option<Mix>,
    #[cfg(windows)]
    _preview: Option<super::voice::Preview>,
    pub(super) samples: Option<Samples>,
    pub(super) waveform: Option<String>,
}

impl Opened {
    pub(super) fn open(audio: &str, analyze: bool, waveform: bool) -> Result<Self, String> {
        let (path, mix) = match audio.strip_prefix("pcm:") {
            Some(spec) => {
                let mix = Mix::create(spec)?;
                (mix.0.clone(), Some(mix))
            }
            None => (super::fetch(audio)?, None),
        };
        let analyze = analyze || waveform;
        #[cfg(windows)]
        let (os, decoded) = super::os::Player::open(&path, analyze)?;
        #[cfg(not(windows))]
        let (os, decoded) = (super::os::Player::open(&path)?, None::<Vec<u8>>);
        let samples = if !analyze {
            None
        } else if let Some(wav) = decoded {
            decode(&wav).map(|(rate, data)| Samples { rate, data })
        } else {
            Samples::open(&path)
        };
        let waveform = samples.as_ref().filter(|_| waveform).and_then(Samples::waveform);
        Ok(Self {
            os,
            _mix: mix,
            #[cfg(windows)]
            _preview: None,
            samples,
            waveform,
        })
    }

    #[cfg(windows)]
    pub(super) fn preview(clip: super::voice::Preview) -> Result<Self, String> {
        let (waveform, samples) = clip.decode()?;
        let mut wav = wave_header(SAMPLE_RATE, samples.len() as u32);
        wav.extend_from_slice(&samples);
        drop(samples);
        let os = super::os::Player::from_wave(&wav)?;
        Ok(Self {
            os,
            _mix: None,
            _preview: Some(clip),
            samples: None,
            waveform: Some(waveform),
        })
    }
}

struct Mix(PathBuf);

impl Drop for Mix {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Mix {
    fn create(spec: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let wav = render(&serde_json::from_str(spec).map_err(|err| err.to_string())?)?;
        let folder = crate::home().join("cache/audio");
        std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
        let path = folder.join(format!(
            "mix-{}-{}.wav",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = std::fs::File::create_new(&path).map_err(|err| err.to_string())?;
        let mix = Self(path);
        file.write_all(&wav).map_err(|err| err.to_string())?;
        drop(file);
        Ok(mix)
    }
}

fn wave_header(hz: u32, size: u32) -> Vec<u8> {
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&hz.to_le_bytes());
    wav.extend_from_slice(&(hz * 2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav
}

fn render(spec: &Value) -> Result<Vec<u8>, String> {
    const RATE: f64 = 48000.0;
    let clips = spec["clips"]
        .as_array()
        .filter(|clips| (1..=512).contains(&clips.len()))
        .ok_or("expected 1 to 512 clips")?;
    let duration = spec["duration"]
        .as_f64()
        .filter(|d| (0.001..=60.0).contains(d))
        .ok_or("invalid mix duration")?;
    let rate = spec["rate"]
        .as_f64()
        .filter(|r| (0.25..=4.0).contains(r))
        .ok_or("invalid mix rate")?;
    let frames = (duration * RATE) as usize;
    let size = frames as u32 * 2;
    let hz = (RATE * rate).round() as u32;
    let mut wav = wave_header(hz, size);
    wav.resize(44 + size as usize, 0);

    let mut sources = HashMap::new();
    let mut remaining = 16_000_000usize;
    for clip in clips {
        let audio = clip["audio"].as_str().ok_or("missing clip source")?;
        let offset = clip["offset"]
            .as_f64()
            .filter(|n| *n >= 0.0)
            .ok_or("invalid clip offset")?;
        let pitch = clip["pitch"]
            .as_f64()
            .filter(|p| (0.0625..=16.0).contains(p))
            .ok_or("invalid clip pitch")?;
        let start = (offset * RATE) as usize;
        if start >= frames {
            continue;
        }
        if !sources.contains_key(audio) {
            if sources.len() >= 32 {
                return Err("too many PCM sources".into());
            }
            let mut bytes = Vec::new();
            std::fs::File::open(super::fetch(audio)?)
                .and_then(|file| file.take((1 << 20) + 1).read_to_end(&mut bytes))
                .map_err(|err| err.to_string())?;
            if bytes.len() > 1 << 20 {
                return Err("PCM source exceeds 1 MiB".into());
            }
            sources.insert(audio, decode(&bytes).ok_or("expected a PCM WAV clip")?);
        }
        let (sample_rate, samples) = &sources[audio];
        let step = pitch * sample_rate / RATE;
        let count = (frames - start).min((samples.len() as f64 / step) as usize);
        remaining = remaining.checked_sub(count).ok_or("too many overlapping samples")?;
        for (i, target) in wav[44 + start * 2..]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .take(count)
            .enumerate()
        {
            let sample = samples[(i as f64 * step) as usize];
            *target = sample.to_le_bytes();
        }
    }
    Ok(wav)
}

fn decode(bytes: &[u8]) -> Option<(f64, Vec<i16>)> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut chunks = bytes.get(12..u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize + 8)?;
    let mut format = None;
    while chunks.len() >= 8 {
        let len = u32::from_le_bytes(chunks[4..8].try_into().ok()?) as usize;
        let chunk = chunks.get(8..8 + len)?;
        match &chunks[..4] {
            b"fmt " if len >= 16 => format = Some(chunk),
            b"data" => {
                let fmt = format?;
                let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                let rate = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
                let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
                let float = fmt[..2] == [3, 0] && bits == 32;
                if !(float || fmt[..2] == [1, 0])
                    || !matches!(channels, 1 | 2)
                    || !(8000..=192000).contains(&rate)
                    || !matches!(bits, 8 | 16 | 24 | 32)
                {
                    return None;
                }
                let width = usize::from(bits / 8);
                let stride = width * usize::from(channels);
                if len == 0
                    || !len.is_multiple_of(stride)
                    || usize::from(u16::from_le_bytes([fmt[12], fmt[13]])) != stride
                {
                    return None;
                }
                let samples = chunk
                    .chunks_exact(stride)
                    .map(|frame| {
                        if float {
                            let sample = f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
                            (sample * 32768.0) as i16
                        } else if width == 1 {
                            (i16::from(frame[0]) - 128) << 8
                        } else {
                            i16::from_le_bytes([frame[width - 2], frame[width - 1]])
                        }
                    })
                    .collect();
                return Some((f64::from(rate), samples));
            }
            _ => {}
        }
        chunks = chunks.get(8 + len + len % 2..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CLIP: &[u8] = b"RIFF,\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\x80\xbb\0\0\x01\0\x08\0data\x08\0\0\0\x80\x81\x82\x83\x84\x85\x86\x87";

    #[test]
    fn later_clips_overwrite_their_slot_at_the_requested_pitch() {
        let bytes: String = CLIP.iter().map(|byte| format!("%{byte:02x}")).collect();
        let audio = format!("data:audio/wav,{bytes}");
        let wav = render(&json!({
            "duration": 0.001, "rate": 1.5,
            "clips": [
                {"audio": audio, "offset": 0, "pitch": 1},
                {"audio": audio, "offset": 2.0 / 48000.0, "pitch": 2}
            ]
        }))
        .unwrap();
        let (rate, samples) = decode(&wav).unwrap();
        assert_eq!(rate, 72000.0);
        assert_eq!(samples.len(), 48);
        assert_eq!(samples[..9], [0, 256, 0, 512, 1024, 1536, 1536, 1792, 0]);
    }

    #[cfg(windows)]
    #[test]
    fn voice_preview_decodes_once_to_the_same_samples_as_its_waveform() {
        use crate::plugin_api::audio_player::voice;
        let Some(mut signal) = voice::synthetic_recording() else {
            return;
        };
        let _home = crate::api::settings_model::tests::Home::new("voice-preview-samples");
        let clip = voice::Preview::new("Local", 1, crate::api::RequestScope::account(), &signal).unwrap();
        signal.fill(0);
        let (waveform, samples) = clip.decode().unwrap();
        assert!(clip.decode().is_err());
        let mut wav = wave_header(SAMPLE_RATE, samples.len() as u32);
        wav.extend_from_slice(&samples);
        let (rate, data) = decode(&wav).unwrap();
        assert_eq!(rate, 16_000.0);
        assert_eq!(data.len(), 1_440);
        assert_eq!(Samples { rate, data }.waveform(), Some(waveform));
    }

    #[test]
    fn waveform_preserves_silence_and_softens_normalization_for_quiet_clips() {
        let samples = |data| Samples { rate: 8000.0, data };
        assert_eq!(samples(vec![0; 3]).waveform().as_deref(), Some("AAAA"));
        assert_eq!(
            samples(vec![0, 16384, -32768, 8192]).waveform().as_deref(),
            Some("AH//Pw==")
        );
        assert_eq!(samples(vec![0, 16384, 8192]).waveform().as_deref(), Some("AP9+"));
        assert_eq!(samples(vec![0, 256, 512]).waveform().as_deref(), Some("AAED"));
        assert_eq!(samples(Vec::new()).waveform(), None);
    }

    #[test]
    fn waveform_covers_the_last_sample_and_caps_the_bin_count() {
        let mut samples = Samples {
            rate: 8000.0,
            data: vec![0; 65],
        };
        samples.data[64] = i16::MIN;
        let bins = crate::bridge::b64_decode(&samples.waveform().unwrap());
        assert_eq!(bins.len(), 32);
        assert_eq!(&bins[..31], &[0; 31]);
        assert_eq!(bins[31], 255);
        samples.data.resize(40_000, 0);
        assert_eq!(crate::bridge::b64_decode(&samples.waveform().unwrap()).len(), 50);
        samples.data.resize(240_000, 0);
        assert_eq!(crate::bridge::b64_decode(&samples.waveform().unwrap()).len(), 256);
        samples.data.resize(4_800_001, 0);
        assert_eq!(samples.waveform(), None);
    }

    #[test]
    fn media_foundation_float_samples_use_the_first_channel() {
        let mut wav = CLIP.to_vec();
        wav[20] = 3;
        wav[22] = 2;
        wav[28..32].copy_from_slice(&384000u32.to_le_bytes());
        wav[32] = 8;
        wav[34] = 32;
        wav[44..48].copy_from_slice(&(-0.5f32).to_le_bytes());
        wav[48..52].copy_from_slice(&1.0f32.to_le_bytes());
        assert_eq!(decode(&wav), Some((48000.0, vec![-16384])));
    }

    #[test]
    fn visualizer_reads_a_window_at_the_playback_position() {
        let samples = Samples {
            rate: 8000.0,
            data: (0..4128).collect(),
        };
        assert_eq!(samples.at(0.5), Some(&samples.data[4000..4128]));
        assert!(samples.at(0.51).is_none());
        assert!(samples.at(f64::INFINITY).is_none());
    }

    #[test]
    fn truncated_wav_chunks_are_refused() {
        assert!(decode(CLIP).is_some());
        for end in 0..CLIP.len() {
            assert!(decode(&CLIP[..end]).is_none());
        }
        let mut wav = CLIP.to_vec();
        wav[40] = 9;
        assert!(decode(&wav).is_none());
    }

    #[test]
    fn a_zero_pitch_is_refused_before_loading_the_clip() {
        let spec = json!({"duration": 1, "rate": 1, "clips": [{"audio": "", "offset": 0, "pitch": 0}]});
        assert_eq!(render(&spec).unwrap_err(), "invalid clip pitch");
    }
}
