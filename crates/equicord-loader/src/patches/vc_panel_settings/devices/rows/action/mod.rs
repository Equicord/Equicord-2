//! Distinguish the borrowed row action from its consuming sibling.
mod account;
mod analytics;

use super::{allocation, callbacks, load, store, stride, unique};
use crate::patches::locate::{x86_body, x86_has_immediate};
use crate::utils::image::{Callees, Image};
#[cfg(test)]
use crate::utils::pins::Pins;
use iced_x86::{Instruction, Mnemonic, Register};

fn moved(i: &Instruction, to: Register, from: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == to && i.op1_register() == from
}

fn adapter_edge(code: &[Instruction], clone: usize) -> Option<(usize, usize)> {
    use Register::{BL, EBX, ECX, R8, R9, R14, RCX, RDI, RDX, RSI, RSP, XMM0};
    let mut calls = code.iter().enumerate().filter(|(_, i)| i.is_call_near());
    let (first, copy) = calls.next()?;
    let (last, send) = calls.next()?;
    if calls.next().is_some() || copy.near_branch_target() as usize != clone {
        return None;
    }
    // Keep the live App and capture, read its kind and clone the owned ID.
    let [.., app, capture, kind, buffer, out, source] = &code[..first] else {
        return None;
    };
    if !moved(app, RSI, R8)
        || !moved(capture, RDI, RCX)
        || kind.op0_register() != BL
        || !load(kind, RCX, 40)
        || buffer.mnemonic() != Mnemonic::Lea
        || buffer.op0_register() != R14
        || !load(buffer, RSP, 32)
        || !moved(out, RCX, R14)
        || !moved(source, RDX, RDI)
    {
        return None;
    }
    // The adapter takes the second copy and the original analytics pair.
    let [location, options, empty, pair, kind, id, app] = &code[first + 1..last] else {
        return None;
    };
    (load(location, RDI, 24)
        && location.op0_register() == XMM0
        && options.mnemonic() == Mnemonic::Lea
        && options.op0_register() == R8
        && load(options, RSP, 56)
        && store(empty, R8, 0)
        && x86_has_immediate(empty, 0)
        && store(pair, R8, 16)
        && pair.op1_register() == XMM0
        && moved(kind, ECX, EBX)
        && moved(id, RDX, R14)
        && moved(app, R9, RSI))
    .then_some((send.ip() as usize, send.near_branch_target() as usize))
}

struct Action {
    call: usize,
    builder: usize,
    constructor: usize,
    borrow: usize,
    adapter_call: usize,
    adapter: usize,
}

fn action(image: &Image, row: usize) -> Option<Action> {
    use Register::{R8L, R13, RCX, RDI, RDX, RSI, RSP};
    let (_, code) = x86_body(image, row)?;
    if !stride(&code, 112) {
        return None;
    }
    // Another helper takes the same registers. Only the ID clone is
    // guarded by the absent-row sentinel on the addressed record.
    let clone = unique(code.windows(6).filter_map(|part| {
        let [row, sentinel, skip, out, source, call] = part else {
            return None;
        };
        (row.mnemonic() == Mnemonic::Lea
            && row.op0_register() == R13
            && sentinel.mnemonic() == Mnemonic::Cmp
            && sentinel.memory_base() == row.memory_base()
            && sentinel.memory_index() == row.memory_index()
            && x86_has_immediate(sentinel, u64::MAX)
            && skip.mnemonic() == Mnemonic::Je
            && skip.near_branch_target() > call.ip()
            && moved(out, RCX, RDI)
            && moved(source, RDX, R13)
            && call.is_call_near())
        .then(|| call.near_branch_target() as usize)
    }))?;
    let call = unique(code.windows(5).filter_map(|part| {
        let [capture, out, item, variant, call] = part else {
            return None;
        };
        (store(capture, RSP, 32)
            && capture.op1_register() == RDI
            && out.mnemonic() == Mnemonic::Lea
            && out.op0_register() == RCX
            && item.mnemonic() == Mnemonic::Lea
            && item.op0_register() == RDX
            && variant.op0_register() == R8L
            && x86_has_immediate(variant, 2)
            && call.is_call_near())
        .then_some(call)
    }))?;
    let builder = call.near_branch_target() as usize;
    let (_, body) = x86_body(image, builder)?;
    let constructor = unique(
        image
            .callees(builder, Callees::CALLS)
            .into_iter()
            .filter(|&f| allocation(image, f)),
    )?;
    // Read the vtable actually stored in the action entry alongside its allocation.
    let table = unique(body.windows(4).filter_map(|part| {
        let [data, table, slot, tag] = part else { return None };
        (store(data, RSI, 16)
            && data.op1_register() == RDI
            && table.mnemonic() == Mnemonic::Lea
            && table.is_ip_rel_memory_operand()
            && store(slot, RSI, 24)
            && slot.op1_register() == table.op0_register()
            && store(tag, RSI, 0)
            && x86_has_immediate(tag, 2))
        .then(|| table.ip_rel_memory_address() as usize)
    }))?;
    if image.read_uint(table + 8, 8)? != 48 || image.read_uint(table + 16, 8)? != 8 {
        return None;
    }
    let borrow = image.read_uint(table + 32, 8)?;
    let ((start, _), callback) = x86_body(image, borrow)?;
    let (adapter_call, adapter) = adapter_edge(&callback, clone)?;
    (start == borrow && image.function_start(adapter) == Some(adapter)).then_some(Action {
        call: call.ip() as usize,
        builder,
        constructor,
        borrow,
        adapter_call,
        adapter,
    })
}

