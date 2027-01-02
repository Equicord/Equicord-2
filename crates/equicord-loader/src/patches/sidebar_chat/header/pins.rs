#[path = "pins_indicator.rs"]
mod indicator;
#[path = "pins_owner.rs"]
mod owner;

use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Mnemonic, OpKind, Register};

use super::{HEADER_CHANNEL, HEADER_CONTEXT, STOCK_PINS, pins_clickable};
use crate::api::state;
use crate::components::gpui::{self, Gpui};
use crate::patches::locate::{functions_referencing, x86_code};
use crate::patches::open_channel;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{Cond, Mem, Op, Reg, Target};
use crate::utils::{arguments, ops};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Pins {
    pub(super) open: usize,
    pub(super) context: usize,
    pub(super) eligible: usize,
    pub(super) provider: usize,
}

fn from_context(argument: u8, offset: i64, size: u8) -> Value {
    Value::Loaded {
        from: Holder::Argument(argument),
        offset,
        size,
    }
}

fn native_header_gate(image: &Image, header: usize) -> Result<(usize, usize), String> {
    let (start, end) = image.function_bounds(header).ok_or("missing sidebar header bounds")?;
    let addresses = flow::addresses(image, start, end);
    let unique = |label: &[u8]| {
        let mut strings = image.find(label);
        if label == b"app-chat-pins" {
            let longer = b"app-chat-pins-badge";
            strings.retain(|&at| image.read(at, longer.len()) != Some(longer.as_slice()));
        }
        choose(
            addresses
                .iter()
                .filter(|(_, addr)| strings.contains(addr))
                .map(|&(at, _)| at),
            Survivors::One,
            Ok,
        )
        .named("header Pins anchor")
    };
    let badge = unique(b"app-chat-pins-badge")?;
    let button = unique(b"app-chat-pins")?;
    if badge >= button {
        return Err("Pins button does not follow its badge".into());
    }

    let code = x86_code(image, start, end);
    let load = |ins: &iced_x86::Instruction, register| {
        ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == register && ins.op1_kind() == OpKind::Register
    };
    let region: Vec<_> = code
        .iter()
        .filter(|ins| badge < ins.ip() as usize && (ins.ip() as usize) < button && ins.mnemonic() != Mnemonic::Nop)
        .collect();
    // The selector takes the channel and the borrowed Workspace returned by the preceding call.
    // The channel survives through the header's stack temporaries before this pair.
    let mut gates = region
        .windows(6)
        .filter_map(|window| {
            let &[context, borrow, channel, carry, select, retain] = window else {
                return None;
            };
            (load(context, Register::RCX)
                && borrow.is_call_near()
                && load(channel, Register::RCX)
                && channel.op1_register() != context.op1_register()
                && load(carry, Register::RDX)
                && carry.op1_register() == Register::RAX
                && select.is_call_near()
                && retain.mnemonic() == Mnemonic::Mov
                && retain.op0_kind() == OpKind::Register
                && retain.op1_register() == Register::AL)
                .then_some((
                    borrow.near_branch_target() as usize,
                    select.near_branch_target() as usize,
                ))
        })
        .collect::<Vec<_>>();
    gates.sort_unstable();
    gates.dedup();
    choose(gates, Survivors::One, Ok).named("native header Pins gate")
}

fn fallible_context(image: &Image, accessor: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(accessor)?;
    let workspace = image.find(b"discord_desktop_workspace::workspace::Workspace");
    let code = x86_code(image, start, end);
    if !code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Lea
            && ins.is_ip_rel_memory_operand()
            && workspace.contains(&(ins.ip_rel_memory_address() as usize))
    }) {
        return None;
    }

    // The checked accessor loads the two EntityId halves and the App pointer from its Context
    // before forwarding all three to the fallible read.
    let mut reads = code.windows(7).filter_map(|window| {
        let [lo, hi, app, first, second, third, call] = window else {
            return None;
        };
        let forwards = |load: &iced_x86::Instruction, copy: &iced_x86::Instruction, offset, size, argument| {
            load.mnemonic() == Mnemonic::Mov
                && load.op1_kind() == OpKind::Memory
                && load.memory_base() == Register::RCX
                && load.memory_displacement64() == offset
                && load.memory_size().size() == size
                && copy.mnemonic() == Mnemonic::Mov
                && copy.op0_register() == argument
                && copy.op1_register() == load.op0_register()
        };
        (forwards(lo, first, 8, 4, Register::ECX)
            && forwards(hi, second, 12, 4, Register::EDX)
            && forwards(app, third, 0, 8, Register::R8)
            && call.is_call_near())
        .then_some(call.near_branch_target() as usize)
    });
    let target = reads.next()?;
    reads.next().is_none().then_some(target)
}

