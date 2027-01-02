//! Observe the current tab before Phoenix consumes its iterator of source
//! references. The GoLivePicker handle travels with that iterator.

mod click;

use super::{SubmittedSource, direct, literal, load, mem, source_id, store, unique};
use crate::patches::instant_screenshare;
use crate::patches::locate::{functions_referencing, x86_body, x86_entry, x86_has_immediate};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use iced_x86::{Instruction, Mnemonic, Register};
use std::ffi::c_void;
use std::sync::OnceLock;

fn moved(i: &Instruction, dst: Register, src: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == dst && i.op1_register() == src
}

// Both the panel wrapper and collection function move all eleven words.
fn moves_iterator(body: &[Instruction], from: Register) -> bool {
    body.windows(4).take(24).any(|w| {
        w[0].op0_register() == Register::ECX
            && x86_has_immediate(&w[0], 11)
            && moved(&w[2], Register::RSI, from)
            && w[3].mnemonic() == Mnemonic::Movsq
            && w[3].has_rep_prefix()
    })
}

fn tile(image: &Image, target: usize) -> Option<()> {
    use Register::{R14, R15, RAX, RBX, RDX};
    let (_, body) = x86_body(image, target)?;
    // IntoIter advances by one pointer. The row's optional ID is compared
    // against the selection and formatted into the stable tile element ID.
    if !body.iter().any(|i| literal(image, i, b"\rgo-live-tile:"))
        || !body.iter().any(|i| literal(image, i, b"\rgo-live-tile#"))
        || !body.windows(7).any(|w| {
            load(&w[0], RAX, RDX, 8)
                && w[1].mnemonic() == Mnemonic::Cmp
                && mem(&w[1], 1, RDX, 24)
                && w[2].mnemonic() == Mnemonic::Je
                && moved(&w[3], R14, RDX)
                && w[4].mnemonic() == Mnemonic::Lea
                && mem(&w[4], 1, RAX, 8)
                && store(&w[5], RDX, 8, Register::RCX)
                && load(&w[6], RBX, RAX, 0)
        })
        || !body.windows(3).any(|w| {
            load(&w[0], RAX, RDX, 40)
                && w[1].mnemonic() == Mnemonic::Lea
                && w[1].op0_register() == R15
                && mem(&w[1], 1, RBX, 16)
                && w[2].mnemonic() == Mnemonic::Cmp
                && x86_has_immediate(&w[2], u64::MAX)
        })
        || !body.windows(2).any(|w| {
            w[0].mnemonic() == Mnemonic::Cmp
                && mem(&w[0], 0, R15, 0)
                && x86_has_immediate(&w[0], u64::MAX)
                && w[1].mnemonic() == Mnemonic::Je
        })
        || !body.windows(6).any(|w| {
            load(&w[0], Register::RDI, RBX, 32)
                && w[1].mnemonic() == Mnemonic::Cmp
                && mem(&w[1], 1, RAX, 16)
                && load(&w[3], RDX, RAX, 8)
                && load(&w[4], Register::RCX, RBX, 24)
                && moved(&w[5], Register::R8, Register::RDI)
        })
        || !body.iter().any(|i| load(i, RAX, R14, 64))
    {
        return None;
    }
    Some(())
}

fn collection(image: &Image, wrapper: usize) -> Option<usize> {
    let (_, body) = x86_body(image, wrapper)?;
    if !moves_iterator(&body, Register::R8) {
        return None;
    }
    let (_, collect) = x86_body(image, body.iter().find_map(direct)?)?;
    if !moves_iterator(&collect, Register::RDX) {
        return None;
    }
    let mut calls = collect.iter().filter_map(direct);
    let next = calls.nth(2)?;
    if calls.next()? != next {
        return None;
    }
    tile(image, next)?;
    Some(next)
}

fn locate(image: &Image) -> Result<(usize, usize, usize), String> {
    use Register::{R8, R14, R15, RAX, RBP, RCX, RDX};
    let tabs = functions_referencing(image, b"go-live-sources");
    let renderer = unique(
        functions_referencing(image, b"go-live-source")
            .intersection(&tabs)
            .copied()
            .collect(),
        "Go Live sources renderer",
    )?;
    let (_, body) = x86_body(image, renderer).ok_or("no Go Live sources body")?;
    // The renderer saves its GoLivePicker entity argument and reloads it
    // for both hover labels. The iterator borrows it at word eight.
    let found = body.windows(18).filter_map(|w| {
        if !moved_arg(&w[0])
            || !store(&w[1], R8, 0, RCX)
            || !store(&w[2], R8, 8, RCX)
            || !store(&w[3], R8, 16, RAX)
            || !store(&w[4], R8, 24, RDX)
            || !mem(&w[5], 0, R8, 32)
            || !x86_has_immediate(&w[5], 0)
            || !store(&w[6], R8, 40, R15)
            || !store(&w[10], R8, 64, R14)
            || !store(&w[13], R8, 80, RAX)
        {
            return None;
        }
        let site = &w[17];
        let target = direct(site)?;
        let next = collection(image, target)?;
        Some((site.ip() as usize, target, next))
    });
    let (site, target, next) = unique(found.collect(), "Go Live source iterator")?;
    let save = body.iter().position(|i| moved(i, R15, RDX)).ok_or("no picker")?;
    let slot = body[save..]
        .iter()
        .find(|i| {
            store(i, RBP, i.memory_displacement64(), R15)
                && body
                    .iter()
                    .filter(|j| load(j, R14, RBP, i.memory_displacement64()))
                    .count()
                    >= 2
        })
        .ok_or("no saved picker")?;
    if !body
        .iter()
        .any(|i| i.ip() > slot.ip() && i.ip() < site as u64 && load(i, R14, RBP, slot.memory_displacement64()))
    {
        return Err("no picker reload".into());
    }
    x86_entry(image, target, 3)?;
    Ok((site, target, next))
}

