use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};

use super::{Frame, Lease, Slot, locate};
use crate::api::state;
use crate::plugin_api::member_list_decorators::{Row, refresh_row};
use crate::plugin_api::{chat_buttons, extensions};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static SLOTS: OnceLock<Mutex<[Slot; 2]>> = OnceLock::new();
static TARGETS: OnceLock<locate::Targets> = OnceLock::new();
static LIST: AtomicUsize = AtomicUsize::new(0);
static LABEL: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static DRAW: Cell<Option<Frame>> = const { Cell::new(None) };
}

struct Restore(Option<Frame>);
impl Drop for Restore {
    fn drop(&mut self) {
        DRAW.set(self.0);
    }
}

fn slots() -> MutexGuard<'static, [Slot; 2]> {
    SLOTS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn begin(index: usize, account: u64, channel: u64, guild: Option<u64>) -> Lease {
    let mut slots = slots();
    // A move between panes need not detach the conversation.
    if slots[1 - index].lease.channel == channel {
        slots.swap(0, 1);
    }
    slots[index].begin(account, channel, guild)
}

fn refresh(lease: Lease) {
    let channel = lease.channel;
    refresh_row(if lease.guild.is_some() {
        Row::Channel { channel }
    } else {
        Row::Dm { channel }
    });
}

fn pane(channel: u64) -> Option<usize> {
    if !extensions::is_snowflake(channel) {
        return None;
    }
    let main = chat_buttons::MAIN_CHANNEL.load(Ordering::Acquire);
    let side = crate::patches::sidebar_chat::active();
    match (main == channel, side == channel) {
        (true, false) => Some(0),
        (false, true) => Some(1),
        _ => None,
    }
}

pub(crate) fn include(mut snapshot: Value, channel: u64, bounds: Option<(u64, u64)>) -> Value {
    if snapshot["unread"] == true
        && SLOTS.get().is_some()
        && let (Some(index), Some(bounds)) = (pane(channel), bounds)
        && let Some(value) = slots()[index].get(state::account_generation(), channel, bounds)
    {
        snapshot["mountedUnread"] = json!({"count":value.count,"estimated":value.estimated});
    }
    snapshot
}

pub(crate) fn clear_account() {
    if SLOTS.get().is_none() {
        return;
    }
    for slot in &mut *slots() {
        slot.forget();
    }
}

fn invalidate(affected: impl Fn(Lease) -> bool) {
    if SLOTS.get().is_none() {
        return;
    }
    let changed = {
        let mut slots = slots();
        slots.each_mut().map(|slot| {
            let lease = slot.lease;
            (lease.channel != 0 && affected(lease) && slot.forget()).then_some(lease)
        })
    };
    for lease in changed.into_iter().flatten() {
        refresh(lease);
    }
}

pub(crate) fn forget(channel: u64) {
    invalidate(|lease| lease.channel == channel);
}

pub(crate) fn ingest(event: &str, data: &Value) {
    invalidate(|lease| lease.affected(event, data));
}

