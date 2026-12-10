// Persistent JSON key-value store matching Equicord's @api/DataStore (idb-keyval).
// Default store lives at home()/settings/datastore.json; custom stores created via
// createStore(dbName, storeName) live at home()/settings/stores/<sanitized>.json.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

use serde_json::{json, Value};

use crate::{home, log};

const MAX_STORE_BYTES: usize = 16 << 20;

static CACHE: OnceLock<RwLock<HashMap<PathBuf, BTreeMap<String, Value>>>> = OnceLock::new();
static KEPT_PATHS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
static WRITER: Mutex<()> = Mutex::new(());

fn cache() -> &'static RwLock<HashMap<PathBuf, BTreeMap<String, Value>>> {
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn kept_paths() -> &'static Mutex<HashSet<PathBuf>> {
    KEPT_PATHS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn bad_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bad");
    PathBuf::from(os)
}

fn sanitize_store_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('.');
    if trimmed.is_empty() {
        "custom".to_owned()
    } else {
        trimmed.chars().take(96).collect()
    }
}

fn store_path(store: Option<&str>) -> PathBuf {
    let base = home().join("settings");
    match store.map(str::trim).filter(|s| !s.is_empty()) {
        None => base.join("datastore.json"),
        Some(name) => base.join("stores").join(format!("{}.json", sanitize_store_name(name))),
    }
}

fn load_from_disk(path: &Path) -> BTreeMap<String, Value> {
    match fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) {
            Ok(map) => map,
            Err(err) => {
                log(&format!("datastore: {} could not be read: {err}", path.display()));
                let bad = bad_path(path);
                if let Err(backup_err) = fs::write(&bad, &bytes) {
                    log(&format!(
                        "datastore: no copy of the unreadable {} could be kept at {}, so it will not be overwritten: {backup_err}",
                        path.display(),
                        bad.display()
                    ));
                    kept_paths()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(path.to_path_buf());
                } else {
                    log(&format!(
                        "datastore: preserved unreadable {} at {}",
                        path.display(),
                        bad.display()
                    ));
                }
                BTreeMap::new()
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => BTreeMap::new(),
        Err(err) => {
            log(&format!(
                "datastore: {} could not be read, so it will not be overwritten: {err}",
                path.display()
            ));
            kept_paths()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path.to_path_buf());
            BTreeMap::new()
        }
    }
}

fn save_to_disk(path: &Path, map: &BTreeMap<String, Value>) -> Result<(), String> {
    if kept_paths()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(path)
    {
        return Err(format!(
            "datastore {} could not be backed up when read, so it is not replaced",
            path.display()
        ));
    }
    let text = serde_json::to_string(map).map_err(|err| err.to_string())?;
    if text.len() > MAX_STORE_BYTES {
        return Err("datastore entry exceeds size limit".to_owned());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &text).map_err(|err| err.to_string())?;
    fs::rename(&tmp, path).map_err(|err| err.to_string())?;
    Ok(())
}

fn read_store<R>(store: Option<&str>, f: impl FnOnce(&BTreeMap<String, Value>) -> R) -> R {
    let path = store_path(store);
    if let Ok(guard) = cache().read() {
        if let Some(map) = guard.get(&path) {
            return f(map);
        }
    }
    let loaded = load_from_disk(&path);
    let result = f(&loaded);
    if let Ok(mut guard) = cache().write() {
        guard.entry(path).or_insert(loaded);
    }
    result
}

fn mutate_store<R>(
    store: Option<&str>,
    f: impl FnOnce(&mut BTreeMap<String, Value>) -> (bool, R),
) -> Result<R, String> {
    let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let path = store_path(store);
    let mut map = {
        let guard = cache().read().unwrap_or_else(|e| e.into_inner());
        guard
            .get(&path)
            .cloned()
            .unwrap_or_else(|| load_from_disk(&path))
    };
    let (dirty, result) = f(&mut map);
    if dirty {
        save_to_disk(&path, &map)?;
    }
    if let Ok(mut guard) = cache().write() {
        guard.insert(path, map);
    }
    Ok(result)
}

pub fn get(store: Option<&str>, key: &str) -> Option<Value> {
    read_store(store, |map| map.get(key).cloned())
}

pub fn get_many(store: Option<&str>, keys: &[String]) -> Vec<Value> {
    read_store(store, |map| {
        keys.iter()
            .map(|k| map.get(k).cloned().unwrap_or(Value::Null))
            .collect()
    })
}

pub fn set(store: Option<&str>, key: String, value: Value) -> Result<(), String> {
    mutate_store(store, |map| {
        if map.get(&key) == Some(&value) {
            (false, ())
        } else {
            map.insert(key, value);
            (true, ())
        }
    })
}

pub fn set_many(store: Option<&str>, entries: Vec<(String, Value)>) -> Result<(), String> {
    mutate_store(store, |map| {
        let mut dirty = false;
        for (k, v) in entries {
            if map.get(&k) != Some(&v) {
                map.insert(k, v);
                dirty = true;
            }
        }
        (dirty, ())
    })
}

pub fn del(store: Option<&str>, key: &str) -> Result<(), String> {
    mutate_store(store, |map| (map.remove(key).is_some(), ()))
}

pub fn del_many(store: Option<&str>, keys: &[String]) -> Result<(), String> {
    mutate_store(store, |map| {
        let mut dirty = false;
        for k in keys {
            if map.remove(k).is_some() {
                dirty = true;
            }
        }
        (dirty, ())
    })
}

