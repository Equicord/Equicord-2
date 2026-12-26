//! HorizontalServerList: the guild rail as a row over the top or bottom edge of the window.
//!
//! The workspace lays the rail out in a box at the left of `app-body`. While the plugin is on, the call that
//! sizes that box also lifts it over the body's edge (`place`), the body gets that much padding (`room`), and the
//! channel column takes the width the rail left. The rail's render then shows a row that scrolls sideways in
//! place of its list. The rail's own item renderer draws every entry, so clicks, drags, menus and the buttons of
//! `equicord.ui.serverList` are the same ones.
//!
//! The renderer takes some badges as arguments that only the list's own views know. So the list stays laid out
//! below the row's clipped edge and `saw` keeps what it hands the renderer.

mod tooltips;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use serde_json::Value;

use super::server_list;
use crate::api::settings_model;
use crate::components::gpui::{self, Div, Gpui, Style};
use crate::utils::image::Image;

const ENABLED: &str = "plugins.HorizontalServerList.enabled";
const POSITION: &str = "plugins.HorizontalServerList.position";
const ALIGNMENT: &str = "plugins.HorizontalServerList.alignment";
const REVERSE: &str = "plugins.HorizontalServerList.reverse";

/// The space at either side of an icon with the gap to the next one, as a share of the rail's width.
const SIDE: f32 = 12.0 / 72.0;
const GAP: f32 = 8.0 / 72.0;
/// The widest the box around a selection marker gets. It is 8 of 72 pixels wide.
const MARKER: f32 = 12.0 / 72.0;
/// The most words of a wrapper that can lead to the element it holds.
const WRAPPER: usize = 64;
/// Tall enough for the unseen list to draw every entry.
const LIST_HEIGHT: f32 = 100_000.0;

const ABSOLUTE: u8 = 1;
const FLEX: u8 = 1;
const HIDDEN: [u8; 2] = [2, 2];
const NO_DISPLAY: u8 = 3;
const CENTER: u8 = 4;
const AUTO: u64 = 0xFFFF_FFFF;
const FULL: u64 = 0x3F80_0000_0000_0002;
const BACKGROUND_SIZE: usize = 0x48;

const TOP: usize = 0;
const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;

const AT_BOTTOM: u8 = 1;
const REVERSED: u8 = 2;
const ALIGN_CENTER: u8 = 4;
const ALIGN_END: u8 = 8;

static READY: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
static LOOK: AtomicU8 = AtomicU8::new(0);
/// The row's height in pixels as `f32` bits, 0 while the rail keeps its place.
static HEIGHT: AtomicU32 = AtomicU32::new(0);
/// The views that draw the rail's box and the rail, which a notify of the workspace leaves cached.
static BOX_VIEW: AtomicU64 = AtomicU64::new(0);
static RAIL_VIEW: AtomicU64 = AtomicU64::new(0);

/// What the list hands the item renderer about an entry's badges.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Badges {
    count: usize,
    marked: bool,
    /// An `Arc` of the server's media state, or 0. The renderer takes a reference.
    media: usize,
}

impl Badges {
    fn share(self) -> Self {
        if self.media != 0 {
            // SAFETY: the strong count opens the allocation, kept alive by a reference the caller holds.
            unsafe { &*(self.media as *const AtomicUsize) }.fetch_add(1, Ordering::Relaxed);
        }
        self
    }
}

