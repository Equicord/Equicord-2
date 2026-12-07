//! Live native User Profile Sections (`equicord.ui.profileSections`) injection hook.
//!
//! Locates Phoenix's user profile popout body (`Div` sret) and full user profile
//! modal body (`AnyElement` sret) via the call graph from `"USER_PROFILE_MEMBER_SINCE"`,
//! disambiguated by `"bot-profile-tos"` (popout) and `"pb-roles-toggle-ix"` (modal) —
//! zero hex byte patterns. When visible `profile_section` entries are registered in
//! `api::extensions`, appends a compact native Equicord section card containing
//! clickable entries that dispatch `equicord:extension-click`.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Div, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static POPOUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static MODAL_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_PROFILE_SECTIONS: usize = 8;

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

#[derive(Debug, Clone, Copy)]
pub struct ProfileSectionHooks {
    pub popout_div: usize,
    pub modal_any: usize,
}

/// Locate Phoenix's profile popout (`Div`) and full profile modal (`AnyElement`) body renderers.
pub fn locate_profile_section_hooks(image: &Image) -> Result<ProfileSectionHooks, String> {
    let member_since_fns: Vec<usize> = functions_referencing(image, b"USER_PROFILE_MEMBER_SINCE")
        .into_iter()
        .collect();
    let [intl_fn] = member_since_fns[..] else {
        return Err(format!(
            "USER_PROFILE_MEMBER_SINCE helper not unique ({} matches)",
            member_since_fns.len()
        ));
    };

    let callers: BTreeSet<usize> = image
        .call_refs(intl_fn)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let popout_refs = functions_referencing(image, b"bot-profile-tos");
    let modal_refs = functions_referencing(image, b"pb-roles-toggle-ix");

    let popouts: Vec<usize> = callers.intersection(&popout_refs).copied().collect();
    let modals: Vec<usize> = callers.intersection(&modal_refs).copied().collect();

    let [popout_div] = popouts[..] else {
        return Err(format!(
            "profile popout renderer not unique ({} matches; callers={})",
            popouts.len(),
            callers.len()
        ));
    };
    let [modal_any] = modals[..] else {
        return Err(format!(
            "profile modal renderer not unique ({} matches; callers={})",
            modals.len(),
            callers.len()
        ));
    };

    Ok(ProfileSectionHooks { popout_div, modal_any })
}

fn on_profile_section_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["title"]
        .as_str()
        .or_else(|| entry.meta["label"].as_str())
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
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

fn build_profile_sections_div(g: &Gpui, entries: &[crate::api::extensions::ExtensionEntry], prefix: &str) -> Div {
    let mut card = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<4>(style.layout.padding, 8.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.px::<2>(style.layout.gap, 6.0);
        style.border();
        style.background([0.65, 0.08, 0.16, 0.45]);
    });
    let heading = g.text("EQUICORD", 11.0, 700.0, [0.65, 0.12, 0.78, 1.0]);
    card = g.child(card, heading);

    let mut row = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.put(style.layout.flex_wrap, 1u8);
        style.px::<2>(style.layout.gap, 6.0);
        style.put(style.layout.align_items, 4u8);
    });
    let mut has_buttons = false;
    for entry in entries.iter().take(MAX_PROFILE_SECTIONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "profile_section",
                owner,
                id,
                &entry.meta["node"],
            );
            card = g.child(card, rendered);
            continue;
        }
        let arg = intern(&format!("profile_section\x1f{}\x1f{}", entry.owner, entry.id));
        let elem_id = intern(&format!("{prefix}\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let _ = elem_id;
        let has_label = entry.meta["title"]
            .as_str()
            .or_else(|| entry.meta["label"].as_str())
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
                28.0,
                18.0,
                6.0,
                color,
                hover,
                bg,
                on_profile_section_click,
            );
            row = g.child(row, btn);
        } else {
            let label = intern(&short_label(entry, 24));
            let variant = Gpui::slot_button_variant(&entry.meta);
            row = g.button_for_icon(row, arg, label, variant, 0, icon, on_profile_section_click);
        }
        has_buttons = true;
    }
    if has_buttons {
        card = g.child(card, row);
    }
    card
}