fn restores_anchor(image: &Image, start: usize, before: usize, after: usize, dispatch: usize) -> bool {
    let initial = x86_code(image, start, before);
    let restored = x86_code(image, after, dispatch);
    [Register::XMM2, Register::XMM3].into_iter().all(|argument| {
        initial.iter().any(|ins| {
            let saved = ins.op0_register();
            ins.mnemonic() == Mnemonic::Movaps
                && ((Register::XMM6 as u32)..=(Register::XMM15 as u32)).contains(&(saved as u32))
                && ins.op1_register() == argument
                && restored.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Movaps && ins.op0_register() == argument && ins.op1_register() == saved
                })
        })
    })
}

fn stock_wrapper(image: &Image, start: usize, end: usize, accessor: usize, selector: usize) -> Option<usize> {
    let first = image.calls_in(start, end).first()?.0;
    let guard_slot = image.pe_guard_dispatch_slot()?;
    let mut context_read = false;
    let mut gate = None;
    let mut denied = None;
    let mut service = None;
    let mut missing = None;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op {
            if target == accessor && state.argument(0) == Value::Argument(5) {
                context_read = true;
            }
            if context_read
                && target == selector
                && state.argument(0) == Value::Argument(1)
                && state.argument(1) == Value::Returned(Some(accessor))
            {
                gate = Some(ins.at);
            }
            if denied.is_some() && state.argument(0) == from_context(5, 0, 8) {
                service = Some(target);
            }
        }
        if let Op::Branch(skip) = ins.op
            && let Some(test) = state.test(ins)
            && test.rhs == Value::Constant(0)
            && !test.and
        {
            if gate.is_some() && test.lhs == Value::Returned(Some(selector)) && test.cond == Cond::NotEqual {
                denied = Some(skip);
            }
            if let Some(service) = service
                && test.lhs == Value::Returned(Some(service))
                && test.cond == Cond::Equal
            {
                missing = Some(skip);
            }
        }
        if ins.op == Op::Jump(Target::Slot(guard_slot))
            && let (Some(gate), Some(denied), Some(service), Some(missing)) = (gate, denied, service, missing)
            && ins.at < denied
            && denied == missing
            && state.value(Reg(0)) == Value::Returned(Some(service))
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Argument(1)
            && state.value(Reg::SP) == Value::Stack(0)
            && [0x28, 0x30].into_iter().zip([4, 5]).all(|(offset, argument)| {
                state.load(
                    Mem {
                        base: Some(Reg::SP),
                        offset,
                        mode: ops::Addressing::Offset,
                    },
                    0,
                    8,
                ) == Value::Argument(argument)
            })
            && restores_anchor(image, start, first, gate, ins.at)
        {
            return ControlFlow::Break(service);
        }
        ControlFlow::Continue(())
    })
}

// The stock wrapper obtains an App-registered pair. Follow its short adapter and identify the
// native TypeId used by the registry lookup. The corresponding registration also supplies the
// stock Pins renderer, which names PINNED_MESSAGES.
fn type_keys(image: &Image, entry: usize) -> Vec<[u8; 16]> {
    let Some((start, end)) = image.function_bounds(entry).filter(|&(start, _)| start == entry) else {
        return Vec::new();
    };
    x86_code(image, start, end)
        .iter()
        .filter(|ins| {
            matches!(ins.mnemonic(), Mnemonic::Movups | Mnemonic::Movdqu)
                && ins.is_ip_rel_memory_operand()
                && ins.memory_size().size() == 16
        })
        .filter_map(|ins| image.read(ins.ip_rel_memory_address() as usize, 16)?.try_into().ok())
        .collect()
}

