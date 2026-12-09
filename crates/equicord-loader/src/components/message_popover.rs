//! Live native Message Hover Popover (`equicord.ui.messagePopover`) injection hook.
//!
//! Hooks Phoenix's message hover toolbar `"..."` menu button builder (located
//! uniquely via `"message-menu"` ∩ `"Message Actions"` — zero hex byte patterns).
//! When visible `message_popover` extensions exist in `api::extensions`, wraps
//! the returned 32-byte `AnyElement` in a horizontal `flex` row with compact
//! native Mana buttons placed directly inline beside the native hover actions.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static POPOVER_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static HOVER_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_POPOVER_BUTTONS: usize = 5;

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

/// Locate Phoenix's real floating chat `MessageHoverBar::render` by finding the unique
/// `"hover-bar"` ∩ `"MESSAGE_UTILITIES_A11Y_LABEL"` shell builder and picking its full-bar
/// caller (`>= 0x180` bytes).
pub fn locate_hover_bar_render(image: &Image) -> Result<usize, String> {
    let hb = functions_referencing(image, b"hover-bar");
    let a11y = functions_referencing(image, b"MESSAGE_UTILITIES_A11Y_LABEL");
    let shells: Vec<usize> = hb.intersection(&a11y).copied().collect();
    let [shell] = shells[..] else {
        return Err(format!("hover-bar shell not unique ({} matches)", shells.len()));
    };
    let mut callers: Vec<usize> = image
        .call_refs(shell)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(from, to)| to.saturating_sub(from) >= 0x180)
        .map(|(from, _)| from)
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [target] => Ok(target),
        _ => Err(format!("MessageHoverBar::render not unique ({} matches)", callers.len())),
    }
}
/// Locate Phoenix's message hover `"..."` popover button builder via `"message-menu"` ∩ `"Message Actions"`.
pub fn locate_message_popover_render(image: &Image) -> Result<usize, String> {
    let menu = functions_referencing(image, b"message-menu");
    let actions = functions_referencing(image, b"Message Actions");
    let hits: Vec<usize> = menu.intersection(&actions).copied().collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "message_popover renderer not unique ({} matches; menu={}, actions={})",
            hits.len(),
            menu.len(),
            actions.len()
        )),
    }
}

