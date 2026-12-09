//! Live native Message Decorations (`equicord.ui.messageDecorations`) and
//! Message Accessories (`equicord.ui.messageAccessories`) injection hook.
//!
//! Hooks Phoenix's `MessageRow::render` (located uniquely via the intersection
//! of `"msg-flash-top"` and `"useMessageConversation"` — zero hex byte patterns).
//! When visible `message_decoration` and/or `message_accessory` entries exist
//! in `api::extensions`, wraps the rendered 32-byte `AnyElement` in a full-width
//! `flex_col` with a compact decoration badge bar above and an accessory strip
//! below the message row, both dispatching `equicord:extension-click` on click.

use core::ffi::c_void;
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static MESSAGE_ROW_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static ROW_SEQ: AtomicUsize = AtomicUsize::new(0);

const MAX_DECORATIONS: usize = 6;
const MAX_NICKNAME_ICONS: usize = 4;
const MAX_ACCESSORIES: usize = 4;
const ROW_ID_SLOTS: usize = 64;

#[cfg(target_arch = "aarch64")]
static ROW_MSG_IDS: [AtomicU64; ROW_ID_SLOTS] = [const { AtomicU64::new(0) }; ROW_ID_SLOTS];
#[cfg(target_arch = "aarch64")]
static ROW_CH_IDS: [AtomicU64; ROW_ID_SLOTS] = [const { AtomicU64::new(0) }; ROW_ID_SLOTS];
#[cfg(target_arch = "aarch64")]
static ROW_AUTHOR_IDS: [AtomicU64; ROW_ID_SLOTS] = [const { AtomicU64::new(0) }; ROW_ID_SLOTS];
static HOVERED_ROW_MSG_ID: AtomicU64 = AtomicU64::new(0);

/// Returns the snowflake of the `MessageRow` currently under the pointer, or `0` when none.
pub fn hovered_message_id() -> u64 {
    HOVERED_ROW_MSG_ID.load(Ordering::Acquire)
}

#[cfg(target_arch = "aarch64")]
fn on_row_hover_change(msg_id: u64, entered: bool, app: *mut c_void) {
    if entered && msg_id != 0 {
        let mut ch_id = 0u64;
        for idx in 0..ROW_ID_SLOTS {
            if ROW_MSG_IDS[idx].load(Ordering::Relaxed) == msg_id {
                ch_id = ROW_CH_IDS[idx].load(Ordering::Relaxed);
                break;
            }
        }
        let guild_id = crate::api::extensions::live_context().guild_id;
        crate::api::extensions::record_hovered_message(msg_id, ch_id, guild_id);
    }
    Gpui::notify_current_view(app);
}

// Offsets verified in Phoenix's `MessageRow::render` (`0x3ff4590` / `0x3ff5204`):
// `self + 0x7d0` -> `Arc<Message>`, `+ 0x1e8` -> `message_id`, `+ 0x1f0` -> `channel_id`.
#[cfg(target_arch = "aarch64")]
const ROW_MSG_ARC_OFFSET: usize = 0x7d0;
#[cfg(target_arch = "aarch64")]
const MSG_ID_OFFSET: usize = 0x1e8;
#[cfg(target_arch = "aarch64")]
const MSG_CHANNEL_ID_OFFSET: usize = 0x1f0;

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn intern(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Locate Phoenix's `MessageRow::render` via `"msg-flash-top"` ∩ `"useMessageConversation"`.
pub fn locate_message_row_render(image: &Image) -> Result<usize, String> {
    let flash = functions_referencing(image, b"msg-flash-top");
    let conv = functions_referencing(image, b"useMessageConversation");
    let hits: Vec<usize> = flash.intersection(&conv).copied().collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "MessageRow::render not unique ({} matches; flash={}, conv={})",
            hits.len(),
            flash.len(),
            conv.len()
        )),
    }
}

