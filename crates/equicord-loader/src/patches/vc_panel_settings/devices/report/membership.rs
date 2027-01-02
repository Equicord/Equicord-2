//! Account-bound Windows device access. A raw report may be cached and may omit
//! synthetic menu entries. Membership says nothing about selection. The menu's
//! own normalizer supplies the default row and the checked device.
use std::cell::Cell;
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering, fence};

use super::{EXTENT, Report};
use crate::api::{RequestScope, state};
use crate::patches::locate::{x86_body, x86_code, x86_entry};
use crate::plugin_api::streamer_mode;
use crate::utils::image::Image;
use iced_x86::{Mnemonic, Register};
use serde_json::{Value, json};

type Resolve = unsafe extern "C-unwind" fn(u64, u64, *mut c_void) -> *mut c_void;
type Provider = unsafe extern "C-unwind" fn(*mut Storage, *const *mut AtomicUsize) -> *mut Storage;
type Release = unsafe extern "C-unwind" fn(*mut Storage);
type LastOwner = unsafe extern "C-unwind" fn(*mut *mut AtomicUsize);
type Choose = unsafe extern "C-unwind" fn(u8, *mut [usize; 3], *const [usize; 4], *mut c_void);
type DropId = unsafe extern "C-unwind" fn(*mut [usize; 3]);
type Normalize =
    unsafe extern "C-unwind" fn(*mut Normalized, u32, *const *mut AtomicUsize, *const Storage) -> *mut Normalized;
type ReleaseNormalized = unsafe extern "C-unwind" fn(*mut Normalized);

/// The normalizer's result: the 144-byte menu rows, then the optional
/// selected ID. An absent ID has capacity `usize::MAX`.
#[repr(C)]
struct Normalized {
    rows: Descriptor,
    selected: Descriptor,
}

const ROW: usize = 144;
const VIDEO: u8 = 2;

#[repr(C, align(8))]
struct Storage([MaybeUninit<u8>; EXTENT as usize]);

struct Access {
    report: Report,
    resolve: Resolve,
    read: Provider,
    release: Release,
    last_owner: LastOwner,
    selector: Option<(Choose, DropId)>,
    normalizer: Option<(Normalize, ReleaseNormalized)>,
}

static ACCESS: OnceLock<Access> = OnceLock::new();

fn locate(image: &Image) -> Option<Access> {
    if !image
        .build()
        .is_ok_and(|id| id.ends_with("-cd130163-21f0d000-21f0b8cc"))
    {
        return None;
    }
    let open = super::super::PICKER.get()?.open;
    let helper = streamer_mode::account_key_helper()?;
    let resolver = super::super::rows::action::account_resolver(image, open, helper)?;
    let selector = super::super::rows::action::selection_adapter(image, open, helper)
        .filter(|proof| proof.account_resolver == resolver);
    let report = super::locate(image, open)?;
    let normalizer = super::normalize::locate(image, open);
    let store = report.controller.store;
    let accessor = x86_code(image, store, store + 12);
    let release = x86_entry(image, report.client_release, 1).ok()?;
    let (_, body) = x86_body(image, release)?;
    // The controller returns the address of the strong pointer cell. Only
    // the native last-owner path drops the payload and releases the weak ref.
    if accessor.first()?.memory_displacement64() != 32
        || accessor.first()?.memory_index() != Register::None
        || image.function_start(report.engine) != Some(report.engine)
        || !body.windows(3).any(|p| {
            p[0].op0_register() == Register::RAX
                && super::load(&p[0], Register::RCX, 0)
                && super::store(&p[1], Register::RBP, p[1].memory_displacement64())
                && p[1].op1_register() == Register::RAX
                && p[2].mnemonic() == Mnemonic::Lea
                && p[2].op0_register() == Register::RCX
                && super::load(&p[2], Register::RAX, 16)
        })
        || !body
            .iter()
            .any(|i| i.has_lock_prefix() && i.mnemonic() == Mnemonic::Dec && super::store(i, Register::RCX, 8))
    {
        return None;
    }
    // SAFETY: the reviewed PE and typed call chains above verify the ABI
    // for each address. No function is called while installing the locators.
    unsafe {
        Some(Access {
            resolve: std::mem::transmute::<usize, Resolve>(resolver),
            read: std::mem::transmute::<usize, Provider>(report.provider),
            release: std::mem::transmute::<usize, Release>(report.release),
            last_owner: std::mem::transmute::<usize, LastOwner>(release),
            selector: selector.map(|proof| {
                (
                    std::mem::transmute::<usize, Choose>(proof.adapter),
                    std::mem::transmute::<usize, DropId>(proof.drop_device_id),
                )
            }),
            normalizer: normalizer.map(|found| {
                (
                    std::mem::transmute::<usize, Normalize>(found.normalize),
                    std::mem::transmute::<usize, ReleaseNormalized>(found.release),
                )
            }),
            report,
        })
    }
}

