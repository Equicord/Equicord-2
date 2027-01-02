//! Decorations for member, DM and channel rows.
//!
//! A member row builds its name as a leyline element, which goes into a new line with the decorations behind it.
//! A DM row builds its name as a GPUI `AnyElement`, which is wrapped in a div the same way.
//! Channel rows expose a keyed GPUI wrapper or a retained Leyline row.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
#[cfg(all(windows, target_arch = "x86_64"))]
mod voice;
use std::ffi::c_void;
use std::mem::transmute;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Decoration, Icon, Row, clicked};
use crate::api::SharedString;
use crate::components::gpui::{self, Div, Gpui};
use crate::components::theme_engine::hsl_to_rgba_u32;
use crate::patches::better_activities::{self, Child};
use crate::patches::locate::follow_tail_branches;
use crate::patches::{clickable_roles, force_owner_crown};
use crate::plugin_api::message_decorations::append_icon;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op};

const NAME_ARGUMENTS: usize = 6;
#[cfg(target_arch = "x86_64")]
const DM_ARGUMENTS: usize = 14;
const GAP: f32 = 4.0;
const FONT_SIZE: f32 = 12.0;
const FONT_WEIGHT: f32 = 500.0;

static NAME_TRAMP: AtomicUsize = AtomicUsize::new(0);
static DM_TRAMP: AtomicUsize = AtomicUsize::new(0);
pub(crate) static TOOLTIP: OnceLock<usize> = OnceLock::new();
static ROLE_TAG: OnceLock<usize> = OnceLock::new();

thread_local! {
    static BUILDING: Cell<Option<Row>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug)]
struct Targets {
    name: usize,
    tooltip: usize,
}

// The rows of a role's popout take other props and are no member list, so their name builder is left out.
fn locate_member(image: &Image) -> Result<Targets, String> {
    let gradient = image.find(b"member-role-name-gradient");
    let builders: Vec<usize> = gradient
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    let leyline = better_activities::locate(image)?;
    let rows = force_owner_crown::locate(image)?.rows;
    let props = rows.first().ok_or("no member rows")?.user_id;
    let mut names = Vec::new();
    let mut tooltip = None;
    for (row, leyline) in rows.iter().zip(&leyline).filter(|(row, _)| row.user_id == props) {
        let row = image.callees(row.at, Callees::CALLS);
        names.extend(row.iter().copied().filter(|callee| builders.contains(callee)));
        // The crown sets its tooltip last, then asks for the scale its icon is drawn at.
        tooltip = tooltip.or_else(|| {
            row.iter().find_map(|&callee| {
                let crown = image.callees(callee, Callees::CALLS);
                let scale = crown
                    .iter()
                    .position(|&callee| follow_tail_branches(image, callee) == leyline.scale)?;
                let icon = crown.iter().position(|&callee| callee == leyline.push_icon)?;
                (crown.first() == Some(&leyline.element) && scale < icon)
                    .then(|| crown[..scale].last().copied())
                    .flatten()
            })
        });
    }
    names.sort_unstable();
    names.dedup();
    let [name] = names[..] else {
        return Err(format!("name builder not unique ({} matches)", names.len()));
    };
    let tooltip = tooltip.ok_or("no tooltip on the owner crown")?;
    Ok(Targets { name, tooltip })
}

fn role_tag(image: &Image, name: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(name)?;
    let mut plain_branch = None;
    let mut loaded = None;
    let mut tags = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if Some(insn.at) == plain_branch
            && let Op::Load { mem, size: 1, .. } = insn.op
        {
            loaded = Some(state.load(mem, 0, 1));
        }
        if let Op::Branch(target) = insn.op
            && let Some(test) = state.test(insn)
            && !test.and
            && let Value::Loaded {
                from: Holder::Argument(2),
                offset,
                size,
            } = test.lhs
        {
            match (test.cond, test.rhs, offset, size) {
                (Cond::Equal, Value::Constant(u64::MAX), 0, 8) => plain_branch = Some(target),
                (Cond::NotEqual, Value::Constant(2), 8.., 1) if loaded == Some(test.lhs) => tags.push(offset as usize),
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    let [tag] = tags[..] else { return None };
    Some(tag)
}

fn locate_dm(image: &Image) -> Result<usize, String> {
    let mut found: Vec<usize> = image
        .find(b"dm-name-tip")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("DM name builder not unique ({} matches)", found.len())),
    }
}

