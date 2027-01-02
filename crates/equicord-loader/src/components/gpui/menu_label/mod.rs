use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{BASICS, CONTROLS, SharedString, Style};
use crate::components::plugin_modal::parse_color;
use crate::utils::hook::Hook;
use crate::utils::intern::Interner;

#[cfg(all(windows, target_arch = "x86_64"))]
mod fast;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod leyline;
#[cfg(all(windows, target_arch = "x86_64"))]
mod proof;

static LABELS: Interner = Interner::new("menu labels", 4096, 1 << 20);
static COLORS: Mutex<BTreeMap<(usize, usize), [f32; 4]>> = Mutex::new(BTreeMap::new());
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn colored(text: &str, meta: &serde_json::Value) -> Option<SharedString> {
    if let Some(name) = meta["color"].as_str()
        && !matches!(name, "" | "default" | "danger")
        && meta["danger"] != true
        && let color = parse_color(Some(name), [f32::NAN; 4])
        && color[0].is_finite()
        && let Ok(key) = LABELS.get(&format!("{name}:{text}"))
        && let Ok(mut colors) = COLORS.lock()
    {
        let label = &key[name.len() + 1..];
        colors.insert((label.as_ptr() as usize, label.len()), color);
        return Some(SharedString::new(label));
    }
    None
}

pub(crate) fn label(text: &str, meta: &serde_json::Value) -> SharedString {
    colored(text, meta).unwrap_or_else(|| SharedString::owned(text))
}

// SAFETY: the caller borrows a live SharedString. Matching the interned
// slice by both pointer and length leaves identical native labels alone.
unsafe fn foreground(text: *const u8) -> Option<[f32; 4]> {
    if text.is_null() || unsafe { text.read() } != crate::api::STATIC_TAG {
        return None;
    }
    let bytes = unsafe { SharedString::bytes_at(text, 4096) }.ok()?;
    COLORS
        .lock()
        .ok()?
        .get(&(bytes.as_ptr() as usize, bytes.len()))
        .copied()
}

pub(super) fn install(target: usize) -> Result<(), String> {
    if ORIGINAL.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    let hook = unsafe { Hook::install(target, entry as *const () as usize, &ORIGINAL) }?;
    std::mem::forget(hook);
    Ok(())
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    core::arch::naked_asm!("mov x2, x8", "b {}", sym add);
}

#[cfg(not(target_arch = "aarch64"))]
unsafe extern "C-unwind" fn entry(out: usize, div: usize, text: usize) -> usize {
    unsafe { add(div, text, out) }
}

#[cfg(target_arch = "aarch64")]
type ResultWords = crate::utils::arm64::Pair;
#[cfg(not(target_arch = "aarch64"))]
type ResultWords = usize;

unsafe extern "C-unwind" fn add(div: usize, text: usize, out: usize) -> ResultWords {
    let original = ORIGINAL.load(Ordering::Acquire);
    let color = unsafe { foreground(text as *const u8) };
    if let Some(controls) = CONTROLS.get()
        && let Some(basics) = BASICS.get()
        && let Some(color) = color
    {
        let style_mut: extern "C" fn(usize) -> *mut u8 = unsafe { std::mem::transmute(basics.style_mut) };
        let style = Style {
            ptr: style_mut(div),
            layout: &controls.builders.layout,
        };
        style.put(style.layout.text_color, 1u32);
        style.put(style.layout.text_color + 4, color);
    }
    // The builder consumes the replacement in place of the original SharedString.
    let replacement = if color.is_none() && text != 0 {
        unsafe { crate::plugins::more_commands::label(text as *const u8) }
    } else {
        None
    };
    let text = replacement
        .as_ref()
        .map_or(text, |label| std::ptr::from_ref(label) as usize);
    #[cfg(target_arch = "aarch64")]
    unsafe {
        crate::utils::arm64::call_sret(original, out as *mut u8, [div, text, 0, 0, 0, 0, 0, 0])
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let call: extern "C-unwind" fn(usize, usize, usize) -> usize = unsafe { std::mem::transmute(original) };
        call(out, div, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_text_keeps_independent_menu_colors() {
        let mut keys = Vec::new();
        for name in ["brand", "#00ff00", "default"] {
            let value = label("Open", &serde_json::json!({"color": name}));
            let bytes = unsafe { SharedString::bytes_at((&raw const value).cast(), 256) }.unwrap();
            assert_eq!(bytes, b"Open");
            keys.push(unsafe { foreground((&raw const value).cast()) });
        }
        assert!(keys[0].is_some() && keys[1].is_some());
        assert_ne!(keys[0], keys[1]);
        assert_eq!(keys[2], None);
    }
}