fn moved_arg(i: &Instruction) -> bool {
    i.mnemonic() == Mnemonic::Lea && i.op0_register() == Register::R8 && i.memory_base() == Register::RBP
}

static TARGET: OnceLock<usize> = OnceLock::new();

/// # Safety
/// A fresh eleven-word native iterator at the validated renderer call.
unsafe fn snapshot(iter: *const usize) -> Option<Vec<(String, *const u64)>> {
    // SAFETY: words 0 and 1 are the allocation and current pointer, word
    // 2 is its capacity and word 3 is the exclusive end.
    let [base, start, cap, end] = unsafe { *iter.cast::<[usize; 4]>() };
    let bytes = end.checked_sub(start)?;
    if start != base
        || start == 0
        || !start.is_multiple_of(8)
        || !bytes.is_multiple_of(8)
        || bytes / 8 > cap
        || bytes / 8 > 1024
    {
        return None;
    }
    // SAFETY: before iteration, all pointers in this slice are initialized
    // and the renderer still owns the backing rows.
    let rows = unsafe { std::slice::from_raw_parts(start as *const *const u64, bytes / 8) };
    let mut ids = Vec::new();
    for &row in rows {
        if row.is_null() || !row.is_aligned() {
            return None;
        }
        // SAFETY: tile formatting borrows the option String at row + 16.
        match unsafe { source_id(row.add(2)) } {
            SubmittedSource::Id(id) => ids.push((id, row)),
            SubmittedSource::Absent => continue,
            SubmittedSource::Unreadable => return None,
        }
    }
    Some(ids)
}

type Render = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *mut usize) -> *mut c_void;

unsafe extern "C-unwind" fn observe(out: *mut c_void, panel: *mut c_void, iter: *mut usize) -> *mut c_void {
    let target = TARGET.get().expect("installed before redirect");
    let mut batch = None;
    instant_screenshare::chooser_sources(
        // SAFETY: the renderer passes the borrowed picker handle in word eight.
        || unsafe { (iter.add(8).read() as *const u64).read() },
        || {
            // SAFETY: the stock call has not yet consumed this iterator.
            let rows = unsafe { snapshot(iter) }?;
            let ids = rows.iter().map(|(id, _)| id.clone()).collect();
            batch = Some(rows);
            Some(ids)
        },
    );
    if let Some(rows) = batch {
        // SAFETY: rows come from this same live iterator and picker.
        unsafe { instant_screenshare::choice::rendered((iter.add(8).read() as *const u64).read(), &rows) };
    }
    // SAFETY: forward the original arguments once, transferring ownership.
    unsafe { std::mem::transmute::<usize, Render>(*target)(out, panel, iter) }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let (site, target, next) = locate(image)?;
    TARGET.set(target).map_err(|_| "already installed")?;
    replace_direct_call(image, site, target, observe as *const () as usize, || Ok(()))?;
    let submit = *super::TARGET.get().ok_or("no submit hook")?;
    let Some(click) = click::locate(image, next, submit) else {
        crate::log("Go Live source grid available without tile activation");
        return Ok(());
    };
    replace_direct_call(
        image,
        click.submit_site,
        submit,
        super::observe as *const () as usize,
        || Ok(()),
    )?;
    instant_screenshare::choice::install(click.handler, click.release);
    Ok(())
}

#[test]
fn locates_native_source_iterator() {
    if let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") {
        let (_, _, next) = locate(&image).unwrap();
        let submit = super::locate(&image).unwrap().target;
        click::locate(&image, next, submit).expect("native source tile callback");
    }
}

#[test]
fn grid_copies_only_present_ids_and_rejects_invalid_ranges() {
    let id = "window:7";
    let present = [1, 1, id.len() as u64, id.as_ptr() as u64, id.len() as u64];
    let missing = [1, 1, u64::MAX, 0, 0];
    let rows = [missing.as_ptr(), present.as_ptr()];
    let begin = rows.as_ptr() as usize;
    let mut iter = [0usize; 11];
    iter[..4].copy_from_slice(&[begin, begin, rows.len(), begin + std::mem::size_of_val(&rows)]);
    // SAFETY: both rows and the source text outlive the iterator borrow.
    let copied = unsafe { snapshot(iter.as_ptr()) }.unwrap();
    assert_eq!(copied, [(id.to_owned(), present.as_ptr())]);
    iter[2] = 1;
    // SAFETY: same live rows with a deliberately inconsistent capacity.
    assert!(unsafe { snapshot(iter.as_ptr()) }.is_none());
    iter[2] = 2;
    iter[1] += 8;
    // SAFETY: same live rows, with a non-initial cursor.
    assert!(unsafe { snapshot(iter.as_ptr()) }.is_none());
}
