//! Live native Message Decorations (`equicord.ui.messageDecorations`) and
//! Message Accessories (`equicord.ui.messageAccessories`) injection hook.
//!
//! Hooks Phoenix's `MessageRow::render` (located by its `message_row.rs`
//! column 32, 19 and 34 panic locations).
//! When visible `message_decoration` and/or `message_accessory` entries exist
//! in `crate::plugin_api::extensions`, wraps the rendered 32-byte `AnyElement` in a full-width
//! `flex_col` with a compact decoration badge bar above and an accessory strip
//! below the message row, both dispatching `equicord:extension-click` on click.

use core::ffi::c_void;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::num::NonZeroU64;
use std::ops::ControlFlow;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};
use serde_json::json;

use crate::components::gpui::{self, Div, Gpui, Places};
use crate::components::plugin_modal::{MUTED, RED, TEXT, node_text_color};
use crate::components::settings::tabs::plugins::MOST_NODE_CONTROLS;
use crate::plugin_api::extensions::ExtensionEntry;
use crate::utils::arguments::Abi;
use crate::utils::arm64::{self, Ins};
use crate::utils::flow;
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};
use crate::utils::image::{Callees, Image, Survivors, choose};
use crate::utils::ops::{Mem, Op, Operand, Reg};
use crate::utils::sys::is_plausible_ptr;

#[path = "message_row_accessories.rs"]
mod native_accessories;

#[path = "message_header.rs"]
mod header;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_mentions.rs"]
mod mentions;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_mention_avatars.rs"]
mod mention_avatars;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_inline_text.rs"]
mod inline_text;

#[path = "message_code_tokens.rs"]
pub(super) mod code_tokens;

#[path = "message_markdown_tables.rs"]
pub(super) mod markdown_tables;

#[path = "message_markdown_syntax.rs"]
pub(super) mod markdown_syntax;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_press.rs"]
pub(crate) mod press;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_selection.rs"]
pub(crate) mod selection;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_spoilers.rs"]
mod spoilers;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use spoilers::pane as spoiler_pane;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_spoiler_shortcuts.rs"]
mod shortcuts;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_timeline_markup.rs"]
mod timeline_markup;

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_link_tooltips.rs"]
mod link_tooltips;

pub(crate) use link_tooltips::decorate_ids as link_preview_tooltip;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use link_tooltips::hover as link_hover;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use link_tooltips::reply as reply_tooltip;

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[path = "message_code_syntax.rs"]
mod code_syntax;

#[cfg(all(windows, target_arch = "x86_64"))]
fn markup_code(image: &Image, entry: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(entry).filter(|&(start, _)| start == entry)?;
    let bytes = image.read(start, end - start)?;
    Some(
        Decoder::with_ip(64, bytes, entry as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn direct_call(ins: &Instruction) -> Option<usize> {
    (ins.code() == iced_x86::Code::Call_rel32_64).then_some(ins.near_branch_target() as usize)
}

pub(crate) fn user_mentions_available(scoped: bool) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return mentions::available() && (!scoped || shortcuts::available() && timeline_markup::available());
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = scoped;
        false
    }
}

pub(crate) fn mention_avatars_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return mention_avatars::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn input_avatars_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return mention_avatars::input::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn role_mention_icons_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return mention_avatars::roles::available() && mention_avatars::available() && timeline_markup::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn refresh_role_mention_icons(guild: u64) {
    use super::extensions;
    if extensions::has_visible_slot(extensions::ROLE_MENTION_ICONS)
        && [
            extensions::selected_channel_id(),
            crate::patches::sidebar_chat::active(),
        ]
        .into_iter()
        .any(|channel| crate::api::state::channel_guild_id(channel) == Some(guild))
    {
        request_redraw();
    }
}

pub(crate) fn spoiler_shortcuts_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return shortcuts::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

#[cfg(not(test))]
pub(crate) fn chat_spoilers_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return spoiler_pane::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn message_link_tooltips_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return link_tooltips::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn inline_text_styles_available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return inline_text::available();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn clear_spoiler_shortcuts() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Ok(mut rows) = RENDERED_ROWS.lock() {
        spoiler_pane::invalidate();
        rows.spoilers = Default::default();
    }
}

pub(crate) fn forget_spoilers(message: u64) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if shortcuts::available()
        && let Ok(mut rows) = RENDERED_ROWS.lock()
    {
        rows.spoilers.forget(message);
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let _ = message;
}

#[cfg(any(
    all(target_arch = "x86_64", any(windows, target_os = "linux")),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) use native_accessories::runtime::append_nickname_icons;
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub(crate) use native_accessories::runtime::profile_tabs_box;
pub(crate) use native_accessories::runtime::typing_bar_box;
pub(crate) use native_accessories::runtime::{append_call_actions, append_friends_toolbar, append_icon, inbox_frame};
#[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
pub(crate) use native_accessories::runtime::{append_file_copy, hosts_views};
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use native_accessories::runtime::{
    append_keyed_view, append_profile_draft, gif_folder_node, prepend_gif_collections,
};

static MESSAGE_ROW_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ROW_THEME_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ROW_THEME_PALETTE_OFF: AtomicUsize = AtomicUsize::new(0x50);
static ROW_THEME_SECONDARY_OFF: AtomicUsize = AtomicUsize::new(0x60);
static ROW_THEME_FLAG1_OFF: AtomicUsize = AtomicUsize::new(0x166);
static ROW_THEME_SIZE: AtomicUsize = AtomicUsize::new(ROW_THEME_RCBOX_SIZE);

const MAX_DECORATIONS: usize = 6;
const MAX_NICKNAME_ICONS: usize = 4;
const MAX_POPOVERS: usize = 6;
const ROW_ID_SLOTS: usize = 1024;
static RENDERED_ROWS: LazyLock<Mutex<RenderedRows>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct RenderedRows {
    by_message: HashMap<u64, (u64, usize)>,
    order: VecDeque<u64>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    spoilers: shortcuts::Cache,
}

impl RenderedRows {
    fn remember(&mut self, channel: u64, message: u64) {
        if channel == 0 || message == 0 || self.by_message.contains_key(&message) {
            return;
        }
        let slot = if self.order.len() == ROW_ID_SLOTS {
            let Some(oldest) = self.order.pop_front() else {
                return;
            };
            #[cfg(all(windows, target_arch = "x86_64"))]
            self.spoilers.forget(oldest);
            let Some((_, slot)) = self.by_message.remove(&oldest) else {
                return;
            };
            slot
        } else {
            self.order.len()
        };
        self.by_message.insert(message, (channel, slot));
        self.order.push_back(message);
    }

    fn slot(&self, channel: u64, message: u64) -> Option<usize> {
        let &(owner, slot) = self.by_message.get(&message)?;
        (owner == channel).then_some(slot)
    }
}

fn rendered_slot(channel: u64, message: u64) -> Option<usize> {
    RENDERED_ROWS.lock().ok()?.slot(channel, message)
}

pub(crate) fn was_rendered(channel_id: u64, message_id: u64) -> bool {
    rendered_slot(channel_id, message_id).is_some()
}

fn reaction_identity(pill: &str) -> Option<(u64, &str, bool)> {
    let (message, rest) = pill.split_once('-')?;
    let (emoji, kind) = rest.rsplit_once([':', '-'])?;
    let burst = match kind {
        "n" | "N" | "normal" => false,
        "b" | "B" | "burst" => true,
        _ => return None,
    };
    Some((message.parse().ok()?, emoji, burst))
}

/// The caller owns the live native reaction Div during its layout callback.
pub(crate) unsafe fn append_reactors(div: *mut Div, window: usize, app: usize, pill: &str) {
    let Some((message, emoji, burst)) = reaction_identity(pill) else {
        return;
    };
    let Some(channel) = rendered_channel(message) else {
        return;
    };
    // The animated reaction bar owns a separate view from MessageRow.
    // Remember it even while the plugin is waiting on the reactors request.
    remember_row_view(Gpui::rendered_view_id(window as *mut c_void));
    let Some(entry) = super::message_accessories::reaction_stack(channel, message, emoji, burst) else {
        return;
    };
    gpui::render_with_app(app as *mut _, || {
        let g = Gpui;
        // Each native pill scopes its own child IDs.
        static IDS: Places<6> = Places::new();
        let control = std::cell::Cell::new(0usize);
        let next = || {
            let i = control.replace(control.get() + 1);
            IDS.get(i, || format!("reactor-{i}"))
        };
        let stack = crate::components::settings::tabs::plugins::render_message_accessory_node(
            &g, &entry, channel, message, &next,
        );
        let padded = g.style(g.div(), |style| style.px::<1>(style.layout.padding + 24, 8.0));
        let padded = g.child(padded, g.block_mouse(stack));
        // SAFETY: the layout callback owns this Div until the original runs.
        unsafe { div.write(g.child(div.read(), padded)) };
    });
}

pub(crate) fn rendered_channel(message_id: u64) -> Option<u64> {
    RENDERED_ROWS.lock().ok()?.by_message.get(&message_id).map(|row| row.0)
}

pub(crate) fn remember_rendered(channel_id: u64, message_id: u64) {
    RENDERED_ROWS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remember(channel_id, message_id);
}

pub(super) fn clear_rendered_rows() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    press::invalidate();
    *RENDERED_ROWS.lock().unwrap_or_else(|error| error.into_inner()) = RenderedRows::default();
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::surface_hooks::clear_reply_hover();
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::surface_hooks::clear_forward_hover();
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::surface_hooks::clear_link_hover();
    HOVERED_ROW_MSG_ID.store(0, Ordering::Release);
    POPOVER_HOVERED.store(0, Ordering::Release);
    POPOVER_SCROLLED_FOR.store(0, Ordering::Relaxed);
    *POPOVER_TOOLTIPS.lock().unwrap_or_else(|error| error.into_inner()) = Default::default();
    *ROW_VIEWS.lock().unwrap_or_else(|error| error.into_inner()) = RowViews::default();
}

static REDRAW_QUEUED: AtomicBool = AtomicBool::new(false);
static ROW_VIEWS: LazyLock<Mutex<RowViews>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct RowViews {
    current: BTreeSet<u64>,
    previous: BTreeSet<u64>,
}

impl RowViews {
    fn remember(&mut self, view: u64) {
        // Keep recent views even if no provider requests a redraw for a
        // long scroll. Rolling over must not evict all visible rows at once.
        if self.current.len() == ROW_ID_SLOTS {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(view);
    }
}

fn remember_row_view(view: u64) {
    if view != 0 {
        ROW_VIEWS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remember(view);
    }
}

pub(crate) fn request_redraw() {
    if !REDRAW_QUEUED.swap(true, Ordering::AcqRel)
        && crate::plugin_api::notifications::on_app(redraw_accessories).is_err()
    {
        REDRAW_QUEUED.store(false, Ordering::Release);
    }
}

fn redraw_accessories(app: *mut c_void) {
    REDRAW_QUEUED.store(false, Ordering::Release);
    Gpui::notify_current_view(app);
    let views = std::mem::take(&mut *ROW_VIEWS.lock().unwrap_or_else(|error| error.into_inner()));
    for &view in views.current.union(&views.previous) {
        Gpui::notify_view(app, view);
    }
    #[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
    if gpui::workspace_id() == 0 {
        // Channel navigation can supply the Workspace before settings has
        // captured it, and when the settings sidebar is unavailable.
        Gpui::notify_view(app, crate::patches::open_channel::workspace_accessory_id());
    }
}

fn accessory_index(len: usize, position: Option<f64>) -> usize {
    let Some(position) = position else { return len };
    let index = if position < 0.0 {
        len as f64 + position
    } else {
        position
    } as isize;
    if index < 0 {
        len.saturating_sub(index.unsigned_abs())
    } else {
        (index as usize).min(len)
    }
}
/// Every row kind, in the order their buttons take places in a row.
const ROW_KINDS: [RowKind; 4] = [
    RowKind::Decoration,
    RowKind::NicknameIcon,
    RowKind::Accessory,
    RowKind::Popover,
];
const ROW_SLOTS: [&str; ROW_KINDS.len()] = {
    let mut slots = [""; ROW_KINDS.len()];
    let mut at = 0;
    while at < ROW_KINDS.len() {
        slots[at] = ROW_KINDS[at].slot();
        at += 1;
    }
    slots
};
const MOST_ROW_BUTTONS: usize = buttons_before(ROW_KINDS.len());

/// How many buttons the first `count` kinds of `ROW_KINDS` take in a row.
const fn buttons_before(count: usize) -> usize {
    let mut buttons = 0;
    let mut at = 0;
    while at < count {
        buttons += ROW_KINDS[at].most();
        at += 1;
    }
    buttons
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Decoration,
    NicknameIcon,
    Accessory,
    Popover,
}

impl RowKind {
    const fn slot(self) -> &'static str {
        match self {
            RowKind::Decoration => "message_decoration",
            RowKind::NicknameIcon => "nickname_icon",
            RowKind::Accessory => "message_accessory",
            RowKind::Popover => "message_popover",
        }
    }

    const fn most(self) -> usize {
        match self {
            RowKind::Decoration => MAX_DECORATIONS,
            RowKind::NicknameIcon => MAX_NICKNAME_ICONS,
            RowKind::Accessory => 0,
            RowKind::Popover => MAX_POPOVERS,
        }
    }

    const fn first_button(self) -> usize {
        buttons_before(self as usize)
    }
}

static HOVERED_ROW_MSG_ID: AtomicU64 = AtomicU64::new(0);

/// Returns the snowflake of the `MessageRow` currently under the pointer, or `0` when none.
pub fn hovered_message_id() -> u64 {
    HOVERED_ROW_MSG_ID.load(Ordering::Acquire)
}

fn on_row_hover_change(msg_id: u64, entered: bool, app: *mut c_void) {
    if entered && let Some(ch_id) = rendered_channel(msg_id) {
        super::message_accessories::invalidate_slot(super::message_accessories::POPOVER, ch_id, msg_id);
    }
    Gpui::notify_current_view(app);
}

static ROW_MSG_ARC_OFFSET: AtomicUsize = AtomicUsize::new(0);
static MSG_ID_OFFSET: AtomicUsize = AtomicUsize::new(0);
static MSG_CONTENT_OFFSET: AtomicUsize = AtomicUsize::new(0);

