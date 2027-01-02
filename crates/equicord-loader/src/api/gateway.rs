use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{Map, Value, value::RawValue};

use super::RequestScope;
use crate::log;

pub enum Verdict {
    Pass,
    Replace(String),
    Drop,
}

type Before = Arc<dyn Fn(&str, &str) -> Verdict + Send + Sync>;
type After = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone)]
enum Handler {
    Before(Before),
    After(After),
}

// Who registered an entry. One owner's "*" entry is skipped for an event its
// own named entry of the same kind already takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Owner(u64);

impl Owner {
    pub fn new() -> Owner {
        Owner(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for Owner {
    fn default() -> Owner {
        Owner::new()
    }
}

struct Entry {
    id: u64,
    owner: Owner,
    event: String,
    handler: Handler,
}

static ENTRIES: RwLock<Vec<Entry>> = RwLock::new(Vec::new());
static ENTRIES_COUNT: AtomicUsize = AtomicUsize::new(0);
static OUTBOUND_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(crate) const MESSAGE_CLICK: &str = "equicord:message-click";
static MESSAGE_CLICK_LISTENERS: AtomicUsize = AtomicUsize::new(0);
pub(crate) const MESSAGE_SELECTION: &str = "equicord:message-selection";
#[cfg(all(windows, target_arch = "x86_64"))]
static MESSAGE_SELECTION_LISTENERS: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) const REPLY_PREVIEW_HOVER: &str = "equicord:reply-preview-hover";
#[cfg(all(windows, target_arch = "x86_64"))]
static REPLY_PREVIEW_LISTENERS: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) const FORWARD_PREVIEW_HOVER: &str = "equicord:forward-preview-hover";
#[cfg(all(windows, target_arch = "x86_64"))]
static FORWARD_PREVIEW_LISTENERS: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) const INLINE_LINK_HOVER: &str = "equicord:inline-link-hover";
#[cfg(all(windows, target_arch = "x86_64"))]
static INLINE_LINK_LISTENERS: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
static KEY_LISTENERS: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
static OUTBOUND_PENDING: AtomicBool = AtomicBool::new(false);
static OUTBOUND_QUEUE: Mutex<VecDeque<(RequestScope, String)>> = Mutex::new(VecDeque::new());
const MAX_QUEUED_SENDS: usize = 64;

pub fn has_queued_sends() -> bool {
    OUTBOUND_PENDING.load(Ordering::Acquire)
}

pub fn enqueue_send(op: u8, d: &serde_json::Value) -> Result<(), String> {
    enqueue_scoped(op, d, RequestScope::account())
}

pub(crate) fn discard_stale_sends() {
    if has_queued_sends() {
        let mut q = OUTBOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        q.retain(|(scope, _)| scope.active());
        OUTBOUND_PENDING.store(!q.is_empty(), Ordering::Release);
    }
    if has_local_frames()
        && let Ok(mut queue) = LOCAL.lock()
    {
        queue.retain(|(scope, _)| scope.active());
        LOCAL_PENDING.store(!queue.is_empty(), Ordering::Release);
    }
}

pub(crate) fn enqueue_scoped(op: u8, d: &serde_json::Value, scope: RequestScope) -> Result<(), String> {
    let wire = serde_json::json!({ "op": op, "d": d }).to_string();
    queue_send(scope, wire)?;
    crate::patches::gateway::send_queued();
    Ok(())
}

fn queue_send(scope: RequestScope, wire: String) -> Result<(), String> {
    let mut q = OUTBOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if !scope.active() {
        return Err("the gateway request has expired".into());
    }
    if q.len() >= MAX_QUEUED_SENDS {
        q.retain(|(scope, _)| scope.active());
        if q.len() >= MAX_QUEUED_SENDS {
            return Err(format!("{MAX_QUEUED_SENDS} gateway frames are already waiting"));
        }
    }
    q.push_back((scope, wire));
    OUTBOUND_PENDING.store(true, Ordering::Release);
    Ok(())
}

// Hand off a batch without holding the queue lock across native calls.
// Check each lease as its frame is requested. An earlier native call may
// have retired the rest of this plugin's frames or changed the account.
pub(crate) fn queued_sends() -> impl Iterator<Item = String> {
    let batch = if has_queued_sends() {
        let mut q = OUTBOUND_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        OUTBOUND_PENDING.store(false, Ordering::Release);
        std::mem::take(&mut *q)
    } else {
        VecDeque::new()
    };
    batch
        .into_iter()
        .filter_map(|(scope, wire)| scope.active().then_some(wire))
}

