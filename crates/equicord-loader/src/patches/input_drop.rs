//! Window::dispatch_event consumes PlatformInput. When a key is handled
//! before dispatch, release its String and optional key_char in Phoenix.
use std::sync::OnceLock;

#[cfg(target_arch = "x86_64")]
use iced_x86::{Mnemonic, Register};

use super::{KEY_DOWN, KEY_UP};
#[cfg(target_arch = "x86_64")]
use crate::patches::locate::{x86_code, x86_has_immediate};
use crate::utils::image::Image;

type DropInput = unsafe extern "C-unwind" fn(*const u8);
static DROP: OnceLock<DropInput> = OnceLock::new();

#[cfg(target_arch = "x86_64")]
fn drops_keys(image: &Image, function: usize) -> bool {
    // Use the image ABI so offline locator runs can check non-host binaries.
    let argument = if image.read(image.base, 2) == Some(b"MZ") {
        Register::RCX
    } else {
        Register::RDI
    };
    let body = x86_code(image, function, function + 128);
    let Some(first) = body.first() else { return false };
    if first.mnemonic() != Mnemonic::Mov
        || first.memory_base() != argument
        || first.memory_displacement64() != 0
        || first.memory_size().size() != 4
    {
        return false;
    }
    // The two adjacent key variants share one Keystroke destructor.
    let Some(index) = body
        .iter()
        .take(5)
        .position(|i| i.mnemonic() == Mnemonic::Sub && x86_has_immediate(i, KEY_DOWN.into()))
    else {
        return false;
    };
    let Some([test, zero, cmp, one]) = body
        .windows(4)
        .skip(index + 1)
        .take(5)
        .find(|p| p[0].mnemonic() == Mnemonic::Test)
    else {
        return false;
    };
    let key = zero.near_branch_target() as usize;
    if zero.mnemonic() != Mnemonic::Je
        || one.mnemonic() != Mnemonic::Je
        || one.near_branch_target() as usize != key
        || test.op0_register() != test.op1_register()
        || test.op0_register() != cmp.op0_register()
        || cmp.mnemonic() != Mnemonic::Cmp
        || !x86_has_immediate(cmp, (KEY_UP - KEY_DOWN).into())
    {
        return false;
    }
    let Some([offset, tail]) = body.windows(2).find(|p| p[0].ip() as usize == key) else {
        return false;
    };
    if offset.mnemonic() != Mnemonic::Add
        || offset.op0_register() != argument
        || !x86_has_immediate(offset, 8)
        || !tail.is_jmp_short_or_near()
    {
        return false;
    }
    let drop_key = tail.near_branch_target() as usize;
    let Some((start, end)) = image.function_bounds(drop_key) else {
        return false;
    };
    if start != drop_key || end - start > 256 {
        return false;
    }
    let key = x86_code(image, start, end);
    key.iter()
        .any(|i| i.mnemonic() == Mnemonic::Cmp && i.memory_displacement64() == 24 && x86_has_immediate(i, u64::MAX))
        && key
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Add && i.op0_register() == argument && x86_has_immediate(i, 24))
}

#[cfg(target_arch = "x86_64")]
fn locate(image: &Image, dispatch: usize) -> Result<usize, String> {
    use crate::utils::image::Callees;

    let mut calls = image.callees(dispatch, Callees::CALLS);
    calls.sort_unstable();
    // GPUI uses the same destructor both on immediate return and after dispatch.
    let mut found = calls
        .chunk_by(|a, b| a == b)
        .filter(|group| group.len() > 1 && drops_keys(image, group[0]));
    let only = found.next().ok_or("missing PlatformInput destructor")?[0];
    if found.next().is_some() {
        return Err("ambiguous PlatformInput destructor".into());
    }
    Ok(only)
}

#[cfg(target_arch = "aarch64")]
use locate_arm64 as locate;

#[cfg(any(test, target_arch = "aarch64"))]
fn arm64_key_branch(head: &[crate::utils::arm64::Ins]) -> Option<usize> {
    use crate::utils::arm64::{Addressing, Ins};

    head.windows(4).find_map(|window| match window {
        [
            Ins::Load {
                rt,
                rn: 0,
                offset: 0,
                size: 4,
                mode: Addressing::Offset,
                simd: false,
            },
            Ins::Add {
                rd,
                rn,
                imm,
                flags: false,
            },
            Ins::Add {
                rd: 31,
                rn: cmp,
                imm: upper,
                flags: true,
            },
            Ins::BCond { cond: 9, target },
        ] if rn == rt && cmp == rd && *imm == -i64::from(KEY_DOWN) && *upper == -i64::from(KEY_UP - KEY_DOWN) => {
            Some(*target)
        }
        _ => None,
    })
}

