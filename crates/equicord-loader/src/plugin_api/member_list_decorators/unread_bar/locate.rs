//! Follow the chat list to the native new-message label. A second path
//! formats an entry snapshot without running the current message filters.

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

pub(super) struct Targets {
    pub list: usize,
    pub label: usize,
    pub pending: usize,
    pub channel: usize,
    pub count: usize,
    pub estimated: usize,
}

fn code(image: &Image, function: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(function)?;
    Some(
        Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn call(body: &[Instruction], target: usize) -> Option<usize> {
    let mut sites = body
        .iter()
        .enumerate()
        .filter(|(_, ins)| ins.is_call_near() && ins.near_branch_target() as usize == target);
    let (index, _) = sites.next()?;
    sites.next().is_none().then_some(index)
}

fn field(ins: &Instruction, base: Register) -> Option<usize> {
    (ins.memory_base() == base && ins.memory_index() == Register::None).then_some(ins.memory_displacement64() as usize)
}

fn moves(ins: &Instruction, to: Register, from: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == to && ins.op1_register() == from
}

// The ChatPane wrapper checks its channel variant and saves the ID before
// calling the message list. The list independently takes the same field.
fn pane(image: &Image, wrapper: usize, renderer: usize) -> Option<usize> {
    let body = code(image, wrapper)?;
    let site = call(&body, renderer)?;
    let prefix = &body[..site];
    let tag = |ins: &Instruction| {
        ins.mnemonic() == Mnemonic::Cmp
            && field(ins, Register::RDX) == Some(0)
            && ins.memory_size().size() == 4
            && ins.op1_kind() == OpKind::Immediate8to32
            && ins.immediate8to32() == 1
    };
    let guard = prefix
        .windows(2)
        .find(|pair| tag(&pair[0]) && pair[1].mnemonic() == Mnemonic::Jne)?;
    if guard[1].near_branch_target() <= body[site].ip()
        || !prefix.iter().any(|i| moves(i, Register::RDI, Register::RDX))
        || !moves(prefix.last()?, Register::RDX, Register::RDI)
    {
        return None;
    }
    let key = prefix.iter().find(|i| {
        i.ip() > guard[1].ip()
            && i.mnemonic() == Mnemonic::Mov
            && i.op0_register() == Register::R15
            && i.op1_kind() == OpKind::Memory
    })?;
    let offset = field(key, Register::RDI)?;
    let bytes = image.read(renderer, 160)?;
    let mut guard = false;
    for ins in Decoder::with_ip(64, bytes, renderer as u64, DecoderOptions::NONE) {
        guard |= tag(&ins);
        if guard
            && ins.mnemonic() == Mnemonic::Mov
            && ins.op0_register() == Register::RAX
            && ins.op1_kind() == OpKind::Memory
            && field(&ins, Register::RDX) == Some(offset)
        {
            return Some(offset);
        }
    }
    None
}

// The lower bound is shared by the frozen check, the loaded rows and
// the pending rows. Only the latter path reaches the live aggregator.
fn live_path(image: &Image, label: usize, formatter: usize) -> Option<(usize, usize, usize)> {
    let calls = image.callees(label, Callees::CALLS);
    let &[_, boundary, frozen, _, loaded, cached, pending, aggregate, format] = calls.as_slice() else {
        return None;
    };
    if format != formatter || image.function_start(image.only_caller(pending)?)? != label {
        return None;
    }
    let body = code(image, label)?;
    let lower = call(&body, boundary)?;
    if !moves(body.get(lower + 1)?, Register::R13, Register::RAX)
        || !body[..lower].iter().any(|i| moves(i, Register::R15, Register::R8))
        || !body[..lower].iter().any(|i| moves(i, Register::RSI, Register::RCX))
    {
        return None;
    }
    for target in [frozen, cached, pending] {
        let index = call(&body, target)?;
        if index < 2
            || !moves(&body[index - 2], Register::R8, Register::R15)
            || !moves(&body[index - 1], Register::R9, Register::R13)
        {
            return None;
        }
    }
    let snapshot = call(&body, frozen)?;
    let branch = body.get(snapshot + 2)?;
    let live = branch.near_branch_target();
    let pending_at = body[call(&body, pending)?].ip();
    if branch.mnemonic() != Mnemonic::Je
        || live > body[call(&body, loaded)?].ip()
        || !body[snapshot + 3..call(&body, loaded)?]
            .iter()
            .any(|i| i.ip() < live && i.mnemonic() == Mnemonic::Jmp && i.near_branch_target() > pending_at)
    {
        return None;
    }
    let merge = call(&body, aggregate)?;
    let format = call(&body, formatter)?;
    let [flag, check, present, absent, ..] = body.get(merge + 1..format)? else {
        return None;
    };
    if flag.mnemonic() != Mnemonic::Mov
        || flag.op0_register() != Register::R14L
        || field(flag, Register::RBX) != Some(8)
        || check.mnemonic() != Mnemonic::Cmp
        || check.op0_register() != Register::R14L
        || check.immediate8() != 2
        || present.mnemonic() != Mnemonic::Jne
        || absent.mnemonic() != Mnemonic::Mov
        || field(absent, Register::RSI) != Some(0)
        || absent.op1_kind() != OpKind::Immediate32to64
        || absent.immediate32to64() != -1
    {
        return None;
    }
    // The fourth and fifth formatter arguments are the number and the
    // estimated qualifier. Both are then saved in the returned label.
    let values = &body[merge + 1..format];
    if !moves(values.last()?, Register::R9, Register::RBX)
        || !values.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mov && field(i, Register::RSP) == Some(32) && i.op1_register() == Register::R14L
        })
    {
        return None;
    }
    let stored = |reg| {
        let ins = body[format + 1..]
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Mov && i.op0_kind() == OpKind::Memory && i.op1_register() == reg)?;
        field(ins, Register::RSI)
    };
    let count = stored(Register::RBX)?;
    let estimated = stored(Register::R14L)?;
    (count == size_of::<String>() && estimated == count + 16).then_some((pending, count, estimated))
}

