//! Actions under the profile editor's paired color tiles. The banner uses the same
//! panel but no paired swatches. Capture only the colors Phoenix actually draws.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::{Value, json};

use crate::api::state::account_generation;
use crate::components::gpui::{Div, Gpui};
use crate::plugin_api::{extensions, message_decorations, notifications};
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::intern::Interner;

const SLOT: &str = "profile_theme";
const RGB: u32 = 0xff_ffff;
static BUTTON_IDS: Interner = Interner::new("profile theme button IDs", 256, 32 << 10);
static PANEL: AtomicUsize = AtomicUsize::new(0);
static SWATCH: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

struct Targets {
    panel: usize,
    swatch: usize,
}

fn locate(image: &Image) -> Result<Targets, String> {
    let panel = super::function_using(image, b"USER_SETTINGS_BANNER_COLOR_TITLE")?;
    let swatch = super::function_using(image, b"profile-theme-primary-color")?;
    for (function, anchor) in [
        (panel, b"USER_SETTINGS_PROFILE_THEME".as_slice()),
        (panel, b"wys-tile-theme-reset"),
        (swatch, b"profile-theme-accent-color"),
        (swatch, b"USER_SETTINGS_PROFILE_COLOR_PRIMARY_BUTTON_A11Y_LABEL"),
        (swatch, b"USER_SETTINGS_PROFILE_COLOR_ACCENT_BUTTON_A11Y_LABEL"),
    ] {
        if !super::functions_referencing(image, anchor).contains(&function) {
            return Err("missing profile theme panel or color labels".into());
        }
    }
    // Both color controls go to the same Leyline appender. The banner branch
    // has a different color picker and must never produce these actions.
    let calls = image.branches_of(panel, Callees::CODE_CALLS);
    let mut pairs = calls
        .windows(4)
        .filter(|part| part[0].1 == swatch && part[2].1 == swatch && part[1].1 == part[3].1);
    let append = pairs.next().ok_or("missing paired theme controls")?[1].1;
    if pairs.next().is_some() || image.callers(swatch).len() != 2 {
        return Err("ambiguous theme controls".into());
    }
    super::leyline::box_builder(image, append)?;
    arguments::forwards(image, panel, 2).map_err(|e| e.describe("profile color tiles"))?;
    arguments::forwards(image, swatch, 7).map_err(|e| e.describe("profile color button"))?;
    Ok(Targets { panel, swatch })
}

pub(crate) fn install(image: &Image) -> String {
    if !message_decorations::hosts_views() {
        return "profile theme: hosted views unavailable".into();
    }
    let targets = match locate(image) {
        Ok(targets) => targets,
        Err(err) => return format!("profile theme: {err}"),
    };
    // SAFETY: locate validates the argument counts, color button pair and Leyline box builder.
    let result = unsafe {
        Hook::install_all(&[
            (targets.panel, panel as *const () as usize, &PANEL),
            (targets.swatch, swatch as *const () as usize, &SWATCH),
        ])
    };
    if let Err((_, err)) = result {
        return format!("profile theme: {err}");
    }
    INSTALLED.store(true, Ordering::Release);
    "profile theme: hooked primary and accent controls".into()
}

pub(crate) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

#[derive(Clone, Copy, Default)]
enum Pair {
    #[default]
    Empty,
    Primary(u32),
    Both(u32, u32),
    Invalid,
}

impl Pair {
    fn add(self, index: u8, rgb: u32, dimmed: u8) -> Self {
        if dimmed != 0 || rgb > RGB {
            return Self::Invalid;
        }
        match (self, index) {
            (Self::Empty, 0) => Self::Primary(rgb),
            (Self::Primary(primary), 1) => Self::Both(primary, rgb),
            _ => Self::Invalid,
        }
    }

    // A keyed hosted view owns a single u64. Keep both 24-bit colors and the
    // account generation in it, without retaining editor pointers or drafts.
    fn key(self, account: u64) -> Option<u64> {
        let Self::Both(primary, accent) = self else { return None };
        let generation = u16::try_from(account).ok()?;
        Some(u64::from(generation) << 48 | u64::from(primary) << 24 | u64::from(accent))
    }
}

fn colors(key: u64, account: u64) -> Option<[u32; 2]> {
    (key >> 48 == account).then_some([(key >> 24) as u32 & RGB, key as u32 & RGB])
}

thread_local! {
    static CURRENT: Cell<Option<Pair>> = const { Cell::new(None) };
}

struct Scope(Option<Pair>);
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

type Panel = extern "C-unwind" fn(usize, usize) -> usize;
type Swatch = extern "C-unwind" fn(u8, u32, u8, u8, u8, usize, u8) -> usize;