pub fn clear(store: Option<&str>) -> Result<(), String> {
    mutate_store(store, |map| {
        if map.is_empty() {
            (false, ())
        } else {
            map.clear();
            (true, ())
        }
    })
}

pub fn keys(store: Option<&str>) -> Vec<String> {
    read_store(store, |map| map.keys().cloned().collect())
}

pub fn values(store: Option<&str>) -> Vec<Value> {
    read_store(store, |map| map.values().cloned().collect())
}

pub fn entries(store: Option<&str>) -> Vec<(String, Value)> {
    read_store(store, |map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

// Wire format matching original Equicord's DataStore.entries() (`[[key, value], ...]`)
// for Cloud Sync v2 (`dataStore` key) and Backup/Restore.
pub fn export_entries() -> Value {
    let pairs: Vec<Value> = entries(None)
        .into_iter()
        .map(|(k, v)| json!([k, v]))
        .collect();
    Value::Array(pairs)
}

pub fn replace_all(store: Option<&str>, entries: Vec<(String, Value)>) -> Result<(), String> {
    mutate_store(store, |map| {
        let next: BTreeMap<String, Value> = entries.into_iter().collect();
        if *map == next {
            (false, ())
        } else {
            *map = next;
            (true, ())
        }
    })
}

pub fn import_entries(value: &Value) -> Result<usize, String> {
    let Some(list) = value.as_array() else {
        return Err("dataStore backup must be an array of [key, value] pairs".to_owned());
    };
    let mut pairs = Vec::with_capacity(list.len());
    for item in list {
        if let Some(pair) = item.as_array() {
            if pair.len() >= 2 {
                if let Some(key) = pair[0].as_str() {
                    pairs.push((key.to_owned(), pair[1].clone()));
                }
            }
        }
    }
    let count = pairs.len();
    replace_all(None, pairs)?;
    Ok(count)
}

// Single JSON dispatch entrypoint for the QuickJS bridge (`host.dataStoreOp`).
pub fn dispatch(store: Option<&str>, op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "get" => {
            let key = payload["key"].as_str().ok_or("dataStore.get expects a key")?;
            Ok(match get(store, key) {
                Some(v) => json!({ "found": true, "value": v }),
                None => json!({ "found": false }),
            })
        }
        "set" => {
            let key = payload["key"].as_str().ok_or("dataStore.set expects a key")?;
            set(store, key.to_owned(), payload["value"].clone())?;
            Ok(Value::Null)
        }
        "getMany" => {
            let list: Vec<String> = payload["keys"]
                .as_array()
                .ok_or("dataStore.getMany expects keys array")?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            Ok(Value::Array(get_many(store, &list)))
        }
        "setMany" => {
            let list = payload["entries"]
                .as_array()
                .ok_or("dataStore.setMany expects entries array")?;
            let mut pairs = Vec::with_capacity(list.len());
            for item in list {
                if let Some(pair) = item.as_array() {
                    if pair.len() >= 2 {
                        if let Some(key) = pair[0].as_str() {
                            pairs.push((key.to_owned(), pair[1].clone()));
                        }
                    }
                }
            }
            set_many(store, pairs)?;
            Ok(Value::Null)
        }
        "del" => {
            let key = payload["key"].as_str().ok_or("dataStore.del expects a key")?;
            del(store, key)?;
            Ok(Value::Null)
        }
        "delMany" => {
            let list: Vec<String> = payload["keys"]
                .as_array()
                .ok_or("dataStore.delMany expects keys array")?
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            del_many(store, &list)?;
            Ok(Value::Null)
        }
        "clear" => {
            clear(store)?;
            Ok(Value::Null)
        }
        "keys" => Ok(Value::Array(keys(store).into_iter().map(Value::String).collect())),
        "values" => Ok(Value::Array(values(store))),
        "entries" => Ok(Value::Array(
            entries(store)
                .into_iter()
                .map(|(k, v)| json!([k, v]))
                .collect(),
        )),
        _ => Err(format!("unknown dataStore op: {op}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_custom_stores_and_export_import_round_trip() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-datastore-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        std::env::set_var("EQUICORD_HOME", &tmp);

        assert_eq!(get(None, "alpha"), None);
        set(None, "alpha".into(), json!({ "n": 42 })).unwrap();
        assert_eq!(get(None, "alpha"), Some(json!({ "n": 42 })));

        set_many(None, vec![("b".into(), json!(true)), ("c".into(), json!("hi"))]).unwrap();
        assert_eq!(get_many(None, &["alpha".into(), "missing".into(), "c".into()]), vec![json!({ "n": 42 }), Value::Null, json!("hi")]);
        assert_eq!(keys(None), vec!["alpha", "b", "c"]);

        let exported = export_entries();
        assert_eq!(exported.as_array().unwrap().len(), 3);

        // Custom store stays completely separate from default store.
        set(Some("MyPlugin:cache"), "k".into(), json!(99)).unwrap();
        assert_eq!(get(Some("MyPlugin:cache"), "k"), Some(json!(99)));
        assert_eq!(get(None, "k"), None);

        del(None, "b").unwrap();
        assert_eq!(get(None, "b"), None);
        clear(None).unwrap();
        assert!(keys(None).is_empty());

        // Re-import exported entries.
        assert_eq!(import_entries(&exported).unwrap(), 3);
        assert_eq!(get(None, "c"), Some(json!("hi")));

        let _ = fs::remove_dir_all(&tmp);
    }
}
