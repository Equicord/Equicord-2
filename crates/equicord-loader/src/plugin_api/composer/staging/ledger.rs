//! Which plugin staged which file, and the voice-message metadata that Phoenix's
//! staged-upload row cannot carry. Phoenix adds `IS_VOICE_MESSAGE`, `duration_secs`
//! and `waveform` itself only for its own recorder, so a staged Ogg file gets them
//! when the message POST is built. The ledger never holds file bytes or paths.

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::ACCOUNT;

pub(crate) const VOICE_MESSAGE: u64 = 1 << 13;
const MOST_ENTRIES: usize = 64;
// A row can be missing from the tray for a moment after Phoenix accepts it.
const SETTLE: Duration = Duration::from_secs(5);
// Phoenix may retry the same POST after the tray has emptied.
const RETRY: Duration = Duration::from_secs(600);
const LONGEST: f64 = 6.0 * 3600.0;
const WAVEFORM: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Voice {
    pub(crate) duration: f64,
    pub(crate) waveform: String,
}

impl Voice {
    /// `{ "durationSeconds": number, "waveform": base64 }`. Discord limits the waveform to 256 samples.
    pub(crate) fn parse(meta: &str, filename: &str) -> Result<Self, String> {
        let meta: Value = serde_json::from_str(meta).map_err(|_| "Invalid voice message metadata.")?;
        let duration = meta["durationSeconds"]
            .as_f64()
            .filter(|d| d.is_finite() && *d > 0.0 && *d <= LONGEST);
        let waveform = meta["waveform"].as_str().filter(|w| {
            !w.is_empty()
                && w.len() <= WAVEFORM
                && w.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        });
        let (Some(duration), Some(waveform)) = (duration, waveform) else {
            return Err("A voice message needs a positive durationSeconds and a base64 waveform.".into());
        };
        if !filename.to_ascii_lowercase().ends_with(".ogg") {
            return Err("A voice message must be an .ogg file.".into());
        }
        Ok(Self {
            duration,
            waveform: waveform.to_owned(),
        })
    }
}

struct Entry {
    owner: String,
    account: usize,
    channel: u64,
    filename: String,
    voice: Option<Voice>,
    staged: Instant,
    // Set once a POST used this entry. Only that request and its retries may match again.
    sent: Option<(u64, Instant)>,
}

static LEDGER: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn ledger() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    LEDGER.lock().unwrap_or_else(|e| e.into_inner())
}

fn live(entry: &Entry, now: Instant) -> bool {
    entry.account == ACCOUNT.load(Ordering::Acquire) && entry.sent.is_none_or(|(_, at)| now.duration_since(at) < RETRY)
}

/// A newer file with the same name replaces the older record for that channel.
pub(crate) fn record(owner: &str, account: usize, channel: u64, filename: &str, voice: Option<Voice>) {
    let mut entries = ledger();
    let now = Instant::now();
    entries.retain(|e| live(e, now) && !(e.channel == channel && e.filename == filename));
    if entries.len() >= MOST_ENTRIES {
        entries.remove(0);
    }
    entries.push(Entry {
        owner: owner.to_owned(),
        account,
        channel,
        filename: filename.to_owned(),
        voice,
        staged: now,
        sent: None,
    });
}

/// Drop records for files that have left the tray, keeping those a POST may still retry.
pub(crate) fn settle(channel: u64, tray: &[&str]) {
    let now = Instant::now();
    let mut entries = ledger();
    entries.retain(|e| {
        if !live(e, now) {
            return false;
        }
        if e.channel != channel || e.sent.is_some() || tray.contains(&e.filename.as_str()) {
            return true;
        }
        now.duration_since(e.staged) < SETTLE
    });
}

/// `(owned, voice)` for one tray filename, as seen by `owner`.
pub(crate) fn describe(owner: &str, channel: u64, filename: &str) -> (bool, Option<Value>) {
    let now = Instant::now();
    let entries = ledger();
    let Some(entry) = entries
        .iter()
        .find(|e| e.channel == channel && e.filename == filename && e.sent.is_none() && live(e, now))
    else {
        return (false, None);
    };
    let voice = entry
        .voice
        .as_ref()
        .map(|v| json!({ "durationSeconds": v.duration, "waveform": v.waveform }));
    (entry.owner == owner, voice)
}

