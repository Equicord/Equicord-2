//! Read one rendered selection during GPUI mouse-up capture. The selection
//! endpoints use the list's row key, which is separate from the message id.
//! Keep no native references beyond the call. A completed drag carries its
//! owned text only until the bridge checks the active account and source.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::{direct_call, markup_code, press};
use crate::api::{gateway as events, state};
use crate::patches::gateway;
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};

const WORD: usize = size_of::<usize>();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Endpoints {
    borrow: usize,
    tags: [usize; 2],
}

impl Endpoints {
    // Both the list filter and the selected-text collector check the same
    // RefCell borrow count and the presence of the anchor and focus. Each
    // point begins with a full-width row key directly after its tag.
    fn locate(body: &[Instruction]) -> Option<Self> {
        let borrow = body.windows(2).find_map(|pair| {
            let [max, cmp] = pair else { return None };
            (max.code() == Code::Mov_r64_imm64
                && max.immediate64() == isize::MAX as u64
                && cmp.code() == Code::Cmp_rm64_r64
                && cmp.memory_base() == Register::RDX
                && cmp.op1_register() == max.op0_register())
            .then(|| cmp.memory_displacement64() as usize)
        })?;
        let mut tags = body
            .iter()
            .filter(|i| {
                i.code() == Code::Cmp_rm64_imm8
                    && i.memory_base() == Register::RDX
                    && i.memory_index() == Register::None
                    && i.immediate8() == 1
            })
            .map(|i| i.memory_displacement64() as usize);
        let tags = [tags.next()?, tags.next()?];
        if tags[0] != borrow + WORD
            || tags[1] <= tags[0]
            || !tags.iter().all(|&at| {
                body.iter().any(|i| {
                    i.code() == Code::Mov_r64_rm64
                        && i.memory_base() == Register::RDX
                        && i.memory_index() == Register::None
                        && i.memory_displacement64() as usize == at + WORD
                })
            })
        {
            return None;
        }
        Some(Self { borrow, tags })
    }

    unsafe fn matches(self, state: *const u8, key: usize) -> bool {
        // SAFETY: the capture owns a live selection Rc and the two readers
        // agree on the borrow counter and both point fields.
        let word = |offset| unsafe { state.add(offset).cast::<usize>().read_unaligned() };
        word(self.borrow) == 0 && self.tags.into_iter().all(|at| word(at) == 1 && word(at + WORD) == key)
    }
}

#[derive(Debug)]
struct Target {
    capture: usize,
    button: usize,
    getter: usize,
    key: usize,
    endpoints: Endpoints,
}

// RowView indexes the active rows and later passes that very same saved
// u64 as the third argument to the per-row selection filter. Its source is
// Arc<MessageRow>. The render reads the inner field from the selected row.
fn row_key(body: &[Instruction], filter: usize, render: &[Instruction]) -> Option<usize> {
    let call = body.iter().position(|i| direct_call(i) == Some(filter))?;
    let row = body[..call]
        .iter()
        .rev()
        .take_while(|i| i.mnemonic() != Mnemonic::Call)
        .find(|i| i.op0_register() == Register::R8)?;
    if row.code() != Code::Mov_r64_rm64 || row.memory_base() != Register::RBP {
        return None;
    }
    let saved = body[..call].windows(2).find_map(|pair| {
        let [load, store] = pair else { return None };
        (store.code() == Code::Mov_rm64_r64
            && store.memory_base() == Register::RBP
            && store.memory_displacement64() == row.memory_displacement64()
            && store.op1_register() == load.op0_register()
            && load.code() == Code::Mov_r64_rm64
            && !matches!(load.memory_base(), Register::RBP | Register::RSP | Register::None)
            && load.memory_index() == Register::None)
            .then(|| load.memory_displacement64() as usize)
    })?;
    let offset = saved.checked_sub(2 * WORD)?;
    render
        .windows(2)
        .any(|pair| {
            pair[0].mnemonic() == Mnemonic::Cmove
                && pair[1].code() == Code::Mov_r64_rm64
                && pair[1].memory_base() == pair[0].op0_register()
                && pair[1].memory_index() == Register::None
                && pair[1].memory_displacement64() as usize == offset
        })
        .then_some(offset)
}

fn capture(body: &[Instruction]) -> Option<usize> {
    // The selection mouse-up callback checks capture phase and primary
    // button, branching to the same return for either mismatch.
    body.windows(4).find_map(|part| {
        let [phase, skip, button, other] = part else {
            return None;
        };
        (phase.mnemonic() == Mnemonic::Test
            && phase.op0_register() == Register::R8L
            && phase.op1_register() == Register::R8L
            && skip.mnemonic() == Mnemonic::Je
            && button.code() == Code::Cmp_rm8_imm8
            && button.memory_base() == Register::RDX
            && button.memory_index() == Register::None
            && button.immediate8() == 2
            && other.mnemonic() == Mnemonic::Jne
            && other.near_branch_target() == skip.near_branch_target())
        .then(|| button.memory_displacement64() as usize)
    })
}