pub fn locate_message_row_render(image: &Image) -> Result<usize, String> {
    let (nineteen, thirty_four) = (
        image.functions_at_column(b"message_row.rs", 19),
        image.functions_at_column(b"message_row.rs", 34),
    );
    choose(
        image.functions_at_column(b"message_row.rs", 32),
        Survivors::One,
        |function| {
            if !nineteen.contains(&function) || !thirty_four.contains(&function) {
                return Err(format!("{:#x} lacks the column 19 and 34 locations", function.0));
            }
            Ok(function.0)
        },
    )
    .named("MessageRow::render")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowFields {
    pub message: usize,
    pub id: usize,
}

fn locate_row_content_offset(image: &Image, render: usize, row: RowFields) -> Result<usize, String> {
    const ARC_HEADER: usize = 2 * size_of::<usize>();
    if !matches!(crate::utils::arguments::abi(image), Ok(Abi::Win64)) {
        return super::message_content_layout::unix_content(image, render, row.id);
    }
    let (id, content) = super::message_content_layout::fields(image)?;
    if row.id != id + ARC_HEADER {
        return Err("message content locator refers to a different record layout".to_owned());
    }
    Ok(content + ARC_HEADER)
}

// The render compares the message id with the channel id that follows it (a thread starter).
pub fn locate_row_fields(image: &Image, row_render: usize) -> Result<RowFields, String> {
    let (from, to) = image
        .function_bounds(row_render)
        .ok_or("MessageRow::render bounds missing")?;
    let mut steps = Vec::new();
    flow::walk::<()>(image, from, to, |insn, state| {
        let load = match insn.op {
            Op::Load {
                dst,
                pair,
                mem: mem @ Mem { base: Some(base), .. },
                size: 8,
            } if dst.0 < Reg::SP.0 && base != Reg::SP && !matches!(state.value(base), flow::Value::Stack(_)) => {
                Some((dst, base, mem.accessed(), pair.is_some()))
            }
            _ => None,
        };
        let compare = match insn.op {
            Op::Compare {
                lhs: Operand::Reg(lhs),
                rhs:
                    Operand::Mem(Mem {
                        base: Some(base),
                        offset,
                        ..
                    }),
            } => Some((lhs, base, offset)),
            _ => None,
        };
        steps.push((load, compare));
        ControlFlow::Continue(())
    });
    let mut found = BTreeSet::new();
    for (i, &(load, _)) in steps.iter().enumerate() {
        let Some((arc, _, message, false)) = load else {
            continue;
        };
        if !(0x400..0x1000).contains(&message) {
            continue;
        }
        for &(next, _) in steps.iter().skip(i + 1).take(4) {
            let Some((id_reg, base, id, pair)) = next else {
                continue;
            };
            if base != arc || !(0x100..0x400).contains(&id) {
                continue;
            }
            let compares = steps
                .iter()
                .skip(i + 1)
                .take(6)
                .any(|&(_, compare)| compare == Some((id_reg, arc, id + 8)));
            if pair || compares {
                found.insert((message as usize, id as usize));
            }
        }
    }
    if found.len() > 1 {
        found.retain(|&(message, id)| locate_row_content_offset(image, row_render, RowFields { message, id }).is_ok());
    }
    match found.into_iter().collect::<Vec<_>>()[..] {
        [(message, id)] => Ok(RowFields { message, id }),
        ref all => Err(format!(
            "message fields in MessageRow::render not unique ({} matches)",
            all.len()
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageRowThemeTarget {
    pub addr: usize,
    pub palette_off: usize,
    pub secondary_off: usize,
    pub flag1_off: usize,
    pub rcbox_size: usize,
}

/// Locate Phoenix's `MessageRowTheme::with_flags(&Rc<MessageRowTheme>, flag1, flag2) -> Rc<MessageRowTheme>`
/// among the direct callees of `MessageRow::render` using pure structural decode (zero hex
/// patterns): the unique callee whose prologue compares two consecutive byte flags (`f` and `f+1`)
/// and clones a `Cow<Palette>` + `Option<Cow<Palette>>` pair (`pal_off` and `pal_off + 0x10`) via
/// the same clone helper.
pub fn locate_message_row_theme_resolve(image: &Image, row_render: usize) -> Result<MessageRowThemeTarget, String> {
    let Some((from, to)) = image.function_bounds(row_render) else {
        return Err("MessageRow::render bounds missing".to_owned());
    };
    if !image.arm64 {
        let first = match crate::utils::arguments::abi(image) {
            Ok(Abi::SysV) => Register::RDI,
            Ok(Abi::Win64 | Abi::Arm64) | Err(_) => Register::RCX,
        };
        let decode = |start: usize, len: usize| -> Vec<Instruction> {
            image
                .read(start, len)
                .map(|code| {
                    Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut callees: Vec<usize> = image
            .branches(from, to, Callees::CODE_CALLS)
            .into_iter()
            .map(|(_, target)| target)
            .collect();
        callees.sort_unstable();
        callees.dedup();
        let mut matches = Vec::new();
        for callee in callees {
            let Some((cf, ct)) = image.function_bounds(callee) else {
                continue;
            };
            if cf != callee || ct - cf < 0x100 || ct - cf > 0x1000 {
                continue;
            }
            let insns: Vec<Instruction> = decode(cf, (ct - cf).min(0x200)).into_iter().take(64).collect();
            let Some(rc) = insns.iter().find_map(|ins| {
                (ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Register
                    && ins.op1_kind() == OpKind::Memory
                    && ins.memory_base() == first
                    && ins.memory_index() == Register::None
                    && ins.memory_displacement64() == 0
                    && ins.memory_size() == MemorySize::UInt64)
                    .then(|| ins.op0_register())
            }) else {
                continue;
            };
            let at_rc = |ins: &Instruction| {
                ins.op_kinds().any(|kind| kind == OpKind::Memory)
                    && ins.memory_base() == rc
                    && ins.memory_index() == Register::None
            };
            let flags: Vec<usize> = insns
                .iter()
                .filter(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp
                        && ins.op_kinds().any(|kind| kind == OpKind::Register)
                        && ins.memory_size() == MemorySize::UInt8
                        && at_rc(ins)
                })
                .map(|ins| ins.memory_displacement64() as usize)
                .filter(|offset| (0x100..0x400).contains(offset))
                .collect();
            let Some(&flag1_off) = flags.iter().find(|&&offset| flags.contains(&(offset + 1))) else {
                continue;
            };
            let clones: Vec<(usize, usize)> = insns
                .windows(2)
                .filter_map(|pair| {
                    (pair[0].mnemonic() == Mnemonic::Lea && pair[0].op0_register() == first && at_rc(&pair[0]))
                        .then(|| {
                            Some((
                                pair[0].memory_displacement64() as usize,
                                gpui::call_target(image, &pair[1])?,
                            ))
                        })
                        .flatten()
                })
                .collect();
            let loads: Vec<usize> = insns
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Mov && ins.memory_size() == MemorySize::UInt64 && at_rc(ins))
                .map(|ins| ins.memory_displacement64() as usize)
                .collect();
            // Canary inlines both clones: the second one's tag is loaded and compared with -1, its None.
            let inlined = || {
                insns.windows(2).find_map(|pair| {
                    let offset = (pair[0].memory_displacement64() as usize).checked_sub(0x10)?;
                    (pair[0].mnemonic() == Mnemonic::Mov
                        && pair[0].op0_kind() == OpKind::Register
                        && at_rc(&pair[0])
                        && pair[1].mnemonic() == Mnemonic::Cmp
                        && pair[1].op0_register() == pair[0].op0_register()
                        && pair[1].try_immediate(1).is_ok_and(|imm| imm == u64::MAX)
                        && loads.contains(&offset)
                        && loads.contains(&(offset + 8)))
                    .then_some(offset)
                })
            };
            let found = clones
                .iter()
                .find(|&&(offset, clone)| (0x10..=0x120).contains(&offset) && clones.contains(&(offset + 0x10, clone)))
                .map(|&(offset, _)| offset)
                .or_else(inlined);
            if let Some(palette_off) = found {
                matches.push(MessageRowThemeTarget {
                    addr: callee,
                    palette_off,
                    secondary_off: palette_off + 0x10,
                    flag1_off,
                    rcbox_size: ROW_THEME_RCBOX_SIZE,
                });
            }
        }
        return match matches[..] {
            [only] => Ok(only),
            _ => Err(format!(
                "MessageRowTheme::with_flags not unique ({} matches)",
                matches.len()
            )),
        };
    }
    let mut callees: Vec<usize> = image.calls_in(from, to).into_iter().map(|(_, t)| t).collect();
    callees.sort_unstable();
    callees.dedup();

    let decode_at = |at: usize, count: usize| -> Option<Vec<Ins>> {
        Some(
            image
                .read(at, count * 4)?
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(i, c)| arm64::decode(u32::from_le_bytes(*c), at + i * 4))
                .collect(),
        )
    };
    let mut matches = Vec::new();
    for callee in callees {
        let Some((cf, ct)) = image.function_bounds(callee) else {
            continue;
        };
        if cf != callee || ct <= cf || ct - cf < 0x100 || ct - cf > 0x1000 {
            continue;
        }
        let scan_len = (ct - cf).min(48 * 4);
        let Some(bytes) = image.read(cf, scan_len) else {
            continue;
        };
        let insns: Vec<Ins> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, c)| arm64::decode(u32::from_le_bytes(*c), cf + i * 4))
            .collect();

        // 1. Find two consecutive 1-byte loads `[base, #f]` and `[base, #(f+1)]` (`f >= 0x100`)
        //    in the first 24 instructions (the fast-path flag comparison).
        let mut byte_loads: Vec<(u8, usize)> = Vec::new();
        for ins in insns.iter().take(24) {
            if let Ins::Load {
                rn,
                offset,
                size: 1,
                simd: false,
                ..
            } = *ins
                && (0x100..0x400).contains(&offset)
            {
                byte_loads.push((rn, offset as usize));
            }
        }
        let flag_pair = byte_loads.iter().find_map(|&(rn, off)| {
            byte_loads
                .iter()
                .any(|&(rn2, off2)| rn2 == rn && off2 == off + 1)
                .then_some((rn, off))
        });
        let Some((base_reg, flag1_off)) = flag_pair else {
            continue;
        };

        // 2. Find `add x0, base_reg, #pal_off` followed by `bl clone_fn`, and a second `bl clone_fn`
        //    after loading `[reg, #(pal_off + 0x10)]` (the `Option<Cow<Palette>>` secondary field).
        let mut found_pal = None;
        for (idx, ins) in insns.iter().enumerate() {
            let Ins::Add { rd: 0, rn, imm, .. } = *ins else {
                continue;
            };
            if rn != base_reg || !(0x10..=0x120).contains(&imm) {
                continue;
            }
            let Some(&Ins::Bl(clone_fn)) = insns.get(idx + 1) else {
                continue;
            };
            let sec_off = imm + 0x10;
            let tail = &insns[idx + 2..];
            let loads_sec = tail.iter().any(|&i| {
                matches!(
                    i,
                    Ins::Load {
                        offset,
                        size: 8,
                        simd: false,
                        ..
                    } if offset == sec_off
                )
            });
            let clones_twice = tail.contains(&Ins::Bl(clone_fn));
            let clones_both_inside = decode_at(clone_fn, 16).is_some_and(|inner| {
                inner.iter().any(|&i| {
                    matches!(
                        i,
                        Ins::Load {
                            rn: 0,
                            offset: 0x10,
                            size: 8,
                            simd: false,
                            ..
                        }
                    )
                }) && inner
                    .iter()
                    .enumerate()
                    .any(|(n, &i)| matches!(i, Ins::Bl(_)) && inner[n + 1..].contains(&i))
            });
            if (loads_sec && clones_twice) || clones_both_inside {
                found_pal = Some((imm as usize, sec_off as usize));
                break;
            }
        }
        // Newer ARM64 builds inline `Cow<Palette>::clone` (`ldp tag, ptr, [base, #pal_off]; cbz tag`)
        // followed by `Option<Cow<Palette>>::clone` (`ldr tag2, [base, #(pal_off + 0x10)]; cmn tag2, #1`).
        if found_pal.is_none() {
            for (idx, ins) in insns.iter().enumerate() {
                let (tag_reg, pal_off) = match *ins {
                    Ins::LoadPair {
                        rt,
                        rn,
                        offset,
                        size: 8,
                        simd: false,
                        ..
                    } if rn == base_reg && (0x10..=0x120).contains(&offset) => (rt, offset),
                    Ins::Load {
                        rt,
                        rn,
                        offset,
                        size: 8,
                        simd: false,
                        ..
                    } if rn == base_reg && (0x10..=0x120).contains(&offset) => (rt, offset),
                    _ => continue,
                };
                let tail = &insns[idx + 1..];
                let checks_static = tail.iter().take(4).any(|&i| {
                    matches!(
                        i,
                        Ins::Cbz {
                            rt,
                            nonzero: false,
                            ..
                        } if rt == tag_reg
                    )
                });
                if !checks_static {
                    continue;
                }
                let sec_off = pal_off + 0x10;
                let checks_none_sec = tail.iter().enumerate().any(|(j, &i)| {
                    let sec_tag = match i {
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 8,
                            simd: false,
                            ..
                        }
                        | Ins::LoadPair {
                            rt,
                            rn,
                            offset,
                            size: 8,
                            simd: false,
                            ..
                        } if rn == base_reg && offset == sec_off => rt,
                        _ => return false,
                    };
                    tail[j + 1..].iter().take(3).any(|&k| {
                        matches!(
                            k,
                            Ins::Add {
                                rd: 31,
                                rn,
                                imm: 1,
                                flags: true,
                            } if rn == sec_tag
                        )
                    })
                });
                if checks_none_sec {
                    found_pal = Some((pal_off as usize, sec_off as usize));
                    break;
                }
            }
        }
        let Some((palette_off, secondary_off)) = found_pal else {
            continue;
        };
        let mut rcbox_sizes: Vec<usize> = image
            .calls_in(cf, ct)
            .into_iter()
            .filter_map(|(_, rc_new)| {
                let body = decode_at(rc_new, 32)?;
                let imms: Vec<u64> = body
                    .iter()
                    .filter_map(|&i| match i {
                        Ins::Bl(snippet) => decode_at(snippet, 6),
                        _ => None,
                    })
                    .flatten()
                    .chain(body.iter().copied())
                    .filter_map(|i| match i {
                        Ins::Mov { imm, .. } => Some(imm),
                        _ => None,
                    })
                    .collect();
                imms.iter()
                    .find(|&&size| size > flag1_off as u64 && size < 0x400 && imms.contains(&(size + 0x10)))
                    .map(|&size| size as usize + 0x10)
            })
            .collect();
        rcbox_sizes.sort_unstable();
        rcbox_sizes.dedup();
        if let [rcbox_size] = rcbox_sizes[..] {
            matches.push(MessageRowThemeTarget {
                addr: callee,
                palette_off,
                secondary_off,
                flag1_off,
                rcbox_size,
            });
        }
    }
    match matches[..] {
        [only] => Ok(only),
        _ => Err(format!(
            "MessageRowTheme::with_flags not unique ({} matches)",
            matches.len()
        )),
    }
}

const ROW_THEME_RCBOX_SIZE: usize = 0x170;

fn hash_row_theme_non_palette(orig_rc: *const u8, pal_off: usize, sec_off: usize, flag1_off: usize) -> u64 {
    let mut h = FNV1A_64_OFFSET;
    let mut feed = |start: usize, end: usize| {
        if end <= start {
            return;
        }
        // SAFETY: `orig_rc` is a live `RcBox<MessageRowTheme>` of size `ROW_THEME_SIZE`.
        let slice = unsafe { core::slice::from_raw_parts(orig_rc.add(start), end - start) };
        h = fnv1a_64(h, slice);
    };
    feed(0x10, pal_off);
    feed(sec_off + 0x10, flag1_off);
    feed(flag1_off + 2, ROW_THEME_SIZE.load(Ordering::Relaxed));
    h
}

extern "C-unwind" fn eq_message_row_theme_detour(theme_rc_ptr: *const *mut u8, flag1: u8, flag2: u8) -> *mut u8 {
    let tramp = ROW_THEME_TRAMP.load(Ordering::Acquire);
    // SAFETY: the detour is installed only after ROW_THEME_TRAMP holds the trampoline for this signature.
    let orig: extern "C-unwind" fn(*const *mut u8, u8, u8) -> *mut u8 = unsafe { core::mem::transmute(tramp) };
    if !DELETED_TEXT_OVERRIDE.get() || theme_rc_ptr.is_null() {
        return orig(theme_rc_ptr, flag1, flag2);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `theme_rc_ptr` is Phoenix's `&Rc<MessageRowTheme>`.
        let orig_rc = unsafe { *theme_rc_ptr };
        if !is_plausible_ptr(orig_rc as usize) {
            return orig(theme_rc_ptr, flag1, flag2);
        }
        let pal_off = ROW_THEME_PALETTE_OFF.load(Ordering::Relaxed);
        let sec_off = ROW_THEME_SECONDARY_OFF.load(Ordering::Relaxed);
        let flag1_off = ROW_THEME_FLAG1_OFF.load(Ordering::Relaxed);
        // SAFETY: orig_rc is the live theme Rc and pal_off was located inside it for this build.
        let pal_tag = unsafe { orig_rc.add(pal_off).cast::<u64>().read_unaligned() };
        let pal_raw = unsafe { orig_rc.add(pal_off + 8).cast::<usize>().read_unaligned() };
        let src_palette_addr = match pal_tag {
            0 => pal_raw,
            1 => pal_raw.wrapping_add(0x10 + crate::components::theme_engine::palette_offset()),
            2 => pal_raw.wrapping_add(0x10),
            _ => return orig(theme_rc_ptr, flag1, flag2),
        };
        if !is_plausible_ptr(src_palette_addr) {
            return orig(theme_rc_ptr, flag1, flag2);
        }
        let is_light = crate::api::styles::host_light_mode();
        let red_palette = crate::components::theme_engine::deleted_text_palette(
            src_palette_addr as *const crate::components::theme_engine::Palette,
            is_light,
        );
        if red_palette.is_null() {
            return orig(theme_rc_ptr, flag1, flag2);
        }
        let meta_hash = hash_row_theme_non_palette(orig_rc, pal_off, sec_off, flag1_off);
        let key = (red_palette as usize, flag1, flag2, meta_hash);

        type RowThemes = HashMap<(usize, u8, u8, u64), usize>;
        static CACHE: Mutex<Option<RowThemes>> = Mutex::new(None);
        {
            let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(&cached_addr) = guard.as_ref().and_then(|m| m.get(&key)) {
                let red_rc = cached_addr as *mut u8;
                // SAFETY: `red_rc` is a cached immortal `RcBox<MessageRowTheme>` created by Phoenix's own clone path.
                unsafe {
                    let strong = red_rc.cast::<usize>();
                    if strong.read() < (1usize << 30) {
                        strong.write(1usize << 40);
                    }
                }
                return red_rc;
            }
            // Each cached theme is immortal. At the cap the row keeps its own theme, so the
            // total stays bounded instead of leaking a fresh batch after every clear.
            if guard.as_ref().is_some_and(|m| m.len() >= ROW_THEME_CACHE_CAP) {
                return orig(theme_rc_ptr, flag1, flag2);
            }
        }

        // Force Phoenix's slow-clone path (`flag1 ^ 1`) so Phoenix allocates and clones every field
        // of `RcBox<MessageRowTheme>` using its own allocator, then restore `flag1` and swap the
        // palette pointer to our leaked `&'static Palette` (`tag = 0`).
        let red_rc = orig(theme_rc_ptr, flag1 ^ 1, flag2);
        if !is_plausible_ptr(red_rc as usize) || red_rc == orig_rc {
            return orig(theme_rc_ptr, flag1, flag2);
        }
        // SAFETY: `red_rc` is a freshly allocated unique `RcBox<MessageRowTheme>` (`strong == 1`).
        unsafe {
            red_rc.add(flag1_off).write(flag1);
            red_rc.add(pal_off).cast::<u64>().write_unaligned(0u64);
            red_rc
                .add(pal_off + 8)
                .cast::<usize>()
                .write_unaligned(red_palette as usize);
            red_rc.add(sec_off).cast::<usize>().write_unaligned(usize::MAX);
            red_rc.add(sec_off + 8).cast::<usize>().write_unaligned(0usize);
            red_rc.cast::<usize>().write(1usize << 40);
        }
        let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        map.insert(key, red_rc as usize);
        red_rc
    }))
    .unwrap_or_else(|_| orig(theme_rc_ptr, flag1, flag2))
}

