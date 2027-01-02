//! Offline witness for the native Go Live completion. Change Source has a
//! separate presentation callback and is not attributed by this witness.

#[path = "app_picker_tests.rs"]
mod app_picker_tests;
#[path = "existing_picker_tests.rs"]
mod existing_picker_tests;

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::{functions_referencing, x86_body, x86_has_immediate};
use crate::utils::image::Image;
use crate::utils::pins::Pins;

fn only<T>(mut candidates: Vec<T>, label: &str) -> T {
    assert_eq!(candidates.len(), 1, "{label} must be unique");
    candidates.pop().unwrap()
}

fn direct(ins: &Instruction) -> Option<usize> {
    ins.is_call_near().then(|| ins.near_branch_target() as usize)
}

fn mov(ins: &Instruction, to: Register, from: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == to && ins.op1_register() == from
}

fn immediate_to_memory(ins: &Instruction, base: Register, offset: u64, value: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov
        && ins.op0_kind() == OpKind::Memory
        && ins.memory_base() == base
        && ins.memory_displacement64() == offset
        && x86_has_immediate(ins, value)
}

fn engine_wrapper(image: &Image, panic: &[u8]) -> usize {
    only(
        image
            .find(panic)
            .into_iter()
            .filter_map(|at| at.checked_sub(1))
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|at| image.function_start(at))
            .collect(),
        "engine wrapper panic descriptor",
    )
}

#[test]
fn locates_go_live_completion_call_guard_dispatch_and_release() {
    use Register::{AL, CL, R14, RAX, RCX, RDI, RDX, RSI};

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let closed = functions_referencing(&image, b"go live picker: the system picker was closed");
    let busy = functions_referencing(&image, b"go live picker: a pick is already up");
    let moved = functions_referencing(
        &image,
        b"go live picker: the call moved during the pick; its pick is released",
    );
    let complete = only(
        moved
            .intersection(&closed)
            .copied()
            .filter(|at| busy.contains(at))
            .collect(),
        "Go Live picker completion",
    );
    let (_, code) = x86_body(&image, complete).unwrap();
    assert!(code.iter().take(16).any(|ins| mov(ins, R14, RDX)));

    // In call mode the native option tag and the saved call key must both
    // match. A failed comparison calls the release helper with the same client.
    let (current_call, reject_site, release) = only(
        code.windows(15)
            .filter_map(|seq| {
                let [
                    mode,
                    mode_branch,
                    _,
                    context,
                    current,
                    _,
                    flag,
                    missing,
                    key,
                    changed,
                    reject,
                    accept,
                    _,
                    same,
                    drop,
                ] = seq
                else {
                    return None;
                };
                (mode.mnemonic() == Mnemonic::Cmp
                    && mode.op0_register() == RSI
                    && x86_has_immediate(mode, 1)
                    && mode_branch.mnemonic() == Mnemonic::Jne
                    && mov(context, RCX, R14)
                    && flag.mnemonic() == Mnemonic::Test
                    && flag.op0_register() == AL
                    && x86_has_immediate(flag, 1)
                    && missing.mnemonic() == Mnemonic::Sete
                    && missing.op0_register() == AL
                    && key.mnemonic() == Mnemonic::Cmp
                    && key.op0_register() == RDX
                    && key.op1_register() == RDI
                    && changed.mnemonic() == Mnemonic::Setne
                    && changed.op0_register() == CL
                    && reject.mnemonic() == Mnemonic::Or
                    && reject.op0_register() == CL
                    && reject.op1_register() == AL
                    && accept.mnemonic() == Mnemonic::Je
                    && accept.near_branch_target() == mode_branch.near_branch_target()
                    && accept.near_branch_target() > drop.ip()
                    && mov(same, RCX, R14))
                .then_some((direct(current)?, drop.ip() as usize, direct(drop)?))
            })
            .collect(),
        "current call and cancellation branch",
    );
    let (_, release_code) = x86_body(&image, release).unwrap();
    let release_engine_site = only(
        release_code
            .windows(4)
            .filter_map(|seq| {
                let [slot, engine, target, call] = seq else { return None };
                (slot.mnemonic() == Mnemonic::Mov
                    && slot.op0_register() == RDX
                    && slot.memory_base() == RDX
                    && slot.memory_displacement64() == 0x188
                    && mov(engine, RCX, RAX)
                    && mov(target, RAX, RDX)
                    && call.mnemonic() == Mnemonic::Call
                    && call.is_ip_rel_memory_operand())
                .then_some(call.ip() as usize)
            })
            .collect(),
        "native capture release slot",
    );
    let release_engine = engine_wrapper(&image, b"the engine library's release_capture_picked_stream panicked: ");
    let devices = engine_wrapper(&image, b"the engine library's devices panicked: ");
    assert!(
        image
            .pointer_refs(release_engine)
            .iter()
            .any(|&at| image.read_uint(at + 8, 8) == Some(devices))
    );

    let (dispatch_site, dispatch) = only(
        code.windows(5)
            .filter_map(|seq| {
                let [tag, kind, reset, context, call] = seq else {
                    return None;
                };
                (immediate_to_memory(tag, RDX, 8, 0x28)
                    && immediate_to_memory(kind, RDX, 0, 8)
                    && immediate_to_memory(reset, Register::RBP, reset.memory_displacement64(), 0)
                    && mov(context, RCX, R14))
                .then_some((call.ip() as usize, direct(call)?))
            })
            .collect(),
        "owned picker event dispatch",
    );
    let mut pins = Pins::open(&image, "voice_capture_completion");
    pins.address("complete", complete);
    pins.address("current_call", current_call);
    pins.address("dispatch", dispatch);
    pins.address("dispatch_site", dispatch_site);
    pins.address("reject_site", reject_site);
    pins.address("release", release);
    pins.address("release_engine", release_engine);
    pins.address("release_engine_site", release_engine_site);
}