fn confirms_registration(image: &Image, provider: usize) -> bool {
    let Some(adapter) = x86_code(image, provider, provider + 8)
        .into_iter()
        .next()
        .filter(|ins| ins.is_jmp_short_or_near())
    else {
        return false;
    };
    let Some((start, end)) = image.function_bounds(adapter.near_branch_target() as usize) else {
        return false;
    };
    let keys: Vec<_> = x86_code(image, start, end)
        .iter()
        .filter(|ins| ins.is_jmp_short_or_near())
        .flat_map(|ins| type_keys(image, ins.near_branch_target() as usize))
        .collect();
    if keys.is_empty() {
        return false;
    }
    let renderers = functions_referencing(image, b"PINNED_MESSAGES");
    let mut matches = Vec::new();
    for (start, end) in image.functions_at_column(b"discord-desktop-chat/src/lib.rs", 7) {
        flow::walk::<()>(image, start, end, |ins, state| {
            if let Op::Call(Target::Direct(register)) = ins.op
                && let (Value::Address(open), Value::Address(render), Value::Address(_)) =
                    (state.argument(1), state.argument(2), state.argument(3))
                && renderers.contains(&render)
                && image.function_bounds(open).is_some_and(|(start, _)| start == open)
                && type_keys(image, register).iter().any(|key| keys.contains(key))
            {
                matches.push((open, render));
            }
            ControlFlow::Continue(())
        });
    }
    matches.sort_unstable();
    matches.dedup();
    matches.len() == 1
}

pub(super) fn locate(image: &Image, header: usize) -> Result<Pins, String> {
    let (accessor, selector) = native_header_gate(image, header)?;
    let context = fallible_context(image, accessor).ok_or("missing fallible Workspace Context accessor")?;
    arguments::forwards(image, context, 3).map_err(|err| err.describe("Pins Workspace context access"))?;

    let mut callers = image
        .callers(selector)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect::<Vec<_>>();
    callers.sort_unstable();
    callers.dedup();
    choose(callers, Survivors::One, |(open, end)| {
        let provider = stock_wrapper(image, open, end, accessor, selector)
            .ok_or_else(|| "missing explicit channel, eligibility guard or anchor dispatch".to_owned())?;
        confirms_registration(image, provider)
            .then_some(Pins {
                open,
                context,
                eligible: selector,
                provider,
            })
            .ok_or_else(|| "Pins provider registration missing or ambiguous".to_owned())
    })
    .named("explicit native Pins opener")
}

struct Native {
    pins: Pins,
    button: pins_clickable::StockButton,
}

static NATIVE: OnceLock<Native> = OnceLock::new();
static INSTALLER: AtomicUsize = AtomicUsize::new(0);

fn bound_header() -> Option<(u64, usize, *const usize)> {
    let channel = HEADER_CHANNEL.get()?;
    let (token, mount) = super::super::current(channel)?;
    let cx = HEADER_CONTEXT.get();
    // SAFETY: the render hook scopes Context to the active header draw.
    if cx.is_null() || unsafe { cx.add(1).read() as u64 } != mount.workspace {
        return None;
    }
    Some((channel, token, cx))
}

pub(super) fn header_button() -> Option<[u64; 4]> {
    let native = NATIVE.get()?;
    let (channel, token, cx) = bound_header()?;
    // SAFETY: bound_header checked the typed Workspace Context and confines it to this header draw.
    unsafe {
        let app = cx.read() as *mut c_void;
        if app.is_null() {
            return None;
        }
        let borrow: extern "C-unwind" fn(u32, u32, *mut c_void) -> *const c_void =
            std::mem::transmute(native.pins.context);
        let workspace_id = cx.add(1).read() as u64;
        let workspace = borrow(workspace_id as u32, (workspace_id >> 32) as u32, app);
        let rejects: extern "C-unwind" fn(u64, *const c_void) -> u8 = std::mem::transmute(native.pins.eligible);
        let provider: extern "C-unwind" fn(*mut c_void) -> usize = std::mem::transmute(native.pins.provider);
        if workspace.is_null() {
            return None;
        }
        if rejects(channel, workspace) != 0 {
            return None;
        }
        if provider(app) == 0 {
            return None;
        }
        Some(
            native
                .button
                .compact_button(app, [token as u64, state::account_generation()], activate),
        )
    }
}

