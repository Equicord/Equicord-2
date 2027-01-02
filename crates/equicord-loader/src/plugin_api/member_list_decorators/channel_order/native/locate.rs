use std::ops::ControlFlow;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

pub(super) use super::super::super::navigation::code;
use super::categories::Categories;
use super::{Entry, Image, Layout, List, Source};
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::Callees;
use crate::utils::ops::{Op, Operand, Reg, Target};

fn saved(body: &[Instruction], arg: Register) -> Option<Register> {
    body.iter()
        .take_while(|op| !op.is_call_near())
        .find(|i| i.mnemonic() == Mnemonic::Mov && i.op1_register() == arg && i.op0_register().is_gpr64())
        .map(Instruction::op0_register)
}

fn field(i: &Instruction, base: Register, offset: usize) -> bool {
    i.memory_base() == base
        && i.memory_index() == Register::None
        && i.memory_displacement64() == offset as u64
        && i.memory_size().size() == 8
}

// Both vectors load the existing count, reserve at capacity and store the
// incremented count. The entries index is scaled by three machine words.
fn vector(body: &[Instruction], arg: Register) -> Option<(Register, Register, usize)> {
    let base = saved(body, arg)?;
    let load = body.windows(7).find(|part| {
        let [count, capacity, skip, pass, reserve, items, _] = part else {
            return false;
        };
        count.code() == Code::Mov_r64_rm64
            && field(count, base, std::mem::offset_of!(List<Entry>, len))
            && capacity.mnemonic() == Mnemonic::Cmp
            && capacity.op0_register() == count.op0_register()
            && field(capacity, base, std::mem::offset_of!(List<Entry>, capacity))
            && skip.mnemonic() == Mnemonic::Jne
            && skip.near_branch_target() == items.ip()
            && pass.op0_register() == Register::RCX
            && pass.op1_register() == base
            && reserve.is_call_near()
            && items.code() == Code::Mov_r64_rm64
            && field(items, base, std::mem::offset_of!(List<Entry>, data))
    })?;
    let count = load[0].op0_register();
    body.windows(2)
        .any(|ops| {
            ops[0].mnemonic() == Mnemonic::Inc
                && ops[0].op0_register() == count
                && ops[1].code() == Code::Mov_rm64_r64
                && ops[1].op1_register() == count
                && field(&ops[1], base, std::mem::offset_of!(List<Entry>, len))
        })
        .then_some((load[5].op0_register(), count, load[4].near_branch_target() as usize))
}

pub(super) fn growth(image: &Image, append: usize, builder: usize) -> Option<[usize; 2]> {
    let ops = code(image, append)?;
    let rows = vector(&ops, Register::RDX)?.2;
    let keys = vector(&ops, Register::R8)?.2;
    let calls = image.callees(builder, Callees::CALLS);
    (rows != keys && calls.contains(&rows) && calls.contains(&keys)).then_some([rows, keys])
}

pub(super) fn variant(i: &Instruction) -> bool {
    i.code() == Code::Mov_rm8_imm8
        && i.memory_displacement64() == 0
        && i.memory_index() != Register::None
        && i.memory_index_scale() == 8
}