#[cfg(target_arch = "aarch64")]
fn visible_profile_sections() -> Vec<crate::api::extensions::ExtensionEntry> {
    let all = crate::api::extensions::visible_for_slot("profile_section");
    if all.is_empty() {
        return all;
    }
    let ctx = crate::api::extensions::live_context();
    let user_str = if ctx.user_id != 0 { ctx.user_id.to_string() } else { String::new() };
    let guild_str = if ctx.guild_id != 0 { ctx.guild_id.to_string() } else { String::new() };
    let ch_str = if ctx.channel_id != 0 { ctx.channel_id.to_string() } else { String::new() };
    all.into_iter()
        .filter(|e| crate::api::extensions::entry_matches_context(e, "", &ch_str, &guild_str, &user_str))
        .collect()
}

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_profile_popout_post(out: *mut Div) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    let entries = visible_profile_sections();
    if entries.is_empty() {
        return;
    }
    let g = Gpui;
    // SAFETY: `out` holds the initialized 0x88-byte `Div` returned by Phoenix's profile popout body.
    let orig = unsafe { std::ptr::read(out) };
    let section = build_profile_sections_div(&g, &entries, "popout");
    let updated = g.child(orig, section);
    // SAFETY: writes the moved `Div` back into the caller's sret buffer.
    unsafe { std::ptr::write(out, updated) };
}

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_profile_modal_post(out: *mut [u64; 4]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` (or `Option<AnyElement>`) from modal body.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = visible_profile_sections();
    if entries.is_empty() {
        return;
    }
    let g = Gpui;
    let outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 8.0);
    });
    let outer = g.push_any(outer, orig);
    let section = build_profile_sections_div(&g, &entries, "modal");
    let outer = g.child(outer, section);
    // SAFETY: `orig` was moved into `outer`; `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_profile_popout_entry();
    fn eq_profile_modal_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_profile_popout_entry",
    ".p2align 2",
    "_eq_profile_popout_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {pop_tramp}@PAGE",
    "    ldr x16, [x16, {pop_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {pop_post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    ".globl _eq_profile_modal_entry",
    ".p2align 2",
    "_eq_profile_modal_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {mod_tramp}@PAGE",
    "    ldr x16, [x16, {mod_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {mod_post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    pop_tramp = sym POPOUT_TRAMP,
    pop_post = sym eq_profile_popout_post,
    mod_tramp = sym MODAL_TRAMP,
    mod_post = sym eq_profile_modal_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let hooks = match locate_profile_section_hooks(image) {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: {err}"),
    };
    // SAFETY: both targets have zero stack arguments and standard `x8` sret return slots.
    let pop_hook = match unsafe {
        Hook::install(
            hooks.popout_div,
            eq_profile_popout_entry as *const () as usize,
            &POPOUT_TRAMP,
        )
    } {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: popout hook failed: {err}"),
    };
    let mod_hook = match unsafe {
        Hook::install(
            hooks.modal_any,
            eq_profile_modal_entry as *const () as usize,
            &MODAL_TRAMP,
        )
    } {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: modal hook failed: {err}"),
    };
    std::mem::forget(pop_hook);
    std::mem::forget(mod_hook);
    format!(
        "profile_sections: hooked popout at {:#x} and modal at {:#x}",
        hooks.popout_div - image.base,
        hooks.modal_any - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_profile_sections_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let hooks = locate_profile_section_hooks(&image).expect("profile_sections hooks");
        assert!(hooks.popout_div > image.base);
        assert!(hooks.modal_any > image.base);
        assert_ne!(hooks.popout_div, hooks.modal_any);
    }
}
