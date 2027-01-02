//! Typed command arguments cross from Phoenix's executor to the matching plugin's send handler.
//! A selected file stays private until the handler claims that particular command.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{COMMANDS, CommandEntry};
use crate::api::state::account_generation;

const MOST_UPLOADS: usize = 32;
const CLAIM_LIMIT: Duration = Duration::from_secs(5);
static NEXT_UPLOAD: AtomicU32 = AtomicU32::new(1);
const CHUNK_SIZE: usize = 4 << 20;
const MAX_READS: usize = (32 << 20) / CHUNK_SIZE;
static READS: AtomicUsize = AtomicUsize::new(0);
const READ_TIMEOUT: Duration = Duration::from_secs(10);

struct Chunk {
    data: Vec<u8>,
    // Removing a chunk (claimed, evicted, or unloaded) wakes the bounded file worker.
    _done: mpsc::Sender<()>,
}

struct Upload {
    owner: String,
    registration: u64,
    account: u64,
    id: u32,
    path: PathBuf,
    size: u64,
    chunks: BTreeMap<u32, Chunk>,
}

impl Upload {
    fn matches(&self, owner: &str, id: u32) -> bool {
        self.owner == owner && self.id == id && self.account == account_generation()
    }
}

pub(super) struct Pending {
    owner: String,
    registration: u64,
    account: u64,
    pub text: String,
    pub args: Vec<Value>,
    files: Vec<Upload>,
}

struct Native {
    pending: Option<(Instant, Pending)>,
    files: Vec<Upload>,
}

static NATIVE: Mutex<Native> = Mutex::new(Native {
    pending: None,
    files: Vec::new(),
});