#[cfg(test)]
pub fn drain_queued_sends() -> Vec<String> {
    queued_sends().collect()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observes_keys() -> bool {
    KEY_LISTENERS.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observes_reply_previews() -> bool {
    REPLY_PREVIEW_LISTENERS.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observes_forward_previews() -> bool {
    FORWARD_PREVIEW_LISTENERS.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observes_inline_links() -> bool {
    INLINE_LINK_LISTENERS.load(Ordering::Acquire)
}

pub(crate) fn observes_message_clicks() -> bool {
    MESSAGE_CLICK_LISTENERS.load(Ordering::Acquire) != 0
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observes_message_selections() -> bool {
    MESSAGE_SELECTION_LISTENERS.load(Ordering::Acquire) != 0
}

pub(crate) fn observes_message_presses() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if observes_message_selections() {
        return true;
    }
    observes_message_clicks()
}

fn publish_subscriptions(entries: std::sync::RwLockWriteGuard<'_, Vec<Entry>>) {
    ENTRIES_COUNT.store(entries.len(), Ordering::Release);
    let out = entries.iter().filter(|e| e.event.starts_with("equicord:out:")).count();
    OUTBOUND_COUNT.store(out, Ordering::Release);
    let clicks = entries.iter().filter(|e| e.event == MESSAGE_CLICK).count();
    let previous = MESSAGE_CLICK_LISTENERS.swap(clicks, Ordering::AcqRel);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let (before, after) = {
        KEY_LISTENERS.store(
            entries
                .iter()
                .any(|entry| matches!(entry.event.as_str(), "equicord:keydown" | "equicord:keyup")),
            Ordering::Release,
        );
        let selections = entries
            .iter()
            .filter(|entry| matches!(entry.handler, Handler::After(_)) && entry.event == MESSAGE_SELECTION)
            .count();
        let prior = MESSAGE_SELECTION_LISTENERS.swap(selections, Ordering::AcqRel);
        if previous != clicks || prior != selections {
            crate::plugin_api::message_decorations::press::invalidate();
        }
        (previous + prior, clicks + selections)
    };
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let (before, after) = (previous, clicks);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let (previews_changed, forwards_changed, links_changed) = {
        let changed = |event: &str, listeners: &AtomicBool| {
            let active = entries
                .iter()
                .any(|entry| matches!(entry.handler, Handler::After(_)) && entry.event == event);
            listeners.swap(active, Ordering::AcqRel) != active
        };
        (
            changed(REPLY_PREVIEW_HOVER, &REPLY_PREVIEW_LISTENERS),
            changed(FORWARD_PREVIEW_HOVER, &FORWARD_PREVIEW_LISTENERS),
            changed(INLINE_LINK_HOVER, &INLINE_LINK_LISTENERS),
        )
    };
    // Install or release native listeners on rows already in view. Do
    // not hold the gateway registry while scheduling a GPUI redraw.
    drop(entries);
    #[cfg(all(windows, target_arch = "x86_64"))]
    if previews_changed || forwards_changed || links_changed {
        if previews_changed {
            crate::components::gpui::surface_hooks::clear_reply_hover();
        }
        if forwards_changed {
            crate::components::gpui::surface_hooks::clear_forward_hover();
        }
        if links_changed {
            crate::components::gpui::surface_hooks::clear_link_hover();
        }
        crate::plugin_api::message_decorations::request_redraw();
    }
    if (before == 0) != (after == 0) {
        crate::plugin_api::message_decorations::request_redraw();
    }
}

fn add(owner: Owner, event: &str, handler: Handler) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut entries) = ENTRIES.write() {
        entries.push(Entry {
            id,
            owner,
            event: event.to_owned(),
            handler,
        });
        publish_subscriptions(entries);
    }
    id
}

pub fn before(owner: Owner, event: &str, handler: impl Fn(&str, &str) -> Verdict + Send + Sync + 'static) -> u64 {
    add(owner, event, Handler::Before(Arc::new(handler)))
}

pub fn after(owner: Owner, event: &str, handler: impl Fn(&str, &str) + Send + Sync + 'static) -> u64 {
    add(owner, event, Handler::After(Arc::new(handler)))
}

pub fn remove(id: u64) {
    if let Ok(mut entries) = ENTRIES.write() {
        entries.retain(|entry| entry.id != id);
        publish_subscriptions(entries);
    }
}

pub fn has_before(event: &str) -> bool {
    if ENTRIES_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    ENTRIES.read().is_ok_and(|entries| {
        entries
            .iter()
            .any(|entry| matches!(entry.handler, Handler::Before(_)) && entry.event == event)
    })
}

pub fn has_after(event: &str) -> bool {
    if ENTRIES_COUNT.load(Ordering::Acquire) == 0 {
        return false;
    }
    ENTRIES.read().is_ok_and(|entries| {
        entries
            .iter()
            .any(|entry| matches!(entry.handler, Handler::After(_)) && entry.event == event)
    })
}

#[cfg(all(test, feature = "quickjs"))]
pub fn registered(event: &str) -> usize {
    ENTRIES
        .read()
        .map_or(0, |entries| entries.iter().filter(|entry| entry.event == event).count())
}

fn handlers(event: &str) -> Vec<Handler> {
    ENTRIES
        .read()
        .map(|entries| {
            let named = |entry: &&Entry| entry.event == event;
            let wildcard = |entry: &&Entry| {
                entry.event == "*"
                    && !event.starts_with("equicord:")
                    && !entries.iter().filter(named).any(|other| {
                        other.owner == entry.owner
                            && matches!(
                                (&other.handler, &entry.handler),
                                (Handler::Before(_), Handler::Before(_)) | (Handler::After(_), Handler::After(_))
                            )
                    })
            };
            entries
                .iter()
                .filter(|entry| named(entry) || wildcard(entry))
                .map(|entry| entry.handler.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub struct Dispatch {
    event: String,
    data: String,
    original_user: Option<Value>,
    after: Vec<After>,
    ingest_state: bool,
    pub frame: Option<Vec<u8>>,
}

impl Dispatch {
    pub fn finish(self) {
        if self.ingest_state {
            crate::api::state::ingest_gateway(&self.event, &self.data, self.original_user.as_ref());
        }
        for handler in self.after {
            handler(&self.event, &self.data);
        }
    }
}

pub const LOCAL_EVENTS: [&str; 11] = [
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
    "MESSAGE_DELETE",
    "MESSAGE_DELETE_BULK",
    "MESSAGE_REACTION_ADD",
    "MESSAGE_REACTION_REMOVE",
    "TYPING_START",
    "PRESENCE_UPDATE",
    "CHANNEL_UPDATE",
    "THREAD_UPDATE",
    "CALL_UPDATE",
];
pub(crate) const LOCAL_QUEUE: usize = 64;

enum LocalEvent {
    Gateway(&'static str, String),
    Preview {
        id: u64,
        data: String,
    },
    MessagePatch {
        channel_id: String,
        message_id: String,
        guild_id: Option<String>,
        fields: Map<String, Value>,
        refresh_accessories: bool,
    },
}

pub(crate) struct LocalFrame {
    pub(crate) bytes: Vec<u8>,
    pub(crate) native_only: bool,
    pub(crate) updated_message: Option<LocalMessageUpdate>,
}

pub(crate) struct LocalMessageUpdate {
    pub(crate) channel_id: String,
    pub(crate) message_id: String,
    pub(crate) refresh_accessories: bool,
}

static LOCAL: Mutex<VecDeque<(RequestScope, LocalEvent)>> = Mutex::new(VecDeque::new());
static LOCAL_READY: AtomicBool = AtomicBool::new(false);
static LOCAL_PENDING: AtomicBool = AtomicBool::new(false);

// Phoenix can retain a native-only row past plugin unload, account changes
// and local deletes. Keep only the generated IDs for the process lifetime.
// The 512 KiB cap refuses new previews while protecting every retained row.
const MAX_PREVIEWS: usize = 65_536;
static PRIVATE_PREVIEWS: RwLock<Vec<u64>> = RwLock::new(Vec::new());
static FIRST_PREVIEW: AtomicU64 = AtomicU64::new(u64::MAX);

pub(crate) fn private_preview(message: u64) -> bool {
    message >= FIRST_PREVIEW.load(Ordering::Acquire)
        && PRIVATE_PREVIEWS
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .binary_search(&message)
            .is_ok()
}

fn remember_preview(ids: &mut Vec<u64>, message: u64) -> bool {
    let Err(index) = ids.binary_search(&message) else {
        return true;
    };
    if ids.len() >= MAX_PREVIEWS {
        return false;
    }
    ids.insert(index, message);
    true
}

pub fn enable_local() {
    LOCAL_READY.store(true, Ordering::Release);
}

pub fn disable_local() {
    if let Ok(mut queue) = LOCAL.lock() {
        LOCAL_READY.store(false, Ordering::Release);
        queue.clear();
        LOCAL_PENDING.store(false, Ordering::Release);
    }
}

pub fn has_local_frames() -> bool {
    LOCAL_PENDING.load(Ordering::Acquire)
}

// Account changes retire queued rows and local events without disabling the
// installed transport. Plugin shutdown alone can still perform local cleanup.
pub(crate) fn clear_account() {
    discard_stale_sends();
}

pub fn dispatch_local(event: &str, data: &str) -> Result<(), String> {
    let scope = RequestScope::account();
    let Some(event) = LOCAL_EVENTS.into_iter().find(|known| *known == event) else {
        return Err(format!("{event} cannot be dispatched locally"));
    };
    if !serde_json::from_str::<&RawValue>(data).is_ok_and(|raw| raw.get().starts_with('{')) {
        return Err("the data must be a JSON object".to_owned());
    }
    enqueue_local_event(scope, LocalEvent::Gateway(event, data.to_owned()))
}

pub(crate) fn queue_bot_message(scope: RequestScope, message: &Value, preview: bool) -> bool {
    let event = if preview {
        let Some(id) = message["id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .filter(|&id| crate::plugin_api::extensions::is_snowflake(id))
        else {
            return false;
        };
        LocalEvent::Preview {
            id,
            data: message.to_string(),
        }
    } else {
        LocalEvent::Gateway("MESSAGE_CREATE", message.to_string())
    };
    enqueue_local_event(scope, event).is_ok()
}

fn enqueue_local_event(scope: RequestScope, event: LocalEvent) -> Result<(), String> {
    let mut local = LOCAL.lock().map_err(|_| "local events are not available".to_owned())?;
    if !LOCAL_READY.load(Ordering::Acquire) || !scope.active() {
        return Err("local events are not available".to_owned());
    }
    if local.len() >= LOCAL_QUEUE {
        local.retain(|(queued, _)| queued.active());
        if local.len() >= LOCAL_QUEUE {
            return Err(format!("{LOCAL_QUEUE} local events are already waiting"));
        }
    }
    if let LocalEvent::Preview { id, .. } = &event {
        let mut ids = PRIVATE_PREVIEWS.write().unwrap_or_else(|e| e.into_inner());
        if !remember_preview(&mut ids, *id) {
            return Err("the local preview limit was reached".to_owned());
        }
        FIRST_PREVIEW.fetch_min(*id, Ordering::Release);
    }
    local.push_back((scope, event));
    LOCAL_PENDING.store(true, Ordering::Release);
    Ok(())
}

pub(crate) fn is_message_patch_field(key: &str) -> bool {
    !key.starts_with("__equicord") && !matches!(key, "id" | "channel_id" | "guild_id")
}

pub fn queue_message_patch(
    channel_id: &str,
    message_id: &str,
    guild_id: Option<&str>,
    fields: &Map<String, Value>,
    refresh_accessories: bool,
) -> bool {
    let scope = RequestScope::account();
    if !LOCAL_READY.load(Ordering::Acquire)
        || ![channel_id, message_id]
            .into_iter()
            .all(|id| id.parse::<u64>().is_ok_and(crate::plugin_api::extensions::is_snowflake))
    {
        return false;
    }
    let fields: Map<_, _> = fields
        .iter()
        .filter(|(key, _)| is_message_patch_field(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    !fields.is_empty()
        && enqueue_local_event(
            scope,
            LocalEvent::MessagePatch {
                channel_id: channel_id.to_owned(),
                message_id: message_id.to_owned(),
                guild_id: guild_id.map(str::to_owned),
                fields,
                refresh_accessories,
            },
        )
        .is_ok()
}

// If Phoenix has just received a newer update, only pass through local fields
// which it did not replace. Deletions invalidate the whole pending update.
pub fn supersede_message_patch(channel_id: &str, message_id: &str, newer: Option<&Map<String, Value>>) {
    if !has_local_frames() {
        return;
    }
    let Ok(mut queue) = LOCAL.lock() else { return };
    queue.retain_mut(|(_, event)| {
        let LocalEvent::MessagePatch {
            channel_id: channel,
            message_id: message,
            fields,
            ..
        } = event
        else {
            return true;
        };
        if channel != channel_id || message != message_id {
            return true;
        }
        let Some(newer) = newer else { return false };
        fields.retain(|key, _| !newer.contains_key(key));
        !fields.is_empty()
    });
    LOCAL_PENDING.store(!queue.is_empty(), Ordering::Release);
}

pub(crate) fn next_local_frame() -> Option<LocalFrame> {
    // Skip retired previews even if their owner unloaded while the gateway
    // was draining. Never hide a valid event behind a stale queue head.
    for _ in 0..LOCAL_QUEUE {
        let (scope, event) = {
            let mut local = LOCAL.lock().ok()?;
            let event = local.pop_front();
            LOCAL_PENDING.store(!local.is_empty(), Ordering::Release);
            event?
        };
        if scope.active() {
            let frame = local_frame(event);
            if scope.active() {
                return Some(frame);
            }
        }
    }
    None
}

fn local_frame(event: LocalEvent) -> LocalFrame {
    let native_only = !matches!(event, LocalEvent::Gateway(..));
    let (event, data, updated_message) = match event {
        LocalEvent::Gateway(event, data) => (event, data, None),
        LocalEvent::Preview { data, .. } => ("MESSAGE_CREATE", data, None),
        LocalEvent::MessagePatch {
            channel_id,
            message_id,
            guild_id,
            mut fields,
            refresh_accessories,
        } => {
            fields.insert("channel_id".into(), Value::String(channel_id.clone()));
            fields.insert("id".into(), Value::String(message_id.clone()));
            if let Some(guild_id) = guild_id {
                fields.insert("guild_id".into(), Value::String(guild_id));
            }
            (
                "MESSAGE_UPDATE",
                Value::Object(fields).to_string(),
                Some(LocalMessageUpdate {
                    channel_id,
                    message_id,
                    refresh_accessories,
                }),
            )
        }
    };
    LocalFrame {
        bytes: format!(r#"{{"op":0,"s":null,"t":"{event}","d":{data}}}"#).into_bytes(),
        native_only,
        updated_message,
    }
}

pub fn emit(event: &str, data: &str) {
    for handler in handlers(event) {
        if let Handler::After(handler) = handler {
            handler(event, data);
        }
    }
}

// Runs the before handlers of an event Phoenix raises in process. None means nobody listens.
pub fn local(event: &str, data: String) -> Option<Verdict> {
    if ENTRIES_COUNT.load(Ordering::Acquire) == 0 {
        return None;
    }
    let handlers = handlers(event);
    if handlers.is_empty() {
        return None;
    }
    let mut data = data;
    let mut changed = false;
    for handler in handlers {
        if let Handler::Before(handler) = handler {
            match handler(event, &data) {
                Verdict::Pass => {}
                Verdict::Replace(next) => {
                    data = next;
                    changed = true;
                }
                Verdict::Drop => return Some(Verdict::Drop),
            }
        }
    }
    Some(if changed { Verdict::Replace(data) } else { Verdict::Pass })
}

// Zero-allocation top-level JSON field peek for `"t"` (dispatch event name).
// Returns `Some(Some(name))` when `"t":"EVENT"` is found cleanly, `Some(None)` when `"t":null`
// (e.g. heartbeats/ACKs), or `None` to fall back to full `serde_json` parsing.
fn peek_top_level_event(frame: &[u8]) -> Option<Option<&str>> {
    let mut i = 0;
    let n = frame.len();
    while i < n && frame[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= n || frame[i] != b'{' {
        return None;
    }
    i += 1;
    let mut depth = 1usize;
    while i < n {
        let b = frame[i];
        if depth == 1 && b == b'"' {
            // Parse key at top level.
            let key_start = i + 1;
            i += 1;
            let mut escaped = false;
            while i < n {
                match frame[i] {
                    b'\\' => {
                        escaped = true;
                        i += 2;
                    }
                    b'"' => break,
                    _ => i += 1,
                }
            }
            if i >= n {
                return None;
            }
            let key = &frame[key_start..i];
            i += 1;
            while i < n && frame[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < n && frame[i] == b':' {
                i += 1;
                while i < n && frame[i].is_ascii_whitespace() {
                    i += 1;
                }
                if !escaped && key == b"t" {
                    if frame[i..].starts_with(b"null") {
                        return Some(None);
                    }
                    if i < n && frame[i] == b'"' {
                        let val_start = i + 1;
                        i += 1;
                        while i < n {
                            match frame[i] {
                                b'\\' => return None, // fall back for escaped strings
                                b'"' => {
                                    return std::str::from_utf8(&frame[val_start..i]).ok().map(Some);
                                }
                                _ => i += 1,
                            }
                        }
                    }
                    return None;
                }
            }
            continue;
        }
        match b {
            b'"' => {
                i += 1;
                while i < n {
                    match frame[i] {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
            }
            b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 0 {
                    return Some(None);
                }
            }
            _ => i += 1,
        }
    }
    None
}

// Runs the before handlers on a JSON frame. None means nobody listens, so the
// original frame goes through untouched.
pub fn inbound(frame: &[u8]) -> Option<Dispatch> {
    let entries_empty = ENTRIES_COUNT.load(Ordering::Acquire) == 0;
    let filters_typing = |event: &str| event == "TYPING_START" && has_before("equicord:typing-display");
    if let Some(peeked) = peek_top_level_event(frame) {
        let ev = peeked?;
        let ingest_state = crate::api::state::interested(ev);
        if !ingest_state && entries_empty {
            return None;
        }
        if !ingest_state && handlers(ev).is_empty() && !filters_typing(ev) {
            return None;
        }
    }
    let mut envelope: BTreeMap<&str, &RawValue> = serde_json::from_slice(frame).ok()?;
    let event: String = serde_json::from_str(envelope.get("t")?.get()).ok()?;
    let ingest_state = crate::api::state::interested(&event);
    let handlers = if entries_empty { Vec::new() } else { handlers(&event) };
    let filter_typing = filters_typing(&event);
    if handlers.is_empty() && !ingest_state && !filter_typing {
        return None;
    }

    let original = *envelope.get("d")?;
    let mut data = original.get().to_owned();
    let mut dropped = false;
    let mut changed = false;
    let mut after = Vec::new();
    for handler in handlers {
        match handler {
            Handler::After(handler) => after.push(handler),
            Handler::Before(handler) => match handler(&event, &data) {
                Verdict::Pass => {}
                Verdict::Replace(next) if serde_json::from_str::<&RawValue>(&next).is_ok() => {
                    data = next;
                    changed = true;
                }
                Verdict::Replace(_) => log(&format!("gateway: a handler returned invalid JSON for {event}")),
                Verdict::Drop => {
                    dropped = true;
                    after.clear();
                    break;
                }
            },
        }
    }
    let original_user = match event.as_str() {
        "READY" if changed => serde_json::from_str::<BTreeMap<&str, &RawValue>>(original.get())
            .ok()
            .and_then(|fields| serde_json::from_str(fields.get("user")?.get()).ok()),
        "USER_UPDATE" if changed => serde_json::from_str(original.get()).ok(),
        _ => None,
    };
    let frame =
        if dropped || filter_typing && matches!(local("equicord:typing-display", data.clone()), Some(Verdict::Drop)) {
            // Keep the sequence number, Phoenix needs it to resume.
            let hidden = RawValue::from_string("\"EQUICORD_DROPPED\"".to_owned()).ok()?;
            let empty = RawValue::from_string("{}".to_owned()).ok()?;
            envelope.insert("t", &hidden);
            envelope.insert("d", &empty);
            serde_json::to_vec(&envelope).ok()
        } else if changed {
            let raw = RawValue::from_string(data.clone()).ok()?;
            envelope.insert("d", &raw);
            serde_json::to_vec(&envelope).ok()
        } else {
            None
        };
    Some(Dispatch {
        event,
        data,
        original_user,
        after,
        ingest_state: ingest_state && !dropped,
        frame,
    })
}

macro_rules! gateway_ops {
    ($($op:ident = $code:literal => $name:literal,)*) => {
        #[derive(Clone, Copy)]
        #[repr(u8)]
        pub enum GatewayOp {
            $($op = $code,)*
        }

        impl GatewayOp {
            pub fn from_code(code: u8) -> Option<GatewayOp> {
                match code {
                    $($code => Some(GatewayOp::$op),)*
                    _ => None,
                }
            }

            fn name(self) -> &'static str {
                match self {
                    $(GatewayOp::$op => $name,)*
                }
            }
        }
    };
}

gateway_ops! {
    Heartbeat = 1 => "HEARTBEAT",
    Identify = 2 => "IDENTIFY",
    PresenceUpdate = 3 => "PRESENCE_UPDATE",
    VoiceStateUpdate = 4 => "VOICE_STATE_UPDATE",
    VoiceServerPing = 5 => "VOICE_SERVER_PING",
    Resume = 6 => "RESUME",
    RequestGuildMembers = 8 => "REQUEST_GUILD_MEMBERS",
    CallConnect = 13 => "CALL_CONNECT",
    LazyRequest = 14 => "LAZY_REQUEST",
    StreamCreate = 18 => "STREAM_CREATE",
    StreamDelete = 19 => "STREAM_DELETE",
    StreamWatch = 20 => "STREAM_WATCH",
    StreamPing = 21 => "STREAM_PING",
    StreamSetPaused = 22 => "STREAM_SET_PAUSED",
    RequestForumUnreads = 28 => "REQUEST_FORUM_UNREADS",
    RemoteCommand = 30 => "REMOTE_COMMAND",
    RequestSoundboardSounds = 31 => "REQUEST_SOUNDBOARD_SOUNDS",
    RequestLastMessages = 34 => "REQUEST_LAST_MESSAGES",
    SearchRecentMembers = 35 => "SEARCH_RECENT_MEMBERS",
    GuildSubscriptionsBulk = 37 => "GUILD_SUBSCRIPTIONS_BULK",
    GuildChannelsResync = 38 => "GUILD_CHANNELS_RESYNC",
    RequestChannelMemberCount = 39 => "REQUEST_CHANNEL_MEMBER_COUNT",
    UpdateTimeSpentSessionId = 41 => "UPDATE_TIME_SPENT_SESSION_ID",
}

pub const UNKNOWN_OP: &str = "UNKNOWN";

pub fn op_name(op: u8) -> &'static str {
    GatewayOp::from_code(op).map_or(UNKNOWN_OP, GatewayOp::name)
}

pub fn has_outbound_listeners() -> bool {
    OUTBOUND_COUNT.load(Ordering::Acquire) != 0
}

fn outbound_handlers(key: &str) -> Vec<Handler> {
    ENTRIES
        .read()
        .map(|entries| {
            let named = |entry: &&Entry| entry.event == key;
            let wildcard = |entry: &&Entry| {
                entry.event == "equicord:out:*"
                    && !entries.iter().filter(named).any(|other| {
                        other.owner == entry.owner
                            && matches!(
                                (&other.handler, &entry.handler),
                                (Handler::Before(_), Handler::Before(_)) | (Handler::After(_), Handler::After(_))
                            )
                    })
            };
            entries
                .iter()
                .filter(|entry| named(entry) || wildcard(entry))
                .map(|entry| entry.handler.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub enum OutboundVerdict {
    Pass,
    Replace(String),
    Drop,
}

pub struct OutboundDispatch {
    event: String,
    payload: String,
    after: Vec<After>,
    pub verdict: OutboundVerdict,
}

impl OutboundDispatch {
    pub fn finish(self) {
        if matches!(self.verdict, OutboundVerdict::Drop) {
            return;
        }
        for handler in self.after {
            handler(&self.event, &self.payload);
        }
    }
}

// Parses just the opcode of an outbound JSON frame (e.g. `{"op":3,"d":{...}}`).
pub fn outbound_op(bytes: &[u8]) -> Option<u8> {
    let envelope: BTreeMap<&str, &RawValue> = serde_json::from_slice(bytes).ok()?;
    serde_json::from_str::<u8>(envelope.get("op")?.get()).ok()
}

// Runs outbound before/after handlers on a JSON wire frame `{"op":N,"d":...}`.
// None means nobody listens to outbound frames for this op.
pub fn outbound(frame: &[u8]) -> Option<OutboundDispatch> {
    if !has_outbound_listeners() {
        return None;
    }
    let mut envelope: BTreeMap<&str, &RawValue> = serde_json::from_slice(frame).ok()?;
    let op: u8 = serde_json::from_str(envelope.get("op")?.get()).ok()?;
    let name = op_name(op);
    let key = format!("equicord:out:{name}");
    let handlers = outbound_handlers(&key);
    if handlers.is_empty() {
        return None;
    }
    let d_raw = envelope.get("d").map_or("null", |raw| raw.get());
    let mut current_d = d_raw.to_owned();
    let mut changed = false;
    let mut after = Vec::new();
    let make_payload = |d: &str| format!(r#"{{"op":{op},"name":"{name}","d":{d}}}"#);

    for handler in handlers {
        match handler {
            Handler::After(handler) => after.push(handler),
            Handler::Before(handler) => match handler(&key, &make_payload(&current_d)) {
                Verdict::Pass => {}
                Verdict::Drop => {
                    return Some(OutboundDispatch {
                        event: key,
                        payload: make_payload(&current_d),
                        after: Vec::new(),
                        verdict: OutboundVerdict::Drop,
                    });
                }
                Verdict::Replace(next) => {
                    if let Ok(parsed) = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(&next) {
                        if let Some(next_d) = parsed.get("d") {
                            current_d = next_d.get().to_owned();
                            changed = true;
                        }
                    } else {
                        log(&format!(
                            "gateway: an outbound handler returned invalid JSON for {name}"
                        ));
                    }
                }
            },
        }
    }

    let verdict = if changed {
        let raw = RawValue::from_string(current_d.clone()).ok()?;
        envelope.insert("d", &raw);
        let wire = serde_json::to_string(&envelope).ok()?;
        OutboundVerdict::Replace(wire)
    } else {
        OutboundVerdict::Pass
    };
    Some(OutboundDispatch {
        event: key,
        payload: make_payload(&current_d),
        after,
        verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::Mutex;

    use crate::api::settings_model::tests::LOCK;

    const FRAME: &[u8] = br#"{"t":"TEST_EVENT","s":7,"op":0,"d":{"id":"123456789012345678","n":1}}"#;

    #[test]
    fn network_scope_gateway_capacity_preserves_every_accepted_live_frame_in_order() {
        let _home = crate::api::settings_model::tests::Home::new("gateway-capacity");
        drain_queued_sends();
        let owner = Arc::new(());
        let retired = RequestScope::plugin(&owner);
        let live = |index| queue_send(RequestScope::account(), format!("frame-{index}"));
        live(0).unwrap();
        queue_send(retired.clone(), "expired".to_owned()).unwrap();
        for index in 1..MAX_QUEUED_SENDS - 1 {
            live(index).unwrap();
        }
        drop(owner);
        assert!(queue_send(retired, "late".to_owned()).is_err());
        live(MAX_QUEUED_SENDS - 1).unwrap();
        assert!(live(MAX_QUEUED_SENDS).is_err());
        assert!(queued_sends().eq((0..MAX_QUEUED_SENDS).map(|i| format!("frame-{i}"))));
        assert!(!has_queued_sends());
    }

    #[test]
    fn network_scope_gateway_batch_rechecks_owner_and_account_before_each_handoff() {
        let _home = crate::api::settings_model::tests::Home::new("gateway-batch");
        drain_queued_sends();
        let owner = Arc::new(());
        let scope = RequestScope::plugin(&owner);
        let account = RequestScope::account();
        queue_send(scope.clone(), "first".into()).unwrap();
        queue_send(scope, "retired".into()).unwrap();
        queue_send(account.clone(), "other".into()).unwrap();
        queue_send(account.clone(), "old".into()).unwrap();
        let mut batch = queued_sends();
        assert_eq!(batch.next().as_deref(), Some("first"));
        drop(owner);
        assert_eq!(batch.next().as_deref(), Some("other"));
        crate::api::state::reset();
        assert!(queue_send(account, "stale".into()).is_err());
        queue_send(RequestScope::account(), "new".into()).unwrap();
        assert_eq!(batch.next(), None);
        assert_eq!(drain_queued_sends(), ["new"]);
        assert!(!has_queued_sends());
    }

    #[test]
    fn network_scope_retires_local_events_and_native_row_updates_without_disabling_the_transport() {
        let _home = crate::api::settings_model::tests::Home::new("gateway-scope");
        enable_local();
        let account = RequestScope::account();
        dispatch_local("MESSAGE_DELETE", r#"{"id":"123456789012345678"}"#).unwrap();
        let fields = Map::from_iter([("content".to_owned(), json!("old"))]);
        assert!(queue_message_patch(
            "123456789012345679",
            "123456789012345678",
            None,
            &fields,
            true
        ));
        assert!(has_local_frames());
        crate::api::state::reset();
        assert!(!has_local_frames());
        assert!(next_local_frame().is_none());
        assert!(enqueue_local_event(account, LocalEvent::Gateway("TYPING_START", "{}".into())).is_err());
        dispatch_local("CHANNEL_UPDATE", r#"{"id":"123456789012345680"}"#).unwrap();
        let frame = next_local_frame().unwrap();
        disable_local();
        assert_eq!(
            serde_json::from_slice::<Value>(&frame.bytes).unwrap(),
            json!({
                "op": 0, "s": null, "t": "CHANNEL_UPDATE", "d": {"id":"123456789012345680"}
            })
        );
        assert!(frame.updated_message.is_none());
    }

    #[test]
    fn private_preview_limit_keeps_the_oldest_and_handles_out_of_order_delivery() {
        let mut ids = Vec::new();
        for id in [3, 1, 2, 1] {
            assert!(remember_preview(&mut ids, id));
        }
        assert_eq!(ids, [1, 2, 3]);
        ids.extend(4..=MAX_PREVIEWS as u64);
        assert!(!remember_preview(&mut ids, MAX_PREVIEWS as u64 + 1));
        assert!(remember_preview(&mut ids, 1));
        assert_eq!(ids.len(), MAX_PREVIEWS);
        assert_eq!(ids[0], 1);
        assert_eq!(ids.last(), Some(&(MAX_PREVIEWS as u64)));
    }

    #[test]
    fn private_preview_selection_stays_blocked_even_if_the_same_id_is_cached_later() {
        use crate::api::state;
        use crate::plugin_api::commands::send_bot_message;

        let _home = crate::api::settings_model::tests::Home::new("preview-selection");
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"7"}}"#);
        let channel = 123456789012345678u64;
        state::ingest(
            "CHANNEL_CREATE",
            &json!({"id":channel.to_string(),"type":1}).to_string(),
        );
        enable_local();
        let draft = send_bot_message(&channel.to_string(), &json!({"content":"sample", "author":{"id":"7"}}));
        assert!(next_local_frame().unwrap().native_only);
        disable_local();
        let private: u64 = draft["id"].as_str().unwrap().parse().unwrap();
        for id in [private, private + 1] {
            let row = json!({
                "channel_id":channel.to_string(), "id":id.to_string(), "type":0,
                "author":{"id":"323456789012345678"}, "content":"sample",
            });
            state::ingest("MESSAGE_CREATE", &row.to_string());
            assert_eq!(state::matches_message_selection(channel, id, "sample"), id != private);
            assert_eq!(state::matches_message_body(channel, id, |_| true), id != private);
            assert_eq!(state::message_link_target_available(channel, id, None), id != private);
        }
        state::reset();
    }

    #[test]
    fn retired_preview_owners_neither_fill_the_local_queue_nor_hide_other_events() {
        let _home = crate::api::settings_model::tests::Home::new("preview-scope");
        disable_local();
        enable_local();
        let owner = Arc::new(());
        let scope = RequestScope::plugin(&owner);
        let preview = || json!({"id":crate::plugin_api::commands::generate_id()});
        assert!(!queue_bot_message(scope.clone(), &json!({}), true));
        assert!(!queue_bot_message(scope.clone(), &json!({"id":"123"}), true));
        for _ in 0..LOCAL_QUEUE {
            assert!(queue_bot_message(scope.clone(), &preview(), true));
        }
        assert!(dispatch_local("CHANNEL_UPDATE", "{}").is_err());
        drop(owner);
        assert!(!queue_bot_message(scope, &preview(), true));
        dispatch_local("CHANNEL_UPDATE", "{}").unwrap();
        assert!(!next_local_frame().unwrap().native_only);

        let other = Arc::new(());
        assert!(queue_bot_message(RequestScope::plugin(&other), &preview(), true));
        dispatch_local("MESSAGE_DELETE", r#"{"id":"123"}"#).unwrap();
        drop(other);
        let frame = next_local_frame().unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&frame.bytes).unwrap()["t"],
            "MESSAGE_DELETE"
        );
        assert!(!has_local_frames());
        disable_local();
    }

    #[test]
    fn local_draft_previews_never_replace_the_latest_message_or_acknowledge_a_channel() {
        use crate::api::state;
        use crate::plugin_api::commands::send_bot_message;

        let _home = crate::api::settings_model::tests::Home::new("preview");
        state::reset();
        state::ingest(
            "READY",
            r#"{"user":{"id":"7"},"read_state":{"entries":[{"id":"11","last_message_id":"100"}]}}"#,
        );
        state::ingest("CHANNEL_CREATE", r#"{"id":"11","type":1,"last_message_id":"101"}"#);
        state::ingest(
            "MESSAGE_CREATE",
            r#"{"channel_id":"11","id":"101","author":{"id":"8"}}"#,
        );
        let unread = || state::query("channelReadState", "11", "");
        let latest = || state::query("messages", "11", "1")[0]["id"].clone();
        let before = unread();
        assert_eq!(before["unread"], true);

        enable_local();
        let draft = json!({"content":"draft","author":{"id":"7"},"channel_id":"12"});
        let preview = send_bot_message("11", &draft);
        assert_eq!(preview["channel_id"], "11");
        assert_eq!(preview["flags"], 64);
        let frame = next_local_frame().unwrap();
        assert!(frame.native_only);
        assert!(frame.updated_message.is_none());
        assert_eq!(
            serde_json::from_slice::<Value>(&frame.bytes).unwrap(),
            json!({"op":0,"s":null,"t":"MESSAGE_CREATE","d":preview})
        );

        let delete = json!({"channel_id":"11","id":preview["id"]}).to_string();
        dispatch_local("MESSAGE_DELETE", &delete).unwrap();
        let frame = next_local_frame().unwrap();
        assert!(!frame.native_only);
        inbound(&frame.bytes).unwrap().finish();
        assert_eq!(latest(), "101");
        assert_eq!(unread(), before);

        for message in [
            json!({"content":"bot"}),
            json!({"author":{"id":"8"},"flags":64}),
            json!({"author":{"id":"7"},"flags":0}),
            json!({"author":{"id":"7"},"id":"103"}),
        ] {
            send_bot_message("11", &message);
            assert!(!next_local_frame().unwrap().native_only);
        }
        dispatch_local("MESSAGE_CREATE", &preview.to_string()).unwrap();
        let frame = next_local_frame().unwrap();
        assert!(!frame.native_only);
        inbound(&frame.bytes).unwrap().finish();
        assert_eq!(latest(), preview["id"]);
        assert_eq!(unread()["unread"], false);

        send_bot_message("11", &draft);
        assert!(has_local_frames());
        state::reset();
        assert!(next_local_frame().is_none());
        disable_local();
    }

    #[test]
    fn frames_nobody_listens_to_are_untouched() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe {
            std::env::set_var(
                "EQUICORD_HOME",
                std::env::temp_dir().join(format!("eq-gateway-test-{}", std::process::id())),
            )
        };
        assert!(inbound(FRAME).is_none());
        let id = after(Owner::new(), "OTHER_EVENT", |_, _| {});
        assert!(inbound(FRAME).is_none());
        assert!(inbound(br#"{"t":null,"s":null,"op":11,"d":null}"#).is_none());
        assert!(inbound(b"\x83not json").is_none());
        remove(id);
    }

    #[test]
    fn before_handlers_chain_and_after_sees_the_result() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe {
            std::env::set_var(
                "EQUICORD_HOME",
                std::env::temp_dir().join(format!("eq-gateway-test-{}", std::process::id())),
            )
        };
        let seen = Arc::new(Mutex::new(String::new()));
        let out = seen.clone();
        let owner = Owner::new();
        let ids = [
            before(owner, "TEST_EVENT", |_, _| Verdict::Replace(r#"{"n":2}"#.to_owned())),
            before(owner, "TEST_EVENT", |_, data| Verdict::Replace(data.replace('2', "3"))),
            before(owner, "TEST_EVENT", |_, _| Verdict::Replace("{broken".to_owned())),
            after(owner, "*", move |_, data| *out.lock().unwrap() = data.to_owned()),
        ];
        let dispatch = inbound(FRAME).unwrap();
        let frame: Value = serde_json::from_slice(dispatch.frame.as_ref().unwrap()).unwrap();
        assert_eq!(frame, json!({ "t": "TEST_EVENT", "s": 7, "op": 0, "d": { "n": 3 } }));
        dispatch.finish();
        assert_eq!(*seen.lock().unwrap(), r#"{"n":3}"#);
        ids.into_iter().for_each(remove);
    }

    #[test]
    fn dropped_events_keep_their_sequence() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe {
            std::env::set_var(
                "EQUICORD_HOME",
                std::env::temp_dir().join(format!("eq-gateway-test-{}", std::process::id())),
            )
        };
        let id = before(Owner::new(), "TEST_EVENT", |_, _| Verdict::Drop);
        let dispatch = inbound(FRAME).unwrap();
        let frame: Value = serde_json::from_slice(dispatch.frame.as_ref().unwrap()).unwrap();
        assert_eq!(frame["s"], 7);
        assert_eq!(frame["t"], "EQUICORD_DROPPED");
        remove(id);
        assert!(inbound(FRAME).is_none());
    }

    #[test]
    fn an_owner_with_a_named_and_a_wildcard_entry_is_asked_once() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe {
            std::env::set_var(
                "EQUICORD_HOME",
                std::env::temp_dir().join(format!("eq-gateway-test-{}", std::process::id())),
            )
        };
        let (mine, other) = (Owner::new(), Owner::new());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let note = |name: &'static str| {
            let calls = calls.clone();
            move |_: &str, _: &str| calls.lock().unwrap().push(name)
        };
        let pass = |name: &'static str| {
            let note = note(name);
            move |event: &str, data: &str| {
                note(event, data);
                Verdict::Pass
            }
        };
        let ids = [
            before(mine, "TEST_EVENT", pass("mine before named")),
            before(mine, "KIND_EVENT", pass("mine before kind")),
            before(mine, "*", pass("mine before wildcard")),
            after(mine, "*", note("mine after wildcard")),
            before(other, "*", pass("other before wildcard")),
            after(mine, "TEST_EVENT", note("mine after named")),
        ];
        inbound(FRAME).unwrap().finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before named", "other before wildcard", "mine after named"]
        );
        calls.lock().unwrap().clear();
        inbound(br#"{"t":"UNNAMED_EVENT","s":8,"op":0,"d":{}}"#)
            .unwrap()
            .finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before wildcard", "other before wildcard", "mine after wildcard"]
        );
        calls.lock().unwrap().clear();
        inbound(br#"{"t":"KIND_EVENT","s":9,"op":0,"d":{}}"#).unwrap().finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before kind", "other before wildcard", "mine after wildcard"]
        );
        ids.into_iter().for_each(remove);
    }

    #[test]
    fn outbound_frames_rewrite_drop_and_observe() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let wire = br#"{"op":3,"d":{"status":"online","activities":[],"afk":false}}"#;
        assert!(outbound(wire).is_none());

        let owner = Owner::new();
        let seen = Arc::new(Mutex::new(String::new()));
        let sink = seen.clone();
        let id_before = before(owner, "equicord:out:PRESENCE_UPDATE", |_, data| {
            let mut v: Value = serde_json::from_str(data).unwrap();
            v["d"]["status"] = json!("dnd");
            Verdict::Replace(v.to_string())
        });
        let id_after = after(owner, "equicord:out:*", move |_, data| {
            *sink.lock().unwrap() = data.to_owned();
        });

        let dispatch = outbound(wire).unwrap();
        let OutboundVerdict::Replace(rewritten) = &dispatch.verdict else {
            panic!("expected Replace");
        };
        let parsed: Value = serde_json::from_str(rewritten).unwrap();
        assert_eq!(parsed["op"], 3);
        assert_eq!(parsed["d"]["status"], "dnd");
        dispatch.finish();
        let obs: Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
        assert_eq!(obs["name"], "PRESENCE_UPDATE");
        assert_eq!(obs["d"]["status"], "dnd");

        remove(id_before);
        let id_drop = before(owner, "equicord:out:PRESENCE_UPDATE", |_, _| Verdict::Drop);
        let dropped = outbound(wire).unwrap();
        assert!(matches!(dropped.verdict, OutboundVerdict::Drop));
        remove(id_drop);
        remove(id_after);
        assert!(outbound(wire).is_none());
    }
}