pub(crate) fn install_membership(image: &Image) -> String {
    let Some(access) = locate(image) else {
        return "voice device membership unavailable".into();
    };
    if ACCESS.set(access).is_err() {
        return "voice device membership already installed".into();
    }
    let access = ACCESS.get();
    format!(
        "voice device membership ready (selection witness={}, normalizer={})",
        access.is_some_and(|access| access.selector.is_some()),
        access.is_some_and(|access| access.normalizer.is_some())
    )
}

struct Client {
    header: *mut AtomicUsize,
    last_owner: LastOwner,
}

fn retain(strong: &AtomicUsize) -> bool {
    strong
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (1..isize::MAX as usize).contains(&n).then(|| n + 1)
        })
        .is_ok()
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: this guard owns exactly one strong ref. Phoenix takes
        // the address of its local pointer cell only on the final release.
        unsafe {
            if (*self.header).fetch_sub(1, Ordering::Release) == 1 {
                fence(Ordering::Acquire);
                (self.last_owner)(&raw mut self.header);
            }
        }
    }
}

struct Snapshot<'a> {
    storage: &'a mut Storage,
    release: Release,
    client: *const *mut AtomicUsize,
    normalizer: Option<(Normalize, ReleaseNormalized)>,
}

/// Owns one normalizer result until the native destructor runs.
struct Menu {
    out: MaybeUninit<Normalized>,
    release: ReleaseNormalized,
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: the normalizer returned normally into this exact buffer.
        unsafe { (self.release)(self.out.as_mut_ptr()) };
    }
}

/// The native device menu for one kind: its rows in order and the ID it checks.
struct MenuState {
    rows: Vec<(String, String)>,
    selected: Option<String>,
}

impl Drop for Snapshot<'_> {
    fn drop(&mut self) {
        // SAFETY: the provider returned normally into this exact buffer.
        unsafe { (self.release)(self.storage) };
    }
}

#[repr(C)]
struct Descriptor {
    cap: usize,
    data: *const u8,
    len: usize,
}

impl Descriptor {
    fn valid(&self, stride: usize, max: usize) -> bool {
        !self.data.is_null()
            && self.len <= max
            && self.len <= self.cap
            && self.cap <= isize::MAX as usize / stride
            && self.data.addr().checked_add(self.cap * stride).is_some()
    }
}

const MAX_ID: usize = 4096;

