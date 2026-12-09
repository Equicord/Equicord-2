// Live native injection of `equicord.ui.contextMenus` items into Phoenix's universal
// `Menu::from_entries(Vec<MenuEntry>) -> Menu` builder (covering message, user, channel,
// guild, image, and role context menus). Uses string and call-graph anchors (no hex byte
// signatures) to locate `Menu::from_entries`, `Vec<MenuEntry>::grow_one`, and the leaf
// `MenuItem::new` builder.

use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(target_arch = "aarch64")]
use std::ffi::c_void;
#[cfg(target_arch = "aarch64")]
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_arch = "aarch64")]
use std::sync::Mutex;

#[cfg(target_arch = "aarch64")]
use serde_json::json;

use crate::api::extensions;
#[cfg(target_arch = "aarch64")]
use crate::api::SharedString;
#[cfg(target_arch = "aarch64")]
use crate::bridge;
#[cfg(target_arch = "aarch64")]
use crate::log;
use crate::utils::arm64::{self, Ins};
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

const ENTRY_SIZE: usize = 0x210;
#[cfg(target_arch = "aarch64")]
const ITEM_OFFSET: usize = 0x20;
#[cfg(target_arch = "aarch64")]
const SUBMENU_ITEM_OFFSET: usize = 0x30;
#[cfg(target_arch = "aarch64")]
const ITEM_LABEL_OFFSET: usize = 0x90;
#[cfg(target_arch = "aarch64")]
const ITEM_SIZE: usize = 0x1e0;
const MAX_INJECTED_ITEMS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    pub menu_from_entries: usize,
    pub join_menu_groups: usize,
    pub grow_one: usize,
    pub menu_item_new: usize,
}

#[cfg(target_arch = "aarch64")]
static MENU_FROM_ENTRIES_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static GROW_ONE: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static MENU_ITEM_NEW: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static GUILD_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static CHANNEL_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static GDM_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static USER_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct RawVecMenuEntry {
    cap: usize,
    ptr: *mut u8,
    len: usize,
}

#[cfg(target_arch = "aarch64")]
#[repr(C, align(8))]
struct MenuEntry([u8; ENTRY_SIZE]);

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct MenuAction {
    target: &'static str,
    owner: &'static str,
    id: &'static str,
    label: &'static str,
}

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct RcMenuCallback {
    strong: usize,
    weak: usize,
    action: MenuAction,
}

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct MenuCallbackVtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

#[cfg(target_arch = "aarch64")]
// SAFETY: contains only immutable function pointers and layout constants.
unsafe impl Sync for MenuCallbackVtable {}

#[cfg(target_arch = "aarch64")]
static MENU_CALLBACK_VTABLE: MenuCallbackVtable = MenuCallbackVtable {
    drop: 0,
    size: size_of::<MenuAction>(),
    align: align_of::<MenuAction>(),
    call_once: on_menu_click as *const c_void,
    call_mut: on_menu_click as *const c_void,
    call: on_menu_click as *const c_void,
};

