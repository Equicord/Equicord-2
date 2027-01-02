//! Use the two account controls' registered AudioDeviceMenu callback. Phoenix
//! resolves the devices, permissions, current selection and the popup itself.

mod report;
mod rows;

pub(super) use report::membership::{
    install_membership, list_on_app, select_id_on_app, state_on_app, video_list_on_app, video_state_on_app,
};

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::OnceLock;

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::PANEL;
use crate::api::state;
use crate::components::gpui::{self, Gpui};
use crate::patches::locate::{functions_referencing, x86_body, x86_code, x86_entry};
use crate::patches::open_channel;
use crate::plugin_api::composer;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

const IDS: [&str; 2] = ["account-input-menu", "account-output-menu"];
pub(super) const WORKSPACE: &[u8] = b"discord_desktop_workspace::workspace::Workspace";

struct Picker {
    anchor: usize,
    service: usize,
    open: usize,
}

static PICKER: OnceLock<Picker> = OnceLock::new();

pub(super) fn addresses(code: &[Instruction]) -> impl Iterator<Item = usize> + '_ {
    code.iter()
        .filter(|i| i.mnemonic() == Mnemonic::Lea && i.is_ip_rel_memory_operand())
        .map(|i| i.ip_rel_memory_address() as usize)
}

// Find a captured FnMut by its layout. The account button captures its target
// reference, weak workspace, menu id and source. The update closure has three pointers.
pub(super) fn listener(image: &Image, function: usize, size: usize) -> Option<usize> {
    let (_, code) = x86_body(image, function)?;
    let mut callbacks = addresses(&code).filter_map(|table| {
        if image.read_uint(table + 8, 8)? != size || image.read_uint(table + 16, 8)? != 8 {
            return None;
        }
        let callback = image.read_uint(table + 32, 8)?;
        (image.function_start(callback) == Some(callback)).then_some(callback)
    });
    let only = callbacks.next()?;
    callbacks.next().is_none().then_some(only)
}

fn device_sources(image: &Image, open: usize) -> bool {
    let Some((_, code)) = x86_body(image, open) else {
        return false;
    };
    let slice = |at, label: &[u8]| {
        image.read_uint(at, 8).and_then(|data| image.read(data, label.len())) == Some(label)
            && image.read_uint(at + 8, 8) == Some(label.len())
    };
    // Verify the actual source indices used by the native account input and output buttons.
    addresses(&code).any(|table| {
        [b"audio input button".as_slice(), b"audio output button"]
            .iter()
            .enumerate()
            .all(|(i, &name)| {
                image
                    .read_uint(table + i * 8, 8)
                    .is_some_and(|row| slice(row, b"account") && slice(row + 16, name))
            })
    })
}

pub(super) fn store(ins: &Instruction, base: Register, offset: u64) -> bool {
    ins.op0_kind() == OpKind::Memory && ins.memory_base() == base && ins.memory_displacement64() == offset
}

// This leaf takes the live 16-byte bounds by reference, a side and a gap.
// Its caller copies 56 bytes from the result into the workspace update.
fn anchor_builder(image: &Image, target: usize) -> bool {
    let code = x86_code(image, target, target + 96);
    let Some(end) = code.iter().position(|i| i.mnemonic() == Mnemonic::Ret) else {
        return false;
    };
    let body = &code[..end];
    body.iter()
        .any(|i| i.mnemonic() == Mnemonic::Movups && i.memory_base() == Register::RDX && i.op1_kind() == OpKind::Memory)
        && body
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Movups && store(i, Register::RCX, 8))
        && body
            .iter()
            .any(|i| store(i, Register::RCX, 24) && i.op1_register() == Register::XMM3)
        && body
            .iter()
            .any(|i| store(i, Register::RCX, 52) && i.op1_kind() == OpKind::Immediate8 && i.immediate8() == 0)
        && body
            .iter()
            .any(|i| store(i, Register::RCX, 53) && i.op1_register().full_register() == Register::R8)
        && arguments::forwards_leaf(image, target, 4).is_ok()
}