fn layout(image: &Image, body: &[Instruction]) -> Option<Layout> {
    let index = saved(body, Register::R9)?;
    let (entries, count, _) = vector(body, Register::RDX)?;
    let (keys, slot, _) = vector(body, Register::R8)?;
    if !body.iter().any(|i| {
        i.code() == Code::Mov_rm64_r64
            && i.memory_base() == keys
            && i.memory_index() == slot
            && i.memory_index_scale() == 8
            && i.memory_displacement64() == 0
    }) {
        return None;
    }
    let entry = body.windows(3).find(|part| {
        let [triple, tag, position] = part else { return false };
        triple.mnemonic() == Mnemonic::Lea
            && triple.memory_base() == count
            && triple.memory_index() == count
            && triple.memory_index_scale() == 2
            && triple.op0_register() == tag.memory_index()
            && variant(tag)
            && tag.memory_base() == entries
            && position.code() == Code::Mov_rm64_r64
            && position.memory_base() == entries
            && position.memory_index() == tag.memory_index()
            && position.memory_index_scale() == 8
            && position.memory_displacement64() == 8
            && position.op1_register() == index
    })?;
    if !body.windows(3).any(|part| {
        field(&part[0], Register::RCX, std::mem::offset_of!(Source, len))
            && part[1].mnemonic() == Mnemonic::Cmp
            && part[1].op0_register() == Register::R9
            && part[1].op1_register() == part[0].op0_register()
            && part[2].mnemonic() == Mnemonic::Jae
    }) {
        return None;
    }
    let address = body.windows(2).find(|ops| {
        ops[0].mnemonic() == Mnemonic::Imul
            && ops[0].op1_register() == index
            && ops[0].op2_kind() == OpKind::Immediate32to64
            && ops[1].mnemonic() == Mnemonic::Add
            && ops[1].op0_register() == ops[0].op0_register()
            && field(&ops[1], Register::RCX, std::mem::offset_of!(Source, data))
    })?;
    let stride = usize::try_from(address[0].immediate32to64()).ok()?;
    // ("channel", channel.id, voice) is the key hashed immediately after
    // storing the index. The ID is the word after the label's slice.
    let hash = body.windows(7).find(|part| {
        let [load, _, label, key, name, len, id] = part else {
            return false;
        };
        load.code() == Code::Mov_r64_rm64
            && load.memory_base() == address[0].op0_register()
            && label.is_ip_rel_memory_operand()
            && image.read(label.ip_rel_memory_address() as usize, 7) == Some(b"channel")
            && key.mnemonic() == Mnemonic::Lea
            && field(name, key.op0_register(), 0)
            && name.op1_register() == label.op0_register()
            && field(len, key.op0_register(), 8)
            && len.code() == Code::Mov_rm64_imm32
            && len.immediate32() == 7
            && field(id, key.op0_register(), 16)
            && id.op1_register() == load.op0_register()
    })?;
    let id = usize::try_from(hash[0].memory_displacement64()).ok()?;
    (id.checked_add(8)? <= stride).then(|| Layout {
        stride,
        id,
        channel: entry[1].immediate8(),
        children: Vec::new(),
    })
}

fn builder(image: &Image) -> Option<usize> {
    let actions = functions_referencing(image, b"divider-actions");
    let buffer = functions_referencing(image, b"uncategorized-buffer");
    let mut builders = actions.intersection(&buffer);
    let &builder = builders.next()?;
    builders.next().is_none().then_some(builder)
}

pub(super) fn appender(image: &Image) -> Option<(usize, Layout)> {
    let only = |set: Vec<usize>| if let [one] = set[..] { Some(one) } else { None };
    let builder = builder(image)?;
    let child = |parent, name: &[u8]| {
        let callees = image.callees(parent, Callees::CALLS);
        only(
            functions_referencing(image, name)
                .into_iter()
                .filter(|t| callees.contains(t))
                .collect(),
        )
    };
    let suggested = child(builder, b"suggested-header")?;
    // Intersect the two builders before looking for the very common "channel"
    // literal. Their shared allocators and bare key hashers lack this layout.
    let calls = image.callees(builder, Callees::CALLS);
    let mut candidates = image
        .callees(suggested, Callees::CALLS)
        .into_iter()
        .filter(|target| calls.contains(target))
        .filter_map(|target| Some((target, layout(image, &code(image, target)?)?)));
    let (append, mut layout) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let callers = image.callers(append);
    if callers.len() != 3
        || callers
            .iter()
            .any(|&site| ![Some(builder), Some(suggested)].contains(&image.function_start(site)))
        || ![builder, suggested]
            .iter()
            .all(|f| callers.iter().any(|site| image.function_start(*site) == Some(*f)))
    {
        return None;
    }
    arguments::forwards(image, append, 4).ok()?;
    let details = child(append, b"voice-end")?;
    let members = child(details, b"voice-collapsed")?;
    for function in [details, members] {
        let ops = code(image, function)?;
        let before = layout.children.len();
        layout
            .children
            .extend(ops.iter().filter(|i| variant(i)).map(Instruction::immediate8));
        if layout.children.len() == before {
            return None;
        }
    }
    // Unknown kinds are boundaries. No category, divider or suggestion
    // header is allowed to be treated as part of a channel's detail run.
    for function in [builder, suggested] {
        if code(image, function)?
            .iter()
            .filter(|i| variant(i))
            .any(|i| i.immediate8() == layout.channel || layout.children.contains(&i.immediate8()))
        {
            return None;
        }
    }
    (!layout.children.contains(&layout.channel)).then_some((append, layout))
}