impl Pending {
    pub fn new(entry: &CommandEntry) -> Self {
        Self {
            owner: entry.owner.clone(),
            registration: entry.registration,
            account: account_generation(),
            text: format!("/{}", entry.name),
            args: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn file(&mut self, path: PathBuf) -> u32 {
        let id = NEXT_UPLOAD.fetch_add(1, Ordering::Relaxed);
        self.files.push(Upload {
            owner: self.owner.clone(),
            registration: self.registration,
            account: self.account,
            id,
            path,
            size: 0,
            chunks: BTreeMap::new(),
        });
        id
    }

    /// Keep the native unknown-command result on rejection or allocation failure.
    pub fn publish<T>(mut self, accept: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        for file in &mut self.files {
            let meta = file.path.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            file.size = meta.len();
            let arg = self.args.iter_mut().find(|arg| arg["upload"]["id"] == file.id)?;
            arg["upload"]["size"] = serde_json::json!(meta.len());
        }
        // Phoenix may re-enter while constructing the string. Validate again after allocation,
        // then publish without calling any foreign code under either registry lock.
        let result = accept(&self.text)?;
        let entries = COMMANDS.read().ok()?;
        let mut native = NATIVE.lock().ok()?;
        if self.account != account_generation() || !entries.iter().any(|entry| entry.registration == self.registration)
        {
            return None;
        }
        native.pending = Some((Instant::now(), self));
        Some(result)
    }
}

pub(crate) fn take_native_args(owner: &str, content: &str) -> Option<String> {
    let mut native = NATIVE.lock().ok()?;
    let (created, pending) = native.pending.as_ref()?;
    if pending.account != account_generation() || created.elapsed() > CLAIM_LIMIT {
        native.pending = None;
        return None;
    }
    if pending.owner != owner {
        return None;
    }
    let (_, pending) = native.pending.take()?;
    if pending.text.trim() != content.trim() {
        return None;
    }
    native.files.extend(pending.files);
    let excess = native.files.len().saturating_sub(MOST_UPLOADS);
    native.files.drain(..excess);
    drop(native);
    Some(Value::Array(pending.args).to_string())
}

// Reserve before spawning. A worker holds one slot through delivery, so queued reads,
// reads in progress and unclaimed chunks share the same 32 MiB ceiling.
pub(crate) struct UploadRead {
    owner: String,
    upload: u32,
    path: PathBuf,
    size: u64,
    offset: u64,
}

impl Drop for UploadRead {
    fn drop(&mut self) {
        READS.fetch_sub(1, Ordering::Relaxed);
    }
}

impl UploadRead {
    pub(crate) fn reserve(owner: &str, id: u32, offset: f64) -> Result<Self, &'static str> {
        let native = NATIVE.lock().map_err(|_| "the upload is unavailable")?;
        let file = native
            .files
            .iter()
            .find(|file| file.matches(owner, id))
            .ok_or("the upload is gone")?;
        if !offset.is_finite() || offset.fract() != 0.0 || offset < 0.0 || offset > file.size as f64 {
            return Err("invalid file offset");
        }
        READS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_READS).then_some(count + 1)
            })
            .map_err(|_| "too many pending file reads")?;
        Ok(Self {
            owner: file.owner.clone(),
            upload: id,
            path: file.path.clone(),
            size: file.size,
            offset: offset as u64,
        })
    }

    fn read(&self) -> std::io::Result<Vec<u8>> {
        if !NATIVE
            .lock()
            .is_ok_and(|native| native.files.iter().any(|file| file.matches(&self.owner, self.upload)))
        {
            return Err(std::io::Error::other("the upload is gone"));
        }
        let mut file = std::fs::File::open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != self.size {
            return Err(std::io::Error::other("the selected file changed"));
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut data = vec![0; (self.size - self.offset).min(CHUNK_SIZE as u64) as usize];
        file.read_exact(&mut data)?;
        Ok(data)
    }

    pub(crate) fn deliver(self, request: u32, settle: impl FnOnce(Result<u64, &'static str>) -> bool) {
        self.deliver_with_timeout(request, READ_TIMEOUT, settle);
    }

    fn deliver_with_timeout(
        self,
        request: u32,
        timeout: Duration,
        settle: impl FnOnce(Result<u64, &'static str>) -> bool,
    ) {
        let Ok(data) = self.read() else {
            settle(Err("the selected file could not be read"));
            return;
        };
        let Some(done) = store_chunk(&self.owner, self.upload, request, data) else {
            settle(Err("the upload is gone"));
            return;
        };
        if !settle(Ok(self.size)) || matches!(done.recv_timeout(timeout), Err(mpsc::RecvTimeoutError::Timeout)) {
            let mut native = NATIVE.lock().unwrap_or_else(|err| err.into_inner());
            if let Some(file) = native
                .files
                .iter_mut()
                .find(|file| file.matches(&self.owner, self.upload))
            {
                file.chunks.remove(&request);
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn upload_path(owner: &str, id: u32) -> Option<PathBuf> {
    let native = NATIVE.lock().ok()?;
    Some(native.files.iter().find(|file| file.matches(owner, id))?.path.clone())
}

pub(crate) fn store_chunk(owner: &str, id: u32, request: u32, data: Vec<u8>) -> Option<mpsc::Receiver<()>> {
    let mut native = NATIVE.lock().ok()?;
    let file = native.files.iter_mut().find(|file| file.matches(owner, id))?;
    let std::collections::btree_map::Entry::Vacant(slot) = file.chunks.entry(request) else {
        return None;
    };
    let (done, receiver) = mpsc::channel();
    slot.insert(Chunk { data, _done: done });
    Some(receiver)
}

pub(crate) fn take_chunk(owner: &str, request: u32) -> Vec<u8> {
    let mut native = NATIVE.lock().unwrap_or_else(|err| err.into_inner());
    native
        .files
        .iter_mut()
        .filter(|file| file.owner == owner && file.account == account_generation())
        .find_map(|file| file.chunks.remove(&request))
        .map(|chunk| chunk.data)
        .unwrap_or_default()
}

pub(crate) fn release_upload(owner: &str, id: u32) {
    let mut native = NATIVE.lock().unwrap_or_else(|err| err.into_inner());
    native.files.retain(|file| !file.matches(owner, id));
}

pub(super) fn unregister(registration: u64) {
    let mut native = NATIVE.lock().unwrap_or_else(|err| err.into_inner());
    if native
        .pending
        .as_ref()
        .is_some_and(|(_, cmd)| cmd.registration == registration)
    {
        native.pending = None;
    }
    native.files.retain(|file| file.registration != registration);
}

pub(crate) fn clear_account() {
    let mut native = NATIVE.lock().unwrap_or_else(|err| err.into_inner());
    native.pending = None;
    native.files.clear();
}

#[cfg(test)]
pub(crate) fn set_native_upload(name: &str, option: &str, path: PathBuf) -> u32 {
    let mut pending = Pending::new(&super::entry(name).unwrap());
    let filename = path.file_name().unwrap().to_str().unwrap().to_owned();
    pending.text.push(' ');
    pending.text.push_str(&filename);
    let id = pending.file(path);
    pending.args.push(serde_json::json!({
        "name": option,
        "value": filename,
        "upload": {"id": id, "filename": filename}
    }));
    pending.publish(|_| Some(())).unwrap();
    id
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn set_native_args(text: String, args: Value) {
    let name = text.split_whitespace().next().unwrap().trim_start_matches('/');
    let mut pending = Pending::new(&super::entry(name).unwrap());
    pending.text = text;
    pending.args = args.as_array().unwrap().clone();
    pending.publish(|_| Some(())).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::settings_model::tests::LOCK;
    use crate::plugin_api::commands;

    #[test]
    fn command_claim_expires_and_reentrant_registration_cannot_claim_selected_files() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let name = "test_expiring_file";
        let owner = "ExpiringFile";
        let definition = serde_json::json!({"options":[{"name":"file","type":11}]});
        assert!(commands::register(owner, name, &definition));
        let pending = Pending::new(&commands::entry(name).unwrap());
        let receipt = pending.publish(|_| {
            commands::unregister(owner, name);
            assert!(commands::register(owner, name, &definition));
            Some(())
        });
        assert!(receipt.is_none());
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let id = set_native_upload(name, "file", manifest);
        NATIVE.lock().unwrap().pending.as_mut().unwrap().0 -= CLAIM_LIMIT;
        assert!(take_native_args(owner, "/test_expiring_file Cargo.toml").is_none());
        assert!(NATIVE.lock().unwrap().pending.is_none());
        assert!(UploadRead::reserve(owner, id, 0.0).is_err());
        commands::clear_owner(owner);
    }

    #[test]
    fn command_reads_share_a_limit_and_release_failed_or_unclaimed_chunks() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let owner = "BoundedFile";
        let name = "test_bounded_file";
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let definition = serde_json::json!({"options":[{"name":"file","type":11}]});
        assert!(commands::register(owner, name, &definition));
        let id = set_native_upload(name, "file", manifest);
        assert!(take_native_args(owner, "/test_bounded_file Cargo.toml").is_some());
        let reserve = || UploadRead::reserve(owner, id, 0.0);
        for offset in [f64::NAN, f64::INFINITY, f64::MAX, -1.0, 0.5] {
            assert!(UploadRead::reserve(owner, id, offset).is_err());
        }
        let readers: Vec<_> = (0..MAX_READS).map(|_| reserve().unwrap()).collect();
        assert!(reserve().is_err());
        drop(readers);
        for received in [true, false] {
            reserve().unwrap().deliver_with_timeout(4, Duration::ZERO, |result| {
                assert!(result.unwrap() > 0);
                received
            });
            assert!(take_chunk(owner, 4).is_empty());
        }
        reserve().unwrap().deliver_with_timeout(5, Duration::ZERO, |result| {
            assert!(take_chunk("Other", 5).is_empty());
            assert_eq!(take_chunk(owner, 5).len() as u64, result.unwrap());
            true
        });
        let waiting = reserve().unwrap();
        release_upload(owner, id);
        waiting.deliver_with_timeout(6, Duration::ZERO, |result| {
            assert!(result.is_err());
            true
        });
        assert!(take_chunk(owner, 6).is_empty());
        assert_eq!(READS.load(Ordering::Relaxed), 0);
        commands::clear_owner(owner);
    }
}
