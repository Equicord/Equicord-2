use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::super::navigation::code;
use super::paint::{Icon, PLAIN, Wrapped};
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

pub(super) struct Targets {
    pub id: usize,
    pub plain: [u16; PLAIN.len()],
    pub retained: usize,
    pub retained_calls: [usize; 1],
    pub gpui: usize,
    pub gpui_calls: [usize; 2],
    pub push: usize,
    pub push_calls: [usize; 2],
    pub wrap: usize,
    pub wrap_calls: [usize; 1],
}

fn field(op: &Instruction, base: Register, offset: usize) -> bool {
    op.memory_base() == base && op.memory_index() == Register::None && op.memory_displacement64() as usize == offset
}

// GPUI clones the SidebarRow embedded in its second argument. The ID it
// saves for both ch-wrap keys must coincide with the retained row's ID.
fn gpui_identity(image: &Image, ops: &[Instruction], id: usize) -> Option<()> {
    let mut spills = Vec::new();
    for part in ops.windows(7) {
        let [load, _, _, name, _, _, store] = part else {
            continue;
        };
        if !name.is_ip_rel_memory_operand() || image.read(name.ip_rel_memory_address() as usize, 7) != Some(b"ch-wrap")
        {
            continue;
        }
        if load.code() != Code::Mov_r64_rm64
            || load.memory_base() != Register::RBP
            || store.code() != Code::Mov_rm64_r64
            || store.op1_register() != load.op0_register()
            || !field(store, Register::R8, 8)
        {
            return None;
        }
        spills.push(load.memory_displacement64() as usize);
    }
    let [a, b] = spills[..] else { return None };
    if a != b {
        return None;
    }
    let [base, out, _] = ops.windows(3).find(|ops| {
        ops[0].code() == Code::Add_rm64_imm8
            && ops[0].op0_register() == Register::RDX
            && ops[1].code() == Code::Lea_r64_m
            && ops[1].op0_register() == Register::RCX
            && ops[1].memory_base() == Register::RBP
            && ops[2].is_call_near()
    })?
    else {
        return None;
    };
    let field_at = (out.memory_displacement64() as usize).checked_add(id.checked_sub(base.immediate8() as usize)?)?;
    ops.windows(2)
        .any(|p| {
            p[0].code() == Code::Mov_r64_rm64
                && field(&p[0], Register::RBP, field_at)
                && p[1].code() == Code::Mov_rm64_r64
                && field(&p[1], Register::RBP, a)
                && p[0].op0_register() == p[1].op1_register()
        })
        .then_some(())
}

// The icon is the final u16 before the two flags. Match the dynamic
// channel glyph, excluding the constant voice-status icon in the same row.
fn glyph_store(a: &Instruction, b: &Instruction) -> bool {
    a.code() == Code::Mov_rm16_r16
        && b.code() == Code::Mov_rm16_imm16
        && b.immediate16() == 0x100
        && field(b, a.memory_base(), (a.memory_displacement64() as usize).wrapping_add(2))
}

fn copies(image: &Image, target: usize, offsets: &[usize]) -> bool {
    code(image, target).is_some_and(|ops| {
        ops.windows(offsets.len()).any(|window| {
            window
                .iter()
                .zip(offsets)
                .all(|(op, &offset)| op.mnemonic() == Mnemonic::Movups && field(op, Register::RDX, offset))
        })
    })
}

fn gpui_icon(image: &Image, ops: &[Instruction]) -> Option<(usize, usize)> {
    let offset = std::mem::offset_of!(Wrapped, icon) + std::mem::offset_of!(Icon, glyph);
    let mut candidates = ops
        .windows(2)
        .enumerate()
        .filter(|(_, ops)| glyph_store(&ops[0], &ops[1]) && field(&ops[0], Register::RDX, offset));
    let (i, _) = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let call = ops[i..].iter().find(|op| op.is_call_near())?;
    let target = call.near_branch_target() as usize;
    copies(image, target, &[0, 16, 32, 48]).then_some((call.ip() as usize, target))
}

// The accessibility constructor appends the same icon payload in two
// mutually exclusive branches, with or without the client's tooltip.
fn retained_icon(image: &Image, row: usize) -> Option<([usize; 2], usize)> {
    let calls = image.callees(row, Callees::CALLS);
    let mut builders = functions_referencing(image, b"DESKTOP_CHANNEL_ICON_A11Y_LABEL")
        .into_iter()
        .filter(|&at| {
            image
                .only_caller(at)
                .and_then(|site| image.function_start(site))
                .is_some_and(|parent| calls.contains(&parent))
        });
    let builder = builders.next()?;
    if builders.next().is_some() {
        return None;
    }
    let ops = code(image, builder)?;
    let glyph = &ops.windows(2).find(|p| glyph_store(&p[0], &p[1]))?[0];
    let address = (glyph.memory_displacement64() as usize).wrapping_sub(std::mem::offset_of!(Icon, glyph));
    let mut uses = ops
        .windows(3)
        .filter(|p| {
            p[0].code() == Code::Lea_r64_m
                && p[0].op0_register() == Register::RDX
                && field(&p[0], glyph.memory_base(), address)
                && p[1].op0_register() == Register::RCX
                && p[2].is_call_near()
        })
        .map(|p| (p[2].ip() as usize, p[2].near_branch_target() as usize));
    let (a, push) = uses.next()?;
    let (b, other) = uses.next()?;
    (uses.next().is_none() && push == other && copies(image, push, &[0, 12])).then_some(([a, b], push))
}

pub(super) fn targets(
    image: &Image,
    retained: usize,
    id: usize,
    icon: impl Fn(&str) -> Option<u16>,
) -> Result<Targets, String> {
    let mut plain = [0; PLAIN.len()];
    for (slot, path) in plain.iter_mut().zip(PLAIN) {
        *slot = icon(path).ok_or_else(|| format!("missing native channel icon {path}"))?;
    }
    let retained_calls = [image.only_caller(retained).ok_or("retained row caller")?];
    let mut rows = functions_referencing(image, b"ch-wrap");
    let gpui = rows.pop_first().ok_or("GPUI channel row")?;
    let [a, b] = image.callers(gpui)[..] else {
        return Err("unexpected GPUI channel callers".into());
    };
    if !rows.is_empty() || image.function_start(a) != image.function_start(b) {
        return Err("ambiguous GPUI channel rows".into());
    }
    let ops = code(image, gpui).ok_or("GPUI channel body")?;
    gpui_identity(image, &ops, id).ok_or("GPUI channel identity")?;
    let (call, wrap) = gpui_icon(image, &ops).ok_or("GPUI channel icon converter")?;
    let (push_calls, push) = retained_icon(image, retained).ok_or("retained channel icon appender")?;
    for (target, n) in [(gpui, 4), (retained, 7), (wrap, 3), (push, 2)] {
        arguments::forwards(image, target, n).map_err(|why| why.describe("channel icon"))?;
    }
    Ok(Targets {
        id,
        plain,
        retained,
        retained_calls,
        gpui,
        gpui_calls: [a, b],
        push,
        push_calls,
        wrap,
        wrap_calls: [call],
    })
}