#[cfg(any(test, target_arch = "aarch64"))]
fn locate_arm64(image: &Image, dispatch: usize) -> Result<usize, String> {
    use crate::utils::arm64::{Addressing, Ins, decode};
    use crate::utils::ops::{self, Op, Reg};

    let instruction = |at| image.read_uint(at, 4).map(|word| decode(word as u32, at));
    let (_, end) = image.function_bounds(dispatch).ok_or("missing dispatch bounds")?;
    // Dispatch keeps the owned event in a callee-saved register across calls.
    let (save_at, saved) = (dispatch..(dispatch + 96).min(end))
        .step_by(4)
        .find_map(|at| match instruction(at)? {
            Ins::MovReg {
                rd: rd @ 19..=28,
                rm: 1,
            } => Some((at, rd)),
            _ => None,
        })
        .ok_or("missing saved PlatformInput argument")?;
    let body = ops::code(image, dispatch, end);
    if body.iter().enumerate().any(|(index, ins)| {
        let epilogue_restore = || {
            // A stack restore of the saved register may occur on an early
            // return before later blocks in address order. It must exit
            // directly, without reaching another possible destructor call.
            matches!(ins.op, Op::Load { mem, .. } if mem.base == Some(Reg::SP))
                && body[index + 1..]
                    .iter()
                    .take(16)
                    .find(|next| {
                        matches!(
                            next.op,
                            Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Return | Op::Trap
                        )
                    })
                    .is_some_and(|next| matches!(next.op, Op::Return))
        };
        (ins.at < save_at
            && (ins.writes & Reg(1).bit() != 0
                || matches!(ins.op, Op::Branch(_) | Op::Jump(_) | Op::Call(_) | Op::Return)))
            || (ins.at > save_at && ins.writes & Reg(saved).bit() != 0 && !epilogue_restore())
    }) {
        return Err("unproven saved PlatformInput register".into());
    }
    let is_key_drop = |target| {
        let Some((start, stop)) = image.function_bounds(target) else {
            return false;
        };
        if start != target || stop - start > 512 {
            return false;
        }
        let head: Vec<_> = (start..(start + 48).min(stop))
            .step_by(4)
            .filter_map(instruction)
            .collect();
        let Some(branch) = arm64_key_branch(&head).filter(|branch| (start..stop).contains(branch)) else {
            return false;
        };
        let Some(Ins::Add {
            rd: 0,
            rn: 0,
            imm: 8,
            flags: false,
        }) = instruction(branch)
        else {
            return false;
        };
        let Some(Ins::B(key)) = instruction(branch + 4) else {
            return false;
        };
        let Some((key_start, key_end)) = image.function_bounds(key) else {
            return false;
        };
        if key_start != key || key_end - key_start > 256 {
            return false;
        }
        // The Keystroke drop glue checks the Option<String> niche at +24.
        ((key + 4)..key_end).step_by(4).any(|at| {
            matches!(
                (instruction(at - 4), instruction(at)),
                (Some(Ins::Load { rt, rn: 0, offset: 24, size: 8, mode: Addressing::Offset, simd: false }),
                 Some(Ins::Add { rd: 31, rn, imm: 1, flags: true })) if rt == rn
            )
        })
    };
    let mut calls: Vec<_> = image
        .calls_in(dispatch, end)
        .into_iter()
        .filter_map(|(at, target)| {
            (at > save_at && matches!(instruction(at - 4), Some(Ins::MovReg { rd: 0, rm }) if rm == saved))
                .then_some(target)
        })
        .collect();
    calls.sort_unstable();
    let mut candidates = calls
        .chunk_by(|a, b| a == b)
        .filter(|group| group.len() > 1 && is_key_drop(group[0]));
    let target = candidates.next().ok_or("missing PlatformInput destructor")?[0];
    if candidates.next().is_some() {
        return Err("ambiguous PlatformInput destructor".into());
    }
    Ok(target)
}

pub(super) fn install(image: &Image, dispatch: usize) -> Result<(), String> {
    let drop_input = locate(image, dispatch)?;
    // SAFETY: both input exits call the single-argument PlatformInput drop glue.
    DROP.get_or_init(|| unsafe { std::mem::transmute::<usize, DropInput>(drop_input) });
    Ok(())
}

pub(super) fn available() -> bool {
    DROP.get().is_some()
}

pub(super) unsafe fn release(event: *const u8) {
    let drop_input = DROP.get().expect("drop registered before consuming input");
    // SAFETY: ownership passes from the dispatch detour exactly once on a consumed key.
    unsafe { drop_input(event) }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn cancelled_keys_use_the_native_input_destructor() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let dispatch = super::locate_dispatch_event(&image).unwrap();
    let drop_input = locate(&image, dispatch).unwrap();
    assert!(!drops_keys(&image, dispatch));
    crate::utils::pins::Pins::open(&image, "keyboard_input").address("drop_input", drop_input);
}

#[test]
fn arm64_cancelled_keys_require_proven_dispatch_ownership() {
    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            continue;
        };
        if image.arm64 {
            let dispatch = super::passive_keyboard_entry(&image).unwrap();
            // Missing proof means observer-only operation. A located target must be distinct from dispatch.
            if let Ok(target) = locate_arm64(&image, dispatch) {
                assert_ne!(target, dispatch);
            }
        }
    }
}

#[test]
fn arm64_key_drop_branch_requires_the_exact_key_tag_range() {
    use crate::utils::arm64::{Addressing, Ins};

    let mut head = [
        Ins::Load {
            rt: 12,
            rn: 0,
            offset: 0,
            size: 4,
            mode: Addressing::Offset,
            simd: false,
        },
        Ins::Add {
            rd: 14,
            rn: 12,
            imm: -7,
            flags: false,
        },
        Ins::Add {
            rd: 31,
            rn: 14,
            imm: -1,
            flags: true,
        },
        Ins::BCond { cond: 9, target: 256 },
    ];
    assert_eq!(arm64_key_branch(&head), Some(256));
    head[2] = Ins::Add {
        rd: 31,
        rn: 13,
        imm: -1,
        flags: true,
    };
    assert_eq!(arm64_key_branch(&head), None);
}
