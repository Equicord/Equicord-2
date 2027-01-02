//! A media frame can wait in the bridge queue through player turnover or a
//! plugin reload. Recheck the native identity once, and let each context
//! deliver only to handlers already registered when that frame was posted.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::api::state;
use crate::plugins::natives;

pub(crate) const AUDIO: &str = "equicord:audio-playback-ready";
pub(crate) const VIDEO: &str = "equicord:video-playback-ready";
pub(crate) const VOICE: &str = "equicord:voice-message-ready";

static SUBSCRIBED: AtomicU64 = AtomicU64::new(0);

pub(super) fn subscribe() -> u64 {
    SUBSCRIBED.fetch_add(1, Ordering::AcqRel) + 1
}

#[cfg(any(all(windows, target_arch = "x86_64"), all(test, feature = "quickjs")))]
pub(crate) fn emit(event: &str, account: u64, player: Value) {
    emit_ready(event, account, player, None);
}

#[cfg(any(all(windows, target_arch = "x86_64"), all(test, feature = "quickjs")))]
pub(crate) fn emit_ready(event: &str, account: u64, player: Value, rate_revision: Option<u64>) {
    let sequence = SUBSCRIBED.load(Ordering::Acquire);
    if account == state::account_generation() {
        let data =
            serde_json::to_string(&(account, sequence, rate_revision, player)).expect("playback values serialize");
        crate::api::gateway::emit(event, &data);
    }
}

pub(super) fn delivery(event: &str, data: String) -> Option<String> {
    if !matches!(event, AUDIO | VIDEO | VOICE) {
        return Some(data);
    }
    let (account, sequence, revision, previous): (u64, u64, Option<u64>, Value) = serde_json::from_str(&data).ok()?;
    if account != state::account_generation() {
        return None;
    }
    let id = previous["playerId"].as_str()?;
    let player = match revision {
        #[cfg(all(windows, target_arch = "x86_64"))]
        Some(revision) => crate::plugin_api::video_playback::ready_payload(event, &previous["playerId"], revision)?,
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        Some(_) => return None,
        None if event == VOICE => {
            let channel = previous["channelId"].as_str()?;
            let message = previous["messageId"].as_str()?;
            let live = natives::call("getVoiceMessagePlayback", &json!([channel, message])).ok()?;
            if live["channelId"] != channel || live["messageId"] != message || live["playing"] != true {
                return None;
            }
            live
        }
        None if event == AUDIO => natives::call("getAudioPlayback", &json!([id])).ok()?,
        None => natives::call("getVideoPlayback", &json!([id])).ok()?,
    };
    if event == VIDEO && player["surface"] != previous["surface"] {
        return None;
    }
    // A native rate change wins over a late plugin default. Position may advance.
    if player["playerId"] != id || player["rate"] != previous["rate"] || account != state::account_generation() {
        return None;
    }
    serde_json::to_string(&(sequence, player)).ok()
}
