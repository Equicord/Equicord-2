//! Analyze or preview a picked Ogg Opus recording without an audio processor
//! callback or a file in the playback cache. The decoder only sees stdin.
use super::pcm::{self, MAX_SECONDS, SAMPLE_RATE, Samples};
use crate::api::RequestScope;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

pub(crate) const FILE_LIMIT: usize = 32 << 20;
pub(crate) const MAX_JOBS: usize = 2;
pub(crate) const DECODE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PCM: u64 = MAX_SECONDS as u64 * SAMPLE_RATE as u64 * 2;
const OPUS_RATE: u64 = 48_000;
const INVALID: &str = "Expected a complete Ogg Opus recording of at most ten minutes.";
const CANCELED: &str = "Voice message analysis canceled.";
static DECODER: LazyLock<Option<PathBuf>> = LazyLock::new(crate::utils::find_ffmpeg);

pub(crate) fn available() -> bool {
    DECODER.is_some()
}

// FFmpeg accepts chained streams and ignores trailing data. Require a
// single stream with a real last page. The Ogg Opus clock is always 48 kHz,
// independent of the original capture rate and our analysis sample rate.
fn opus_frames(mut bytes: &[u8]) -> Option<u64> {
    let serial = bytes.get(14..18)?;
    let mut skip = 0;
    for sequence in 0u32.. {
        let header = bytes.get(..27)?;
        if &header[..5] != b"OggS\0" || &header[14..18] != serial || header[18..22] != sequence.to_le_bytes() {
            return None;
        }
        let flag = header[5];
        let start = 27 + usize::from(header[26]);
        let size: usize = bytes.get(27..start)?.iter().map(|&n| usize::from(n)).sum();
        let body = bytes.get(start..start + size)?;
        bytes = &bytes[start + size..];
        if sequence == 0 {
            if flag != 2 || body.len() < 19 || !body.starts_with(b"OpusHead") {
                return None;
            }
            skip = u64::from(u16::from_le_bytes([body[10], body[11]]));
        } else if flag & !5 != 0 {
            return None;
        } else if flag & 4 != 0 {
            let granule = u64::from_le_bytes(header[6..14].try_into().ok()?);
            let frames = granule.checked_sub(skip)?;
            return (bytes.is_empty() && (1..=OPUS_RATE * u64::from(MAX_SECONDS)).contains(&frames)).then_some(frames);
        }
    }
    None
}

fn metadata(frames: u64, bytes: &[u8]) -> Option<Value> {
    // Resampling may round by one output sample.
    let actual = (bytes.len() / 2) as u64 * OPUS_RATE;
    if actual.abs_diff(frames * u64::from(SAMPLE_RATE)) > OPUS_RATE {
        return None;
    }
    let waveform = Samples::from_pcm(bytes)?.waveform()?;
    Some(json!({"durationSeconds":frames as f64 / OPUS_RATE as f64, "waveform":waveform}))
}

type Output = Result<Vec<u8>, &'static str>;

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Analysis(u32),
    #[cfg(windows)]
    Preview(u32),
}

struct Input {
    bytes: Vec<u8>,
    tx: mpsc::Sender<Output>,
    rx: mpsc::Receiver<Output>,
}

struct Job {
    scope: RequestScope,
    owner: String,
    id: Key,
    size: usize,
    cancel: Option<mpsc::Sender<Output>>,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

pub(super) fn clear_owner(owner: &str) {
    cancel_jobs(|job| job.owner == owner);
}

pub(crate) fn clear_account() {
    cancel_jobs(|job| !job.scope.active());
}

fn cancel_jobs(matches: impl Fn(&Job) -> bool) {
    for job in JOBS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
        if matches(job)
            && let Some(cancel) = job.cancel.take()
        {
            let _ = cancel.send(Err(CANCELED));
        }
    }
}

fn finish(owner: &str, id: Key) -> bool {
    let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(at) = jobs.iter().position(|job| job.owner == owner && job.id == id) else {
        return false;
    };
    jobs.swap_remove(at).cancel.is_some()
}

