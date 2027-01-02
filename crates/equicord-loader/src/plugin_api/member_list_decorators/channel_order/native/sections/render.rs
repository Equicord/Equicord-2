use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::locate::{self, Slots};
use super::{Categories, Entry};
use crate::components::gpui::{self, Gpui};
use crate::plugin_api::member_list_decorators::channel_order::{self, MAX_SECTIONS};
use crate::plugin_api::message_decorations;
use crate::utils::{hook::replace_direct_call, image::Image};

static SLOTS: OnceLock<Slots> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static HEADING: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(super) fn slots() -> Option<&'static Slots> {
    INSTALLED.load(Ordering::Acquire).then(|| SLOTS.get()).flatten()
}

#[cfg(not(test))]
pub(in super::super) fn ready() -> bool {
    slots().is_some() && message_decorations::hosts_views() && gpui::is_ready()
}

impl Slots {
    unsafe fn key(&self, list: *const u8, index: usize) -> Option<u64> {
        if list.is_null() || !channel_order::ACTIVE.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: both callbacks index the same two vectors in the live
        // model. Borrow only their pointer/length pairs, never the capacity.
        let [rows, len] = unsafe { list.add(self.rows).cast::<[usize; 2]>().read_unaligned() };
        if index >= len || rows == 0 || len > isize::MAX as usize / size_of::<Entry>() {
            return None;
        }
        let row = unsafe { &*(rows as *const Entry).add(index) };
        if row.tag() != self.tag {
            return None;
        }
        let [keys, count] = unsafe { list.add(self.keys).cast::<[usize; 2]>().read_unaligned() };
        if keys == 0 || count != len {
            return None;
        }
        let key = unsafe { (keys as *const u64).add(index).read_unaligned() };
        channel_order::priorities()?.heading(key).map(|_| key)
    }
}

fn activate(click: &str, position: Option<[f32; 2]>) -> bool {
    channel_order::list_sections::dispatch(channel_order::List::Channel, click, position)
}

fn render(g: &Gpui, key: u64) -> Option<gpui::Div> {
    static IDS: gpui::Places<MAX_SECTIONS> = gpui::Places::new();
    let slots = slots()?;
    let order = channel_order::priorities()?;
    let heading = order.heading(key)?;
    let id = IDS.get(heading.place, || format!("equicord-channel-section-{}", heading.place));
    // SAFETY: the height reader accepts a borrowed row, and its switch
    // dispatches this payload-free variant to the native category arm.
    let metric: unsafe extern "C-unwind" fn(*const Entry) -> f32 = unsafe { std::mem::transmute(slots.metric) };
    let height = unsafe { metric(&Entry::heading(slots.tag)) };
    Some(heading.render(
        g,
        height,
        id,
        |click| {
            activate(click, None);
        },
        activate,
    ))
}

unsafe extern "C-unwind" fn row(
    out: *mut u8,
    owner: usize,
    list: *const u8,
    model: usize,
    index: usize,
    window: usize,
    cx: *mut *mut c_void,
) -> *mut u8 {
    let slots = SLOTS.get().unwrap();
    // SAFETY: the row delegate forwards the list, index, Window and
    // Context. Its caller owns the 32-byte AnyElement output slot.
    if let Some(key) = unsafe { slots.key(list, index) } {
        gpui::render_with_app(unsafe { cx.read() }, || {
            let g = Gpui;
            let heading = render(&g, key).unwrap_or_else(|| g.div());
            g.into_any(heading, out);
        });
        return out;
    }
    type Row = unsafe extern "C-unwind" fn(*mut u8, usize, *const u8, usize, usize, usize, *mut *mut c_void) -> *mut u8;
    let original: Row = unsafe { std::mem::transmute(slots.row.1) };
    unsafe { original(out, owner, list, model, index, window, cx) }
}

unsafe extern "C-unwind" fn skip(list: *const u8, index: usize) -> u8 {
    let slots = SLOTS.get().unwrap();
    // SAFETY: run the native visibility predicate first, preserving its
    // answer whenever Phoenix itself wants to suppress this slot.
    let original: unsafe extern "C-unwind" fn(*const u8, usize) -> u8 = unsafe { std::mem::transmute(slots.skip.1) };
    let hidden = unsafe { original(list, index) };
    if hidden != 0 {
        return hidden;
    }
    let Some(key) = (unsafe { slots.key(list, index) }) else {
        return 0;
    };
    // There is only a conditional jump between this return and the
    // following empty box call. No callback can observe the pending key.
    HEADING.set(Some(key));
    1
}

unsafe extern "C-unwind" fn empty() -> usize {
    let key = HEADING.take();
    // SAFETY: the target is the shared Leyline box constructor. Consume
    // the key before even that call, so nested rendering is independent.
    let original: unsafe extern "C-unwind" fn() -> usize = unsafe { std::mem::transmute(SLOTS.get().unwrap().empty.1) };
    let node = unsafe { original() };
    key.map_or(node, |key| message_decorations::append_keyed_view(node, key, render))
}

pub(in super::super) fn install(
    image: &Image,
    append: usize,
    builder: usize,
    categories: &Categories,
) -> Result<(), String> {
    let targets = locate::locate(image, append, builder, categories)?;
    SLOTS.set(targets).map_err(|_| "channel sections already installed")?;
    let targets = SLOTS.get().unwrap();
    for ((at, target), detour) in [
        (targets.row, row as *const () as usize),
        (targets.empty, empty as *const () as usize),
        (targets.skip, skip as *const () as usize),
    ] {
        replace_direct_call(image, at, target, detour, || Ok(()))?;
    }
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}
