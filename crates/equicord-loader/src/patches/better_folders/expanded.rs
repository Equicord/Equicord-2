//! Observe Phoenix's own preference read during RailModel reloads. The first
//! render, native menu, keyboard and pointer actions all use this same path.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::EXPANDED;
use crate::api::state;
use crate::utils::flow::{self, Holder, Value as Source};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::Op;
use crate::utils::{arguments, hook};

const PREFERENCE: &[u8] = b"guilds_bar.expanded_folders";
static LOAD: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image, reload: usize, client: usize) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(reload)?;
    let [_, (_, borrow), (site, load), ..] = image.branches(start, end, Callees::CALLS)[..] else {
        return None;
    };
    if client != borrow || image.only_caller(load)? != site {
        return None;
    }
    let (first, last) = image.function_bounds(load)?;
    if !flow::references(image, first, last).iter().any(|&(_, desc)| {
        image
            .slot(desc, Slots::InImage)
            .is_some_and(|name| image.read(name, PREFERENCE.len()) == Some(PREFERENCE))
    }) {
        return None;
    }
    arguments::forwards(image, load, 2).ok()?;
    // Require the client and a stack output pointer, then the exact pointer
    // and length words used to compute the end of the u64 slice.
    let mut output = None;
    flow::walk(image, start, end, |ins, state| {
        if ins.at == site
            && let Source::Stack(out) = state.argument(0)
            && state.argument(1) == Source::Returned(Some(client))
        {
            output = Some(out);
        } else if let Some(out) = output {
            if let Op::Index {
                base: Some(base),
                index,
                shift: 3,
                offset: 0,
                ..
            } = ins.op
            {
                let word = |offset| Source::Loaded {
                    from: Holder::Stack,
                    offset: out + offset,
                    size: 8,
                };
                return ControlFlow::Break(state.value(base) == word(8) && state.value(index) == word(16));
            }
            if matches!(ins.op, Op::Call(_)) {
                return ControlFlow::Break(false);
            }
        }
        ControlFlow::Continue(())
    })?
    .then_some((site, load))
}

pub(super) fn install(image: &Image, reload: usize, client: usize) -> Result<(), String> {
    let (site, load) = locate(image, reload, client).ok_or("rail expansion preference read not found")?;
    hook::replace_direct_call(image, site, load, observe as *const () as usize, || {
        LOAD.store(load, Ordering::Release);
        Ok(())
    })
}

#[derive(Default)]
struct Snapshot {
    generation: u64,
    ids: Option<BTreeSet<u64>>,
}

impl Snapshot {
    fn record(&mut self, generation: u64, ids: &[u64]) -> bool {
        let ids = ids.iter().copied().filter(|id| *id != 0).collect();
        if self.generation == generation && self.ids.as_ref() == Some(&ids) {
            return false;
        }
        self.generation = generation;
        self.ids = Some(ids);
        true
    }

    fn current(&self, generation: u64) -> Option<&BTreeSet<u64>> {
        self.ids.as_ref().filter(|_| self.generation == generation)
    }
}

// The writer cache also covers clients without the observer. Keep the last
// read separate so a write followed by its reload still reports the change.
static SNAPSHOT: Mutex<Snapshot> = Mutex::new(Snapshot {
    generation: 0,
    ids: None,
});

pub(super) fn clear_account() {
    let previous = std::mem::take(&mut *SNAPSHOT.lock().unwrap_or_else(|err| err.into_inner()));
    if previous.ids.is_some() {
        notify(state::account_generation(), Value::Null);
    }
}

// Home writes the preference outside a rail lease. Until the next read, a
// previous non-empty set can no longer answer membership or toggle requests.
pub(super) fn home_collapsed() {
    let mut snapshot = SNAPSHOT.lock().unwrap_or_else(|err| err.into_inner());
    if snapshot
        .current(state::account_generation())
        .is_some_and(|ids| !ids.is_empty())
    {
        snapshot.ids = None;
    }
}

pub(super) fn needs_refresh() -> bool {
    LOAD.load(Ordering::Acquire) != 0
        && SNAPSHOT
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .current(state::account_generation())
            .is_none()
}

pub(super) fn contains(id: u64) -> Option<bool> {
    SNAPSHOT
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .current(state::account_generation())
        .map(|ids| ids.contains(&id))
}