// Phoenix returns Option<String> via the first argument. Verify that the
// None arm writes -1 to the capacity word of that same return buffer.
fn writes_none(body: &[Instruction]) -> bool {
    body.windows(2).any(|part| {
        let [none, result] = part else { return false };
        let output = none.memory_base();
        none.code() == Code::Mov_rm64_imm32
            && none.immediate32() == u32::MAX
            && none.memory_displacement64() == 0
            && none.memory_index() == Register::None
            && output != Register::None
            && result.mnemonic() == Mnemonic::Mov
            && result.op0_register() == Register::RAX
            && result.op1_register() == output
            && body.iter().any(|i| {
                i.mnemonic() == Mnemonic::Mov && i.op0_register() == output && i.op1_register() == Register::RCX
            })
    })
}

fn locate(image: &Image, render: usize, movement: usize) -> Result<Target, String> {
    let candidates: BTreeSet<_> = image
        .functions_in_file(b"mana-gpui/src/components/selectable.rs")
        .into_iter()
        .map(|(entry, _)| entry)
        .collect();
    let render = markup_code(image, render).ok_or("message row render")?;
    let mut fields = Vec::new();
    for (entry, _) in image.functions_in_file(b"discord-desktop-chat/src/chat/row_view.rs") {
        for filter in image.callees(entry, Callees::DIRECT) {
            if candidates.contains(&filter)
                && let Some(endpoints) = markup_code(image, filter).as_deref().and_then(Endpoints::locate)
                && let Some(body) = markup_code(image, entry)
                && let Some(key) = row_key(&body, filter, &render)
            {
                fields.push((key, endpoints));
            }
        }
    }
    let [(key, endpoints)] = fields[..] else {
        return Err("row selection key and endpoints not unique".into());
    };
    let moved = image.callees(movement, Callees::DIRECT);
    let mut releases = Vec::new();
    for &site in &candidates {
        if let Some(body) = markup_code(image, site)
            && let Some(button) = capture(&body)
            && body
                .iter()
                .filter_map(direct_call)
                .any(|call| candidates.contains(&call) && moved.contains(&call))
        {
            releases.push((site, button));
        }
    }
    let [(capture, button)] = releases[..] else {
        return Err("selection mouse-up capture not unique".into());
    };
    // The movement listener reads the rendered text for drag-and-drop.
    // Its plain-text accessor first collects selected leaves, then formats
    // them as a String. Both steps have their own selectable.rs locations.
    let mut getters = Vec::new();
    for getter in moved {
        let Some(body) = markup_code(image, getter) else {
            continue;
        };
        let mut calls = body.iter().filter_map(direct_call);
        if let (Some(collect), Some(format)) = (calls.next(), calls.next())
            && candidates.contains(&collect)
            && candidates.contains(&format)
            && markup_code(image, collect).as_deref().and_then(Endpoints::locate) == Some(endpoints)
            && writes_none(&body)
            && body.windows(3).any(|part| {
                part[0].code() == Code::Mov_r64_rm64
                    && part[0].op0_register() == Register::RDX
                    && part[0].memory_base() == Register::RDX
                    && part[0].memory_displacement64() == 0
                    && direct_call(&part[2]) == Some(collect)
            })
        {
            getters.push(getter);
        }
    }
    let [getter] = getters[..] else {
        return Err("selected text accessor not unique".into());
    };
    arguments::forwards(image, capture, 5).map_err(|e| e.describe("selection mouse-up"))?;
    arguments::forwards(image, getter, 3).map_err(|e| e.describe("selected text"))?;
    Ok(Target {
        capture,
        button,
        getter,
        key,
        endpoints,
    })
}

static TARGET: OnceLock<Target> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) unsafe fn key(row: *const u8) -> usize {
    let Some(target) = TARGET.get() else { return 0 };
    // SAFETY: the caller owns this live MessageRow for its render.
    unsafe { row.add(target.key).cast::<usize>().read_unaligned() }
}

thread_local! {
    static SELECTED: Cell<Option<(u64, String)>> = const { Cell::new(None) };
}

pub(crate) struct Release;

pub(crate) fn release_scope() -> Release {
    SELECTED.take();
    Release
}

impl Drop for Release {
    fn drop(&mut self) {
        SELECTED.take();
    }
}

pub(super) fn take(account: u64) -> Option<String> {
    SELECTED
        .take()
        .and_then(|(owner, text)| (owner == account).then_some(text))
}

type Capture = extern "C-unwind" fn(*const *const u8, *const u8, u8, usize, usize);
type Getter = extern "C-unwind" fn(*mut [usize; 3], *const *const u8, usize) -> *mut [usize; 3];

// None, empty unallocated strings and malformed headers must never reach
// the host allocator. A zero-length string can still own a real buffer.
fn owns_buffer([cap, ptr, len]: [usize; 3]) -> bool {
    (1..=isize::MAX as usize).contains(&cap) && ptr != 0 && len <= cap && ptr.checked_add(cap).is_some()
}