/// Filenames this plugin staged in the channel and that no POST has used.
#[cfg(test)]
pub(crate) fn owned(owner: &str, channel: u64) -> Vec<String> {
    let now = Instant::now();
    ledger()
        .iter()
        .filter(|e| e.owner == owner && e.channel == channel && e.sent.is_none() && live(e, now))
        .map(|e| e.filename.clone())
        .collect()
}

/// Every unsent entry of `owner`, for removal when the plugin unloads.
pub(crate) fn take_owned(owner: &str) -> Vec<(u64, String)> {
    let now = Instant::now();
    let mut entries = ledger();
    let mut taken = Vec::new();
    entries.retain(|e| {
        if e.owner != owner {
            return true;
        }
        if live(e, now) && e.sent.is_none() {
            taken.push((e.channel, e.filename.clone()));
        }
        false
    });
    taken
}

pub(crate) fn forget_file(channel: u64, filename: &str) {
    ledger().retain(|e| !(e.channel == channel && e.filename == filename && e.sent.is_none()));
}

#[cfg(test)]
pub(crate) fn forget_channel(channel: u64) {
    ledger().retain(|e| e.channel != channel);
}

pub(crate) fn clear_account() {
    ledger().clear();
}

/// Mark a single staged Ogg upload as a voice message. Discord accepts the flag
/// only on a message with exactly one attachment, so anything else is left alone.
pub(crate) fn apply_voice(channel: u64, nonce: Option<u64>, payload: &mut Value) -> bool {
    let key = nonce.unwrap_or(0);
    let Some(files) = payload
        .get_mut("attachments")
        .and_then(Value::as_array_mut)
        .filter(|files| files.len() == 1)
    else {
        return false;
    };
    let Some(name) = files[0]["filename"].as_str().map(str::to_owned) else {
        return false;
    };
    let now = Instant::now();
    let mut entries = ledger();
    let Some(entry) = entries.iter_mut().find(|e| {
        e.channel == channel
            && e.filename == name
            && e.voice.is_some()
            && live(e, now)
            && e.sent.is_none_or(|(sent, _)| sent == key)
    }) else {
        return false;
    };
    entry.sent.get_or_insert((key, now));
    let voice = entry.voice.clone().expect("filtered on a voice entry");
    drop(entries);
    files[0]["duration_secs"] = json!(voice.duration);
    files[0]["waveform"] = json!(voice.waveform);
    let flags = payload["flags"].as_u64().unwrap_or_default();
    payload["flags"] = (flags | VOICE_MESSAGE).into();
    true
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn voice() -> Voice {
        Voice::parse(r#"{"durationSeconds":1.5,"waveform":"AAEC"}"#, "voice-message.ogg").unwrap()
    }

    fn account() -> usize {
        ACCOUNT.load(Ordering::Acquire)
    }

    #[test]
    fn voice_metadata_is_validated_before_it_is_kept() {
        for bad in [
            "",
            "{}",
            r#"{"durationSeconds":0,"waveform":"AA=="}"#,
            r#"{"durationSeconds":-1,"waveform":"AA=="}"#,
            r#"{"durationSeconds":"1","waveform":"AA=="}"#,
            r#"{"durationSeconds":99999,"waveform":"AA=="}"#,
            r#"{"durationSeconds":1,"waveform":""}"#,
            r#"{"durationSeconds":1,"waveform":"a b"}"#,
        ] {
            assert!(Voice::parse(bad, "a.ogg").is_err(), "{bad}");
        }
        assert!(
            Voice::parse(
                &format!(r#"{{"durationSeconds":1,"waveform":"{}"}}"#, "A".repeat(513)),
                "a.ogg"
            )
            .is_err()
        );
        assert!(Voice::parse(r#"{"durationSeconds":1,"waveform":"AA=="}"#, "a.mp3").is_err());
        assert_eq!(
            Voice::parse(r#"{"durationSeconds":1,"waveform":"AA=="}"#, "A.OGG")
                .unwrap()
                .duration,
            1.0
        );
    }

    #[test]
    fn staged_voice_upload_gets_its_flag_duration_and_waveform_once_per_request() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_account();
        record("Recorder", account(), 7, "voice-message.ogg", Some(voice()));
        let body = json!({"flags":4096,"attachments":[{"id":"0","filename":"voice-message.ogg"}]});
        let mut first = body.clone();
        assert!(apply_voice(7, Some(11), &mut first));
        assert_eq!(first["flags"], 4096 | VOICE_MESSAGE);
        assert_eq!(first["attachments"][0]["duration_secs"], 1.5);
        assert_eq!(first["attachments"][0]["waveform"], "AAEC");
        // Phoenix may repeat the request. A different message with the same name must not inherit it.
        let mut retry = body.clone();
        assert!(apply_voice(7, Some(11), &mut retry));
        assert_eq!(retry, first);
        let mut other = body.clone();
        assert!(!apply_voice(7, Some(12), &mut other));
        assert_eq!(other, body);
        clear_account();
    }

    #[test]
    fn voice_flag_needs_one_matching_attachment_in_the_same_channel() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_account();
        record("Recorder", account(), 7, "voice-message.ogg", Some(voice()));
        for (channel, files) in [
            (8, json!([{"filename":"voice-message.ogg"}])),
            (7, json!([{"filename":"other.ogg"}])),
            (7, json!([{"filename":"voice-message.ogg"}, {"filename":"b.png"}])),
            (7, json!([])),
        ] {
            let mut body = json!({"attachments":files});
            let before = body.clone();
            assert!(!apply_voice(channel, None, &mut body));
            assert_eq!(body, before);
        }
        assert!(!apply_voice(7, None, &mut json!({})));
        // An ordinary staged file never becomes a voice message.
        record("Files", account(), 9, "a.ogg", None);
        assert!(!apply_voice(
            9,
            None,
            &mut json!({"attachments":[{"filename":"a.ogg"}]})
        ));
        clear_account();
    }

    #[test]
    fn ownership_is_per_plugin_and_ends_with_the_plugin_channel_or_account() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_account();
        record("A", account(), 1, "a.png", None);
        record("B", account(), 1, "b.png", Some(voice()));
        assert_eq!(owned("A", 1), ["a.png"]);
        assert_eq!(describe("A", 1, "a.png"), (true, None));
        assert!(!describe("A", 1, "b.png").0);
        assert_eq!(describe("B", 1, "b.png").1.unwrap()["waveform"], "AAEC");
        assert_eq!(describe("A", 2, "a.png"), (false, None));
        // A replacement with the same name changes the owner and drops the old metadata.
        record("A", account(), 1, "b.png", None);
        assert_eq!(describe("B", 1, "b.png"), (false, None));
        assert_eq!(take_owned("A").len(), 2);
        assert!(owned("A", 1).is_empty());
        record("B", account(), 3, "c.png", None);
        forget_file(3, "c.png");
        assert!(owned("B", 3).is_empty());
        record("B", account(), 3, "c.png", None);
        forget_channel(3);
        assert!(owned("B", 3).is_empty());
        record("B", account().wrapping_add(1), 4, "d.png", None);
        assert!(owned("B", 4).is_empty(), "another account's records are never live");
        clear_account();
    }

    #[test]
    fn settling_keeps_recent_rows_and_drops_files_that_left_the_tray() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_account();
        record("A", account(), 1, "here.png", None);
        record("A", account(), 1, "gone.png", None);
        settle(1, &["here.png"]);
        assert_eq!(owned("A", 1).len(), 2, "a just-staged row may not be drawn yet");
        ledger().iter_mut().for_each(|e| e.staged -= SETTLE);
        settle(1, &["here.png"]);
        assert_eq!(owned("A", 1), ["here.png"]);
        settle(2, &[]);
        assert_eq!(owned("A", 1), ["here.png"]);
        clear_account();
    }
}
