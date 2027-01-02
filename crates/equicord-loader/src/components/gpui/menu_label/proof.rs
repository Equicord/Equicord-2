//! Resolve the menu-specific Leyline label path and its native foreground
//! setter. The installer never constructs a row or guesses a style offset.

use std::collections::BTreeSet;

use iced_x86::Register::{EDX, R8D, R8L, RAX, RBP, RCX, RDX, RSI, RSP};
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use crate::api::{ARC_TAG, SharedString};
use crate::components::gpui::locate::anchor;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::Image;

pub(super) struct Label {
    pub helper: usize,
    pub offset: usize,
    pub foreground: usize,
    pub plain: Option<usize>,
}

fn body(image: &Image, address: usize) -> Vec<Instruction> {
    let Some((start, end)) = image.function_bounds(address).filter(|&(start, _)| start == address) else {
        return Vec::new();
    };
    let Some(bytes) = image.read(start, end - start) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

fn calls(code: &[Instruction]) -> impl Iterator<Item = (usize, usize)> + '_ {
    code.iter()
        .enumerate()
        .filter(|(_, i)| i.is_call_near())
        .map(|(at, i)| (at, i.near_branch_target() as usize))
}

fn field(i: &Instruction, base: Register) -> Option<usize> {
    (i.memory_base() == base && i.memory_index() == Register::None).then_some(i.memory_displacement64() as usize)
}

// The report constructor initializes the action ID and then the supplied
// label through the same SharedString constructor. Its caller selects danger.
fn row_fields(image: &Image) -> Option<(usize, usize)> {
    let site = anchor(image, b"[STAFF] Test Guild Report").ok()?;
    let menu = body(image, image.function_start(site)?);
    let (at, constructor) = calls(&menu).find(|&(at, _)| menu[at].ip() as usize > site)?;
    let danger = menu[at + 1..].iter().take(16).find(|i| {
        i.mnemonic() == Mnemonic::Mov
            && i.op0_kind() == OpKind::Memory
            && i.op1_kind() == OpKind::Immediate8
            && i.immediate8() == 2
            && !matches!(i.memory_base(), RSP | RBP)
    })?;
    let code = body(image, constructor);
    let mut make = calls(&code);
    let (_, id) = make.next()?;
    let (label_at, label) = make.next()?;
    if id != label {
        return None;
    }
    let mut fields = code[label_at + 1..]
        .iter()
        .filter(|i| i.mnemonic() == Mnemonic::Movups && i.op0_kind() == OpKind::Memory)
        .filter_map(|i| field(i, RSI));
    let id = fields.next()?;
    let label = fields.next()?;
    let danger = danger.memory_displacement64() as usize;
    (id.checked_add(size_of::<SharedString>())? == label && label.checked_add(size_of::<SharedString>())? < danger)
        .then_some((label, danger))
}

fn plain_text(code: &[Instruction], label: usize) -> Option<usize> {
    let at = code.windows(2).position(|pair| {
        let [address, tag] = pair else { return false };
        address.mnemonic() == Mnemonic::Lea
            && field(address, RDX) == Some(label)
            && tag.mnemonic() == Mnemonic::Cmp
            && field(tag, RDX) == Some(label)
            && tag.op1_kind() == OpKind::Immediate8
            && tag.immediate8() == ARC_TAG
    })?;
    let branch = code.get(at + 2)?;
    let (text_at, text) = calls(code).find(|&(n, _)| n > at)?;
    let copy = code.get(at + 3..text_at)?;
    // The static arm moves the two pointer-sized words and the length
    // before the branch target for a refcounted label.
    (branch.mnemonic() == Mnemonic::Je
        && branch.near_branch_target() > code[text_at].ip()
        && copy
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Movups && field(i, RAX) == Some(0))
        && copy
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Mov && field(i, RAX) == Some(16)))
    .then_some(text)
}

// Both the owned Leyline style and the hover refinement store Some(HSLA)
// at the formatter's text_color field, relative to different bases.
fn writes_color(code: &[Instruction], base: Register, offset: usize) -> bool {
    code.windows(3).any(|part| {
        let [tag, load, store] = part else { return false };
        tag.mnemonic() == Mnemonic::Mov
            && field(tag, base) == Some(offset)
            && tag.op1_kind() == OpKind::Immediate32
            && tag.immediate32() == 1
            && load.mnemonic() == Mnemonic::Movups
            && load.op1_kind() == OpKind::Memory
            && store.mnemonic() == Mnemonic::Movups
            && store.op1_register() == load.op0_register()
            && field(store, base) == offset.checked_add(4)
    })
}

