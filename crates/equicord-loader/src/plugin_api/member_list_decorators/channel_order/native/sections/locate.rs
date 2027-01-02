use std::ops::ControlFlow;

use iced_x86::{Code, Mnemonic, Register};

use super::super::Image;
use super::super::categories::Categories;
use super::super::locate::{code, growth, variant};
use crate::components::gpui;
use crate::patches::{better_activities, locate::functions_referencing};
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::image::Callees;
use crate::utils::ops::{Op, Target};

pub(super) type Call = (usize, usize);

pub(super) struct Slots {
    pub(super) tag: u8,
    pub(super) grow: [usize; 2],
    pub(super) rows: usize,
    pub(super) keys: usize,
    pub(super) metric: usize,
    pub(super) row: Call,
    pub(super) skip: Call,
    pub(super) empty: Call,
}

// This heading is a payload-free variant. The appender writes just its tag
// and hashes the literal, with no source record index or interaction flags.
fn heading(image: &Image, builder: usize) -> Option<u8> {
    let ops = code(image, builder)?;
    let mut hits = ops.windows(6).filter_map(|part| {
        let [tag, inc, len, size, name, hash] = part else {
            return None;
        };
        (variant(tag)
            && inc.mnemonic() == Mnemonic::Inc
            && len.code() == Code::Mov_rm64_r64
            && len.op1_register() == inc.op0_register()
            && size.op0_register() == Register::EDX
            && size.immediate32() == b"pinned-header".len() as u32
            && name.op0_register() == Register::RCX
            && name.is_ip_rel_memory_operand()
            && image.read(name.ip_rel_memory_address() as usize, b"pinned-header".len()) == Some(b"pinned-header")
            && hash.is_call_near())
        .then(|| tag.immediate8())
    });
    let tag = hits.next()?;
    (hits.next().is_none() && ops.iter().filter(|op| variant(op) && op.immediate8() == tag).count() == 1).then_some(tag)
}

// Follow each of the two native section renderers back to the list callback.
// GPUI wraps an AnyElement, while the retained path returns a Leyline box.
fn renderers(image: &Image) -> Option<(Call, usize, usize)> {
    let pinned = functions_referencing(image, b"section-pinned");
    let titles = functions_referencing(image, b"PINNED_CHANNELS");
    let empty = better_activities::locate_element_builders(image).ok()?.0;
    let mut gpui = None;
    let mut retained = None;
    for &section in pinned.intersection(&titles) {
        let parent = image.function_start(image.only_caller(section)?)?;
        if image.callees(parent, Callees::CALLS).contains(&empty) {
            retained = Some(parent);
            continue;
        }
        let calls = image.callers(parent);
        let [first, second] = calls[..] else { return None };
        let row = image.function_start(first)?;
        if image.function_start(second)? != row {
            return None;
        }
        let site = image.only_caller(row)?;
        let into_any = gpui::locate::basics(image).ok()?.into_any;
        let calls = image.callees(row, Callees::CALLS);
        let wraps = calls.into_iter().any(|wrap| {
            let callees = image.callees(wrap, Callees::CALLS);
            callees.last().is_some_and(|&end| {
                end == into_any
                    || image.read(end, 5).is_some_and(|bytes| {
                        let mut decoder =
                            iced_x86::Decoder::with_ip(64, bytes, end as u64, iced_x86::DecoderOptions::NONE);
                        let op = decoder.decode();
                        op.is_jmp_short_or_near() && op.near_branch_target() as usize == into_any
                    })
            })
        });
        if !wraps || gpui.is_some() {
            return None;
        }
        // Verify the model, absolute row index and Context forwarded to
        // the wrapper before the AnyElement is returned.
        let (_, end) = image.function_bounds(row)?;
        flow::walk(image, row, end, |op, state| {
            if op.op == Op::Call(Target::Direct(parent))
                && [2, 4, 6]
                    .into_iter()
                    .all(|n| state.argument(n) == Value::Argument(n as u8))
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })?;
        gpui = Some((site, row));
    }
    Some((gpui?, retained?, empty))
}

