//! Locate only the DM list's reads of the shared DmListOrder selector.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

const MODEL: &[u8] = b"discord_desktop_shared::selectors::Model<libdiscord::selector_router::Of<libdiscord_channels::selectors::DmListOrder>>";

struct Reads {
    selector: usize,
    sites: Vec<usize>,
    selection: Option<super::selection::Destination>,
    sections: Result<super::slots::Slots, String>,
}

pub(super) fn unique(mut functions: BTreeSet<usize>) -> Option<usize> {
    let first = functions.pop_first()?;
    functions.is_empty().then_some(first)
}

// The row lookup bounds-checks its index against the second return register,
// then returns Some(ids[index]) in the native scalar pair. The scroll helper
// compares the selection against the same u64 slice to find its offset.
fn uses_ids(image: &Image, site: usize, lookup: bool) -> bool {
    let Some((_, end)) = image.function_bounds(site) else {
        return false;
    };
    let Some(bytes) = image.read(site, end - site) else {
        return false;
    };
    let mut length = false;
    for ins in Decoder::with_ip(64, bytes, site as u64, DecoderOptions::NONE)
        .into_iter()
        .skip(1)
    {
        if ins.is_call_near() || ins.mnemonic() == Mnemonic::Ret {
            break;
        }
        if matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test) && ins.op1_register() == Register::RDX {
            length = true;
        }
        if length && ins.memory_base() == Register::RAX && ins.memory_index_scale() == size_of::<u64>() as u32 {
            return if lookup {
                ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::RDX
            } else {
                ins.mnemonic() == Mnemonic::Cmp
            };
        }
    }
    false
}

