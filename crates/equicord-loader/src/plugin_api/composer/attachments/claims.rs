// Removing a file is asynchronous. A queued action belongs to the plugin
// that requested it and may only consume the same native tray row once.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::super::{ACCOUNT, Composer, MOST_EDITS};
use crate::api::RequestScope;

const LIMIT: Duration = Duration::from_secs(10);
static NEXT: AtomicU64 = AtomicU64::new(1);
static REQUESTS: Mutex<Vec<Request>> = Mutex::new(Vec::new());

struct Request {
    token: u64,
    owner: String,
    channel: u64,
    key: u64,
    account: usize,
    scope: RequestScope,
    deadline: Instant,
}

impl Request {
    fn active(&self, now: Instant) -> bool {
        now < self.deadline && self.account == ACCOUNT.load(Ordering::Acquire) && self.scope.active()
    }
}

pub(super) struct Ticket(u64);

impl Ticket {
    pub(super) fn reserve(owner: &str, composer: Composer, key: u64, scope: RequestScope) -> Option<Self> {
        let mut requests = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        requests.retain(|request| request.active(now));
        if owner.is_empty()
            || !scope.active()
            || composer.account != ACCOUNT.load(Ordering::Acquire)
            || requests.len() >= MOST_EDITS
            || requests
                .iter()
                .any(|request| request.channel == composer.channel && request.key == key)
        {
            return None;
        }
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        requests.push(Request {
            token,
            owner: owner.to_owned(),
            channel: composer.channel,
            key,
            account: composer.account,
            scope,
            deadline: now + LIMIT,
        });
        Some(Self(token))
    }

    fn take(&self) -> Option<Request> {
        let mut requests = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
        let index = requests.iter().position(|request| request.token == self.0)?;
        Some(requests.swap_remove(index))
    }

    pub(super) fn claim(&self) -> bool {
        // The plugin can stop while Phoenix resolves the current tray.
        self.take().is_some_and(|request| request.active(Instant::now()))
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        // Also release a rejected queue entry or a skipped entity update.
        self.take();
    }
}

pub(in crate::plugin_api::composer) fn release_owner(owner: &str) {
    REQUESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|request| request.owner != owner);
}

pub(in crate::plugin_api::composer) fn forget_channel(channel: u64) {
    REQUESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|request| request.channel != channel);
}

pub(in crate::plugin_api::composer) fn clear_account() {
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_api::composer::owner::Owner;

    fn editor(channel: u64) -> Composer {
        Composer {
            account: ACCOUNT.load(Ordering::Acquire),
            channel,
            mount: 1,
            view: [1; 4],
            handle: [2; 4],
            owner: Some(Owner::Main),
            window: 3,
        }
    }

    #[test]
    fn staged_removals_recheck_the_lease_after_reading_the_tray_and_before_deduplication() {
        use std::sync::Arc;

        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let pane = editor(1);
        let lease = Arc::new(());
        let old = RequestScope::plugin(&lease);
        let reading = Ticket::reserve("Owner", pane, 0, old.clone()).unwrap();
        let queued = Ticket::reserve("Owner", pane, 1, old.clone()).unwrap();
        drop(lease);
        assert!(!reading.claim());
        let fresh = Arc::new(());
        let next = Ticket::reserve("Owner", pane, 1, RequestScope::plugin(&fresh)).unwrap();
        assert!(Ticket::reserve("Owner", pane, 0, old).is_none());
        assert!(!queued.claim());
        assert!(next.claim());
        assert!(!next.claim());
    }

    #[test]
    fn staged_removals_are_single_use_and_cancel_on_unload_close_expiry_or_account_change() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let first = editor(1);
        let second = editor(2);
        let reserve = |owner, pane, key| Ticket::reserve(owner, pane, key, RequestScope::account());
        assert!(reserve("", first, 0).is_none());
        let old = reserve("A", first, 0).unwrap();
        let other = reserve("B", second, 0).unwrap();
        assert!(reserve("B", first, 0).is_none());
        release_owner("A");
        let reloaded = reserve("A", first, 0).unwrap();
        assert!(!old.claim());
        forget_channel(1);
        assert!(!reloaded.claim());
        assert!(other.claim());
        assert!(!other.claim());
        drop(reserve("A", first, 0).unwrap());
        let expired = reserve("A", first, 0).unwrap();
        REQUESTS.lock().unwrap()[0].deadline = Instant::now();
        assert!(!expired.claim());
        let stale = reserve("A", first, 0).unwrap();
        clear_account();
        assert!(!stale.claim());
        let previous = Composer {
            account: first.account.wrapping_sub(1),
            ..first
        };
        assert!(reserve("A", previous, 0).is_none());
    }
}
