//! Observe native reply previews, forwarded headers and inline links without replacing their actions.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Code, Mnemonic, Register};

use super::super::{CallbackVtable, Div, surface_identity, surface_pointer};
use super::locate::{body, target};
use super::{CONTROLS, IMAGE, SURFACE_STYLE, surface_input};
use crate::api::{gateway, state};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::{extensions, message_decorations};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};

pub(super) const PREFIX: &str = "message-reply-context-";
static CONTEXT: OnceLock<usize> = OnceLock::new();
pub(super) static CAPTURE_ID: OnceLock<usize> = OnceLock::new();
static REPLY_MOVE: CallbackVtable = CallbackVtable::new(pointer::<false, 3> as *const c_void);
static REPLY_EXIT: CallbackVtable = CallbackVtable::new(pointer::<true, 3> as *const c_void);
static MOVE: CallbackVtable = CallbackVtable::new(pointer::<false, 3> as *const c_void);
static EXIT: CallbackVtable = CallbackVtable::new(pointer::<true, 3> as *const c_void);
static FORWARD_MOVE: CallbackVtable = CallbackVtable {
    size: size_of::<[usize; 4]>(),
    ..CallbackVtable::new(pointer::<false, 4> as *const c_void)
};
static FORWARD_EXIT: CallbackVtable = CallbackVtable {
    size: size_of::<[usize; 4]>(),
    ..CallbackVtable::new(pointer::<true, 4> as *const c_void)
};
static LINK_MOVE: CallbackVtable = CallbackVtable {
    size: size_of::<[usize; 5]>(),
    ..CallbackVtable::new(pointer::<false, 5> as *const c_void)
};
static LINK_EXIT: CallbackVtable = CallbackVtable {
    size: size_of::<[usize; 5]>(),
    ..CallbackVtable::new(pointer::<true, 5> as *const c_void)
};

// The Leyline accessibility builder and the hidden-text renderer both set
// this optional SharedString. The setter takes an owned Div and a string,
// checks the old tag through Div's ArenaRef, then moves the Div to its out
// parameter. Require agreement with layout on the Interactivity pointer.
fn context_field(image: &Image, setter: usize, div_field: usize) -> Option<usize> {
    let code = body(image, setter)?;
    let arg = |offset| {
        code.iter()
            .take_while(|i| i.mnemonic() != Mnemonic::Call)
            .any(|i| i.memory_base() == Register::R8 && i.memory_displacement64() as usize == offset)
    };
    if !arg(0)
        || !arg(2 * size_of::<usize>())
        || !code.iter().any(|i| {
            i.code() == Code::Mov_r32_imm32
                && i.op0_register() == Register::R8D
                && i.immediate32() as usize == size_of::<Div>()
        })
    {
        return None;
    }
    let getter = code.iter().position(|i| target(i).is_some())?;
    let [_, _, field, _, load, empty, skip, owned, ..] = &code[getter..] else {
        return None;
    };
    if field.mnemonic() != Mnemonic::Lea
        || field.memory_base() != Register::RAX
        || field.memory_index() != Register::None
        || load.code() != Code::Movzx_r32_rm8
        || load.memory_base() != Register::RAX
        || load.memory_displacement64() != field.memory_displacement64()
        || empty.mnemonic() != Mnemonic::Cmp
        || empty.immediate8() != u8::MAX
        || skip.mnemonic() != Mnemonic::Je
        || owned.mnemonic() != Mnemonic::Cmp
        || owned.immediate8() != 25
    {
        return None;
    }
    let deref = body(image, target(&code[getter])?)?;
    let arena = b"attempted to dereference an ArenaRef";
    if !deref.iter().any(|i| {
        i.is_ip_rel_memory_operand() && image.read(i.ip_rel_memory_address() as usize, arena.len()) == Some(arena)
    }) || !deref.windows(3).any(|p| {
        p[0].code() == Code::Mov_r64_rm64
            && p[0].op0_register() == Register::RAX
            && p[0].memory_base() == Register::RCX
            && p[0].memory_displacement64() as usize == div_field
            && p[2].mnemonic() == Mnemonic::Ret
    }) {
        return None;
    }
    Some(field.memory_displacement64() as usize)
}

