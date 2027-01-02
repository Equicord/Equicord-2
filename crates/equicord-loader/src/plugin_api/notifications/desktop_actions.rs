//! Desktop alerts can outlive a plugin, account or process. Their OS tag
//! must never route a previous run's alert to a recycled JS callback ID.
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::card::Click;
use crate::api::state;

const LIMIT: usize = 128;
const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

struct Entry {
    id: u64,
    tag: String,
    owner: Option<Box<str>>,
    account: u64,
    expires: Instant,
    click: Click,
}

static ACTIONS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn active() -> MutexGuard<'static, Vec<Entry>> {
    let mut actions = ACTIONS.lock().unwrap_or_else(|err| err.into_inner());
    let generation = state::account_generation();
    let now = Instant::now();
    actions.retain(|entry| entry.account == generation && now < entry.expires);
    actions
}

pub(super) fn register(id: u64, owner: Option<&str>, click: Click) -> bool {
    let account = state::account_generation();
    // Fit in both inline SharedString storage and a 16-character toast tag.
    let Ok(nonce) = getrandom::u64() else { return false };
    let tag = format!("eq{:014x}", nonce >> 8);
    let mut actions = active();
    if actions.iter().any(|entry| entry.tag == tag || entry.id == id) {
        return false;
    }
    if actions.len() >= LIMIT {
        actions.remove(0);
    }
    actions.push(Entry {
        id,
        tag,
        owner: owner.map(Into::into),
        account,
        expires: Instant::now() + LIFETIME,
        click,
    });
    true
}

pub(super) fn tag(id: u64) -> Option<String> {
    active()
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.tag.clone())
}

pub(super) fn take(tag: &[u8]) -> Option<(u64, Click)> {
    if tag.len() != 16 || !tag.starts_with(b"eq") {
        return None;
    }
    let mut actions = active();
    let index = actions.iter().position(|entry| entry.tag.as_bytes() == tag)?;
    let entry = actions.remove(index);
    Some((entry.id, entry.click))
}

pub(super) fn forget(id: u64) {
    active().retain(|entry| entry.id != id);
}

pub(super) fn extend_active(owner: &str, ids: &mut Vec<u64>) {
    ids.extend(
        active()
            .iter()
            .filter(|entry| entry.owner.as_deref() == Some(owner))
            .map(|entry| entry.id),
    );
}

pub(crate) fn release_owner(owner: &str) {
    active().retain(|entry| entry.owner.as_deref() != Some(owner));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_notification_tags_are_single_use_and_expire_with_the_owner_account_or_process() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::reset();
        assert!(register(1, Some("First"), Click::Plugin));
        assert!(register(2, Some("Second"), Click::Plugin));
        let first = tag(1).unwrap();
        let second = tag(2).unwrap();
        assert_eq!(first.len(), 16);
        assert!(take(b"equicord-1").is_none());
        assert!(take(&first.as_bytes()[..15]).is_none());
        release_owner("First");
        assert!(take(first.as_bytes()).is_none());
        assert!(matches!(take(second.as_bytes()), Some((2, Click::Plugin))));
        assert!(take(second.as_bytes()).is_none());
        assert!(register(1, Some("First"), Click::Plugin));
        assert!(take(first.as_bytes()).is_none());
        let replacement = tag(1).unwrap();
        state::reset();
        assert!(take(replacement.as_bytes()).is_none());
        for id in 1..=LIMIT as u64 + 1 {
            assert!(register(id, None, Click::Log));
        }
        assert!(tag(1).is_none());
        assert_eq!(active().len(), LIMIT);
        active()[0].expires = Instant::now();
        assert!(tag(2).is_none());
        state::reset();
        assert!(active().is_empty());
    }
}