const ROW_THEME_CACHE_CAP: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowIds {
    message: u64,
    channel: u64,
    author: u64,
}

fn slot_arg(kind: RowKind, entry: &ExtensionEntry, row: RowIds) -> String {
    format!(
        "{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}",
        kind.slot(),
        entry.owner,
        entry.id,
        row.message,
        row.channel,
        row.author
    )
}

fn slot_payload(arg: &str) -> Option<serde_json::Value> {
    let mut parts = arg.split('\x1f');
    let (slot, owner, id) = (parts.next()?, parts.next()?, parts.next()?);
    let mut row_id = || parts.next()?.parse::<u64>().ok();
    let row = RowIds {
        message: row_id()?,
        channel: row_id()?,
        author: row_id()?,
    };
    let target = parts.next().unwrap_or("");
    if row.message == 0 || row.channel == 0 {
        return None;
    }
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
        "messageId": row.message.to_string(),
        "channelId": row.channel.to_string(),
    });
    if !target.is_empty() {
        payload["target"] = json!(target);
    }
    if let Some(guild) = crate::api::state::channel_guild_id(row.channel) {
        payload["guildId"] = json!(guild.to_string());
    }
    if row.author != 0 {
        payload["userId"] = json!(row.author.to_string());
    }
    Some(payload)
}

fn dispatch_message_slot_event(event: &str, arg: &str) {
    if let Some(mut payload) = slot_payload(arg) {
        crate::plugin_api::extensions::add_click_modifiers(&mut payload);
        crate::bridge::dispatch_event(event, payload);
    }
}

fn on_message_slot_click(arg: &str) {
    dispatch_message_slot_event("equicord:extension-click", arg);
}

fn on_message_slot_left_click(arg: &str, _app: *mut c_void) {
    dispatch_message_slot_event("equicord:extension-click", arg);
}

fn on_message_slot_right_click(arg: &str, _app: *mut c_void) {
    dispatch_message_slot_event("equicord:extension-context", arg);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MessageId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChannelId(NonZeroU64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowClick {
    message: MessageId,
    channel: Option<ChannelId>,
}

impl RowClick {
    fn of_row(message: MessageId, channel: u64) -> RowClick {
        RowClick {
            message,
            channel: NonZeroU64::new(channel).map(ChannelId),
        }
    }

    fn words(self) -> [u64; 2] {
        [self.message.0, self.channel.map_or(0, |channel| channel.0.get())]
    }

    fn from_words([message, channel]: [u64; 2]) -> RowClick {
        RowClick::of_row(MessageId(message), channel)
    }
}

fn attach_row_click(g: &Gpui, div: gpui::Div, click: RowClick, handler: fn([u64; 2], *mut c_void)) -> gpui::Div {
    g.attach_message_click(div, click.words(), Some(handler), 0)
}

pub(crate) fn on_message_click(words: [u64; 2], held_ms: Option<u64>) -> u8 {
    if !crate::api::gateway::observes_message_clicks() {
        return 0;
    }
    let account = crate::api::state::account_generation();
    let ([x, y], detail, modifiers) = gpui::LAST_PRESS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .unwrap_or_default();
    let mut data = json!({
        "messageId": words[0].to_string(),
        "channelId": words[1].to_string(),
        "event": {
            "type": "click",
            "clientX": x,
            "clientY": y,
            "button": 0,
            "detail": detail,
            "ctrlKey": modifiers & 1 != 0,
            "altKey": modifiers & 2 != 0,
            "shiftKey": modifiers & 4 != 0,
            "metaKey": modifiers & 8 != 0,
        },
    });
    if let Some(ms) = held_ms {
        data["event"]["heldMs"] = json!(ms);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(text) = selection::take(account) {
        data["event"]["selectedText"] = json!(text);
    }
    match crate::bridge::message_click(account, data.to_string()) {
        Some(crate::api::gateway::Verdict::Replace(data)) => serde_json::from_str::<serde_json::Value>(&data)
            .ok()
            .and_then(|data| data["flags"].as_u64())
            .unwrap_or(0) as u8,
        Some(crate::api::gateway::Verdict::Drop) => 3,
        _ => 0,
    }
}

/// A compact toggle row for a deleted or blocked message. The author leads it when the row
/// starts a group, because the hidden original carried the header.
/// What a collapsed bar shows before its chevron.
#[derive(Clone, Copy)]
enum BarLead<'a> {
    Plain,
    Author(&'a str),
    /// A header with avatar, name and time is drawn above the bar.
    Headed,
}

// English is only the fallback. Plugins send the words in the selected Discord language.
const BLOCKED_MESSAGE: &str = "1 blocked message";
const SHOW_MESSAGE: &str = "Show message";
const DELETED_MESSAGE: &str = "Deleted message";
const CLICK_TO_REVEAL: &str = "Click to reveal message";
const HOVER_TO_REVEAL: &str = "Hover to reveal message";
const MEDIA_HIDDEN: &str = "Media Hidden";
const MEDIA_HIDDEN_BODY: &str = "Attachments and embeds hidden locally by HideMedia.";

fn deleted_label(ov: &crate::api::state::MessageRowOverride) -> &str {
    ov.collapsed_label.as_deref().unwrap_or(DELETED_MESSAGE)
}

/// The bar text and the trailing hint of a collapsed keyword match.
fn keyword_texts(ov: &crate::api::state::MessageRowOverride) -> (String, String) {
    (
        ov.keyword_label.as_deref().unwrap_or(BLOCKED_MESSAGE).to_owned(),
        format!("\u{2014} {}", ov.keyword_action.as_deref().unwrap_or(SHOW_MESSAGE)),
    )
}

/// Heading and body of the hidden-media card. The body may be the row's own replacement text.
fn media_texts(ov: &crate::api::state::MessageRowOverride) -> (String, String) {
    let body = ov
        .content
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(ov.media_body.as_deref())
        .unwrap_or(MEDIA_HIDDEN_BODY);
    (
        ov.media_title.as_deref().unwrap_or(MEDIA_HIDDEN).to_owned(),
        body.to_owned(),
    )
}

fn reveal_text(label: Option<String>, click: bool) -> String {
    label
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| (if click { CLICK_TO_REVEAL } else { HOVER_TO_REVEAL }).to_owned())
}

/// Reveals a content-warning row from its invisible cover button.
fn on_warning_reveal(arg: &str) {
    let Some((channel, message)) = arg.split_once(':') else {
        return;
    };
    let (Ok(channel), Ok(message)) = (channel.parse(), message.parse()) else {
        return;
    };
    super::message_accessories::reveal_row([channel, message]);
    request_redraw();
}

/// The cover button's label is both its tooltip and its accessible name. The
/// plugin sends the localized words, English is only the fallback.
fn bar_tooltip(ov: &crate::api::state::MessageRowOverride, icon: &str) -> String {
    if !icon.ends_with("ChevronSmallUp.svg")
        && ov.keyword_collapsed
        && let Some(action) = ov.keyword_action.as_deref()
    {
        return action.to_owned();
    }
    let (label, fallback) = if icon.ends_with("ChevronSmallUp.svg") {
        (ov.collapsed_hide_label.as_deref(), "Collapse")
    } else {
        (ov.collapsed_show_label.as_deref(), "Show")
    };
    label.unwrap_or(fallback).to_owned()
}

fn collapse_bar(
    g: &Gpui,
    ov: &crate::api::state::MessageRowOverride,
    click: RowClick,
    keyword: bool,
    icon: &'static str,
    label: &str,
    lead: BarLead,
) -> gpui::Div {
    let mut bar = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.px::<1>(
            style.layout.padding + 24,
            if matches!(lead, BarLead::Headed) {
                0.0
            } else if ov.compact_history {
                16.0
            } else {
                72.0
            },
        );
        style.px::<1>(style.layout.padding, 4.0);
        style.px::<1>(style.layout.padding + 16, 4.0);
        style.px::<2>(style.layout.gap, 8.0);
        style.put(style.layout.align_items, 4u8);
    });
    if let Some(hover) = g.theme_color("interactive-background-hover") {
        bar = g.hover_background(bar, hover);
    }
    let muted = node_text_color(g, Some("theme:text-muted"), MUTED);
    if let BarLead::Author(author) = lead {
        let text = node_text_color(g, Some("theme:text-default"), TEXT);
        bar = g.child(bar, g.text(author, 15.0, 600.0, text));
    }
    bar = g.child(bar, g.icon(icon, 16.0, muted));
    let danger = node_text_color(g, Some("theme:text-danger"), RED);
    bar = g.child(bar, g.text(label, 13.0, 500.0, danger));
    // One invisible Mana button over the bar carries the click and the hover tooltip.
    let tooltip = bar_tooltip(ov, icon);
    let arg = format!("{}:{}", u8::from(keyword), click.message.0);
    g.child(
        bar,
        g.cover_button_owned("message-bar-toggle", &arg, &tooltip, 1, on_bar_toggle),
    )
}

fn on_bar_toggle(arg: &str) {
    let Some((keyword, message)) = arg.split_once(':') else {
        return;
    };
    let Ok(message) = message.parse() else {
        return;
    };
    if keyword == "1" {
        crate::api::state::reveal_keyword_message(message);
    } else {
        crate::api::state::toggle_deleted_collapsed(message);
    }
    request_redraw();
}

/// A collapsed deleted message that starts a group keeps its avatar, name and
/// time, so it reads like the original row with the body folded away. Compact
/// rows have no avatar: time, name and the bar share one line.
fn headed_bar(g: &Gpui, header: &serde_json::Value, bar: gpui::Div, compact: bool) -> gpui::Div {
    let text = node_text_color(g, Some("theme:text-default"), TEXT);
    let muted = node_text_color(g, Some("theme:text-muted"), MUTED);
    let name = header["name"].as_str().unwrap_or_default();
    let time = header["time"].as_str();
    if compact {
        let row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<1>(style.layout.padding + 24, 16.0);
            style.px::<1>(style.layout.padding, 2.0);
            style.px::<1>(style.layout.padding + 16, 2.0);
            style.px::<2>(style.layout.gap, 4.0);
            style.put(style.layout.align_items, 4u8);
        });
        let row = match time {
            Some(time) => g.child(row, g.text(time, 12.0, 400.0, muted)),
            None => row,
        };
        let row = g.child(row, g.text(name, 15.0, 600.0, text));
        let bar = g.style(bar, |style| {
            style.flex_grow(1.0);
            style.px::<1>(style.layout.min_size, 0.0);
        });
        return g.child(row, bar);
    }
    let mut top = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 8.0);
        style.put(style.layout.align_items, 4u8);
    });
    top = g.child(top, g.text(name, 16.0, 600.0, text));
    if let Some(time) = time {
        top = g.child(top, g.text(time, 12.0, 400.0, muted));
    }
    let column = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.flex_shrink(1.0);
    });
    let column = g.child(g.child(column, top), bar);
    let row = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.px::<1>(style.layout.padding + 24, 16.0);
        style.px::<1>(style.layout.padding, 4.0);
        style.px::<1>(style.layout.padding + 16, 4.0);
        style.px::<2>(style.layout.gap, 10.0);
    });
    let row = g.child(
        row,
        crate::components::plugin_modal::render_avatar(g, &header["avatar"]),
    );
    g.child(row, column)
}

fn on_edit_history_click(words: [u64; 2], _app: *mut c_void) {
    crate::bridge::dispatch_event(
        "equicord:extension-click",
        edit_history_payload(RowClick::from_words(words)),
    );
}

fn edit_history_payload(click: RowClick) -> serde_json::Value {
    let mut payload = json!({
        "slot": "message_edit_history",
        "owner": "MessageLogger",
        "id": "open-history-modal",
        "messageId": click.message.0.to_string(),
    });
    if let Some(channel) = click.channel {
        payload["channelId"] = json!(channel.0.to_string());
    }
    payload
}