thread_local! {
    static DRAWING: Cell<bool> = const { Cell::new(false) };
    /// The Interactivity of the row's Div, and whether that paints.
    static ROW: Cell<usize> = const { Cell::new(0) };
    static PAINTING: Cell<bool> = const { Cell::new(false) };
    /// The top and the size of the boxes around the row's markers.
    static MARKERS: Cell<[f32; 3]> = const { Cell::new([0.0; 3]) };
    static WINDOW: Cell<usize> = const { Cell::new(0) };
    static BADGES: RefCell<Vec<Badges>> = const { RefCell::new(Vec::new()) };
    static KINDS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// Badges the list moved on from, whose references the renderer takes back at the next render.
    static SPENT: RefCell<Vec<Badges>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn install(image: &Image) -> String {
    if !server_list::draws_rail() {
        return "server_row: off, the rail's render or its item renderer is not hooked".to_owned();
    }
    if let Err(err) = gpui::turn_quads(image, turn) {
        crate::log(&format!("server_row: its markers stay upright, {err}"));
    }
    let tooltips = server_list::item_renderer(image).and_then(|renderer| tooltips::install(image, renderer));
    READY.store(true, Ordering::Release);
    read_settings();
    settings_model::on_change(|key| {
        if key.starts_with("plugins.HorizontalServerList.") {
            read_settings();
            redraw_soon();
        }
    });
    match tooltips {
        Ok(_) => "server_row: installed".to_owned(),
        Err(err) => format!("server_row: installed, its tooltips cover the next icons: {err}"),
    }
}

fn read_settings() {
    let (on, look) = settings_model::with_read(|values| {
        let is = |key: &str, choice: &str| values.get(key).and_then(Value::as_str) == Some(choice);
        let flag = |key: &str| values.get(key).and_then(Value::as_bool) == Some(true);
        let mut look = 0;
        for (set, bit) in [
            (is(POSITION, "bottom"), AT_BOTTOM),
            (flag(REVERSE), REVERSED),
            (is(ALIGNMENT, "center"), ALIGN_CENTER),
            (is(ALIGNMENT, "end"), ALIGN_END),
        ] {
            look |= if set { bit } else { 0 };
        }
        (flag(ENABLED), look)
    });
    LOOK.store(look, Ordering::Release);
    ON.store(on, Ordering::Release);
}

fn look(bit: u8) -> bool {
    LOOK.load(Ordering::Acquire) & bit != 0
}

/// Whether the plugin is on and this build has everything the row needs.
pub(crate) fn wanted() -> bool {
    ON.load(Ordering::Acquire) && READY.load(Ordering::Acquire) && gpui::is_ready() && gpui::pads_body()
}

pub(crate) fn height() -> f32 {
    f32::from_bits(HEIGHT.load(Ordering::Acquire))
}

/// The edge of `app-body` that makes room for the row, and how much.
pub(crate) fn room() -> Option<(&'static str, f32)> {
    let height = height();
    let edge = if look(AT_BOTTOM) {
        "padding-bottom"
    } else {
        "padding-top"
    };
    (height > 0.0).then_some((edge, height))
}

pub(crate) fn boxed_by(window: usize) {
    BOX_VIEW.store(Gpui::rendered_view_id(window as *mut _), Ordering::Release);
}

pub(crate) fn gone() {
    HEIGHT.store(0, Ordering::Release);
}

pub(crate) fn drawing() -> bool {
    DRAWING.get()
}

fn px(value: f32) -> u64 {
    u64::from(value.to_bits()) << 32
}

fn pixels(length: u64) -> Option<f32> {
    let value = f32::from_bits((length >> 32) as u32);
    (length as u32 == 0 && value.is_finite()).then_some(value)
}

fn edge(field: usize, side: usize) -> usize {
    field + side * 8
}

/// Lift the rail's box over the body's edge. The box is as tall as the rail is wide.
///
/// # Safety
/// `style` is the box's refinement, sized `width` pixels wide by the builder that just returned it.
pub(crate) unsafe fn place(style: *mut u8, width: f32) -> bool {
    let placed = Gpui::style_at(style).filter(|_| !style.is_null() && width > 0.0);
    let Some(style) = placed.filter(|style| pixels(style.get(style.layout.size)) == Some(width)) else {
        gone();
        return false;
    };
    let height = width.round();
    let (near, far) = if look(AT_BOTTOM) { (BOTTOM, TOP) } else { (TOP, BOTTOM) };
    let at = style.layout;
    style.put(at.position, ABSOLUTE);
    // The insets count from inside the padding.
    style.put(edge(at.inset, near), px(-height));
    style.put(edge(at.inset, far), AUTO);
    style.put(edge(at.inset, RIGHT), px(0.0));
    // A marker is cut off at its entry's left edge, so the row starts an entry early.
    style.put(edge(at.inset, LEFT), px(-height));
    style.put(at.size, AUTO);
    // The renderer goes on to set the window's height, which a maximum overrules.
    style.put(at.max_size + 8, px(height));
    HEIGHT.store(height.to_bits(), Ordering::Release);
    true
}

/// Keep the user panel's box on the channel column. The workspace hangs it one rail left of the column, which covers
/// the rail's width by now.
///
/// # Safety
/// `style` is the box's refinement the builder just returned.
pub(crate) unsafe fn place_panel(style: *mut u8, rail: f32) {
    if height() <= 0.0 || style.is_null() {
        return;
    }
    if let Some(style) = Gpui::style_at(style) {
        style.put(edge(style.layout.inset, LEFT), px(rail));
    }
}

/// Keep what the list hands the renderer for an entry.
pub(super) fn saw(index: usize, [count, marked, media]: [usize; 3], window: usize) {
    if DRAWING.get() || height() <= 0.0 || window == 0 || window != WINDOW.get() || !media.is_multiple_of(8) {
        return;
    }
    let badges = Badges {
        // The narrow arguments ride in whole registers with a stale rest.
        count: count & 0xFFFF_FFFF,
        marked: marked & 0xFF != 0,
        media,
    };
    let changed = BADGES.with_borrow_mut(|kept| {
        if kept.len() <= index {
            kept.resize(index + 1, Badges::default());
        }
        if kept[index] == badges {
            return false;
        }
        let old = std::mem::replace(&mut kept[index], badges.share());
        if old.media != 0 {
            SPENT.with_borrow_mut(|spent| spent.push(old));
        }
        true
    });
    if changed {
        redraw_soon();
    }
}

/// A notify during a frame is lost, so ask once this one is out.
fn redraw_soon() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if !ASKED.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            ASKED.store(false, Ordering::Release);
            if super::notifications::on_app(redraw).is_ok() {
                super::notifications::wake();
            }
        });
    }
}