fn locate(image: &Image, open: usize) -> Option<Action> {
    let (site, _) = super::locate(image, open)?;
    let builder = image.function_start(site)?;
    let (_, render) = unique(callbacks(image, builder, 48).into_iter())?;
    let calls = |at| image.callees(at, Callees::CALLS).into_iter();
    unique(calls(render).flat_map(calls).filter_map(|row| action(image, row)))
}

pub(in super::super) fn account_resolver(image: &Image, open: usize, helper: usize) -> Option<usize> {
    let (_, owner) = locate_account(image, open, helper)?;
    Some(owner.resolve.0)
}

fn locate_account(image: &Image, open: usize, helper: usize) -> Option<(Action, account::Account)> {
    let found = locate(image, open)?;
    let owner = account::locate(image, found.adapter, helper)?;
    // Only publish the resolver when the nested edges still belong to the
    // expected unwind functions.
    let inside = |site, function| image.function_start(site) == Some(function);
    if !inside(found.adapter_call, found.borrow)
        || !inside(owner.check_first, owner.resolve.0)
        || !inside(owner.check_second, owner.resolve.0)
        || !inside(owner.missing, owner.resolve.0)
        || image.function_start(found.call).is_none()
        || ![
            found.builder,
            found.constructor,
            owner.registry,
            owner.lookup,
            owner.key,
            owner.choose,
        ]
        .into_iter()
        .all(|at| inside(at, at))
    {
        return None;
    }
    Some((found, owner))
}

/// Native address witness for the account-bound selection path.
pub(in super::super) struct SelectionAdapter {
    pub(in super::super) adapter: usize,
    pub(in super::super) drop_device_id: usize,
    pub(in super::super) account_resolver: usize,
}

pub(in super::super) fn selection_adapter(image: &Image, open: usize, helper: usize) -> Option<SelectionAdapter> {
    let (action, owner) = locate_account(image, open, helper)?;
    let proof = analytics::locate(image, action.adapter, owner.choose, owner.resolve.0)?;
    Some(SelectionAdapter {
        adapter: proof.adapter,
        drop_device_id: proof.string_drop,
        account_resolver: owner.resolve.0,
    })
}

#[test]
fn locates_borrowed_device_action_and_settings_adapter() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::super::locate(&image).unwrap();
    let found = locate(&image, picker.open).expect("unique device action and borrowed adapter call");
    let (_, mut callback) = x86_body(&image, found.borrow).unwrap();
    let clone = callback.iter().find(|i| i.is_call_near()).unwrap().near_branch_target() as usize;
    assert!(adapter_edge(&callback, found.adapter).is_none());
    let kind = callback.iter_mut().find(|i| load(i, Register::RCX, 40)).unwrap();
    kind.set_memory_displacement64(32);
    assert!(adapter_edge(&callback, clone).is_none());
    let mut pins = Pins::open(&image, "voice_device_action");
    pins.address("adapter", found.adapter);
    pins.address("adapter_call", found.adapter_call);
    pins.address("borrow", found.borrow);
    pins.address("builder", found.builder);
    pins.address("call", found.call);
    pins.address("constructor", found.constructor);
    let helper = crate::plugin_api::streamer_mode::locate_account_key(&image).unwrap();
    let owner = account::locate(&image, found.adapter, helper).expect("native account key round trip");
    account::check_mutations(&image, &owner);
    let mut account = Pins::open(&image, "voice_device_account");
    account.address("check_first", owner.check_first);
    account.address("check_second", owner.check_second);
    account.address("choose", owner.choose);
    account.address("key", owner.key);
    account.address("lookup", owner.lookup);
    account.address("missing", owner.missing);
    account.address("registry", owner.registry);
    account.address("resolve", owner.resolve.0);
}