/// Inline versions and the clickable edit-history marker use the active Discord palette.
fn render_edit_history_lines(g: &Gpui, history: &crate::api::state::MessageRowOverride, click: RowClick) -> gpui::Div {
    let inset = if history.compact_history { 16.0 } else { 72.0 };
    let mut col = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<1>(style.layout.padding + 24, inset);
        style.px::<1>(style.layout.padding + 8, 16.0);
        style.px::<1>(style.layout.padding + 16, 2.0);
        style.px::<2>(style.layout.gap, 2.0);
    });
    let muted = node_text_color(g, Some("theme:text-muted"), MUTED);
    let added = node_text_color(g, Some("theme:text-positive"), muted);
    let removed = node_text_color(g, Some("theme:text-danger"), RED);
    for line in &history.edit_lines {
        let mut row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.flex_wrap, 1u8); // Wrap
            style.put(style.layout.align_items, 4u8); // Center
            style.px::<2>(style.layout.gap, 0.0);
        });
        for seg in &line.segments {
            let color = match seg.kind.as_str() {
                "added" => added,
                "removed" => removed,
                _ => muted,
            };
            let weight = if seg.bold { 700.0 } else { 400.0 };
            for (index, text) in seg.text.split('\n').enumerate() {
                if index > 0 {
                    let br = g.style(g.div(), |style| {
                        style.width(1.0);
                        style.px::<1>(style.layout.size + 8, 0.0);
                    });
                    row = g.child(row, br);
                }
                for piece in crate::components::plugin_modal::inline_markdown(g, text, 15.0, weight, color, muted) {
                    row = g.child(row, piece);
                }
            }
        }
        if !line.suffix.is_empty() {
            let suffix_label = format!(" {}", line.suffix);
            let marker = g.style(g.flex(g.div()), |style| {
                style.px::<1>(style.layout.padding + 24, 2.0);
                style.px::<4>(style.layout.corner_radii, 3.0);
            });
            let marker = match g.theme_color("interactive-background-hover") {
                Some(hover) => g.hover_background(marker, hover),
                None => marker,
            };
            let marker = attach_row_click(g, marker, click, on_edit_history_click);
            let marker = g.child(marker, g.text(&suffix_label, 12.0, 400.0, muted));
            row = g.child(row, marker);
        }
        col = g.child(col, row);
    }
    col
}

/// Wrap an `AnyElement` inside a collapsed 0x0 `overflow: Hidden` / `opacity: 0` `Div`
/// so GPUI retains ownership and drops its `Rc<ArenaCell>` cleanly instead of leaking it.
pub(crate) fn hidden_wrapper(g: &Gpui, orig: [u64; 4]) -> gpui::Div {
    let wrap = g.style(g.div(), |style| {
        style.px::<2>(style.layout.size, 0.0);
        style.px::<2>(style.layout.min_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]); // Hidden
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, 0.0f32);
    });
    g.push_any(wrap, orig)
}

fn has_explicit_row_scope(entry: &crate::plugin_api::extensions::ExtensionEntry) -> bool {
    if !entry.target.trim().is_empty() {
        return true;
    }
    for key in ["messageId", "channelId", "authorId", "userId"] {
        if entry.meta[key].as_str().map(str::trim).is_some_and(|s| !s.is_empty()) {
            return true;
        }
    }
    crate::plugin_api::extensions::trailing_snowflake(&entry.id).is_some()
}

/// Determine whether a `message_decoration`, `message_accessory`, `nickname_icon`, or
/// `message_popover` entry applies to a specific rendered `MessageRow`.
///
/// `message_decoration`, `nickname_icon`, and `message_accessory` require explicit entity
/// scoping (`target`, `meta.messageId`, `meta.channelId`, `meta.authorId`/`userId`, or a
/// trailing snowflake ID) so unscoped global entries never spam every message row in chat.
fn entry_matches_row(
    entry: &crate::plugin_api::extensions::ExtensionEntry,
    row_msg_id: &str,
    row_ch_id: &str,
    row_author_id: &str,
) -> bool {
    let require_scope = matches!(
        entry.slot.as_str(),
        "message_decoration" | "nickname_icon" | "message_accessory"
    );
    if require_scope && !has_explicit_row_scope(entry) {
        return false;
    }
    if let Some(aid) = entry.meta["authorId"].as_str().map(str::trim).filter(|s| !s.is_empty())
        && (row_author_id.is_empty() || aid != row_author_id)
    {
        return false;
    }
    crate::plugin_api::extensions::entry_matches_context(entry, row_msg_id, row_ch_id, "", row_author_id)
}

fn truncate_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() > max_chars {
        let mut s: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        trimmed.to_owned()
    }
}

static ROW_BUTTON_IDS: Places<{ ROW_ID_SLOTS * MOST_ROW_BUTTONS }> = Places::new();

#[derive(Clone, Copy)]
struct SlotSize {
    box_size: f32,
    icon_size: f32,
    label_chars: usize,
}

const NICKNAME_ICON_SIZE: SlotSize = SlotSize {
    box_size: 20.0,
    icon_size: 14.0,
    label_chars: 18,
};
const DECORATION_SIZE: SlotSize = SlotSize {
    box_size: 22.0,
    icon_size: 14.0,
    label_chars: 18,
};
const ACCESSORY_SIZE: SlotSize = SlotSize {
    box_size: 24.0,
    icon_size: 16.0,
    label_chars: 24,
};

/// The id of the `control`-th button or switch across the extension nodes of row `row_slot`.
fn node_control_id(row_slot: usize, control: usize) -> Option<&'static str> {
    static IDS: Places<{ ROW_ID_SLOTS * MOST_NODE_CONTROLS }> = Places::new();
    if row_slot >= ROW_ID_SLOTS || control >= MOST_NODE_CONTROLS {
        return None;
    }
    IDS.get(row_slot * MOST_NODE_CONTROLS + control, || {
        format!("message_row\x1fnode\x1f{control}\x1f{row_slot}")
    })
}

fn row_button_id(kind: RowKind, index: usize, row_slot: usize) -> Option<&'static str> {
    if index >= kind.most() {
        return None;
    }
    if row_slot >= ROW_ID_SLOTS {
        return None;
    }
    ROW_BUTTON_IDS.get(row_slot * MOST_ROW_BUTTONS + kind.first_button() + index, || {
        format!("{}\x1f{index}\x1f{row_slot}", kind.slot())
    })
}

fn slot_button(
    g: &Gpui,
    parent: Div,
    kind: RowKind,
    index: usize,
    row: (usize, RowIds),
    entry: &ExtensionEntry,
    size: SlotSize,
) -> Div {
    let (row_slot, row) = row;
    let Some(id) = row_button_id(kind, index, row_slot) else {
        return parent;
    };
    slot_button_at(g, parent, id, kind, row, entry, size)
}

fn slot_button_at(
    g: &Gpui,
    parent: Div,
    id: &'static str,
    kind: RowKind,
    row: RowIds,
    entry: &ExtensionEntry,
    size: SlotSize,
) -> Div {
    let arg = slot_arg(kind, entry, row);
    let icon = g.valid_icon(&entry.meta);
    let has_label = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let icon_only =
        entry.meta["iconOnly"].as_bool().unwrap_or(!has_label) && entry.meta["showLabel"].as_bool() != Some(true);
    if let (Some(icon_path), true) = (icon, icon_only) {
        let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
        let glyph = g.hover_icon(icon_path, size.icon_size, color, hover);
        let tooltip = short_label(entry, 32);
        let btn = g.slot_glyph_button_owned(id, &arg, &tooltip, glyph, size.box_size, 4.0, bg, on_message_slot_click);
        return g.child(parent, btn);
    }
    let label = short_label(entry, size.label_chars);
    let variant = Gpui::slot_button_variant(&entry.meta);
    g.button_for_icon_owned(parent, id, &arg, &label, variant, 0, icon, on_message_slot_click)
}

fn render_accessory_in(
    g: &Gpui,
    parent: Div,
    entry: &ExtensionEntry,
    row: RowIds,
    next_control: &dyn Fn() -> Option<&'static str>,
) -> Div {
    if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
        let rendered = crate::components::settings::tabs::plugins::render_message_accessory_node(
            g,
            entry,
            row.channel,
            row.message,
            next_control,
        );
        return g.child(parent, rendered);
    }
    let body_text = entry.meta["text"].as_str().map(str::trim).filter(|s| !s.is_empty());
    if let Some(raw_text) = body_text {
        // Render text-bearing accessories (Translate, Translate+, VoiceMessageTranscriber,
        // UnitConverter, ToneIndicators, ZipPreview, etc.) as clean inline muted subtext
        // with a small icon rather than a 24-char truncated Mana button.
        let mut display = truncate_text(raw_text, 240);
        if let Some(lbl) = entry.meta["label"]
            .as_str()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !raw_text.contains(*l))
            && lbl.chars().count() <= 40
            && !lbl.eq_ignore_ascii_case("Preview ZIP")
        {
            display = format!("{display} · {lbl}");
        }
        let mut sub = g.style(g.flex(g.div()), |style| {
            style.px::<1>(style.layout.padding, 2.0);
            style.px::<1>(style.layout.padding + 8, 6.0);
            style.px::<1>(style.layout.padding + 16, 2.0);
            style.px::<1>(style.layout.padding + 24, 4.0);
            style.px::<2>(style.layout.gap, 5.0);
            style.put(style.layout.align_items, 4u8); // Center
            style.px::<4>(style.layout.corner_radii, 4.0);
        });
        sub = g.hover_background(
            sub,
            g.theme_color("interactive-background-hover")
                .unwrap_or([0.0, 0.0, 1.0, 0.06]),
        );
        sub = g.attach_message_slot(
            sub,
            &slot_arg(RowKind::Accessory, entry, row),
            on_message_slot_left_click,
        );
        if let Some(icon_path) = g.valid_icon(&entry.meta) {
            let (color, hover, _) = Gpui::slot_icon_colors(&entry.meta);
            let glyph = g.hover_icon(icon_path, 14.0, color, hover);
            sub = g.child(sub, glyph);
        }
        let txt = g.style(
            g.text(
                &display,
                12.5,
                400.0,
                g.theme_color("text-muted").unwrap_or([0.65, 0.06, 0.72, 1.0]),
            ),
            |style| {
                style.flex_shrink(1.0);
                style.px::<1>(style.layout.min_size, 0.0);
            },
        );
        sub = g.child(sub, txt);
        return g.child(parent, sub);
    }
    let Some(id) = next_control() else {
        return parent;
    };
    slot_button_at(g, parent, id, RowKind::Accessory, row, entry, ACCESSORY_SIZE)
}

fn short_label(entry: &ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > max_chars {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

fn decorations_in(
    g: &Gpui,
    mut parent: Div,
    decorations: &[ExtensionEntry],
    row: (usize, RowIds),
    next_control: &dyn Fn() -> Option<&'static str>,
) -> Div {
    for (index, entry) in decorations.iter().take(RowKind::Decoration.most()).enumerate() {
        if entry.slot == RowKind::Accessory.slot() && entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let rendered = crate::components::settings::tabs::plugins::render_message_accessory_node(
                g,
                entry,
                row.1.channel,
                row.1.message,
                next_control,
            );
            parent = g.child(parent, rendered);
            continue;
        }
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let (owner, id) = (entry.owner.as_str(), entry.id.as_str());
            let rendered = crate::components::settings::tabs::plugins::render_placed_extension_node(
                g,
                RowKind::Decoration.slot(),
                owner,
                id,
                &entry.meta["node"],
                next_control,
            );
            parent = g.child(parent, rendered);
            continue;
        }
        parent = slot_button(g, parent, RowKind::Decoration, index, row, entry, DECORATION_SIZE);
    }
    parent
}

thread_local! {
    static DELETED_TEXT_OVERRIDE: Cell<bool> = const { Cell::new(false) };
    pub(crate) static RENDERING_ROW: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

static HEADER_DECORATIONS: AtomicBool = AtomicBool::new(false);

struct HeaderDecorations {
    entries: Vec<ExtensionEntry>,
    row: RowIds,
}

fn header_decorations(channel: u64, message: u64, compact: bool) -> Option<HeaderDecorations> {
    if crate::api::state::message_override(message).is_some_and(|row| row.hidden) {
        return None;
    }
    let (message_str, channel_str) = (message.to_string(), channel.to_string());
    let author = crate::api::state::message_author(&channel_str, &message_str).unwrap_or_default();
    let [entries] = crate::plugin_api::extensions::visible_matching([RowKind::Decoration.slot()], |e| {
        super::message_accessories::is_factory(e) || entry_matches_row(e, &message_str, &channel_str, &author)
    });
    let entries = super::message_accessories::resolve_nodes_with(
        RowKind::Decoration.slot(),
        channel,
        message,
        entries,
        &json!({ "compact": compact }),
    );
    let [accessories] = crate::plugin_api::extensions::visible_matching([RowKind::Accessory.slot()], |e| {
        super::message_accessories::places_in_header(e)
    });
    let mut entries = entries;
    if !accessories.is_empty() {
        // Only a header that really carries the nodes may stop the row from drawing them in its corner.
        // Marking an empty header hid them in compact rows, where the body renders after the header.
        let nodes = super::message_accessories::header_nodes(channel, message, accessories);
        if !nodes.is_empty() {
            super::message_accessories::mark_header(channel, message);
        }
        entries.extend(nodes);
    }
    (!entries.is_empty()).then(|| HeaderDecorations {
        entries,
        row: RowIds {
            message,
            channel,
            author: author.parse().unwrap_or(0),
        },
    })
}

fn render_header_decorations(g: &Gpui, decorations: &HeaderDecorations) -> Div {
    let Some(row_slot) = rendered_slot(decorations.row.channel, decorations.row.message) else {
        return g.div();
    };
    let control = Cell::new(0);
    // Accessory controls count up from 0 in the same row, these count down from the top.
    let next = || {
        node_control_id(
            row_slot,
            (MOST_NODE_CONTROLS - 1).checked_sub(control.replace(control.get() + 1))?,
        )
    };
    let wrapper = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 4.0);
        style.px::<1>(style.layout.padding + 24, 4.0);
        style.put(style.layout.align_items, 4u8);
    });
    decorations_in(g, wrapper, &decorations.entries, (row_slot, decorations.row), &next)
}

fn row_message_arc(row_self: *const u8) -> Option<*const u8> {
    if !is_plausible_ptr(row_self as usize) {
        return None;
    }
    // SAFETY: the row render hook holds this row, and install verifies the message field offset.
    let msg_arc = unsafe { *(row_self.add(ROW_MSG_ARC_OFFSET.load(Ordering::Relaxed)).cast::<usize>()) };
    is_plausible_ptr(msg_arc).then_some(msg_arc as *const u8)
}

fn rendered_message_content(row_self: *const u8) -> Option<String> {
    const ARC_HEADER: usize = 2 * size_of::<usize>();
    const MAX_CONTENT_BYTES: usize = 64 * 1024;
    let offset = MSG_CONTENT_OFFSET.load(Ordering::Relaxed);
    if offset == 0 {
        return None;
    }
    let message = row_message_arc(row_self)?;
    // SAFETY: the layout locator proves the content is the Arc<str> at this offset, and
    // the row keeps both the message and its content alive through the native render call.
    let [arc, len] = unsafe { message.add(offset).cast::<[usize; 2]>().read_unaligned() };
    if len == 0 {
        return Some(String::new());
    }
    if len > MAX_CONTENT_BYTES || !is_plausible_ptr(arc) {
        return None;
    }
    // SAFETY: the Arc<str> is live and the length comes from its fat pointer.
    let text = unsafe { std::slice::from_raw_parts((arc + ARC_HEADER) as *const u8, len) };
    std::str::from_utf8(text).ok().map(str::to_owned)
}

fn extract_row_ids(row_self: *const u8) -> (u64, u64) {
    let mut row_msg_id = 0u64;
    let mut row_ch_id = 0u64;
    if let Some(msg_ptr) = row_message_arc(row_self) {
        let id_off = MSG_ID_OFFSET.load(Ordering::Relaxed);
        // SAFETY: the layout locator found the two adjacent snowflake fields in this live Arc.
        let [cand_msg, cand_ch] = unsafe { msg_ptr.add(id_off).cast::<[u64; 2]>().read_unaligned() };
        if crate::plugin_api::extensions::is_snowflake(cand_msg) {
            row_msg_id = cand_msg;
        }
        if crate::plugin_api::extensions::is_snowflake(cand_ch) {
            row_ch_id = cand_ch;
        }
    }
    (row_msg_id, row_ch_id)
}

fn eq_message_row_pre(row_self: *const u8) -> bool {
    FILE_INDEX.set(0);
    let (row_msg_id, row_ch_id) = extract_row_ids(row_self);
    remember_rendered(row_ch_id, row_msg_id);
    RENDERING_ROW.set((row_ch_id, row_msg_id));
    #[cfg(all(windows, target_arch = "x86_64"))]
    remember_row_view(Gpui::drawing_view_id());
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    remember_row_view(Gpui::rendered_view_id(Gpui::main_window() as *mut c_void));
    if row_msg_id == 0 {
        return false;
    }
    if crate::api::state::message_override(row_msg_id).is_some_and(|ov| ov.deleted_row_text()) {
        DELETED_TEXT_OVERRIDE.set(true);
        return true;
    }
    false
}

