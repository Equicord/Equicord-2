//! Observe the DM list's own destination. The main toolbar is absent on
//! Home, and the workspace can supply a local route to the list.

use iced_x86::{Code, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use super::super::navigation::code;
use crate::utils::arguments;
use crate::utils::image::Image;

pub(super) struct Destination {
    pub(super) site: usize,
    pub(super) target: usize,
    pub(super) tag: u64,
    pub(super) scroll_read: usize,
}

fn comparison(op: &Instruction, register: Register) -> Option<u64> {
    (op.mnemonic() == Mnemonic::Cmp && op.op0_register() == register && op.op1_kind() == OpKind::Immediate8to64)
        .then(|| op.immediate8to64() as u64)
}

// The list stores the scalar pair for the scroll helper and creates a
// named "dm" key from the second word only in the selected DM variant.
fn destination(image: &Image, ops: &[Instruction]) -> Option<(usize, usize, u64)> {
    let [call, id, variant, cmp, branch, name, ..] = ops else {
        return None;
    };
    if !call.is_call_near()
        || id.code() != Code::Mov_rm64_r64
        || id.op1_register() != Register::RDX
        || id.op0_kind() != OpKind::Memory
        || variant.code() != Code::Mov_rm64_r64
        || variant.op1_register() != Register::RAX
        || variant.op0_kind() != OpKind::Register
        || branch.mnemonic() != Mnemonic::Jne
        || name.mnemonic() != Mnemonic::Lea
        || !name.is_ip_rel_memory_operand()
        || image.read(name.ip_rel_memory_address() as usize, 2)? != b"dm"
    {
        return None;
    }
    let tag = comparison(cmp, Register::RAX)?;
    let arm = ops.iter().take_while(|op| op.ip() < branch.near_branch_target());
    if !arm
        .clone()
        .any(|op| op.code() == Code::Mov_rm64_imm32 && op.immediate32() == 2)
        || !arm.skip(6).any(|op| {
            op.code() == Code::Mov_r64_rm64
                && op.memory_base() == id.memory_base()
                && op.memory_displacement64() == id.memory_displacement64()
        })
    {
        return None;
    }
    Some((call.ip() as usize, call.near_branch_target() as usize, tag))
}

// Only the empty-slice branch that returns without saving a destination
// is suitable for deferring a scroll until the selected row is laid out.
fn returns_without_writes(ops: &[Instruction], target: u64) -> bool {
    let mut info = InstructionInfoFactory::new();
    for op in ops.iter().skip_while(|op| op.ip() != target) {
        if op.mnemonic() == Mnemonic::Ret {
            return true;
        }
        if op.flow_control() != FlowControl::Next
            || info
                .info(op)
                .used_memory()
                .iter()
                .any(|m| m.base() != Register::RSP || m.access() != OpAccess::Read)
        {
            return false;
        }
    }
    false
}

// The scroll helper checks the same tag and searches for the same ID in
// the DmListOrder slice. This also excludes the fixed Home destinations.
fn scans_for_dm(image: &Image, scroll: usize, selector: usize, tag: u64) -> Option<usize> {
    let ops = code(image, scroll)?;
    let saved = |reg| {
        ops.iter()
            .take_while(|op| !op.is_call_near())
            .find(|op| op.code() == Code::Mov_rm64_r64 && op.op1_register() == reg && op.op0_kind() == OpKind::Register)
            .map(Instruction::op0_register)
    };
    let variant = saved(Register::R8)?;
    let id = saved(Register::R9)?;
    let mut body = ops.iter().skip_while(|op| comparison(op, variant) != Some(tag));
    let read = body.find(|op| op.is_call_near() && op.near_branch_target() as usize == selector)?;
    let length = body.next()?;
    let empty = body.next()?;
    if length.mnemonic() != Mnemonic::Test
        || length.op0_register() != Register::RDX
        || length.op1_register() != Register::RDX
        || empty.mnemonic() != Mnemonic::Je
        || !returns_without_writes(&ops, empty.near_branch_target())
    {
        return None;
    }
    body.take_while(|op| !op.is_call_near())
        .any(|op| {
            op.mnemonic() == Mnemonic::Cmp
                && op.op0_register() == id
                && op.memory_base() == Register::RAX
                && op.memory_index_scale() == 8
        })
        .then_some(read.ip() as usize)
}

pub(super) fn locate(image: &Image, list: usize, scroll: usize, selector: usize) -> Option<Destination> {
    let ops = code(image, list)?;
    let mut routes = (0..ops.len()).filter_map(|i| destination(image, &ops[i..]));
    let (site, target, tag) = routes.next()?;
    if routes.next().is_some() {
        return None;
    }
    arguments::forwards(image, target, 1).ok()?;
    let scroll_read = scans_for_dm(image, scroll, selector, tag)?;
    Some(Destination {
        site,
        target,
        tag,
        scroll_read,
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use super::{Destination, Image};

    static ROUTE: OnceLock<Destination> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static SELECTED: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn selected() -> u64 {
        SELECTED.load(Ordering::Acquire)
    }

    pub(crate) fn reset() {
        SELECTED.store(0, Ordering::Release);
    }

    pub(crate) fn observe(id: u64) {
        if selected() != id {
            SELECTED.store(id, Ordering::Release);
            super::super::selection_changed();
        }
    }

    #[cfg(not(test))]
    pub(crate) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire)
    }

    type Pair = (u64, MaybeUninit<u64>);

    unsafe fn destination(route: *mut u8) -> Pair {
        let target = ROUTE.get().unwrap();
        // SAFETY: locate verifies the sole owned argument and scalar-pair
        // result at this direct call. Pass the route to Phoenix exactly once.
        let original: unsafe fn(*mut u8) -> Pair = unsafe { std::mem::transmute(target.target) };
        let result = unsafe { original(route) };
        let channel = if result.0 == target.tag {
            // SAFETY: only the DM arm initializes and consumes this word.
            unsafe { result.1.assume_init() }
        } else {
            0
        };
        observe(channel);
        result
    }

    pub(crate) fn install(image: &Image, route: Destination) -> Result<(), String> {
        crate::utils::hook::replace_direct_call(
            image,
            route.site,
            route.target,
            destination as *const () as usize,
            || ROUTE.set(route).map_err(|_| "DM selection already installed"),
        )?;
        INSTALLED.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use win64::*;
