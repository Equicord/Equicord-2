//! Navigate with Phoenix's own setting IDs. Its request borrows a static
//! string, so only pass the catalog's original pointer, never plugin memory.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Mnemonic, Register};
use serde_json::{Value, json};

use super::locate::{functions_referencing, x86_body, x86_code, x86_entry, x86_has_immediate};
use super::open_channel;
use crate::components::gpui::entity;
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

type Request = [u64; 13];
type Pages = BTreeMap<String, usize>;

struct Navigation {
    pages: Pages,
    make: usize,
    open: usize,
}

static NAV: OnceLock<Navigation> = OnceLock::new();
const PROFILE_EDITOR: &str = "profile_sidebar_item_wysiwyg";

// The sidebar includes actions such as signing out. Require a corresponding
// panel in the same catalog. The profile editor has its own native route.
fn destination(key: &str) -> Option<&str> {
    match key {
        "logout_sidebar_item" => None,
        PROFILE_EDITOR => Some("profile"),
        _ => key.strip_suffix("_sidebar_item").filter(|name| !name.is_empty()),
    }
}

fn catalog(image: &Image, start: usize, end: usize) -> Option<Pages> {
    let bytes = image.read(start, end.checked_sub(start)?)?;
    let (entries, tail) = bytes.as_chunks::<16>();
    if !tail.is_empty() {
        return None;
    }
    let mut panels = BTreeSet::new();
    let mut pages = Pages::new();
    for entry in entries {
        let ptr = usize::from_le_bytes(entry[..8].try_into().ok()?);
        let len = usize::from_le_bytes(entry[8..].try_into().ok()?);
        let key = std::str::from_utf8(image.read(ptr, len)?).ok()?;
        if let Some(name) = key.strip_suffix("_panel") {
            panels.insert(name);
        } else if destination(key).is_some() && pages.insert(key.to_owned(), ptr).is_some() {
            return None;
        }
    }
    pages.retain(|key, _| destination(key).is_some_and(|name| panels.contains(name)));
    [
        "account_sidebar_item",
        "appearance_sidebar_item",
        "voice_and_video_sidebar_item",
    ]
    .iter()
    .all(|key| pages.contains_key(*key))
    .then_some(pages)
}

fn pages(image: &Image) -> Result<Pages, String> {
    let mut matches = Vec::new();
    for render in functions_referencing(image, b"devtools-user-settings-open") {
        let Some((_, code)) = x86_body(image, render) else {
            continue;
        };
        for part in code.windows(3) {
            let [first, end, call] = part else { continue };
            if first.mnemonic() == Mnemonic::Lea
                && first.op0_register() == Register::RDX
                && first.is_ip_rel_memory_operand()
                && end.mnemonic() == Mnemonic::Lea
                && end.op0_register() == Register::R8
                && end.is_ip_rel_memory_operand()
                && call.is_call_near()
                && let Some(ids) = catalog(
                    image,
                    first.ip_rel_memory_address() as usize,
                    end.ip_rel_memory_address() as usize,
                )
            {
                matches.push(ids);
            }
        }
    }
    let [only]: [Pages; 1] = matches
        .try_into()
        .map_err(|_| "settings catalog ambiguous or missing")?;
    Ok(only)
}

// Check both sides of the native request ABI. The leaf constructor takes
// the string in RDX/R8 and returns the output in RAX. The dispatcher moves
// the whole request into its deferred window update.
fn builds_request(image: &Image, make: usize) -> bool {
    let code = x86_code(image, make, make + 96);
    let mut ptr = None;
    let mut len = None;
    let mut last = false;
    for i in code {
        if i.mnemonic() == Mnemonic::Ret {
            return ptr.is_some() && len == ptr.map(|at| at + 8) && last;
        }
        if i.mnemonic() != Mnemonic::Mov || i.memory_base() != Register::RAX {
            continue;
        }
        let offset = i.memory_displacement64() as usize;
        if offset >= size_of::<Request>() {
            return false;
        }
        last |= offset == size_of::<Request>() - 8;
        match i.op1_register() {
            Register::RDX => ptr = Some(offset),
            Register::R8 => len = Some(offset),
            _ => {}
        }
    }
    false
}