fn eq_message_row_post(
    out: *mut [u64; 4],
    row_self: *const u8,
    native_accessory_controls: Option<Rc<Cell<usize>>>,
    #[cfg(all(windows, target_arch = "x86_64"))] pane: Option<spoiler_pane::Owner>,
) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by `MessageRow::render`.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let (row_msg_id, row_ch_id) = extract_row_ids(row_self);

    let msg_override = crate::api::state::message_override(row_msg_id);
    if let Some(ref ov) = msg_override {
        if ov.hidden {
            let g = Gpui;
            // Move `orig` into a zero-size hidden wrapper so GPUI drops its `Rc<ArenaCell>` cleanly.
            g.into_any(hidden_wrapper(&g, orig), out.cast());
            return;
        }
        let keyword = ov.keyword_collapsed && !ov.keyword_expanded;
        if keyword || (ov.deleted && ov.collapsed && !ov.collapsed_expanded) {
            let g = Gpui;
            let click = RowClick::of_row(MessageId(row_msg_id), row_ch_id);
            let bar = if keyword {
                let (label, action) = keyword_texts(ov);
                let bar = collapse_bar(
                    &g,
                    ov,
                    click,
                    true,
                    "icons/ChevronSmallRight.svg",
                    &label,
                    BarLead::Plain,
                );
                let muted = node_text_color(&g, Some("theme:text-muted"), MUTED);
                g.child(bar, g.text(&action, 13.0, 400.0, muted))
            } else {
                let label = deleted_label(ov);
                let header = ov.collapsed_header.as_ref();
                let lead = match (header, ov.collapsed_author.as_deref()) {
                    (Some(_), _) => BarLead::Headed,
                    (None, Some(author)) => BarLead::Author(author),
                    (None, None) => BarLead::Plain,
                };
                let bar = collapse_bar(&g, ov, click, false, "icons/ChevronSmallRight.svg", label, lead);
                match header {
                    Some(header) => headed_bar(&g, header, bar, ov.compact_history),
                    None => bar,
                }
            };
            let mut wrap = g.style(g.flex_col(g.flex(g.div())), |style| {
                style.width(1.0);
            });
            wrap = g.child(wrap, hidden_wrapper(&g, orig));
            wrap = g.child(wrap, bar);
            g.into_any(wrap, out.cast());
            return;
        }
    }

    use super::content_warning::{self, Display};
    let warning = content_warning::display(row_msg_id, || {
        msg_override
            .as_ref()
            .and_then(|row| row.content.clone())
            .or_else(|| rendered_message_content(row_self))
    });
    if let Display::Cover { key, click } = warning {
        let g = Gpui;
        let cover = content_warning::cover(&g, orig, row_msg_id, key, click);
        g.into_any(cover, out.cast());
        return;
    }
    let has_visual_override = msg_override.as_ref().is_some_and(|ov| {
        ov.hide_media
            || ov.media_removed
            || ov.content.is_some()
            || ov.embed_title.is_some()
            || ov.embed_description.is_some()
            || !ov.edit_lines.is_empty()
            || (ov.deleted && !ov.highlight_hidden && ov.delete_style == "overlay")
            || (ov.deleted && ov.collapsed && ov.collapsed_expanded)
    });

    let clicks = row_msg_id != 0 && row_ch_id != 0 && crate::api::gateway::observes_message_presses();
    #[cfg(all(windows, target_arch = "x86_64"))]
    let pane = pane.filter(|_| row_msg_id != 0 && row_ch_id != 0 && !has_visual_override);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let watch_spoilers = pane.is_some();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let watch_spoilers = false;
    if !has_visual_override
        && !clicks
        && !watch_spoilers
        && warning == Display::Original
        && !ROW_SLOTS
            .iter()
            .any(|slot| crate::plugin_api::extensions::has_visible_slot(slot))
    {
        return;
    }

    let row_msg_str = if row_msg_id != 0 {
        row_msg_id.to_string()
    } else {
        String::new()
    };
    let row_ch_str = if row_ch_id != 0 {
        row_ch_id.to_string()
    } else {
        String::new()
    };
    let row_author_str = if row_msg_id != 0 && row_ch_id != 0 {
        crate::api::state::message_author(&row_ch_str, &row_msg_str).unwrap_or_default()
    } else {
        String::new()
    };
    let row_author_id = row_author_str.parse::<u64>().unwrap_or(0);

    let [decorations, mut nickname_icons, registered_accessories, popovers] =
        crate::plugin_api::extensions::visible_matching(ROW_SLOTS, |e| {
            super::message_accessories::is_factory(e)
                || entry_matches_row(e, &row_msg_str, &row_ch_str, &row_author_str)
        });
    nickname_icons.retain(|e| !decorations.iter().any(|d| d.owner == e.owner && d.id == e.id));
    let decorations = if HEADER_DECORATIONS.load(Ordering::Acquire) {
        Vec::new()
    } else {
        super::message_accessories::resolve_nodes(RowKind::Decoration.slot(), row_ch_id, row_msg_id, decorations)
    };
    let mut registered_accessories = registered_accessories;
    if native_accessory_controls.is_some() {
        registered_accessories.retain(|entry| {
            !super::message_accessories::is_factory(entry)
                || matches!(entry.meta["position"].as_str(), Some("beforeMessage" | "afterMessage"))
        });
    }
    let mut leading = Vec::new();
    let mut trailing = Vec::new();
    let mut accessory_children = Vec::new();
    // Header accessories of a row without a header, drawn over its top right corner.
    let mut corner = Vec::new();
    for child in super::message_accessories::resolve(row_ch_id, row_msg_id, registered_accessories, || {
        msg_override
            .as_ref()
            .and_then(|row| row.content.clone())
            .or_else(|| rendered_message_content(row_self))
    }) {
        match child.entry.as_ref().and_then(|entry| entry.meta["position"].as_str()) {
            Some("beforeMessage") => {
                leading.extend(child.entry);
                continue;
            }
            Some("afterMessage") => {
                trailing.extend(child.entry);
                continue;
            }
            Some("header")
                if child
                    .entry
                    .as_ref()
                    .is_some_and(|entry| super::message_accessories::drawn_in_header(entry, row_ch_id, row_msg_id)) =>
            {
                continue;
            }
            Some("header") => {
                corner.extend(child.entry);
                continue;
            }
            _ => {}
        }
        let index = accessory_index(accessory_children.len(), child.position);
        accessory_children.insert(index, child.entry);
    }
    if super::message_accessories::hides_message(row_ch_id, row_msg_id) {
        let g = Gpui;
        g.into_any(hidden_wrapper(&g, orig), out.cast());
        return;
    }
    let accessory_warning = super::message_accessories::content_warning(row_ch_id, row_msg_id, &warning);
    if let Some(click) = accessory_warning
        && (click || hovered_message_id() != row_msg_id)
    {
        let g = Gpui;
        let mut bar = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<4>(style.layout.padding, 8.0);
            style.background(
                g.theme_color("background-mod-subtle")
                    .unwrap_or([0.61, 0.06, 0.62, 0.12]),
            );
        });
        let label = reveal_text(super::message_accessories::warning_label(row_ch_id, row_msg_id), click);
        bar = g.child(
            bar,
            g.text(
                &label,
                13.0,
                500.0,
                g.theme_color("text-muted").unwrap_or([0.61, 0.06, 0.62, 1.0]),
            ),
        );
        bar = if click {
            // The cover button is the click target and gives the bar its accessible name.
            let arg = format!("{row_ch_id}:{row_msg_id}");
            g.child(
                bar,
                g.cover_button_owned("content-warning-reveal", &arg, &label, 1, on_warning_reveal),
            )
        } else {
            g.attach_hover_id(bar, row_msg_id, &HOVERED_ROW_MSG_ID, on_row_hover_change)
        };
        let wrapper = g.child(g.flex_col(g.flex(g.div())), hidden_wrapper(&g, orig));
        g.into_any(g.child(wrapper, bar), out.cast());
        return;
    }
    let accessories: Vec<_> = accessory_children.into_iter().flatten().collect();
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    let theme = gpui::surface_css::ThemeAttributes::for_row(row_ch_id, row_msg_id);
    #[cfg(not(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    let theme = None::<()>;
    if decorations.is_empty()
        && nickname_icons.is_empty()
        && theme.is_none()
        && accessories.is_empty()
        && corner.is_empty()
        && leading.is_empty()
        && trailing.is_empty()
        && accessory_warning.is_none()
        && popovers.is_empty()
        && !has_visual_override
        && !clicks
        && !watch_spoilers
        && warning == Display::Original
    {
        return;
    }

    let Some(row_slot) = rendered_slot(row_ch_id, row_msg_id) else {
        return;
    };
    let row_controls = native_accessory_controls.unwrap_or_else(|| Rc::new(Cell::new(0)));
    let next_control = || node_control_id(row_slot, row_controls.replace(row_controls.get() + 1));
    let row = RowIds {
        message: row_msg_id,
        channel: row_ch_id,
        author: row_author_id,
    };

    let g = Gpui;
    let is_overlay_deleted = msg_override
        .as_ref()
        .is_some_and(|ov| ov.deleted && !ov.highlight_hidden && ov.delete_style == "overlay");
    let has_flow_extras =
        !nickname_icons.is_empty() || !decorations.is_empty() || !accessories.is_empty() || has_visual_override;
    let mut outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        if has_flow_extras {
            style.px::<2>(style.layout.gap, 2.0);
        }
        if is_overlay_deleted {
            let mut danger = node_text_color(&g, Some("theme:text-danger"), RED);
            danger[3] *= 0.15;
            style.background(danger);
            style.px::<4>(style.layout.corner_radii, 4.0);
        }
    });
    if let Display::Hovered(key) = warning {
        outer = content_warning::hover(&g, outer, key);
    }
    if (!popovers.is_empty() || !corner.is_empty() || accessory_warning.is_some()) && row_msg_id != 0 {
        outer = g.attach_hover_id(outer, row_msg_id, &HOVERED_ROW_MSG_ID, on_row_hover_change);
    }
    if clicks {
        #[cfg(all(windows, target_arch = "x86_64"))]
        // SAFETY: the native render still owns row_self and we read its message ids above.
        let key = unsafe { selection::key(row_self) };
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let key = 0;
        outer = g.attach_message_click(outer, [row_msg_id, row_ch_id], None, key);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(owner) = pane {
        g.observe_spoiler_row(&mut outer, owner.capture(row_ch_id, row_msg_id));
    }

    for entry in &leading {
        outer = render_accessory_in(&g, outer, entry, row, &next_control);
    }

    if !nickname_icons.is_empty() || !decorations.is_empty() {
        let right_aligned = nickname_icons.is_empty()
            && !decorations.is_empty()
            && decorations
                .iter()
                .all(|d| d.owner == "PinIcon" || d.meta["align"].as_str() == Some("right"));
        let mut strip = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.flex_wrap, 1u8);
            style.px::<2>(style.layout.gap, 4.0);
            if right_aligned {
                style.px::<1>(style.layout.padding + 8, 12.0);
                style.put(style.layout.justify_content, 3u8); // FlexEnd (top-right, matching Stable PinIcon)
            } else {
                style.px::<1>(style.layout.padding + 24, 72.0); // align with message body column
            }
            style.put(style.layout.align_items, 4u8);
        });
        for (index, entry) in nickname_icons.iter().take(RowKind::NicknameIcon.most()).enumerate() {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let (owner, id) = (entry.owner.as_str(), entry.id.as_str());
                let rendered = crate::components::settings::tabs::plugins::render_placed_extension_node(
                    &g,
                    RowKind::NicknameIcon.slot(),
                    owner,
                    id,
                    &entry.meta["node"],
                    &next_control,
                );
                strip = g.child(strip, rendered);
                continue;
            }
            strip = slot_button(
                &g,
                strip,
                RowKind::NicknameIcon,
                index,
                (row_slot, row),
                entry,
                NICKNAME_ICON_SIZE,
            );
        }
        strip = decorations_in(&g, strip, &decorations, (row_slot, row), &next_control);
        outer = g.child(outer, strip);
    }

    if let Some(ref ov) = msg_override {
        if ov.hide_media || ov.media_removed {
            // Render a compact "Media Hidden" replacement card instead of the original media-bearing row.
            let mut card = g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.px::<4>(style.layout.padding, 8.0);
                style.px::<1>(style.layout.padding + 24, 72.0);
                style.px::<2>(style.layout.gap, 8.0);
                style.put(style.layout.align_items, 4u8);
            });
            let text_card = g.card(
                2.0,
                8.0,
                g.theme_color("background-surface-high")
                    .unwrap_or([0.64, 0.08, 0.16, 0.72]),
                true,
            );
            let (title, body) = media_texts(ov);
            let text_card = g.child(
                text_card,
                g.text_block(gpui::SharedString::owned(&title), gpui::SharedString::owned(&body)),
            );
            card = g.child(card, text_card);
            // Keep `orig` owned by a zero-size hidden wrapper so GPUI drops its `Rc<ArenaCell>`.
            outer = g.child(outer, hidden_wrapper(&g, orig));
            outer = g.child(outer, card);
        } else {
            outer = g.push_any(outer, orig);
            if ov.deleted && ov.collapsed && ov.collapsed_expanded {
                let click = RowClick::of_row(MessageId(row_msg_id), row_ch_id);
                let label = deleted_label(ov);
                outer = g.child(
                    outer,
                    collapse_bar(&g, ov, click, false, "icons/ChevronSmallUp.svg", label, BarLead::Plain),
                );
            }
            if !ov.edit_lines.is_empty() {
                outer = g.child(
                    outer,
                    render_edit_history_lines(&g, ov, RowClick::of_row(MessageId(row_msg_id), row_ch_id)),
                );
            }
            // Phoenix draws a replacement body natively when the row has text to replace.
            let native_body = ov.content.as_deref().is_some_and(markdown_tables::body_source)
                && ov.embed_title.is_none()
                && ov.embed_description.is_none()
                && markdown_tables::body_available()
                && rendered_message_content(row_self).is_some_and(|text| !text.is_empty());
            if !native_body && (ov.content.is_some() || ov.embed_title.is_some() || ov.embed_description.is_some()) {
                let title = ov
                    .embed_title
                    .as_deref()
                    .or(ov.embed_url.as_deref())
                    .unwrap_or("Updated Message");
                let body = ov.embed_description.as_deref().or(ov.content.as_deref()).unwrap_or("");
                let mut wrap = g.style(g.flex_col(g.flex(g.div())), |style| {
                    style.width(1.0);
                    style.px::<1>(style.layout.padding + 24, 72.0);
                    style.px::<1>(style.layout.padding + 16, 2.0);
                });
                let card = g.card(
                    2.0,
                    8.0,
                    g.theme_color("background-surface-high")
                        .unwrap_or([0.64, 0.08, 0.16, 0.72]),
                    true,
                );
                let card = g.child(
                    card,
                    g.text_block(gpui::SharedString::owned(title), gpui::SharedString::owned(body)),
                );
                wrap = g.child(wrap, card);
                outer = g.child(outer, wrap);
            }
        }
    } else {
        outer = g.push_any(outer, orig);
    }

    if !accessories.is_empty() {
        let mut strip = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.flex_wrap, 1u8);
            style.px::<2>(style.layout.gap, 6.0);
            style.px::<1>(style.layout.padding + 24, 72.0); // align with message body column
            style.px::<1>(style.layout.padding + 16, 2.0);
            style.put(style.layout.align_items, 4u8);
        });
        for entry in &accessories {
            strip = render_accessory_in(&g, strip, entry, row, &next_control);
        }
        outer = g.child(outer, strip);
    }

    for entry in &trailing {
        outer = render_accessory_in(&g, outer, entry, row, &next_control);
    }

    // Header accessories of a grouped row have no header line to sit in. They float over the top right of
    // the row, so the row keeps its height, and step left of the native hover bar while it shows.
    if !corner.is_empty() {
        let hovered = row_msg_id != 0 && HOVERED_ROW_MSG_ID.load(Ordering::Acquire) == row_msg_id;
        let right = if hovered {
            244.0 + 28.0 * popovers.len().min(RowKind::Popover.most()) as f32
        } else {
            16.0
        };
        let mut strip = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.position, 1u8); // Absolute
            style.px::<1>(style.layout.inset, 0.0);
            style.px::<1>(style.layout.inset + 8, right);
            style.px::<2>(style.layout.gap, 4.0);
            style.put(style.layout.align_items, 4u8); // Center
        });
        for entry in &corner {
            strip = render_accessory_in(&g, strip, entry, row, &next_control);
        }
        // A plain absolute child, not a deferred layer: deferred layers paint above full screen pages such as
        // Settings, which left the icon floating over them.
        outer = g.child(outer, strip);
    }

    // Render `equicord.ui.messagePopover` buttons ONLY on the single hovered message row as a
    // floating top-right dark pill beside Phoenix's native hover bar (zero unhovered clutter and
    // zero vertical layout shift).
    let popovers = if row_msg_id != 0 && HOVERED_ROW_MSG_ID.load(Ordering::Acquire) == row_msg_id {
        super::message_accessories::resolve_nodes(RowKind::Popover.slot(), row_ch_id, row_msg_id, popovers)
    } else {
        Vec::new()
    };
    if !popovers.is_empty() && !super::message_popover::buttons_in_hover_bar() {
        let no_quick_reacts = crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.enabled", false)
            && crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noQuickReacts", true);
        let right_offset = if no_quick_reacts { 172.0 } else { 244.0 };
        let mut bar = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.position, 1u8); // Absolute
            style.px::<1>(style.layout.inset, 0.0); // top: keep strictly inside `outer` hover hitbox
            style.px::<1>(style.layout.inset + 8, right_offset); // right: clear of native hover bar
            style.px::<4>(style.layout.padding, 2.0);
            style.px::<2>(style.layout.gap, 2.0);
            style.put(style.layout.align_items, 4u8); // Center
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.background(
                g.theme_color("background-surface-higher")
                    .unwrap_or([0.65, 0.07, 0.13, 0.98]),
            );
            style.border();
        });
        bar = g.block_mouse(bar);
        for (index, entry) in popovers.iter().take(RowKind::Popover.most()).enumerate() {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let (owner, id) = (entry.owner.as_str(), entry.id.as_str());
                let rendered = crate::components::settings::tabs::plugins::render_placed_extension_node(
                    &g,
                    RowKind::Popover.slot(),
                    owner,
                    id,
                    &entry.meta["node"],
                    &next_control,
                );
                bar = g.child(bar, rendered);
                continue;
            }
            let mut arg = slot_arg(RowKind::Popover, entry, row);
            if !entry.target.is_empty() {
                arg.push('\x1f');
                arg.push_str(&entry.target);
            }
            let icon = g.valid_icon(&entry.meta);
            let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
            if let (Some(icon_path), false) = (icon, show_label) {
                let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
                let glyph = g.hover_icon(icon_path, 16.0, color, hover);
                let btn = g.style(g.flex(g.div()), |style| {
                    style.px::<2>(style.layout.size, 28.0);
                    style.flex_shrink(0.0);
                    style.put(style.layout.align_items, 4u8); // Center
                    style.put(style.layout.justify_content, 4u8); // Center
                    style.px::<4>(style.layout.corner_radii, 6.0);
                    if let Some(bg) = bg {
                        style.background(bg);
                    }
                });
                let btn = g.hover_background(
                    btn,
                    g.theme_color("interactive-background-hover")
                        .unwrap_or([0.0, 0.0, 1.0, 0.10]),
                );
                let btn = g.attach_message_slot(btn, &arg, on_message_slot_left_click);
                // Put right-click on a separate tight wrapper so `mouse_down_listeners`
                // on `btn` (left-click) is not overwritten.
                let wrap = g.attach_right_click_owned(
                    g.child(g.div(), g.child(btn, glyph)),
                    &arg,
                    on_message_slot_right_click,
                );
                bar = g.child(bar, wrap);
            } else {
                let Some(id) = row_button_id(RowKind::Popover, index, row_slot) else {
                    continue;
                };
                let label = short_label(entry, 16);
                let variant = Gpui::slot_button_variant(&entry.meta);
                let btn = g.button_for_icon_owned(g.div(), id, &arg, &label, variant, 0, icon, on_message_slot_click);
                let btn = g.attach_right_click_owned(btn, &arg, on_message_slot_right_click);
                bar = g.child(bar, btn);
            }
        }
        outer = g.deferred_overlay(outer, bar, None);
    }

    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    if let Some(theme) = theme {
        theme.attach(&outer);
    }
    // SAFETY: `orig` was moved into `outer`; `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