fn styles(image: &Image, menu: &[Instruction], row: &[Instruction], offset: usize) -> Option<(usize, usize, usize)> {
    let children: BTreeSet<_> = calls(row).map(|(_, target)| target).collect();
    let steps: Vec<_> = calls(menu).collect();
    let mut matches = BTreeSet::new();
    // The highlighted row and hover assembly consume the same saved theme
    // color. The normal setter edits the style behind an Arc header.
    for pair in steps.windows(2) {
        let &[(convert_at, convert), (apply_at, apply)] = pair else {
            continue;
        };
        let Some(source) = convert_at.checked_sub(1).and_then(|at| menu.get(at)) else {
            continue;
        };
        if source.op0_register() != EDX
            || !children.contains(&apply)
            || !writes_color(&body(image, apply), RAX, offset.checked_add(2 * size_of::<usize>())?)
        {
            continue;
        }
        let Some(slot) = field(source, RBP) else { continue };
        for &(at, hover) in steps.iter().filter(|&&(at, _)| at > apply_at).take(5) {
            let argument = &menu[at - 1];
            if argument.op0_register() != R8D || field(argument, RBP) != Some(slot) {
                continue;
            }
            let code = body(image, hover);
            let style = code
                .iter()
                .find(|i| i.mnemonic() == Mnemonic::Lea && i.memory_base() == RBP);
            if let Some(start) = style.and_then(|i| field(i, RBP))
                && calls(&code).any(|(_, target)| target == convert)
                && writes_color(&code, RBP, start.wrapping_add(offset))
            {
                matches.insert((apply, hover, convert));
            }
        }
    }
    (matches.len() == 1).then(|| matches.pop_first())?
}

fn route(image: &Image, label: usize, danger: usize) -> Option<(usize, usize, usize, usize, usize)> {
    let named = functions_referencing(image, b"leyline::context_menu::PopupLevel");
    let menus: BTreeSet<_> = image
        .functions_in_file(b"leyline/src/menu.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let mut found = BTreeSet::new();
    for (popup, _) in image.functions_in_file(b"leyline/src/context_menu.rs") {
        if !named.contains(&popup) {
            continue;
        }
        for (_, menu) in calls(&body(image, popup)).filter(|(_, m)| menus.contains(m)) {
            let paint = body(image, menu);
            if !paint
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Movzx && field(i, Register::R14) == Some(danger))
            {
                continue;
            }
            for (_, row) in calls(&paint).filter(|(_, r)| menus.contains(r)) {
                let code = body(image, row);
                let targets: Vec<_> = calls(&code).map(|(_, helper)| helper).collect();
                for &helper in &targets {
                    if targets.iter().filter(|&&target| target == helper).count() == 2
                        && let Some(text) = plain_text(&body(image, helper), label)
                    {
                        found.insert((popup, menu, row, helper, text));
                    }
                }
            }
        }
    }
    (found.len() == 1).then(|| found.pop_first())?
}

fn moves(i: &Instruction, to: Register, from: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == to && i.op1_register() == from
}

fn label_calls(image: &Image, row: &[Instruction], helper: usize) -> bool {
    let mut sites = BTreeSet::new();
    for (at, _) in calls(row).filter(|&(_, target)| target == helper) {
        let [flag, _, node, item] = &row[at.saturating_sub(4)..at] else {
            return false;
        };
        if flag.mnemonic() != Mnemonic::Movzx
            || flag.op0_register() != R8D
            || flag.memory_size().size() != 1
            || !moves(node, RCX, RAX)
            || !moves(item, RDX, RSI)
        {
            return false;
        }
        sites.insert(row[at].ip() as usize);
    }
    sites.len() == 2 && image.call_refs(helper).into_iter().collect::<BTreeSet<_>>() == sites
}

// The label helper and the foreground setter each take ownership of a
// node in RCX, borrow its local slot for the same copy-on-write operation,
// then return that slot in RAX. The plain text branch consumes the node
// through its own builder. Neither branch duplicates the owned handle.
fn owned_node(code: &[Instruction], label: bool) -> Option<usize> {
    let incoming = code
        .iter()
        .take_while(|i| !i.is_call_near())
        .find_map(|i| (i.mnemonic() == Mnemonic::Mov && i.op1_register() == RCX).then(|| field(i, RBP))?)?;
    let slot = if label {
        code.windows(2).find_map(|pair| {
            let [load, save] = pair else { return None };
            (load.mnemonic() == Mnemonic::Mov
                && field(load, RBP) == Some(incoming)
                && load.op0_register() == RAX
                && save.mnemonic() == Mnemonic::Mov
                && save.op1_register() == RAX)
                .then(|| field(save, RBP))?
        })?
    } else {
        incoming
    };
    let (at, _) = calls(code).find(|&(at, _)| {
        code[..at]
            .iter()
            .rev()
            .take(6)
            .any(|i| i.mnemonic() == Mnemonic::Lea && i.op0_register() == RCX && field(i, RBP) == Some(slot))
    })?;
    code[at + 1..]
        .iter()
        .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == RAX && field(i, RBP) == Some(slot))
        .then_some(code[at].near_branch_target() as usize)
}

