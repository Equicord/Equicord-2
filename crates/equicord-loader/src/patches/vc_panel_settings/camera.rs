//! Follow the RTC panel's own camera-trigger eligibility. We observe one
//! listener creation inside UserPanels::render and retain only render and
//! workspace identities. The native menu handles device and permission changes.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Mnemonic, Register};

use super::PANEL;
use super::devices::{WORKSPACE, addresses, listener, store};
use crate::api::state;
use crate::components::gpui::Gpui;
use crate::patches::locate::{functions_referencing, x86_body, x86_entry, x86_has_immediate};
use crate::patches::open_channel;
use crate::plugin_api::composer;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};

const RTC: u8 = 2;

struct Picker {
    capture: usize,
    create: usize,
    open: usize,
}

static PICKER: OnceLock<Picker> = OnceLock::new();

// The native trigger captures a bounds reader, a WeakEntity<Workspace> and
// the RTC menu variant. Only observe this call, never the shared allocator.
fn capture(image: &Image, builder: usize) -> Option<(usize, usize)> {
    let [_, (site, create)] = image.branches_of(builder, Callees::CALLS)[..] else {
        return None;
    };
    let (_, code) = x86_body(image, builder)?;
    if !code
        .iter()
        .any(|i| i.next_ip() as usize == site && store(i, Register::RCX, 40) && x86_has_immediate(i, RTC.into()))
        || ![8, 24].into_iter().all(|offset| {
            code.iter()
                .any(|i| i.mnemonic() == Mnemonic::Movups && store(i, Register::RCX, offset))
        })
    {
        return None;
    }
    Some((site, create))
}

fn locate(image: &Image) -> Result<Picker, String> {
    let rtc = functions_referencing(image, b"rtc-video-menu");
    let call = functions_referencing(image, b"call-video-menu");
    let menus = image.functions_in_file(b"voice/call_device_menu.rs");
    let mut found = Vec::new();
    for &panel in
        functions_referencing(image, b"camera-trigger").intersection(&functions_referencing(image, b"RTCConnection"))
    {
        for builder in image.callees(panel, Callees::CALLS) {
            let Some((site, create)) = capture(image, builder) else {
                continue;
            };
            let Some(click) = listener(image, builder, 48) else {
                continue;
            };
            let Some((_, code)) = x86_body(image, click) else {
                continue;
            };
            if !addresses(&code).any(|at| image.read(at, WORKSPACE.len()) == Some(WORKSPACE)) {
                continue;
            }
            let Some(update) = listener(image, click, 24) else {
                continue;
            };
            for open in image.callees(update, Callees::CALLS) {
                if !rtc.contains(&open) || !call.contains(&open) {
                    continue;
                }
                let Some((_, code)) = x86_body(image, open) else {
                    continue;
                };
                let verifies_source = code.iter().any(|i| {
                    i.mnemonic() == Mnemonic::Cmp
                        && i.op0_register() == Register::CL
                        && x86_has_immediate(i, RTC.into())
                });
                let calls = image.callees(open, Callees::CALLS);
                if verifies_source
                    && let [.., renderer] = calls[..]
                    && menus.iter().any(|&(start, _)| start == renderer)
                {
                    found.push(Picker {
                        capture: site,
                        create: x86_entry(image, create, 1)?,
                        open: x86_entry(image, open, 5)?,
                    });
                }
            }
        }
    }
    let [picker]: [Picker; 1] = found
        .try_into()
        .map_err(|_: Vec<Picker>| "RTC camera trigger or menu not unique")?;
    Ok(picker)
}

#[derive(Clone, Copy, Default)]
struct Frame {
    token: u64,
    drawing: bool,
    workspace: Option<u64>,
    session: Option<u64>,
}

impl Frame {
    fn begin(&mut self, main: bool) {
        *self = Self {
            token: self.token.wrapping_add(1),
            drawing: main,
            ..Self::default()
        };
    }

    fn observe(&mut self, workspace: u64, source: u8) {
        if !self.drawing {
            return;
        }
        if workspace == 0 || source != RTC || self.workspace.is_some() {
            self.drawing = false;
            self.workspace = None;
            self.session = None;
            return;
        }
        self.workspace = Some(workspace);
    }

    fn claim(&mut self, workspace: u64, session: u64) -> Option<u64> {
        if !self.drawing || self.workspace != Some(workspace) {
            return None;
        }
        self.session = Some(session);
        Some(self.token)
    }

    fn current(&self, token: u64, workspace: u64, session: u64) -> bool {
        !self.drawing && self.token == token && self.workspace == Some(workspace) && self.session == Some(session)
    }
}

thread_local! {
    static FRAME: Cell<Frame> = Cell::default();
}

fn update<T>(change: impl FnOnce(&mut Frame) -> T) -> T {
    let mut frame = FRAME.get();
    let result = change(&mut frame);
    FRAME.set(frame);
    result
}

struct Scope {
    token: u64,
    previous: Option<Frame>,
}

impl Scope {
    fn begin(main: bool) -> Self {
        update(|frame| {
            let previous = (!main).then_some(*frame);
            frame.begin(main);
            Self {
                token: frame.token,
                previous,
            }
        })
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        update(|frame| {
            // Secondary panels neither consume nor invalidate the main
            // trigger. A newer primary draw always supersedes its predecessor.
            if frame.token != self.token {
                return;
            }
            if let Some(previous) = self.previous {
                *frame = previous;
                return;
            }
            frame.drawing = false;
            if std::thread::panicking() {
                frame.session = None;
            }
        });
    }
}

pub(crate) fn render(window: usize) -> impl Drop {
    Scope::begin(window != 0 && window == Gpui::main_window())
}

