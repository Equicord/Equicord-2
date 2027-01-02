//! Bounds the normalizer's kind-indexed reads of its own account snapshot.
//! The kind arrives in DL, is kept in R15 and spilled to one frame byte, then
//! reloaded into SIL and scaled by the 56-byte per-kind record. Only the two
//! reads proved here get bounded index values. The generic argument check
//! still runs over the whole body and still refuses every other indexed read.

use std::collections::HashSet;

use iced_x86::{FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use crate::patches::locate::x86_has_immediate;

/// The per-kind record in the snapshot, from `imul rax, rax, 56`.
pub(super) const RECORD: i64 = 56;
/// The snapshot aggregate the reads index into, from its out pointer to the
/// next frame local. All three kinds must stay inside it.
pub(super) const SNAPSHOT: u64 = 0xf0;

fn moved(i: &Instruction, dst: Register, src: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == dst && i.op1_register() == src
}

fn writes(i: &Instruction, reg: Register) -> bool {
    if i.mnemonic() == Mnemonic::Call {
        // Win64 calls preserve RBX, RBP, RSI, RDI and R12 to R15.
        return !matches!(
            reg,
            Register::RBX
                | Register::RBP
                | Register::RSI
                | Register::RDI
                | Register::R12
                | Register::R13
                | Register::R14
                | Register::R15
        );
    }
    InstructionInfoFactory::new()
        .info(i)
        .used_registers()
        .iter()
        .any(|u| u.register().full_register() == reg && !matches!(u.access(), OpAccess::Read | OpAccess::CondRead))
}

fn frame_load(i: &Instruction, reg: Register, offset: u64) -> bool {
    i.mnemonic() == Mnemonic::Mov
        && i.op0_register() == reg
        && i.op1_kind() == OpKind::Memory
        && i.memory_base() == Register::RBP
        && i.memory_index() == Register::None
        && i.memory_displacement64() == offset
}

/// The stock items builder passes its own kind argument unchanged: DL is saved
/// in BL and restored to EDX just before the call.
pub(super) fn stock_kind_path(items: &[Instruction], normalize: usize) -> Option<()> {
    use Register::{BL, DL, EBX, EDX};
    let at = items
        .iter()
        .position(|i| i.is_call_near() && i.near_branch_target() as usize == normalize)?;
    let save = items[..at].iter().position(|i| moved(i, BL, DL))?;
    if items[..at]
        .iter()
        .any(|i| !matches!(i.flow_control(), FlowControl::Next | FlowControl::Call))
        || items[..save].iter().any(|i| writes(i, Register::RDX))
        || items[save + 1..at].iter().any(|i| writes(i, Register::RBX))
        || !moved(items.get(at.checked_sub(3)?)?, EDX, EBX)
    {
        return None;
    }
    Some(())
}

// Follow both successors of every branch. A differing incoming origin is a
// separate state and is never merged into a proof.
#[derive(Clone, Copy, Hash, PartialEq, Eq, Default)]
struct Origin {
    dl: bool,
    saved: bool,
    spill: bool,
    reload: u8,
}

// On the Windows build f812cd2e the snapshot starts at RBP+0xf0.
// For video the flag ends at 0x168 + 112 + 1 and the ID tag at
// 0x150 + 112 + 8, both below the exclusive bound 0x1e0.
fn within(i: &Instruction, out: u64) -> bool {
    let Some(end) = i
        .memory_displacement64()
        .checked_add(super::MAX_INDEX as u64)
        .and_then(|end| end.checked_add(i.memory_size().size() as u64))
    else {
        return false;
    };
    i.memory_base() == Register::RBP
        && i.memory_index() == Register::RAX
        && i.memory_index_scale() == 1
        && i.memory_displacement64() >= out
        && end <= out + SNAPSHOT
}

/// Returns the flag and selected-ID reads whose RAX is `kind * 56` with the
/// kind taken unchanged from the entry DL, on every path into them.
pub(super) fn indexed_reads(code: &[Instruction], selected: usize, snapshot: usize) -> Option<[u64; 2]> {
    use Register::{EAX, R15, R15D, R15L, RAX, RBP, RCX, RDX, RSI, RSP, SIL};
    let at = code.iter().position(|i| i.ip() as usize == selected)?;
    let start = at.checked_sub(13)?;
    start.checked_sub(1)?;
    let [
        reload,
        _,
        out,
        _,
        call,
        _,
        absent,
        _,
        _,
        _,
        skip,
        extend,
        scale,
        flag,
        id,
    ] = &code[start - 1..=at]
    else {
        return None;
    };
    if out.mnemonic() != Mnemonic::Lea
        || out.op0_register() != RCX
        || out.memory_base() != RBP
        || out.memory_index() != Register::None
        || !call.is_call_near()
        || call.near_branch_target() as usize != snapshot
        || absent.mnemonic() != Mnemonic::Cmp
        || absent.memory_base() != RBP
        || absent.memory_displacement64() != out.memory_displacement64()
        || !x86_has_immediate(absent, u64::MAX)
        || skip.mnemonic() != Mnemonic::Je
        || skip.near_branch_target() <= id.ip()
        || extend.mnemonic() != Mnemonic::Movzx
        || extend.op0_register() != EAX
        || extend.op1_register() != SIL
        || scale.mnemonic() != Mnemonic::Imul
        || scale.op0_register() != RAX
        || scale.op1_register() != RAX
        || !x86_has_immediate(scale, RECORD as u64)
        || flag.mnemonic() != Mnemonic::Mov
        || flag.memory_size().size() != 1
        || writes(flag, RAX)
        || id.mnemonic() != Mnemonic::Cmp
        || id.memory_size().size() != 8
        || !x86_has_immediate(id, u64::MAX)
        || !within(flag, out.memory_displacement64())
        || !within(id, out.memory_displacement64())
        || reload.op0_register() != SIL
        || reload.memory_base() != RBP
    {
        return None;
    }
    let spill = reload.memory_displacement64();
    if !frame_load(reload, SIL, spill) {
        return None;
    }
    let reloads: Vec<_> = code
        .iter()
        .filter(|i| frame_load(i, SIL, spill))
        .map(Instruction::ip)
        .collect();
    let [first, last] = reloads.as_slice() else { return None };
    if *last != reload.ip() {
        return None;
    }
    let mut reached = 0;
    let mut todo = vec![(
        0usize,
        Origin {
            dl: true,
            ..Origin::default()
        },
    )];
    let mut seen = HashSet::new();
    while let Some((n, mut origin)) = todo.pop() {
        if !seen.insert((n, origin)) {
            continue;
        }
        let i = code.get(n)?;
        if n == start {
            if origin.reload == 0 {
                return None;
            }
            reached |= origin.reload;
        }
        if n == at && origin.reload == 0 {
            return None;
        }
        if n < at && moved(i, R15D, Register::EDX) {
            origin.saved = origin.dl;
        } else if writes(i, R15) {
            origin.saved = false;
        }
        if writes(i, RDX) {
            origin.dl = false;
        }
        if writes(i, RSI) {
            origin.reload = 0;
        }
        // Reject any direct frame write that overlaps the spilled byte, and any
        // escaping frame address at it, other than the one R15L spill.
        if n < at && matches!(i.memory_base(), RBP | RSP) && i.op_kinds().any(|o| o == OpKind::Memory) {
            let off = i.memory_displacement64() as i64 - if i.memory_base() == RSP { 128 } else { 0 };
            let spill = spill as i64;
            if i.mnemonic() == Mnemonic::Lea {
                if i.memory_index() != Register::None || off == spill {
                    return None;
                }
            } else if i.op0_kind() == OpKind::Memory && !matches!(i.mnemonic(), Mnemonic::Cmp | Mnemonic::Test) {
                if i.memory_index() != Register::None {
                    return None;
                }
                if off <= spill && off + i.memory_size().size() as i64 > spill {
                    if off != spill || i.mnemonic() != Mnemonic::Mov || i.op1_register() != R15L || !origin.saved {
                        return None;
                    }
                    origin.spill = true;
                }
            }
        }
        if frame_load(i, SIL, spill) {
            if !origin.spill {
                return None;
            }
            origin.reload = if i.ip() == *first { 1 } else { 2 };
        }
        match i.flow_control() {
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                let dest = code
                    .binary_search_by_key(&i.near_branch_target(), Instruction::ip)
                    .ok()?;
                if dest > start && dest <= at {
                    return None;
                }
                todo.push((dest, origin));
                if i.flow_control() == FlowControl::UnconditionalBranch {
                    continue;
                }
            }
            FlowControl::Return | FlowControl::Exception => continue,
            FlowControl::Call | FlowControl::IndirectCall | FlowControl::Next => {}
            _ => return None,
        }
        todo.push((n + 1, origin));
    }
    (reached == 3).then_some([flag.ip(), id.ip()])
}
