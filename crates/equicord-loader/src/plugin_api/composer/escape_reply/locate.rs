#[cfg(test)]
use super::open_channel;
use super::{Image, PANE_TYPE, owner};
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
// chat::EscapeChannels first asks the main pane, then runs the same
// ChatPaneView update on an optional thread if the main pane declined.
// Both handled branches jump to the same cleanup. Do not match the
// other root/handle/clone sequence that tests a missing panel instead.
use crate::utils::{
    arguments,
    flow::{self, Value},
    ops::{Op, Target},
};
use std::ops::ControlFlow;

fn direct(i: &Instruction) -> Option<usize> {
    (i.mnemonic() == Mnemonic::Call && i.op0_kind() == OpKind::NearBranch64).then(|| i.near_branch_target() as usize)
}

// The type name and the callback must be arguments to this exact entity update.
fn pane_callback(image: &Image, start: usize, at: usize, update: usize) -> Option<usize> {
    let table = flow::walk(image, start, at.checked_add(5)?, |ins, state| {
        if ins.at == at
            && matches!(ins.op,Op::Call(Target::Direct(target)) if target==update)
            && let Value::Address(name) = state.argument(2)
            && state.argument(3) == Value::Constant(PANE_TYPE.len() as u64)
            && image.read(name, PANE_TYPE.len()) == Some(PANE_TYPE.as_bytes())
            && let Value::Address(table) = state.argument(5)
        {
            return ControlFlow::Break(table);
        }
        ControlFlow::Continue(())
    })?;
    let callback = image.read_uint(table + 24, 8)?;
    (image.read_uint(table, 8)? == 0
        && image.read_uint(table + 8, 8)? == 24
        && image.read_uint(table + 16, 8)? == 8
        && image.read_uint(table + 32, 8)? == callback
        && image.function_start(callback) == Some(callback))
    .then_some(callback)
}

fn candidate(image: &Image, a: owner::Access, root_call: usize, update: usize) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(root_call)?;
    let mut decoder = Decoder::with_ip(
        64,
        image.read(root_call, end - root_call)?,
        root_call as u64,
        DecoderOptions::NONE,
    );
    if direct(&decoder.decode()) != Some(a.root) {
        return None;
    }
    let tag = decoder.decode();
    let guard = decoder.decode();
    if tag.mnemonic() != Mnemonic::Cmp
        || tag.memory_base() != Register::RAX
        || tag.memory_displacement64() != a.tag as u64
        || tag.op1_kind() != OpKind::Immediate8
        || tag.immediate8() != 0
        || guard.mnemonic() != Mnemonic::Je
    {
        return None;
    }
    let mut code = decoder.into_iter().filter(|i| i.mnemonic() != Mnemonic::Nop);
    let panel = code.find(|i| i.ip() == guard.near_branch_target())?;
    if panel.mnemonic() != Mnemonic::Add
        || panel.op0_register() != Register::RAX
        || panel.op1_kind() != OpKind::Immediate32to64
        || panel.immediate32to64() != a.panel as i64
    {
        return None;
    }
    if code.find_map(|i| direct(&i))? != a.handle {
        return None;
    }
    let _clone = code.find_map(|i| direct(&i))?;
    let call = code.find(|i| direct(i).is_some())?;
    let main = direct(&call)?;
    let at = call.ip() as usize;
    let test = code.next()?;
    let handled = code.next()?;
    let present = code.next()?;
    let absent = code.next()?;
    if test.mnemonic() != Mnemonic::Test
        || test.op0_register() != Register::AL
        || test.op1_register() != Register::AL
        || handled.mnemonic() != Mnemonic::Jne
        || present.mnemonic() != Mnemonic::Cmp
        || present.op1_kind() != OpKind::Immediate8to32
        || present.immediate8to32() != 0
        || absent.mnemonic() != Mnemonic::Je
        || absent.near_branch_target() >= handled.near_branch_target()
    {
        return None;
    }
    let mut optional = code.take_while(|i| i.ip() < absent.near_branch_target());
    let side = optional.find(|i| direct(i).is_some())?;
    if direct(&side) != Some(update)
        || !optional.any(|i| i.mnemonic() == Mnemonic::Jne && i.near_branch_target() == handled.near_branch_target())
    {
        return None;
    }
    // The wrapper forwards (Workspace, Context, Window). Reject a hidden
    // output argument or a change in register order.
    flow::walk(image, start, at + 5, |ins, state| {
        if ins.at == at
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Argument(2)
            && state.argument(2) == Value::Argument(1)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    let (entry, limit) = image.function_bounds(main)?;
    if entry != main {
        return None;
    }
    let calls = image.calls_in(entry, limit);
    let [(_, root), (_, handle), (lease, target), ..] = calls.as_slice() else {
        return None;
    };
    if (*root, *handle, *target) != (a.root, a.handle, update)
        || pane_callback(image, entry, *lease, update)? != pane_callback(image, start, side.ip() as usize, update)?
    {
        return None;
    }
    arguments::forwards(image, main, 3).ok()?;
    Some((at, main))
}

fn unique(mut matches: impl Iterator<Item = (usize, usize)>) -> Option<(usize, usize)> {
    let found = matches.next()?;
    matches.next().is_none().then_some(found)
}

pub(super) fn site(image: &Image, update: usize) -> Option<(usize, usize)> {
    let access = owner::locate(image).ok()?;
    unique(
        image
            .call_refs(access.root)
            .into_iter()
            .filter_map(|at| candidate(image, access, at, update)),
    )
}

#[test]
fn escape_requires_one_matching_dispatch() {
    assert_eq!(unique(std::iter::empty()), None);
    assert_eq!(unique([(1, 2)].into_iter()), Some((1, 2)));
    assert_eq!(unique([(1, 2), (3, 4)].into_iter()), None);
}

#[test]
fn escape_channels_main_call_is_before_the_matching_side_update() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let update = open_channel::locate_update(&image).expect("GPUI entity update");
    let (at, main) = site(&image, update).expect("unique paired EscapeChannels updates");
    assert_eq!(site(&image, main), None);
    let access = owner::locate(&image).unwrap();
    let roots = image.call_refs(access.root);
    let repeat = roots
        .iter()
        .chain(&roots)
        .filter_map(|&root| candidate(&image, access, root, update));
    assert_eq!(unique(repeat), None);
    assert_eq!(image.function_start(main), Some(main));
    assert_ne!(image.function_start(at), Some(main));
}