const POPOVER_BUTTON_SIZE: f32 = 28.0;
const POPOVER_ICON_SIZE: f32 = 20.0;
const POPOVER_BUTTON_RADIUS: f32 = 6.0;
const POPOVER_SEPARATOR_WIDTH: f32 = 9.0;
const POPOVER_ARROW_WIDTH: f32 = 24.0;
const POPOVER_MOST_VISIBLE: f32 = 10.0 * POPOVER_BUTTON_SIZE;
const POPOVER_SCROLL: &str = "message_popover_bar";
static POPOVER_SCROLLED_FOR: AtomicU64 = AtomicU64::new(0);
static POPOVER_VISIBLE: AtomicU32 = AtomicU32::new(0);
static POPOVER_HOVERED: AtomicU64 = AtomicU64::new(0);
static POPOVER_TOOLTIPS: Mutex<(u64, BTreeMap<u64, String>)> = Mutex::new((0, BTreeMap::new()));
const POPOVER_GLIDE_SECONDS: f32 = 0.3;

thread_local! {
    static POPOVER_GLIDE: Cell<Option<(f32, f32, Instant, f32)>> = const { Cell::new(None) };
}

#[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
pub(crate) fn append_hover_bar_buttons(bar: usize, message: u64) -> usize {
    if bar == 0
        || !gpui::is_ready()
        || !crate::plugin_api::extensions::is_snowflake(message)
        || !crate::plugin_api::extensions::has_visible_slot(RowKind::Popover.slot())
    {
        return bar;
    }
    let Some(channel) = rendered_channel(message) else {
        return bar;
    };
    let (message_str, channel_str) = (message.to_string(), channel.to_string());
    let author = crate::api::state::message_author(&channel_str, &message_str).unwrap_or_default();
    let [popovers] = crate::plugin_api::extensions::visible_matching([RowKind::Popover.slot()], |e| {
        super::message_accessories::is_factory(e) || entry_matches_row(e, &message_str, &channel_str, &author)
    });
    let entries = super::message_accessories::resolve_nodes(RowKind::Popover.slot(), channel, message, popovers);
    if entries.is_empty() {
        return bar;
    }
    let row = RowIds {
        message,
        channel,
        author: author.parse().unwrap_or(0),
    };
    native_accessories::runtime::append_popover_buttons(bar, entries, row)
}

fn popover_divider(g: &Gpui) -> Div {
    let rule = g.style(g.div(), |style| {
        style.px::<1>(style.layout.size, 1.0);
        style.px::<1>(style.layout.size + 8, 24.0);
        style.background(g.theme_color("border-subtle").unwrap_or([0.0, 0.0, 1.0, 0.12]));
    });
    let gap = g.style(g.div(), |style| {
        style.px::<1>(style.layout.padding + 8, 4.0);
        style.px::<1>(style.layout.padding + 24, 4.0);
        style.flex_shrink(0.0);
    });
    g.child(gap, rule)
}

fn popover_bar(g: &Gpui, entries: &[ExtensionEntry], row: RowIds) -> Div {
    let mut track = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.align_items, 4u8);
        style.flex_shrink(0.0);
    });
    let mut width = 0.0;
    let is_quick_reaction =
        |entry: &ExtensionEntry| entry.owner == "MoreQuickReactions" && entry.meta["reactionEmoji"] == true;
    let (reactions, actions): (Vec<_>, Vec<_>) = entries.iter().partition(|entry| is_quick_reaction(entry));
    for entry in reactions.iter().chain(actions.iter()).copied() {
        if actions.first().is_some_and(|first| std::ptr::eq(*first, entry)) && !reactions.is_empty()
            || entry.meta["separator"] == true
        {
            track = g.child(track, popover_divider(g));
            width += POPOVER_SEPARATOR_WIDTH;
        }
        let mut arg = slot_arg(RowKind::Popover, entry, row);
        if !entry.target.is_empty() {
            arg.push('\x1f');
            arg.push_str(&entry.target);
        }
        let Ok(id) = gpui::interned(&format!(
            "{}\x1f{}\x1f{}",
            RowKind::Popover.slot(),
            entry.owner,
            entry.id
        )) else {
            continue;
        };
        let disabled = entry.meta["disabled"].as_bool() == Some(true);
        let click = if disabled {
            ignore_popover_click
        } else {
            on_message_slot_click
        };
        let tooltip = entry.meta["tooltipText"]
            .as_str()
            .or_else(|| entry.meta["tooltip"].as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map_or_else(|| short_label(entry, 64), str::to_owned);
        let emoji = entry.meta["image"]
            .as_str()
            .and_then(|url| url.strip_prefix("https://cdn.discordapp.com/emojis/"))
            .and_then(|path| path.strip_suffix(".png"))
            .and_then(|id| id.parse::<u64>().ok())
            .and_then(|id| {
                super::notifications::loaded_image(&format!(
                    "https://cdn.discordapp.com/emojis/{id}.png?size=96&quality=lossless"
                ))
            });
        let mut button = match g.valid_icon(&entry.meta) {
            None if emoji.is_some() || entry.meta["reactionEmoji"] == true => {
                let glyph = match emoji {
                    Some((asset, _)) => g.image(asset, POPOVER_ICON_SIZE),
                    None => g.text(
                        if entry.meta["image"].is_string() {
                            "…"
                        } else {
                            &tooltip
                        },
                        16.0,
                        500.0,
                        g.theme_color("interactive-icon-default")
                            .unwrap_or([0.0, 0.0, 0.7, 1.0]),
                    ),
                };
                width += POPOVER_BUTTON_SIZE;
                let (_, _, bg) = Gpui::slot_icon_colors(&entry.meta);
                g.slot_glyph_button_owned(
                    id,
                    &arg,
                    &tooltip,
                    glyph,
                    POPOVER_BUTTON_SIZE,
                    POPOVER_BUTTON_RADIUS,
                    bg,
                    click,
                )
            }
            Some(icon) => {
                let color = match (disabled, entry.meta["dangerous"].as_bool() == Some(true)) {
                    (true, _) => json!({ "color": "muted" }),
                    (false, true) => json!({ "color": "danger" }),
                    (false, false) => entry.meta.clone(),
                };
                let (color, hover, bg) = Gpui::slot_icon_colors(&color);
                let glyph = g.hover_icon(icon, POPOVER_ICON_SIZE, color, hover);
                width += POPOVER_BUTTON_SIZE;
                g.slot_glyph_button_owned(
                    id,
                    &arg,
                    &tooltip,
                    glyph,
                    POPOVER_BUTTON_SIZE,
                    POPOVER_BUTTON_RADIUS,
                    bg,
                    click,
                )
            }
            None => {
                let label = short_label(entry, 16);
                width += 24.0 + 7.0 * label.chars().count() as f32;
                let variant = Gpui::slot_button_variant(&entry.meta);
                g.button_for_icon_owned(g.div(), id, &arg, &label, variant, 0, None, click)
            }
        };
        if disabled {
            button = g.style(button, |style| {
                style.put(style.layout.opacity, 1u32);
                style.put(style.layout.opacity + 4, 0.5f32);
            });
        } else {
            button = g.attach_right_click_owned(g.child(g.div(), button), &arg, on_message_slot_right_click);
        }
        if entry.meta["tooltipEvents"].as_bool() == Some(true) {
            let key = fnv1a_64(FNV1A_64_OFFSET, id.as_bytes());
            let mut tooltips = POPOVER_TOOLTIPS.lock().unwrap_or_else(|error| error.into_inner());
            tooltips.1.insert(key, arg);
            drop(tooltips);
            button = g.attach_hover_id(button, key, &POPOVER_HOVERED, on_popover_tooltip);
        }
        track = g.child(track, button);
    }
    if actions.is_empty() && !reactions.is_empty() {
        track = g.child(track, popover_divider(g));
        width += POPOVER_SEPARATOR_WIDTH;
    }
    let visible = width.min(POPOVER_MOST_VISIBLE);
    let overflow = width - visible;
    let scroller = g.scroll_box(
        POPOVER_SCROLL,
        None,
        None,
        Some(visible),
        false,
        g.child(g.div(), track),
    );
    let scroller = g.style(scroller, |style| style.put(style.layout.overflow, [3u8, 2u8]));
    if overflow <= 0.0 {
        return scroller;
    }
    POPOVER_VISIBLE.store(visible.to_bits(), Ordering::Relaxed);
    let scale = gpui::zoom();
    let low = -overflow * scale;
    let offset = g.scroll_x(POPOVER_SCROLL, |x| {
        if POPOVER_SCROLLED_FOR.swap(row.message, Ordering::Relaxed) != row.message {
            *x = low;
            POPOVER_GLIDE.take();
        }
        // A wheel scroll moves the offset away from the last glided value and ends the glide.
        if let Some((from, step, started, last)) = POPOVER_GLIDE.take()
            && (*x - last).abs() < 0.5
        {
            let running;
            (*x, running) = popover_glide(from, step, low, started.elapsed().as_secs_f32());
            if running {
                POPOVER_GLIDE.set(Some((from, step, started, *x)));
                request_redraw();
            }
        }
        *x = x.clamp(low, 0.0);
        *x / scale
    });
    let mut bar = g.style(g.flex(g.div()), |style| style.put(style.layout.align_items, 4u8));
    bar = g.child(bar, scroller);
    let Some(offset) = offset else { return bar };
    for (direction, icon, side, shown) in [
        ("left", "icons/ChevronSmallLeft.svg", 24, offset < -0.5),
        ("right", "icons/ChevronSmallRight.svg", 8, offset > 0.5 - overflow),
    ] {
        if !shown {
            continue;
        }
        let arrow = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 0.0);
            style.px::<1>(style.layout.inset + side, 0.0);
            style.px::<1>(style.layout.size, POPOVER_ARROW_WIDTH);
            style.px::<1>(style.layout.size + 8, POPOVER_BUTTON_SIZE);
            style.put(style.layout.align_items, 4u8);
            style.put(style.layout.justify_content, 4u8);
            style.background(
                g.theme_color("background-surface-higher")
                    .unwrap_or([0.62, 0.07, 0.16, 1.0]),
            );
        });
        let (color, hover, _) = Gpui::slot_icon_colors(&serde_json::Value::Null);
        let arrow = g.child(arrow, g.hover_icon(icon, POPOVER_ICON_SIZE, color, hover));
        bar = g.child(
            bar,
            g.attach_left_click(g.block_mouse(arrow), direction, on_popover_scroll),
        );
    }
    bar
}

fn ignore_popover_click(_: &str) {}

fn on_popover_scroll(direction: &'static str, app: *mut c_void) {
    let visible = f32::from_bits(POPOVER_VISIBLE.load(Ordering::Relaxed));
    let step = if direction == "left" { 0.75 } else { -0.75 } * visible * gpui::zoom();
    if let Some(x) = Gpui.scroll_x(POPOVER_SCROLL, |x| *x) {
        POPOVER_GLIDE.set(Some((x, step, Instant::now(), x)));
    }
    redraw_accessories(app);
}