extern "C-unwind" fn retarget(out: *mut u8, button: *mut u8, capture: *mut u8) -> *mut u8 {
    if !HEADER_CONTEXT.get().is_null() {
        STOCK_PINS.set(true);
    }
    // SAFETY: installation verifies the original Clickable listener setter. It consumes the supplied button and capture.
    let original: extern "C-unwind" fn(*mut u8, *mut u8, *mut u8) -> *mut u8 =
        unsafe { std::mem::transmute(INSTALLER.load(Ordering::Acquire)) };
    let result = original(out, button, capture);
    let _ = std::panic::catch_unwind(|| {
        if result == out
            && !out.is_null()
            && gpui::is_ready()
            && let Some(native) = NATIVE.get()
            && let Some((_, token, _)) = bound_header()
        {
            // SAFETY: the original initialized out with the stock button. Replace its listener without changing style.
            unsafe {
                native
                    .button
                    .replace_listener(out, [token as u64, state::account_generation()], activate)
            };
        }
    });
    result
}

fn activate([token, account]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    let channel = super::super::active();
    let Some(native) = NATIVE.get() else { return };
    if app.is_null()
        || window.is_null()
        || window as usize != Gpui::main_window()
        || state::account_generation() != account
        || super::super::mount_token(channel) != Some(token as usize)
    {
        return;
    }
    // SAFETY: the native Clickable lends Window and App synchronously, through the end of this callback.
    let Some(anchor) = (unsafe { native.button.anchor(bounds) }) else {
        return;
    };
    // SAFETY: App is live on the GPUI thread. Revalidate before borrowing the workspace.
    if !unsafe { super::super::still_mounted(app, channel, token as usize) } {
        return;
    }
    open_channel::update_workspace(app, |workspace, cx| {
        if state::account_generation() != account || super::super::mount_token(channel) != Some(token as usize) {
            return;
        }
        // SAFETY: this lease lends the typed Workspace and Context. The native opener rechecks
        // the channel selector and uses the borrowed Window before returning.
        unsafe {
            let open: extern "C-unwind" fn(*mut c_void, u64, f32, f32, *mut c_void, *mut c_void) =
                std::mem::transmute(native.pins.open);
            indicator::with_activation(channel, token as usize, account, || {
                open(workspace, channel, anchor[0], anchor[1], window, cx);
            });
        }
    });
}

pub(super) fn install(image: &Image, header: usize) -> Result<(), String> {
    let pins = locate(image, header)?;
    let button = pins_clickable::stock(image, header)?;
    let (site, callee) = button.installer();
    let provider = pins.provider;
    replace_direct_call(image, site, callee, retarget as *const () as usize, || {
        NATIVE
            .set(Native { pins, button })
            .map_err(|_| "Pins already installed")?;
        INSTALLER.store(callee, Ordering::Release);
        Ok(())
    })?;
    if let Err(error) = indicator::install(image, header, provider) {
        crate::log(&format!("sidebar chat: Pins indicator unavailable: {error}"));
    }
    Ok(())
}

#[test]
fn locates_stock_sidebar_pins_eligibility_and_explicit_wrapper() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (header, ..) = super::locate_rows(&image).unwrap();
    let pins = locate(&image, header).unwrap();
    let mut witness = crate::utils::pins::Pins::open(&image, "sidebar_pins");
    witness.address("open", pins.open);
    witness.address("context", pins.context);
    witness.address("eligible", pins.eligible);
    witness.address("provider", pins.provider);
}