fn locate(image: &Image) -> Option<Reads> {
    let list = unique(functions_referencing(image, b"dm-spacer"))?;
    let row = unique(functions_referencing(image, b"dm-item"))?;
    if list == row || row != unique(functions_referencing(image, b"dm-top-item"))? {
        return None;
    }
    let models = functions_referencing(image, MODEL);
    let list_calls = image.callees(list, Callees::CALLS);
    let row_calls = image.callees(row, Callees::CALLS);
    let selector = unique(
        models
            .into_iter()
            .filter(|at| list_calls.contains(at) && row_calls.contains(at))
            .collect(),
    )?;
    arguments::forwards(image, selector, 2).ok()?;
    let mut callers = BTreeMap::<_, Vec<_>>::new();
    for site in image.callers(selector) {
        callers.entry(image.function_start(site)?).or_default().push(site);
    }
    let mut sites = Vec::new();
    let mut scroll = None;
    // The final list read feeds only the DM list viewed event. Keep that
    // read native and change just the list keys and visible range.
    let viewed = unique(functions_referencing(image, b"dm_list_viewed"))?;
    let event = image.only_caller(viewed)?;
    if image.function_start(event)? != list {
        return None;
    }
    let metrics = callers.get(&list)?.iter().copied().filter(|&site| site < event).max()?;
    // The scroll helper reads it on initial selection, jump and deselection.
    // Row rendering checks emptiness and delegates indexing to its own helper.
    for (parent, calls, count) in [(list, list_calls, 3), (row, row_calls, 1)] {
        let child = unique(calls.into_iter().filter(|at| callers.contains_key(at)).collect())?;
        if parent == list {
            scroll = Some(child);
        }
        if image.function_start(image.only_caller(child)?)? != parent {
            return None;
        }
        let direct = callers.get(&parent)?;
        let nested = callers.get(&child)?;
        if direct.len() != count
            || nested.len() != count
            || !nested.iter().any(|&site| uses_ids(image, site, parent == row))
        {
            return None;
        }
        sites.extend(direct.iter().copied().filter(|&site| site != metrics));
        sites.extend_from_slice(nested);
    }
    let scroll = scroll?;
    let sections = super::slots::locate(image, list, selector, row, scroll);
    Some(Reads {
        selector,
        sites,
        selection: super::selection::locate(image, list, scroll, selector),
        sections,
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use crate::components::gpui::Gpui;
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::Image;

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static KEYBOARD: AtomicBool = AtomicBool::new(false);

    #[cfg(not(test))]
    pub(crate) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire) && crate::components::gpui::surface_hooks::draw_ready()
    }

    #[cfg(not(test))]
    pub(crate) fn keyboard_ready() -> bool {
        KEYBOARD.load(Ordering::Acquire)
    }

    type Selector = unsafe fn(usize, usize) -> (*const u64, usize);

    unsafe fn read(model: usize, app: usize) -> (*const u64, usize) {
        // SAFETY: the direct calls have the checked Win64 Rust scalar-pair ABI.
        let original: Selector = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
        // SAFETY: pass through both live arguments, including the borrow of App.
        let (data, len) = unsafe { original(model, app) };
        if data.is_null() || !data.is_aligned() || len > isize::MAX as usize / size_of::<u64>() {
            return (data, len);
        }
        // SAFETY: DmListOrder lends the calling sidebar a contiguous slice
        // of channel IDs. The projection copies IDs and never writes to it.
        let native = unsafe { std::slice::from_raw_parts(data, len) };
        Gpui::dm_list_order(native).unwrap_or((data, len))
    }

    unsafe fn read_for_jump(model: usize, app: usize) -> (*const u64, usize) {
        // SAFETY: this is one of the same borrowed DmListOrder reads. The
        // selected-DM scan alone can return before recording its jump.
        let (data, len) = unsafe { read(model, app) };
        let len = Gpui::dm_list_frame(|frame| Some(frame.scroll_len(data, len))).unwrap_or(len);
        (data, len)
    }

    pub(crate) fn install(image: &Image) -> Result<usize, String> {
        let reads = super::locate(image).ok_or("DM order selector or sidebar reads unavailable")?;
        let navigation = super::super::navigation::install(image, reads.selector);
        let unread = super::super::unread::install(image);
        KEYBOARD.store(navigation.is_ok() && unread.is_ok(), Ordering::Release);
        if let Err(error) = navigation {
            crate::log(&format!("DM keyboard traversal unavailable: {error}"));
        }
        if let Err(error) = unread {
            crate::log(&format!("DM unread traversal unavailable: {error}"));
        }
        ORIGINAL.store(reads.selector, Ordering::Release);
        let jump = reads.selection.as_ref().map(|route| route.scroll_read);
        for site in reads.sites {
            let detour: Selector = if Some(site) == jump { read_for_jump } else { read };
            replace_direct_call(image, site, reads.selector, detour as usize, || Ok(()))?;
        }
        if let Err(error) = reads
            .sections
            .and_then(|slots| super::super::slots::install(image, slots))
        {
            crate::log(&format!("DM sections unavailable: {error}"));
        } else if let Err(error) = reads
            .selection
            .ok_or_else(|| "DM destination unavailable".to_owned())
            .and_then(|route| super::super::selection::install(image, route))
        {
            crate::log(&format!("DM section selection unavailable: {error}"));
        }
        // No owner can activate a partial installation.
        INSTALLED.store(true, Ordering::Release);
        Ok(reads.selector)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use win64::install;
#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(crate) use win64::{keyboard_ready, ready};

#[cfg(test)]
#[test]
fn dm_selection_locates_the_route_used_by_the_list_and_scroll_helper() {
    use crate::utils::pins::{Index, Pins};

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let reads = locate(&image).expect("DM order selector");
    let route = reads.selection.expect("DM list destination");
    assert!(!reads.sites.contains(&route.site));
    assert!(reads.sites.contains(&route.scroll_read));
    let mut pins = Pins::open(&image, "dm_selection");
    pins.address("destination", route.target);
    pins.address("destination_call", route.site);
    pins.address("scroll_read", route.scroll_read);
    pins.pin("tag", Index(route.tag as usize));
}

#[cfg(test)]
#[test]
fn dm_keyboard_navigation_locates_only_the_owned_destination_collector() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let reads = locate(&image).expect("DM order selector");
    let (site, collect) = super::navigation::locate(&image, reads.selector).expect("DM keybind collector");
    assert!(!reads.sites.contains(&site));
    assert!(super::navigation::locate(&image, collect).is_none());
    let mut pins = crate::utils::pins::Pins::open(&image, "dm_keyboard");
    pins.address("selector", reads.selector);
    pins.address("collector", collect);
    pins.address("collector_call", site);
}

#[cfg(test)]
#[test]
fn dm_sidebar_reads_do_not_include_channel_navigation() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let wrapper = unique(functions_referencing(&image, b"dm-list-box")).expect("DM list wrapper");
    assert_eq!(Some(wrapper), unique(functions_referencing(&image, b"dm-list")));
    let reads = locate(&image).expect("native DM sidebar order");
    reads.sections.expect("native DM section slots");
    let navigation = functions_referencing(&image, b"navigateToChannel");
    let all = image.callers(reads.selector);
    assert!(
        all.iter()
            .any(|&site| navigation.contains(&image.function_start(site).unwrap()))
    );
    assert_eq!(reads.sites.iter().collect::<BTreeSet<_>>().len(), 7);
    for site in reads.sites {
        assert!(all.contains(&site));
        assert!(!navigation.contains(&image.function_start(site).unwrap()));
    }
}
