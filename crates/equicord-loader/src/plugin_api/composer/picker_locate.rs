use std::collections::BTreeSet;
use std::ops::ControlFlow;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};

use super::super::{PANE_TYPE, loaded};
use super::{Image, Layout};
use crate::patches::locate::functions_referencing;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::ops::{Op, Target};

// The renderer is called through a GPUI update closure. Match the vtable
// argument at the same call as the explicit ChatPaneView type name.
fn updates_pane(image: &Image, adapter: usize) -> bool {
    image.pointer_refs(adapter).into_iter().any(|slot| {
        let Some(vtable) = slot.checked_sub(4 * size_of::<usize>()) else {
            return false;
        };
        image.lea_refs(vtable).into_iter().any(|site| {
            let Some((start, end)) = image.function_bounds(site) else {
                return false;
            };
            flow::walk(image, start, end, |ins, state| {
                if let Op::Call(Target::Direct(_)) = ins.op
                    && state.argument(5) == Value::Address(vtable)
                    && let Value::Address(name) = state.argument(2)
                    && state.argument(3) == Value::Constant(PANE_TYPE.len() as u64)
                    && image.read(name, PANE_TYPE.len()) == Some(PANE_TYPE.as_bytes())
                {
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            })
            .is_some()
        })
    })
}

// The root and its adapter both skip the popup payload on the same
// discriminant. Follow the pane argument even when spilled to the stack.
fn closed_guard(image: &Image, entry: usize) -> Option<(usize, u32)> {
    let (_, end) = image.function_bounds(entry)?;
    flow::walk(image, entry, end, |ins, state| {
        if let Some(test) = state.test(ins)
            && !test.and
            && let Some((offset, 4)) = loaded(test.lhs, Holder::Argument(1))
            && offset > 0
            && let Value::Constant(closed) = test.rhs
            && let Ok(closed) = u32::try_from(closed)
        {
            return ControlFlow::Break((offset as usize, closed));
        }
        ControlFlow::Continue(())
    })
}

// Phoenix checks eligibility for the compose tabs with a leaf predicate.
// Match the switch on the same mode that selects the search placeholder.
fn modes(image: &Image, predicate: usize, field: usize) -> Option<u32> {
    let mut code = Decoder::with_ip(64, image.read(predicate, 64)?, predicate as u64, DecoderOptions::NONE);
    for _ in 0..16 {
        let read = code.decode();
        if read.code() != Code::Mov_r8_rm8
            || read.op0_register() != Register::CL
            || read.memory_base() != Register::RCX
            || read.memory_displacement64() != field as u64
        {
            continue;
        }
        let mask = code.decode();
        let shift = code.decode();
        let branch = code.decode();
        if mask.code() != Code::Mov_r32_imm32
            || mask.op0_register() != Register::EAX
            || shift.code() != Code::Shr_rm32_CL
            || shift.op0_register() != Register::EAX
            || branch.mnemonic() != Mnemonic::Jmp
        {
            return None;
        }
        let check = branch.near_branch_target() as usize;
        let mut tail = Decoder::with_ip(64, image.read(check, 8)?, check as u64, DecoderOptions::NONE);
        let bit = tail.decode();
        return (bit.code() == Code::And_AL_imm8 && bit.immediate8() == 1 && tail.decode().mnemonic() == Mnemonic::Ret)
            .then(|| mask.immediate32());
    }
    None
}

pub(crate) fn locate(image: &Image, (site, root): (usize, usize)) -> Result<Layout, String> {
    let (adapter, end) = image.function_bounds(site).ok_or("missing expression picker adapter")?;
    if !updates_pane(image, adapter)
        || flow::walk(image, adapter, end, |ins, state| {
            if ins.at == site && ins.op == Op::Call(Target::Direct(root)) && state.argument(1) == Value::Argument(1) {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_none()
    {
        return Err("expression picker does not forward the updated ChatPaneView".into());
    }
    let (popup, closed) = closed_guard(image, root)
        .filter(|&test| closed_guard(image, adapter) == Some(test))
        .ok_or("expression picker closed guard not shared with the adapter")?;
    let traps = functions_referencing(image, b"emoji-picker-trap");
    let labels = functions_referencing(image, b"SEARCH_FOR_STICKER");
    let (_, end) = image.function_bounds(root).ok_or("missing expression picker root")?;
    let mut keys = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    flow::walk::<()>(image, root, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op
            && let Some((low, size)) = loaded(state.argument(1), Holder::Argument(1))
            && let Some((high, high_size)) = loaded(state.argument(2), Holder::Argument(1))
            && low > popup as i64
            && high == low + i64::from(size)
            && high_size == size
        {
            if size == 4 && traps.contains(&at) {
                keys.insert(low as usize);
            }
            if size == 8 && labels.contains(&at) {
                kinds.insert(low as usize);
            }
        }
        ControlFlow::Continue(())
    });
    let unique = |set: BTreeSet<usize>| (set.len() == 1).then(|| *set.first().unwrap());
    let trap = unique(keys).ok_or("expression picker trap identity not unique")?;
    let mode = unique(kinds).ok_or("expression picker search mode not unique")?;
    let masks: BTreeSet<_> = image
        .calls_in(root, end)
        .into_iter()
        .filter_map(|(_, callee)| modes(image, callee, mode - popup))
        .collect();
    if masks.len() != 1 {
        return Err("expression picker tab predicate not unique".into());
    }
    Ok(Layout {
        popup,
        closed,
        mode,
        modes: *masks.first().unwrap(),
        trap,
    })
}