fn redraw(app: *mut c_void) {
    for view in [&BOX_VIEW, &RAIL_VIEW] {
        Gpui::notify_view(app, view.load(Ordering::Acquire));
    }
    Gpui::notify_current_view(app);
}

/// One render of the rail: what the item renderer needs to draw an entry.
struct Rail {
    state: usize,
    window: usize,
    cx: usize,
}

impl Rail {
    /// The renderer takes the reference `badges` holds.
    fn entry(&self, index: usize, badges: Badges) -> [u64; 4] {
        let mut element = [0u64; 4];
        let outer = DRAWING.replace(true);
        server_list::item_detour(
            &mut element,
            self.state,
            index,
            badges.count,
            usize::from(badges.marked),
            badges.media,
            self.window,
            self.cx,
        );
        DRAWING.set(outer);
        element
    }

    /// Have the renderer take the spent references, in a box that shows nothing.
    fn empty_spent(&self) -> Option<Div> {
        let spent = SPENT.take();
        if spent.is_empty() {
            return None;
        }
        let g = Gpui;
        let bin = g.style(g.div(), |style| style.put(style.layout.display, NO_DISPLAY));
        Some(
            spent
                .into_iter()
                .fold(bin, |bin, badges| g.push_any(bin, self.entry(0, badges))),
        )
    }
}

/// Put the row in place of the rail's finished Div at `out`.
pub(super) fn wrap(out: *mut u8, state: usize, window: usize, cx: usize) {
    if out.is_null() || state == 0 || !gpui::is_ready() {
        return;
    }
    RAIL_VIEW.store(Gpui::rendered_view_id(window as *mut _), Ordering::Release);
    let rail = Rail { state, window, cx };
    let height = height();
    let kinds = server_list::kinds(state).filter(|kinds| !kinds.is_empty());
    // SAFETY: the render wrote a whole Div to `out` and nothing else has it yet.
    let list = || unsafe { out.cast::<Div>().read() };
    let row = if height > 0.0 {
        let Some(kinds) = kinds else { return };
        WINDOW.set(window);
        build(&rail, list(), &kinds, height)
    } else {
        let kept = BADGES.take();
        SPENT.with_borrow_mut(|spent| spent.extend(kept.into_iter().filter(|badges| badges.media != 0)));
        if kinds.is_none() {
            return;
        }
        match rail.empty_spent() {
            Some(bin) => Gpui.child(list(), bin),
            None => return,
        }
    };
    // SAFETY: `list` moved the Div out, and this one holds it.
    unsafe { out.cast::<Div>().write(row) };
}

