//! Open the sharing account's native stream menu. The same Phoenix button
//! starts Go Live when idle, so require its native active key before dispatch.

use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Mnemonic, OpKind, Register};

use super::PANEL;
use super::devices::{WORKSPACE, addresses, store};
use crate::api::state;
use crate::components::gpui::Gpui;
use crate::patches::locate::{functions_referencing, x86_body, x86_code, x86_entry, x86_has_immediate};
use crate::patches::open_channel;
use crate::plugin_api::composer;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

struct Menu {
    open: usize,
    update: usize,
    active: usize,
    release: usize,
}

static MENU: OnceLock<Menu> = OnceLock::new();

// Follow the menu's FnMut slot to the wrapper that upgrades a weak workspace
// and updates it with the native click point and window captured together.
fn wrapper(image: &Image, callback: usize) -> Option<(usize, usize)> {
    let (_, code) = x86_body(image, callback)?;
    if !code.windows(2).any(|pair| {
        pair.iter().enumerate().all(|(i, ins)| {
            ins.mnemonic() == Mnemonic::Movss
                && ins.op1_kind() == OpKind::Memory
                && ins.memory_base() == pair[0].memory_base()
                && ins.memory_displacement64() == (i * 4) as u64
        })
    }) {
        return None;
    }
    let mut matches = Vec::new();
    for slot in image.pointer_refs(callback) {
        let table = slot.checked_sub(32)?;
        if image.read_uint(table + 8, 8) != Some(24) || image.read_uint(table + 16, 8) != Some(8) {
            continue;
        }
        for site in image.lea_refs(table) {
            let Some(((open, _), code)) = x86_body(image, site) else {
                continue;
            };
            if addresses(&code).any(|at| image.read(at, WORKSPACE.len()) == Some(WORKSPACE))
                && let [_, update, _, _] = image.callees(open, Callees::CALLS)[..]
            {
                matches.push((open, update));
            }
        }
    }
    let [only] = matches[..] else { return None };
    Some(only)
}

// The panel controls use the same optional voice service and its borrowed
// store. The infallible context wrapper is only safe after checking the service.
pub(super) struct Controller {
    pub(super) context: usize,
    pub(super) store: usize,
}

impl Controller {
    pub(super) fn locate(image: &Image, context: usize, store: usize) -> Result<Self, String> {
        let [get, ..] = image.callees(context, Callees::CALLS)[..] else {
            return Err("stream service unavailable".into());
        };
        let code = x86_code(image, store, store + 12);
        if !matches!(&code[..], [load, ret, ..] if load.mnemonic() == Mnemonic::Lea
            && load.op0_register() == Register::RAX && load.memory_base() == Register::RCX
            && ret.mnemonic() == Mnemonic::Ret)
        {
            return Err("stream store accessor missing".into());
        }
        arguments::forwards_leaf(image, store, 1).map_err(|err| err.describe("stream settings store"))?;
        Ok(Self {
            context: x86_entry(image, get, 1)?,
            store,
        })
    }

    pub(super) unsafe fn current(&self, app: *mut c_void) -> Option<*mut c_void> {
        // SAFETY: the render or click supplies a live GPUI app. Stream
        // controls additionally require the account's exact stream key.
        unsafe { self.voice_store(app, || sharing(app)) }
    }

    pub(super) unsafe fn voice_store(&self, app: *mut c_void, active: impl FnOnce() -> bool) -> Option<*mut c_void> {
        type Get = unsafe extern "C-unwind" fn(*mut c_void) -> *mut c_void;
        // SAFETY: the caller supplies the current app. Resolve the optional
        // service before invoking the caller's account or stream check.
        unsafe {
            let context: Get = std::mem::transmute(self.context);
            let service = context(app);
            if service.is_null() || !active() {
                return None;
            }
            let store: Get = std::mem::transmute(self.store);
            let receiver = store(service);
            (!receiver.is_null()).then_some(receiver)
        }
    }
}