impl Snapshot<'_> {
    fn rows(&self, kind: u8) -> Option<&Descriptor> {
        // The report keeps one vector per kind, 24 bytes apart.
        let offset = match kind {
            0 => 64,
            1 => 88,
            VIDEO => 112,
            _ => return None,
        };
        // SAFETY: only the initialized vector header is read. The provider
        // owns this storage until the guard calls the matching destructor.
        let rows = unsafe { &*self.storage.0.as_ptr().add(offset).cast::<Descriptor>() };
        (rows.valid(48, 1024) && rows.data.cast::<Descriptor>().is_aligned()).then_some(rows)
    }

    fn inspect(&self, kind: u8, id: Option<&str>) -> Option<bool> {
        let rows = self.rows(kind)?;
        let mut matched = false;
        for index in 0..rows.len {
            // SAFETY: the menu's report walker and native pair destructor
            // agree on 48-byte records and an owned first String. The second
            // field is the display name and is never read here.
            let key = unsafe { &*rows.data.add(index * 48).cast::<Descriptor>() };
            if !key.valid(1, MAX_ID) || key.len == 0 {
                return None;
            }
            // SAFETY: the native String is live under the report borrow.
            let bytes = unsafe { std::slice::from_raw_parts(key.data, key.len) };
            let value = std::str::from_utf8(bytes).ok()?;
            if id == Some(value) {
                if matched {
                    return None;
                }
                matched = true;
            }
        }
        Some(if id.is_some() { matched } else { rows.len != 0 })
    }

    fn entries(&self, kind: u8) -> Option<Vec<(&str, &str)>> {
        let rows = self.rows(kind)?;
        let mut entries = Vec::with_capacity(rows.len);
        let mut ids = std::collections::HashSet::with_capacity(rows.len);
        for index in 0..rows.len {
            // SAFETY: both fields are initialized native Strings in the live row.
            let [id, name] = unsafe { &*rows.data.add(index * 48).cast::<[Descriptor; 2]>() };
            let id = unsafe { Self::text(id) }?;
            let label = unsafe { Self::text(name) }?;
            if id.is_empty() || id.contains('\0') || !ids.insert(id) {
                return None;
            }
            entries.push((id, label));
        }
        Some(entries)
    }

    /// The field is initialized and lives as long as the snapshot.
    unsafe fn text(field: &Descriptor) -> Option<&str> {
        if !field.valid(1, MAX_ID) {
            return None;
        }
        // SAFETY: the caller supplies an owned report String.
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(field.data, field.len) }).ok()
    }

    /// The menu checks the normalized ID, which can differ from the stored
    /// preference. Only audio menus include a native "default" entry.
    fn menu(&self, kind: u8) -> Option<MenuState> {
        let (normalize, release) = self.normalizer?;
        if kind > VIDEO {
            return None;
        }
        let mut menu = Menu {
            out: MaybeUninit::uninit(),
            release,
        };
        let out = menu.out.as_mut_ptr();
        let storage = std::ptr::from_ref::<Storage>(self.storage);
        // SAFETY: the locator proved the four-argument Win64 entry and its
        // kind-indexed reads for all three kinds. It borrows the retained client
        // cell and the live report exactly as the stock menu builder does.
        // Never drop the result if the call unwinds before returning.
        let returned = unsafe { normalize(out, u32::from(kind), self.client, storage) };
        if returned != out {
            std::mem::forget(menu);
            return None;
        }
        // SAFETY: the normalizer initialized the result it returned.
        let result = unsafe { menu.out.assume_init_ref() };
        if !result.rows.valid(ROW, 1024) || !result.rows.data.cast::<Descriptor>().is_aligned() {
            return None;
        }
        let mut rows = Vec::with_capacity(result.rows.len);
        let mut ids = std::collections::HashSet::with_capacity(result.rows.len);
        for index in 0..result.rows.len {
            // SAFETY: each normalized row starts with its owned ID and label
            // Strings. The native row builder clones these two for the menu.
            let [id, label] = unsafe { &*result.rows.data.add(index * ROW).cast::<[Descriptor; 2]>() };
            let id = unsafe { Self::text(id) }?;
            let label = unsafe { Self::text(label) }?;
            if id.is_empty() || id.contains('\0') || !ids.insert(id) {
                return None;
            }
            rows.push((id.to_owned(), label.to_owned()));
        }
        let selected = match result.selected.cap {
            usize::MAX => None,
            // SAFETY: a present selected ID is an owned String in the result.
            _ => Some(unsafe { Self::text(&result.selected) }?.to_owned()),
        };
        drop(menu);
        Some(MenuState { rows, selected })
    }

    fn menu_offers(&self, kind: u8, id: &str) -> Option<bool> {
        Some(self.menu(kind)?.rows.iter().any(|(row, _)| row == id))
    }

    fn menu_state(&self, kind: u8) -> Option<Value> {
        let menu = self.menu(kind)?;
        let devices: Vec<_> = menu
            .rows
            .iter()
            .map(|(id, label)| json!({ "id": id, "label": label }))
            .collect();
        Some(json!({ "devices": devices, "selected": menu.selected }))
    }

    fn state(&self) -> Option<Value> {
        Some(json!({ "input": self.menu_state(0)?, "output": self.menu_state(1)? }))
    }

    fn video_listing(&self) -> Option<Value> {
        let entries = self.entries(VIDEO)?;
        Some(Value::Array(
            entries
                .into_iter()
                .map(|(id, label)| json!({ "id": id, "label": label }))
                .collect(),
        ))
    }

    fn listing(&self) -> Option<Value> {
        let list = |kind| {
            self.entries(kind).map(|entries| {
                entries
                    .into_iter()
                    .map(|(id, label)| json!({ "id": id, "label": label }))
                    .collect::<Vec<_>>()
            })
        };
        Some(json!({ "input": list(0)?, "output": list(1)? }))
    }
}

