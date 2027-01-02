//! The tooltips with the names of the rail's entries. They open to the right of an entry, over the next ones of the
//! row, so while that shows they open away from its edge of the window.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{AT_BOTTOM, height, look};
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::ops::{Op, Target};

/// `gpui::Placement`.
const ABOVE: usize = 0;
const BELOW: usize = 1;
const RIGHT: u64 = 3;

/// The return slot and what comes after the placement.
const AROUND: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Tooltip {
    pub entry: usize,
    /// Which argument the placement is, past the return slot.
    pub placement: usize,
}

/// With as many arguments as any of them takes, the others ignore the last one.
type Native = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize, usize, usize, usize) -> *mut u8;

static TRAMPS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static PLACEMENTS: [OnceLock<usize>; 4] = [const { OnceLock::new() }; 4];

/// What the item renderer calls with a placement to the right, in a place where every other caller does as well. A
/// server's name is a `&str`, which is two arguments, and the other entries' a `&SharedString`.
pub(super) fn locate(image: &Image, renderer: usize) -> Result<Vec<Tooltip>, String> {
    let mut found = Vec::new();
    for placement in [3, 4] {
        for entry in opened_right(image, renderer, placement) {
            let callers = image.callers(entry);
            if callers.iter().all(|&site| {
                image
                    .function_start(site)
                    .is_some_and(|caller| opened_right(image, caller, placement).contains(&entry))
            }) && arguments::forwards(image, entry, placement + AROUND).is_ok()
            {
                found.push(Tooltip { entry, placement });
            }
        }
    }
    if found.is_empty() || found.len() > TRAMPS.len() {
        return Err(format!("{} functions give the entries tooltips", found.len()));
    }
    Ok(found)
}

/// What `function` calls with a placement to the right each time it calls it.
fn opened_right(image: &Image, function: usize, placement: usize) -> Vec<usize> {
    let Some((start, end)) = image.function_bounds(function) else {
        return Vec::new();
    };
    let mut found = BTreeMap::new();
    flow::walk_with_output::<()>(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(target)) = insn.op {
            *found.entry(target).or_insert(true) &= state.argument(placement + 1) == Value::Constant(RIGHT);
        }
        ControlFlow::Continue(())
    });
    found
        .into_iter()
        .filter_map(|(target, right)| right.then_some(target))
        .collect()
}

pub(super) fn install(image: &Image, renderer: usize) -> Result<usize, String> {
    let found = locate(image, renderer)?;
    let detours: [Native; 4] = [open::<0>, open::<1>, open::<2>, open::<3>];
    for (nth, tooltip) in found.iter().enumerate() {
        let _ = PLACEMENTS[nth].set(tooltip.placement);
        // SAFETY: `locate` checked the arguments, and the detour passes them all on.
        let hook = unsafe { Hook::install(tooltip.entry, detours[nth] as *const () as usize, &TRAMPS[nth]) }?;
        std::mem::forget(hook);
    }
    Ok(found.len())
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn open<const N: usize>(
    out: *mut u8,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
) -> *mut u8 {
    let mut rest = [a, b, c, d, e, f, g, h];
    if height() > 0.0
        && let Some(&placement) = PLACEMENTS[N].get()
    {
        rest[placement] = if look(AT_BOTTOM) { ABOVE } else { BELOW };
    }
    let [a, b, c, d, e, f, g, h] = rest;
    // SAFETY: set before the entry is patched.
    let original: Native = unsafe { std::mem::transmute(TRAMPS[N].load(Ordering::Acquire)) };
    original(out, a, b, c, d, e, f, g, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Index, Pins};

    #[test]
    fn locates_the_entries_tooltips() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let renderer = crate::plugin_api::server_list::item_renderer(&image).expect("the rail's item renderer");
        let mut pins = Pins::open(&image, "server_row.tooltips");
        for (nth, tooltip) in locate(&image, renderer).expect("tooltips").iter().enumerate() {
            pins.address(&format!("entry_{nth}"), tooltip.entry);
            pins.pin(&format!("placement_{nth}"), Index(tooltip.placement));
        }
    }
}
