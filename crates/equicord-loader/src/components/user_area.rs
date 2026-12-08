//! Live native User Area / Account Panel (`equicord.ui.userArea`) injection hook.
//!
//! Locates Phoenix's bottom-left account panel voice controls builder via the
//! call graph from `"user-panel-mute"` ∩ `"user-panel-deafen"` (zero hex byte
//! patterns). That function returns `(AnyElement, AnyElement)` (the Mute and
//! Deafen buttons) in `x8`. When visible `user_area` extensions exist in
//! `api::extensions`, wraps the first `AnyElement` in a horizontal `flex` row
//! with compact native Mana buttons placed directly beside Mute/Deafen/Settings.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static USER_AREA_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_USER_AREA_BUTTONS: usize = 4;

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

/// Locate the account panel Mute+Deafen controls builder:
/// 1. Find the unique single-control builder referencing `"user-panel-mute"` and `"user-panel-deafen"`.
/// 2. Find its unique caller (the `(AnyElement, AnyElement)` pair builder with zero stack args).
pub fn locate_user_area_controls(image: &Image) -> Result<usize, String> {
    let mute = functions_referencing(image, b"user-panel-mute");
    let deafen = functions_referencing(image, b"user-panel-deafen");
    let shared: Vec<usize> = mute.intersection(&deafen).copied().collect();
    let [control_fn] = shared[..] else {
        return Err(format!(
            "user_area single control builder not unique ({} matches; mute={}, deafen={})",
            shared.len(),
            mute.len(),
            deafen.len()
        ));
    };

    let mut callers: Vec<usize> = image
        .call_refs(control_fn)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [pair_builder] => Ok(pair_builder),
        _ => Err(format!(
            "user_area pair builder caller not unique ({} matches for {control_fn:#x})",
            callers.len()
        )),
    }
}

fn on_user_area_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    #[cfg(target_arch = "aarch64")]
    {
        let app = gpui::click_app();
        if !app.is_null() {
            if owner == "MicLoopbackTester" {
                crate::patches::native_plugins::toggle_mic_loopback(app);
            } else if owner == "AltKrispSwitch" {
                crate::patches::native_plugins::toggle_alt_krisp(app);
            }
        }
    }
    let ctx = crate::api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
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
extern "C" fn eq_user_area_post(out: *mut [[u64; 4]; 2]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized `(AnyElement, AnyElement)` pair (Mute, Deafen) written by original.
    let first = unsafe { (*out)[0] };
    if first[0] == 0 {
        return;
    }
    let entries = crate::api::extensions::visible_for_slot("user_area");
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let mut row = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 4.0);
        style.put(style.layout.align_items, 4u8); // Center
    });

    for entry in entries.iter().take(MAX_USER_AREA_BUTTONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "user_area",
                owner,
                id,
                &entry.meta["node"],
            );
            row = g.child(row, rendered);
            continue;
        }
        let arg = intern(&format!("user_area\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
        if let (Some(icon_path), false) = (icon, show_label) {
            let tooltip = intern(&short_label(entry, 32));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                32.0,
                20.0,
                6.0,
                color,
                hover,
                bg,
                on_user_area_click,
            );
            row = g.child(row, btn);
        } else {
            let label = intern(&short_label(entry, 16));
            let variant = Gpui::slot_button_variant(&entry.meta);
            row = g.button_for_icon(row, arg, label, variant, 0, icon, on_user_area_click);
        }
    }

    let row = g.push_any(row, first);
    // SAFETY: `first` was moved into `row`; `into_any` replaces `(*out)[0]` while preserving `(*out)[1]`.
    g.into_any(row, unsafe { (*out)[0].as_mut_ptr().cast() });
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_user_area_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_user_area_entry",
    ".p2align 2",
    "_eq_user_area_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym USER_AREA_TRAMP,
    post = sym eq_user_area_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_user_area_controls(image) {
        Ok(t) => t,
        Err(err) => return format!("user_area: {err}"),
    };
    // SAFETY: `target` is Phoenix's account panel Mute+Deafen controls pair builder (zero stack args,
    // `x8` sret `(AnyElement, AnyElement)`); `_eq_user_area_entry` forwards `x0..x6` and `x8` unchanged.
    let hook = match unsafe { Hook::install(target, eq_user_area_entry as *const () as usize, &USER_AREA_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("user_area: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "user_area: hooked account panel controls at {:#x}",
        target - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_user_area_hook() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_user_area_controls(&image).expect("user_area controls");
        assert!(target > image.base);
    }
}
