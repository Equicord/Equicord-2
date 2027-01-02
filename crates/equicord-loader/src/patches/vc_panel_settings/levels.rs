//! Display Phoenix's microphone and speaker percentages in the expanded panel.
//! The stored volumes use a different scale from the sliders.

use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Instruction, Mnemonic, Register};

use super::{PANEL, Panel, devices::addresses, streams::Controller};
use crate::api::state;
use crate::components::gpui::Gpui;
use crate::patches::locate::{functions_referencing, x86_body, x86_entry};
use crate::utils::image::{Callees, Image};

struct Model {
    controller: Controller,
    getters: [usize; 2],
    percent: usize,
}

static MODEL: OnceLock<Model> = OnceLock::new();

fn scalar(image: &Image, code: &[Instruction], op: Mnemonic, value: f64) -> bool {
    code.iter().any(|i| {
        i.mnemonic() == op
            && i.op0_register() == Register::XMM0
            && i.is_ip_rel_memory_operand()
            && image.read_uint(i.ip_rel_memory_address() as usize, 8) == Some(value.to_bits() as usize)
    })
}

// Both branches of the call menu read one keyed preference and immediately
// convert the returned XMM0 scalar. The getter also has a 100% default.
fn getter(image: &Image, menu: &[Instruction], key: &[u8]) -> Option<usize> {
    let mut matches = menu.windows(6).filter_map(|window| {
        let call = window[0];
        if !call.is_call_near()
            || !window
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Cvtss2sd && i.op1_register() == Register::XMM0)
            || !scalar(image, window, Mnemonic::Divsd, 100.0)
        {
            return None;
        }
        let target = call.near_branch_target() as usize;
        let (_, code) = x86_body(image, target)?;
        let keyed = addresses(&code).any(|at| {
            image.read_uint(at + 8, 8) == Some(key.len())
                && image.read_uint(at, 8).and_then(|data| image.read(data, key.len())) == Some(key)
        });
        let default = code.iter().any(|i| {
            i.mnemonic() == Mnemonic::Movss
                && i.op0_register() == Register::XMM0
                && i.is_ip_rel_memory_operand()
                && image.read_uint(i.ip_rel_memory_address() as usize, 4) == Some(100f32.to_bits() as usize)
        });
        (keyed && default).then_some(target)
    });
    let target = matches.next()?;
    matches.next().is_none().then_some(target)
}

fn locate(image: &Image, dispatch: usize) -> Result<Model, String> {
    let [context, store, ..] = image.callees(dispatch, Callees::CALLS)[..] else {
        return Err("volume service missing".into());
    };
    let mut menus = functions_referencing(image, b"output-devices")
        .into_iter()
        .filter_map(|menu| {
            let (_, code) = x86_body(image, menu)?;
            if !addresses(&code).any(|at| image.read(at, b"spatial-audio".len()) == Some(b"spatial-audio")) {
                return None;
            }
            Some([
                getter(image, &code, b"libdiscord.voice.input_volume")?,
                getter(image, &code, b"libdiscord.voice.output_volume")?,
            ])
        });
    let [input, output] = menus
        .next()
        .filter(|_| menus.next().is_none())
        .ok_or("volume getters not unique")?;
    // The account microphone slider calls the same service and input
    // getter, followed by the non-inlined percentage conversion.
    let mut conversions = image.callers(input).into_iter().filter_map(|site| {
        let caller = image.function_start(site)?;
        let [service, client, read, convert, ..] = image.callees(caller, Callees::CALLS)[..] else {
            return None;
        };
        if [service, client, read] != [context, store, input] {
            return None;
        }
        let (_, code) = x86_body(image, convert)?;
        (scalar(image, &code, Mnemonic::Divsd, 100.0)
            && scalar(image, &code, Mnemonic::Mulsd, 100.0)
            && scalar(image, &code, Mnemonic::Minsd, 200.0)
            && code
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Cvtsd2ss && i.op0_register() == Register::XMM0))
        .then_some(convert)
    });
    let percent = conversions
        .next()
        .filter(|_| conversions.next().is_none())
        .ok_or("volume conversion not unique")?;
    Ok(Model {
        controller: Controller::locate(image, context, store)?,
        getters: [x86_entry(image, input, 1)?, x86_entry(image, output, 1)?],
        percent: x86_entry(image, percent, 1)?,
    })
}

pub(super) fn install(image: &Image, dispatch: usize) -> Result<(), String> {
    MODEL
        .set(locate(image, dispatch)?)
        .map_err(|_| "volume getters already installed".into())
}

fn percentages(enabled: [bool; 2], mut read: impl FnMut(usize) -> f32) -> [Option<f32>; 2] {
    std::array::from_fn(|i| {
        let value = enabled[i].then(|| read(i))?;
        (0.0..=[100.0, 200.0][i]).contains(&value).then_some(value.round())
    })
}

