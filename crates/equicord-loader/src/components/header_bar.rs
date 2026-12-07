//! Live native Channel Header Bar (`equicord.ui.headerBar`) injection hook.
//!
//! Hooks Phoenix's channel header toolbar renderer (located uniquely via the
//! intersection of the `"tb-pins"` and `"app-channel-header-overflow"` string
//! anchors — zero hex byte patterns). When visible `header_bar` extensions are
//! registered in `api::extensions`, wraps the returned 32-byte `AnyElement` in
//! a horizontal `flex` row and prepends compact native Mana buttons whose
//! clicks dispatch `equicord:extension-click`.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static HEADER_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_HEADER_BUTTONS: usize = 8;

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

/// Locate Phoenix's channel header toolbar renderer via `"tb-pins"` ∩ `"app-channel-header-overflow"`.
pub fn locate_header_bar_render(image: &Image) -> Result<usize, String> {
    let pins = functions_referencing(image, b"tb-pins");
    let overflow = functions_referencing(image, b"app-channel-header-overflow");
    let hits: Vec<usize> = pins.intersection(&overflow).copied().collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "header_bar renderer not unique ({} matches; pins={}, overflow={})",
            hits.len(),
            pins.len(),
            overflow.len()
        )),
    }
}

fn on_header_button_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    crate::bridge::dispatch_event(
        "equicord:extension-click",
        json!({
            "slot": slot,
            "owner": owner,
            "id": id,
        }),
    );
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
extern "C" fn eq_header_bar_post(out: *mut [u64; 4]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by the original renderer.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = crate::api::extensions::visible_for_slot("header_bar");
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let mut row = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 4.0);
        style.put(style.layout.align_items, 4u8); // Center
    });

    for entry in entries.iter().take(MAX_HEADER_BUTTONS) {
        let label = intern(&short_label(entry, 16));
        let arg = intern(&format!("header_bar\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = entry.meta["icon"]
            .as_str()
            .filter(|s| s.starts_with("icons/") && s.ends_with(".svg"))
            .map(intern);
        row = g.button_for_icon(row, arg, label, 1, 0, icon, on_header_button_click);
    }

    let row = g.push_any(row, orig);
    // SAFETY: `orig` was moved into `row`; `into_any` writes the wrapped `AnyElement` into `out`.
    g.into_any(row, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_header_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_header_bar_entry",
    ".p2align 2",
    "_eq_header_bar_entry:",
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
    tramp = sym HEADER_TRAMP,
    post = sym eq_header_bar_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_header_bar_render(image) {
        Ok(t) => t,
        Err(err) => return format!("header_bar: {err}"),
    };
    // SAFETY: `target` is Phoenix's channel header toolbar renderer (zero stack args, `x8` sret
    // `AnyElement`); `_eq_header_bar_entry` forwards `x0..x5` and `x8` unchanged to the trampoline.
    let hook = match unsafe { Hook::install(target, eq_header_bar_entry as *const () as usize, &HEADER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("header_bar: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "header_bar: hooked channel header toolbar at {:#x}",
        target - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_header_bar_hook() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_header_bar_render(&image).expect("header_bar renderer");
        assert!(target > image.base);
    }
}