fn decode(Input { bytes: input, tx, rx }: Input) -> Result<(Value, Vec<u8>), &'static str> {
    let frames = opus_frames(&input).ok_or(INVALID)?;
    // Limit the read to the advertised audio plus a resampling frame. A
    // false short granule must not cause the whole input to be decoded.
    let samples = (frames * u64::from(SAMPLE_RATE)).div_ceil(OPUS_RATE);
    let limit = ((samples + 1) * 2).min(MAX_PCM);
    let ffmpeg = DECODER.as_deref().ok_or("FFmpeg is unavailable.")?;
    if rx.try_recv().is_ok() {
        return Err(CANCELED);
    }
    let mut child = pcm::decoder(ffmpeg, true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "Could not start FFmpeg.")?;
    let mut stdin = child.stdin.take().expect("piped input");
    let stdout = child.stdout.take().expect("piped output");
    let bytes = std::thread::scope(|scope| {
        // Drain both pipes concurrently. On cancellation or timeout, killing
        // this child closes both pipes and unblocks both scoped threads.
        let mut writer = None;
        let read = || {
            writer = Some(
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || stdin.write_all(&input))
                    .map_err(|_| "Could not start voice input.")?,
            );
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let mut output = Vec::new();
                    let result = match stdout.take(limit + 1).read_to_end(&mut output) {
                        Ok(size) if size as u64 <= limit => Ok(output),
                        _ => Err(INVALID),
                    };
                    let _ = tx.send(result);
                })
                .map_err(|_| "Could not start voice output.")?;
            rx.recv_timeout(DECODE_TIMEOUT)
                .map_err(|_| "Voice message analysis timed out.")?
        };
        let result = read();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        let bytes = result?;
        if !status.is_ok_and(|code| code.success()) || !writer.is_some_and(|writer| matches!(writer.join(), Ok(Ok(()))))
        {
            return Err(INVALID);
        }
        Ok(bytes)
    })?;
    Ok((metadata(frames, &bytes).ok_or(INVALID)?, bytes))
}

fn reserve(owner: &str, id: Key, scope: RequestScope, bytes: &[u8]) -> Result<Input, &'static str> {
    if bytes.is_empty() || bytes.len() > FILE_LIMIT {
        return Err("Select an Ogg Opus recording up to 32 MiB.");
    }
    if !available() {
        return Err("FFmpeg is unavailable.");
    }
    let (tx, rx) = mpsc::channel();
    {
        let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
        if !scope.active() {
            return Err(CANCELED);
        }
        // Two consumers can work concurrently within one file-picker budget.
        if jobs.len() >= MAX_JOBS
            || jobs.iter().map(|job| job.size).sum::<usize>() + bytes.len() > FILE_LIMIT
            || jobs.iter().any(|job| job.owner == owner && job.id == id)
        {
            return Err("Voice message analysis is busy.");
        }
        jobs.push(Job {
            scope,
            owner: owner.into(),
            id,
            size: bytes.len(),
            cancel: Some(tx.clone()),
        });
    }
    Ok(Input {
        bytes: bytes.to_owned(),
        tx,
        rx,
    })
}

pub(crate) fn analyze(
    owner: &str,
    id: u32,
    scope: RequestScope,
    bytes: &[u8],
    complete: impl FnOnce(Result<Value, &'static str>) + Send + 'static,
) -> Result<(), &'static str> {
    let id = Key::Analysis(id);
    let input = reserve(owner, id, scope, bytes)?;
    let name = owner.to_owned();
    std::thread::Builder::new()
        .name("voice-waveform".into())
        .spawn(move || {
            let result = decode(input).map(|(value, _)| value);
            // The bridge retires the old promise without invoking a callback
            // on a new account, even when cancellation won during decode.
            complete(if finish(&name, id) { result } else { Err(CANCELED) });
        })
        .map_err(|_| {
            finish(owner, id);
            "Could not start voice message analysis."
        })?;
    Ok(())
}

#[cfg(windows)]
mod preview {
    use super::*;
    use std::sync::Arc;

    // Keep the reservation through the last queued command, decoder and
    // loaded player. A dropped or failed command also releases its input.
    struct Lease {
        owner: String,
        id: Key,
        input: Mutex<Option<Input>>,
    }

    impl Drop for Lease {
        fn drop(&mut self) {
            finish(&self.owner, self.id);
        }
    }

    #[derive(Clone)]
    pub struct Preview(Arc<Lease>);