pub(super) fn claim(session: u64) -> Option<u64> {
    let workspace = open_channel::workspace_accessory_id();
    update(|frame| frame.claim(workspace, session))
}

type Create = unsafe extern "C-unwind" fn(*const u8) -> *mut c_void;
type Open = unsafe extern "C-unwind" fn(u8, &[f32; 4], *mut c_void, *mut c_void, *mut c_void);

unsafe extern "C-unwind" fn observe(capture: *const u8) -> *mut c_void {
    // SAFETY: installation publishes the checked one-argument constructor
    // before replacing its single call. Read the two fields before the move.
    unsafe {
        let picker = PICKER.get().expect("camera picker installed");
        let create: Create = std::mem::transmute(picker.create);
        let workspace = capture.add(8).cast::<u64>().read_unaligned();
        let source = capture.add(40).read();
        let result = create(capture);
        update(|frame| frame.observe(workspace, source));
        result
    }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let picker = locate(image)?;
    replace_direct_call(
        image,
        picker.capture,
        picker.create,
        observe as *const () as usize,
        || PICKER.set(picker).map_err(|_| "camera picker already installed"),
    )
}

pub(super) fn available() -> bool {
    PICKER.get().is_some() && open_channel::update_entity().is_some() && Gpui::clicks_ready()
}

pub(super) fn click([generation, token]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    let Some(picker) = PICKER.get() else { return };
    if !super::live_click(bounds, window, app) {
        return;
    }
    let workspace = open_channel::workspace_accessory_id();
    let valid = || {
        let joined = state::voice_connection().map(|v| v.joined);
        joined.is_some_and(|id| FRAME.get().current(token, workspace, id))
            && PANEL
                .lock()
                .is_ok_and(|panel| panel.active(generation, joined).is_some_and(|o| o.camera))
    };
    // SAFETY: the anchored click lends GPUI's current app on the main thread.
    if !valid() || !unsafe { composer::entity_available(app, workspace) } {
        return;
    }
    open_channel::update_workspace(app, |entity, cx| {
        if !valid() || open_channel::workspace_accessory_id() != workspace {
            return;
        }
        // SAFETY: same source, click bounds, live workspace, window and
        // Context as the verified native callback. No camera is activated here.
        unsafe {
            let open: Open = std::mem::transmute(picker.open);
            open(RTC, &bounds, entity, window, cx);
        }
    });
}

#[test]
fn vc_panel_settings_camera_device_is_opt_in_and_removed_with_its_owner() {
    use super::{Panel, registration};
    use serde_json::json;
    let (_, defaults) = registration(&json!([{}, "First"])).unwrap();
    assert!(!defaults.unwrap().camera);
    assert!(registration(&json!([{"cameraDevice": 1}, "First"])).is_err());
    let (_, options) = registration(&json!([{
        "inputVolume": false, "outputVolume": false, "cameraDevice": true, "expanded": true
    }, "First"]))
    .unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", options));
    let generation = panel.controls(Some(9)).unwrap().generation;
    assert!(panel.active(generation, Some(9)).unwrap().camera);
    assert!(panel.active(generation, Some(10)).is_none());
    panel.set("First", None);
    assert!(panel.active(generation, Some(9)).is_none());
}

#[test]
fn vc_panel_settings_camera_requires_a_unique_trigger_in_the_same_panel_render() {
    let mut frame = Frame::default();
    frame.begin(true);
    assert_eq!(frame.claim(11, 32), None);
    frame.observe(11, RTC);
    assert_eq!(frame.claim(12, 32), None);
    let token = frame.claim(11, 32).unwrap();
    assert!(!frame.current(token, 11, 32));
    frame.drawing = false;
    assert!(frame.current(token, 11, 32));
    assert!(!frame.current(token, 12, 32));
    assert!(!frame.current(token, 11, 33));
    frame.begin(true);
    assert!(!frame.current(token, 11, 32));
    frame.observe(11, RTC);
    frame.observe(11, RTC);
    assert_eq!(frame.claim(11, 32), None);
    frame.begin(false);
    frame.observe(11, RTC);
    assert_eq!(frame.claim(11, 32), None);
    frame.begin(true);
    frame.observe(11, 1);
    assert_eq!(frame.claim(11, 32), None);
}

#[test]
fn vc_panel_settings_camera_survives_secondary_draws_but_never_restores_an_older_primary() {
    let primary = Scope::begin(true);
    update(|frame| frame.observe(11, RTC));
    {
        let _secondary = Scope::begin(false);
        update(|frame| frame.observe(12, RTC));
        assert_eq!(update(|frame| frame.claim(12, 32)), None);
    }
    let token = update(|frame| frame.claim(11, 32)).unwrap();
    drop(primary);
    assert!(FRAME.get().current(token, 11, 32));
    {
        let _secondary = Scope::begin(false);
        assert!(!FRAME.get().current(token, 11, 32));
    }
    assert!(FRAME.get().current(token, 11, 32));
    let next = {
        let _secondary = Scope::begin(false);
        let _primary = Scope::begin(true);
        update(|frame| frame.observe(13, RTC));
        update(|frame| frame.claim(13, 32)).unwrap()
    };
    assert!(FRAME.get().current(next, 13, 32));
    assert!(!FRAME.get().current(token, 11, 32));
    drop(Scope::begin(true));
    assert!(!FRAME.get().current(next, 13, 32));
}

#[test]
fn vc_panel_settings_locates_rtc_camera_trigger_and_device_menu() {
    use crate::utils::pins::{Address, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_camera");
    pins.pin("capture", Some(Address(picker.capture - image.base)));
    pins.pin("create", Some(Address(picker.create - image.base)));
    pins.pin("open", Some(Address(picker.open - image.base)));
}