fn locate(image: &Image, div_field: usize) -> Option<(usize, usize, usize)> {
    // Rust's format fragment starts with the literal length. Only the
    // native reply context creates this ID, using the enclosing row ID.
    let format = [PREFIX.len() as u8]
        .into_iter()
        .chain(PREFIX.bytes())
        .collect::<Vec<_>>();
    let replies = functions_referencing(image, &format);
    if replies.len() != 1 || replies.is_disjoint(&functions_referencing(image, b"JUMP_TO_REPLY")) {
        return None;
    }
    let hidden = functions_referencing(image, b"mana-aria-hidden-text")
        .into_iter()
        .flat_map(|entry| image.callees(entry, Callees::DIRECT))
        .collect::<BTreeSet<_>>();
    // The neighbouring name and description setters have the same ABI.
    // Only the ID is taken directly from an optional string in the closure,
    // with the presence check guarding Div copy, setter and move together.
    let mut anchors = functions_referencing(image, b"float-trigger").into_iter();
    let entry = anchors.next().filter(|_| anchors.next().is_none())?;
    let code = body(image, entry)?;
    let mut candidates = code.windows(4).enumerate().filter_map(|(index, p)| {
        let [test, _, skip, string] = p else { return None };
        if test.code() != Code::Cmp_rm8_imm8
            || test.immediate8() != u8::MAX
            || skip.mnemonic() != Mnemonic::Je
            || string.mnemonic() != Mnemonic::Lea
            || string.memory_base() != test.memory_base()
            || string.memory_displacement64() != test.memory_displacement64()
        {
            return None;
        }
        let mut calls = code[index + 4..]
            .iter()
            .take_while(|i| i.ip() < skip.near_branch_target())
            .filter_map(target);
        let (copy, setter, moved) = (calls.next()?, calls.next()?, calls.next()?);
        if copy != moved || calls.next().is_some() || !hidden.contains(&setter) {
            return None;
        }
        let (start, end) = image.function_bounds(entry)?;
        let id = flow::walk(image, start, end, |i, state| {
            if i.at == test.ip() as usize
                && let Some(mem) = i.mem
                && let Value::Offset {
                    from: Holder::Argument(1),
                    offset,
                } = state.address(mem, 0)
                && offset == string.memory_displacement64() as i64
            {
                return ControlFlow::Break(offset as usize);
            }
            ControlFlow::Continue(())
        })?;
        Some((context_field(image, setter, div_field)?, setter, id))
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

pub(super) fn prepare(image: &Image) {
    if let Some(sites) = SURFACE_STYLE.get().filter(|s| s.pointer_hits.is_some())
        && let Some((field, _, id)) = locate(image, sites.div_field)
    {
        let _ = CONTEXT.set(field);
        let _ = CAPTURE_ID.set(id);
    } else {
        crate::log("messages: native reply preview hover unavailable");
    }
}

fn source(name: &str, prefix: &str) -> Option<u64> {
    let digits = name.strip_prefix(prefix)?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&id| extensions::is_snowflake(id))
}

pub(super) unsafe fn capture(label: *const u8, prefix: &str) -> Option<[usize; 3]> {
    // SAFETY: the caller owns the label for this call. Both formatted
    // source IDs are too long for an inline SharedString.
    if unsafe { label.read() } != 25 {
        return None;
    }
    let name = unsafe { surface_identity::read_shared_text(&*label.cast(), prefix.len() + 20, IMAGE.get()) }?;
    let message = source(name, prefix)?;
    if gateway::private_preview(message) {
        return None;
    }
    let generation = state::account_generation();
    let channel = message_decorations::rendered_channel(message).filter(|&id| extensions::is_snowflake(id))?;
    Some([channel as usize, message as usize, generation as usize])
}

pub(super) unsafe fn attach(inter: *mut u8) {
    let links = gateway::observes_inline_links();
    let replies = gateway::observes_reply_previews();
    if !links && !replies {
        return;
    }
    let (Some(sites), Some(controls)) = (surface_input::POINTER.get(), CONTROLS.get()) else {
        return;
    };
    if links && let Some(style) = SURFACE_STYLE.get().filter(|style| style.pointer_hits.is_some()) {
        // SAFETY: layout owns this Interactivity and the linked callbacks.
        unsafe {
            let capture = message_decorations::link_hover::capture(inter, style.div_field);
            for (field, callback) in [(sites.movement, &LINK_MOVE), (sites.exit, &LINK_EXIT)] {
                surface_pointer::append(sites.grow, inter, field, capture, callback, controls.builders.allocate);
            }
        }
    }
    let Some(&field) = CONTEXT.get().filter(|_| replies) else {
        return;
    };
    // Also retire a prior capture if GPUI reused this Div for other content.
    let capture = unsafe { capture(inter.add(field), PREFIX) };
    // SAFETY: append reserves through the native Vec, preserving the
    // existing listeners and deduplicating repeated layouts.
    unsafe {
        for (field, callback) in [(sites.movement, &MOVE), (sites.exit, &EXIT)] {
            surface_pointer::append(sites.grow, inter, field, capture, callback, controls.builders.allocate);
        }
    }
}

pub(super) unsafe fn attach_reply(div: *mut Div, source: [usize; 3]) {
    let (Some(style), Some(sites), Some(controls)) =
        (SURFACE_STYLE.get(), surface_input::POINTER.get(), CONTROLS.get())
    else {
        return;
    };
    if div.is_null() || !gateway::observes_reply_previews() || source[2] as u64 != state::account_generation() {
        return;
    }
    // SAFETY: the Leyline closure just initialized this Div. Use dedicated
    // listeners so a later layout with no accessibility label cannot retire them.
    unsafe {
        let inter = div.cast::<u8>().add(style.div_field).cast::<*mut u8>().read_unaligned();
        if inter.is_null() {
            return;
        }
        for (field, callback) in [(sites.movement, &REPLY_MOVE), (sites.exit, &REPLY_EXIT)] {
            surface_pointer::append(sites.grow, inter, field, source, callback, controls.builders.allocate);
        }
    }
}

pub(super) unsafe fn attach_forward(div: *mut Div, source: [usize; 4]) {
    let (Some(style), Some(sites), Some(controls)) =
        (SURFACE_STYLE.get(), surface_input::POINTER.get(), CONTROLS.get())
    else {
        return;
    };
    if div.is_null()
        || source[2] as u64 != state::account_generation()
        || source[3] as u64 != forward_preview_generation()
    {
        return;
    }
    // SAFETY: the original constructor has finished building the Div.
    // Only the caller owns its native listener lists until we return.
    unsafe {
        let inter = div.cast::<u8>().add(style.div_field).cast::<*mut u8>().read_unaligned();
        if inter.is_null() {
            return;
        }
        for (field, callback) in [(sites.movement, &FORWARD_MOVE), (sites.exit, &FORWARD_EXIT)] {
            surface_pointer::append(sites.grow, inter, field, source, callback, controls.builders.allocate);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Preview {
    window: usize,
    channel: u64,
    message: u64,
    link: Option<(u64, u64)>,
    hit: usize,
    account: u64,
    observers: u64,
}

struct Tracker {
    event: &'static str,
    subscribed: fn() -> bool,
    current: Mutex<Option<Preview>>,
    delivered: Mutex<Option<Delivery>>,
    active_window: AtomicUsize,
    generation: AtomicU64,
}

#[derive(PartialEq)]
struct Delivery {
    account: u64,
    observers: u64,
    channel: u64,
    message: u64,
    link: Option<(u64, u64)>,
}

impl Delivery {
    fn visible(&self, event: &str) -> bool {
        if let Some((destination, target)) = self.link {
            return state::matches_inline_link(self.channel, self.message, destination, target);
        }
        // A historical reply can be mounted directly from native storage.
        // Its source ID needs no message body or referenced-message lookup.
        extensions::is_snowflake(self.message)
            && extensions::is_snowflake(self.channel)
            && !gateway::private_preview(self.message)
            && message_decorations::link_hover::visible(self.channel)
            && message_decorations::rendered_channel(self.message) == Some(self.channel)
            && if event == gateway::FORWARD_PREVIEW_HOVER {
                state::matches_forward_preview(self.channel, self.message)
            } else {
                state::reply_header_visible(self.message)
            }
    }
}

impl Tracker {
    const fn new(event: &'static str, subscribed: fn() -> bool) -> Self {
        Self {
            event,
            subscribed,
            current: Mutex::new(None),
            delivered: Mutex::new(None),
            active_window: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
        }
    }

    fn clear(&self) {
        let mut current = self.current.lock().unwrap_or_else(|error| error.into_inner());
        let mut delivered = self.delivered.lock().unwrap_or_else(|error| error.into_inner());
        self.generation.fetch_add(1, Ordering::Release);
        *current = None;
        *delivered = None;
        self.active_window.store(0, Ordering::Release);
    }

    fn deliver(&self, event: Delivery, entered: bool) -> bool {
        let valid = || {
            event.account == state::account_generation()
                && event.observers == self.generation.load(Ordering::Acquire)
                && (self.subscribed)()
        };
        if !valid() || entered && !event.visible(self.event) {
            return false;
        }
        // An edit or unmount can invalidate a queued enter. Only pair a
        // leave with a delivered enter, including after the pane closed.
        let mut current = self.delivered.lock().unwrap_or_else(|error| error.into_inner());
        if !valid() || (current.as_ref() == Some(&event)) == entered {
            return false;
        }
        *current = entered.then_some(event);
        true
    }
}

static REPLIES: Tracker = Tracker::new(gateway::REPLY_PREVIEW_HOVER, gateway::observes_reply_previews);
static FORWARDS: Tracker = Tracker::new(gateway::FORWARD_PREVIEW_HOVER, gateway::observes_forward_previews);
static LINKS: Tracker = Tracker::new(gateway::INLINE_LINK_HOVER, gateway::observes_inline_links);

pub(crate) fn reply_preview_generation() -> u64 {
    REPLIES.generation.load(Ordering::Acquire)
}

pub(crate) fn clear_reply_hover() {
    REPLIES.clear();
}

pub(crate) fn forward_preview_generation() -> u64 {
    FORWARDS.generation.load(Ordering::Acquire)
}

pub(crate) fn clear_forward_hover() {
    FORWARDS.clear();
}

#[cfg(test)]
pub(crate) fn inline_link_generation() -> u64 {
    LINKS.generation.load(Ordering::Acquire)
}

pub(crate) fn clear_link_hover() {
    LINKS.clear();
}

pub(crate) fn reply_hover_delivery(data: &str) -> Option<String> {
    header_delivery(&REPLIES, data)
}

pub(crate) fn forward_hover_delivery(data: &str) -> Option<String> {
    header_delivery(&FORWARDS, data)
}

fn header_delivery(tracker: &Tracker, data: &str) -> Option<String> {
    let (account, observers, channel, message, entered): (u64, u64, u64, u64, bool) =
        serde_json::from_str(data).ok()?;
    let event = Delivery {
        account,
        observers,
        channel,
        message,
        link: None,
    };
    tracker.deliver(event, entered).then(|| {
        serde_json::json!({
            "channelId": channel.to_string(),
            "messageId": message.to_string(),
            "entered": entered,
        })
        .to_string()
    })
}

pub(crate) fn link_hover_delivery(data: &str) -> Option<String> {
    let (key, entered): ([u64; 6], bool) = serde_json::from_str(data).ok()?;
    let [account, observers, channel, message, destination, target] = key;
    let event = Delivery {
        account,
        observers,
        channel,
        message,
        link: Some((destination, target)),
    };
    if !LINKS.deliver(event, entered) {
        return None;
    }
    Some(
        serde_json::json!({
            "channelId": channel.to_string(),
            "messageId": message.to_string(),
            "targetChannelId": destination.to_string(),
            "targetMessageId": target.to_string(),
            "entered": entered,
        })
        .to_string(),
    )
}

fn notify(tracker: &Tracker, target: Preview, entered: bool) {
    if target.account != state::account_generation()
        || target.observers != tracker.generation.load(Ordering::Acquire)
        || !(tracker.subscribed)()
    {
        return;
    }
    let data = if let Some((channel, message)) = target.link {
        let key = [
            target.account,
            target.observers,
            target.channel,
            target.message,
            channel,
            message,
        ];
        serde_json::json!([key, entered])
    } else {
        serde_json::json!([
            target.account,
            target.observers,
            target.channel,
            target.message,
            entered
        ])
    };
    crate::bridge::dispatch_account_event(tracker.event, data, target.account);
}

// A new hit can run before the old listener observes its exit. In either
// order emit one leave before one enter, including across windows.
fn transition(current: &mut Option<Preview>, preview: Preview, inside: bool) -> [Option<(Preview, bool)>; 2] {
    let same = current.is_some_and(|old| {
        Preview {
            hit: preview.hit,
            ..old
        } == preview
    });
    if same == inside {
        if inside {
            // A new layout can issue a fresh hitbox for the same preview.
            *current = Some(preview);
        }
        return [None, None];
    }
    let leave = current.take().map(|old| (old, false));
    *current = inside.then_some(preview);
    [leave, current.map(|new| (new, true))]
}

fn removed(current: &mut Option<Preview>, window: usize, contains: impl FnOnce(Preview) -> bool) -> Option<Preview> {
    let active = (*current)?;
    if active.window != window || contains(active) {
        return None;
    }
    current.take()
}

fn retire(window: Option<usize>, contains: impl Fn(Preview) -> bool) {
    for tracker in [&REPLIES, &FORWARDS, &LINKS] {
        retire_one(tracker, window, &contains);
    }
}

fn retire_one(tracker: &Tracker, window: Option<usize>, contains: impl FnOnce(Preview) -> bool) {
    let active = tracker.active_window.load(Ordering::Acquire);
    if active == 0 || window.is_some_and(|id| id != active) {
        return;
    }
    let previous = {
        let mut current = tracker.current.lock().unwrap_or_else(|error| error.into_inner());
        let Some(previous) = removed(&mut current, active, contains) else {
            return;
        };
        tracker.active_window.store(0, Ordering::Release);
        previous
    };
    notify(tracker, previous, false);
}

// An edit can remove the hovered span or header without a pointer event.
// Snapshot its identity before consulting state, then retire only that hit.
pub(crate) fn retire_edited_previews(account: u64, channel: &str, id: &str, patch: &serde_json::Value) {
    for tracker in [&REPLIES, &FORWARDS, &LINKS] {
        if tracker.active_window.load(Ordering::Acquire) == 0 {
            continue;
        }
        let Some(preview) = *tracker.current.lock().unwrap_or_else(|error| error.into_inner()) else {
            continue;
        };
        if preview.account != account || channel.parse() != Ok(preview.channel) || id.parse() != Ok(preview.message) {
            continue;
        }
        let gone = if let Some((destination, target)) = preview.link {
            patch.get("content").is_some()
                && !state::matches_inline_link(preview.channel, preview.message, destination, target)
        } else if tracker.event == gateway::FORWARD_PREVIEW_HOVER {
            ["message_reference", "message_snapshots", "type", "content"]
                .iter()
                .any(|key| patch.get(*key).is_some())
                && !state::matches_forward_preview(preview.channel, preview.message)
        } else {
            // A native historical reply need not exist in the local cache.
            patch.get("message_reference").is_some_and(serde_json::Value::is_null)
        };
        if gone {
            retire_one(tracker, Some(preview.window), |active| active != preview);
        }
    }
}

pub(crate) fn retire_deleted_previews(account: u64, channel: &str, ids: &[serde_json::Value]) {
    retire(None, |preview| {
        if preview.account != account || preview.channel.to_string() != channel {
            return true;
        }
        let source = preview.message.to_string();
        !ids.iter().any(|id| id.as_str() == Some(&source))
    });
}

// A virtualized row can disappear before receiving MouseExit. Check only
// the active window's native hit list, including GPUI's captured pointer.
pub(super) fn after_dispatch(window: usize, contains: impl Fn(usize) -> bool) {
    retire(Some(window), |preview| contains(preview.hit));
}

// Keyboard navigation or closing a pane can unmount the timeline without
// another pointer event. Check only active previews in their owning window.
pub(super) fn frame_drawn(window: usize) {
    retire(Some(window), |preview| {
        message_decorations::link_hover::visible(preview.channel)
    });
}

unsafe extern "C-unwind" fn pointer<const EXIT: bool, const N: usize>(
    capture: *const [usize; N],
    _event: *const u8,
    phase: u8,
    hitbox: usize,
    window: usize,
    _app: usize,
) {
    if phase != 1 || capture.is_null() {
        return;
    }
    let tracker = match N {
        3 if gateway::observes_reply_previews() => &REPLIES,
        4 if gateway::observes_forward_previews() => &FORWARDS,
        5 if gateway::observes_inline_links() => &LINKS,
        _ => return,
    };
    let Some(hits) = SURFACE_STYLE.get().and_then(|sites| sites.pointer_hits.as_ref()) else {
        return;
    };
    // SAFETY: GPUI supplies the registered capture, Window and Hitbox
    // until this callback returns. MouseExit needs no hit test.
    let payload = unsafe { capture.read() };
    if payload[..3] == surface_pointer::DETACHED {
        return;
    }
    let payload = payload.map(|value| value as u64);
    let (channel, message, generation) = (payload[0], payload[1], payload[2]);
    let link = match &payload[3..] {
        [destination, target] => Some((*destination, *target)),
        _ => None,
    };
    let hit = if EXIT {
        None
    } else {
        unsafe { hits.hovered_id(window, hitbox) }
    };
    // Wrapped and repeated spans can share a destination. An unrelated
    // miss cannot dismiss a hit from another fragment of the same link.
    // after_dispatch retires the active hit from GPUI's full list.
    if !EXIT && (link.is_some() && hit.is_none() || !message_decorations::link_hover::visible(channel)) {
        return;
    }
    let events = {
        let mut current = tracker.current.lock().unwrap_or_else(|error| error.into_inner());
        let observers = tracker.generation.load(Ordering::Acquire);
        if generation != state::account_generation() || matches!(&payload[3..], [captured] if *captured != observers) {
            return;
        }
        let events = transition(
            &mut current,
            Preview {
                window,
                channel,
                message,
                link,
                hit: hit.unwrap_or_default(),
                account: generation,
                observers,
            },
            hit.is_some(),
        );
        if events.iter().any(Option::is_some) {
            tracker
                .active_window
                .store(current.map_or(0, |preview| preview.window), Ordering::Release);
        }
        events
    };
    for (target, entered) in events.into_iter().flatten() {
        notify(tracker, target, entered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_preview_listeners_follow_only_named_after_subscriptions() {
        use crate::api::gateway::{
            Owner, REPLY_PREVIEW_HOVER, Verdict, after, before, observes_reply_previews, remove,
        };
        use crate::api::settings_model::tests::LOCK;

        let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let wildcard = after(Owner::new(), "*", |_, _| {});
        let unrelated = before(Owner::new(), REPLY_PREVIEW_HOVER, |_, _| Verdict::Pass);
        assert!(!observes_reply_previews());
        let first = after(Owner::new(), REPLY_PREVIEW_HOVER, |_, _| {});
        assert!(observes_reply_previews());
        let second = after(Owner::new(), REPLY_PREVIEW_HOVER, |_, _| {});
        remove(first);
        assert!(observes_reply_previews());
        remove(second);
        assert!(!observes_reply_previews());
        remove(unrelated);
        remove(wildcard);
    }

    #[test]
    fn reply_context_field_agrees_with_the_div_interactivity_layout() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let basics = super::super::super::locate::basics(&image).expect("GPUI builders");
        let sites = super::super::locate::surface_style(&image, &basics).expect("GPUI layout");
        let (context, setter, id) = locate(&image, sites.div_field).expect("reply preview context");
        assert!(id.is_multiple_of(8));
        crate::utils::arguments::forwards(&image, setter, 3).expect("owned Div accessibility setter");
        assert_ne!(context, sites.id_field);
        assert!(sites.pointer_hits.is_some());
        let input = surface_input::locate(&image).expect("movement and exit listener vectors");
        assert_ne!(input.movement, input.exit);
    }

    #[test]
    fn only_the_reply_context_names_a_source() {
        let source = |name: &str| source(name, PREFIX);
        let message = 1299876543210123456;
        assert_eq!(source(&format!("message-reply-context-{message}")), Some(message));
        for prefix in [
            "reply-bar-",
            "message-content-",
            "message-reply-context-0",
            "message-reply-context-+",
        ] {
            assert_eq!(source(&format!("{prefix}{message}")), None);
        }
        assert_eq!(source("message-reply-context-34"), None);
        assert_eq!(source(&format!("{PREFIX}{message}-avatar")), None);
    }

    #[test]
    fn inline_link_hover_rebinds_wrapped_spans_and_retires_only_the_closed_pane() {
        use crate::api::settings_model::tests::LOCK;

        let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let first = Preview {
            window: 1,
            channel: 123456789012345671,
            message: 123456789012345672,
            link: Some((123456789012345673, 123456789012345674)),
            hit: 5,
            account: state::account_generation(),
            observers: inline_link_generation(),
        };
        let wrapped = Preview { hit: 6, ..first };
        let mut current = Some(first);
        assert_eq!(transition(&mut current, wrapped, true), [None, None]);
        assert_eq!(
            removed(&mut current, first.window, |item| item.hit == wrapped.hit),
            None
        );
        let next = Preview {
            link: Some((123456789012345673, 123456789012345675)),
            hit: 7,
            ..first
        };
        assert_eq!(
            transition(&mut current, next, true),
            [Some((wrapped, false)), Some((next, true))]
        );
        *LINKS.current.lock().unwrap() = current;
        LINKS.active_window.store(next.window, Ordering::Release);
        extensions::record_active_channel(next.channel);
        frame_drawn(next.window);
        assert_eq!(*LINKS.current.lock().unwrap(), current);
        extensions::clear_active_channel();
        frame_drawn(next.window + 1);
        assert_eq!(*LINKS.current.lock().unwrap(), current);
        frame_drawn(next.window);
        assert_eq!(*LINKS.current.lock().unwrap(), None);
        assert_eq!(LINKS.active_window.load(Ordering::Acquire), 0);
    }

    #[test]
    fn reply_hover_retires_only_the_unmounted_pane_without_pointer_motion() {
        use crate::api::settings_model::tests::LOCK;

        let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let reply = Preview {
            window: 1,
            channel: 123456789012345671,
            message: 123456789012345672,
            link: None,
            hit: 5,
            account: state::account_generation(),
            observers: reply_preview_generation(),
        };
        let link = Preview {
            channel: reply.channel + 2,
            link: Some((reply.channel + 4, reply.channel + 5)),
            message: reply.message + 2,
            hit: 6,
            observers: inline_link_generation(),
            ..reply
        };
        *REPLIES.current.lock().unwrap() = Some(reply);
        REPLIES.active_window.store(reply.window, Ordering::Release);
        *LINKS.current.lock().unwrap() = Some(link);
        LINKS.active_window.store(link.window, Ordering::Release);
        extensions::record_active_channel(link.channel);
        frame_drawn(reply.window + 1);
        assert_eq!(*REPLIES.current.lock().unwrap(), Some(reply));
        frame_drawn(reply.window);
        assert_eq!(*REPLIES.current.lock().unwrap(), None);
        assert_eq!(REPLIES.active_window.load(Ordering::Acquire), 0);
        assert_eq!(*LINKS.current.lock().unwrap(), Some(link));
        extensions::clear_active_channel();
        frame_drawn(link.window);
        assert_eq!(*LINKS.current.lock().unwrap(), None);
    }

    #[test]
    fn inline_link_hover_edits_retire_only_disappearing_spans_and_headers() {
        use crate::api::settings_model::tests::LOCK;
        use serde_json::json;

        let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        let channel = 123456789012345671u64;
        let source = channel + 1;
        let destination = channel + 2;
        let target = channel + 3;
        let url = format!("https://discord.com/channels/@me/{destination}/{target}");
        state::ingest(
            "CHANNEL_CREATE",
            &json!({"id": channel.to_string(), "type": 1}).to_string(),
        );
        extensions::record_active_channel(channel);
        message_decorations::remember_rendered(channel, source);
        let link = Preview {
            window: 1,
            channel,
            message: source,
            link: Some((destination, target)),
            hit: 1,
            account: state::account_generation(),
            observers: inline_link_generation(),
        };
        let forward = Preview {
            window: 2,
            message: source + 4,
            link: None,
            observers: forward_preview_generation(),
            ..link
        };
        let reply = Preview {
            message: source + 5,
            observers: reply_preview_generation(),
            ..forward
        };
        let ingest = |event, message: u64, mut data: serde_json::Value| {
            data["channel_id"] = json!(channel.to_string());
            data["id"] = json!(message.to_string());
            state::ingest(event, &data.to_string());
        };
        let author = json!({"id": "223456789012345671"});
        ingest(
            "MESSAGE_CREATE",
            source,
            json!({"type":0, "author":author, "content":url}),
        );
        ingest(
            "MESSAGE_CREATE",
            forward.message,
            json!({
                "type":0, "author":author, "content":"", "message_reference":{"type":1},
                "message_snapshots":[{"message":{"content":"notice"}}]
            }),
        );
        for (tracker, preview) in [(&FORWARDS, forward), (&REPLIES, reply), (&LINKS, link)] {
            *tracker.current.lock().unwrap() = Some(preview);
            tracker.active_window.store(preview.window, Ordering::Release);
        }
        let update = |message, data| ingest("MESSAGE_UPDATE", message, data);
        update(source, json!({"content":format!("still here {url}")}));
        update(source, json!({"embeds":[]}));
        update(target, json!({"content":""}));
        update(reply.message, json!({"content":"changed"}));
        update(forward.message, json!({"message_reference":null}));
        assert_eq!(*LINKS.current.lock().unwrap(), Some(link));
        assert_eq!(*REPLIES.current.lock().unwrap(), Some(reply));
        assert_eq!(*FORWARDS.current.lock().unwrap(), Some(forward));
        update(source, json!({"content":format!("||{url}||")}));
        update(reply.message, json!({"message_reference":null}));
        update(forward.message, json!({"message_snapshots":[]}));
        for tracker in [&LINKS, &REPLIES, &FORWARDS] {
            assert_eq!(*tracker.current.lock().unwrap(), None);
            assert_eq!(tracker.active_window.load(Ordering::Acquire), 0);
        }
        state::reset();
    }

    #[test]
    fn forward_preview_hover_deletions_retire_only_the_active_source_across_windows() {
        use crate::api::settings_model::tests::LOCK;
        use serde_json::json;

        let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        let first = Preview {
            window: 1,
            channel: 123456789012345671,
            message: 123456789012345672,
            link: None,
            hit: 1,
            account: state::account_generation(),
            observers: forward_preview_generation(),
        };
        let reply = Preview {
            message: first.message + 1,
            observers: reply_preview_generation(),
            ..first
        };
        let link = Preview {
            window: 2,
            message: first.message + 2,
            link: Some((first.channel, first.message)),
            observers: inline_link_generation(),
            ..first
        };
        for (tracker, preview) in [(&FORWARDS, first), (&REPLIES, reply), (&LINKS, link)] {
            *tracker.current.lock().unwrap() = Some(preview);
            tracker.active_window.store(preview.window, Ordering::Release);
        }
        let channel = first.channel.to_string();
        let source = first.message.to_string();
        retire_deleted_previews(first.account.wrapping_sub(1), &channel, &[json!(source)]);
        let single = |channel: &str| {
            state::ingest("MESSAGE_DELETE", &json!({"channel_id":channel,"id":source}).to_string());
        };
        single(&(first.channel + 1).to_string());
        assert_eq!(*FORWARDS.current.lock().unwrap(), Some(first));
        single(&channel);
        single(&channel);
        assert_eq!(*FORWARDS.current.lock().unwrap(), None);
        assert_eq!(FORWARDS.active_window.load(Ordering::Acquire), 0);
        assert_eq!(*REPLIES.current.lock().unwrap(), Some(reply));
        assert_eq!(*LINKS.current.lock().unwrap(), Some(link));
        state::ingest(
            "MESSAGE_DELETE_BULK",
            &json!({"channel_id":channel, "ids":[null, reply.message.to_string(), link.message.to_string()]})
                .to_string(),
        );
        for tracker in [&REPLIES, &LINKS] {
            assert_eq!(*tracker.current.lock().unwrap(), None);
            assert_eq!(tracker.active_window.load(Ordering::Acquire), 0);
        }
        state::reset();
    }

    #[test]
    fn reply_hover_crossings_are_ordered_and_idempotent() {
        let first = Preview {
            window: 1,
            channel: 2,
            message: 3,
            link: None,
            hit: 5,
            account: 6,
            observers: 7,
        };
        let next = Preview { window: 2, ..first };
        let mut current = None;
        assert_eq!(transition(&mut current, first, true), [None, Some((first, true))]);
        assert_eq!(transition(&mut current, first, true), [None, None]);
        assert_eq!(
            transition(&mut current, next, true),
            [Some((first, false)), Some((next, true))]
        );
        assert_eq!(transition(&mut current, first, false), [None, None]);
        assert_eq!(transition(&mut current, next, false), [Some((next, false)), None]);
        assert_eq!(transition(&mut current, next, false), [None, None]);
        assert_eq!(current, None);
    }

    #[test]
    fn reply_hover_retires_a_missing_hit_once_and_skips_other_windows() {
        let row = Preview {
            window: 1,
            channel: 2,
            message: 3,
            link: None,
            hit: 5,
            account: 6,
            observers: 7,
        };
        let mut current = Some(row);
        assert_eq!(removed(&mut current, 2, |_| unreachable!()), None);
        let replacement = Preview { hit: 8, ..row };
        assert_eq!(transition(&mut current, replacement, true), [None, None]);
        assert_eq!(removed(&mut current, 1, |item| item.hit == 8), None);
        assert_eq!(removed(&mut current, 1, |item| item.hit == 5), Some(replacement));
        assert_eq!(removed(&mut current, 1, |_| unreachable!()), None);
        assert_eq!(transition(&mut current, row, false), [None, None]);
        for next in [Preview { account: 9, ..row }, Preview { observers: 10, ..row }] {
            current = Some(next);
            assert_eq!(transition(&mut current, row, false), [None, None]);
            assert_eq!(current, Some(next));
        }
    }
}
