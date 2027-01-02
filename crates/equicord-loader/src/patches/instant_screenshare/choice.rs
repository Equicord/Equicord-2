//! An explicit tile choice is valid for one fresh render of the bound
//! chooser. Only the GPUI thread ever holds the retained stock row.

use super::{CHOOSER, Destination, Live, request_owner, surface_hooks};
use crate::api::RequestScope;
use crate::plugins::natives;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

struct Callback {
    click: usize,
    release: usize,
}

static CALLBACK: OnceLock<Callback> = OnceLock::new();

pub(crate) fn install(click: usize, release: usize) {
    let _ = CALLBACK.set(Callback { click, release });
}

pub(super) struct Choice {
    id: String,
    scope: RequestScope,
    queued: Instant,
}

impl Choice {
    fn current(&self) -> bool {
        self.queued.elapsed() <= Duration::from_secs(2) && self.scope.active()
    }
}

pub(super) fn enable() {
    if CALLBACK.get().is_none() {
        return;
    }
    natives::register_scoped("selectCaptureSource", |args, scope| {
        let owner = request_owner(args)?;
        let key = args[0]["streamKey"].as_str().ok_or("Expected a stream key")?;
        let id = args[0]["sourceId"].as_str().ok_or("Expected a source ID")?;
        let Some(destination) = Destination::current() else {
            return Ok(false.into());
        };
        if key.len() > 128 || id.is_empty() || id.len() > 512 || !scope.active() {
            return Ok(false.into());
        }
        let live = Live::read(Some(key));
        let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = open.as_mut().filter(|c| {
            c.owner == owner
                && c.scope.same_owner(&scope)
                && c.key == key
                && c.destination == destination
                && c.check(&live).is_ok()
                && c.picker.is_some()
                && c.source_ids.as_ref().is_some_and(|ids| unique(ids, id).is_some())
                && !c.choice.as_ref().is_some_and(|choice| choice.current())
        }) else {
            return Ok(false.into());
        };
        let choice = Arc::new(Choice {
            id: id.to_owned(),
            scope,
            queued: Instant::now(),
        });
        c.choice = Some(choice.clone());
        drop(open);
        if surface_hooks::request_draw(destination.hwnd) {
            return Ok(true.into());
        }
        if let Some(c) = CHOOSER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            c.choice.take_if(|other| Arc::ptr_eq(other, &choice));
        }
        Ok(false.into())
    });
}

fn unique(ids: &[String], id: &str) -> Option<usize> {
    let mut indexes = ids.iter().enumerate().filter(|(_, item)| item.as_str() == id);
    let index = indexes.next()?.0;
    indexes.next().is_none().then_some(index)
}

struct Retained {
    choice: Arc<Choice>,
    row: *const u64,
    callback: &'static Callback,
}

impl Drop for Retained {
    fn drop(&mut self) {
        type Release = unsafe extern "C-unwind" fn(*mut *const u64);
        // SAFETY: the closure's drop slot releases one reference to this row.
        unsafe { std::mem::transmute::<usize, Release>(self.callback.release)(&mut self.row) };
    }
}

thread_local! {
    static READY: Cell<Option<Retained>> = const { Cell::new(None) };
}

pub(super) fn discard() {
    READY.set(None);
}

/// # Safety
/// Each row must be a live source Arc paired with its ID from this render.
pub(crate) unsafe fn rendered(picker: u64, rows: &[(String, *const u64)]) {
    let Some(callback) = CALLBACK.get() else { return };
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(c) = open.as_mut().filter(|c| c.picker == Some(picker)) else {
        return;
    };
    let Some(choice) = c.choice.as_ref() else { return };
    let Some(index) = c.source_ids.as_ref().and_then(|ids| unique(ids, &choice.id)) else {
        c.choice = None;
        return;
    };
    let Some((id, row)) = rows.get(index) else { return };
    if *id != choice.id || !choice.current() {
        return;
    }
    // SAFETY: the stock tile and callback both clone this exact Arc with a
    // locked increment at offset zero. The borrowed iterator keeps it live.
    let count = unsafe { &*row.cast::<AtomicUsize>() };
    if count
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (1..isize::MAX as usize).contains(&n).then(|| n + 1)
        })
        .is_err()
    {
        return;
    }
    let retained = Retained {
        choice: choice.clone(),
        row: *row,
        callback,
    };
    drop(open);
    READY.set(Some(retained));
}

/// # Safety
/// The frame is committed and the caller still borrows Window and App.
pub(super) unsafe fn after_draw(window: usize, app: usize, active: impl FnOnce() -> bool) {
    let Some(retained) = READY.take() else { return };
    let Some(destination) = Destination::current().filter(|d| d.window == window && active()) else {
        return;
    };
    let live = Live::read(super::chooser_key().as_deref());
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(c) = open.as_mut().filter(|c| {
        c.destination == destination
            && c.check(&live).is_ok()
            && c.source_ids
                .as_ref()
                .is_some_and(|ids| unique(ids, &retained.choice.id).is_some())
    }) else {
        return;
    };
    if c.choice
        .take_if(|choice| Arc::ptr_eq(choice, &retained.choice))
        .is_none()
        || !retained.choice.current()
    {
        return;
    }
    drop(open);
    type Click = unsafe extern "C-unwind" fn(*const *const u64, *mut c_void, *mut c_void);
    // SAFETY: the stock click takes a borrowed Arc, Window and App. The
    // retained reference spans this call including a synchronous dismissal.
    unsafe {
        std::mem::transmute::<usize, Click>(retained.callback.click)(
            &retained.row,
            window as *mut c_void,
            app as *mut c_void,
        )
    };
}

#[test]
fn only_an_unambiguous_rendered_id_can_be_chosen() {
    let ids = ["window:1", "window:10", "window:1"].map(str::to_owned);
    assert_eq!(unique(&ids, "window:10"), Some(1));
    assert_eq!(unique(&ids, "window:1"), None);
    assert_eq!(unique(&ids, "window:2"), None);
}