// A row without icons or supporting text builds its label directly. The
// formatter shared with the decorated path takes the row in RDX, checks
// its runs, and clones the same SharedString when the runs are empty.
fn formats_label(code: &[Instruction], offset: usize) -> bool {
    let Some(start) = code.windows(4).find_map(|part| {
        let [save, runs, test, empty] = part else { return None };
        (moves(save, Register::RDI, RDX)
            && runs.mnemonic() == Mnemonic::Mov
            && field(runs, RDX).is_some()
            && runs.op0_register() == Register::RBX
            && test.mnemonic() == Mnemonic::Test
            && test.op0_register() == Register::RBX
            && test.op1_register() == Register::RBX
            && empty.mnemonic() == Mnemonic::Je)
            .then(|| empty.near_branch_target())
    }) else {
        return false;
    };
    code.windows(6).any(|part| {
        let [address, tag, arc, len, _, slice] = part else {
            return false;
        };
        address.ip() == start
            && address.mnemonic() == Mnemonic::Lea
            && address.op0_register() == RDX
            && field(address, Register::RDI) == Some(offset)
            && tag.mnemonic() == Mnemonic::Cmp
            && field(tag, Register::RDI) == Some(offset)
            && tag.op1_kind() == OpKind::Immediate8
            && tag.immediate8() == ARC_TAG
            && arc.mnemonic() == Mnemonic::Je
            && arc.near_branch_target() > slice.ip()
            && len.mnemonic() == Mnemonic::Mov
            && field(len, RDX) == Some(16)
            && slice.mnemonic() == Mnemonic::Movups
            && field(slice, RDX) == Some(0)
    })
}

// Both foreground choices converge before this call. RSI survives the
// call and is passed straight to the formatter. The setter's result then
// owns that text child, before the caller appends it to the outer row.
fn plain_site(
    image: &Image,
    row: &[Instruction],
    label: &[Instruction],
    offset: usize,
    foreground: usize,
    convert: usize,
) -> Option<usize> {
    let mut calls_in_label = calls(label);
    let (_, formatter) = calls_in_label.next()?;
    let (_, borrow) = calls_in_label.next()?;
    let (_, append) = calls_in_label.next()?;
    if !formats_label(&body(image, formatter), offset) || owned_node(label, true) != Some(borrow) {
        return None;
    }
    let steps = calls(row).collect::<Vec<_>>();
    let mut found = None;
    for chain in steps.windows(5) {
        let &[(theme, a), (set, b), (text, c), (edit, d), (push, e)] = chain else {
            continue;
        };
        if [a, b, c, d, e] != [convert, foreground, formatter, borrow, append] {
            continue;
        }
        let [state, flip, _, select, read, _, out] = row.get(theme.checked_sub(7)?..theme)? else {
            return None;
        };
        let [save, flag, destination, item] = row.get(set + 1..text)? else {
            return None;
        };
        let color = field(out, RBP)?;
        let owner = field(save, RBP)?;
        if row[theme - 7..push]
            .iter()
            .any(|i| !i.is_call_near() && i.flow_control() != iced_x86::FlowControl::Next)
            || state.mnemonic() != Mnemonic::Movzx
            || state.memory_size().size() != 1
            || state.op0_register() != Register::EAX
            || flip.mnemonic() != Mnemonic::Xor
            || flip.op0_register() != Register::EAX
            || flip.op1_kind() != OpKind::Immediate8to32
            || flip.immediate8to32() != 1
            || select.mnemonic() != Mnemonic::Mov
            || select.op0_register() != RAX
            || select.memory_index() != RAX
            || select.memory_index_scale() != size_of::<usize>() as u32
            || read.op0_register() != EDX
            || field(read, RAX) != Some(0)
            || out.mnemonic() != Mnemonic::Lea
            || out.op0_register() != RCX
            || row[set - 2].mnemonic() != Mnemonic::Lea
            || row[set - 2].op0_register() != RDX
            || field(&row[set - 2], RBP) != Some(color)
            || row[set - 1].op0_register() != RCX
            || save.mnemonic() != Mnemonic::Mov
            || save.op1_register() != RAX
            || flag.mnemonic() != Mnemonic::Mov
            || flag.op0_kind() != OpKind::Memory
            || destination.mnemonic() != Mnemonic::Lea
            || destination.op0_register() != RCX
            || !moves(item, RDX, RSI)
            || !moves(&row[push - 1], RCX, RAX)
        {
            return None;
        }
        let slot = row[text + 1..edit].windows(3).find_map(|part| {
            let [load, store, address] = part else { return None };
            let slot = field(store, RBP)?;
            (load.op0_register() == RAX
                && field(load, RBP) == Some(owner)
                && store.op1_register() == RAX
                && address.mnemonic() == Mnemonic::Lea
                && address.op0_register() == RCX
                && field(address, RBP) == Some(slot))
            .then_some(slot)
        })?;
        if field(row.get(push + 2)?, RBP) != Some(slot) || found.replace(row[set].ip() as usize).is_some() {
            return None;
        }
    }
    found
}