    impl PartialEq for Preview {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }

    impl std::fmt::Debug for Preview {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("VoicePreview")
        }
    }

    impl Preview {
        pub(crate) fn new(owner: &str, player: u32, scope: RequestScope, bytes: &[u8]) -> Result<Self, &'static str> {
            let id = Key::Preview(player);
            let input = reserve(owner, id, scope, bytes)?;
            Ok(Self(Arc::new(Lease {
                owner: owner.into(),
                id,
                input: Mutex::new(Some(input)),
            })))
        }

        pub(in super::super) fn decode(&self) -> Result<(String, Vec<u8>), &'static str> {
            let input = self
                .0
                .input
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .ok_or(CANCELED)?;
            let (meta, samples) = decode(input)?;
            if !Self::active(&self.0.owner, self.0.id) {
                return Err(CANCELED);
            }
            Ok((meta["waveform"].as_str().ok_or(INVALID)?.into(), samples))
        }

        fn active(owner: &str, id: Key) -> bool {
            JOBS.lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|job| job.owner == owner && job.id == id && job.cancel.is_some() && job.scope.active())
        }

        pub(crate) fn reserved(owner: &str, player: u32) -> bool {
            Self::active(owner, Key::Preview(player))
        }

        pub(in super::super) fn cancel(owner: &str, player: u32) {
            cancel_jobs(|job| job.owner == owner && job.id == Key::Preview(player));
        }
    }
}

#[cfg(windows)]
pub use preview::Preview;

