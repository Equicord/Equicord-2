// Rust functions TS plugins can call through equicord.native.

use std::collections::BTreeMap;
use std::sync::RwLock;

use serde_json::Value;

type Native = fn(&Value) -> Result<Value, String>;

static NATIVES: RwLock<BTreeMap<&'static str, Native>> = RwLock::new(BTreeMap::new());

#[cfg_attr(not(windows), allow(dead_code))]
pub fn register(name: &'static str, native: Native) {
    if let Ok(mut natives) = NATIVES.write() {
        natives.insert(name, native);
    }
}

pub fn names() -> Vec<&'static str> {
    NATIVES
        .read()
        .map(|natives| natives.keys().copied().collect())
        .unwrap_or_default()
}

pub fn call(name: &str, args: &Value) -> Result<Value, String> {
    let native = NATIVES.read().ok().and_then(|natives| natives.get(name).copied());
    native.ok_or_else(|| format!("{name} is not available"))?(args)
}

fn hash_url(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn audio_ext(url: &str) -> &'static str {
    let clean = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if clean.ends_with(".wav") {
        "wav"
    } else if clean.ends_with(".ogg") {
        "ogg"
    } else if clean.ends_with(".m4a") {
        "m4a"
    } else {
        "mp3"
    }
}

fn play_audio(args: &Value) -> Result<Value, String> {
    let url = args[0].as_str().ok_or("playAudio expects a URL string")?.trim().to_owned();
    if !url.starts_with("https://") {
        return Err("playAudio only allows https:// URLs".to_owned());
    }
    let volume = args[1].as_f64().unwrap_or(1.0).clamp(0.0, 2.0);
    if volume <= 0.0 {
        return Ok(Value::Null);
    }
    std::thread::spawn(move || {
        let dir = crate::home().join("cache").join("audio");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{:016x}.{}", hash_url(&url), audio_ext(&url)));
        if !path.exists() {
            #[cfg(target_os = "macos")]
            let downloaded = crate::api::rest::download_https(&url);
            #[cfg(not(target_os = "macos"))]
            let downloaded: Option<Vec<u8>> = None;
            let Some(bytes) = downloaded else {
                return;
            };
            if bytes.is_empty() || std::fs::write(&path, bytes).is_err() {
                return;
            }
        }
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("/usr/bin/afplay")
                .arg("-v")
                .arg(format!("{volume:.2}"))
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = std::process::Command::new("ffplay")
                .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = (path, volume);
        }
    });
    Ok(Value::Null)
}

fn speak(args: &Value) -> Result<Value, String> {
    let raw = args[0].as_str().ok_or("speak expects a text string")?;
    let text: String = raw
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(400)
        .collect();
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let rate = args[1].as_f64().unwrap_or(1.0).clamp(0.25, 4.0);
    let voice = args[3].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let wpm = (rate * 180.0).round().clamp(60.0, 500.0) as u32;
            let mut cmd = std::process::Command::new("/usr/bin/say");
            cmd.arg("-r").arg(wpm.to_string());
            if let Some(v) = voice {
                cmd.arg("-v").arg(v);
            }
            let _ = cmd
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (rate, voice);
            let _ = std::process::Command::new("spd-say")
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = (text, rate, voice);
        }
    });
    Ok(Value::Null)
}

fn open_external(args: &Value) -> Result<Value, String> {
    let url = args[0].as_str().ok_or("openExternal expects a URL string")?.trim().to_owned();
    let valid_scheme = url
        .split_once("://")
        .is_some_and(|(scheme, rest)| {
            !scheme.is_empty()
                && !rest.is_empty()
                && !scheme.eq_ignore_ascii_case("file")
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        });
    if !valid_scheme {
        return Err("openExternal requires a valid non-file URL".to_owned());
    }
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("/usr/bin/open")
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = std::process::Command::new("xdg-open")
                .arg(&url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("rundll32.exe")
                .args(["url.dll,FileProtocolHandler", &url])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    });
    Ok(Value::Null)
}

pub fn register_os() {
    register("playAudio", play_audio);
    register("speak", speak);
    register("openExternal", open_external);
}