// This selector immediately precedes the sum of loaded, cached and pending
// rows. It cannot run on the frozen entry snapshot path.
extern "C-unwind" fn pending(out: usize, model: usize, channel: u64, boundary: u64) -> usize {
    type Original = extern "C-unwind" fn(usize, usize, u64, u64) -> usize;
    // SAFETY: the unique selector call forwards the same four arguments.
    let original: Original = unsafe { std::mem::transmute(PENDING.load(Ordering::Acquire)) };
    let result = original(out, model, channel, boundary);
    if let Some(mut frame) = DRAW.get()
        && frame.lease.channel == channel
    {
        frame.boundary = Some(boundary);
        DRAW.set(Some(frame));
    }
    result
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn label(
    out: *mut u8,
    model: usize,
    channel: u64,
    marker: u64,
    rows: usize,
    locale: usize,
    format: usize,
    time: usize,
    now: u64,
) -> *mut u8 {
    type Original = extern "C-unwind" fn(*mut u8, usize, u64, u64, usize, usize, usize, usize, u64) -> *mut u8;
    // SAFETY: the checked builder receives an output pointer, model,
    // channel, marker and the five remaining arguments on the stack.
    let original: Original = unsafe { std::mem::transmute(LABEL.load(Ordering::Acquire)) };
    let result = original(out, model, channel, marker, rows, locale, format, time, now);
    if let (Some(mut frame), Some(layout)) = (DRAW.get(), TARGETS.get())
        && frame.lease.channel == channel
        && frame.boundary.is_some()
        && result == out
        && !out.is_null()
        // SAFETY: on an absent label only the leading tag is initialized.
        && unsafe { out.cast::<u64>().read_unaligned() } != u64::MAX
    {
        // SAFETY: both values were moved into this owned result after the
        // native formatter call. The returned text remains Phoenix's.
        let count = unsafe { out.add(layout.count).cast::<u64>().read_unaligned() };
        let estimated = unsafe { out.add(layout.estimated).read() };
        if let Ok(count) = count.try_into()
            && estimated <= 1
        {
            frame.result = Some((count, estimated == 1));
            DRAW.set(Some(frame));
        }
    }
    result
}

extern "C-unwind" fn list(out: usize, pane_view: *const u8, context: usize, window: usize, app: usize) -> usize {
    type Original = extern "C-unwind" fn(usize, *const u8, usize, usize, usize) -> usize;
    // SAFETY: the list wrapper borrows the pane while rendering its children.
    let original: Original = unsafe { std::mem::transmute(LIST.load(Ordering::Acquire)) };
    let _restore = Restore(DRAW.take());
    let Some(layout) = TARGETS.get() else {
        return original(out, pane_view, context, window, app);
    };
    // SAFETY: the wrapper checks this channel variant before borrowing its ID.
    if pane_view.is_null() || unsafe { pane_view.cast::<u32>().read_unaligned() } != 1 {
        return original(out, pane_view, context, window, app);
    }
    let channel = unsafe { pane_view.add(layout.channel).cast::<u64>().read_unaligned() };
    let Some(index) = pane(channel) else {
        return original(out, pane_view, context, window, app);
    };
    let account = state::account_generation();
    let Some((guild, bounds)) = state::mounted_read_context(channel) else {
        forget(channel);
        return original(out, pane_view, context, window, app);
    };
    let lease = begin(index, account, channel, guild);
    DRAW.set(Some(Frame {
        lease,
        boundary: None,
        result: None,
    }));
    let result = original(out, pane_view, context, window, app);
    if let Some(frame) = DRAW.take()
        && pane(channel) == Some(index)
        && account == state::account_generation()
    {
        let value = frame
            .finish(Some(bounds))
            .filter(|_| state::mounted_read_context(channel) == Some((guild, bounds)));
        if slots()[index].publish(lease, value) {
            refresh(lease);
        }
    }
    result
}

pub(crate) fn install(image: &Image) -> Result<usize, String> {
    let found = locate::locate(image)?;
    let entry = found.list;
    let hooks = [
        (found.pending, pending as *const () as usize, &PENDING),
        (found.label, label as *const () as usize, &LABEL),
        (found.list, list as *const () as usize, &LIST),
    ];
    TARGETS.set(found).map_err(|_| "unread observer already installed")?;
    // SAFETY: all three ABIs and the live path are verified before installation.
    unsafe { Hook::install_all(&hooks) }.map_err(|(_, error)| error)?;
    Ok(entry)
}

#[cfg(test)]
#[test]
fn mounted_unread_store_keeps_only_an_attached_live_result_for_the_current_account() {
    use super::Count;
    use crate::api::settings_model::tests::LOCK;

    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    state::reset();
    let main = 123456789012345670u64;
    let side = main + 1;
    let ready = json!({
        "user":{"id":"1"},
        "guilds":[{"id":"10","channels":[{"id":main.to_string(),"type":0,"last_message_id":"103"}]}],
        "private_channels":[{"id":side.to_string(),"type":1,"last_message_id":"103"}],
        "read_state":[
            {"id":main.to_string(),"last_message_id":"100"},
            {"id":side.to_string(),"last_message_id":"100"}
        ]
    });
    state::ingest("READY", &ready.to_string());
    let account = state::account_generation();
    let bounds = (100, 103);
    assert_eq!(state::mounted_read_context(main), Some((Some(10), bounds)));
    assert_eq!(state::mounted_read_context(side), Some((None, bounds)));
    let snapshot = |channel: u64| {
        serde_json::from_str::<Value>(&state::query_json("channelReadState", &channel.to_string(), "")).unwrap()
    };
    chat_buttons::MAIN_CHANNEL.store(main, Ordering::Release);
    let publish = |index, channel, guild, estimated| {
        let lease = begin(index, account, channel, guild);
        assert!(slots()[index].publish(
            lease,
            Some(Count {
                bounds,
                count: 3,
                estimated
            })
        ));
        lease
    };
    let lease = publish(0, main, Some(10), false);
    publish(1, side, None, true);
    assert_eq!(snapshot(main)["mountedUnread"], json!({"count":3,"estimated":false}));
    // A slot alone is insufficient. The channel must still be mounted.
    assert!(snapshot(side).get("mountedUnread").is_none());
    state::ingest("GUILD_ROLE_DELETE", r#"{"guild_id":"10","role_id":"9"}"#);
    assert!(snapshot(main).get("mountedUnread").is_none());
    assert_ne!(slots()[0].lease, lease);
    assert!(slots()[1].get(account, side, bounds).is_some());
    publish(0, main, Some(10), false);
    state::ingest(
        "MESSAGE_ACK",
        &json!({"channel_id":main.to_string(),"message_id":"103"}).to_string(),
    );
    assert_eq!(snapshot(main)["unread"], false);
    assert!(state::mounted_read_context(main).is_none());
    assert!(slots()[0].value.is_none());
    chat_buttons::MAIN_CHANNEL.store(side, Ordering::Release);
    begin(0, account, side, None);
    assert_eq!(snapshot(side)["mountedUnread"], json!({"count":3,"estimated":true}));
    crate::plugin_api::composer::forget_channel(side);
    assert!(snapshot(side).get("mountedUnread").is_none());
    let stale = publish(0, side, None, true);
    state::ingest("USER_UPDATE", r#"{"id":"2"}"#);
    assert_ne!(state::account_generation(), account);
    assert_ne!(slots()[0].lease, stale);
    assert!(snapshot(side).is_null());
    state::reset();
}
