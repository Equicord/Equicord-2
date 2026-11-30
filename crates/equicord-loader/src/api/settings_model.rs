// Native mirror of Equicord's boolean settings. Stored as key=0|1 lines at
// home()/settings/native.cfg, keyed by their path in Equicord's settings.json.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use serde_json::Value;

use crate::{home, log};

pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

pub const ANALYTICS: Toggle = Toggle {
    key: "plugins.NoTrack.disableAnalytics", label: "Block Discord Analytics", default: true,
};

pub const CTRL_Q: Toggle = Toggle {
    key: "winCtrlQ", label: "Register Ctrl+Q to close Discord", default: false,
};

pub static TOGGLES: [Toggle; 5] = [
    Toggle { key: "useQuickCss", label: "Enable Custom CSS", default: true },
    ANALYTICS,
    Toggle { key: "autoUpdate", label: "Automatically update Equicord", default: true },
    Toggle { key: "enableReactDevtools", label: "Enable React Developer Tools", default: false },
    CTRL_Q,
];

static STORE: OnceLock<RwLock<BTreeMap<String, bool>>> = OnceLock::new();
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

fn dir() -> PathBuf {
    home().join("settings")
}

fn load() -> io::Result<(BTreeMap<String, bool>, usize)> {
    let text = match fs::read_to_string(dir().join("native.cfg")) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((BTreeMap::new(), 0)),
        Err(error) => return Err(error),
    };
    let mut values = BTreeMap::new();
    let mut invalid = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
            Some((key, "0")) => { values.insert(key.to_owned(), false); }
            Some((key, "1")) => { values.insert(key.to_owned(), true); }
            _ => invalid += 1,
        }
    }
    Ok((values, invalid))
}

fn save(values: &BTreeMap<String, bool>) -> io::Result<()> {
    let d = dir();
    fs::create_dir_all(&d)?;
    let mut out = String::new();
    for (key, value) in values {
        out.push_str(key);
        out.push('=');
        out.push(if *value { '1' } else { '0' });
        out.push('\n');
    }
    let (temporary, mut file) = loop {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temporary = d.join(format!("native.{}.{sequence}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(out.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, d.join("native.cfg"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

// Nothing is saved unless init loaded the file, so an unreadable file is never replaced.
pub fn init() -> io::Result<usize> {
    let (values, invalid) = load()?;
    STORE.set(RwLock::new(values)).map_err(|_| io::Error::other("Settings are already initialized."))?;
    Ok(invalid)
}

fn update(apply: impl FnOnce(&mut BTreeMap<String, bool>)) -> bool {
    let Some(Ok(mut values)) = STORE.get().map(RwLock::write) else {
        log("settings: could not save preferences: settings are not loaded");
        return false;
    };
    let mut next = values.clone();
    apply(&mut next);
    match save(&next) {
        Ok(()) => {
            *values = next;
            true
        }
        Err(error) => {
            log(&format!("settings: could not save preferences: {error}"));
            false
        }
    }
}

pub fn get(key: &str) -> bool {
    get_or(key, TOGGLES.iter().find(|t| t.key == key).is_some_and(|t| t.default))
}

pub fn get_or(key: &str, default: bool) -> bool {
    STORE.get()
        .and_then(|store| store.read().ok())
        .and_then(|values| values.get(key).copied())
        .unwrap_or(default)
}

pub fn set(key: &str, value: bool) {
    update(|values| { values.insert(key.to_owned(), value); });
}

// Accepts a backup ({"settings": ...}) or a raw Equicord settings.json. Keys are
// JSON paths, so only the given keys are read.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn import(json: &Value, keys: impl IntoIterator<Item = &'static str>) -> usize {
    let settings = json.get("settings").unwrap_or(json);
    let mut count = 0;
    let saved = update(|values| {
        for key in keys {
            let found = key.split('.').try_fold(settings, |node, part| node.get(part));
            if let Some(found) = found.and_then(Value::as_bool) {
                values.insert(key.to_owned(), found);
                count += 1;
            }
        }
    });
    if saved { count } else { 0 }
}

// No quickCss key, so desktop Equicord rejects the file instead of wiping its CSS.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn export(keys: impl IntoIterator<Item = (&'static str, bool)>) -> Value {
    let mut settings = Value::Null;
    for (key, default) in keys {
        let node = key.split('.').fold(&mut settings, |node, part| &mut node[part]);
        *node = Value::Bool(get_or(key, default));
    }
    serde_json::json!({ "settings": settings })
}

#[allow(dead_code)]
pub fn toggle(key: &str) -> bool {
    let now = !get(key);
    set(key, now);
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests share the global store and EQUICORD_HOME.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn import_reads_equicord_paths_and_export_round_trips() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        let _ = init();

        let json = serde_json::json!({
            "enableReactDevtools": true,
            "themeLinks": [],
            "plugins": { "NoTrack": { "enabled": true, "disableAnalytics": false } },
        });
        assert_eq!(import(&json, TOGGLES.iter().map(|t| t.key)), 2);
        assert!(get("enableReactDevtools"));
        assert!(!get(ANALYTICS.key));

        let exported = export(TOGGLES.iter().map(|t| (t.key, t.default)));
        assert_eq!(exported["settings"]["plugins"]["NoTrack"]["disableAnalytics"], false);
        assert!(exported.get("quickCss").is_none());
        assert_eq!(import(&exported, TOGGLES.iter().map(|t| t.key)), TOGGLES.len());
        assert!(load().unwrap().0["enableReactDevtools"]);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn toggle_persists_and_reloads() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        let _ = init();
        let _ = fs::remove_dir_all(&tmp);

        assert!(get("useQuickCss"));
        assert!(!toggle("useQuickCss"));
        assert!(!get("useQuickCss"));

        let text = fs::read_to_string(tmp.join("settings").join("native.cfg")).unwrap();
        assert!(text.contains("useQuickCss=0"));

        // Re-parse from disk, independent of the cached store.
        assert!(!load().unwrap().0["useQuickCss"]);
        assert_eq!(fs::read_dir(tmp.join("settings")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn invalid_values_are_counted_and_skipped() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-settings-invalid-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        fs::create_dir_all(tmp.join("settings")).unwrap();
        fs::write(tmp.join("settings").join("native.cfg"), "useQuickCss=invalid\nwinCtrlQ = 1\nmalformed\n").unwrap();

        let (values, invalid) = load().unwrap();
        assert_eq!(invalid, 2);
        assert!(!values.contains_key("useQuickCss"));
        assert!(values["winCtrlQ"]);
        let _ = fs::remove_dir_all(&tmp);
    }
}
