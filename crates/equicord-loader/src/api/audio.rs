// Managed audio player registry mirroring original Equicord's @api/AudioPlayer.
// Tracks per-plugin playback handles, supports stop/delete/volume/speed controls,
// and cleanly terminates OS audio subprocesses on plugin stop or Engine teardown.

use std::collections::HashMap;
use std::process::Child;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

#[derive(Clone, Debug)]
struct PlayerEntry {
    owner: String,
    url: String,
    volume: f64,
    speed: f64,
    looping: bool,
    child: Arc<Mutex<Option<Child>>>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static PLAYERS: Mutex<Option<HashMap<u64, PlayerEntry>>> = Mutex::new(None);
static VOLUME_SCALES: Mutex<Option<HashMap<String, f64>>> = Mutex::new(None);
static URL_REWRITES: Mutex<Option<Vec<(String, String, String)>>> = Mutex::new(None);

pub fn set_volume_scale(owner: &str, scale: f64) {
    let mut guard = VOLUME_SCALES.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .insert(owner.to_owned(), scale.clamp(0.0, 2.0));
}

pub fn set_url_rewrite(owner: &str, needle: &str, replacement: &str) -> Result<(), String> {
    let needle = needle.trim();
    let replacement = replacement.trim();
    if needle.is_empty() {
        return Err("match pattern is required".to_owned());
    }
    if !replacement.starts_with("https://") {
        return Err("replacement URL must start with https://".to_owned());
    }
    let mut guard = URL_REWRITES.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(Vec::new);
    list.retain(|(o, n, _)| !(o == owner && n == needle));
    list.push((owner.to_owned(), needle.to_owned(), replacement.to_owned()));
    Ok(())
}

pub fn clear_rules(owner: &str) {
    if let Ok(mut g) = VOLUME_SCALES.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(owner);
        }
    }
    if let Ok(mut g) = URL_REWRITES.lock() {
        if let Some(list) = g.as_mut() {
            list.retain(|(o, _, _)| o != owner);
        }
    }
}

pub fn resolve_global(url: &str, volume: f64) -> (String, f64) {
    let mut resolved_url = url.to_owned();
    if let Ok(g) = URL_REWRITES.lock() {
        if let Some(list) = g.as_ref() {
            for (_, needle, replacement) in list {
                if resolved_url.contains(needle.as_str()) {
                    resolved_url = replacement.clone();
                    break;
                }
            }
        }
    }
    let mut resolved_vol = volume;
    if let Ok(g) = VOLUME_SCALES.lock() {
        if let Some(map) = g.as_ref() {
            for scale in map.values() {
                resolved_vol *= *scale;
            }
        }
    }
    (resolved_url, resolved_vol.clamp(0.0, 2.0))
}

/// Non-blocking one-shot playback of a cached `https://` audio URL at `volume`
/// (used by the native Phoenix sound-player hook when `CustomSounds` rewrites a built-in sound).
pub fn play_oneshot(url: &str, volume: f64) {
    let url = url.trim().to_owned();
    if !url.starts_with("https://") || volume <= 0.0 {
        return;
    }
    let vol = volume.clamp(0.0, 2.0);
    std::thread::spawn(move || {
        let dir = crate::home().join("cache").join("audio");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{:016x}.{}", hash_url(&url), audio_ext(&url)));
        if !path.exists() {
            let Some(bytes) = crate::api::rest::download_https(&url) else {
                return;
            };
            if bytes.is_empty() || std::fs::write(&path, bytes).is_err() {
                return;
            }
        }
        if let Ok(mut child) = spawn_os_player(&path, vol, 1.0) {
            let _ = child.wait();
        }
    });
}

#[cfg(test)]
type PlayMock = Box<dyn Fn(&Value) + Send + Sync>;
#[cfg(test)]
static TEST_MOCK: Mutex<Option<PlayMock>> = Mutex::new(None);

#[cfg(test)]
pub fn set_test_mock(mock: Option<impl Fn(&Value) + Send + Sync + 'static>) {
    if let Ok(mut g) = TEST_MOCK.lock() {
        *g = mock.map(|f| Box::new(f) as PlayMock);
    }
}

#[cfg(test)]
pub fn clear_test_mock() {
    if let Ok(mut g) = TEST_MOCK.lock() {
        *g = None;
    }
}

fn with_players<R>(f: impl FnOnce(&mut HashMap<u64, PlayerEntry>) -> R) -> R {
    let mut guard = PLAYERS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    f(map)
}

fn kill_child(slot: &Arc<Mutex<Option<Child>>>) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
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

pub fn create(owner: &str, url: &str, volume: f64, speed: f64, looping: bool) -> Result<u64, String> {
    let url = url.trim().to_owned();
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1") && !url.starts_with("http://localhost") {
        return Err("audio player only allows https:// or localhost URLs".to_owned());
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let entry = PlayerEntry {
        owner: owner.to_owned(),
        url,
        volume: volume.clamp(0.0, 2.0),
        speed: speed.clamp(0.25, 4.0),
        looping,
        child: Arc::new(Mutex::new(None)),
    };
    with_players(|m| {
        m.insert(id, entry);
    });
    Ok(id)
}

pub fn update(owner: &str, id: u64, url: Option<&str>, volume: Option<f64>, speed: Option<f64>, looping: Option<bool>) -> bool {
    with_players(|m| {
        let Some(p) = m.get_mut(&id) else {
            return false;
        };
        if p.owner != owner {
            return false;
        }
        if let Some(u) = url {
            let trimmed = u.trim();
            if trimmed.starts_with("https://") || trimmed.starts_with("http://127.0.0.1") || trimmed.starts_with("http://localhost") {
                p.url = trimmed.to_owned();
            }
        }
        if let Some(v) = volume {
            p.volume = v.clamp(0.0, 2.0);
        }
        if let Some(s) = speed {
            p.speed = s.clamp(0.25, 4.0);
        }
        if let Some(l) = looping {
            p.looping = l;
        }
        true
    })
}

