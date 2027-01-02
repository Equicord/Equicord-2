//! Native snapshot witnesses. The provider may return cached
//! data. Even an initialized report can contain uninitialized variant storage.

pub(crate) mod membership;
mod normalize;

use super::super::streams::Controller;
use super::rows::{load, menu_items, unique};
use super::store;
use crate::patches::locate::{x86_body, x86_entry, x86_has_immediate};
use crate::utils::image::{Callees, Image};
#[cfg(test)]
use crate::utils::pins::Pins;
use iced_x86::{Instruction, Mnemonic, Register};
use std::collections::BTreeSet;

// The wrapper and cached copy independently agree on this extent. The native
// caller also uses an 8 mod 16 stack address for the same result. The three
// vectors contain machine words. The report itself remains opaque.
const EXTENT: u64 = 352;
const ALIGN: u64 = 8;

struct Report {
    controller: Controller,
    provider: usize,
    release: usize,
    client_release: usize,
    engine: usize,
}

fn direct(i: &Instruction) -> Option<usize> {
    i.is_call_near().then(|| i.near_branch_target() as usize)
}

fn stack(i: &Instruction, dst: Register) -> Option<u64> {
    (i.mnemonic() == Mnemonic::Lea && i.op0_register() == dst && i.memory_base() == Register::RBP)
        .then(|| i.memory_displacement64())
}

fn engine_wrapper(image: &Image, slot: u64) -> Option<usize> {
    // The panic descriptor starts with a single length byte.
    let text = b"the engine library's devices panicked: ";
    let wrapper = unique(
        image
            .find(text)
            .into_iter()
            .filter_map(|at| at.checked_sub(1))
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_start(site)),
    )?;
    let (_, code) = x86_body(image, wrapper)?;
    let method = code
        .iter()
        .position(|i| load(i, Register::RAX, slot) && i.op0_register() == Register::RAX)?;
    let copy = code
        .iter()
        .position(|i| i.op0_register() == Register::R8D && x86_has_immediate(i, EXTENT))?;
    (method < copy
        && code[method..copy]
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Call && i.is_ip_rel_memory_operand())
        && code.get(copy + 1)?.op1_register() == Register::RSI
        && direct(code.get(copy + 2)?).is_some()
        && covered(&code, &[code[copy + 2].ip()]))
    .then_some(wrapper)
}

// Win64 RSP is 16-aligned at a call. An independent caller places the
// report halfway between 16-byte boundaries and passes that same address
// to cleanup. A 16-aligned menu slot alone would not establish this.
fn alignment_witness(image: &Image, provider: usize, cleanup: usize) -> bool {
    use Register::{RBP, RCX, RSP};
    image.call_refs(provider).into_iter().any(|site| {
        let Some((_, body)) = x86_body(image, site) else {
            return false;
        };
        let Some(frame) = body
            .iter()
            .position(|i| i.mnemonic() == Mnemonic::Lea && i.op0_register() == RBP && load(i, RSP, 128))
        else {
            return false;
        };
        let Some(at) = body.iter().position(|i| i.ip() as usize == site) else {
            return false;
        };
        if at < frame + 3 || direct(&body[at]) != Some(provider) {
            return false;
        }
        let Some(offset) = stack(&body[at - 2], RCX) else {
            return false;
        };
        offset % 16 == ALIGN
            && body[at..]
                .windows(2)
                .any(|pair| stack(&pair[0], RCX) == Some(offset) && direct(&pair[1]) == Some(cleanup))
    })
}

// Follow both arms of every conditional. Stop only at a verified initialization
// site or a trap. A newly introduced early return must fail the test.
fn covered(code: &[Instruction], initialized: &[u64]) -> bool {
    let mut todo = vec![0usize];
    let mut visited = BTreeSet::new();
    while let Some(index) = todo.pop() {
        let Some(i) = code.get(index) else { return false };
        if !visited.insert(index) || initialized.contains(&i.ip()) || i.mnemonic() == Mnemonic::Ud2 {
            continue;
        }
        if i.is_jcc_short_or_near() || i.is_jmp_short_or_near() {
            let Ok(target) = code.binary_search_by_key(&i.near_branch_target(), |ins| ins.ip()) else {
                return false;
            };
            todo.push(target);
            if i.is_jmp_short_or_near() {
                continue;
            }
        }
        if matches!(i.mnemonic(), Mnemonic::Jmp | Mnemonic::Ret) {
            return false;
        }
        todo.push(index + 1);
    }
    true
}

