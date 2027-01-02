// Draft text can wait in the bridge queue across account changes or plugin
// reloads. Track each subscription separately so changing a selection handler
// cannot suppress a pending text change.
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::gateway;

pub(super) const TEXT: &str = "equicord:draft-change";
pub(super) const SELECTION: &str = "equicord:draft-selection";
pub(super) const COMPOSER: &str = "equicord:composer-change";

fn revision(event: &str) -> Option<&'static AtomicUsize> {
    static TEXT_REVISION: AtomicUsize = AtomicUsize::new(0);
    static SELECTION_REVISION: AtomicUsize = AtomicUsize::new(0);
    static COMPOSER_REVISION: AtomicUsize = AtomicUsize::new(0);
    match event {
        TEXT => Some(&TEXT_REVISION),
        SELECTION => Some(&SELECTION_REVISION),
        COMPOSER => Some(&COMPOSER_REVISION),
        _ => None,
    }
}

pub(crate) fn invalidate(event: &str) -> bool {
    let Some(revision) = revision(event) else { return false };
    revision.fetch_add(1, Ordering::Release);
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Listener<'a> {
    event: &'a str,
    account: usize,
    revision: usize,
}

impl<'a> Listener<'a> {
    pub(crate) fn capture(event: &'a str) -> Option<Self> {
        let revision = revision(event)?.load(Ordering::Acquire);
        let account = super::ACCOUNT.load(Ordering::Acquire);
        gateway::has_after(event).then_some(Self {
            event,
            account,
            revision,
        })
    }

    pub(crate) fn encode(&self, payload: &serde_json::Value) -> String {
        // Only the bridge worker unwraps this tuple. The event data stays
        // serialized until it reaches the JS context.
        serde_json::to_string(&(self.account, self.revision, payload)).expect("JSON values serialize")
    }

    pub(super) fn emit(self, account: usize, payload: &serde_json::Value) {
        if self.account == account {
            gateway::emit(self.event, &self.encode(payload));
        }
    }
}

pub(crate) fn delivery(event: &str, data: String) -> Option<String> {
    let Some(current) = revision(event) else {
        return Some(data);
    };
    let (account, captured, payload): (usize, usize, &serde_json::value::RawValue) =
        serde_json::from_str(&data).ok()?;
    (account == super::ACCOUNT.load(Ordering::Acquire) && captured == current.load(Ordering::Acquire))
        .then(|| payload.get().to_owned())
}