pub fn enter(row: Row) {
    BUILDING.set(Some(row));
}

#[cfg(all(windows, target_arch = "x86_64"))]
type Items = std::sync::Arc<[Decoration]>;
#[cfg(not(all(windows, target_arch = "x86_64")))]
type Items = Vec<Decoration>;

fn shown(row: Row) -> Items {
    if !gpui::is_ready() || (matches!(row, Row::Member { .. }) && !super::MEMBERS.load(Ordering::Acquire)) {
        return Items::default();
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    let read = || {
        // A Leyline member name has no verified GPUI host. It can still
        // reuse the immutable items while keeping its existing redraw scope.
        let view = if matches!(row, Row::Dm { .. }) {
            Gpui::drawing_view_id()
        } else {
            0
        };
        super::for_view(row, view)
    };
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let read = || super::for_row(row);
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_default()
}

pub(crate) unsafe fn with_tooltip(item: usize, text: &str) -> usize {
    let Some(&tooltip) = TOOLTIP.get().filter(|_| !text.is_empty()) else {
        return item;
    };
    let tooltip: extern "C-unwind" fn(usize, *const SharedString, usize, usize, usize) -> usize = transmute(tooltip);
    tooltip(item, &SharedString::owned(text), 0, 0, 0)
}

fn icon_color([h, s, l, a]: [f32; 4]) -> u32 {
    hsl_to_rgba_u32(h * 360.0, s, l, (a * 255.0) as u8)
}

pub(crate) unsafe fn member_item(native: &better_activities::Targets, decoration: &Decoration, scale: f32) -> usize {
    let mut item = native.styled(native.line(2.0), |style| {
        style.flex_shrink(0.0);
        style.px::<1>(style.layout.font_size, FONT_SIZE);
        style.put(style.layout.font_weight, 1u32);
        style.put(style.layout.font_weight + 4, FONT_WEIGHT);
        style.put(style.layout.text_color, 1u32);
        style.put(style.layout.text_color + 4, decoration.color);
        if let Some(background) = decoration.background {
            style.px::<1>(style.layout.padding + 8, 4.0);
            style.px::<1>(style.layout.padding + 24, 4.0);
            style.px::<4>(style.layout.corner_radii, 4.0);
            style.background(background);
        }
    });
    match &decoration.icon {
        Some(Icon::Native(path)) => {
            if let Some(id) = Gpui::icon_id(path) {
                item = native.push_icon(item, id, icon_color(decoration.color), decoration.size * scale);
            } else if let Ok(path) = gpui::interned_asset(path) {
                item = append_icon(item, path, decoration.size, decoration.color);
            }
        }
        Some(Icon::Picture(url)) => {
            item = native.push_picture(item, SharedString::owned(url), decoration.size * scale, false);
        }
        None | Some(Icon::TypingDots) => {}
    }
    if let Some(text) = &decoration.text {
        item = native.push(item, &Child::text(SharedString::owned(text)));
    }
    if let Some(text) = &decoration.tooltip {
        item = with_tooltip(item, text);
    }
    if let Some(click) = &decoration.click {
        clickable_roles::make_decoration_clickable(&mut item, click);
    }
    item
}

extern "C-unwind" fn name_detour(
    user: u64,
    name: usize,
    looks: usize,
    extra: usize,
    font: usize,
    flag: usize,
) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(u64, usize, usize, usize, usize, usize) -> usize =
        unsafe { transmute(NAME_TRAMP.load(Ordering::Acquire)) };
    let plain = looks != 0
        && ROLE_TAG.get().is_some_and(|&tag| {
            let looks = looks as *const u8;
            // SAFETY: role_tag verifies both reads on the name builder's borrowed third argument.
            unsafe { looks.cast::<u64>().read_unaligned() == u64::MAX && looks.add(tag).read() == 2 }
        });
    let element = original(user, name, looks, extra, font, flag);
    let row = BUILDING
        .take()
        .filter(|row| matches!(row, Row::Member { user: building, .. } if *building == user));
    let (Some(row), Some(native)) = (row, better_activities::native()) else {
        return element;
    };
    if element == 0 {
        return element;
    }
    let element = if let Some(color) = crate::patches::custom_user_colors::member_color(user, plain) {
        // SAFETY: the name builder returns an owned leyline element, as consumed by push_element below.
        unsafe {
            native.styled(element, |style| {
                style.put(style.layout.text_color, 1u32);
                style.put(style.layout.text_color + 4, color);
            })
        }
    } else {
        element
    };
    let decorations = shown(row);
    if decorations.is_empty() {
        return element;
    }
    // SAFETY: the name is an owned element, which the new line takes over and the row gets instead.
    unsafe {
        let scale = native.scale();
        let mut line = native.styled(native.line(GAP), |style| {
            style.px::<1>(style.layout.min_size, 0.0);
        });
        line = native.push_element(line, element);
        for decoration in decorations.iter() {
            line = native.push_element(line, member_item(native, decoration, scale));
        }
        line
    }
}