pub fn play(owner: &str, id: u64, override_url: Option<&str>, override_volume: Option<f64>, override_speed: Option<f64>) -> Result<(), String> {
    let snapshot = with_players(|m| {
        m.get(&id)
            .filter(|p| p.owner == owner)
            .cloned()
    })
    .ok_or_else(|| "audio player not found".to_owned())?;

    let raw_url = override_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .unwrap_or(snapshot.url);
    let (url, volume) = resolve_global(&raw_url, override_volume.unwrap_or(snapshot.volume));
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1") && !url.starts_with("http://localhost") {
        return Err("audio player only allows https:// or localhost URLs".to_owned());
    }
    let speed = override_speed.unwrap_or(snapshot.speed).clamp(0.25, 4.0);
    let looping = snapshot.looping;

    kill_child(&snapshot.child);

    #[cfg(test)]
    {
        if let Ok(g) = TEST_MOCK.lock() {
            if let Some(mock) = g.as_ref() {
                mock(&json!({
                    "id": id,
                    "owner": owner,
                    "url": url,
                    "volume": volume,
                    "speed": speed,
                    "loop": looping,
                }));
                return Ok(());
            }
        }
    }

    if volume <= 0.0 {
        return Ok(());
    }

    let child_slot = snapshot.child.clone();
    std::thread::spawn(move || {
        let dir = crate::home().join("cache").join("audio");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{:016x}.{}", hash_url(&url), audio_ext(&url)));
        if !path.exists() {
            let Some(bytes) = crate::api::rest::download_https(&url) else {
                return;
            };
            if bytes.is_empty() || std::fs::write(&path, bytes).is_err() {
                return;
            }
        }

        loop {
            let spawned = spawn_os_player(&path, volume, speed);
            let Ok(child) = spawned else {
                break;
            };
            let pid_stored = {
                if let Ok(mut g) = child_slot.lock() {
                    *g = Some(child);
                    true
                } else {
                    false
                }
            };
            if !pid_stored {
                break;
            }
            // Wait for playback completion without holding the lock across the whole wait.
            loop {
                std::thread::sleep(std::time::Duration::from_millis(50));
                let done = match child_slot.lock() {
                    Ok(mut g) => match g.as_mut() {
                        Some(c) => match c.try_wait() {
                            Ok(Some(_)) | Err(_) => {
                                *g = None;
                                true
                            }
                            Ok(None) => false,
                        },
                        None => return, // killed externally via stop() / delete()
                    },
                    Err(_) => true,
                };
                if done {
                    break;
                }
            }
            if !looping {
                break;
            }
        }
    });

    Ok(())
}

fn spawn_os_player(path: &std::path::Path, volume: f64, speed: f64) -> std::io::Result<Child> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/afplay")
            .arg("-v")
            .arg(format!("{volume:.2}"))
            .arg("-r")
            .arg(format!("{speed:.2}"))
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (volume, speed);
        std::process::Command::new("ffplay")
            .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
    #[cfg(windows)]
    {
        let _ = speed;
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "Add-Type -AssemblyName presentationCore; $p = New-Object System.Windows.Media.MediaPlayer; $p.Open([Uri]$env:EQ_AUDIO_PATH); $p.Volume = [double]$env:EQ_AUDIO_VOL; $p.Play(); Start-Sleep -Seconds 5",
            ])
            .env("EQ_AUDIO_PATH", path)
            .env("EQ_AUDIO_VOL", format!("{:.2}", volume.clamp(0.0, 1.0)))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
}

pub fn stop(owner: &str, id: u64) -> bool {
    let slot = with_players(|m| {
        m.get(&id).filter(|p| p.owner == owner).map(|p| p.child.clone())
    });
    if let Some(slot) = slot {
        kill_child(&slot);
        true
    } else {
        false
    }
}

pub fn delete(owner: &str, id: u64) -> bool {
    let removed = with_players(|m| {
        if m.get(&id).is_some_and(|p| p.owner == owner) {
            m.remove(&id)
        } else {
            None
        }
    });
    if let Some(entry) = removed {
        kill_child(&entry.child);
        true
    } else {
        false
    }
}

pub fn is_playing(owner: &str, id: u64) -> bool {
    let slot = with_players(|m| {
        m.get(&id).filter(|p| p.owner == owner).map(|p| p.child.clone())
    });
    slot.is_some_and(|s| s.lock().is_ok_and(|g| g.is_some()))
}

pub fn list() -> Value {
    with_players(|m| {
        Value::Array(
            m.iter()
                .map(|(id, p)| {
                    json!({
                        "id": id,
                        "owner": p.owner,
                        "url": p.url,
                        "volume": p.volume,
                        "speed": p.speed,
                        "loop": p.looping,
                        "playing": p.child.lock().is_ok_and(|g| g.is_some()),
                    })
                })
                .collect(),
        )
    })
}

pub fn clear_owner(owner: &str) {
    clear_rules(owner);
    let to_kill: Vec<Arc<Mutex<Option<Child>>>> = with_players(|m| {
        let ids: Vec<u64> = m
            .iter()
            .filter_map(|(id, p)| (p.owner == owner).then_some(*id))
            .collect();
        ids.into_iter()
            .filter_map(|id| m.remove(&id).map(|p| p.child))
            .collect()
    });
    for slot in to_kill {
        kill_child(&slot);
    }
}