fn build(rail: &Rail, list: Div, kinds: &[u32], height: f32) -> Div {
    let g = Gpui;
    let mut background = [0u8; BACKGROUND_SIZE];
    let list = g.style(list, |style| {
        let at = style.layout;
        background = style.get(at.background);
        style.put(at.position, ABSOLUTE);
        style.put(edge(at.inset, TOP), px(height));
        style.put(edge(at.inset, LEFT), px(0.0));
        style.put(at.size, [px(height), px(LIST_HEIGHT)]);
    });
    let old = KINDS.replace(kinds.to_vec());
    let badges = BADGES.with_borrow_mut(|kept| {
        let left = follow(kept, &old, kinds);
        SPENT.with_borrow_mut(|spent| spent.extend(left.into_iter().filter(|badges| badges.media != 0)));
        kept.clone()
    });

    let reverse = look(REVERSED);
    let mut row = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.size, [FULL; 2]);
        style.put(style.layout.align_items, CENTER);
        // The row starts an entry left of the window, see `place`.
        style.put(edge(style.layout.padding, LEFT), px(height));
    });
    row = g.scroll_row(row);
    ROW.set(g.interactivity(&row).unwrap_or(0));
    let centered = look(ALIGN_CENTER);
    // Auto margins give way once the entries need more than the row has, justify-content would not.
    if centered || look(ALIGN_END) != reverse {
        row = g.child(row, spring(&g));
    }
    for nth in 0..kinds.len() {
        let index = if reverse { kinds.len() - 1 - nth } else { nth };
        let element = rail.entry(index, badges.get(index).copied().unwrap_or_default().share());
        // SAFETY: nothing else has the element just drawn.
        unsafe {
            tighten(&g, element, index == 0, height);
            unfold(&g, element, height);
        }
        let cell = g.style(g.div(), |style| {
            let at = style.layout;
            style.flex_shrink(0.0);
            if let Some(margin) = at.margin {
                for (side, outer) in [(LEFT, 0), (RIGHT, kinds.len() - 1)] {
                    if nth != outer {
                        style.put(edge(margin, side), px(-height * SIDE));
                    }
                }
            }
            // An entry that shows nothing must not pull the next ones along.
            style.put(at.min_size, px(2.0 * SIDE * height));
        });
        row = g.child(row, g.push_any(cell, element));
    }
    if centered || look(ALIGN_END) == reverse {
        row = g.child(row, spring(&g));
    }

    let mut frame = g.style(g.div(), |style| {
        style.put(style.layout.size, [FULL; 2]);
        style.put(style.layout.overflow, HIDDEN);
        style.put(style.layout.background, background);
    });
    frame = g.child(g.child(frame, list), row);
    match rail.empty_spent() {
        Some(bin) => g.child(frame, bin),
        None => frame,
    }
}

fn spring(g: &Gpui) -> Div {
    g.style(g.div(), |style| {
        if let Some(margin) = style.layout.margin {
            style.put(edge(margin, LEFT), AUTO);
        }
    })
}

/// Move `kept` along with the entries when the rail goes from the kinds `old` to `new`, and return what is left
/// over. The list draws after the row, so every server would otherwise show its neighbour's badges for a frame
/// when one entry comes or goes. A kind that gained or lost some starts over.
fn follow(kept: &mut Vec<Badges>, old: &[u32], new: &[u32]) -> Vec<Badges> {
    let mut left = std::mem::take(kept);
    left.resize(left.len().max(old.len()), Badges::default());
    if old == new {
        let gone = left.split_off(new.len());
        *kept = left;
        return gone;
    }
    let places =
        |kinds: &[u32], kind: u32| -> Vec<usize> { (0..kinds.len()).filter(|&at| kinds[at] == kind).collect() };
    kept.resize(new.len(), Badges::default());
    for (at, &kind) in new.iter().enumerate() {
        if new[..at].contains(&kind) {
            continue;
        }
        let (from, to) = (places(old, kind), places(new, kind));
        if from.len() == to.len() {
            for (from, to) in from.into_iter().zip(to) {
                kept[to] = std::mem::take(&mut left[from]);
            }
        }
    }
    left
}