impl Model {
    unsafe fn read(&self, app: *mut c_void, request: Request) -> [Option<f32>; 2] {
        type Get = unsafe extern "C-unwind" fn(*mut c_void) -> f32;
        type Percent = unsafe extern "C-unwind" fn(f32) -> f32;
        // SAFETY: the current main-window render lends its live app. Both
        // getters borrow the client and return a scalar in XMM0.
        unsafe {
            let Some(store) = self.controller.voice_store(app, || {
                state::voice_connection().is_some_and(|v| v.joined == request.joined)
            }) else {
                return [None; 2];
            };
            let percent: Percent = std::mem::transmute(self.percent);
            percentages(request.enabled, |i| {
                let get: Get = std::mem::transmute(self.getters[i]);
                percent(get(store))
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Request {
    generation: u64,
    joined: u64,
    enabled: [bool; 2],
}

impl Request {
    fn capture(panel: &Panel, window: usize) -> Option<Self> {
        let options = panel.owners.first()?.1;
        if !panel.in_window(window) || !panel.expanded.unwrap_or(options.expanded) || !options.enabled.contains(&true) {
            return None;
        }
        Some(Self {
            generation: panel.generation,
            joined: panel.joined?,
            enabled: options.enabled,
        })
    }

    fn apply(self, panel: &mut Panel, window: usize, levels: [Option<f32>; 2]) {
        if Self::capture(panel, window) == Some(self) {
            panel.levels = levels;
        }
    }
}

pub(super) unsafe fn observe(window: usize, app: *mut c_void) {
    let Some(model) = MODEL.get() else { return };
    if app.is_null() || window == 0 || window != Gpui::main_window() {
        return;
    }
    let Ok(panel) = PANEL.lock() else { return };
    if !panel.owners.first().is_some_and(|(_, o)| o.enabled.contains(&true)) {
        return;
    }
    drop(panel);
    let joined = state::voice_connection().map(|v| v.joined);
    let Ok(mut panel) = PANEL.lock() else { return };
    panel.sync_connection(joined);
    let Some(request) = Request::capture(&panel, window) else {
        return;
    };
    drop(panel);
    // SAFETY: the caller is the main GPUI user panel render. No registry
    // lock spans the native query. A drag continues to override the reading.
    let levels = unsafe { model.read(app, request) };
    if let Ok(mut panel) = PANEL.lock() {
        request.apply(&mut panel, window, levels);
    }
}

#[test]
fn vc_panel_settings_volume_reads_only_enabled_sliders_in_range() {
    assert_eq!(percentages([false; 2], |_| unreachable!()), [None; 2]);
    assert_eq!(percentages([false, true], |i| [0.0, 173.6][i]), [None, Some(174.0)]);
    assert_eq!(percentages([true; 2], |i| [0.0, 200.0][i]), [Some(0.0), Some(200.0)]);
    assert_eq!(percentages([true; 2], |i| [101.0, 201.0][i]), [None; 2]);
    assert_eq!(percentages([true; 2], |i| [f32::NAN, -1.0][i]), [None; 2]);
}

#[test]
fn vc_panel_settings_volume_hydrates_without_replacing_a_drag_or_a_new_panel() {
    use super::{INPUT, registration};
    let (_, options) = registration(&serde_json::json!([{"expanded": true}, "First"])).unwrap();
    let mut panel = Panel::default();
    panel.sync_window(7);
    assert!(panel.set("First", options));
    assert!(Request::capture(&panel, 7).is_none());
    panel.sync_connection(Some(12));
    assert!(Request::capture(&panel, 8).is_none());
    let first = Request::capture(&panel, 7).unwrap();
    first.apply(&mut panel, 7, [Some(42.0), Some(150.0)]);
    assert_eq!(panel.controls(Some(12)).unwrap().levels, [Some(42.0), Some(150.0)]);
    panel.slide(INPUT, 0.8);
    first.apply(&mut panel, 7, [Some(28.0), Some(130.0)]);
    assert_eq!(panel.controls(Some(12)).unwrap().levels, [Some(80.0), Some(130.0)]);
    assert_eq!(panel.release().unwrap().1.previous, 28.0);
    assert!(panel.toggle(&format!("{}:toggle", first.generation), Some(12)));
    assert!(Request::capture(&panel, 7).is_none());
    panel.sync_connection(Some(13));
    first.apply(&mut panel, 7, [Some(88.0); 2]);
    assert_eq!(panel.levels, [None; 2]);
    let next = Request::capture(&panel, 7).unwrap();
    panel.set("First", None);
    panel.set("Second", options);
    panel.sync_connection(Some(13));
    next.apply(&mut panel, 7, [Some(88.0); 2]);
    assert_eq!(panel.levels, [None; 2]);
}

#[test]
fn vc_panel_settings_locates_native_volume_readers_and_percentage_conversion() {
    use crate::utils::pins::Pins;
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let model = locate(&image, super::locate(&image).unwrap()).unwrap();
    let booster = crate::patches::volume_booster::locate_volume_booster(&image).unwrap();
    assert_eq!(model.percent, booster.amp_to_perceptual_f32);
    let mut pins = Pins::open(&image, "voice_levels");
    pins.address("context", model.controller.context);
    pins.address("store", model.controller.store);
    pins.address("input", model.getters[0]);
    pins.address("output", model.getters[1]);
    pins.address("percent", model.percent);
}