#[cfg(test)]
pub(crate) fn synthetic_recording() -> Option<Vec<u8>> {
    // A 90 ms test signal generated with FFmpeg's anoisesrc at 48 kHz,
    // seed 34, amplitude 0.15, libopus at 12 kbps CBR and bitexact flags.
    // Keep the 303-byte input here so testing needs only the decoder.
    available().then(|| {
        crate::bridge::b64_decode(concat!(
            "T2dnUwACAAAAAAAAAAAuZ5AcAAAAAOOvOAABE09wdXNIZWFkAQE4AYC7AAAAAABPZ2dTAAAAAAAAAAAAAC5nkBwBAAAAhbF2",
            "dQEuT3B1c1RhZ3MGAAAAZmZtcGVnAQAAABQAAABlbmNvZGVyPUxhdmMgbGlib3B1c09nZ1MABBgSAAAAAAAALmeQHAIAAAA7",
            "wrZNBR4eHh4eSwGEnp6bbY67TuJEtJ3FLd5vv6OLTduB2UJ9rM2ASJeZPBIk1aisabfccyhumdomT0DCNUrKm9+9QGKAS0ED",
            "l5kmYBubNln9itHoTVEtgkmLIVbFulYfAAAASwGXmT+mbauWFkN5k4yt1gFLP0HCIXdQ1jz4qv5kSIWkV0jtTtg71dfDAdRP",
            "SgiL8MfBy1fKXB2AmYf2",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(sequence: u32, flag: u8, granule: u64, body: &[u8]) -> Vec<u8> {
        let mut data = b"OggS\0".to_vec();
        data.push(flag);
        data.extend_from_slice(&granule.to_le_bytes());
        data.extend_from_slice(&123u32.to_le_bytes());
        data.extend_from_slice(&sequence.to_le_bytes());
        data.extend_from_slice(&[0, 0, 0, 0, 1, body.len() as u8]);
        data.extend_from_slice(body);
        data
    }

    #[test]
    fn a_single_complete_opus_stream_must_match_the_decoded_samples() {
        let header = page(0, 2, 0, b"OpusHead\x01\x01\x38\x01\x80\xbb\0\0\0\0\0");
        let final_page = page(1, 4, 48_312, &[1]);
        let clip = [header.as_slice(), &final_page].concat();
        assert_eq!(opus_frames(&clip), Some(48_000));
        assert_eq!(opus_frames(&clip[..clip.len() - 1]), None);
        assert_eq!(opus_frames(&[clip.as_slice(), &clip].concat()), None);
        for (at, byte) in [
            (0, 0),
            (28, 0),
            (header.len() + 5, 0),
            (header.len() + 14, 0),
            (header.len() + 18, 2),
        ] {
            let mut invalid = clip.clone();
            invalid[at] = byte;
            assert_eq!(opus_frames(&invalid), None);
        }
        for invalid in [1, 312, 48_000 * 601, u64::MAX] {
            assert_eq!(opus_frames(&[header.clone(), page(1, 4, invalid, &[1])].concat()), None);
        }
        assert!(metadata(48_000, &[0; 64]).is_none());
        let valid = metadata(48_000, &vec![0; 32_000]).unwrap();
        assert_eq!(valid["durationSeconds"], 1.0);
        assert_eq!(
            crate::bridge::b64_decode(valid["waveform"].as_str().unwrap()),
            vec![0; 32]
        );
    }

    #[test]
    fn unloading_one_voice_analyzer_cannot_cancel_another_owners_request() {
        let _home = crate::api::settings_model::tests::Home::new("voice-owner");
        let (first, stopped) = mpsc::channel();
        let (other, active) = mpsc::channel();
        JOBS.lock().unwrap().extend([
            Job {
                scope: RequestScope::account(),
                owner: "First".into(),
                id: Key::Analysis(4),
                size: 1,
                cancel: Some(first),
            },
            Job {
                scope: RequestScope::account(),
                owner: "Second".into(),
                id: Key::Analysis(4),
                size: 1,
                cancel: Some(other),
            },
        ]);
        clear_owner("First");
        assert_eq!(stopped.try_recv(), Ok(Err(CANCELED)));
        assert!(matches!(active.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(!finish("First", Key::Analysis(4)));
        assert!(finish("Second", Key::Analysis(4)));
    }

    #[test]
    fn changing_accounts_retires_only_the_previous_voice_decoder() {
        let _home = crate::api::settings_model::tests::Home::new("voice-switch");
        let (cancel, retired) = mpsc::channel();
        JOBS.lock().unwrap().push(Job {
            scope: RequestScope::account(),
            owner: "Decoder".into(),
            id: Key::Analysis(8),
            size: 1,
            cancel: Some(cancel),
        });
        crate::api::state::reset();
        assert_eq!(retired.try_recv(), Ok(Err(CANCELED)));
        assert!(!finish("Decoder", Key::Analysis(8)));
        let (cancel, live) = mpsc::channel();
        JOBS.lock().unwrap().push(Job {
            scope: RequestScope::account(),
            owner: "Decoder".into(),
            id: Key::Analysis(9),
            size: 1,
            cancel: Some(cancel),
        });
        clear_account();
        assert!(matches!(live.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(finish("Decoder", Key::Analysis(9)));
    }

    #[cfg(windows)]
    #[test]
    fn voice_preview_reserves_one_slot_until_the_last_handle_is_dropped() {
        let Some(signal) = synthetic_recording() else { return };
        let _home = crate::api::settings_model::tests::Home::new("voice-preview-budget");
        let new = |id| Preview::new("Preview", id, RequestScope::account(), &signal);
        let first = new(1).unwrap();
        assert!(new(1).is_err());
        assert_eq!(format!("{first:?}"), "VoicePreview");
        let other = first.clone();
        drop(first);
        let analysis = reserve("Preview", Key::Analysis(1), RequestScope::account(), &signal).unwrap();
        assert!(new(2).is_err());
        Preview::cancel("Preview", 1);
        assert_eq!(other.decode(), Err(CANCELED));
        assert!(finish("Preview", Key::Analysis(1)));
        drop(analysis);
        drop(other);
        let next = new(1).unwrap();
        let second = new(2).unwrap();
        crate::api::state::reset();
        assert_eq!(next.decode(), Err(CANCELED));
        assert_eq!(second.decode(), Err(CANCELED));
    }

    #[test]
    fn installed_decoder_measures_local_noise_without_a_player_or_file() {
        let Some(signal) = synthetic_recording() else { return };
        let (tx, rx) = mpsc::channel();
        let (value, _) = decode(Input { bytes: signal, tx, rx }).unwrap();
        assert_eq!(value["durationSeconds"], 0.09);
        let bins = crate::bridge::b64_decode(value["waveform"].as_str().unwrap());
        assert_eq!(bins.len(), 32);
        assert!(bins.iter().any(|&value| value > 0));
    }
}