fn member_item_id(index: usize) -> Option<&'static str> {
    static IDS: gpui::Places<{ super::MOST_NODE_CONTROLS }> = gpui::Places::new();
    IDS.get(index, || format!("equicord-member-{index}"))
}

fn badge_label(decoration: &Decoration) -> Option<&str> {
    decoration.tooltip.as_deref().or_else(|| {
        decoration.click.as_ref()?;
        Some(decoration.text.as_deref().unwrap_or_default())
    })
}

fn row_item(g: &Gpui, row_id: u64, index: usize, decoration: &Decoration) -> Div {
    let mut item = g.style(g.flex(g.div()), |style| {
        if decoration.activity_user.is_some() {
            style.px::<1>(style.layout.min_size, 0.0);
        } else {
            style.flex_shrink(0.0);
        }
        style.put(style.layout.align_items, 4u8);
        style.px::<2>(style.layout.gap, 2.0);
        if let Some(background) = decoration.background {
            style.px::<1>(style.layout.padding + 8, 4.0);
            style.px::<1>(style.layout.padding + 24, 4.0);
            style.px::<4>(style.layout.corner_radii, 4.0);
            style.background(background);
        }
    });
    match &decoration.icon {
        Some(Icon::Native(path)) => {
            if let Ok(path) = gpui::interned_asset(path) {
                let icon = g.hover_icon(path, decoration.size, decoration.color, decoration.color);
                item = g.child(item, icon);
            }
        }
        Some(Icon::Picture(url)) => {
            let picture = g.raster_image(url, decoration.size, 0.0);
            item = g.child(item, picture);
        }
        Some(Icon::TypingDots) => {
            #[cfg(all(windows, target_arch = "x86_64"))]
            {
                item = super::typing_dots::append(g, item, index, icon_color(decoration.color));
            }
        }
        None => {}
    }
    if !decoration.inline.is_empty() {
        let mut line = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.px::<1>(style.layout.min_size, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
        });
        for (position, part) in decoration.inline.iter().enumerate() {
            let child = if let Some((asset, _)) = part
                .emoji
                .as_deref()
                .and_then(crate::plugin_api::notifications::loaded_image)
            {
                if asset.ends_with(".gif") {
                    let mut hasher = DefaultHasher::new();
                    (row_id, index, position, asset).hash(&mut hasher);
                    g.animated_cover_image(asset, 14.0, 0.0, hasher.finish())
                } else {
                    g.raster_image(asset, 14.0, 0.0)
                }
            } else {
                let weight = if part.bold { 600.0 } else { FONT_WEIGHT };
                g.text(&part.text, FONT_SIZE, weight, decoration.color)
            };
            line = g.child(line, child);
        }
        item = g.child(item, line);
    } else if let Some(text) = &decoration.text {
        let text = g.text_shared(SharedString::owned(text), FONT_SIZE, FONT_WEIGHT, decoration.color);
        let text = if decoration.activity_user.is_some() {
            g.style(text, |style| {
                style.px::<1>(style.layout.min_size, 0.0);
                style.put(style.layout.overflow, [2u8; 2]);
            })
        } else {
            text
        };
        item = g.child(item, text);
    }
    if let Some(user) = decoration.activity_user {
        item = better_activities::dm_icons(g, item, user);
    }
    if let Some(label) = badge_label(decoration)
        && let Some(id) = member_item_id(index)
        && let Some(cover) = g.badge_cover(id, decoration.click.as_deref(), label, clicked)
    {
        item = g.child(item, cover);
    }
    item
}

pub(super) fn channel_rows_ready() -> bool {
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    return gpui::surface_hooks::channel_rows_ready() && super::channel_rows::ready();
    #[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
    cfg!(test)
}

