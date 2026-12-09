//! Live native Message Decorations (`equicord.ui.messageDecorations`) and
//! Message Accessories (`equicord.ui.messageAccessories`) injection hook.
//!
//! Hooks Phoenix's `MessageRow::render` (located uniquely via the intersection
//! of `"msg-flash-top"` and `"useMessageConversation"` — zero hex byte patterns).
//! When visible `message_decoration` and/or `message_accessory` entries exist
//! in `api::extensions`, wraps the rendered 32-byte `AnyElement` in a full-width
//! `flex_col` with a compact decoration badge bar above and an accessory strip
//! below the message row, both dispatching `equicord:extension-click` on click.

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

/// Determine whether a `message_decoration`, `message_accessory`, or `nickname_icon` entry
/// applies to a specific rendered `MessageRow`.
fn entry_matches_row(
    entry: &crate::api::extensions::ExtensionEntry,
    row_msg_id: &str,
    row_ch_id: &str,
    row_author_id: &str,
) -> bool {
    crate::api::extensions::entry_matches_context(entry, row_msg_id, row_ch_id, "", row_author_id)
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
    if !row_self.is_null() && (row_self as usize) > 0x10000 {
        // SAFETY: `row_self` is the live `&MessageRow` passed to `MessageRow::render`.
        let msg_arc = unsafe { *(row_self.add(ROW_MSG_ARC_OFFSET).cast::<*const u8>()) };
        if !msg_arc.is_null() && (msg_arc as usize) > 0x10000 {
            let cand_msg = unsafe { *(msg_arc.add(MSG_ID_OFFSET).cast::<u64>()) };
            let cand_ch = unsafe { *(msg_arc.add(MSG_CHANNEL_ID_OFFSET).cast::<u64>()) };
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
            g.into_any(g.div(), out.cast());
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
    let mut outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 2.0);
    });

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
                style.put(style.layout.justify_content, 2u8); // FlexEnd (top-right, matching Stable PinIcon)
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

    if !popovers.is_empty() {
        let mut bar = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<2>(style.layout.gap, 4.0);
            style.px::<1>(style.layout.padding + 8, 12.0); // right padding
            style.put(style.layout.justify_content, 2u8); // FlexEnd (top-right)
            style.put(style.layout.align_items, 4u8);
        });
        for entry in popovers.iter().take(6) {
            let arg = intern(&format!("message_popover\x1f{}\x1f{}\x1f{row_slot}", entry.owner, entry.id));
            let icon = g.valid_icon(&entry.meta).map(intern);
            let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
            if let (Some(icon_path), false) = (icon, show_label) {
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
                bar = g.child(bar, btn);
            } else {
                let label = intern(&short_label(entry, 16));
                let variant = Gpui::slot_button_variant(&entry.meta);
                bar = g.button_for_icon(bar, arg, label, variant, 0, icon, on_message_slot_click);
            }
        }
        outer = g.child(outer, bar);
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

        // Global untargeted entry matches every row
        let global = entry("message_decoration", "", "pin-icon", json!({}));
        assert!(entry_matches_row(&global, m1, ch, author));
        assert!(entry_matches_row(&global, m2, ch, author));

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