// The app accessor returns an optional service of three function pointers by
// value. Both the app lookup and its empty fallback call the same typed getter.
fn service(image: &Image, closure: usize) -> Option<usize> {
    let (_, code) = x86_body(image, closure)?;
    for ins in code
        .iter()
        .filter(|i| i.mnemonic() == Mnemonic::Call && i.op0_kind() == OpKind::NearBranch64)
    {
        let mut getter = ins.near_branch_target() as usize;
        if let Some(jump) = x86_code(image, getter, getter + 8)
            .first()
            .filter(|i| i.mnemonic() == Mnemonic::Jmp && i.op0_kind() == OpKind::NearBranch64)
        {
            getter = jump.near_branch_target() as usize;
        }
        let calls = image.callees(getter, Callees::DIRECT);
        let [_, lookup, empty] = calls[..] else { continue };
        if !image.callees(empty, Callees::DIRECT).contains(&lookup) {
            continue;
        }
        let (_, copy) = x86_body(image, lookup)?;
        let Some(dest) = copy
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Mov && i.op1_register() == Register::RCX)
            .map(Instruction::op0_register)
        else {
            continue;
        };
        if copy
            .iter()
            .any(|i| store(i, dest, 16) && i.op1_register() == Register::RAX)
            && copy
                .iter()
                .any(|i| store(i, dest, 0) && i.mnemonic() == Mnemonic::Movdqu)
            && copy
                .iter()
                .any(|i| store(i, dest, 0) && i.op1_kind() == OpKind::Immediate32to64 && i.immediate32to64() == 0)
        {
            return x86_entry(image, getter, 2).ok();
        }
    }
    None
}

fn locate(image: &Image) -> Result<Picker, String> {
    let inputs = functions_referencing(image, IDS[0].as_bytes());
    let outputs = functions_referencing(image, IDS[1].as_bytes());
    let mut buttons = inputs
        .intersection(&outputs)
        .filter_map(|&pair| listener(image, pair, 64));
    let click = buttons
        .next()
        .filter(|_| buttons.next().is_none())
        .ok_or("account device buttons not unique")?;
    let (_, code) = x86_body(image, click).ok_or("missing device button body")?;
    if !addresses(&code).any(|at| image.read(at, WORKSPACE.len()) == Some(WORKSPACE))
        || !code.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mulss
                && i.is_ip_rel_memory_operand()
                && image.read_uint(i.ip_rel_memory_address() as usize, 4) == Some(4f32.to_bits() as usize)
        })
    {
        return Err("missing workspace update or native device menu spacing".into());
    }
    let closure = listener(image, click, 24).ok_or("account device update closure missing")?;
    let service = service(image, closure).ok_or("audio device service getter missing")?;
    let anchor = image
        .callees(click, Callees::DIRECT)
        .into_iter()
        .find(|&target| anchor_builder(image, target))
        .ok_or("native popup anchor missing")?;
    // The call tray invokes the same registered function directly. Verify the
    // popup anchor, account source table and AudioDeviceMenu renderer together.
    let menus = functions_referencing(image, b"AudioDeviceMenu");
    let mut targets = std::collections::BTreeSet::new();
    for tray in functions_referencing(image, b"call-audio-menu") {
        let calls = image.callees(tray, Callees::DIRECT);
        if let [.., make, open] = calls[..]
            && make == anchor
            && device_sources(image, open)
            && image
                .callees(open, Callees::DIRECT)
                .iter()
                .any(|callee| menus.contains(callee))
        {
            targets.insert(open);
        }
    }
    let [open] = targets.into_iter().collect::<Vec<_>>()[..] else {
        return Err("native audio device menu not unique".into());
    };
    Ok(Picker {
        anchor,
        service,
        open: x86_entry(image, open, 7)?,
    })
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let picker = locate(image)?;
    PICKER
        .set(picker)
        .map_err(|_| "audio device menu already installed".to_owned())
}