fn popover_glide(from: f32, step: f32, low: f32, elapsed: f32) -> (f32, bool) {
    let to = (from + step).clamp(low, 0.0);
    let progress = (elapsed / POPOVER_GLIDE_SECONDS).clamp(0.0, 1.0);
    (from + (to - from) * (1.0 - (1.0 - progress).powi(3)), progress < 1.0)
}

fn on_popover_tooltip(key: u64, entered: bool, _app: *mut c_void) {
    let mut tooltips = POPOVER_TOOLTIPS.lock().unwrap_or_else(|error| error.into_inner());
    let (shown, args) = &mut *tooltips;
    // A move straight from one button to the next can enter the next one before it leaves the first.
    let hide = (*shown != 0 && (entered || *shown == key)).then(|| std::mem::take(shown));
    if entered {
        *shown = key;
    }
    let events: Vec<_> = [(hide, false), (entered.then_some(key), true)]
        .into_iter()
        .filter_map(|(key, shown)| Some((args.get(&key?)?.clone(), shown)))
        .collect();
    drop(tooltips);
    for (arg, shown) in events {
        if let Some(mut payload) = slot_payload(&arg) {
            payload["shown"] = json!(shown);
            crate::bridge::dispatch_event("equicord:extension-tooltip", payload);
        }
    }
}

struct RowRenderGuard(bool);

