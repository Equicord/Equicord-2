//! Queue a plugin action for its original Phoenix workspace.
use super::open_channel::{queue_navigation, update_workspace, workspace_accessory_id};
use crate::api::state;
use crate::plugins::{self, Plugin};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

// The app queue owns the only long-lived strong reference. If the workspace
// changes or scheduling fails, dropping the closure retires the request too.
static PENDING: Mutex<Vec<Weak<Ticket>>> = Mutex::new(Vec::new());
const MAX_PENDING: usize = 32;

pub(super) struct Ticket {
    owner: &'static Plugin,
    account: u64,
    deadline: Instant,
    active: AtomicBool,
}

impl Ticket {
    pub(super) fn for_owner(owner: &str) -> Option<Arc<Self>> {
        plugins::all()
            .into_iter()
            .find(|plugin| plugin.name == owner && plugin.enabled())
            .and_then(Self::reserve)
    }

    fn reserve(owner: &'static Plugin) -> Option<Arc<Self>> {
        let mut pending = PENDING.lock().ok()?;
        pending.retain(|ticket| ticket.strong_count() != 0);
        if pending.len() >= MAX_PENDING {
            return None;
        }
        let ticket = Arc::new(Self {
            owner,
            account: state::account_generation(),
            deadline: Instant::now() + Duration::from_secs(5),
            active: AtomicBool::new(true),
        });
        pending.push(Arc::downgrade(&ticket));
        Some(ticket)
    }

    pub(super) fn claim(&self, now: Instant) -> bool {
        self.owner.enabled()
            && self.account == state::account_generation()
            && self.deadline > now
            && self.active.swap(false, Ordering::AcqRel)
    }
}

pub(crate) fn release_owner(owner: &str) {
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    for ticket in pending.iter().filter_map(Weak::upgrade) {
        if ticket.owner.name == owner {
            ticket.active.store(false, Ordering::Release);
        }
    }
}

// A delayed settings or switcher request belongs to the window and
// workspace that queued it, even when the account remains the same.
pub(super) fn queue(owner: &str, mut run: impl FnMut(*mut c_void, *mut c_void, *mut c_void) + Send + 'static) -> bool {
    use crate::components::gpui::Gpui;
    use crate::plugin_api::composer;

    let window = Gpui::main_window();
    let workspace = workspace_accessory_id();
    if window == 0 || workspace == 0 {
        return false;
    }
    let Some(ticket) = Ticket::for_owner(owner) else {
        return false;
    };
    queue_navigation(move |app| {
        if !ticket.claim(Instant::now()) || window != Gpui::main_window()
            || workspace != workspace_accessory_id()
            // SAFETY: run_on_app supplies the current GPUI App before any entity lease.
            || !unsafe { composer::entity_available(app, workspace) }
        {
            return;
        }
        update_workspace(app, |workspace, cx| run(workspace, window as *mut c_void, cx));
    })
}

#[test]
fn window_action_rejects_late_or_released_requests_and_bounds_the_app_queue() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    static FIRST: Plugin = Plugin {
        name: "FirstSettings",
        required: true,
        ..Plugin::DEFAULT
    };
    static OTHER: Plugin = Plugin {
        name: "OtherSettings",
        required: true,
        ..Plugin::DEFAULT
    };

    let now = Instant::now();
    let old = Ticket::reserve(&FIRST).unwrap();
    let other = Ticket::reserve(&OTHER).unwrap();
    release_owner(FIRST.name);
    let fresh = Ticket::reserve(&FIRST).unwrap();
    assert!(!old.claim(now));
    assert!(other.claim(now));
    assert!(fresh.claim(now));
    assert!(!fresh.claim(now));
    drop((old, fresh, other));

    let expired = Ticket::reserve(&FIRST).unwrap();
    assert!(!expired.claim(expired.deadline));
    let switched = Ticket::reserve(&FIRST).unwrap();
    state::reset();
    assert!(!switched.claim(now));
    drop((expired, switched));

    let waiting: Vec<_> = (0..MAX_PENDING).map(|_| Ticket::reserve(&FIRST).unwrap()).collect();
    assert!(Ticket::reserve(&FIRST).is_none());
    drop(waiting);
    assert!(Ticket::reserve(&FIRST).is_some());
}