/// Level an entry with the row's middle, and stand the line between the messages and the servers upright.
unsafe fn tighten(g: &Gpui, element: [u64; 4], home: bool, height: f32) {
    // SAFETY: the caller's live element and the elements it holds.
    unsafe {
        let Some(entry) = g.any_div_ptr(element) else { return };
        g.restyle(entry, |style| style.put(edge(style.layout.padding, TOP), px(0.0)));
        let Some(first) = g.elements_of(entry).first().and_then(|&first| g.any_div_ptr(first)) else {
            return;
        };
        if home {
            g.restyle(first, |style| style.put(edge(style.layout.padding, TOP), px(0.0)));
        }
        let mut thickness = None;
        g.restyle(first, |style| {
            let [width, tall] = style.get::<[u64; 2]>(style.layout.size);
            thickness = pixels(tall).filter(|&tall| tall > 0.0 && tall <= 2.0);
            if thickness.is_some() {
                style.put(style.layout.size, [tall, width]);
            }
        });
        if let Some(thickness) = thickness {
            let width = height * (2.0 * SIDE + GAP) + thickness;
            g.restyle(entry, |style| style.put(style.layout.size, px(width)));
        }
    }
}

/// Lay the tile and the servers of an open folder out beside each other.
/// The entry of one holds a column as wide as an icon, with the backdrop, the tile and, behind the wrapper that
/// animates it, the column of servers.
///
/// # Safety
/// `element` is live and nothing else touches it during the call.
unsafe fn unfold(g: &Gpui, element: [u64; 4], height: f32) {
    // SAFETY: the caller's live element and the elements it holds.
    unsafe {
        let Some(entry) = g.any_div_ptr(element) else { return };
        let Some(column) = g.elements_of(entry).first().and_then(|&first| g.any_div_ptr(first)) else {
            return;
        };
        let parts = g.elements_in(column);
        if parts.len() != 3 {
            return;
        }
        let parts = parts.cast::<[u64; 4]>();
        let servers = parts.add(2);
        let (Some(backdrop), Some(list)) = (g.any_div_ptr(*parts), held(g, servers, 4)) else {
            return;
        };
        // The list is in an element that slides it open, no wider than one server. They trade places, as each is
        // dropped from where it ends up.
        if list != servers {
            std::ptr::swap_nonoverlapping(list.cast::<u64>(), servers.cast(), 4);
        }
        let Some(servers) = g.any_div_ptr(*servers) else { return };
        g.restyle(entry, |style| style.put(style.layout.size, AUTO));
        g.restyle(column, |style| side_by_side(style, height));
        g.restyle(servers, |style| side_by_side(style, height));
        // It reaches as far past the icons as it does in the rail.
        g.restyle(backdrop, |style| {
            style.put(style.layout.size, AUTO);
            for side in ends() {
                style.put(edge(style.layout.inset, side), px(height * SIDE));
            }
        });
    }
}

/// Where the element of a Div is that `element` holds, behind up to `depth` elements that only wrap another one.
///
/// # Safety
/// `element` is live and nothing else touches it during the call.
unsafe fn held(g: &Gpui, element: *mut [u64; 4], depth: usize) -> Option<*mut [u64; 4]> {
    // SAFETY: an `AnyElement` is live with its allocation, whose size its vtable has.
    unsafe {
        let outer = element.read_unaligned();
        if g.any_div_ptr(outer).is_some() {
            return Some(element);
        }
        let deeper = depth.checked_sub(1)?;
        let words = (*(outer[2] as *const usize).add(1) / 8).min(WRAPPER);
        (0..words.saturating_sub(3))
            .map(|word| (outer[1] as *mut u64).add(word).cast::<[u64; 4]>())
            .filter(|inner| alike(inner.read_unaligned(), outer))
            .find_map(|inner| held(g, inner, deeper))
    }
}

/// Whether `words` are an `AnyElement` of the frame that `element` is of. Both start with the arena's live flag, and
/// the vtables of elements are close together.
fn alike(words: [u64; 4], element: [u64; 4]) -> bool {
    words[0] == element[0]
        && words[1] > u64::from(u32::MAX)
        && words[1].is_multiple_of(8)
        && words[2].is_multiple_of(8)
        && words[2].abs_diff(element[2]) < 0x200_0000
}

/// The edges the row starts and ends at.
fn ends() -> [usize; 2] {
    if look(REVERSED) { [RIGHT, LEFT] } else { [LEFT, RIGHT] }
}