// The builder passes the same input slice to append and moves the two
// finished vectors into its output. Check both lengths and their order.
fn output_vectors(image: &Image, builder: usize, append: usize) -> Option<()> {
    let (start, end) = image.function_bounds(builder)?;
    let mut vectors = None;
    let mut loads = [Value::Unknown; Reg::COUNT];
    let mut written = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        let mut writes = ins.writes;
        while writes != 0 {
            loads[writes.trailing_zeros() as usize] = Value::Unknown;
            writes &= writes - 1;
        }
        match ins.op {
            Op::Call(Target::Direct(target)) if target == append && vectors.is_none() => {
                if let [Value::Stack(source), Value::Stack(rows), Value::Stack(keys)] =
                    [0, 1, 2].map(|i| state.argument(i))
                    && state.pointee(Value::Stack(source)) == Value::Argument(3)
                    && state.pointee(Value::Stack(source + 8)) == Value::Argument(4)
                {
                    vectors = Some([rows, keys]);
                }
            }
            Op::Load { dst, mem, size: 8, .. } => {
                loads[dst.0 as usize] = state.address(mem, 0);
            }
            Op::Store {
                src: Operand::Reg(src),
                mem,
                size: 8,
                ..
            } => {
                if let Value::Offset {
                    from: Holder::Argument(0),
                    offset,
                } = state.address(mem, 0)
                    && let Value::Stack(slot) = loads[src.0 as usize]
                {
                    written.push((offset, slot));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    let [rows, keys] = vectors?;
    let len = std::mem::offset_of!(List<Entry>, len) as i64;
    let second = size_of::<List<Entry>>() as i64;
    (written == [(len, rows + len), (second + len, keys + len)]).then_some(())
}

pub(super) fn categories(image: &Image, append: usize, layout: &Layout) -> Option<(usize, usize, Categories)> {
    let target = builder(image)?;
    let site = image.only_caller(target)?;
    arguments::forwards(image, target, 11).ok()?;
    output_vectors(image, target, append)?;
    let body = code(image, target)?;
    // Each native category and voice summary hashes a different label.
    // Both put the original category index in word one of the row.
    let mut headings = Vec::new();
    let mut summaries = Vec::new();
    for (i, tag) in body.iter().enumerate().filter(|(_, op)| variant(op)) {
        let Some(label) = body[i + 1..]
            .iter()
            .take_while(|op| !op.is_call_near())
            .find(|op| op.is_ip_rel_memory_operand())
        else {
            continue;
        };
        let label = label.ip_rel_memory_address() as usize;
        let heading = image.read(label, 8) == Some(b"category");
        if !heading && image.read(label, 13) != Some(b"voice-summary") {
            continue;
        }
        let position = body[i + 1..].iter().take(2).find(|op| {
            op.code() == Code::Mov_rm64_r64
                && op.memory_base() == tag.memory_base()
                && op.memory_index() == tag.memory_index()
                && op.memory_index_scale() == 8
                && op.memory_displacement64() == 8
        })?;
        if heading {
            headings.push((tag.immediate8(), position.op1_register()));
        } else {
            summaries.push(tag.immediate8());
        }
    }
    let [(heading, index)] = headings[..] else { return None };
    summaries.dedup();
    let [summary] = summaries[..] else { return None };
    if heading == summary
        || [heading, summary]
            .iter()
            .any(|tag| *tag == layout.channel || layout.children.contains(tag))
    {
        return None;
    }
    // The category branch bounds-checks the index and reads the same
    // snowflake word and stride as the verified channel appender.
    let checked = body.windows(5).any(|ops| {
        let [bounds, skip, stride, _, id] = ops else {
            return false;
        };
        bounds.mnemonic() == Mnemonic::Cmp
            && bounds.op1_register() == index
            && skip.mnemonic() == Mnemonic::Jbe
            && stride.mnemonic() == Mnemonic::Imul
            && stride.op1_register() == index
            && stride.op2_kind() == OpKind::Immediate32to64
            && stride.immediate32to64() == layout.stride as i64
            && id.code() == Code::Mov_r64_rm64
            && id.memory_index() == stride.op0_register()
            && id.memory_displacement64() == layout.id as u64
    });
    if !checked {
        return None;
    }
    let thread = thread_predicate(image, image.function_start(site)?, layout)?;
    Some((
        site,
        target,
        Categories {
            heading,
            summary,
            thread,
        },
    ))
}

// The same list update passes the source rows to an accessibility mapper.
// It advances one record after the predicate and keys each thread by the
// same channel ID used by the native appender.
fn thread_predicate(image: &Image, update: usize, layout: &Layout) -> Option<usize> {
    let methods = image.callees(update, Callees::CALLS);
    let mut mappers = functions_referencing(image, b"THREAD_GROUP_A11Y_LABEL")
        .into_iter()
        .filter(|mapper| methods.contains(mapper));
    let body = code(image, mappers.next()?)?;
    if mappers.next().is_some() {
        return None;
    }
    let mut candidates = body.windows(6).filter_map(|part| {
        let [save, call, _, row, next, test] = part else {
            return None;
        };
        (save.mnemonic() == Mnemonic::Mov
            && save.op1_register() == Register::RCX
            && call.is_call_near()
            && row.mnemonic() == Mnemonic::Mov
            && row.op1_register() == save.op0_register()
            && next.mnemonic() == Mnemonic::Lea
            && next.memory_base() == save.op0_register()
            && next.memory_displacement64() == layout.stride as u64
            && test.mnemonic() == Mnemonic::Test
            && test.op0_register() == Register::AL
            && test.op1_register() == Register::AL
            && body.iter().any(|i| {
                i.ip() > test.ip() && i.code() == Code::Mov_r64_rm64 && field(i, row.op0_register(), layout.id)
            }))
        .then(|| call.near_branch_target() as usize)
    });
    let target = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    arguments::forwards_leaf(image, target, 1).ok()?;
    // The leaf compares the channel kind with a bitset of thread kinds,
    // gated by a second byte in the same record. No other inputs or writes.
    let bytes = image.read(target, 64)?;
    let leaf: Vec<_> = Decoder::with_ip(64, bytes, target as u64, DecoderOptions::NONE)
        .into_iter()
        .take_while(|i| i.mnemonic() != Mnemonic::Ret)
        .collect();
    let [
        keep,
        kind,
        limit,
        in_range,
        bits,
        select,
        variant,
        matches,
        gate,
        result,
    ] = leaf.as_slice()
    else {
        return None;
    };
    let reads = |i: &Instruction, record, size| {
        i.memory_base() == record
            && i.memory_index() == Register::None
            && i.memory_size().size() == size
            && i.memory_displacement64()
                .checked_add(size as u64)
                .is_some_and(|end| end <= layout.stride as u64)
    };
    if keep.mnemonic() != Mnemonic::Mov
        || keep.op1_register() != Register::RCX
        || !keep.op0_register().is_gpr64()
        || kind.mnemonic() != Mnemonic::Movzx
        || kind.op0_register() != Register::ECX
        || !reads(kind, Register::RCX, 2)
        || limit.mnemonic() != Mnemonic::Cmp
        || limit.op0_register() != Register::CX
        || in_range.mnemonic() != Mnemonic::Setb
        || !in_range.op0_register().is_gpr8()
        || bits.mnemonic() != Mnemonic::Mov
        || !bits.op0_register().is_gpr32()
        || bits.op1_kind() != OpKind::Immediate32
        || !(10..=12).all(|ty| bits.immediate32() & (1 << ty) != 0)
        || select.mnemonic() != Mnemonic::Shr
        || select.op0_register() != bits.op0_register()
        || select.op1_register() != Register::CL
        || variant.mnemonic() != Mnemonic::Cmp
        || !reads(variant, keep.op0_register(), 1)
        || matches.mnemonic() != Mnemonic::Sete
        || matches.op0_register() != Register::AL
        || gate.mnemonic() != Mnemonic::And
        || gate.op0_register() != Register::AL
        || gate.op1_register() != in_range.op0_register()
        || result.mnemonic() != Mnemonic::And
        || result.op0_register() != Register::AL
        || result.op1_register().full_register() != bits.op0_register().full_register()
    {
        return None;
    }
    Some(target)
}