fn locate(image: &Image) -> Result<Navigation, String> {
    let pages = pages(image)?;
    let calls = |key: &[u8]| {
        functions_referencing(image, key)
            .into_iter()
            .flat_map(|function| image.callees(function, Callees::CALLS))
            .collect::<std::collections::BTreeSet<_>>()
    };
    // All three links use the same settings constructor. The Phoenix
    // panel and Streamer Mode also dispatch to the same workspace action.
    let sound = calls(b"notification_holiday_soundpack");
    let typing = calls(b"appearance_typing_indicator_category");
    let streamer = calls(b"Streamer Mode");
    let mut found = Vec::new();
    for handler in functions_referencing(image, b"phoenix_panel") {
        let targets = image.callees(handler, Callees::CALLS);
        for (index, &make) in targets.iter().enumerate() {
            if !sound.contains(&make) || !typing.contains(&make) || !builds_request(image, make) {
                continue;
            }
            for &open in &targets[index + 1..] {
                if !streamer.contains(&open) {
                    continue;
                }
                let Some((_, body)) = x86_body(image, open) else {
                    continue;
                };
                if body.windows(4).any(|part| {
                    part[0].mnemonic() == Mnemonic::Mov
                        && part[0].op0_register() == Register::ECX
                        && x86_has_immediate(&part[0], (size_of::<Request>() / 8) as u64)
                        && part[3].mnemonic() == Mnemonic::Movsq
                        && part[3].has_rep_prefix()
                }) {
                    found.push((make, open));
                }
            }
        }
    }
    let [(make, open)] = found[..] else {
        return Err(format!("expected one settings route, found {}", found.len()));
    };
    arguments::forwards_leaf(image, make, 3).map_err(|err| err.describe("settings request"))?;
    Ok(Navigation {
        pages,
        make,
        open: x86_entry(image, open, 3)?,
    })
}

fn queue(key: &str, owner: &str) -> bool {
    let Some(nav) = NAV.get() else { return false };
    let Some(&ptr) = nav.pages.get(key) else {
        return false;
    };
    let len = key.len();
    super::window_action::queue(owner, move |_, window, cx| {
        type Make = unsafe extern "C-unwind" fn(&mut Request, usize, usize) -> *mut Request;
        type Open = unsafe extern "C-unwind" fn(&mut Request, *mut c_void, *mut c_void);
        // SAFETY: locate checks the native request layout and both signatures.
        // The dispatcher consumes the request while the Window and Context are live.
        unsafe {
            let make: Make = std::mem::transmute(nav.make);
            let open: Open = std::mem::transmute(nav.open);
            let mut request = Request::default();
            make(&mut request, ptr, len);
            open(&mut request, window, cx);
        }
    })
}

pub(crate) fn install(image: &Image) -> String {
    if open_channel::update_entity().is_none() || !entity::ready() || !notifications::app_tasks_available() {
        return "User Settings: workspace unavailable".into();
    }
    let nav = match locate(image) {
        Ok(nav) => nav,
        Err(err) => return format!("User Settings: {err}"),
    };
    let count = nav.pages.len();
    if NAV.set(nav).is_err() {
        return "User Settings: already installed".into();
    }
    natives::register("getUserSettingsPages", |_| {
        let nav = NAV.get().ok_or("User Settings unavailable")?;
        Ok(json!(nav.pages.keys().collect::<Vec<_>>()))
    });
    natives::register("openUserSettings", |args| {
        let Some((key, owner)) = args[0].as_str().zip(args[1].as_str()) else {
            return Ok(Value::Bool(false));
        };
        Ok(Value::Bool(queue(key, owner)))
    });
    format!("User Settings: {count} catalog pages")
}

#[test]
fn settings_navigation_resolves_native_pages_and_excludes_actions() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let nav = locate(&image).unwrap();
    for key in [
        "profile_sidebar_item",
        PROFILE_EDITOR,
        "account_sidebar_item",
        "appearance_sidebar_item",
        "voice_and_video_sidebar_item",
    ] {
        assert_eq!(image.read(nav.pages[key], key.len()), Some(key.as_bytes()));
    }
    // The native destination table also references the profile editor,
    // independently of the full devtools settings catalog.
    assert!(
        image
            .literal_slice_refs(PROFILE_EDITOR.as_bytes())
            .iter()
            .any(|&slot| !image.lea_refs(slot).is_empty())
    );
    for key in [
        "logout_sidebar_item",
        "unknown_sidebar_item",
        "profile_setting",
        "account_delete_setting",
        "profile_panel",
    ] {
        assert!(!nav.pages.contains_key(key));
    }
    let mut pins = crate::utils::pins::Pins::open(&image, "settings_navigation");
    pins.address("make", nav.make);
    pins.address("open", nav.open);
}