fn side_by_side(style: &Style, height: f32) {
    let at = style.layout;
    style.put(at.size, AUTO);
    style.put(at.display, FLEX);
    if let Some(direction) = at.flex_direction {
        style.put(direction, if look(REVERSED) { 2u8 } else { 0 });
    }
    style.put(at.align_items, CENTER);
    style.put(at.gap, px(-2.0 * SIDE * height));
}

/// Lay Home and the plugin buttons after it out by the row.
pub(super) fn beside_home(column: Div) -> Div {
    Gpui.style(column, |style| side_by_side(&style, height()))
}

/// While the returned scope lives, the row with the Interactivity `identity` paints.
pub(crate) fn paint(identity: usize) -> Option<Painting> {
    (identity != 0 && identity == ROW.get() && height() > 0.0).then(|| Painting(PAINTING.replace(true)))
}

pub(crate) struct Painting(bool);

impl Drop for Painting {
    fn drop(&mut self) {
        PAINTING.set(self.0);
    }
}

/// Where a quad of the row goes when it is a marker.
fn turn(bounds: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let [_, top, width, tall] = clip;
    if PAINTING.get() && holds_marker(height(), bounds, clip) {
        MARKERS.set([top, width, tall]);
    }
    // The servers of an open folder also paint by themselves, while the rest of the row keeps its last frame.
    (PAINTING.get() || MARKERS.get() == [top, width, tall])
        .then(|| turned(height(), bounds, clip))
        .flatten()
}

/// Whether `clip` is the box around a marker at `bounds`, which is out of sight behind its left edge at rest.
fn holds_marker(row: f32, [left, _, width, tall]: [f32; 4], [clip, _, clip_width, _]: [f32; 4]) -> bool {
    let shown = left + width - clip;
    row > 0.0 && clip_width > 0.0 && clip_width <= row * MARKER && tall <= row && (0.0..=clip_width).contains(&shown)
}

/// Where a quad at `bounds` (left, top, width, height) inside `clip` goes when it is an entry's marker: along the
/// row's bottom edge under the icon, as in a rail turned to the left. The marker slides in from behind the left edge
/// of its own narrow box, which is the edge of its entry, and is level with the row's middle.
fn turned(row: f32, bounds: [f32; 4], clip: [f32; 4]) -> Option<[f32; 4]> {
    let [left, top, width, tall] = bounds;
    let shown = left + width - clip[0];
    (holds_marker(row, bounds, clip) && shown > 0.0).then(|| {
        [
            clip[0] + row / 2.0 - tall / 2.0,
            top + f32::midpoint(tall, row) - shown,
            tall,
            width,
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(count: usize) -> Badges {
        Badges {
            count,
            ..Badges::default()
        }
    }

    #[test]
    fn badges_follow_their_entries() {
        let mut kept = vec![counted(1), counted(2), counted(3)];
        assert!(follow(&mut kept, &[0, 1, 1], &[0, 1, 1]).is_empty());
        let left = follow(&mut kept, &[0, 1, 1], &[0, 5, 1, 1]);
        assert_eq!(kept, [counted(1), Badges::default(), counted(2), counted(3)]);
        assert!(left.iter().all(|badges| *badges == Badges::default()));
    }

    #[test]
    fn a_kind_that_changed_its_number_starts_over() {
        let mut kept = vec![counted(1), counted(2), counted(3)];
        let left = follow(&mut kept, &[0, 1, 1], &[0, 1]);
        assert_eq!(kept, [counted(1), Badges::default()]);
        assert_eq!(left, [Badges::default(), counted(2), counted(3)]);
    }

    #[test]
    fn markers_turn_to_the_bottom_edge() {
        let clip = [100.0, 0.0, 8.0, 72.0];
        assert_eq!(
            turned(72.0, [96.0, 16.0, 8.0, 40.0], clip),
            Some([116.0, 68.0, 40.0, 8.0])
        );
        assert_eq!(turned(72.0, [92.0, 16.0, 8.0, 40.0], clip), None);
        assert_eq!(turned(0.0, [96.0, 16.0, 8.0, 40.0], clip), None);
        assert_eq!(turned(72.0, [100.0, 16.0, 48.0, 48.0], [100.0, 0.0, 48.0, 72.0]), None);
    }
}