// The getter returns either a three-word stream key or the missing-key tag.
// Both its inactive branch and the menu release that key with the same function.
fn active_key(image: &Image, active: usize) -> bool {
    let Some((_, code)) = x86_body(image, active) else {
        return false;
    };
    let [_, _, key, ..] = image.callees(active, Callees::CALLS)[..] else {
        return false;
    };
    // The formatter supplies a String in both guild and private calls.
    let formats = image.callees(key, Callees::CALLS).into_iter().any(|target| {
        let Some((_, code)) = x86_body(image, target) else {
            return false;
        };
        [b"guild:".as_slice(), b"call:"]
            .into_iter()
            .all(|prefix| addresses(&code).any(|at| image.read(at + 1, prefix.len()) == Some(prefix)))
    });
    if !formats {
        return false;
    }
    let Some(dest) = code
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Mov && i.op1_register() == iced_x86::Register::RCX)
        .map(iced_x86::Instruction::op0_register)
    else {
        return false;
    };
    code.iter()
        .any(|i| store(i, dest, 0) && i.mnemonic() == Mnemonic::Movups)
        && code.iter().any(|i| store(i, dest, 16) && i.mnemonic() == Mnemonic::Mov)
        && code.iter().any(|i| store(i, dest, 0) && x86_has_immediate(i, u64::MAX))
}

fn locate(image: &Image) -> Result<Menu, String> {
    let ops = image.functions_in_file(b"voice/stream_ops.rs");
    let panels = image.functions_in_file(b"voice/stream_panel.rs");
    let mut menus = Vec::new();
    for callback in functions_referencing(image, b"manage-streams") {
        let Some((open, update)) = wrapper(image, callback) else {
            continue;
        };
        let callback_calls = image.callees(callback, Callees::CALLS);
        for &status in &callback_calls {
            let calls = image.callees(status, Callees::CALLS);
            let [active, _, streams, ..] = calls[..] else { continue };
            if !panels.iter().any(|&(start, _)| start == streams) || !active_key(image, active) {
                continue;
            }
            let active_calls = image.callees(active, Callees::CALLS);
            if !ops.iter().any(|(start, _)| active_calls.contains(start)) {
                continue;
            }
            let mut releases = active_calls
                .into_iter()
                .filter(|at| calls.contains(at) && callback_calls.contains(at));
            if let Some(release) = releases.next()
                && releases.next().is_none()
            {
                menus.push(Menu {
                    open: x86_entry(image, open, 4)?,
                    update,
                    active: x86_entry(image, active, 2)?,
                    release: x86_entry(image, release, 1)?,
                });
            }
        }
    }
    let [menu]: [Menu; 1] = menus
        .try_into()
        .map_err(|_: Vec<Menu>| "stream menu or active key not unique")?;
    Ok(menu)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    MENU.set(locate(image)?)
        .map_err(|_| "stream menu already installed".to_owned())
}

pub(super) fn available() -> bool {
    MENU.get()
        .is_some_and(|menu| Some(menu.update) == open_channel::update_entity())
        && Gpui::clicks_ready()
}

/// Only call this from a live native click. The native key is owned and
/// released here, so neither a stale gateway flag nor a different account's
/// active capture can authorize changes.
pub(super) unsafe fn sharing(app: *mut c_void) -> bool {
    // SAFETY: the caller holds the live GPUI app throughout this query.
    MENU.get().is_some_and(|menu| unsafe { menu.sharing(app) })
}

type Active = unsafe extern "C-unwind" fn(*mut [usize; 3], *mut c_void) -> *mut [usize; 3];
type Release = unsafe extern "C-unwind" fn(*mut [usize; 3]);
type Open = unsafe extern "C-unwind" fn(&[u64; 4], *mut c_void, *mut c_void, &[f32; 2]);

impl Menu {
    unsafe fn sharing(&self, app: *mut c_void) -> bool {
        let mut key = [usize::MAX, 0, 0];
        // SAFETY: locate verifies the three-word result and matching destructor.
        // The key never leaves GPUI or passes through the Rust allocator.
        unsafe {
            let get: Active = std::mem::transmute(self.active);
            get(&raw mut key, app);
            if key[0] == usize::MAX {
                return false;
            }
            let [capacity, data, len] = key;
            // Three decimal u64 IDs, two separators and the guild prefix.
            let present = (1..=68).contains(&len)
                && len <= capacity
                && data != 0
                && state::matches_own_stream(std::slice::from_raw_parts(data as *const u8, len));
            let release: Release = std::mem::transmute(self.release);
            release(&raw mut key);
            present
        }
    }
}

