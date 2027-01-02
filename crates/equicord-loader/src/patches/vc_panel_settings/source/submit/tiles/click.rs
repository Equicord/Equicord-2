//! The Go Live tile's borrowed callback passes the Arc by reference.
//! Its uninstrumented branch calls the same handler as the traced path.

use super::{direct, load, mem, moved, store};
use crate::patches::locate::{x86_body, x86_code, x86_entry};
use crate::utils::image::Image;
use iced_x86::{Instruction, Mnemonic, Register};

pub(super) struct Click {
    pub(super) handler: usize,
    pub(super) release: usize,
    pub(super) submit_site: usize,
}

fn count(i: &Instruction, op: Mnemonic) -> bool {
    i.has_lock_prefix() && i.mnemonic() == op && mem(i, 0, Register::RAX, 0) && i.memory_size().size() == 8
}

fn capture(image: &Image, tile: &[Instruction]) -> Option<usize> {
    use Register::{R8, RAX, RBP, RBX, RCX};
    let slot = tile.windows(2).find_map(|w| {
        let slot = w[0].memory_displacement64();
        (store(&w[0], RBP, slot, RBX) && w[1].mnemonic() == Mnemonic::Je).then_some(slot)
    })?;
    if !tile
        .windows(2)
        .any(|w| load(&w[0], RAX, RBP, slot) && count(&w[1], Mnemonic::Inc))
    {
        return None;
    }
    tile.windows(2).find_map(|w| {
        if !load(&w[0], R8, RBP, slot) {
            return None;
        }
        let (_, attach) = x86_body(image, direct(&w[1])?)?;
        attach.windows(3).find_map(|w| {
            (store(&w[0], RCX, 0x6b0, RAX)
                && w[1].mnemonic() == Mnemonic::Lea
                && w[1].is_ip_rel_memory_operand()
                && store(&w[2], RCX, 0x6b8, RAX))
            .then(|| w[1].ip_rel_memory_address() as usize)
        })
    })
}

pub(super) fn locate(image: &Image, next: usize, submit: usize) -> Option<Click> {
    use Register::{EDX, R8, R9, R10, R14, RAX, RBP, RCX, RDI, RDX, RSI, RSP};
    let (_, tile) = x86_body(image, next)?;
    let table = capture(image, &tile)?;
    let release = image.read_uint(table, 8)?;
    let owned = image.read_uint(table + 24, 8)?;
    let borrowed = image.read_uint(table + 32, 8)?;
    if image.read_uint(table + 8, 8)? != 8
        || image.read_uint(table + 16, 8)? != 8
        || image.read_uint(table + 40, 8)? != borrowed
    {
        return None;
    }
    let drop = x86_code(image, release, release.checked_add(24)?);
    let [row, dec, skip, slow, ret, ..] = drop.as_slice() else {
        return None;
    };
    if !load(row, RAX, RCX, 0)
        || !count(dec, Mnemonic::Dec)
        || skip.mnemonic() != Mnemonic::Jne
        || skip.near_branch_target() != ret.ip()
        || !slow.is_jmp_short_or_near()
        || ret.mnemonic() != Mnemonic::Ret
    {
        return None;
    }
    let shim = x86_code(image, borrowed, borrowed.checked_add(32)?);
    let [event, data, window, app, arc, last, jump, ..] = shim.as_slice() else {
        return None;
    };
    if !moved(event, RAX, RDX)
        || !moved(data, R10, RCX)
        || !moved(window, RCX, R8)
        || !moved(app, RDX, R9)
        || !moved(arc, R8, R10)
        || !moved(last, R9, RAX)
        || !jump.is_jmp_short_or_near()
    {
        return None;
    }
    let dispatch = jump.near_branch_target() as usize;
    let (_, consume) = x86_body(image, owned)?;
    if consume.iter().find_map(direct)? != dispatch
        || !consume
            .iter()
            .any(|i| direct(i) == Some(slow.near_branch_target() as usize))
    {
        return None;
    }
    let (_, bridge) = x86_body(image, dispatch)?;
    let handler = bridge.windows(4).find_map(|w| {
        (moved(&w[0], RCX, RDI) && moved(&w[1], RDX, R14) && moved(&w[2], R8, RSI)).then_some(direct(&w[3])?)
    })?;
    x86_entry(image, handler, 3).ok()?;
    let (_, action) = x86_body(image, handler)?;
    if !action
        .windows(2)
        .any(|w| load(&w[0], RAX, RDI, 0) && count(&w[1], Mnemonic::Inc))
        || !action
            .iter()
            .any(|i| direct(i) == Some(slow.near_branch_target() as usize))
    {
        return None;
    }
    let submit_site = action.windows(5).find_map(|w| {
        (store(&w[0], RSP, 32, RSI)
            && moved(&w[1], RCX, RBP)
            && w[2].mnemonic() == Mnemonic::Xor
            && w[2].op0_register() == EDX
            && w[2].op1_register() == EDX
            && moved(&w[3], R9, R14)
            && direct(&w[4]) == Some(submit))
        .then_some(w[4].ip() as usize)
    })?;
    Some(Click {
        handler,
        release,
        submit_site,
    })
}