#[cfg(target_arch = "aarch64")]
unsafe extern "C" fn on_menu_click(action: *const MenuAction, _window: *mut c_void, _app: *mut c_void) {
    if action.is_null() {
        return;
    }
    // SAFETY: action points inside a leaked RcMenuCallback whose strings are &'static str.
    let act = unsafe { &*action };
    let ctx = extensions::live_context();
    let mut payload = json!({
        "slot": "context_menu",
        "target": act.target,
        "owner": act.owner,
        "id": act.id,
        "label": act.label,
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
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    bridge::dispatch_event("equicord:context-menu-click", payload);
}

#[cfg(target_arch = "aarch64")]
fn intern_str(s: &str) -> &'static str {
    static STRINGS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = STRINGS.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

#[cfg(target_arch = "aarch64")]
fn callback_for(target: &'static str, owner: &str, id: &str, label: &str) -> *const RcMenuCallback {
    static CACHE: Mutex<Option<HashMap<(&'static str, String, String, String), usize>>> = Mutex::new(None);
    let key = (target, owner.to_owned(), id.to_owned(), label.to_owned());
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&ptr) = map.get(&key) {
        let cb = ptr as *mut RcMenuCallback;
        // SAFETY: cb is a leaked RcMenuCallback owned for process lifetime.
        unsafe {
            if (*cb).strong < (1usize << 30) {
                (*cb).strong = 1usize << 40;
            }
        }
        return ptr as *const RcMenuCallback;
    }
    let boxed = Box::new(RcMenuCallback {
        strong: 1usize << 40,
        weak: 1,
        action: MenuAction {
            target,
            owner: intern_str(owner),
            id: intern_str(id),
            label: intern_str(label),
        },
    });
    let ptr = Box::into_raw(boxed) as usize;
    map.insert(key, ptr);
    ptr as *const RcMenuCallback
}

fn classify_menu(labels: &[String]) -> Option<&'static str> {
    if labels.is_empty() {
        return None;
    }
    let has = |needle: &str| labels.iter().any(|l| l.eq_ignore_ascii_case(needle));
    let has_sub = |needle: &str| {
        let n = needle.to_ascii_lowercase();
        labels.iter().any(|l| l.to_ascii_lowercase().contains(&n))
    };

    if has("Copy Message Link")
        || has("Copy Message ID")
        || has("Mark Unread")
        || has("Copy Text")
        || has("Pin Message")
        || has("Unpin Message")
        || has("Delete Message")
        || has("Edit Message")
        || has("Add Reaction")
        || (has("Reply") && has("Forward"))
    {
        return Some("message");
    }
    if has("Copy Image")
        || has("Save Image")
        || has("Save Image As")
        || has("Save Image As...")
        || has("Copy Image Link")
        || has("Copy Image Address")
        || has("Open Image")
        || (has("Open Link") && has("Copy Link") && !has("Reply"))
    {
        return Some("image-context");
    }
    if has("Copy Role ID") || has("Edit Role") || has("Delete Role") || has("View Server as Role") {
        return Some("dev-context");
    }
    if has("Copy Category ID")
        || has("Edit Category")
        || has("Delete Category")
        || has("Collapse Category")
        || has("Collapse All Categories")
    {
        return Some("channel-category-context");
    }
    if has("Copy Channel ID")
        || has("Mute Channel")
        || has("Unmute Channel")
        || has("Edit Channel")
        || has("Delete Channel")
        || has("Duplicate Channel")
        || has("Close DM")
        || has("Leave Group")
        || (has("Mark As Read") && (has("Notification Settings") || has("Invite People") || has("Create Invite")) && !has("Server Settings"))
    {
        return Some("channel-context");
    }
    if has("Copy Server ID")
        || has("Server Settings")
        || has("Leave Server")
        || has("Mute Server")
        || has("Unmute Server")
        || has("Create Channel")
        || has("Create Category")
        || has("Hide Muted Channels")
        || has("Edit Server Profile")
        || has("Folder Settings")
        || has("Mark Folder As Read")
        || has("Collapse Folder")
    {
        return Some("guild-context");
    }
    if has("Watch Stream")
        || has("Stop Watching")
        || has("Stream Volume")
        || has("Mute Stream")
        || has("Stream Quality")
        || has("Hide Stream Preview")
    {
        return Some("stream-context");
    }
    if has("Copy User ID")
        || has("Remove Friend")
        || has("Add Friend")
        || has("Change Nickname")
        || (has("Profile") && (has("Message") || has("Mention") || has("Block") || has("Ignore") || has("Call") || has("Roles")))
        || has_sub("Copy User ID")
    {
        return Some("user-context");
    }
    if has("Upload a File")
        || has("Create Poll")
        || has("Create Thread")
        || has("Send Voice Message")
        || has("Use Apps")
    {
        return Some("channel-attach");
    }
    if has("Copy Emoji")
        || has("Open Emoji Image Link")
        || has("Copy Emoji Link")
        || has("Copy Sticker ID")
        || has("Copy Sticker Image Link")
        || has("Remove from Frequently Used")
    {
        return Some("expression-picker");
    }
    if has("Favorite GIF") || has("Unfavorite GIF") || has("Copy GIF Link") || has("Open GIF Link") {
        return Some("gif-picker");
    }
    if has("Accept Quest") || has("Claim Reward") || has("Copy Quest Link") || has("Hide Quest") {
        return Some("quests-entry");
    }
    if has("Favorite Sound")
        || has("Unfavorite Sound")
        || has("Play Sound")
        || has("Sound Volume")
        || has("Send Sound")
        || has("Copy Sound")
    {
        return Some("sound-button-context");
    }
    if has("Toggle Detection") || has("Remove Game") || has("Toggle Overlay") {
        return Some("registered-game-overflow-menu");
    }
    if has("Hide Member List") || has("Show Member List") || has("Collapsible UI") {
        return Some("vc-collapsible-ui-toolbar-menu");
    }
    if has("Switch Accounts")
        || has("Set Custom Status")
        || has("Edit Custom Status")
        || (has("Online") && has("Idle") && has("Do Not Disturb"))
    {
        return Some("account");
    }
    if has("User Settings")
        || has("Log Out")
        || (has("Appearance") && has("Voice & Video"))
        || (has("My Account") && has("Profiles"))
    {
        return Some("user-settings-cog");
    }
    if has("Spellcheck")
        || has("Add to Dictionary")
        || (has("Paste") && (has("Cut") || has("Copy") || has("Select All")))
    {
        return Some("textarea-context");
    }
    None
}

fn target_matches_menu(menu_target: &str, entry_target: &str) -> bool {
    match menu_target {
        "message" => matches!(entry_target, "message" | "" | "message-actions"),
        "user-context" => matches!(
            entry_target,
            "user-context" | "user-profile-actions" | "user-profile-overflow-menu" | "avatar-edit-context"
        ),
        "channel-category-context" => {
            matches!(entry_target, "channel-category-context" | "channel-context")
        }
        "channel-context" => matches!(
            entry_target,
            "channel-context" | "channel-mention-context" | "gdm-context" | "thread-context" | "forum-tag"
        ),
        "guild-context" => matches!(entry_target, "guild-context" | "guild-header-popout" | "folder-context"),
        "image-context" => matches!(
            entry_target,
            "image-context" | "attachment-context" | "attachment-link-context"
        ),
        "dev-context" => matches!(
            entry_target,
            "dev-context" | "role-context" | "guild-settings-role-context"
        ),
        "expression-picker" => matches!(entry_target, "expression-picker" | "forum-tag"),
        other => entry_target == other,
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn entry_label(ext: &extensions::ExtensionEntry) -> &str {
    ext.meta["label"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&ext.id)
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn select_menu_entries(
    entries: Vec<extensions::ExtensionEntry>,
    target: &str,
    limit: usize,
) -> Vec<extensions::ExtensionEntry> {
    let mut seen_ids: HashSet<(String, String)> = HashSet::new();
    let mut seen_labels: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for ext in entries {
        if ext.slot != "context_menu"
            || !target_matches_menu(target, ext.target.as_str())
            || ext.hidden
            || extensions::is_hidden(&ext.slot, &ext.owner, &ext.id)
        {
            continue;
        }
        let id_key = (ext.owner.clone(), ext.id.clone());
        let label_key = (ext.owner.clone(), entry_label(&ext).to_ascii_lowercase());
        if !seen_ids.insert(id_key) || !seen_labels.insert(label_key) {
            continue;
        }
        out.push(ext);
        if out.len() >= limit {
            break;
        }
    }
    out
}

#[cfg(target_arch = "aarch64")]
unsafe fn read_shared_string(at: *const u8) -> Option<String> {
    // GPUI SharedString: tag < 0x18 => inline bytes at at+1; 0x18 => &'static str; 0x19 => Arc<str>.
    let tag = unsafe { *at };
    let (ptr, len) = match tag {
        0..0x18 => (unsafe { at.add(1) }, usize::from(tag)),
        0x18 => {
            let ptr = unsafe { at.add(8).cast::<*const u8>().read_unaligned() };
            let len = unsafe { at.add(16).cast::<usize>().read_unaligned() };
            (ptr, len)
        }
        0x19 => {
            let arc = unsafe { at.add(8).cast::<*const u8>().read_unaligned() };
            let len = unsafe { at.add(16).cast::<usize>().read_unaligned() };
            if arc.is_null() {
                return None;
            }
            (unsafe { arc.add(16) }, len)
        }
        _ => return None,
    };
    if ptr.is_null() || len == 0 || len > 256 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(slice).ok().map(str::to_owned)
}

#[cfg(target_arch = "aarch64")]
unsafe fn read_menu_labels(vec: *const RawVecMenuEntry) -> Vec<String> {
    let v = unsafe { &*vec };
    if v.ptr.is_null() || v.len == 0 || v.len > 128 {
        return Vec::new();
    }
    let mut labels = Vec::with_capacity(v.len.min(64));
    for i in 0..v.len.min(64) {
        let entry = unsafe { v.ptr.add(i * ENTRY_SIZE) };
        let disc = unsafe { entry.cast::<u64>().read_unaligned() };
        let item_offset = match disc {
            2 => Some(ITEM_OFFSET),
            0 | 1 | 3 => Some(SUBMENU_ITEM_OFFSET),
            _ => None,
        };
        if let Some(off) = item_offset {
            let label_ptr = unsafe { entry.add(off + ITEM_LABEL_OFFSET) };
            if let Some(label) = unsafe { read_shared_string(label_ptr) } {
                labels.push(label);
            }
        }
    }
    labels
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_menu_from_entries_entry",
    ".p2align 2",
    "_eq_menu_from_entries_entry:",
    "    mov x1, x8",
    "    b _eq_menu_from_entries_detour",
    ".globl _eq_call_menu_from_entries_tramp",
    ".p2align 2",
    "_eq_call_menu_from_entries_tramp:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov x8, x2",
    "    br x9",
    ".globl _eq_call_menu_item_new",
    ".p2align 2",
    "_eq_call_menu_item_new:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov w1, w2",
    "    mov w2, w3",
    "    mov x8, x4",
    "    br x9",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_menu_from_entries_entry();
    fn eq_call_menu_from_entries_tramp(tramp: usize, entries: *mut RawVecMenuEntry, out: *mut u8);
    fn eq_call_menu_item_new(fn_ptr: usize, label: *const SharedString, color: u8, disabled: u8, out: *mut u8);
}

#[cfg(target_arch = "aarch64")]
unsafe fn push_entry(vec: *mut RawVecMenuEntry, entry: &MenuEntry) {
    let v = unsafe { &mut *vec };
    if v.len == v.cap {
        let grow: extern "C" fn(*mut RawVecMenuEntry) =
            unsafe { core::mem::transmute(GROW_ONE.load(Ordering::Relaxed)) };
        grow(vec);
    }
    if v.ptr.is_null() || v.len >= v.cap {
        return;
    }
    let dst = unsafe { v.ptr.add(v.len * ENTRY_SIZE) };
    unsafe { core::ptr::copy_nonoverlapping(entry.0.as_ptr(), dst, ENTRY_SIZE) };
    v.len += 1;
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_menu_from_entries_detour(entries: *mut RawVecMenuEntry, out: *mut u8) {
    let item_new = MENU_ITEM_NEW.load(Ordering::Relaxed);
    if !entries.is_null() && item_new != 0 && GROW_ONE.load(Ordering::Relaxed) != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: entries points to a live Vec<MenuEntry> passed into Menu::from_entries.
            let labels = unsafe { read_menu_labels(entries) };
            let Some(target) = classify_menu(&labels) else {
                return;
            };
            let items = select_menu_entries(extensions::all_entries(), target, MAX_INJECTED_ITEMS);
            if items.is_empty() {
                return;
            }
            // Append a native Separator (discriminant = 4) before Equicord items when non-empty.
            if unsafe { (*entries).len > 0 } {
                let mut sep = MenuEntry([0u8; ENTRY_SIZE]);
                sep.0[0..8].copy_from_slice(&4u64.to_le_bytes());
                unsafe { push_entry(entries, &sep) };
            }
            for ext in items {
                let label = entry_label(&ext);
                let label_static = intern_str(label);
                let color: u8 = if ext.meta["danger"].as_bool() == Some(true)
                    || ext.meta["color"].as_str() == Some("danger")
                {
                    2
                } else {
                    0
                };
                let disabled: u8 = u8::from(ext.meta["disabled"].as_bool() == Some(true));
                let cb_target = if ext.target.is_empty() {
                    target
                } else {
                    intern_str(&ext.target)
                };
                let cb_ptr = callback_for(cb_target, &ext.owner, &ext.id, label_static);

                let mut entry = MenuEntry([0u8; ENTRY_SIZE]);
                entry.0[0..8].copy_from_slice(&2u64.to_le_bytes()); // MenuEntry::Action
                entry.0[8..16].copy_from_slice(&0u64.to_le_bytes()); // Rc callback variant
                entry.0[16..24].copy_from_slice(&(cb_ptr as usize as u64).to_le_bytes());
                entry.0[24..32].copy_from_slice(
                    &(&MENU_CALLBACK_VTABLE as *const MenuCallbackVtable as usize as u64).to_le_bytes(),
                );
                let shared = SharedString::new(label_static);
                let item_buf = entry.0[ITEM_OFFSET..ITEM_OFFSET + ITEM_SIZE].as_mut_ptr();
                // SAFETY: item_new is Phoenix's leaf MenuItem::new taking (&SharedString, color, disabled) -> sret [u8; 0x1e0].
                unsafe {
                    eq_call_menu_item_new(item_new, &shared, color, disabled, item_buf);
                    push_entry(entries, &entry);
                }
            }
        }));
    }
    let tramp = MENU_FROM_ENTRIES_TRAMP.load(Ordering::Acquire);
    // SAFETY: tramp is the original Menu::from_entries entry; ABI passes entries in x0 and sret in x8.
    unsafe { eq_call_menu_from_entries_tramp(tramp, entries, out) };
}

fn unwrap_arm64_tail(image: &Image, mut target: usize) -> usize {
    let Some(code) = image.code() else {
        return target;
    };
    let range = code.base..code.base + code.size;
    for _ in 0..4 {
        if !range.contains(&target) {
            break;
        }
        let len = (range.end - target).min(24);
        let Some(bytes) = image.read(target, len) else {
            break;
        };
        let mut next = None;
        for (i, chunk) in bytes.chunks_exact(4).enumerate() {
            let pc = target + i * 4;
            let word = u32::from_le_bytes(chunk.try_into().unwrap());
            match arm64::decode(word, pc) {
                Ins::B(dest) => {
                    next = Some(dest);
                    break;
                }
                Ins::Ret | Ins::Bl(_) | Ins::Blr(_) | Ins::Br(_) => break,
                _ => {}
            }
        }
        match next {
            Some(dest) if dest != target => target = dest,
            _ => break,
        }
    }
    target
}

fn decode_func_arm64(image: &Image, func: usize) -> Option<((usize, usize), Vec<(usize, Ins)>)> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .chunks_exact(4)
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
        })
        .collect();
    Some(((from, to), words))
}