pub(super) fn available() -> bool {
    PICKER.get().is_some() && open_channel::update_entity().is_some() && Gpui::clicks_ready()
}

pub(super) fn valid_bounds(bounds: [f32; 4]) -> bool {
    bounds.into_iter().all(f32::is_finite) && bounds[2] > 0.0 && bounds[3] > 0.0
}

pub(super) fn click([generation, index]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    let Some(picker) = PICKER.get() else { return };
    if index as usize >= IDS.len() {
        return;
    }
    if !super::live_click(bounds, window, app) {
        return;
    }
    let valid = || {
        let joined = state::voice_connection().map(|v| v.joined);
        PANEL
            .lock()
            .is_ok_and(|panel| panel.device_enabled(generation, index as usize, joined))
    };
    let workspace_id = open_channel::workspace_accessory_id();
    // SAFETY: the anchored click callback borrows the live app and window on the
    // GPUI thread. Do not try to re-enter an already leased workspace.
    if !valid() || !unsafe { composer::entity_available(app, workspace_id) } {
        return;
    }
    open_channel::update_workspace(app, |workspace, cx| {
        if !valid() || open_channel::workspace_accessory_id() != workspace_id {
            return;
        }
        // SAFETY: update_workspace supplies the live entity and its matching
        // Context. No borrowed hitbox, window or service leaves this callback.
        unsafe { picker.open(workspace, cx, window, app, index as u8, bounds) };
    });
}

#[repr(C, align(16))]
struct Anchor([u8; 56]);

type Service = unsafe extern "C-unwind" fn(*mut [usize; 3], *mut c_void) -> *mut [usize; 3];
type MakeAnchor = unsafe extern "C-unwind" fn(*mut Anchor, &[f32; 4], u8, f32) -> *mut Anchor;
type Open =
    unsafe extern "C-unwind" fn(*mut c_void, *const u8, usize, u8, *const Anchor, *mut c_void, *mut c_void) -> u8;

impl Picker {
    unsafe fn open(
        &self,
        workspace: *mut c_void,
        cx: *mut c_void,
        window: *mut c_void,
        app: *mut c_void,
        index: u8,
        bounds: [f32; 4],
    ) {
        let mut service = [0usize; 3];
        let mut anchor = MaybeUninit::<Anchor>::uninit();
        let name = IDS[index as usize];
        // SAFETY: locate checks the optional three-function service, anchor
        // constructor and the first function's seven arguments. The menu owns
        // its selection logic. This only opens it at the user's clicked control.
        unsafe {
            let get: Service = std::mem::transmute(self.service);
            get(&raw mut service, app);
            if service[0] != self.open {
                return;
            }
            let make: MakeAnchor = std::mem::transmute(self.anchor);
            make(anchor.as_mut_ptr(), &bounds, 0, 4.0 * gpui::zoom());
            let open: Open = std::mem::transmute(self.open);
            open(workspace, name.as_ptr(), name.len(), index, anchor.as_ptr(), window, cx);
        }
    }
}

#[test]
fn vc_panel_settings_locates_account_device_menus() {
    use crate::utils::pins::{Address, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_devices");
    pins.pin("anchor", Some(Address(picker.anchor - image.base)));
    pins.pin("service", Some(Address(picker.service - image.base)));
    pins.pin("open", Some(Address(picker.open - image.base)));
}

#[test]
fn vc_panel_settings_only_anchors_to_visible_controls() {
    assert!(valid_bounds([10.0, 20.0, 108.0, 22.0]));
    assert!(!valid_bounds([10.0, f32::NAN, 108.0, 22.0]));
    assert!(!valid_bounds([10.0, 20.0, 0.0, 22.0]));
    assert!(!valid_bounds([10.0, 20.0, 108.0, -1.0]));
}