impl Drop for RowRenderGuard {
    fn drop(&mut self) {
        RENDERING_ROW.set((0, 0));
        if self.0 {
            DELETED_TEXT_OVERRIDE.set(false);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
unsafe extern "C-unwind" fn eq_message_row_render_wrapper(
    out: *mut [u64; 4],
    args: *const [usize; 8],
    stack: *const [usize; STACK_ARGUMENTS],
) {
    // SAFETY: the hook stub passes valid pointers to its saved register and stack argument blocks.
    let saved = unsafe { *args };
    let stack = unsafe { *stack };
    let row_self = saved[0] as *const u8;
    let did_override = eq_message_row_pre(row_self);
    let override_guard = RowRenderGuard(did_override);
    let tramp = MESSAGE_ROW_TRAMP.load(Ordering::Acquire);
    // SAFETY: `tramp` is Phoenix's `MessageRow::render` (`x0..x7`, at most `STACK_ARGUMENTS` stack
    // words, `x8` sret). The call keeps a CFI frame, so unwinds drop `override_guard` cleanly.
    let render = || unsafe { eq_message_row_call(tramp, out.cast(), &saved, &stack) };
    let (_, native_placed) = native_accessories::during_row(row_self, render);
    drop(override_guard);
    eq_message_row_post(out, row_self, native_placed);
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_message_row_entry();
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C-unwind" {
    fn eq_message_row_call(
        target: usize,
        out: *mut u8,
        args: *const [usize; 8],
        stack: *const [usize; STACK_ARGUMENTS],
    ) -> usize;
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {entry}",
    ".p2align 2",
    "{entry}:",
    "    .cfi_startproc",
    "    stp x29, x30, [sp, #-80]!",
    "    .cfi_def_cfa_offset 80",
    "    .cfi_offset x29, -80",
    "    .cfi_offset x30, -72",
    "    mov x29, sp",
    "    .cfi_def_cfa_register x29",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    mov x0, x8",
    "    add x1, sp, #16",
    "    add x2, sp, #80",
    "    bl {wrapper}",
    "    ldp x29, x30, [sp], #80",
    "    .cfi_def_cfa sp, 0",
    "    .cfi_restore x30",
    "    .cfi_restore x29",
    "    ret",
    "    .cfi_endproc",
    ".globl {call}",
    ".p2align 2",
    "{call}:",
    "    .cfi_startproc",
    "    stp x29, x30, [sp, #-16]!",
    "    .cfi_def_cfa_offset 16",
    "    .cfi_offset x29, -16",
    "    .cfi_offset x30, -8",
    "    mov x29, sp",
    "    .cfi_def_cfa_register x29",
    "    ldp x9, x10, [x3]",
    "    stp x9, x10, [sp, #-16]!",
    "    mov x16, x0",
    "    mov x8, x1",
    "    mov x17, x2",
    "    ldp x0, x1, [x17]",
    "    ldp x2, x3, [x17, #16]",
    "    ldp x4, x5, [x17, #32]",
    "    ldp x6, x7, [x17, #48]",
    "    blr x16",
    "    mov sp, x29",
    "    ldp x29, x30, [sp], #16",
    "    .cfi_def_cfa sp, 0",
    "    .cfi_restore x30",
    "    .cfi_restore x29",
    "    ret",
    "    .cfi_endproc",
    entry = sym eq_message_row_entry,
    call = sym eq_message_row_call,
    wrapper = sym eq_message_row_render_wrapper,
);

const ARGUMENTS: usize = 10;
const STACK_ARGUMENTS: usize = 2;
const THEME_ARGUMENTS: usize = 3;

fn render_argument_count(image: &Image, target: usize) -> Result<usize, crate::utils::arguments::Refusal> {
    use crate::utils::arguments::{Refusal, forwards};
    match forwards(image, target, ARGUMENTS) {
        Ok(()) => Ok(ARGUMENTS),
        Err(Refusal::Fewer { .. }) => Ok(9),
        Err(err) => Err(err),
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! render_detour {
    ($name:ident, $($arg:ident: $ty:ty),+) => {
        #[allow(clippy::too_many_arguments)]
        extern "C-unwind" fn $name(out: *mut [u64; 4], row_self: *const u8, $($arg: $ty),+) -> *mut [u64; 4] {
            type Render = extern "C-unwind" fn(*mut [u64; 4], *const u8, $($ty),+) -> *mut [u64; 4];
            // SAFETY: the matching trampoline is set before this entry is patched.
            let original: Render = unsafe { core::mem::transmute(MESSAGE_ROW_TRAMP.load(Ordering::Acquire)) };
            let override_guard = RowRenderGuard(eq_message_row_pre(row_self));
            #[cfg(windows)]
            // SAFETY: the locator verifies that argument five points to the live row descriptor.
            let pane = unsafe { spoiler_pane::owner_for_row([$($arg),+][2]) };
            #[cfg(all(windows, target_arch = "x86_64"))]
            link_tooltips::remember_row(row_self, [$($arg),+][2]);
            let (ret, native_placed) = native_accessories::during_row(row_self, || original(out, row_self, $($arg),+));
            drop(override_guard);
            eq_message_row_post(out, row_self, native_placed, #[cfg(windows)] pane);
            ret
        }
    };
}

#[cfg(target_arch = "x86_64")]
render_detour!(render_nine, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize, a7: usize, a8: usize);
#[cfg(target_arch = "x86_64")]
render_detour!(render_ten, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize, a7: usize, a8: usize, a9: usize);

fn hookable(image: &Image, target: usize) -> Result<(), String> {
    use crate::utils::arguments::{Refusal, forwards};
    if image.arm64 {
        return match forwards(image, target, 8 + STACK_ARGUMENTS) {
            Ok(()) | Err(Refusal::Fewer { .. }) => Ok(()),
            Err(refusal) => Err(refusal.describe("message_row: MessageRow::render")),
        };
    }
    render_argument_count(image, target)
        .map(|_| ())
        .map_err(|refusal| refusal.describe("message_row: MessageRow::render"))
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_message_row_render(image) {
        Ok(t) => t,
        Err(err) => return format!("message_row: {err}"),
    };
    match locate_row_fields(image, target) {
        Ok(fields) => {
            ROW_MSG_ARC_OFFSET.store(fields.message, Ordering::Relaxed);
            MSG_ID_OFFSET.store(fields.id, Ordering::Relaxed);
            if let Ok(offset) = locate_row_content_offset(image, target, fields) {
                MSG_CONTENT_OFFSET.store(offset, Ordering::Relaxed);
            }
        }
        Err(err) => return format!("message_row: {err}"),
    }
    if let Err(refusal) = hookable(image, target) {
        return refusal;
    }
    #[cfg(target_arch = "aarch64")]
    let entry = eq_message_row_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let entry = if render_argument_count(image, target).ok() == Some(10) {
        render_ten as *const () as usize
    } else {
        render_nine as *const () as usize
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    let row_context = spoiler_pane::context_argument(image, target).is_some();
    // SAFETY: `target` is Phoenix's `MessageRow::render` (sret `AnyElement`, at most two stack words on
    // arm64, at most ten arguments on x86_64, checked above); the entry forwards every argument.
    let hook = match unsafe { Hook::install(target, entry, &MESSAGE_ROW_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("message_row: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    let mut msg = format!("message_row: hooked MessageRow::render at {:#x}", target - image.base);
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(movement) = press::install(image) {
        if let Err(error) = selection::install(image, target, movement) {
            msg.push_str(&format!(" (+ selected text unavailable: {error})"));
        }
    } else {
        msg.push_str(" (+ message clicks unavailable: native selection threshold)");
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match mentions::install(image) {
        Ok(()) => msg.push_str(" (+ user mentions)"),
        Err(err) => msg.push_str(&format!(" (+ user mentions unavailable: {err})")),
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match mention_avatars::input::install(image) {
        Ok(()) => msg.push_str(" (+ input mention avatars)"),
        Err(err) => msg.push_str(&format!(" (+ input mention avatars unavailable: {err})")),
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match spoilers::install(image, row_context) {
        Ok(actions) => {
            msg.push_str(" (+ spoiler reveals)");
            match code_tokens::install(image, actions.builders[1]) {
                Ok(()) => msg.push_str(" (+ fenced code tokens)"),
                Err(err) => msg.push_str(&format!(" (+ fenced code tokens unavailable: {err})")),
            }
            match shortcuts::install(image, &actions) {
                Ok(()) => msg.push_str(" (+ spoiler shortcuts)"),
                Err(err) => msg.push_str(&format!(" (+ spoiler shortcuts unavailable: {err})")),
            }
        }
        Err(err) => msg.push_str(&format!(" (+ spoiler reveals unavailable: {err})")),
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match markdown_syntax::install(image) {
        Ok(()) => msg.push_str(" (+ plugin markdown syntax)"),
        Err(err) => msg.push_str(&format!(" (+ plugin markdown syntax unavailable: {err})")),
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    match link_tooltips::install(image) {
        Ok(()) => msg.push_str(" (+ inline message link tooltips)"),
        Err(err) => msg.push_str(&format!(" (+ inline message link tooltips unavailable: {err})")),
    }
    match native_accessories::install(image) {
        Ok(()) => {
            msg.push_str(" (+ native accessories)");
            match header::install(image) {
                Ok(()) => msg.push_str(" (+ header decorations)"),
                Err(err) => msg.push_str(&format!(" (+ header decorations unavailable: {err})")),
            }
        }
        Err(err) => msg.push_str(&format!(" (+ native accessories unavailable: {err})")),
    }
    let theme = locate_message_row_theme_resolve(image, target).ok().filter(|theme_t| {
        image.arm64 || crate::utils::arguments::forwards(image, theme_t.addr, THEME_ARGUMENTS).is_ok()
    });
    if let Some(theme_t) = theme {
        ROW_THEME_PALETTE_OFF.store(theme_t.palette_off, Ordering::Relaxed);
        ROW_THEME_SECONDARY_OFF.store(theme_t.secondary_off, Ordering::Relaxed);
        ROW_THEME_FLAG1_OFF.store(theme_t.flag1_off, Ordering::Relaxed);
        ROW_THEME_SIZE.store(theme_t.rcbox_size, Ordering::Relaxed);
        // SAFETY: `theme_t.addr` takes `(&Rc<MessageRowTheme>, u8, u8)` in the first three argument registers and returns the `Rc`.
        if let Ok(th) = unsafe {
            Hook::install(
                theme_t.addr,
                eq_message_row_theme_detour as *const () as usize,
                &ROW_THEME_TRAMP,
            )
        } {
            std::mem::forget(th);
            msg.push_str(&format!(
                " (+ theme_resolve={:#x}, pal=+{:#x}, flag=+{:#x})",
                theme_t.addr - image.base,
                theme_t.palette_off,
                theme_t.flag1_off
            ));
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Address, Offset, Pins, Size};

    #[test]
    fn hidden_bar_text_uses_plugin_labels_and_falls_back_to_english() {
        let mut ov = crate::api::state::MessageRowOverride::default();
        assert_eq!(deleted_label(&ov), "Deleted message");
        assert_eq!(
            keyword_texts(&ov),
            ("1 blocked message".into(), "\u{2014} Show message".into())
        );
        assert_eq!(media_texts(&ov).0, "Media Hidden");
        assert!(media_texts(&ov).1.starts_with("Attachments and embeds"));
        assert_eq!(reveal_text(None, true), "Click to reveal message");
        assert_eq!(reveal_text(Some(String::new()), false), "Hover to reveal message");

        ov.collapsed_label = Some("Gel\u{f6}scht".into());
        ov.keyword_label = Some("1 blockierte Nachricht".into());
        ov.keyword_action = Some("Nachricht anzeigen".into());
        ov.media_title = Some("Medien ausgeblendet".into());
        ov.media_body = Some("Lokal ausgeblendet.".into());
        assert_eq!(deleted_label(&ov), "Gel\u{f6}scht");
        assert_eq!(
            keyword_texts(&ov),
            ("1 blockierte Nachricht".into(), "\u{2014} Nachricht anzeigen".into())
        );
        assert_eq!(
            media_texts(&ov),
            ("Medien ausgeblendet".into(), "Lokal ausgeblendet.".into())
        );
        ov.content = Some("Replacement".into());
        assert_eq!(media_texts(&ov).1, "Replacement");
        assert_eq!(reveal_text(Some("Anzeigen".into()), true), "Anzeigen");

        ov.keyword_collapsed = true;
        assert_eq!(bar_tooltip(&ov, "icons/ChevronSmallRight.svg"), "Nachricht anzeigen");
    }

    #[test]
    fn bar_tooltips_use_the_plugin_locale_and_fall_back_to_english() {
        let mut ov = crate::api::state::MessageRowOverride::default();
        assert_eq!(bar_tooltip(&ov, "icons/ChevronSmallRight.svg"), "Show");
        assert_eq!(bar_tooltip(&ov, "icons/ChevronSmallUp.svg"), "Collapse");
        ov.collapsed_show_label = Some("Anzeigen".into());
        ov.collapsed_hide_label = Some("Einklappen".into());
        assert_eq!(bar_tooltip(&ov, "icons/ChevronSmallRight.svg"), "Anzeigen");
        assert_eq!(bar_tooltip(&ov, "icons/ChevronSmallUp.svg"), "Einklappen");
    }

    #[test]
    fn user_mentions_require_an_installed_native_setter() {
        // Offline locator tests have no live render call to attach to.
        assert!(!user_mentions_available(false));
        assert!(!user_mentions_available(true));
        assert!(!mention_avatars_available());
        assert!(!input_avatars_available());
        assert!(!role_mention_icons_available());
    }

    #[test]
    fn spoiler_shortcuts_require_the_live_query_and_action_hooks() {
        assert!(!spoiler_shortcuts_available());
    }

    #[test]
    fn inline_link_tooltips_require_the_native_setter_and_allocator() {
        assert!(!message_link_tooltips_available());
    }

    #[test]
    fn inline_text_requires_the_host_and_both_plain_text_calls() {
        assert!(!inline_text_styles_available());
    }

    #[test]
    fn popover_glide_eases_out_and_stops_at_both_ends() {
        assert_eq!(popover_glide(-100.0, 60.0, -300.0, 0.0), (-100.0, true));
        let (half, running) = popover_glide(-100.0, 60.0, -300.0, POPOVER_GLIDE_SECONDS / 2.0);
        assert!(running && half > -70.0 && half < -40.0);
        assert_eq!(
            popover_glide(-100.0, 60.0, -300.0, POPOVER_GLIDE_SECONDS),
            (-40.0, false)
        );
        assert_eq!(popover_glide(-20.0, 60.0, -300.0, 1.0), (0.0, false));
        assert_eq!(popover_glide(-280.0, -60.0, -300.0, 1.0), (-300.0, false));
    }

    #[test]
    fn cached_row_views_roll_over_and_coalesce_without_a_listener() {
        let mut views = RowViews::default();
        let count = ROW_ID_SLOTS as u64;
        for id in 1..=count * 3 {
            views.remember(id);
            views.remember(id);
        }
        let pending = views.current.union(&views.previous).copied().collect::<BTreeSet<_>>();
        assert!(pending.len() <= ROW_ID_SLOTS * 2);
        assert!(!pending.contains(&1));
        assert!((count * 2 + 1..=count * 3).all(|id| pending.contains(&id)));
    }

    #[test]
    fn rendered_rows_keep_full_snowflakes_with_equal_low_bits_in_separate_places() {
        let mut rows = RenderedRows::default();
        let first = 1_400_000_000_000_000_000;
        let second = 1_400_000_000_004_194_304;
        let main = 300_000_000_000_000_001;
        let side = 300_000_000_000_000_002;
        rows.remember(main, first);
        rows.remember(side, second);
        rows.remember(main, first);
        assert_eq!(rows.slot(main, first), Some(0));
        assert_eq!(rows.slot(side, second), Some(1));
        assert_eq!(rows.slot(main, second), None);
        assert_eq!(rows.slot(side, first), None);
        assert_eq!(rows.order.len(), 2);
    }

    #[test]
    fn rendered_rows_reuse_only_the_oldest_place_at_capacity() {
        let mut rows = RenderedRows::default();
        rows.remember(0, 1);
        rows.remember(1, 0);
        for id in 1..=ROW_ID_SLOTS as u64 + 1 {
            rows.remember(7, id);
        }
        assert_eq!(rows.slot(7, 1), None);
        assert_eq!(rows.slot(7, 2), Some(1));
        assert_eq!(rows.slot(7, ROW_ID_SLOTS as u64 + 1), Some(0));
        assert_eq!(rows.by_message.len(), ROW_ID_SLOTS);
    }

    #[test]
    fn a_slot_click_uses_only_the_ids_captured_by_its_own_row() {
        let row = |message| RowIds {
            message,
            channel: 7,
            author: 848_339_671_629_299_742,
        };
        let entry = entry("message_decoration", "", "pin", serde_json::Value::Null);
        let first = slot_arg(RowKind::Decoration, &entry, row(5));
        let payload = slot_payload(&first).unwrap();
        assert_eq!(payload["messageId"], "5");
        assert_eq!(payload["channelId"], "7");
        assert_eq!(payload["userId"], "848339671629299742");
        assert_eq!(payload["owner"], "TestPlugin");
        assert!(payload.get("target").is_none());
        let mut popover = slot_arg(RowKind::Popover, &entry, row(5));
        popover.push_str("\x1fnobody");
        assert_eq!(slot_payload(&popover).unwrap()["target"], "nobody");
        assert_eq!(slot_payload("message_decoration\x1fTestPlugin\x1fpin\x1f5"), None);
        assert_eq!(slot_payload(&slot_arg(RowKind::Popover, &entry, row(0))), None);
    }

    #[test]
    fn a_message_row_has_a_place_for_every_control_below_the_cap() {
        assert!((0..MOST_NODE_CONTROLS).all(|control| node_control_id(0, control).is_some()));
        assert!((0..MOST_NODE_CONTROLS).all(|control| node_control_id(ROW_ID_SLOTS - 1, control).is_some()));
        assert_eq!(node_control_id(0, MOST_NODE_CONTROLS), None);
        assert_eq!(node_control_id(ROW_ID_SLOTS, 0), None);
    }

    #[test]
    fn a_songlink_node_with_21_buttons_per_song_for_three_songs_fits_one_row() {
        let button = serde_json::json!({ "type": "button", "label": "nobody", "action": "open" });
        let card = serde_json::json!({ "type": "card", "children": [{ "type": "row", "children": vec![button; 21] }] });
        let node = serde_json::json!({ "type": "stack", "children": [card.clone(), card.clone(), card] });
        fn controls(node: &serde_json::Value) -> usize {
            let own = usize::from(matches!(node["type"].as_str(), Some("button" | "switch")));
            own + node["children"]
                .as_array()
                .into_iter()
                .flatten()
                .map(controls)
                .sum::<usize>()
        }
        let count = controls(&node);
        assert_eq!(count, 63);
        assert!((0..count).all(|control| node_control_id(5, control).is_some()));
    }

    #[test]
    fn every_row_button_has_one_id_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for (at, kind) in ROW_KINDS.into_iter().enumerate() {
            assert_eq!(kind as usize, at, "ROW_KINDS follows the declaration order");
            for index in 0..kind.most() {
                for row_slot in [0, 5, ROW_ID_SLOTS - 1] {
                    let id = row_button_id(kind, index, row_slot).unwrap();
                    assert!(core::ptr::eq(id, row_button_id(kind, index, row_slot).unwrap()));
                    assert!(seen.insert(id), "{id} was given twice");
                }
            }
            assert_eq!(row_button_id(kind, kind.most(), 0), None);
        }
        assert_eq!(row_button_id(RowKind::Popover, 0, ROW_ID_SLOTS), None);
        assert_eq!(
            row_button_id(RowKind::NicknameIcon, 3, 5),
            Some("nickname_icon\x1f3\x1f5")
        );
    }

    fn entry(slot: &str, target: &str, id: &str, meta: serde_json::Value) -> ExtensionEntry {
        ExtensionEntry {
            slot: slot.to_owned(),
            target: target.to_owned(),
            id: id.to_owned(),
            owner: "TestPlugin".to_owned(),
            meta,
            hidden: false,
        }
    }

    #[test]
    fn a_row_click_comes_back_from_its_listener_words_unchanged() {
        let with_channel = RowClick {
            message: MessageId(1234),
            channel: NonZeroU64::new(5678).map(ChannelId),
        };
        assert_eq!(with_channel.words(), [1234, 5678]);
        assert_eq!(RowClick::from_words([1234, 5678]), with_channel);
        let without_channel = RowClick {
            message: MessageId(1234),
            channel: None,
        };
        assert_eq!(without_channel.words(), [1234, 0]);
        assert_eq!(RowClick::from_words([1234, 0]), without_channel);
    }

    #[test]
    fn reaction_ids_match_unicode_custom_and_burst_pills_only() {
        assert_eq!(super::reaction_identity("42-💔:n"), Some((42, "💔", false)));
        assert_eq!(super::reaction_identity("42-qa:44-b"), Some((42, "qa:44", true)));
        assert_eq!(super::reaction_identity("add-42"), None);
        assert_eq!(super::reaction_identity("42-qa:44"), None);
    }

    #[test]
    fn edit_history_click_names_the_message_and_its_channel() {
        assert_eq!(
            edit_history_payload(RowClick::of_row(MessageId(1234), 5678)),
            json!({
                "slot": "message_edit_history",
                "owner": "MessageLogger",
                "id": "open-history-modal",
                "messageId": "1234",
                "channelId": "5678",
            })
        );
        assert_eq!(
            edit_history_payload(RowClick::of_row(MessageId(1234), 0)),
            json!({
                "slot": "message_edit_history",
                "owner": "MessageLogger",
                "id": "open-history-modal",
                "messageId": "1234",
            })
        );
        assert_eq!(
            edit_history_payload(RowClick::of_row(MessageId(1_300_000_000_000_000_001), 0)),
            json!({
                "slot": "message_edit_history",
                "owner": "MessageLogger",
                "id": "open-history-modal",
                "messageId": "1300000000000000001",
            })
        );
        assert_eq!(
            edit_history_payload(RowClick::of_row(
                MessageId(1_300_000_000_000_000_001),
                1_300_000_000_000_000_003
            )),
            json!({
                "slot": "message_edit_history",
                "owner": "MessageLogger",
                "id": "open-history-modal",
                "messageId": "1300000000000000001",
                "channelId": "1300000000000000003",
            })
        );
    }

    #[test]
    fn filters_message_row_entries_by_target_and_snowflake() {
        let m1 = "123456789012345678";
        let m2 = "987654321098765432";
        let ch = "222222222222222222";
        let author = "333333333333333333";

        // Unscoped global decorations/nickname_icons/accessories MUST NOT spam every message row
        let global_dec = entry("message_decoration", "", "pin-icon", json!({}));
        assert!(!entry_matches_row(&global_dec, m1, ch, author));
        assert!(!entry_matches_row(&global_dec, m2, ch, author));

        let global_nick = entry("nickname_icon", "", "platform", json!({}));
        assert!(!entry_matches_row(&global_nick, m1, ch, author));

        let global_acc = entry("message_accessory", "", "global-spam", json!({}));
        assert!(!entry_matches_row(&global_acc, m1, ch, author));

        // Unscoped `message_popover` buttons still appear on hovered message rows
        let global_pop = entry("message_popover", "", "view-raw", json!({}));
        assert!(entry_matches_row(&global_pop, m1, ch, author));

        // Explicit meta.authorId matches ONLY that author's rows
        let author_scoped = entry("nickname_icon", "", "platform", json!({ "authorId": author }));
        assert!(entry_matches_row(&author_scoped, m1, ch, author));
        assert!(!entry_matches_row(&author_scoped, m1, ch, "444444444444444444"));

        // Explicit target=messageId matches ONLY that message row
        let targeted = entry("message_accessory", m1, "zip-preview", json!({}));
        assert!(entry_matches_row(&targeted, m1, ch, author));
        assert!(!entry_matches_row(&targeted, m2, ch, author));

        // Trailing snowflake in id (e.g. `songlink-<msgId>`) matches ONLY that message row
        let id_scoped = entry("message_accessory", "", &format!("songlink-{m1}"), json!({}));
        assert!(entry_matches_row(&id_scoped, m1, ch, author));
        assert!(!entry_matches_row(&id_scoped, m2, ch, author));

        // Explicit target=authorId (`nickname_icon`) matches ONLY that author's rows
        let nick = entry("nickname_icon", author, "owner-crown", json!({}));
        assert!(entry_matches_row(&nick, m1, ch, author));
        assert!(!entry_matches_row(&nick, m1, ch, "444444444444444444"));

        // Explicit meta.messageId matches ONLY that message row
        let meta_scoped = entry("message_accessory", "", "custom", json!({ "messageId": m2 }));
        assert!(!entry_matches_row(&meta_scoped, m1, ch, author));
        assert!(entry_matches_row(&meta_scoped, m2, ch, author));

        // Explicit target=channelId matches messages in that channel only
        let ch_scoped = entry("message_accessory", ch, "phantom", json!({}));
        assert!(entry_matches_row(&ch_scoped, m1, ch, author));
        assert!(!entry_matches_row(&ch_scoped, m1, "555555555555555555", author));
    }

    #[test]
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn locates_native_accessory_builder_after_sticker_render() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let row = locate_message_row_render(&image).expect("message row");
        let builder = native_accessories::locate(&image, row).expect("message accessory builder");
        assert!(matches!(builder.arguments, 7 | 12), "{builder:?}");
        let label =
            native_accessories::locate_sticker_label(&image, builder).expect("native sticker accessibility label");
        assert!(label.call_site > builder.target);
    }

    #[test]
    fn accessory_positions_follow_splice_order_across_existing_children() {
        let mut order = vec!["attachment", "embed", "sticker"];
        for (name, position) in [
            ("append", None),
            ("first", Some(0.0)),
            ("before-last", Some(-1.0)),
            ("after-attachment", Some(2.0)),
            ("last", Some(99.0)),
        ] {
            order.insert(accessory_index(order.len(), position), name);
        }
        assert_eq!(
            order,
            [
                "first",
                "attachment",
                "after-attachment",
                "embed",
                "sticker",
                "before-last",
                "append",
                "last"
            ],
        );
    }

    #[test]
    fn an_empty_accessory_counts_for_subsequent_positions() {
        let mut children = vec![Some("attachment"), Some("embed")];
        for (position, child) in [(0.0, None), (1.0, Some("first")), (3.0, Some("second"))] {
            children.insert(accessory_index(children.len(), Some(position)), child);
        }
        assert_eq!(
            children.into_iter().flatten().collect::<Vec<_>>(),
            ["first", "attachment", "second", "embed"],
        );
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn the_arm64_row_call_passes_eight_registers_two_stack_words_and_the_sret() {
        #[repr(C)]
        struct Big([usize; 5]);

        #[allow(clippy::too_many_arguments)]
        extern "C-unwind" fn render(
            a0: usize,
            a1: usize,
            a2: usize,
            a3: usize,
            a4: usize,
            a5: usize,
            a6: usize,
            a7: usize,
            s0: usize,
            s1: usize,
        ) -> Big {
            Big([a0 + a7, a1 + a6, a2 + a5, a3 + a4, s0 * 10 + s1])
        }

        let mut out = std::mem::MaybeUninit::<Big>::uninit();
        // SAFETY: `render` takes eight register arguments and two stack words and fills `out` through x8.
        let out = unsafe {
            eq_message_row_call(
                render as *const () as usize,
                out.as_mut_ptr().cast(),
                &[1, 2, 3, 4, 5, 6, 7, 8],
                &[3, 4],
            );
            out.assume_init()
        };
        assert_eq!(out.0, [9, 9, 9, 9, 34]);
    }

    #[test]
    fn locates_message_row_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_mem, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let target = locate_message_row_render(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let fields = locate_row_fields(&image, target).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "message_row");
            pins.address("render", target);
            pins.pin("message_offset", Offset(fields.message));
            pins.pin("id_offset", Offset(fields.id));
            assert_eq!(hookable(&image, target), Ok(()), "{variable}");
            locate_row_content_offset(&image, target, fields).unwrap_or_else(|err| panic!("{variable}: {err}"));
        }
    }

    #[test]
    fn locates_message_row_theme() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_mem, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let target = locate_message_row_render(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let found = locate_message_row_theme_resolve(&image, target).ok();
            let mut pins = Pins::open(&image, "message_row_theme");
            pins.pin("with_flags", found.map(|theme| Address(theme.addr - image.base)));
            pins.pin("palette_offset", found.map(|theme| Offset(theme.palette_off)));
            pins.pin("flag_offset", found.map(|theme| Offset(theme.flag1_off)));
            if image.arm64 {
                pins.pin("rcbox_size", found.map(|theme| Size(theme.rcbox_size)));
            }
            let Some(theme) = found.filter(|_| !image.arm64) else {
                continue;
            };
            assert_eq!(
                crate::utils::arguments::forwards(&image, theme.addr, THEME_ARGUMENTS),
                Ok(()),
                "{variable}"
            );
            let (from, to) = image.function_bounds(theme.addr).unwrap();
            let decode = |start: usize, end: usize| -> Vec<Instruction> {
                Decoder::with_ip(
                    64,
                    image.read(start, end - start).unwrap(),
                    start as u64,
                    DecoderOptions::NONE,
                )
                .into_iter()
                .collect()
            };
            let allocates_the_box = decode(from, to)
                .iter()
                .filter_map(|ins| gpui::call_target(&image, ins))
                .filter_map(|callee| image.function_bounds(callee))
                .any(|(start, end)| {
                    decode(start, end).iter().any(|ins| {
                        ins.mnemonic() == Mnemonic::Mov
                            && ins.op1_kind() == OpKind::Immediate32
                            && ins.immediate(1) == ROW_THEME_RCBOX_SIZE as u64
                    })
                });
            assert!(
                allocates_the_box,
                "{variable}: no callee allocates a {ROW_THEME_RCBOX_SIZE:#x} byte RcBox"
            );
        }
    }
}

thread_local! {
    static FILE_INDEX: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
pub(crate) fn next_file_scope() -> u64 {
    let index = FILE_INDEX.get();
    FILE_INDEX.set(index.wrapping_add(1));
    RENDERING_ROW.get().1.rotate_left(8) ^ index
}
