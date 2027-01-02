// Phoenix accepts paths and reads them asynchronously. Each generated file
// gets a fresh folder so the native picker can keep its original display name.
pub(super) mod delivery;
pub(crate) mod ledger;

use delivery::AttachmentTarget;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const KEEP: Duration = Duration::from_secs(7 * 86400);
const WRITE_CHUNK: usize = 256 << 10;
pub(crate) const ATTACHMENT_LIMIT: usize = 25 << 20;

fn valid(name: &str) -> bool {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    // Win32 reserves device stems even with an extension or a space before it.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|digit| {
            matches!(
                digit,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn directory(path: &Path) -> bool {
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_dir()
}

fn expired(path: &Path, age: Duration) -> bool {
    path.symlink_metadata().is_ok_and(|meta| {
        meta.is_file()
            && meta
                .modified()
                .is_ok_and(|time| time.elapsed().is_ok_and(|elapsed| elapsed >= age))
    })
}

// A sibling record names the one generated file we may remove. Never recurse
// into a cache directory or delete neighboring files, even after a failed job.
fn expire(root: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let record = entry.path();
        let Some(id) = record
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".upload"))
        else {
            continue;
        };
        if id.len() != 32
            || !id.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !expired(&record, age)
            || !entry.metadata().is_ok_and(|meta| meta.len() <= 1024)
        {
            continue;
        }
        let folder = root.join(id);
        if !directory(&folder) {
            continue;
        }
        let Ok(name) = fs::read_to_string(&record) else {
            continue;
        };
        if !valid(&name) {
            continue;
        }
        let path = folder.join(name);
        if expired(&path, age) && fs::remove_file(path).is_ok() {
            let _ = fs::remove_file(record);
            let _ = fs::remove_dir(folder);
        }
    }
}

// Expire images from the older cache under the same seven-day policy.
fn expire_images(cache: &Path) {
    let root = cache.join("composer-images");
    if !directory(&root) {
        return;
    }
    let Ok(entries) = fs::read_dir(&root) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("image-"))
            .and_then(|s| s.strip_suffix(".png").or_else(|| s.strip_suffix(".gif")))
            && id.len() == 16
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && expired(&entry.path(), KEEP)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Stage `bytes` in the editor reserved by `target` for `owner`. `voice` marks a single Ogg
/// file as a voice message when the message is sent, see [`ledger`].
pub(crate) fn attach_file(
    target: AttachmentTarget,
    owner: &str,
    name: &str,
    bytes: Vec<u8>,
    voice: Option<ledger::Voice>,
) -> Result<(), String> {
    let composer = target.composer;
    attach_in(
        &crate::home().join("cache"),
        target,
        name,
        bytes,
        super::queue_attachment,
    )?;
    ledger::record(owner, composer.account, composer.channel, name, voice);
    Ok(())
}

fn attach_in(
    cache: &Path,
    target: AttachmentTarget,
    name: &str,
    bytes: Vec<u8>,
    queue: impl FnOnce(super::Composer, u64, String) -> bool,
) -> Result<(), String> {
    if !delivery::pending(target.id) {
        return Err("Attachment canceled.".into());
    }
    if !valid(name) {
        return Err("Expected a plain attachment filename.".into());
    }
    if bytes.len() > ATTACHMENT_LIMIT {
        return Err("File exceeds 25 MiB.".into());
    }
    let root = cache.join("composer-files");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    if !directory(&root) {
        return Err("Invalid attachment cache.".into());
    }
    expire(&root, KEEP);
    expire_images(cache);
    if !delivery::pending(target.id) {
        return Err("Attachment canceled.".into());
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let nonce = u128::from_le_bytes(random);
    let folder = root.join(format!("{nonce:032x}"));
    let record = root.join(format!("{nonce:032x}.upload"));
    fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let mut marker = match fs::File::create_new(&record) {
        Ok(file) => file,
        Err(error) => {
            let _ = fs::remove_dir(folder);
            return Err(error.to_string());
        }
    };
    let path = folder.join(name);
    let mut retry_cleanup = false;
    let result = (|| {
        marker.write_all(name.as_bytes()).map_err(|e| e.to_string())?;
        let file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
        let result = stage_file(target, file, &path, bytes, queue);
        // Only a file created by this job can authorize a later cleanup.
        // Keep its marker if another process still has the file open.
        if result.is_err() {
            retry_cleanup = fs::remove_file(&path).is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound);
        }
        result
    })();
    drop(marker);
    if result.is_err() && !retry_cleanup {
        let _ = fs::remove_file(record);
        let _ = fs::remove_dir(folder);
    }
    result
}