fn on_popover_button_click(arg: &'static str) {
    let mut parts = arg.split('\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.message_id != 0 {
        payload["messageId"] = json!(ctx.message_id.to_string());
    }
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    let author_id = if ctx.message_id != 0 && ctx.channel_id != 0 {
        crate::api::state::query("message", &ctx.channel_id.to_string(), &ctx.message_id.to_string())["author"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    } else {
        None
    };
    if let Some(uid) = author_id {
        payload["userId"] = json!(uid);
    } else if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["label"]
        .as_str()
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
extern "C" fn eq_message_popover_post(out: *mut [u64; 4], msg_ctx: *const u8) {
    // Capture the hovered message's real Discord snowflakes (guild_id@0x00, channel_id@0x70, message_id@0x80)
    // so both Message Popover buttons and Message Context Menus receive the exact hovered message context.
    if !msg_ctx.is_null() && (msg_ctx as usize) >= 0x10000 {
        // SAFETY: `msg_ctx` is Phoenix's 192-byte MessageActionContext passed as `x0` to `render_message_popover`.
        unsafe {
            let guild_id = msg_ctx.cast::<u64>().read_unaligned();
            let channel_id = msg_ctx.add(0x70).cast::<u64>().read_unaligned();
            let message_id = msg_ctx.add(0x80).cast::<u64>().read_unaligned();
            crate::api::extensions::record_hovered_message(message_id, channel_id, guild_id);
        }
    }
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by the original popover builder.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let all_entries = crate::api::extensions::visible_for_slot("message_popover");
    if all_entries.is_empty() {
        return;
    }
    let ctx = crate::api::extensions::live_context();
    let msg_str = if ctx.message_id != 0 { ctx.message_id.to_string() } else { String::new() };
    let ch_str = if ctx.channel_id != 0 { ctx.channel_id.to_string() } else { String::new() };
    let guild_str = if ctx.guild_id != 0 { ctx.guild_id.to_string() } else { String::new() };
    let author_str = if ctx.message_id != 0 && ctx.channel_id != 0 {
        crate::api::state::query("message", &ch_str, &msg_str)["author"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    let entries: Vec<_> = all_entries
        .into_iter()
        .filter(|e| crate::api::extensions::entry_matches_context(e, &msg_str, &ch_str, &guild_str, &author_str))
        .collect();
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let mut row = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 2.0);
        style.put(style.layout.align_items, 4u8); // Center
    });

    for entry in entries.iter().take(MAX_POPOVER_BUTTONS) {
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
            row = g.child(row, rendered);
            continue;
        }
        let arg = intern(&format!("message_popover\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
        if let (Some(icon_path), false) = (icon, show_label) {
            let tooltip = intern(&short_label(entry, 32));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                28.0,
                18.0,
                4.0,
                color,
                hover,
                bg,
                on_popover_button_click,
            );
            row = g.child(row, btn);
        } else {
            let label = intern(&short_label(entry, 14));
            let variant = Gpui::slot_button_variant(&entry.meta);
            row = g.button_for_icon(row, arg, label, variant, 0, icon, on_popover_button_click);
        }
    }

    let row = g.push_any(row, orig);
    // SAFETY: `orig` was moved into `row`; `into_any` replaces `*out` with the wrapped `AnyElement`.
    g.into_any(row, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_hover_bar_pre(props: *mut u8) {
    if props.is_null() || (props as usize) < 0x10000 {
        return;
    }
    if !crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.enabled", false) {
        return;
    }
    // SAFETY: `props` is `&HoverBarProps` passed as `x0` to `MessageHoverBar::render`.
    // Verified field offsets: +49 = show_quick_reacts, +52 = show_delete, +68 = can_edit.
    unsafe {
        if crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noQuickReacts", true) {
            *props.add(49) = 0;
        }
        if crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noShiftDelete", true)
            && *props.add(68) != 0
        {
            *props.add(52) = 1;
        }
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_message_popover_entry();
    fn eq_hover_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_message_popover_entry",
    ".p2align 2",
    "_eq_message_popover_entry:",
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
    ".globl _eq_hover_bar_entry",
    ".p2align 2",
    "_eq_hover_bar_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    str x8, [sp, #48]",
    "    bl {hb_pre}",
    "    ldr x8, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    adrp x16, {hb_tramp}@PAGE",
    "    ldr x16, [x16, {hb_tramp}@PAGEOFF]",
    "    br x16",
    tramp = sym POPOVER_TRAMP,
    post = sym eq_message_popover_post,
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_message_popover_render(image) {
        Ok(t) => t,
        Err(err) => return format!("message_popover: {err}"),
    };
    // SAFETY: `target` is Phoenix's message hover menu button builder (zero stack args, `x0..x3`, `v0`,
    // `x8` sret `AnyElement`); `_eq_message_popover_entry` preserves all registers including `v0` before `blr x16`.
    let hook = match unsafe { Hook::install(target, eq_message_popover_entry as *const () as usize, &POPOVER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("message_popover: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    let mut msg = format!(
        "message_popover: hooked message hover toolbar at {:#x}",
        target - image.base
    );
    if let Ok(hb) = locate_hover_bar_render(image) {
        if let Ok(h) = unsafe { Hook::install(hb, eq_hover_bar_entry as *const () as usize, &HOVER_BAR_TRAMP) } {
            std::mem::forget(h);
            msg.push_str(&format!(" (+ MessageHoverBar at {:#x})", hb - image.base));
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_message_popover_hook() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_message_popover_render(&image).expect("message_popover renderer");
        assert!(target > image.base);
    }
}
