// Native mirror of Equicord's boolean top-level settings. Stored as key=0|1 lines
// at home()/settings/native.cfg, keeping Equicord's key names for a later import.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use crate::home;

pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub default: bool,
}

pub const ANALYTICS: Toggle = Toggle {
    key: "disableAnalytics", label: "Block Discord Analytics", default: true,
};

pub static TOGGLES: [Toggle; 6] = [
    Toggle { key: "useQuickCss", label: "Enable Custom CSS", default: true },
    ANALYTICS,
    Toggle { key: "autoUpdate", label: "Automatically update Equicord", default: true },
    Toggle { key: "enableReactDevtools", label: "Enable React Developer Tools", default: false },
    Toggle { key: "winCtrlQ", label: "Register Ctrl+Q to close Discord", default: false },
    Toggle { key: "patchBuildExpiry", label: "Disable Discord build expiry", default: true },
];

static STORE: OnceLock<RwLock<NativeSettings>> = OnceLock::new();
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct NativeSettings {
    dir: PathBuf,
    values: Vec<bool>,
}

impl NativeSettings {
    fn load(dir: PathBuf) -> io::Result<(Self, usize)> {
        let mut settings = Self { dir, values: TOGGLES.iter().map(|toggle| toggle.default).collect() };
        let text = match fs::read_to_string(settings.dir.join("native.cfg")) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                settings.save(&settings.values)?;
                return Ok((settings, 0));
            }
            Err(error) => return Err(error),
        };
        let mut invalid = 0;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let Some((key, value)) = line.split_once('=') else {
                invalid += 1;
                continue;
            };
            let Some(index) = TOGGLES.iter().position(|toggle| toggle.key == key.trim()) else {
                continue;
            };
            match value.trim() {
                "0" => settings.values[index] = false,
                "1" => settings.values[index] = true,
                _ => invalid += 1,
            }
        }
        Ok((settings, invalid))
    }

    fn save(&self, values: &[bool]) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mut out = String::new();
        for (toggle, value) in TOGGLES.iter().zip(values) {
            out.push_str(toggle.key);
            out.push('=');
            out.push(if *value { '1' } else { '0' });
            out.push('\n');
        }
        let (temporary, mut file) = loop {
            let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temporary = self.dir.join(format!("native.{}.{sequence}.tmp", std::process::id()));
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
            fs::rename(&temporary, self.dir.join("native.cfg"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn set(&mut self, key: &str, value: bool) -> io::Result<()> {
        let index = TOGGLES.iter().position(|toggle| toggle.key == key)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown setting."))?;
        let mut values = self.values.clone();
        values[index] = value;
        self.save(&values)?;
        self.values = values;
        Ok(())
    }
}

pub fn init() -> io::Result<usize> {
    let (settings, invalid) = NativeSettings::load(home().join("settings"))?;
    STORE.set(RwLock::new(settings))
        .map_err(|_| io::Error::other("Settings are already initialized."))?;
    Ok(invalid)
}

pub fn get(key: &str) -> bool {
    let Some(index) = TOGGLES.iter().position(|toggle| toggle.key == key) else { return false };
    STORE.get().and_then(|store| store.read().ok())
        .map_or(TOGGLES[index].default, |settings| settings.values[index])
}

pub fn set(key: &str, value: bool) -> io::Result<()> {
    let store = STORE.get().ok_or_else(|| io::Error::other("Settings are not initialized."))?;
    store.write().map_err(|_| io::Error::other("Settings are unavailable."))?.set(key, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_dir() -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("eq-settings-test-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_persist_across_reloads_and_replacements() {
        let dir = test_dir();
        let (mut settings, invalid) = NativeSettings::load(dir.clone()).unwrap();
        assert_eq!(invalid, 0);
        assert!(fs::read_to_string(dir.join("native.cfg")).unwrap().contains("disableAnalytics=1\n"));

        settings.set("disableAnalytics", false).unwrap();
        let (mut reloaded, _) = NativeSettings::load(dir.clone()).unwrap();
        assert!(!reloaded.values[1]);

        reloaded.set("disableAnalytics", true).unwrap();
        let (reloaded, _) = NativeSettings::load(dir.clone()).unwrap();
        assert!(reloaded.values[1]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_values_keep_defaults_without_rewriting_the_file() {
        let dir = test_dir();
        let text = "useQuickCss=invalid\ndisableAnalytics = 0\nunknown=1\nmalformed\n";
        fs::write(dir.join("native.cfg"), text).unwrap();
        let (settings, invalid) = NativeSettings::load(dir.clone()).unwrap();
        assert_eq!(invalid, 2);
        assert!(settings.values[0]);
        assert!(!settings.values[1]);
        assert_eq!(fs::read_to_string(dir.join("native.cfg")).unwrap(), text);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_errors_do_not_replace_the_existing_path() {
        let dir = test_dir();
        fs::create_dir(dir.join("native.cfg")).unwrap();
        assert!(NativeSettings::load(dir.clone()).is_err());
        assert!(dir.join("native.cfg").is_dir());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_replacement_keeps_memory_and_cleans_up_the_temporary_file() {
        let dir = test_dir();
        let (mut settings, _) = NativeSettings::load(dir.clone()).unwrap();
        fs::rename(dir.join("native.cfg"), dir.join("backup.cfg")).unwrap();
        let original = fs::read(dir.join("backup.cfg")).unwrap();
        fs::create_dir(dir.join("native.cfg")).unwrap();

        assert!(settings.set("disableAnalytics", false).is_err());
        assert!(settings.values[1]);
        assert_eq!(fs::read(dir.join("backup.cfg")).unwrap(), original);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_settings_do_not_change_the_file() {
        let dir = test_dir();
        let (mut settings, _) = NativeSettings::load(dir.clone()).unwrap();
        let original = fs::read(dir.join("native.cfg")).unwrap();
        assert_eq!(settings.set("unknown", false).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(dir.join("native.cfg")).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }
}