pub(super) fn locate(image: &Image) -> Result<Targets, String> {
    let rows = functions_referencing(image, b"chat-rows");
    let lists = functions_referencing(image, b"ChatMessageList");
    let candidates: Vec<_> = rows.intersection(&lists).copied().collect();
    let [renderer] = candidates[..] else {
        return Err("chat list not unique".into());
    };
    let list = image
        .only_caller(renderer)
        .and_then(|at| image.function_start(at))
        .ok_or("chat wrapper missing")?;
    let channel = pane(image, list, renderer).ok_or("chat channel identity missing")?;
    let exact = functions_referencing(image, b"NEW_MESSAGES_WITH_DATE");
    let estimated = functions_referencing(image, b"NEW_MESSAGES_ESTIMATED_WITH_DATE");
    let labels: Vec<_> = exact
        .intersection(&estimated)
        .flat_map(|&formatter| {
            image.callers(formatter).into_iter().filter_map(move |site| {
                let label = image.function_start(site)?;
                (image.function_start(image.only_caller(label)?)? == renderer).then_some((label, formatter))
            })
        })
        .collect();
    let [(label, formatter)] = labels[..] else {
        return Err("live unread label not unique".into());
    };
    let (pending, count, estimated) = live_path(image, label, formatter).ok_or("unread source or result unverified")?;
    for (at, args) in [(list, 5), (label, 9), (pending, 4)] {
        arguments::forwards(image, at, args).map_err(|e| e.describe("chat unread observer"))?;
    }
    Ok(Targets {
        list,
        label,
        pending,
        channel,
        count,
        estimated,
    })
}

#[cfg(test)]
#[test]
fn mounted_unread_locates_the_live_label_after_the_snapshot_branch() {
    use crate::utils::pins::{Offset, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let found = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "mounted_unread");
    pins.address("list", found.list);
    pins.address("label", found.label);
    pins.address("pending", found.pending);
    pins.pin("channel_offset", Offset(found.channel));
    pins.pin("count_offset", Offset(found.count));
    pins.pin("estimated_offset", Offset(found.estimated));
}
