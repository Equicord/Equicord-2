//! The native OS picker changes an existing capture. Never open a picker
//! while observing a panel or from a plugin command.

mod locate;
mod submit;

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;

use super::{PANEL, Panel, streams};
use crate::api::state;
use crate::components::gpui::Gpui;
use crate::utils::image::Image;

struct Picker {
    controller: streams::Controller,
    gate: usize,
    handler: usize,
}

static PICKER: OnceLock<Picker> = OnceLock::new();

pub(super) fn install(image: &Image) -> Result<(), String> {
    let picker = locate::locate(image)?;
    let app_change = locate::app_change(image, &picker);
    PICKER
        .set(picker)
        .map_err(|_| "source picker already installed".to_owned())?;
    // openCaptureSourcePicker reports the chooser's submission, so it needs
    // both the stock opener and the observed submission.
    let change = app_change.and_then(|target| submit::install(image).map(|()| target));
    match change {
        Ok(target) => crate::patches::instant_screenshare::install_change(target),
        Err(error) => crate::log(&format!("Change Stream source chooser: {error}")),
    }
    Ok(())
}

pub(super) fn available() -> bool {
    PICKER.get().is_some() && streams::available()
}

impl Picker {
    unsafe fn mode(&self, app: *mut c_void) -> Option<u8> {
        // The menu passes true to select the single-window item. AL is
        // the action tag and DL is the label, checked separately by locate.
        type Gate = unsafe extern "C-unwind" fn(*mut c_void, u8) -> u8;
        // SAFETY: the controller is borrowed only during the current
        // render or click. The gate is a read-only menu query.
        unsafe {
            let store = self.controller.current(app)?;
            let gate: Gate = std::mem::transmute(self.gate);
            Some(gate(store, 1))
        }
    }

    unsafe fn visible(&self, app: *mut c_void) -> bool {
        // SAFETY: this is the same live App borrow used by the native menu.
        unsafe { self.mode(app) == Some(0) }
    }
}

/// # Safety
/// The caller borrows the live GPUI App on its owning thread.
pub(super) unsafe fn current_picker(app: *mut c_void) -> Option<u64> {
    // SAFETY: forwarded from the caller.
    unsafe { submit::current_picker(app) }
}

pub(super) unsafe fn app_picker_available(app: *mut c_void) -> bool {
    // SAFETY: the caller holds the live App for the native picker.
    PICKER
        .get()
        .is_some_and(|picker| unsafe { picker.mode(app) == Some(1) })
}

thread_local! {
    static VISIBLE: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}

struct Scope(Option<(u64, u64)>);

impl Scope {
    fn begin() -> Self {
        Self(VISIBLE.take())
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        VISIBLE.set(self.0);
    }
}

pub(super) unsafe fn render(window: usize, app: *mut c_void) -> impl Drop {
    let scope = Scope::begin();
    if window == 0 || window != Gpui::main_window() || app.is_null() || !available() {
        return scope;
    }
    let Ok(panel) = PANEL.lock() else { return scope };
    if !panel.owners.first().is_some_and(|(_, o)| o.change_source) {
        return scope;
    }
    drop(panel);
    let voice = state::voice_connection();
    let Ok(mut panel) = PANEL.lock() else { return scope };
    panel.sync_connection(voice.map(|v| v.joined));
    let generation = panel.generation;
    drop(panel);
    let Some(stream) = voice.and_then(|v| v.stream()) else {
        return scope;
    };
    // SAFETY: this is the main user panel's live GPUI render.
    if PICKER.get().is_some_and(|picker| unsafe { picker.visible(app) }) {
        VISIBLE.set(Some((generation, stream)));
    }
    scope
}

pub(super) fn claim(generation: u64, stream: u64) -> bool {
    VISIBLE.get() == Some((generation, stream))
}

fn authorized(panel: &Panel, generation: u64, joined: u64, stream: u64, current: Option<u64>) -> bool {
    current == Some(stream) && panel.active(generation, Some(joined)).is_some_and(|o| o.change_source)
}

pub(super) fn click([generation, stream]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    let Some(picker) = PICKER.get() else { return };
    if !super::live_click(bounds, window, app) || !available() {
        return;
    }
    let valid = || {
        state::voice_connection().is_some_and(|voice| {
            PANEL
                .lock()
                .is_ok_and(|panel| authorized(&panel, generation, voice.joined, stream, voice.stream()))
        })
    };
    // SAFETY: re-query the native menu on the foreground GPUI click. The
    // callback has no captures, takes Window and App, and rechecks the OS
    // picker source itself before asking the user to choose another source.
    unsafe {
        if !valid() || !picker.visible(app) || !streams::sharing(app) || !valid() {
            return;
        }
        let change: unsafe extern "C-unwind" fn(&(), *mut c_void, *mut c_void) = std::mem::transmute(picker.handler);
        change(&(), window, app);
    }
}

#[test]
fn vc_panel_settings_source_picker_expires_with_the_panel_and_stream() {
    use super::registration;
    use serde_json::json;
    let (_, defaults) = registration(&json!([{}, "First"])).unwrap();
    assert!(!defaults.unwrap().change_source);
    assert!(registration(&json!([{"changeSource": "yes"}, "First"])).is_err());
    let (_, options) = registration(&json!([{
        "changeSource": true, "inputVolume": false, "outputVolume": false, "expanded": true
    }, "First"]))
    .unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", options));
    let generation = panel.controls(Some(9)).unwrap().generation;
    let primary = Scope::begin();
    VISIBLE.set(Some((generation, 4)));
    assert!(claim(generation, 4));
    assert!(!claim(generation, 5));
    {
        let _secondary = Scope::begin();
        assert!(!claim(generation, 4));
    }
    assert!(claim(generation, 4));
    drop(primary);
    assert!(!claim(generation, 4));
    assert!(authorized(&panel, generation, 9, 4, Some(4)));
    assert!(!authorized(&panel, generation, 9, 4, None));
    assert!(!authorized(&panel, generation, 9, 4, Some(5)));
    assert!(!authorized(&panel, generation, 8, 4, Some(4)));
    panel.expanded = Some(false);
    assert!(!authorized(&panel, generation, 9, 4, Some(4)));
    panel.reset();
    let fresh = panel.controls(Some(9)).unwrap().generation;
    assert!(!authorized(&panel, generation, 9, 4, Some(4)));
    panel.set("First", None);
    assert!(!authorized(&panel, fresh, 9, 4, Some(4)));
}