fn write_payload(mut file: impl Write, bytes: Vec<u8>, mut pending: impl FnMut() -> bool) -> Result<(), String> {
    for chunk in bytes.chunks(WRITE_CHUNK) {
        if !pending() {
            return Err("Attachment canceled.".into());
        }
        file.write_all(chunk).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn stage_file(
    target: AttachmentTarget,
    file: impl Write,
    path: &Path,
    bytes: Vec<u8>,
    queue: impl FnOnce(super::Composer, u64, String) -> bool,
) -> Result<(), String> {
    let filename = path.to_str().ok_or("Invalid cache path")?.to_owned();
    write_payload(file, bytes, || delivery::pending(target.id))?;
    if !delivery::pending(target.id) || !queue(target.composer, target.id, filename) {
        return Err("The chat window is not ready.".to_owned());
    }
    if !target.accepted() {
        return Err("The composer could not add the file.".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_attachment_stops_writing_when_its_owner_is_revoked() {
        use crate::api::RequestScope;
        use std::sync::Arc;

        let mut owner = Some(Arc::new(()));
        let scope = RequestScope::plugin(owner.as_ref().unwrap());
        let mut written = Vec::new();
        let result = write_payload(&mut written, vec![7; WRITE_CHUNK + 1], || {
            let pending = scope.active();
            drop(owner.take());
            pending
        });
        assert_eq!(result.unwrap_err(), "Attachment canceled.");
        assert_eq!(written.len(), WRITE_CHUNK);
    }

    #[test]
    fn generated_attachments_reject_paths_streams_and_devices() {
        for name in [
            "",
            ".",
            "..",
            "../x",
            r"..\x",
            r"C:\x",
            "x:stream",
            "trailing.",
            "trailing ",
            "x\n",
            "nul.txt",
            "ConIn$",
            "lPt9.log",
            "com¹.txt",
            "aux .txt",
            "file?.txt",
        ] {
            assert!(!valid(name), "{name:?}");
        }
        assert!(!valid(&"🦀".repeat(128)));
        for name in ["A B.md", "x 🦀.png", ".gitignore", "comics.pdf", "company.txt"] {
            assert!(valid(name), "{name:?}");
        }
    }

    #[test]
    fn generated_attachment_expiry_respects_the_record_and_neighbors() {
        let root = std::env::temp_dir().join(format!("equicord-upload-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        let folder = root.join(format!("{:032x}", 1));
        let record = folder.with_extension("upload");
        fs::create_dir(&folder).unwrap();
        let staged = folder.join("export.txt");
        let neighbor = folder.join("keep.txt");
        fs::write(&staged, b"x").unwrap();
        fs::write(&neighbor, b"y").unwrap();
        fs::write(&record, b"../keep.txt").unwrap();
        expire(&root, Duration::ZERO);
        assert!(staged.is_file() && neighbor.is_file());
        fs::write(&record, b"export.txt").unwrap();
        expire(&root, KEEP);
        assert!(staged.is_file());
        expire(&root, Duration::ZERO);
        assert!(!staged.exists() && !record.exists());
        assert_eq!(fs::read(&neighbor).unwrap(), b"y");
        fs::remove_file(neighbor).unwrap();
        fs::remove_dir(folder).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