pub(crate) fn dm_dots_ready() -> bool {
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    return DM_TRAMP.load(Ordering::Acquire) != 0 && gpui::is_ready() && super::typing_dots::leaf_ready();
    #[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
    cfg!(test)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn channel_row(name: &str, key: Option<u64>) -> Option<Row> {
    // The channel wrapper and category heading carry the channel snowflake.
    // The outer channel-list-entry identifies a virtual list entry instead.
    let ("ch-wrap" | "cat-row", Some(channel)) = (name, key) else {
        return None;
    };
    crate::plugin_api::extensions::is_snowflake(channel).then_some(Row::Channel { channel })
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn dms_active() -> bool {
    super::DMS.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn channels_active() -> bool {
    super::CHANNELS.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn channel_items(g: &Gpui, channel: u64, decorations: &[Decoration]) -> Div {
    let mut items = g.style(g.flex(g.div()), |style| {
        style.flex_shrink(0.0);
        style.put(style.layout.align_items, 4u8);
        style.px::<2>(style.layout.gap, GAP);
    });
    for (index, decoration) in decorations.iter().enumerate() {
        items = g.child(items, row_item(g, channel, index, decoration));
    }
    items
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn render_channel(g: &Gpui, channel: u64) -> Option<Div> {
    if !channels_active() {
        return None;
    }
    let items = super::for_view(Row::Channel { channel }, Gpui::drawing_view_id());
    (!items.is_empty()).then(|| channel_items(g, channel, &items))
}

/// The caller owns this Div during the verified GPUI layout callback.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) unsafe fn append_channel(div: *mut Div, window: usize, app: usize, name: &str, key: Option<u64>) {
    let Some(row) = channel_row(name, key) else { return };
    if !channels_active() || !gpui::is_ready() || app == 0 || div.is_null() {
        return;
    }
    let decorations = super::for_view(row, Gpui::rendered_view_id(window as *mut c_void));
    if decorations.is_empty() || !Gpui::claim_channel_row(div as usize) {
        return;
    }
    gpui::render_with_app(app as *mut c_void, || {
        let g = Gpui;
        let Row::Channel { channel } = row else { return };
        let items = channel_items(&g, channel, &decorations);
        // The wrapper starts with block display. Flex lets the accessory share
        // its row without changing the host's flex direction or its children.
        // SAFETY: append to the owned wrapper before native child layout.
        unsafe { div.write(g.child(g.flex(div.read()), items)) };
    });
}

extern "C" fn eq_dm_name_post(out: *mut [u64; 4], channel: u64, app: *mut c_void) {
    let decorations = shown(Row::Dm { channel });
    // SAFETY: the builder wrote its element to `out`.
    if decorations.is_empty() || out.is_null() || unsafe { (*out)[0] } == 0 {
        return;
    }
    let g = Gpui;
    gpui::render_with_app(app, || {
        let line = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.px::<2>(style.layout.gap, GAP);
            style.px::<1>(style.layout.min_size, 0.0);
            if let Some(item) = decorations.iter().find(|item| item.color_dm_name) {
                style.put(style.layout.text_color, 1u32);
                style.put(style.layout.text_color + 4, item.color);
            }
        });
        // SAFETY: the line takes over the element, and `out` gets the line instead.
        let mut line = g.push_any(line, unsafe { out.read() });
        for (index, decoration) in decorations.iter().enumerate() {
            if !decoration.below_name {
                line = g.child(line, row_item(&g, channel, index, decoration));
            }
        }
        let has_preview = decorations.iter().any(|item| item.below_name);
        if has_preview {
            let column = g.style(g.flex_col(g.flex(g.div())), |style| {
                style.px::<1>(style.layout.min_size, 0.0);
                style.put(style.layout.overflow, [2u8; 2]);
            });
            line = g.child(column, line);
            for (index, decoration) in decorations.iter().enumerate() {
                if decoration.below_name {
                    line = g.child(line, row_item(&g, channel, index, decoration));
                }
            }
        }
        g.into_any(line, out.cast());
        #[cfg(all(windows, target_arch = "x86_64"))]
        Gpui::set_dm_preview(channel, has_preview);
    });
}

// Seven arguments, the window and the app last. The others are stack words a later build might read.
#[cfg(target_arch = "x86_64")]
type Dm = extern "C-unwind" fn(
    *mut [u64; 4],
    u64,
    usize,
    usize,
    usize,
    usize,
    *mut c_void,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn dm_detour(
    out: *mut [u64; 4],
    channel: u64,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    app: *mut c_void,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
    i: usize,
    j: usize,
    k: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Dm = unsafe { transmute(DM_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, channel, a, b, c, d, app, e, f, g, h, i, j, k);
    eq_dm_name_post(out, channel, app);
    ret
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_dm_name_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_dm_name_entry}",
    ".p2align 2",
    "{eq_dm_name_entry}:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x0",
    "    mov x21, x5",
    crate::utils::arm64::load_trampoline!("{tramp}"),
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {post}",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    tramp = sym DM_TRAMP,
    post = sym eq_dm_name_post,
    eq_dm_name_entry = sym eq_dm_name_entry,
);

fn install_member(image: &Image) -> Result<usize, String> {
    let targets = locate_member(image)?;
    arguments::forwards(image, targets.name, NAME_ARGUMENTS).map_err(|refusal| refusal.describe("name builder"))?;
    let _ = TOOLTIP.set(targets.tooltip);
    if let Some(tag) = role_tag(image, targets.name) {
        let _ = ROLE_TAG.set(tag);
    }
    // SAFETY: the name builder takes what the detour passes on and returns its element in a register.
    let hook = unsafe { Hook::install(targets.name, name_detour as *const () as usize, &NAME_TRAMP) }?;
    std::mem::forget(hook);
    Ok(targets.name)
}

fn install_dm(image: &Image) -> Result<usize, String> {
    let target = locate_dm(image)?;
    // The check cannot follow an array the Linux build indexes on its stack, which the spare words make up for.
    #[cfg(target_arch = "x86_64")]
    if let Err(refusal) = arguments::forwards(image, target, DM_ARGUMENTS)
        && !matches!(
            refusal,
            arguments::Refusal::Fewer { .. } | arguments::Refusal::IndexedStackRead(_)
        )
    {
        return Err(refusal.describe("DM name builder"));
    }
    #[cfg(target_arch = "x86_64")]
    let detour = dm_detour as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let detour = eq_dm_name_entry as *const () as usize;
    // SAFETY: the builder writes an `AnyElement` to its sret, and the detour passes every argument on.
    let hook = unsafe { Hook::install(target, detour, &DM_TRAMP) }?;
    std::mem::forget(hook);
    Ok(target)
}

pub fn install(image: &Image) -> String {
    let describe = |what: &str, installed: Result<usize, String>| match installed {
        Ok(at) => format!("{what} at {:#x}", at - image.base),
        Err(err) => format!("{what} off ({err})"),
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    let extra = format!(
        ", {}, {}, {}, {}, {}, {}",
        describe("voice users", voice::install(image)),
        describe("DM order", super::dm_order::install(image)),
        describe("channel order", super::channel_order::install(image)),
        describe("retained channels", super::channel_rows::install(image)),
        describe("typing dots", super::typing_dots::install(image)),
        describe("mounted unread counts", super::unread_bar::install(image)),
    );
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let extra = "";
    format!(
        "member_list_decorators: {}, {}{extra}",
        describe("member names", install_member(image)),
        describe("DM names", install_dm(image)),
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn only_the_channel_wrapper_and_category_heading_carry_the_accessory_slot() {
        let id = 123456789012345678;
        assert_eq!(
            super::channel_row("ch-wrap", Some(id)),
            Some(super::Row::Channel { channel: id })
        );
        assert_eq!(
            super::channel_row("cat-row", Some(id)),
            Some(super::Row::Channel { channel: id })
        );
        for name in [
            "ch-name",
            "ch-li",
            "ch-outer",
            "channel-list-entry",
            "cat-item",
            "cat",
            "cat-heading",
            "cat-name",
            "dm-wrap",
        ] {
            assert_eq!(super::channel_row(name, Some(id)), None);
        }
        assert_eq!(super::channel_row("ch-wrap", None), None);
        assert_eq!(super::channel_row("ch-wrap", Some(42)), None);
        assert_eq!(super::channel_row("cat-row", Some(42)), None);
    }

    #[test]
    fn channel_wrappers_use_the_same_keyed_div_builder_as_dm_rows() {
        use crate::patches::locate::functions_referencing;

        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let writers = |key: &[u8]| {
            image
                .find(key)
                .into_iter()
                .flat_map(|at| image.lea_refs(at))
                .map(|site| {
                    let (_, end) = image.function_bounds(site).unwrap();
                    image.calls_in(site, end).first().unwrap().1
                })
                .collect::<Vec<_>>()
        };
        let rows = functions_referencing(&image, b"ch-wrap");
        assert_eq!(rows.len(), 1);
        assert!(rows.is_subset(&functions_referencing(&image, b"ch-name")));
        assert_eq!(rows, functions_referencing(&image, b"ch-outer"));
        let dm = writers(b"dm-wrap");
        assert_eq!(dm.len(), 1);
        let channel = writers(b"ch-wrap");
        assert!(!channel.is_empty());
        assert!(channel.iter().all(|&write| write == dm[0]));
    }

    #[test]
    fn category_row_and_interaction_share_one_numeric_key_in_the_gpui_layout() {
        use std::ops::ControlFlow;

        use crate::patches::locate::functions_referencing;
        use crate::utils::flow::{self, Value};
        use crate::utils::ops::{Op, Target};

        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let headings = functions_referencing(&image, b"cat-heading");
        let row = functions_referencing(&image, b"cat-row");
        let renderers: Vec<_> = row.intersection(&headings).copied().collect();
        let [renderer] = renderers[..] else {
            panic!("expected a single keyed GPUI category heading");
        };
        let write = image
            .find(b"ch-wrap")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .find_map(|site| {
                image
                    .calls_in(site, image.function_bounds(site)?.1)
                    .first()
                    .map(|p| p.1)
            })
            .unwrap();
        let (start, end) = image.function_bounds(renderer).unwrap();
        let mut keys = Vec::new();
        let mut actions = Vec::new();
        flow::walk::<()>(&image, start, end, |ins, state| {
            let Op::Call(Target::Direct(writer)) = ins.op else {
                return ControlFlow::Continue(());
            };
            if writer == write
                && let Value::Stack(slot) = state.argument(2)
            {
                let word = |offset| state.pointee(Value::Stack(slot + offset));
                if let (Value::Address(label), Value::Constant(len @ (7 | 8))) = (word(24), word(32))
                    && let Some(label @ (b"cat-item" | b"cat-row")) = image.read(label, len as usize)
                {
                    keys.push((label, writer, word(8)));
                }
            }
            if state.argument(3) == state.argument(4) {
                actions.push(state.argument(3));
            }
            ControlFlow::Continue(())
        });
        let [(b"cat-item", item_writer, item), (b"cat-row", row_writer, key)] = keys[..] else {
            panic!("expected one numeric category item and heading, got {keys:?}");
        };
        assert_eq!(item_writer, row_writer);
        assert!(matches!(key, Value::Loaded { size: 8, .. }));
        assert_eq!(key, item);
        assert!(actions.contains(&key));
    }

    #[test]
    fn list_badges_use_text_for_actions_without_adding_passive_controls() {
        use super::{Decoration, Row, badge_label};

        for row in [Row::Dm { channel: 1 }, Row::Channel { channel: 2 }] {
            let mut item = Decoration::parse(&serde_json::json!({ "text": "Neu" }), row).unwrap();
            assert_eq!(badge_label(&item), None);
            item.click = Some("{}".to_owned());
            assert_eq!(badge_label(&item), Some("Neu"));
            item.tooltip = Some("Neue Nachrichten".to_owned());
            assert_eq!(badge_label(&item), Some("Neue Nachrichten"));
            item.click = None;
            assert_eq!(badge_label(&item), Some("Neue Nachrichten"));
        }
    }

    #[test]
    fn dm_buttons_have_distinct_places_across_decorators() {
        let after_first = super::super::MOST_ITEMS;
        let last = super::super::MOST_NODE_CONTROLS - 1;
        let first = super::member_item_id(0).unwrap();
        let next = super::member_item_id(after_first).unwrap();
        assert_ne!(first, next);
        assert_eq!(super::member_item_id(after_first), Some(next));
        assert!(super::member_item_id(last).is_some());
        assert!(super::member_item_id(last + 1).is_none());
    }

    #[test]
    fn locates_the_name_builders() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let member = super::locate_member(&image).expect(variable);
            if !image.arm64 {
                assert!(super::role_tag(&image, member.name).is_some(), "{variable}");
            }
            let mut pins = Pins::open(&image, "member_list_decorators");
            pins.pin("name", at(member.name));
            pins.pin("tooltip", at(member.tooltip));
            pins.pin("dm_name", at(super::locate_dm(&image).expect(variable)));
        }
    }
}