// Only the bridge worker expands this private tuple into the public event.
// A plugin reload, account switch or intervening edit retires queued text.
pub(crate) fn delivery(event: &str, data: String) -> Option<String> {
    if event != events::MESSAGE_SELECTION {
        return Some(data);
    }
    let (generation, account, channel, message, text): (u64, u64, u64, u64, String) =
        serde_json::from_str(&data).ok()?;
    if !events::observes_message_selections()
        || generation != press::generation()
        || account != state::account_generation()
        || !state::matches_message_selection(channel, message, &text)
    {
        return None;
    }
    Some(
        serde_json::json!({
            "channelId": channel.to_string(),
            "messageId": message.to_string(),
            "selectedText": text,
        })
        .to_string(),
    )
}

extern "C-unwind" fn released(owner: *const *const u8, event: *const u8, phase: u8, window: usize, app: usize) {
    // SAFETY: the hook publishes the five-argument mouse-up entry first.
    let original: Capture = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    original(owner, event, phase, window, app);
    if phase != 1 {
        return;
    }
    let Some(row) = press::released_row(window) else {
        return;
    };
    let Some(target) = TARGET.get() else { return };
    let account = state::account_generation();
    // SAFETY: the listener closure holds its selection Rc throughout this
    // call. A pending, same-window message press is required before reading.
    if unsafe { *event.add(target.button) } != 2
        || !unsafe { target.endpoints.matches(*owner, row.key) }
        || gateway::allocator() == 0
        || !crate::plugin_api::notifications::card::focused()
    {
        return;
    }
    // SAFETY: this is the same accessor that the movement handler calls
    // with its borrowed Rc and live App, returning Option<String> by sret.
    let getter: Getter = unsafe { std::mem::transmute(target.getter) };
    let mut raw = [0; 3];
    getter(&mut raw, owner, app);
    if !owns_buffer(raw) {
        return;
    }
    let [cap, ptr, len] = raw;
    if (1..=16 * 1024).contains(&len) {
        // SAFETY: the owned native String keeps this buffer alive until free.
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        if let Ok(text) = std::str::from_utf8(bytes)
            && state::matches_message_selection(row.channel, row.message, text)
            && account == state::account_generation()
            && press::released_row(window) == Some(row)
        {
            if !row.dragged {
                SELECTED.set(Some((account, text.to_owned())));
            } else if press::consume_drag(window, row) {
                let packet = serde_json::json!([row.generation, account, row.channel, row.message, text]);
                crate::bridge::dispatch_event(events::MESSAGE_SELECTION, packet);
            }
        }
    }
    // SAFETY: the plain-text getter returns an owned String from Phoenix's allocator.
    unsafe { gateway::free(ptr, cap) };
}

pub(super) fn install(image: &Image, render: usize, movement: usize) -> Result<(), String> {
    let target = locate(image, render, movement)?;
    let entry = target.capture;
    TARGET.set(target).map_err(|_| "selection already installed")?;
    // SAFETY: both the typed callback and the getter were validated above.
    let hook = unsafe { Hook::install(entry, released as *const () as usize, &ORIGINAL) }?;
    std::mem::forget(hook);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_selection_rejects_none_and_invalid_native_string_headers() {
        assert!(!owns_buffer([usize::MAX, 1, 0]));
        assert!(!owns_buffer([isize::MAX as usize + 1, 1, 0]));
        assert!(!owns_buffer([0, 1, 0]));
        assert!(!owns_buffer([8, 0, 4]));
        assert!(!owns_buffer([8, usize::MAX - 4, 4]));
        assert!(!owns_buffer([8, 1, 9]));
        assert!(owns_buffer([8, 1, 0]));
        assert!(owns_buffer([8, 1, 8]));
    }

    #[test]
    fn message_selection_links_native_row_filter_to_mouse_up_and_drag_text() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let render = super::super::locate_message_row_render(&image).unwrap();
        let (_, movement) = press::locate(&image).unwrap();
        let target = locate(&image, render, movement).unwrap();
        assert_ne!(
            target.key,
            super::super::locate_row_fields(&image, render).unwrap().message
        );
    }

    #[test]
    fn message_selection_requires_both_endpoints_and_clears_on_a_cancelled_release() {
        let endpoints = Endpoints {
            borrow: 0,
            tags: [WORD, WORD * 3],
        };
        let key = 1_555_555_111_222_333_444usize;
        let matches = |words: [usize; 5]| {
            // SAFETY: this aligned array holds both complete test points.
            unsafe { endpoints.matches(words.as_ptr().cast(), key) }
        };
        assert!(matches([0, 1, key, 1, key]));
        assert!(!matches([0, 1, key, 1, key + 1]));
        assert!(!matches([0, 1, key + 1, 1, key]));
        assert!(!matches([1, 1, key, 1, key]));
        assert!(!matches([0, 0, key, 1, key]));
        let scope = Release;
        SELECTED.set(Some((1, "selected".into())));
        drop(scope);
        assert_eq!(take(1), None);
        SELECTED.set(Some((1, "selected".into())));
        assert_eq!(take(2), None);
        assert_eq!(take(1), None);
        SELECTED.set(Some((2, "selected".into())));
        assert_eq!(take(2).as_deref(), Some("selected"));
    }
}