fn on_message_slot_click(arg: &'static str) {
    let mut parts = arg.split('\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let row_slot = parts.next().and_then(|s| s.parse::<usize>().ok());
    let ctx = crate::api::extensions::live_context();
    #[cfg(target_arch = "aarch64")]
    let (row_msg_id, row_ch_id, row_author_id) = match row_slot {
        Some(idx) if idx < ROW_ID_SLOTS => (
            ROW_MSG_IDS[idx].load(Ordering::Relaxed),
            ROW_CH_IDS[idx].load(Ordering::Relaxed),
            ROW_AUTHOR_IDS[idx].load(Ordering::Relaxed),
        ),
        _ => (0, 0, 0),
    };
    #[cfg(not(target_arch = "aarch64"))]
    let (row_msg_id, row_ch_id, row_author_id) = {
        let _ = row_slot;
        (0u64, 0u64, 0u64)
    };
    let msg_id = if row_msg_id != 0 { row_msg_id } else { ctx.message_id };
    let ch_id = if row_ch_id != 0 { row_ch_id } else { ctx.channel_id };
    let user_id = if row_author_id != 0 { row_author_id } else { ctx.user_id };
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if msg_id != 0 {
        payload["messageId"] = json!(msg_id.to_string());
    }
    if ch_id != 0 {
        payload["channelId"] = json!(ch_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    if user_id != 0 {
        payload["userId"] = json!(user_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

#[cfg(target_arch = "aarch64")]
fn on_message_slot_left_click(arg: &'static str, _app: *mut c_void) {
    on_message_slot_click(arg);
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn is_plausible_ptr(addr: usize) -> bool {
    addr >= 0x10000 && addr < 0x0001_0000_0000_0000 && (addr & 7) == 0
}

/// Wrap an `AnyElement` inside a collapsed 0x0 `overflow: Hidden` / `opacity: 0` `Div`
/// so GPUI retains ownership and drops its `Rc<ArenaCell>` cleanly instead of leaking it.
#[cfg(target_arch = "aarch64")]
fn hidden_wrapper(g: &Gpui, orig: [u64; 4]) -> gpui::Div {
    let wrap = g.style(g.div(), |style| {
        style.px::<2>(style.layout.size, 0.0);
        style.px::<2>(style.layout.min_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]); // Hidden
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, 0.0f32);
    });
    g.push_any(wrap, orig)
}

fn has_explicit_row_scope(entry: &crate::api::extensions::ExtensionEntry) -> bool {
    if !entry.target.trim().is_empty() {
        return true;
    }
    for key in ["messageId", "channelId", "authorId", "userId"] {
        if entry.meta[key].as_str().map(str::trim).is_some_and(|s| !s.is_empty()) {
            return true;
        }
    }
    crate::api::extensions::trailing_snowflake(&entry.id).is_some()
}

/// Determine whether a `message_decoration`, `message_accessory`, `nickname_icon`, or
/// `message_popover` entry applies to a specific rendered `MessageRow`.
///
/// `message_decoration`, `nickname_icon`, and `message_accessory` require explicit entity
/// scoping (`target`, `meta.messageId`, `meta.channelId`, `meta.authorId`/`userId`, or a
/// trailing snowflake ID) so unscoped global entries never spam every message row in chat.
fn entry_matches_row(
    entry: &crate::api::extensions::ExtensionEntry,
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
    if let Some(aid) = entry.meta["authorId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if row_author_id.is_empty() || aid != row_author_id {
            return false;
        }
    }
    crate::api::extensions::entry_matches_context(entry, row_msg_id, row_ch_id, "", row_author_id)
}

#[cfg(target_arch = "aarch64")]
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

fn short_label(entry: &crate::api::extensions::ExtensionEntry, max_chars: usize) -> String {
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

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_message_row_post(out: *mut [u64; 4], row_self: *const u8) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by `MessageRow::render`.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let all_decorations = crate::api::extensions::visible_for_slot("message_decoration");
    let all_nickname_icons = crate::api::extensions::visible_for_slot("nickname_icon");
    let all_accessories = crate::api::extensions::visible_for_slot("message_accessory");
    let all_popovers = crate::api::extensions::visible_for_slot("message_popover");

    // Extract this row's own message & channel snowflakes from `MessageRow` (`self + 0x7d0`).
    let mut row_msg_id = 0u64;
    let mut row_ch_id = 0u64;
    if is_plausible_ptr(row_self as usize) {
        // SAFETY: `row_self` is the live `&MessageRow` passed to `MessageRow::render`;
        // verify 8-byte alignment and canonical user-space address range before dereferencing.
        let msg_arc = unsafe { *(row_self.add(ROW_MSG_ARC_OFFSET).cast::<usize>()) };
        if is_plausible_ptr(msg_arc) {
            let msg_ptr = msg_arc as *const u8;
            let cand_msg = unsafe { *(msg_ptr.add(MSG_ID_OFFSET).cast::<u64>()) };
            let cand_ch = unsafe { *(msg_ptr.add(MSG_CHANNEL_ID_OFFSET).cast::<u64>()) };
            if crate::api::extensions::is_snowflake(cand_msg) {
                row_msg_id = cand_msg;
            }
            if crate::api::extensions::is_snowflake(cand_ch) {
                row_ch_id = cand_ch;
            }
        }
    }

    let msg_override = crate::api::state::message_override(row_msg_id);
    if let Some(ref ov) = msg_override {
        if ov.hidden {
            let g = Gpui;
            // Move `orig` into a zero-size hidden wrapper so GPUI drops its `Rc<ArenaCell>` cleanly.
            g.into_any(hidden_wrapper(&g, orig), out.cast());
            return;
        }
    }

    if all_decorations.is_empty()
        && all_nickname_icons.is_empty()
        && all_accessories.is_empty()
        && all_popovers.is_empty()
        && msg_override.is_none()
    {
        return;
    }

    let row_msg_str = if row_msg_id != 0 { row_msg_id.to_string() } else { String::new() };
    let row_ch_str = if row_ch_id != 0 { row_ch_id.to_string() } else { String::new() };
    let row_author_str = if row_msg_id != 0 && row_ch_id != 0 {
        crate::api::state::query("message", &row_ch_str, &row_msg_str)["author"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    let row_author_id = row_author_str.parse::<u64>().unwrap_or(0);

    let decorations: Vec<_> = all_decorations
        .into_iter()
        .filter(|e| entry_matches_row(e, &row_msg_str, &row_ch_str, &row_author_str))
        .collect();
    let nickname_icons: Vec<_> = all_nickname_icons
        .into_iter()
        .filter(|e| entry_matches_row(e, &row_msg_str, &row_ch_str, &row_author_str))
        .filter(|e| !decorations.iter().any(|d| d.owner == e.owner && d.id == e.id))
        .collect();
    let accessories: Vec<_> = all_accessories
        .into_iter()
        .filter(|e| entry_matches_row(e, &row_msg_str, &row_ch_str, &row_author_str))
        .collect();
    let popovers: Vec<_> = all_popovers
        .into_iter()
        .filter(|e| entry_matches_row(e, &row_msg_str, &row_ch_str, &row_author_str))
        .collect();
    if decorations.is_empty()
        && nickname_icons.is_empty()
        && accessories.is_empty()
        && popovers.is_empty()
        && msg_override.is_none()
    {
        return;
    }

    let row_slot = ROW_SEQ.fetch_add(1, Ordering::Relaxed) % ROW_ID_SLOTS;
    ROW_MSG_IDS[row_slot].store(row_msg_id, Ordering::Relaxed);
    ROW_CH_IDS[row_slot].store(row_ch_id, Ordering::Relaxed);
    ROW_AUTHOR_IDS[row_slot].store(row_author_id, Ordering::Relaxed);

    let g = Gpui;
    let has_flow_extras = !nickname_icons.is_empty()
        || !decorations.is_empty()
        || !accessories.is_empty()
        || msg_override.is_some();
    let mut outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        if has_flow_extras {
            style.px::<2>(style.layout.gap, 2.0);
        }
    });
    if !popovers.is_empty() && row_msg_id != 0 {
        outer = g.attach_hover_id(outer, row_msg_id, &HOVERED_ROW_MSG_ID, on_row_hover_change);
    }

    if !nickname_icons.is_empty() || !decorations.is_empty() {
        let right_aligned = nickname_icons.is_empty()
            && !decorations.is_empty()
            && decorations.iter().all(|d| d.owner == "PinIcon" || d.meta["align"].as_str() == Some("right"));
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
        for entry in nickname_icons.iter().take(MAX_NICKNAME_ICONS) {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let owner = intern(&entry.owner);
                let id = intern(&entry.id);
                let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                    &g,
                    "nickname_icon",
                    owner,
                    id,
                    &entry.meta["node"],
                );
                strip = g.child(strip, rendered);
                continue;
            }
            let arg = intern(&format!("nickname_icon\x1f{}\x1f{}\x1f{row_slot}", entry.owner, entry.id));
            let icon = g.valid_icon(&entry.meta).map(intern);
            let has_label = entry.meta["label"]
                .as_str()
                .or_else(|| entry.meta["text"].as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let icon_only = entry.meta["iconOnly"].as_bool().unwrap_or(!has_label)
                && entry.meta["showLabel"].as_bool() != Some(true);
            if let (Some(icon_path), true) = (icon, icon_only) {
                let tooltip = intern(&short_label(entry, 32));
                let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
                let btn = g.slot_icon_button(
                    arg,
                    tooltip,
                    icon_path,
                    20.0,
                    14.0,
                    4.0,
                    color,
                    hover,
                    bg,
                    on_message_slot_click,
                );
                strip = g.child(strip, btn);
            } else {
                let label = intern(&short_label(entry, 18));
                let variant = Gpui::slot_button_variant(&entry.meta);
                strip = g.button_for_icon(strip, arg, label, variant, 0, icon, on_message_slot_click);
            }
        }
        for entry in decorations.iter().take(MAX_DECORATIONS) {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let owner = intern(&entry.owner);
                let id = intern(&entry.id);
                let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                    &g,
                    "message_decoration",
                    owner,
                    id,
                    &entry.meta["node"],
                );
                strip = g.child(strip, rendered);
                continue;
            }
            let arg = intern(&format!("message_decoration\x1f{}\x1f{}\x1f{row_slot}", entry.owner, entry.id));
            let icon = g.valid_icon(&entry.meta).map(intern);
            let has_label = entry.meta["label"]
                .as_str()
                .or_else(|| entry.meta["text"].as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let icon_only = entry.meta["iconOnly"].as_bool().unwrap_or(!has_label)
                && entry.meta["showLabel"].as_bool() != Some(true);
            if let (Some(icon_path), true) = (icon, icon_only) {
                let tooltip = intern(&short_label(entry, 32));
                let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
                let btn = g.slot_icon_button(
                    arg,
                    tooltip,
                    icon_path,
                    22.0,
                    14.0,
                    4.0,
                    color,
                    hover,
                    bg,
                    on_message_slot_click,
                );
                strip = g.child(strip, btn);
            } else {
                let label = intern(&short_label(entry, 18));
                let variant = Gpui::slot_button_variant(&entry.meta);
                strip = g.button_for_icon(strip, arg, label, variant, 0, icon, on_message_slot_click);
            }
        }
        outer = g.child(outer, strip);
    }

    if let Some(ref ov) = msg_override {
        if ov.hide_media {
            // Render a compact "Media Hidden" replacement card instead of the original media-bearing row.
            let mut card = g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.px::<4>(style.layout.padding, 8.0);
                style.px::<1>(style.layout.padding + 24, 72.0);
                style.px::<2>(style.layout.gap, 8.0);
                style.put(style.layout.align_items, 4u8);
            });
            let text_card = g.card(2.0, 8.0, [0.64, 0.08, 0.16, 0.72], true);
            let text_card = g.child(
                text_card,
                g.text_block(
                    &gpui::SharedString::new("Media Hidden"),
                    &gpui::SharedString::new(
                        ov.content
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(intern)
                            .unwrap_or("Attachments and embeds hidden locally by HideMedia."),
                    ),
                ),
            );
            card = g.child(card, text_card);
            // Keep `orig` owned by a zero-size hidden wrapper so GPUI drops its `Rc<ArenaCell>`.
            outer = g.child(outer, hidden_wrapper(&g, orig));
            outer = g.child(outer, card);
        } else {
            outer = g.push_any(outer, orig);
            if ov.content.is_some() || ov.embed_title.is_some() || ov.embed_description.is_some() {
                let title = ov
                    .embed_title
                    .as_deref()
                    .or(ov.embed_url.as_deref())
                    .unwrap_or("Updated Message");
                let body = ov
                    .embed_description
                    .as_deref()
                    .or(ov.content.as_deref())
                    .unwrap_or("");
                let mut wrap = g.style(g.flex_col(g.flex(g.div())), |style| {
                    style.width(1.0);
                    style.px::<1>(style.layout.padding + 24, 72.0);
                    style.px::<1>(style.layout.padding + 16, 2.0);
                });
                let card = g.card(2.0, 8.0, [0.64, 0.08, 0.16, 0.72], true);
                let card = g.child(
                    card,
                    g.text_block(
                        &gpui::SharedString::new(intern(title)),
                        &gpui::SharedString::new(intern(body)),
                    ),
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
        for entry in accessories.iter().take(MAX_ACCESSORIES) {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let owner = intern(&entry.owner);
                let id = intern(&entry.id);
                let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                    &g,
                    "message_accessory",
                    owner,
                    id,
                    &entry.meta["node"],
                );
                strip = g.child(strip, rendered);
                continue;
            }
            let arg = intern(&format!("message_accessory\x1f{}\x1f{}\x1f{row_slot}", entry.owner, entry.id));
            let icon = g.valid_icon(&entry.meta).map(intern);
            let body_text = entry.meta["text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(raw_text) = body_text {
                // Render text-bearing accessories (Translate, Translate+, VoiceMessageTranscriber,
                // UnitConverter, ToneIndicators, ZipPreview, etc.) as clean inline muted subtext
                // with a small icon rather than a 24-char truncated Mana button.
                let mut display = truncate_text(raw_text, 240);
                if let Some(lbl) = entry.meta["label"]
                    .as_str()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !raw_text.contains(*l))
                {
                    if lbl.chars().count() <= 40 && !lbl.eq_ignore_ascii_case("Preview ZIP") {
                        display = format!("{display} · {lbl}");
                    }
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
                sub = g.hover_background(sub, [0.0, 0.0, 1.0, 0.06]);
                sub = g.attach_left_click(sub, arg, on_message_slot_left_click);
                if let Some(icon_path) = icon {
                    let (color, hover, _) = Gpui::slot_icon_colors(&entry.meta);
                    let glyph = g.hover_icon(icon_path, 14.0, color, hover);
                    sub = g.child(sub, glyph);
                }
                let txt = g.style(
                    g.text(intern(&display), 12.5, 400.0, [0.65, 0.06, 0.72, 1.0]),
                    |style| {
                        style.flex_shrink(1.0);
                        style.px::<1>(style.layout.min_size, 0.0);
                    },
                );
                sub = g.child(sub, txt);
                strip = g.child(strip, sub);
                continue;
            }
            let has_label = entry.meta["label"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty());
            let icon_only = entry.meta["iconOnly"].as_bool().unwrap_or(!has_label)
                && entry.meta["showLabel"].as_bool() != Some(true);
            if let (Some(icon_path), true) = (icon, icon_only) {
                let tooltip = intern(&short_label(entry, 32));
                let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
                let btn = g.slot_icon_button(
                    arg,
                    tooltip,
                    icon_path,
                    24.0,
                    16.0,
                    4.0,
                    color,
                    hover,
                    bg,
                    on_message_slot_click,
                );
                strip = g.child(strip, btn);
            } else {
                let label = intern(&short_label(entry, 24));
                let variant = Gpui::slot_button_variant(&entry.meta);
                strip = g.button_for_icon(strip, arg, label, variant, 0, icon, on_message_slot_click);
            }
        }
        outer = g.child(outer, strip);
    }

    // Render `equicord.ui.messagePopover` buttons ONLY on the single hovered message row as a
    // floating top-right dark pill beside Phoenix's native hover bar (zero unhovered clutter and
    // zero vertical layout shift).
    if !popovers.is_empty() && row_msg_id != 0 && HOVERED_ROW_MSG_ID.load(Ordering::Acquire) == row_msg_id {
        let no_quick_reacts = crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.enabled", false)
            && crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noQuickReacts", true);
        let right_offset = if no_quick_reacts { 172.0 } else { 244.0 };
        let mut bar = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.position, 1u8); // Absolute
            style.px::<1>(style.layout.inset, -12.0); // top: sit on top edge, clear of message text
            style.px::<1>(style.layout.inset + 8, right_offset); // right: clear of native hover bar
            style.px::<4>(style.layout.padding, 2.0);
            style.px::<2>(style.layout.gap, 2.0);
            style.put(style.layout.align_items, 4u8); // Center
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.background([0.65, 0.07, 0.13, 0.98]);
            style.border();
        });
        bar = g.block_mouse(bar);
        for entry in popovers.iter().take(6) {
            if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
                let owner = intern(&entry.owner);
                let id = intern(&entry.id);
                let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                    &g,
                    "message_popover",
                    owner,
                    id,
                    &entry.meta["node"],
                );
                bar = g.child(bar, rendered);
                continue;
            }
            let arg = intern(&format!("message_popover\x1f{}\x1f{}\x1f{row_slot}", entry.owner, entry.id));
            let icon = g.valid_icon(&entry.meta).map(intern);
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
                let btn = g.hover_background(btn, [0.0, 0.0, 1.0, 0.10]);
                let btn = g.attach_left_click(btn, arg, on_message_slot_left_click);
                bar = g.child(bar, g.child(btn, glyph));
            } else {
                let label = intern(&short_label(entry, 16));
                let variant = Gpui::slot_button_variant(&entry.meta);
                bar = g.button_for_icon(bar, arg, label, variant, 0, icon, on_message_slot_click);
            }
        }
        outer = g.deferred_overlay(outer, bar, None);
    }

    // SAFETY: `orig` was moved into `outer`; `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_message_row_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_message_row_entry",
    ".p2align 2",
    "_eq_message_row_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, x0",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    bl {post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym MESSAGE_ROW_TRAMP,
    post = sym eq_message_row_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_message_row_render(image) {
        Ok(t) => t,
        Err(err) => return format!("message_row: {err}"),
    };
    // SAFETY: `target` is Phoenix's `MessageRow::render` (zero stack args, `x0..x7`, `x8` sret
    // `AnyElement`); `_eq_message_row_entry` preserves all registers before `blr x16`.
    let hook = match unsafe { Hook::install(target, eq_message_row_entry as *const () as usize, &MESSAGE_ROW_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("message_row: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "message_row: hooked MessageRow::render at {:#x}",
        target - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::extensions::ExtensionEntry;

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
    fn locates_message_row_hook() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_message_row_render(&image).expect("MessageRow::render");
        assert!(target > image.base);
    }
}