fn provider_shape(image: &Image, provider: usize) -> Option<usize> {
    use Register::{R8, R8D, RAX, RCX, RDI, RDX, RSI};
    let (_, code) = x86_body(image, provider)?;
    let cleanup = unique(code.windows(2).filter_map(|pair| {
        (pair[0].op0_register() == RCX && pair[0].op1_register() == RDI).then_some(direct(&pair[1])?)
    }))?;
    if !alignment_witness(image, provider, cleanup) {
        return None;
    }
    let (slot, dispatch) = unique(code.windows(5).filter_map(|part| {
        let [method, out, receiver, target, call] = part else {
            return None;
        };
        (method.op0_register() == R8
            && method.memory_base() == RDX
            && out.op0_register() == RCX
            && out.op1_register() == RSI
            && receiver.op0_register() == RDX
            && receiver.op1_register() == RAX
            && target.op0_register() == RAX
            && target.op1_register() == R8
            && call.mnemonic() == Mnemonic::Call
            && call.is_ip_rel_memory_operand())
        .then_some((method.memory_displacement64(), call.ip()))
    }))?;
    let cached = unique(code.windows(4).filter_map(|part| {
        let [size, out, source, copy] = part else { return None };
        (size.op0_register() == R8D
            && x86_has_immediate(size, EXTENT)
            && out.op0_register() == RCX
            && out.op1_register() == RSI
            && source.op0_register() == RDX
            && source.op1_register() == RDI
            && copy.is_call_near())
        .then_some(copy.ip())
    }))?;
    let empty = unique(
        code.iter()
            .filter(|i| store(i, RSI, 0) && x86_has_immediate(i, u64::MAX - 1)),
    )?;
    // The no-engine variant initializes all three vector descriptors and
    // stores the last word of the aggregate before setting its discriminant.
    let offsets = [
        64, 80, 88, 104, 112, 128, 136, 144, 152, 168, 176, 192, 200, 208, 224, 240, 256, 272, 288, 304, 320, 336, 344,
    ];
    if !offsets
        .into_iter()
        .all(|off| code.iter().any(|i| i.ip() < empty.ip() && store(i, RSI, off)))
        || !covered(&code, &[dispatch, cached, empty.ip()])
        || covered(&code, &[dispatch, cached])
        || covered(&code, &[dispatch, empty.ip()])
        || covered(&code, &[cached, empty.ip()])
    {
        return None;
    }
    engine_wrapper(image, slot)
}

fn destructor(image: &Image, release: usize) -> Option<()> {
    let (_, body) = x86_body(image, release)?;
    let calls = image.callees(release, Callees::CALLS);
    let [a, b, c, _, _] = calls.as_slice() else { return None };
    // One receiver, no client argument. Three identical vector drops followed
    // by the other owned fields and a tail drop on the original receiver.
    if a != b
        || a != c
        || !body
            .iter()
            .any(|i| i.op0_register() == Register::RCX && x86_has_immediate(i, 64))
        || ![88, 112, 208, 136].into_iter().all(|off| {
            body.iter()
                .any(|i| i.mnemonic() == Mnemonic::Lea && load(i, Register::RAX, off))
        })
        || !body.last()?.is_jmp_short_or_near()
    {
        return None;
    }
    x86_entry(image, release, 1).ok()?;
    Some(())
}

fn locate(image: &Image, open: usize) -> Option<Report> {
    use Register::{R8, R9, RAX, RCX, RDX};
    let (menu, items) = menu_items(image, open)?;
    let (_, code) = x86_body(image, menu)?;
    let mut calls = code.iter().filter_map(direct);
    let controller = Controller::locate(image, calls.next()?, calls.next()?).ok()?;
    let provider = x86_entry(image, calls.next()?, 2).ok()?;
    let at = code.iter().position(|i| direct(i) == Some(provider))?;
    let [.., read, retain, overflow, client, save, out] = &code[..at] else {
        return None;
    };
    let client = stack(client, RDX)?;
    let report = stack(out, RCX)?;
    if !load(read, RAX, 0)
        || read.op0_register() != RAX
        || !retain.has_lock_prefix()
        || retain.mnemonic() != Mnemonic::Inc
        || !store(retain, RAX, 0)
        || overflow.mnemonic() != Mnemonic::Jle
        || !store(save, RDX, 0)
        || save.op1_register() != RAX
        || !report.is_multiple_of(ALIGN)
        || report.checked_add(EXTENT)? > client
    {
        return None;
    }
    let consumers: Vec<_> = code
        .windows(3)
        .filter_map(|part| {
            let [arg, snapshot, call] = part else { return None };
            (direct(call) == Some(items)).then_some((stack(arg, R8), stack(snapshot, R9)))
        })
        .collect();
    if consumers != [(Some(client), Some(report)); 2] {
        return None;
    }
    let (release, client_release) = unique(code.windows(9).filter_map(|part| {
        let [arg, drop, _, read, decrement, skip, last, free, ..] = part else {
            return None;
        };
        (stack(arg, RCX) == Some(report)
            && load(read, Register::RBP, client)
            && read.op0_register() == RAX
            && decrement.mnemonic() == Mnemonic::Dec
            && decrement.has_lock_prefix()
            && store(decrement, RAX, 0)
            && skip.mnemonic() == Mnemonic::Jne
            && stack(last, RCX) == Some(client))
        .then_some((direct(drop)?, direct(free)?))
    }))?;
    destructor(image, release)?;
    let engine = provider_shape(image, provider)?;
    Some(Report {
        controller,
        provider,
        release,
        client_release,
        engine,
    })
}

#[test]
fn locates_account_device_report_and_native_cleanup() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::locate(&image).unwrap();
    let report = locate(&image, picker.open).expect("account device report lifetime");
    assert!(destructor(&image, report.provider).is_none());
    let mut pins = Pins::open(&image, "voice_device_report");
    pins.address("client_release", report.client_release);
    pins.address("context", report.controller.context);
    pins.address("engine", report.engine);
    pins.address("provider", report.provider);
    pins.address("release", report.release);
    pins.address("store", report.controller.store);
}