pub(super) fn resolve(image: &Image, div: usize, color: usize) -> Result<Label, String> {
    let (offset, danger) = row_fields(image).ok_or("unverified row constructor")?;
    let (popup, menu, row, helper, text) = route(image, offset, danger).ok_or("missing or ambiguous label path")?;
    let builder = body(image, row);
    let (foreground, hover, convert) =
        styles(image, &body(image, menu), &builder, color).ok_or("missing or ambiguous menu foreground")?;
    let label = body(image, helper);
    let setter = body(image, foreground);
    let make_mut = owned_node(&setter, false).ok_or("unverified foreground ownership")?;
    if !label_calls(image, &builder, helper)
        || !label
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Test && i.op0_register() == R8L)
        || owned_node(&label, true) != Some(make_mut)
        || !calls(&body(image, text)).any(|(_, method)| method == make_mut)
        || !setter.iter().any(|i| moves(i, RSI, RDX))
        || !setter
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Movups && field(i, RSI) == Some(0))
        || text == div
        || [popup, menu, row, helper, text]
            .iter()
            .any(|&target| calls(&body(image, target)).any(|(_, child)| child == div))
    {
        return Err("unverified Leyline node or label ABI".into());
    }
    for (method, count) in [(helper, 3), (text, 2), (foreground, 2), (hover, 3), (convert, 2)] {
        arguments::forwards(image, method, count).map_err(|error| error.describe("menu label"))?;
    }
    Ok(Label {
        helper,
        offset,
        foreground,
        plain: plain_site(image, &builder, &label, offset, foreground, convert),
    })
}