fn is_leaf_menu_item_new(image: &Image, func: usize) -> bool {
    let Some(((_, _), words)) = decode_func_arm64(image, func) else {
        return false;
    };
    if words.len() < 15 || words.len() > 80 {
        return false;
    }
    let has_calls = words
        .iter()
        .any(|&(_, ins)| matches!(ins, Ins::Bl(_) | Ins::Blr(_) | Ins::B(_)));
    if has_calls {
        return false;
    }
    let stores_ff = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 0xff, .. }));
    let stores_color = words.iter().any(|&(_, ins)| {
        matches!(
            ins,
            Ins::Store {
                rt: 1,
                rn: 8,
                offset: 0x1d0,
                size: 1,
                ..
            }
        )
    });
    let stores_disabled = words.iter().any(|&(_, ins)| {
        matches!(
            ins,
            Ins::Store {
                rt: 2,
                rn: 8,
                offset: 0x1d1,
                size: 1,
                ..
            }
        )
    });
    stores_ff && stores_color && stores_disabled
}

fn locate_menu_from_entries_arm64(image: &Image, menu_from: usize) -> Result<usize, String> {
    // `"search-result-menu-"` is stored as an inline GPUI SharedString (`0x13` + 19 ASCII bytes)
    // inside the message menu opener right after it calls `build_message_context_menu`.
    let opener_refs: Vec<usize> = image
        .find(b"\x13search-result-menu-")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let mut opener_funcs = Vec::new();
    for site in opener_refs {
        let Some((from, to)) = image.function_bounds(site) else {
            continue;
        };
        if image
            .calls_in(from, to)
            .into_iter()
            .any(|(_, t)| unwrap_arm64_tail(image, t) == menu_from)
        {
            opener_funcs.push((from, to, site));
        }
    }
    opener_funcs.sort_unstable();
    opener_funcs.dedup_by_key(|f| f.0);
    let [(_, opener_to, menu_id_site)] = opener_funcs[..] else {
        return Err(format!(
            "message menu opener not unique ({} matches)",
            opener_funcs.len()
        ));
    };

    // Walk calls after the menu id literal to find the PopupMenu opener (`0x103bc1724`) which
    // passes `(x0 = &sp[...], x8 = &sp[...])` directly into `Menu::from_entries`.
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for (_, raw_target) in image.calls_in(menu_id_site, opener_to) {
        queue.push_back((unwrap_arm64_tail(image, raw_target), 0usize));
    }
    let mut matches = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 3 || !visited.insert(func) {
            continue;
        }
        let Some(((from, to), words)) = decode_func_arm64(image, func) else {
            continue;
        };
        for win in words.windows(3) {
            let sets_x8 = matches!(win[0].1, Ins::Add { rd: 8, rn: 31, .. });
            let sets_x0 = matches!(win[1].1, Ins::Add { rd: 0, rn: 31, .. });
            if sets_x8 && sets_x0 {
                if let Ins::Bl(raw_callee) = win[2].1 {
                    let callee = unwrap_arm64_tail(image, raw_callee);
                    if let Some(((_, _), cwords)) = decode_func_arm64(image, callee) {
                        let bl_count = cwords
                            .iter()
                            .filter(|&&(_, ins)| matches!(ins, Ins::Bl(_)))
                            .count();
                        if (8..=16).contains(&cwords.len()) && bl_count >= 2 {
                            matches.push(callee);
                        }
                    }
                }
            }
        }
        if to - from <= 0x140 {
            for (_, raw_target) in image.calls_in(from, to) {
                let next = unwrap_arm64_tail(image, raw_target);
                if !(from..to).contains(&next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    let [menu_from_entries] = matches[..] else {
        return Err(format!(
            "Menu::from_entries not unique ({} matches)",
            matches.len()
        ));
    };
    // `Menu::from_entries` (24 callers) immediately delegates to the universal inner menu
    // builder (56 callers, including direct message/channel/guild/user/image/role/folder/sound
    // popup menus) with the exact same `(x0 = &mut Vec<MenuEntry>, x8 = sret)` ABI. Prefer the
    // inner builder when uniquely identifiable as the first non-helper callee (`>= 0x40` bytes).
    if let Some((from, to)) = image.function_bounds(menu_from_entries) {
        let inner = image
            .calls_in(from, to)
            .into_iter()
            .map(|(_, raw)| unwrap_arm64_tail(image, raw))
            .find(|&callee| {
                image
                    .function_bounds(callee)
                    .is_some_and(|(cf, ct)| cf == callee && ct.saturating_sub(cf) >= 0x40)
            });
        if let Some(inner_builder) = inner {
            return Ok(inner_builder);
        }
    }
    Ok(menu_from_entries)
}

fn locate_arm64(image: &Image) -> Result<Targets, String> {
    let link_refs: Vec<usize> = image
        .find(b"COPY_MESSAGE_LINK")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let id_refs: Vec<usize> = image
        .find(b"COPY_ID_MESSAGE")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();

    // Find the unique message menu builder function referencing both COPY_MESSAGE_LINK and COPY_ID_MESSAGE.
    let mut candidates = Vec::new();
    for &link_site in &link_refs {
        let Some((from, to)) = image.function_bounds(link_site) else {
            continue;
        };
        if let Some(&id_site) = id_refs.iter().find(|&&s| (from..to).contains(&s)) {
            candidates.push((from, to, id_site));
        }
    }
    candidates.sort_unstable();
    candidates.dedup_by_key(|c| c.0);
    let [(menu_from, menu_to, id_site)] = candidates[..] else {
        return Err(format!(
            "message menu builder not unique ({} candidates)",
            candidates.len()
        ));
    };

    // 1. Locate `join_menu_groups` and `Vec<MenuEntry>::grow_one` from the callees of message_menu.
    let mut joins = Vec::new();
    for (_, raw_target) in image.calls_in(menu_from, menu_to) {
        let target = unwrap_arm64_tail(image, raw_target);
        let Some(((f_from, f_to), words)) = decode_func_arm64(image, target) else {
            continue;
        };
        let has_stride = words
            .iter()
            .any(|&(_, ins)| matches!(ins, Ins::Mov { imm, .. } if imm as usize == ENTRY_SIZE));
        let has_sep = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 4, .. }));
        let has_groups = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 5, .. }));
        if !(has_stride && has_sep && has_groups) {
            continue;
        }
        let grow = words.windows(8).find_map(|win| {
            let bl = win.iter().find_map(|&(_, ins)| match ins {
                Ins::Bl(t) if !(f_from..f_to).contains(&t) => Some(unwrap_arm64_tail(image, t)),
                _ => None,
            })?;
            let writes_sep = win
                .iter()
                .any(|&(_, ins)| matches!(ins, Ins::StoreIndexed { size: 8, .. }));
            writes_sep.then_some(bl)
        });
        if let Some(grow_one) = grow {
            joins.push((target, grow_one));
        }
    }
    joins.sort_unstable();
    joins.dedup();
    let [(join_menu_groups, grow_one)] = joins[..] else {
        return Err(format!("join_menu_groups not unique ({} matches)", joins.len()));
    };

    // 2. Locate leaf `MenuItem::new` by BFS over callees shortly after `COPY_ID_MESSAGE`.
    let scan_to = (id_site + 0x90).min(menu_to);
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for (_, raw_target) in image.calls_in(id_site, scan_to) {
        queue.push_back((unwrap_arm64_tail(image, raw_target), 0usize));
    }
    let mut item_news = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 3 || !visited.insert(func) {
            continue;
        }
        if is_leaf_menu_item_new(image, func) {
            item_news.push(func);
            continue;
        }
        if let Some((from, to)) = image.function_bounds(func).filter(|&(f, _)| f == func) {
            for (_, raw_target) in image.calls_in(from, to) {
                let next = unwrap_arm64_tail(image, raw_target);
                if !(from..to).contains(&next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    item_news.sort_unstable();
    item_news.dedup();
    let [menu_item_new] = item_news[..] else {
        return Err(format!("MenuItem::new not unique ({} matches)", item_news.len()));
    };

    // 3. Locate universal `Menu::from_entries` (covers message, user, channel, guild, image, role menus).
    let menu_from_entries = locate_menu_from_entries_arm64(image, menu_from)?;

    Ok(Targets {
        menu_from_entries,
        join_menu_groups,
        grow_one,
        menu_item_new,
    })
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    if image.arm64 {
        locate_arm64(image)
    } else {
        Err("x86_64 context menu locator pending PE/ELF verification".to_owned())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EntityCaptureTargets {
    pub guild_menu: Option<usize>,
    pub channel_menu: Option<usize>,
    pub gdm_menu: Option<usize>,
    pub user_menu: Option<usize>,
}

fn funcs_ref(image: &Image, needle: &[u8]) -> std::collections::BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

fn unique_intersection(image: &Image, a: &[u8], b: &[u8]) -> Option<usize> {
    let fa = funcs_ref(image, a);
    let fb = funcs_ref(image, b);
    let hits: Vec<usize> = fa.intersection(&fb).copied().collect();
    match hits[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// Locate Phoenix's right-click Guild, Channel, Group DM, and Universal User/Member
/// context menu builders via zero-hex string intersections.
pub fn locate_entity_capture_arm64(image: &Image) -> EntityCaptureTargets {
    EntityCaptureTargets {
        guild_menu: unique_intersection(image, b"context menu", b"Leave Server"),
        channel_menu: unique_intersection(
            image,
            b"COLLAPSE_ALL_CATEGORIES",
            b"VOICE_CHANNEL_MUTED_CUSTOM_JOIN_SOUND",
        ),
        gdm_menu: unique_intersection(image, b"LEAVE_GROUP_DM", b"EDIT_GDM"),
        user_menu: unique_intersection(image, b"GuildUserContextMenu", b"DMUserContextMenu"),
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn record_guild_menu_id(guild_id: u64) {
    extensions::record_active_guild(guild_id);
}

#[cfg(target_arch = "aarch64")]
extern "C" fn record_channel_menu_id(channel_id: u64) {
    extensions::record_active_channel(channel_id);
}

#[cfg(target_arch = "aarch64")]
extern "C" fn record_user_menu_ids(user_id: u64, _a1: usize, _a2: usize, opts_ptr: *const u64) {
    extensions::record_profile_user(user_id);
    if !opts_ptr.is_null() && (opts_ptr as usize) > 0x10000 {
        // SAFETY: `opts_ptr` is `&UserContextMenuOptions`; `*(opts_ptr) == 1` => `Some(channel_id)` at `+8`.
        let tag = unsafe { *opts_ptr };
        if tag == 1 {
            let ch_id = unsafe { *opts_ptr.add(1) };
            extensions::record_active_channel(ch_id);
        }
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_guild_menu_entry();
    fn eq_channel_menu_entry();
    fn eq_gdm_menu_entry();
    fn eq_user_menu_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_guild_menu_entry",
    ".p2align 2",
    "_eq_guild_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_guild}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {guild_tramp}@PAGE",
    "    ldr x16, [x16, {guild_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_channel_menu_entry",
    ".p2align 2",
    "_eq_channel_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_ch}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {ch_tramp}@PAGE",
    "    ldr x16, [x16, {ch_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_gdm_menu_entry",
    ".p2align 2",
    "_eq_gdm_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_ch}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {gdm_tramp}@PAGE",
    "    ldr x16, [x16, {gdm_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_user_menu_entry",
    ".p2align 2",
    "_eq_user_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_user}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {user_tramp}@PAGE",
    "    ldr x16, [x16, {user_tramp}@PAGEOFF]",
    "    br x16",

    rec_guild = sym record_guild_menu_id,
    rec_ch = sym record_channel_menu_id,
    rec_user = sym record_user_menu_ids,
    guild_tramp = sym GUILD_MENU_TRAMP,
    ch_tramp = sym CHANNEL_MENU_TRAMP,
    gdm_tramp = sym GDM_MENU_TRAMP,
    user_tramp = sym USER_MENU_TRAMP,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("context_menu: {err}"),
    };
    GROW_ONE.store(targets.grow_one, Ordering::Relaxed);
    MENU_ITEM_NEW.store(targets.menu_item_new, Ordering::Relaxed);
    // SAFETY: targets.menu_from_entries starts with a relocatable stack-frame prologue and
    // matches eq_menu_from_entries_entry's ARM64 ABI (x0 = &mut Vec<MenuEntry>, x8 = sret Menu).
    let mut msg = match unsafe {
        Hook::install(
            targets.menu_from_entries,
            eq_menu_from_entries_entry as *const () as usize,
            &MENU_FROM_ENTRIES_TRAMP,
        )
    } {
        Ok(h) => {
            std::mem::forget(h);
            format!(
                "context_menu: hooked universal Menu::from_entries at {:#x} (grow={:#x}, item_new={:#x})",
                targets.menu_from_entries, targets.grow_one, targets.menu_item_new
            )
        }
        Err(err) => {
            log(&format!("context_menu: hook failed: {err}"));
            return format!("context_menu: hook failed: {err}");
        }
    };

    // Install passive right-click entity capture hooks (Guild, Channel, Group DM, Universal User/Member).
    let cap = locate_entity_capture_arm64(image);
    let mut captured = Vec::new();
    for (label, target, entry, tramp) in [
        ("guild", cap.guild_menu, eq_guild_menu_entry as *const () as usize, &GUILD_MENU_TRAMP),
        ("channel", cap.channel_menu, eq_channel_menu_entry as *const () as usize, &CHANNEL_MENU_TRAMP),
        ("gdm", cap.gdm_menu, eq_gdm_menu_entry as *const () as usize, &GDM_MENU_TRAMP),
        ("user", cap.user_menu, eq_user_menu_entry as *const () as usize, &USER_MENU_TRAMP),
    ] {
        if let Some(addr) = target {
            if let Ok(h) = unsafe { Hook::install(addr, entry, tramp) } {
                std::mem::forget(h);
                captured.push(format!("{label}={:#x}", addr - image.base));
            }
        }
    }
    if !captured.is_empty() {
        msg.push_str(&format!("; entity capture [{}]", captured.join(", ")));
    }
    msg
}

#[cfg(not(target_arch = "aarch64"))]
pub fn install(_image: &Image) -> String {
    "context_menu: x86_64 hook pending PE/ELF verification".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;

    #[test]
    fn classifies_context_menu_targets() {
        let s = |items: &[&str]| items.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        assert_eq!(classify_menu(&s(&["Reply", "Copy Message Link", "Delete Message"])), Some("message"));
        assert_eq!(classify_menu(&s(&["Profile", "Message", "Copy User ID"])), Some("user-context"));
        assert_eq!(classify_menu(&s(&["Mute Channel", "Edit Channel", "Copy Channel ID"])), Some("channel-context"));
        assert_eq!(classify_menu(&s(&["Edit Category", "Delete Category", "Copy Category ID"])), Some("channel-category-context"));
        assert_eq!(classify_menu(&s(&["Server Settings", "Mute Server", "Leave Server"])), Some("guild-context"));
        assert_eq!(classify_menu(&s(&["Copy Image", "Save Image", "Copy Image Link"])), Some("image-context"));
        assert_eq!(classify_menu(&s(&["Copy Role ID"])), Some("dev-context"));
        assert_eq!(classify_menu(&s(&["Watch Stream", "Stream Volume"])), Some("stream-context"));
        assert_eq!(classify_menu(&s(&["Upload a File", "Create Poll", "Create Thread"])), Some("channel-attach"));
        assert_eq!(classify_menu(&s(&["Copy Emoji", "Open Emoji Image Link"])), Some("expression-picker"));
        assert_eq!(classify_menu(&s(&["Favorite GIF", "Copy GIF Link"])), Some("gif-picker"));
        assert_eq!(classify_menu(&s(&["Accept Quest", "Claim Reward"])), Some("quests-entry"));
        assert_eq!(classify_menu(&s(&["Play Sound", "Favorite Sound"])), Some("sound-button-context"));
        assert_eq!(classify_menu(&s(&["Toggle Detection", "Remove Game"])), Some("registered-game-overflow-menu"));
        assert_eq!(classify_menu(&s(&["Hide Member List"])), Some("vc-collapsible-ui-toolbar-menu"));
        assert_eq!(classify_menu(&s(&["Online", "Idle", "Do Not Disturb"])), Some("account"));
        assert_eq!(classify_menu(&s(&["Appearance", "Voice & Video", "Log Out"])), Some("user-settings-cog"));
        assert_eq!(classify_menu(&s(&["Cut", "Copy", "Paste"])), Some("textarea-context"));
        assert_eq!(classify_menu(&s(&["Unrelated Option"])), None);
        assert_eq!(classify_menu(&[]), None);

        // Verify all Equicord plugin context-menu targets match at least one classified menu,
        // without bleeding `gdm-context` into `user-context` or `channel-category-context` into `channel-context`.
        for (menu, expected_targets) in [
            ("message", &["message", "message-actions"][..]),
            ("user-context", &["user-context", "user-profile-actions", "user-profile-overflow-menu", "avatar-edit-context"][..]),
            ("channel-context", &["channel-context", "channel-mention-context", "gdm-context", "thread-context", "forum-tag"][..]),
            ("channel-category-context", &["channel-category-context", "channel-context"][..]),
            ("guild-context", &["guild-context", "guild-header-popout", "folder-context"][..]),
            ("image-context", &["image-context", "attachment-context", "attachment-link-context"][..]),
            ("dev-context", &["dev-context", "role-context", "guild-settings-role-context"][..]),
            ("stream-context", &["stream-context"][..]),
            ("channel-attach", &["channel-attach"][..]),
            ("expression-picker", &["expression-picker", "forum-tag"][..]),
            ("gif-picker", &["gif-picker"][..]),
            ("quests-entry", &["quests-entry"][..]),
            ("sound-button-context", &["sound-button-context"][..]),
            ("registered-game-overflow-menu", &["registered-game-overflow-menu"][..]),
            ("vc-collapsible-ui-toolbar-menu", &["vc-collapsible-ui-toolbar-menu"][..]),
            ("account", &["account"][..]),
            ("user-settings-cog", &["user-settings-cog"][..]),
            ("textarea-context", &["textarea-context"][..]),
        ] {
            for &entry_target in expected_targets {
                assert!(target_matches_menu(menu, entry_target), "{menu} should match {entry_target}");
            }
        }
        assert!(!target_matches_menu("user-context", "gdm-context"));
        assert!(!target_matches_menu("channel-context", "channel-category-context"));

        // Verify deduplication by (owner, id) and (owner, label) across aliased targets.
        let mk = |owner: &str, target: &str, id: &str, label: &str| extensions::ExtensionEntry {
            slot: "context_menu".to_owned(),
            target: target.to_owned(),
            id: id.to_owned(),
            owner: owner.to_owned(),
            meta: serde_json::json!({ "label": label }),
            hidden: false,
        };
        let picked = select_menu_entries(
            vec![
                mk("ReviewDB", "user-context", "vc-rdb-user-reviews", "View Reviews"),
                mk("ReviewDB", "user-profile-actions", "vc-rdb-user-reviews", "View Reviews"),
                mk("ReviewDB", "user-profile-overflow-menu", "vc-rdb-alt-id", "view reviews"),
                mk("OtherPlugin", "user-context", "vc-rdb-user-reviews", "View Reviews"),
            ],
            "user-context",
            MAX_INJECTED_ITEMS,
        );
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].owner, "ReviewDB");
        assert_eq!(picked[1].owner, "OtherPlugin");
    }

    #[test]
    fn locates_message_context_menu_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let found = locate(&image).expect("context_menu locator should resolve on macOS Mach-O");
        assert!(found.menu_from_entries > image.base, "{found:?}");
        assert!(found.join_menu_groups > image.base, "{found:?}");
        assert!(found.grow_one > image.base, "{found:?}");
        assert!(found.menu_item_new > image.base, "{found:?}");
        assert_ne!(found.menu_from_entries, found.join_menu_groups);
        assert_ne!(found.menu_from_entries, found.grow_one);
        assert_ne!(found.menu_from_entries, found.menu_item_new);

        let cap = locate_entity_capture_arm64(&image);
        assert!(cap.guild_menu.is_some(), "guild context menu capture");
        assert!(cap.channel_menu.is_some(), "channel context menu capture");
        assert!(cap.gdm_menu.is_some(), "gdm context menu capture");
        assert!(cap.user_menu.is_some(), "user context menu capture");
    }
}