// Both renderers bounds-check the same two lists. Read their data offsets
// at the indexes scaled by 24 (the rows) and 8 (the keys).
fn model(image: &Image, row: usize, heading: u8, category: u8) -> Option<(usize, usize, usize)> {
    let ops = code(image, row)?;
    let section = ops.windows(7).find(|part| {
        let [cmp, jump, triple, scale, base, _, call] = part else {
            return false;
        };
        cmp.mnemonic() == Mnemonic::Cmp
            && jump.mnemonic() == Mnemonic::Jae
            && triple.mnemonic() == Mnemonic::Lea
            && triple.memory_base() == cmp.op0_register()
            && triple.memory_index() == cmp.op0_register()
            && triple.memory_index_scale() == 2
            && triple.op0_register() == Register::RCX
            && scale.mnemonic() == Mnemonic::Shl
            && scale.op0_register() == Register::RCX
            && scale.immediate8() == 3
            && base.mnemonic() == Mnemonic::Add
            && base.op0_register() == Register::RCX
            && base.memory_base() == cmp.memory_base()
            && base.memory_displacement64() + 8 == cmp.memory_displacement64()
            && call.is_call_near()
    })?;
    let list = section[0].memory_base();
    let rows = section[4].memory_displacement64() as usize;
    let metric = section[6].near_branch_target() as usize;
    let key = ops.windows(4).find(|part| {
        let [cmp, branch, items, key] = part else { return false };
        cmp.mnemonic() == Mnemonic::Cmp
            && cmp.memory_base() == list
            && branch.mnemonic() == Mnemonic::Jae
            && items.code() == Code::Mov_r64_rm64
            && items.memory_base() == list
            && items.memory_displacement64() + 8 == cmp.memory_displacement64()
            && key.code() == Code::Mov_r64_rm64
            && key.memory_base() == items.op0_register()
            && key.memory_index() == cmp.op0_register()
            && key.memory_index_scale() == 8
    })?;
    let keys = key[2].memory_displacement64() as usize;
    if rows.checked_add(3 * size_of::<usize>())? != keys {
        return None;
    }
    // The native height switch maps the independent heading and a real
    // category to the same arm. Keep using it when density changes.
    let height = code(image, metric)?;
    let table = height.windows(3).find(|part| {
        let [tag, addr, jump] = part else { return false };
        tag.code() == Code::Movzx_r32_rm8
            && tag.memory_base() == Register::RCX
            && tag.memory_displacement64() == 0
            && addr.is_ip_rel_memory_operand()
            && jump.mnemonic() == Mnemonic::Movsxd
            && jump.memory_base() == addr.op0_register()
            && jump.memory_index() == tag.op0_register().full_register()
            && jump.memory_index_scale() == 4
    })?[1]
        .ip_rel_memory_address() as usize;
    let arm = |tag: u8| image.read_uint(table + usize::from(tag) * 4, 4);
    (arm(heading)? == arm(category)?).then_some((rows, keys, metric))
}

fn retained_calls(image: &Image, retained: usize, rows: usize, keys: usize, empty: usize) -> Option<(Call, Call)> {
    let body = code(image, retained)?;
    let mut hits = body.windows(7).filter_map(|part| {
        let [list, index, call, nop, check, branch, node] = part else {
            return None;
        };
        let model = list.op1_register();
        let slot = index.op1_register();
        let field = |offset: usize| {
            body.iter()
                .any(|op| op.memory_base() == model && op.memory_displacement64() == offset as u64)
        };
        (list.mnemonic() == Mnemonic::Mov
            && list.op0_register() == Register::RCX
            && index.mnemonic() == Mnemonic::Mov
            && index.op0_register() == Register::RDX
            && call.is_call_near()
            && nop.mnemonic() == Mnemonic::Nop
            && check.mnemonic() == Mnemonic::Test
            && check.op0_register() == Register::AL
            && check.op1_register() == Register::AL
            && branch.mnemonic() == Mnemonic::Je
            && node.is_call_near()
            && node.near_branch_target() as usize == empty
            && field(rows)
            && field(keys)
            && body.iter().any(|op| {
                op.mnemonic() == Mnemonic::Cmp
                    && op.op0_register() == slot
                    && op.memory_base() == model
                    && op.memory_displacement64() == (keys + 8) as u64
            }))
        .then(|| {
            (
                (call.ip() as usize, call.near_branch_target() as usize),
                (node.ip() as usize, empty),
            )
        })
    });
    let hit = hits.next()?;
    hits.next().is_none().then_some(hit)
}

pub(super) fn locate(image: &Image, append: usize, builder: usize, categories: &Categories) -> Result<Slots, String> {
    let tag = heading(image, builder).ok_or("standalone list heading missing")?;
    let grow = growth(image, append, builder).ok_or("list reserve helpers missing")?;
    let (row, retained, node) = renderers(image).ok_or("list heading renderers missing")?;
    let (rows, keys, metric) =
        model(image, row.1, tag, categories.heading).ok_or("list model or heading metric missing")?;
    let (skip, empty) = retained_calls(image, retained, rows, keys, node).ok_or("retained list slots unavailable")?;
    // locate_element_builders already validated empty with forwards_leaf.
    // This zero-argument constructor has no Windows unwind record.
    for (target, count) in [(row.1, 7), (skip.1, 2), (grow[0], 1), (grow[1], 1), (metric, 1)] {
        arguments::forwards(image, target, count).map_err(|why| why.describe("channel sections"))?;
    }
    Ok(Slots {
        tag,
        grow,
        rows,
        keys,
        metric,
        row,
        skip,
        empty,
    })
}

#[cfg(test)]
#[test]
fn channel_order_locates_the_standalone_heading_on_both_render_paths() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    use crate::utils::pins::{Index, Offset, Pins};
    let (append, layout) = super::super::locate::appender(&image).unwrap();
    let (_, builder, categories) = super::super::locate::categories(&image, append, &layout).unwrap();
    let slots = locate(&image, append, builder, &categories).unwrap();
    let mut pins = Pins::open(&image, "channel_section");
    pins.pin("tag", Index(slots.tag as usize));
    pins.pin("rows_offset", Offset(slots.rows));
    pins.pin("keys_offset", Offset(slots.keys));
    pins.address("height", slots.metric);
    pins.address("grow_rows", slots.grow[0]);
    pins.address("grow_keys", slots.grow[1]);
    pins.address("row", slots.row.0);
    pins.address("skip", slots.skip.0);
    pins.address("box", slots.empty.0);
}