#[test]
fn leyline_popup_labels_and_foregrounds_bypass_the_div_string_builder() {
    use crate::components::gpui::locate::{Layout, basics};
    use crate::utils::pins::{Offset, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let color = Layout::resolve(&image).unwrap().text_color;
    let div = basics(&image).unwrap().div_child_text;
    let Label {
        helper,
        offset: label,
        foreground,
        plain,
    } = resolve(&image, div, color).unwrap();
    let (_, danger) = row_fields(&image).unwrap();
    let (popup, menu, row, _, text) = route(&image, label, danger).unwrap();
    let (_, hover, convert) = styles(&image, &body(&image, menu), &body(&image, row), color).unwrap();
    let plain = plain.expect("direct foreground on the label-only row");
    let mut builder = body(&image, row);
    let helper_code = body(&image, helper);
    assert!(plain_site(&image, &builder, &helper_code, label + 8, foreground, convert).is_none());
    let set = builder.iter().position(|i| i.ip() as usize == plain).unwrap();
    builder[set + 4].set_op1_register(Register::RDI);
    assert!(plain_site(&image, &builder, &helper_code, label, foreground, convert).is_none());
    assert!(plain_text(&body(&image, helper), label + 8).is_none());
    assert!(resolve(&image, text, color).is_err());
    assert!(resolve(&image, div, color + 4).is_err());
    let mut pins = Pins::open(&image, "menu_label");
    pins.pin("label_offset", Offset(label));
    for (name, method) in [
        ("popup", popup),
        ("menu", menu),
        ("row", row),
        ("helper", helper),
        ("plain_site", plain),
        ("text", text),
        ("foreground", foreground),
        ("hover", hover),
        ("convert", convert),
    ] {
        pins.address(name, method);
    }
}

// Channel and message actions enter through a MenuItem, whereas hosted
// actions already have a Leyline row. Verify the workspace adapter preserves
// the static slice, including its identity, on the ordinary action path.
#[cfg(test)]
mod workspace {
    use super::*;
    use iced_x86::Register::{R11, RDI};

    fn item_label(image: &Image) -> usize {
        let constructor = crate::plugin_api::context_menu::menu_item_new_x86(image).unwrap();
        let code: Vec<_> = Decoder::with_ip(
            64,
            image.read(constructor, 96).unwrap(),
            constructor as u64,
            DecoderOptions::NONE,
        )
        .into_iter()
        .take_while(|i| !i.is_call_near() && i.mnemonic() != Mnemonic::Ret)
        .collect();
        code.windows(4)
            .find_map(|part| {
                let [read, head, len, tail] = part else { return None };
                let offset = field(head, RAX)?;
                (read.mnemonic() == Mnemonic::Movups
                    && field(read, RDX) == Some(0)
                    && head.op1_register() == read.op0_register()
                    && field(len, RDX) == Some(16)
                    && tail.op1_register() == len.op0_register()
                    && field(tail, RAX) == offset.checked_add(16))
                .then_some(offset)
            })
            .expect("MenuItem constructor moves the supplied label")
    }

    fn stack_copy(pair: &[Instruction], source: Register, at: usize, width: usize) -> Option<usize> {
        let [read, store] = pair else { return None };
        (field(read, source)? == at
            && read.memory_size().size() == width
            && read.op0_register() != Register::None
            && read.op0_register() == store.op1_register()
            && store.memory_size().size() == width)
            .then(|| field(store, RBP))?
    }

    fn preserves_label(code: &[Instruction], arg: usize, label: usize, danger: usize) -> bool {
        code.windows(12).any(|part| {
            if field(&part[0], RDI) != Some(arg)
                || part[0].op0_register() != RDX
                || part[1].mnemonic() != Mnemonic::Cmp
                || field(&part[1], RDX) != Some(0)
                || part[1].op1_kind() != OpKind::Immediate8
                || part[1].immediate8() != ARC_TAG
                || part[2].mnemonic() != Mnemonic::Je
                || part[2].near_branch_target() <= part[11].ip()
            {
                return false;
            }
            let Some(buffer) = stack_copy(&part[5..7], RDX, 0, 16) else {
                return false;
            };
            let Some(saved) = stack_copy(&part[10..12], RBP, buffer, 16) else {
                return false;
            };
            // The first scratch area is reused as the eventual row buffer.
            stack_copy(&part[3..5], RDX, 16, 8) == Some(buffer + 16)
                && stack_copy(&part[8..10], RBP, buffer + 16, 8) == Some(saved + 16)
                && code.windows(4).any(|copy| {
                    stack_copy(&copy[..2], RBP, saved, 16) == Some(buffer + label)
                        && stack_copy(&copy[2..], RBP, saved + 16, 8) == Some(buffer + label + 16)
                })
                && code.windows(3).any(|part| {
                    part[0].mnemonic() == Mnemonic::Lea
                        && part[0].op0_register() == RDX
                        && field(&part[0], RBP) == Some(buffer)
                        && part[1].op0_register() == R8D
                        && part[1].op1_kind() == OpKind::Immediate32
                        && part[1].immediate32() as usize > danger
                        && part[2].is_call_near()
                })
        })
    }

    #[test]
    fn menu_items_keep_their_static_slice_through_workspace_row_conversion() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let item = item_label(&image);
        let (label, danger) = row_fields(&image).unwrap();
        let mut paths = BTreeSet::new();
        for (adapter, _) in image.functions_in_file(b"discord-desktop-workspace/src/menu.rs") {
            let code = body(&image, adapter);
            for (at, i) in code.iter().enumerate() {
                if i.mnemonic() != Mnemonic::Lea || i.op0_register() != R11 || field(i, RDI) != Some(item) {
                    continue;
                }
                let Some(arg) = code[at + 1..]
                    .iter()
                    .take(10)
                    .find_map(|i| (i.mnemonic() == Mnemonic::Mov && i.op1_register() == R11).then(|| field(i, RDX))?)
                else {
                    continue;
                };
                let Some((_, converter)) = calls(&code).find(|&(site, _)| site > at) else {
                    continue;
                };
                let target = body(&image, converter);
                if preserves_label(&target, arg, label, danger) {
                    assert!(!preserves_label(&target, arg, label + 8, danger));
                    paths.insert((adapter, converter));
                }
            }
        }
        assert_eq!(paths.len(), 1, "typed workspace menu conversion");
    }
}