fn folder_ids(ids: &BTreeSet<u64>) -> Value {
    Value::Array(ids.iter().map(|id| Value::String((*id as i64).to_string())).collect())
}

pub(super) fn get() -> Value {
    SNAPSHOT
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .current(state::account_generation())
        .map_or(Value::Null, folder_ids)
}

fn record(generation: u64, ids: &[u64]) {
    let mut snapshot = SNAPSHOT.lock().unwrap_or_else(|err| err.into_inner());
    if generation != state::account_generation() {
        return;
    }
    let changed = snapshot.record(generation, ids);
    let Some(ids) = snapshot.current(generation) else {
        return;
    };
    EXPANDED.lock().unwrap_or_else(|err| err.into_inner()).clone_from(ids);
    if !changed {
        return;
    }
    let folder_ids = folder_ids(ids);
    drop(snapshot);
    notify(generation, folder_ids);
}

fn notify(generation: u64, ids: Value) {
    crate::bridge::dispatch_account_event("equicord:guild-folders-expanded", json!({"folderIds":ids}), generation);
}

type Load = extern "C-unwind" fn(*mut [usize; 3], *mut c_void) -> *mut [usize; 3];

extern "C-unwind" fn observe(out: *mut [usize; 3], client: *mut c_void) -> *mut [usize; 3] {
    let generation = state::account_generation();
    // SAFETY: the call site above supplies this output and borrowed client.
    let load: Load = unsafe { std::mem::transmute(LOAD.load(Ordering::Acquire)) };
    let result = load(out, client);
    let _ = std::panic::catch_unwind(|| {
        if result != out || out.is_null() {
            return;
        }
        // SAFETY: the native getter initialized the vector for its caller,
        // which has not yet moved or dropped it. Borrow the same u64 range.
        let [capacity, ptr, len] = unsafe { *out };
        if len > capacity || len > 4096 || ptr == 0 || !ptr.is_multiple_of(align_of::<u64>()) {
            return;
        }
        // SAFETY: the pointer and length were checked against the immediate consumer.
        let ids = unsafe { std::slice::from_raw_parts(ptr as *const u64, len) };
        record(generation, ids);
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_folders_track_startup_menu_collapse_and_account_switches() {
        let mut snapshot = Snapshot::default();
        assert_eq!(snapshot.current(1), None);
        let negative = (-4i64) as u64;
        assert!(snapshot.record(1, &[negative, 9, 0]));
        assert_eq!(folder_ids(snapshot.current(1).unwrap()), json!(["9", "-4"]));
        assert!(!snapshot.record(1, &[9, negative, 9]));
        assert!(snapshot.record(1, &[]));
        assert_eq!(folder_ids(snapshot.current(1).unwrap()), json!([]));
        assert_eq!(snapshot.current(2), None);
        assert!(snapshot.record(2, &[]));
    }

    #[test]
    fn expanded_folders_discard_late_native_reads_after_account_switch() {
        let _home = crate::api::settings_model::tests::Home::new("folder-expansion-account");
        let first = state::account_generation();
        record(first, &[(-5i64) as u64]);
        assert_eq!(get(), json!(["-5"]));
        home_collapsed();
        assert!(get().is_null());
        assert_eq!(contains((-5i64) as u64), None);
        record(first, &[]);
        home_collapsed();
        assert_eq!(get(), json!([]));
        record(first, &[7]);
        state::reset();
        assert!(get().is_null());
        record(first, &[7]);
        assert!(get().is_null());
        record(state::account_generation(), &[6]);
        record(first, &[7]);
        assert_eq!(get(), json!(["6"]));
        super::super::clear_account();
    }

    #[test]
    fn expanded_folders_locate_the_preference_consumed_by_rail_reload() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let folders = super::super::locate_better_folders(&image).unwrap();
        let site = image.only_caller(folders.collapse_all_guild_folders).unwrap();
        let (start, end) = image.function_bounds(site).unwrap();
        let calls = image.branches(start, end, Callees::CALLS);
        let at = calls.iter().position(|&(addr, _)| addr == site).unwrap();
        let client = calls[at - 1].1;
        let reload = calls[at + 1].1;
        let (site, load) = locate(&image, reload, client).unwrap();
        assert!(locate(&image, reload, folders.set_guild_folder_expanded).is_none());
        let mut pins = crate::utils::pins::Pins::open(&image, "better_folders_expanded");
        pins.address("read_expanded", load);
        pins.address("read_expanded_call", site);
    }
}
