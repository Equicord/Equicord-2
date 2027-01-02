//! Unread and mention shortcuts build their own candidates in channel_jump.
//! Order only its temporary DM vector, before Phoenix tests each channel.

use std::collections::HashSet;

use iced_x86::{Code, Register};

use super::super::unread_navigation::scope;
use super::{navigation, slots::code};
use crate::patches::locate::functions_referencing;
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::{arguments, flow};

// The named selector's registration uses a callback vtable. Its adapter
// calls the function that wraps the same owned vector in an Arc.
fn dm_provider(image: &Image, producer: usize) -> bool {
    for register in functions_referencing(image, b"libdiscord_channels::selectors::DmListOrder") {
        for helper in image.callees(register, Callees::CALLS) {
            let Some((start, end)) = image.function_bounds(helper) else {
                continue;
            };
            for (_, table) in flow::references(image, start, end) {
                let Some(adapter) = image.slot(table + 3 * 8, Slots::InCode) else {
                    continue;
                };
                if image.slot(table + 4 * 8, Slots::InCode) != Some(adapter) {
                    continue;
                }
                if let Some(&wrap) = image.callees(adapter, Callees::CALLS).first()
                    && image.callees(wrap, Callees::CALLS).first() == Some(&producer)
                {
                    return true;
                }
            }
        }
    }
    false
}

// Verify the three returned words are consumed as Vec<u64>::into_iter:
// allocation, cursor, capacity, end. This excludes both guild branches,
// which have a different element stride.
fn owns_ids(image: &Image, site: usize) -> Option<()> {
    let ops = code(image, site)?;
    let i = ops.iter().position(|op| op.ip() as usize == site)?;
    let [cap, ptr, len, end, stores @ ..] = ops.get(i + 1..i + 9)? else {
        return None;
    };
    let base = cap.memory_base();
    if base == Register::None
        || end.code() != Code::Lea_r64_m
        || end.memory_base() != ptr.op0_register()
        || end.memory_index() != len.op0_register()
        || end.memory_index_scale() != 8
    {
        return None;
    }
    for (i, load) in [cap, ptr, len].into_iter().enumerate() {
        if load.code() != Code::Mov_r64_rm64
            || load.memory_base() != base
            || load.memory_displacement64() != (i * 8) as u64
        {
            return None;
        }
    }
    for (i, value) in [ptr, ptr, cap, end].into_iter().enumerate() {
        let store = &stores[i];
        if store.code() != Code::Mov_rm64_r64
            || store.memory_base() != base
            || store.memory_displacement64() != (i * 8) as u64
            || store.op1_register() != value.op0_register()
        {
            return None;
        }
    }
    Some(())
}

fn locate(image: &Image) -> Option<(usize, usize)> {
    let (_, branch) = scope(image)?;
    let &(site, producer) = image.branches_of(branch, Callees::CALLS).first()?;
    owns_ids(image, site)?;
    arguments::forwards(image, producer, 2).ok()?;
    dm_provider(image, producer).then_some((site, producer))
}

fn apply(ids: &mut [u64], order: &[u64]) -> Option<usize> {
    if order.len() > ids.len() {
        return None;
    }
    let mut available: HashSet<_> = ids.iter().copied().collect();
    if order.iter().any(|id| !available.remove(id)) {
        return None;
    }
    ids[..order.len()].copy_from_slice(order);
    Some(order.len())
}

fn valid_buffer(capacity: usize, data: *mut u64, len: usize) -> bool {
    !data.is_null()
        && data.is_aligned()
        && len > 0
        && len <= capacity
        && capacity <= isize::MAX as usize / size_of::<u64>()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn install(image: &Image) -> Result<(), String> {
    use std::sync::OnceLock;

    type Produce = extern "C-unwind" fn(*mut [usize; 3], usize) -> *mut [usize; 3];
    static ORIGINAL: OnceLock<Produce> = OnceLock::new();

    extern "C-unwind" fn candidates(out: *mut [usize; 3], client: usize) -> *mut [usize; 3] {
        let result = ORIGINAL.get().unwrap()(out, client);
        if !super::active() || out.is_null() || result != out || !out.is_aligned() {
            return result;
        }
        // SAFETY: owns_ids verifies the live Vec before the caller consumes
        // it. Leave the allocation and capacity to Phoenix on every path.
        let [capacity, data, len] = unsafe { &mut *out };
        let ptr = *data as *mut u64;
        if !valid_buffer(*capacity, ptr, *len) {
            return result;
        }
        // SAFETY: the just-returned vector owns the checked initialized range.
        let ids = unsafe { std::slice::from_raw_parts_mut(ptr, *len) };
        if let Some(rows) = navigation::traversal(&super::orders(), ids, super::selected())
            && ids != rows.ids.as_slice()
            && let Some(count) = apply(ids, &rows.ids)
        {
            *len = count;
        }
        result
    }

    let (site, producer) = locate(image).ok_or("DM unread candidate vector unavailable")?;
    crate::utils::hook::replace_direct_call(image, site, producer, candidates as *const () as usize, || {
        // SAFETY: the named selector and owned output are checked above.
        ORIGINAL
            .set(unsafe { std::mem::transmute::<usize, Produce>(producer) })
            .map_err(|_| "DM unread navigation already installed")
    })
}

#[test]
fn dm_unread_navigation_preserves_capacity_and_rejects_unknown_or_repeated_ids() {
    let mut ids = [17_u64, 34, 17 + (1 << 32), 68];
    let original = ids;
    let ptr = ids.as_mut_ptr();
    assert!(valid_buffer(4, ptr, 4));
    assert!(!valid_buffer(3, ptr, 4));
    assert!(!valid_buffer(usize::MAX, ptr, 1));
    assert!(!valid_buffer(4, std::ptr::null_mut(), 4));
    assert!(!valid_buffer(4, ptr.wrapping_byte_add(1), 2));
    assert!(!valid_buffer(4, ptr, 0));
    assert!(apply(&mut ids, &[17, 17]).is_none());
    assert!(apply(&mut ids, &[17, 99]).is_none());
    assert!(apply(&mut ids, &[17, 34, 68, 17, 34]).is_none());
    assert_eq!(ids, original);
    let rows = [original[2], original[0], original[3]];
    let count = apply(&mut ids, &rows).unwrap();
    assert_eq!(&ids[..count], &rows);
    assert_eq!(ids.as_mut_ptr(), ptr);
    assert_eq!(apply(&mut ids, &[]), Some(0));
}

#[test]
fn dm_unread_navigation_locates_only_the_keybind_dm_provider() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let (walk, _) = scope(&image).expect("unread/mention shortcut directions and channel walk");
    let (site, producer) = locate(&image).expect("owned DM candidates");
    assert!(!dm_provider(&image, walk));
    assert!(image.callers(producer).len() > 1);
    let mut pins = crate::utils::pins::Pins::open(&image, "dm_unread_navigation");
    pins.address("walk", walk);
    pins.address("producer", producer);
    pins.address("producer_call", site);
}