extern "C-unwind" fn panel(view: usize, cx: usize) -> usize {
    // SAFETY: the hook installs its trampoline before entering the detour.
    let original: Panel = unsafe { std::mem::transmute(PANEL.load(Ordering::Acquire)) };
    let active = available() && extensions::has_visible_slot(SLOT);
    let account = account_generation();
    let scope = Scope(CURRENT.replace(active.then_some(Pair::Empty)));
    let node = original(view, cx);
    let key = CURRENT.get().and_then(|pair| pair.key(account));
    drop(scope);
    let Some(key) = key.filter(|_| node != 0 && account == account_generation()) else {
        return node;
    };
    message_decorations::append_keyed_view(node, key, render)
}

extern "C-unwind" fn swatch(index: u8, color: u32, dimmed: u8, open: u8, focus: u8, cx: usize, style: u8) -> usize {
    // SAFETY: the two native picker calls use the same argument list and return one Leyline box.
    let original: Swatch = unsafe { std::mem::transmute(SWATCH.load(Ordering::Acquire)) };
    let node = original(index, color, dimmed, open, focus, cx, style);
    if let Some(pair) = CURRENT.get() {
        CURRENT.set(Some(if node == 0 {
            Pair::Invalid
        } else {
            pair.add(index, color, dimmed)
        }));
    }
    node
}

fn render(g: &Gpui, key: u64) -> Option<Div> {
    colors(key, account_generation())?;
    let mut controls = None;
    for entry in extensions::visible_by_priority(SLOT) {
        let Some(label) = entry.meta["label"].as_str() else {
            continue;
        };
        let Some(instance) = entry.meta["instance"].as_str() else {
            continue;
        };
        let Ok(id) = BUTTON_IDS.get(&format!("theme:{}:{}", entry.owner, entry.id)) else {
            continue;
        };
        let Ok(arg) = serde_json::to_string(&(key, &entry.owner, &entry.id, instance)) else {
            continue;
        };
        let parent = controls.unwrap_or_else(|| g.gap(g.flex_col(g.div()), 4.0));
        controls = Some(g.button_for_icon_owned(parent, id, &arg, label, 1, 0, None, click));
    }
    controls
}

fn payload(arg: &str, account: u64) -> Option<Value> {
    let (key, owner, id, instance): (u64, String, String, String) = serde_json::from_str(arg).ok()?;
    let pair = colors(key, account)?;
    extensions::with_visible_meta(SLOT, &owner, &id, |meta| (meta["instance"] == instance).then_some(()))?;
    Some(json!({ "slot": SLOT, "owner": owner, "id": id, "instance": instance, "themeColors": pair }))
}

fn click(arg: &str) {
    let account = account_generation();
    if notifications::card::focused()
        && let Some(event) = payload(arg, account)
    {
        crate::bridge::dispatch_account_event("equicord:extension-click", event, account);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_theme_locates_the_native_paired_swatches() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = locate(&image).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "profile_theme");
        pins.address("panel", found.panel);
        pins.address("swatch", found.swatch);
    }

    #[test]
    fn profile_theme_excludes_banner_dimmed_duplicate_and_invalid_colors() {
        let primary = Pair::Empty.add(0, 0x012345, 0);
        let both = primary.add(1, 0xabcdef, 0);
        let key = both.key(912).unwrap();
        assert_eq!(colors(key, 912), Some([0x012345, 0xabcdef]));
        assert!(colors(key, 913).is_none());
        assert!(both.key(1 << 16).is_none());
        for invalid in [
            Pair::Empty,
            primary,
            Pair::Empty.add(1, 0, 0),
            primary.add(1, 0, 1),
            primary.add(1, RGB + 1, 0),
            both.add(1, 0, 0),
        ] {
            assert!(invalid.key(0).is_none());
        }
    }

    #[test]
    fn profile_theme_click_checks_owner_registration_and_account() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let owner = "ThemeAction";
        let register = |instance| {
            extensions::register(owner, SLOT, "", "copy", json!({"label":"Copy", "instance":instance})).unwrap()
        };
        register("125000000000000001");
        let key = Pair::Both(0, RGB).key(3).unwrap();
        let arg = serde_json::to_string(&(key, owner, "copy", "125000000000000001")).unwrap();
        assert_eq!(payload(&arg, 3).unwrap()["themeColors"], json!([0, RGB]));
        assert!(payload(&arg, 4).is_none());
        let other = serde_json::to_string(&(key, "AnotherOwner", "copy", "125000000000000001")).unwrap();
        assert!(payload(&other, 3).is_none());
        extensions::clear_owner(owner);
        assert!(payload(&arg, 3).is_none());
        register("125000000000000002");
        assert!(payload(&arg, 3).is_none());
        extensions::clear_owner(owner);
    }
}
