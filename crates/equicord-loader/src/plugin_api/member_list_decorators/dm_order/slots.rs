//! The DM sidebar uses a virtual list. Its keys, visible range, selected
//! scroll target and AnyElement row callback must agree on every position.

use std::ops::ControlFlow;

use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

pub(super) use super::super::navigation::code;
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Operand};

type Call = (usize, usize);

pub(super) struct Slots {
    keys: Call,
    range: Call,
    scroll: Call,
    row: Call,
    length: usize,
    height: f32,
}

fn key_length(image: &Image, target: usize) -> Option<usize> {
    // The native key appender only reserves slots and hashes ("dm", key).
    // The prefix is the existing key count load, incremented and stored back.
    let [reserve, hash] = image.branches_of(target, Callees::CALLS)[..] else {
        return None;
    };
    let (start, end) = image.function_bounds(target)?;
    let mut loads = Vec::new();
    let (mut label, mut input) = (false, false);
    flow::walk(image, start, end, |ins, state| {
        match ins.op {
            Op::Address { target, .. } if image.read(target, 2) == Some(b"dm") => label = true,
            Op::LoadIndexed {
                base: Some(base),
                shift: 3,
                size: 8,
                ..
            } if state.value(base) == Value::Argument(1) => input = true,
            Op::Load { dst, mem, size: 8, .. }
                if (reserve.0..hash.0).contains(&ins.at)
                    && mem.base.is_some_and(|base| state.value(base) == Value::Argument(0)) =>
            {
                loads.push((dst, mem));
            }
            Op::Store {
                src: Operand::Reg(reg),
                mem,
                size: 8,
                ..
            } if label
                && input
                && ins.at > hash.0
                && loads.contains(&(reg, mem))
                && mem.base.is_some_and(|base| state.value(base) == Value::Argument(0)) =>
            {
                return ControlFlow::Break(mem.accessed());
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .and_then(|offset| usize::try_from(offset).ok())
}

fn range_pair(image: &Image, range: usize) -> bool {
    // On Windows the list's getter is a direct tail call without unwind data.
    let Some(bytes) = image.read(range, 15) else {
        return false;
    };
    let first = Decoder::with_ip(64, bytes, range as u64, DecoderOptions::NONE).decode();
    let range = if first.is_jmp_short_or_near() {
        first.near_branch_target() as usize
    } else {
        range
    };
    if arguments::forwards(image, range, 1).is_err() {
        return false;
    }
    code(image, range).is_some_and(|code| {
        code.windows(2).any(|pair| {
            let [a, b] = pair else { return false };
            a.mnemonic() == Mnemonic::Mov
                && b.mnemonic() == Mnemonic::Mov
                && a.op0_register() == Register::RAX
                && b.op0_register() == Register::RDX
                && a.memory_base() != Register::None
                && b.memory_base() == a.memory_base()
                && b.memory_displacement64() == a.memory_displacement64() + 8
        })
    })
}

fn scroll_metric(image: &Image, scroll: usize) -> Option<(Call, f32)> {
    let mut hits = Vec::new();
    for pair in code(image, scroll)?.windows(2) {
        let [call, result] = pair else { continue };
        if !call.is_call_near()
            || result.mnemonic() != Mnemonic::Movaps
            || result.op0_register() != Register::XMM1
            || result.op1_register() != Register::XMM0
        {
            continue;
        }
        let target = call.near_branch_target() as usize;
        let ops = code(image, target)?;
        // The selected offset is (prefix + index) times the zoomed row height.
        if !ops
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Cmp && i.op0_register() == Register::R8)
            || !ops.iter().any(|i| i.mnemonic() == Mnemonic::Mulsd)
            || !ops.iter().any(|i| i.mnemonic() == Mnemonic::Ucomisd)
        {
            continue;
        }
        let metric = ops
            .iter()
            .find(|i| i.mnemonic() == Mnemonic::Mulss && i.is_ip_rel_memory_operand())?;
        let height = f32::from_bits(image.read_uint(metric.ip_rel_memory_address() as usize, 4)? as u32);
        if height.is_finite() && height > 0.0 {
            hits.push(((call.ip() as usize, target), height));
        }
    }
    let [hit] = hits[..] else { return None };
    Some(hit)
}

pub(super) fn locate(image: &Image, list: usize, selector: usize, row: usize, scroll: usize) -> Result<Slots, String> {
    let calls = image.branches_of(list, Callees::CALLS);
    let [sites] = calls
        .windows(5)
        .filter(|pair| pair[0].1 == selector && pair[4].1 == selector)
        .collect::<Vec<_>>()[..]
    else {
        return Err("DM key and range reads not unique".into());
    };
    let keys = sites[1];
    let range = sites[3];
    let length = key_length(image, keys.1).ok_or("DM key appender unavailable")?;
    if !range_pair(image, range.1) {
        return Err("DM visible range unavailable".into());
    }
    let (scroll, height) = scroll_metric(image, scroll).ok_or("DM scroll metric unavailable")?;
    let row = (image.only_caller(row).ok_or("DM row callback not unique")?, row);
    for (target, count) in [(keys.1, 3), (scroll.1, 5), (row.1, 7)] {
        arguments::forwards(image, target, count).map_err(|why| why.describe("DM list slots"))?;
    }
    Ok(Slots {
        keys,
        range,
        scroll,
        row,
        length,
        height,
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};

    use super::super::{MAX_SECTIONS, sections};
    use super::Slots;
    use crate::components::gpui::{self, Gpui};
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::Image;

    static SLOTS: OnceLock<Slots> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    #[cfg(not(test))]
    pub(crate) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire) && gpui::is_ready()
    }

    extern "C-unwind" fn keys(out: *mut u8, first: *const u64, end: *const u64) {
        type Append = extern "C-unwind" fn(*mut u8, *const u64, *const u64);
        let slots = SLOTS.get().unwrap();
        // SAFETY: the native appender borrows a key range and the existing key vector.
        let original: Append = unsafe { std::mem::transmute(slots.keys.1) };
        let view = Gpui::dm_list_frame(|frame| {
            let view = frame.projection.get()?;
            if view.keys.is_empty() || view.ids.as_ptr_range() != (first..end) {
                return None;
            }
            // SAFETY: key_length verifies the initial count and its writeback.
            let prefix = unsafe { out.add(slots.length).cast::<usize>().read_unaligned() };
            frame.prefix.set(Some(prefix));
            Some(Arc::clone(view))
        });
        let Some(view) = view else {
            return original(out, first, end);
        };
        let range = view.keys.as_ptr_range();
        original(out, range.start, range.end);
    }

    unsafe fn range(list: usize) -> (usize, usize) {
        type Range = unsafe fn(usize) -> (usize, usize);
        // SAFETY: range_pair verifies the two adjacent bounds returned in RAX and RDX.
        let original: Range = unsafe { std::mem::transmute(SLOTS.get().unwrap().range.1) };
        let bounds = unsafe { original(list) };
        Gpui::dm_list_frame(|frame| {
            let prefix = frame.prefix.get()?;
            let view = frame.projection.get()?;
            let map = |index: usize| index.min(prefix) + view.channel_index(index.saturating_sub(prefix));
            Some((map(bounds.0), map(bounds.1)))
        })
        .unwrap_or(bounds)
    }

    extern "C-unwind" fn scroll(offset: f64, height: f64, present: usize, index: usize, prefix: usize) -> f64 {
        type Scroll = extern "C-unwind" fn(f64, f64, usize, usize, usize) -> f64;
        // SAFETY: scroll_metric verifies the selected row helper. Keep the host's
        // zoom, viewport clamping, native prefix and empty-selection behavior.
        let original: Scroll = unsafe { std::mem::transmute(SLOTS.get().unwrap().scroll.1) };
        let slot = Gpui::dm_list_frame(|frame| {
            let view = frame.projection.get()?;
            (present == 1 && frame.prefix.get() == Some(prefix) && index < view.ids.len()).then(|| view.slot(index))
        })
        .unwrap_or(index);
        original(offset, height, present, slot, prefix)
    }

    extern "C-unwind" fn row(
        out: *mut u8,
        model: usize,
        list: usize,
        index: usize,
        top: usize,
        window: usize,
        cx: *mut *mut c_void,
    ) -> *mut u8 {
        type Row = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize, *mut *mut c_void) -> *mut u8;
        let slots = SLOTS.get().unwrap();
        // SAFETY: the row callback receives the AnyElement output, list inputs,
        // absolute index, top rows, window and the live GPUI context.
        let original: Row = unsafe { std::mem::transmute(slots.row.1) };
        enum Content {
            Native(usize),
            Heading(Arc<sections::Projection>, usize),
        }
        let mapped = Gpui::dm_list_frame(|frame| {
            let prefix = frame.prefix.get()?;
            let slot = index.checked_sub(prefix)?;
            let view = frame.projection.get()?;
            Some(match view.row(slot) {
                sections::Slot::Native(index) => Content::Native(prefix + index),
                sections::Slot::Heading(heading) => Content::Heading(Arc::clone(view), heading),
            })
        });
        let (view, position) = match mapped {
            None => return original(out, model, list, index, top, window, cx),
            Some(Content::Native(row)) => return original(out, model, list, row, top, window, cx),
            Some(Content::Heading(view, position)) => (view, position),
        };
        let heading = &view.headings[position];
        // SAFETY: the callback reads App from the first word of its borrowed Context.
        gpui::render_with_app(unsafe { cx.read() }, || {
            static IDS: gpui::Places<MAX_SECTIONS> = gpui::Places::new();
            let g = Gpui;
            let id = IDS.get(heading.place, || format!("equicord-dm-section-{}", heading.place));
            let content = heading.render(
                &g,
                slots.height,
                id,
                |click| {
                    sections::activate(click, None);
                },
                sections::activate,
            );
            g.into_any(content, out);
        });
        out
    }

    pub(crate) fn install(image: &Image, slots: Slots) -> Result<(), String> {
        SLOTS.set(slots).map_err(|_| "DM slots already installed")?;
        let slots = SLOTS.get().unwrap();
        for ((site, target), detour) in [
            (slots.keys, keys as *const () as usize),
            (slots.range, range as *const () as usize),
            (slots.scroll, scroll as *const () as usize),
            (slots.row, row as *const () as usize),
        ] {
            replace_direct_call(image, site, target, detour, || Ok(()))?;
        }
        INSTALLED.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use win64::install;
#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(super) use win64::ready;