struct Turn;
thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

impl Drop for Turn {
    fn drop(&mut self) {
        BUSY.set(false);
    }
}

impl Access {
    unsafe fn client(
        &self,
        app: *mut c_void,
        key: (u64, u64),
        active: impl FnOnce() -> bool,
    ) -> Option<*mut AtomicUsize> {
        // SAFETY: this synchronous App turn supplies both lookups. The
        // resolver tests both words and returns null for a stale account.
        let service = unsafe { (self.resolve)(key.0, key.1, app) };
        if service.is_null() {
            return None;
        }
        // SAFETY: the optional controller lookup borrows the same live App.
        let cell = unsafe { self.report.controller.voice_store(app, active)? };
        if cell != service.wrapping_byte_add(32) || !cell.cast::<*mut AtomicUsize>().is_aligned() {
            return None;
        }
        // SAFETY: the native account owns this cell throughout the lookup.
        let header = unsafe { cell.cast::<*mut AtomicUsize>().read() };
        (!header.is_null() && header.is_aligned()).then_some(header)
    }
}

unsafe fn query<T, R>(
    app: *mut c_void,
    scope: &RequestScope,
    inspect: impl FnOnce(&Snapshot<'_>) -> Option<T>,
    finish: impl FnOnce(&Access, T, &dyn Fn() -> bool) -> Option<R>,
) -> Option<R> {
    if app.is_null() || !scope.active() || BUSY.replace(true) {
        return None;
    }
    let _turn = Turn;
    let access = ACCESS.get()?;
    let session = state::profile_session(None)?;
    let active = || scope.active() && state::profile_session(None) == Some(session);
    let key = streamer_mode::account(app)?;
    // SAFETY: the caller supplies an exclusive GPUI App turn. No dispatch
    // or other host call can intervene between the lookup and the retain.
    let header = unsafe { access.client(app, key, active)? };
    // SAFETY: the controller still holds its strong reference.
    if !retain(unsafe { &*header }) {
        return None;
    }
    let client = Client {
        header,
        last_owner: access.last_owner,
    };
    let mut storage = Storage([MaybeUninit::uninit(); EXTENT as usize]);
    let out = &raw mut storage;
    // SAFETY: native menu passes the retained cell by address. Never drop
    // the result if the provider unwinds before returning.
    let returned = unsafe { (access.read)(out, &raw const client.header) };
    if returned != out {
        return None;
    }
    let snapshot = Snapshot {
        storage: &mut storage,
        release: access.release,
        client: &raw const client.header,
        normalizer: access.normalizer,
    };
    let value = inspect(&snapshot)?;
    drop(snapshot);
    let current = || {
        active() && streamer_mode::account(app) == Some(key)
            // SAFETY: the retained client prevents reuse during this App turn.
            && unsafe { access.client(app, key, active) } == Some(header) && active()
    };
    if !current() {
        return None;
    }
    finish(access, value, &current)
}

unsafe fn choose(access: &Access, app: *mut c_void, kind: u8, id: &str, current: &dyn Fn() -> bool) -> Option<bool> {
    let (choose, drop_id) = access.selector?;
    // SAFETY: use Phoenix's allocator and transfer only a verified device ID.
    let mut owned = unsafe { crate::patches::gateway::alloc_phoenix_string(id)? };
    if !current() {
        // SAFETY: the ID has not yet been transferred to the native task.
        unsafe { drop_id(&mut owned) };
        return None;
    }
    // SAFETY: the native task takes the ID. The locator verifies that both
    // null analytics pointers skip analytics and are never dropped.
    unsafe { choose(kind, &mut owned, &[0; 4], app) };
    Some(true)
}

/// # Safety
/// The caller supplies the live App on the GPUI thread.
pub(crate) unsafe fn list_on_app(app: *mut c_void, scope: &RequestScope) -> Option<Value> {
    // SAFETY: the result is copied while the native report remains owned.
    unsafe { query(app, scope, |report| report.listing(), |_, value, _| Some(value)) }
}

/// The normalized input and output menus: rows with the native default entry,
/// and the ID each menu checks.
///
/// # Safety
/// The caller supplies the live App on the GPUI thread.
pub(crate) unsafe fn state_on_app(app: *mut c_void, scope: &RequestScope) -> Option<Value> {
    // SAFETY: the result is copied while the native report and client are owned.
    unsafe { query(app, scope, |report| report.state(), |_, value, _| Some(value)) }
}

/// Camera menu entries and the native selected ID from the same snapshot.
///
/// # Safety
/// The caller supplies the live App on the GPUI thread.
pub(crate) unsafe fn video_state_on_app(app: *mut c_void, scope: &RequestScope) -> Option<Value> {
    // SAFETY: the result is copied while the native report and client are owned.
    unsafe { query(app, scope, |report| report.menu_state(VIDEO), |_, value, _| Some(value)) }
}

/// Camera entries from the same account report. No default row exists for
/// cameras and their selected state is not read here.
///
/// # Safety
/// The caller supplies the live App on the GPUI thread.
pub(crate) unsafe fn video_list_on_app(app: *mut c_void, scope: &RequestScope) -> Option<Value> {
    // SAFETY: the result is copied while the native report remains owned.
    unsafe { query(app, scope, |report| report.video_listing(), |_, value, _| Some(value)) }
}

/// Kinds 0 and 1 accept a raw report ID or a normalized menu row such as the
/// native default. Kind 2 accepts only a raw camera report ID.
///
/// # Safety
/// The caller supplies the live App on the GPUI thread.
pub(crate) unsafe fn select_id_on_app(app: *mut c_void, kind: u8, id: &str, scope: &RequestScope) -> Option<bool> {
    if kind > VIDEO || id.is_empty() || id.len() > MAX_ID || id.contains('\0') {
        return None;
    }
    // SAFETY: validate exact membership in one scoped App turn before transferring the ID.
    unsafe {
        query(
            app,
            scope,
            |report| match report.inspect(kind, Some(id))? {
                true => Some(true),
                false if kind == VIDEO => Some(false),
                false => Some(report.menu_offers(kind, id).unwrap_or(false)),
            },
            |access, offered, current| {
                if !offered {
                    return Some(false);
                }
                choose(access, app, kind, id, current)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_retain_rejects_dead_or_overflowing_owners() {
        for count in [0, isize::MAX as usize, usize::MAX] {
            let strong = AtomicUsize::new(count);
            assert!(!retain(&strong));
            assert_eq!(strong.load(Ordering::Relaxed), count);
        }
        let strong = AtomicUsize::new(1);
        assert!(retain(&strong));
        assert_eq!(strong.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn report_rejects_unbounded_or_inconsistent_vectors() {
        let mut rows = Descriptor {
            cap: 2,
            data: std::ptr::dangling::<u8>(),
            len: 1,
        };
        assert!(rows.valid(48, 1024));
        rows.len = 3;
        assert!(!rows.valid(48, 1024));
        rows.len = 1;
        rows.cap = usize::MAX;
        assert!(!rows.valid(48, 1024));
    }
}