pub(super) fn click([generation, session]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    let Some(menu) = MENU.get() else { return };
    if !super::live_click(bounds, window, app) || !available() {
        return;
    }
    let valid = || {
        state::voice_connection().is_some_and(|voice| {
            voice.stream() == Some(session)
                && PANEL
                    .lock()
                    .is_ok_and(|panel| panel.stream_enabled(generation, Some(voice.joined)))
        })
    };
    let [x, y, w, h] = bounds;
    let point = [x + w * 0.5, y + h * 0.5];
    if !point.into_iter().all(f32::is_finite) || !valid() {
        return;
    }
    let handle = open_channel::workspace_handle();
    // SAFETY: the foreground click supplies the app and window. The wrapper
    // performs its own upgrade and synchronous workspace update. Never nest it.
    unsafe {
        if !composer::entity_available(app, handle[0]) || !menu.sharing(app) || !valid() {
            return;
        }
        let open: Open = std::mem::transmute(menu.open);
        open(&handle, window, app, &point);
    }
}

#[test]
fn vc_panel_settings_requires_our_stream_in_the_rendered_voice_connection() {
    let connection = |channel| {
        state::voice_connection()
            .filter(|v| v.channel == channel)
            .and_then(|v| v.stream())
    };
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"1","username":"a"}}"#);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"2","channel_id":"9","self_stream":true}"#,
    );
    assert_eq!(connection(9), None);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","channel_id":"9","self_stream":false}"#,
    );
    assert_eq!(connection(9), None);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","channel_id":"9","self_stream":true}"#,
    );
    let first = connection(9).unwrap();
    assert!(state::matches_own_stream(b"call:9:1"));
    assert!(!state::matches_own_stream(b"call:9:2"));
    assert!(!state::matches_own_stream(b"guild:7:9:1"));
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","channel_id":"9","self_mute":true,"self_stream":true}"#,
    );
    assert_eq!(connection(9), Some(first));
    assert_eq!(connection(8), None);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","channel_id":"9","self_stream":false}"#,
    );
    assert_eq!(connection(9), None);
    assert!(!state::matches_own_stream(b"call:9:1"));
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","channel_id":"9","self_stream":true}"#,
    );
    assert_ne!(connection(9).unwrap(), first);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"1","guild_id":"7","channel_id":"8","self_stream":true}"#,
    );
    assert_eq!(connection(9), None);
    assert!(state::matches_own_stream(b"guild:7:8:1"));
    assert!(!state::matches_own_stream(b"guild:7:9:1"));
    state::ingest("READY", r#"{"user":{"id":"2","username":"b"}}"#);
    assert!(!state::matches_own_stream(b"guild:7:8:1"));
    assert_eq!(connection(8), None);
    state::reset();
}

#[test]
fn vc_panel_settings_stream_menu_is_opt_in_and_expires_with_its_owner() {
    use super::{Panel, registration};
    use serde_json::json;
    let (_, defaults) = registration(&json!([{}, "First"])).unwrap();
    assert!(!defaults.unwrap().manage_streams);
    assert!(registration(&json!([{"manageStreams": 1}, "First"])).is_err());
    let (_, options) = registration(&json!([{
        "inputVolume": false, "outputVolume": false, "manageStreams": true, "expanded": true
    }, "First"]))
    .unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", options));
    let generation = panel.controls(Some(9)).unwrap().generation;
    assert!(panel.stream_enabled(generation, Some(9)));
    assert!(!panel.stream_enabled(generation, Some(8)));
    assert!(!panel.stream_enabled(generation, None));
    panel.expanded = Some(false);
    assert!(!panel.stream_enabled(generation, Some(9)));
    panel.reset();
    let current = panel.controls(Some(9)).unwrap().generation;
    assert!(!panel.stream_enabled(generation, Some(9)));
    panel.set("First", None);
    assert!(!panel.stream_enabled(current, Some(9)));
}

#[test]
fn vc_panel_settings_locates_native_stream_menu() {
    use crate::utils::pins::{Address, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let menu = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_stream_menu");
    pins.pin("open", Some(Address(menu.open - image.base)));
    pins.pin("update", Some(Address(menu.update - image.base)));
    pins.pin("active", Some(Address(menu.active - image.base)));
    pins.pin("release", Some(Address(menu.release - image.base)));
}
