use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::plugin_api::extensions::ExtensionEntry;

pub(crate) const FACTORY: &str = "messageAccessoryFactory";
pub(crate) const ACCESSORY: &str = "message_accessory";
pub(crate) const DECORATION: &str = "message_decoration";
pub(crate) const POPOVER: &str = "message_popover";
const MAX_ROWS: usize = 512;
const RETRY_AFTER: Duration = Duration::from_millis(500);

type RowId = (&'static str, u64, u64);
type FactoryId = (String, String);

enum Pending {
    Dispatch,
    Promise,
}

#[derive(Default)]
struct RenderedRow {
    request: u64,
    sent: Option<Instant>,
    pending: HashMap<FactoryId, Pending>,
    nodes: HashMap<FactoryId, Value>,
    props: Value,
    revealed: bool,
}

#[derive(Default)]
struct RenderCache {
    rows: HashMap<RowId, RenderedRow>,
    order: VecDeque<RowId>,
}

static CACHE: Mutex<Option<RenderCache>> = Mutex::new(None);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
/// Messages whose native header was built, so their header accessories are not drawn below the text too.
static HEADERS: Mutex<Option<HashSet<(u64, u64)>>> = Mutex::new(None);
const MAX_HEADERS: usize = 4096;
static TRACED: Mutex<Option<HashSet<(&'static str, u64)>>> = Mutex::new(None);

/// Logs each stage a header accessory reaches once per message, to show where one stops.
fn trace_header(stage: &'static str, message: u64) {
    let mut traced = TRACED.lock().unwrap_or_else(|error| error.into_inner());
    let traced = traced.get_or_insert_default();
    if traced.len() >= MAX_HEADERS {
        traced.clear();
    }
    if traced.insert((stage, message)) {
        crate::log(&format!("header accessory: {stage} message {message}"));
    }
}

pub(super) fn clear_cache() {
    *CACHE.lock().unwrap_or_else(|error| error.into_inner()) = None;
}

pub(crate) fn registry_changed() {
    clear_cache();
    super::message_decorations::request_redraw();
}

pub(crate) fn invalidate(channel: &str, message: &str) -> bool {
    let (Ok(channel), Ok(message)) = (channel.parse(), message.parse()) else {
        return false;
    };
    [ACCESSORY, DECORATION, POPOVER]
        .map(|slot| invalidate_slot(slot, channel, message))
        .contains(&true)
}

pub(crate) fn invalidate_slot(slot: &'static str, channel: u64, message: u64) -> bool {
    if !crate::plugin_api::extensions::has_visible_slot(slot) {
        return false;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(row) = cache
        .as_mut()
        .and_then(|cache| cache.rows.get_mut(&(slot, channel, message)))
    else {
        return false;
    };
    row.sent = None;
    row.revealed = false;
    row.pending.clear();
    true
}

pub(crate) fn refresh_accessories(message: Option<&str>) {
    let Ok(message) = message.map(str::parse::<u64>).transpose() else {
        return;
    };
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(RenderCache { rows, .. }) = cache.as_mut() else {
        return;
    };
    let mut redraw = false;
    for (&(slot, _, id), row) in rows {
        if slot == ACCESSORY && message.is_none_or(|value| value == id) {
            row.sent = None;
            row.pending.clear();
            redraw = true;
        }
    }
    drop(cache);
    if redraw {
        super::message_decorations::request_redraw();
    }
}

pub(crate) fn refresh_decorations(author: Option<&str>) {
    let rows: Vec<RowId> = CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .flat_map(|cache| cache.rows.keys())
        .filter(|(slot, ..)| *slot == DECORATION)
        .copied()
        .collect();
    let mut redraw = false;
    for (slot, channel, message) in rows {
        if author.is_none()
            || crate::api::state::message_author(&channel.to_string(), &message.to_string()).as_deref() == author
        {
            redraw |= invalidate_slot(slot, channel, message);
        }
    }
    if redraw {
        super::message_decorations::request_redraw();
    }
}

pub(crate) struct AccessoryChild {
    pub position: Option<f64>,
    pub entry: Option<ExtensionEntry>,
}

pub(crate) struct CustomTimestamp {
    pub text: String,
    pub tooltip: String,
    pub aria_label: String,
}

pub(crate) fn custom_timestamp(channel: u64, message: u64) -> Option<CustomTimestamp> {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let row = cache.as_ref()?.rows.get(&(DECORATION, channel, message))?;
    let (_, node) = row.nodes.iter().find(|((owner, _), _)| owner == "CustomTimestamps")?;
    Some(CustomTimestamp {
        text: node["text"].as_str()?.to_owned(),
        tooltip: node["tooltip"].as_str()?.to_owned(),
        aria_label: node["ariaLabel"].as_str()?.to_owned(),
    })
}

pub(crate) fn media_tooltip(channel: u64, message: u64, media: u64) -> Option<String> {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let row = cache.as_ref()?.rows.get(&(ACCESSORY, channel, message))?;
    let (_, node) = row.nodes.iter().find(|((owner, _), _)| owner == "ImageFilename")?;
    let titles = &node["mediaTooltips"];
    titles
        .get(media.to_string())
        .or_else(|| titles.get("embed"))?
        .as_str()
        .map(str::to_owned)
}

pub(crate) fn hides_message(channel: u64, message: u64) -> bool {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    cache
        .as_ref()
        .and_then(|cache| cache.rows.get(&(ACCESSORY, channel, message)))
        .is_some_and(|row| row.nodes.values().any(|node| node["type"] == "hide_message"))
}

pub(crate) fn content_warning(channel: u64, message: u64, native: &super::content_warning::Display) -> Option<bool> {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let row = cache.as_ref()?.rows.get(&(ACCESSORY, channel, message))?;
    if row.revealed {
        return None;
    }
    row.nodes
        .iter()
        .filter(|((owner, _), _)| {
            owner != "ContentWarning" || matches!(native, super::content_warning::Display::Original)
        })
        .filter(|(_, node)| node["type"] == "content_warning")
        .filter_map(|(_, node)| node["onClick"].as_bool())
        .max()
}

/// The plugin's localized reveal text for the first content warning on the row.
pub(crate) fn warning_label(channel: u64, message: u64) -> Option<String> {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let row = cache.as_ref()?.rows.get(&(ACCESSORY, channel, message))?;
    row.nodes
        .values()
        .filter(|node| node["type"] == "content_warning")
        .find_map(|node| node["label"].as_str().filter(|label| !label.is_empty()))
        .map(str::to_owned)
}

pub(crate) fn reveal_row([channel, message]: [u64; 2]) {
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(row) = cache
        .as_mut()
        .and_then(|cache| cache.rows.get_mut(&(ACCESSORY, channel, message)))
    {
        row.revealed = true;
    }
}

pub(crate) fn resolve(
    channel: u64,
    message: u64,
    entries: Vec<ExtensionEntry>,
    rendered_content: impl FnOnce() -> Option<String>,
) -> Vec<AccessoryChild> {
    let (resolved, request) = render(ACCESSORY, channel, message, entries, &Value::Null, |mut entry, node| {
        let position = entry.meta["position"].as_f64();
        let entry = if is_factory(&entry) {
            node.filter(|node| !matches!(node["type"].as_str(), Some("hide_message" | "content_warning")))
                .map(|node| {
                    entry.meta["node"] = node.clone();
                    entry
                })
        } else {
            Some(entry)
        };
        AccessoryChild { position, entry }
    });
    if let Some((account, mut request)) = request {
        if let Some(content) = rendered_content() {
            request["renderedContent"] = Value::String(content);
        }
        if account != crate::api::state::account_generation() {
            return Vec::new();
        }
        crate::bridge::dispatch_account_event("equicord:render-message-accessories", request, account);
        #[cfg(all(
            not(test),
            any(windows, target_os = "macos", all(target_os = "linux", target_arch = "x86_64"))
        ))]
        crate::api::state::hydrate_accessory_history(channel, message);
    }
    resolved
        .into_iter()
        .filter(|child| !child.entry.as_ref().is_some_and(is_reactor))
        .collect()
}

fn is_reactor(entry: &ExtensionEntry) -> bool {
    entry.owner == "WhoReacted" && entry.id == "WhoReacted"
}

// Reactor stacks belong inside the native pills. Never fall back to a second
// reaction bar when the native view is unavailable.
pub(crate) fn reaction_stack(channel: u64, message: u64, emoji: &str, burst: bool) -> Option<ExtensionEntry> {
    let [entries] = super::extensions::visible_matching([ACCESSORY], is_reactor);
    let mut entry = entries.into_iter().next()?;
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let row = cache.as_ref()?.rows.get(&(ACCESSORY, channel, message))?;
    let node = row.nodes.get(&factory_id(&entry))?;

    entry.meta["node"] = node["children"]
        .as_array()?
        .iter()
        .find(|group| {
            let Some(key) = group["reactionKey"].as_str() else {
                return false;
            };
            group["burst"] == burst && (key == emoji || key.split_once(':').is_some_and(|(_, id)| id == emoji))
        })?
        .clone();
    Some(entry)
}

pub(crate) fn resolve_nodes(
    slot: &'static str,
    channel: u64,
    message: u64,
    entries: Vec<ExtensionEntry>,
) -> Vec<ExtensionEntry> {
    resolve_nodes_with(slot, channel, message, entries, &Value::Null)
}

pub(crate) fn needs_popover_history() -> bool {
    let [buttons] = super::extensions::visible_matching([POPOVER], |entry| {
        is_factory(entry) && entry.meta["requiresMessage"] == true
    });
    !buttons.is_empty()
}

pub(crate) fn resolve_nodes_with(
    slot: &'static str,
    channel: u64,
    message: u64,
    entries: Vec<ExtensionEntry>,
    props: &Value,
) -> Vec<ExtensionEntry> {
    let (resolved, request) = render(slot, channel, message, entries, props, |mut entry, node| {
        if !is_factory(&entry) {
            return Some(entry);
        }
        let node = node?;
        if slot == POPOVER {
            if let (Some(meta), Some(item)) = (entry.meta.as_object_mut(), node.as_object()) {
                meta.extend(item.clone());
            }
        } else {
            entry.meta["node"] = node.clone();
        }
        Some(entry)
    });
    if let Some((account, request)) = request {
        if account != crate::api::state::account_generation() {
            return Vec::new();
        }
        let event = if slot == POPOVER {
            "equicord:render-message-popover"
        } else {
            "equicord:render-message-decorations"
        };
        crate::bridge::dispatch_account_event(event, request, account);
        #[cfg(all(
            not(test),
            any(windows, target_os = "macos", all(target_os = "linux", target_arch = "x86_64"))
        ))]
        if slot == DECORATION || (slot == POPOVER && needs_popover_history()) {
            crate::api::state::hydrate_accessory_history(channel, message);
        }
    }
    resolved.into_iter().flatten().collect()
}

fn render<T>(
    slot: &'static str,
    channel: u64,
    message: u64,
    entries: Vec<ExtensionEntry>,
    props: &Value,
    mut resolve_child: impl FnMut(ExtensionEntry, Option<&Value>) -> T,
) -> (Vec<T>, Option<(u64, Value)>) {
    // The upstream error boundary occupies a splice position even when its
    // renderer is empty. Keep that position until all insertions are applied.
    // Uncached history may supply its native text to factories. A local
    // preview must never start a factory request or a history lookup.
    if channel == 0 || message == 0 || !entries.iter().any(is_factory) || crate::api::gateway::private_preview(message)
    {
        return (
            entries.into_iter().map(|entry| resolve_child(entry, None)).collect(),
            None,
        );
    }

    let row_id = (slot, channel, message);
    let account = crate::api::state::account_generation();
    let mut guard = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if account != crate::api::state::account_generation() {
        return (Vec::new(), None);
    }
    let cache = guard.get_or_insert_default();
    if !cache.rows.contains_key(&row_id) {
        if cache.order.len() == MAX_ROWS
            && let Some(oldest) = cache.order.pop_front()
        {
            cache.rows.remove(&oldest);
        }
        cache.order.push_back(row_id);
    }
    let row = cache.rows.entry(row_id).or_default();
    if row.props != *props {
        row.props = props.clone();
        row.sent = None;
    }
    // GPUI never waits on QuickJS. The previous result stays visible while a new one is pending.
    let needs_request = row.sent.is_none_or(|sent| {
        row.pending.values().any(|state| matches!(state, Pending::Dispatch)) && sent.elapsed() >= RETRY_AFTER
    });
    let request = needs_request.then(|| {
        row.request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        row.sent = Some(Instant::now());
        let factories: Vec<_> = entries
            .iter()
            .filter(|entry| is_factory(entry))
            .map(factory_id)
            .collect();
        row.pending = factories.iter().cloned().map(|id| (id, Pending::Dispatch)).collect();
        if entries.iter().any(places_in_header) {
            trace_header("requested", message);
        }
        let mut request = json!({
            "channelId": channel.to_string(),
            "messageId": message.to_string(),
            "request": row.request.to_string(),
            "factories": factories,
        });
        if let (Some(request), Some(props)) = (request.as_object_mut(), props.as_object()) {
            request.extend(props.clone());
        }
        (account, request)
    });
    let resolved = entries
        .into_iter()
        .map(|entry| {
            let node = is_factory(&entry).then(|| row.nodes.get(&factory_id(&entry))).flatten();
            resolve_child(entry, node)
        })
        .collect();
    (resolved, request)
}

pub(crate) fn accept(slot: &'static str, owner: &str, payload: &Value) -> bool {
    let number = |field: &str| payload[field].as_str()?.parse::<u64>().ok();
    let (Some(channel), Some(message), Some(request), Some(id)) = (
        number("channelId"),
        number("messageId"),
        number("request"),
        payload["id"].as_str(),
    ) else {
        return false;
    };
    let id = (owner.to_owned(), id.to_owned());
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(row) = cache
        .as_mut()
        .and_then(|cache| cache.rows.get_mut(&(slot, channel, message)))
    else {
        return false;
    };
    if row.request != request {
        return false;
    }
    if payload["pending"] == true {
        let Some(waiting) = row.pending.get_mut(&id) else {
            return false;
        };
        *waiting = Pending::Promise;
    } else if row.pending.remove(&id).is_none() {
        return false;
    }
    let node = &payload["node"];
    let changed = if node.is_object() {
        if row.nodes.get(&id) == Some(node) {
            false
        } else {
            row.nodes.insert(id, node.clone());
            true
        }
    } else {
        row.nodes.remove(&id).is_some()
    };
    drop(cache);
    if changed {
        super::message_decorations::request_redraw();
    }
    true
}

pub(crate) fn is_factory(entry: &ExtensionEntry) -> bool {
    let flag = match entry.slot.as_str() {
        DECORATION => "messageDecorationFactory",
        POPOVER => "messagePopoverFactory",
        _ => FACTORY,
    };
    entry.meta[flag].as_bool() == Some(true)
}

fn factory_id(entry: &ExtensionEntry) -> FactoryId {
    (entry.owner.clone(), entry.id.clone())
}

/// Accessories that ask for a place in the message header instead of below the text.
pub(crate) fn places_in_header(entry: &ExtensionEntry) -> bool {
    entry.slot == ACCESSORY && is_factory(entry) && entry.meta["position"].as_str() == Some("header")
}

pub(crate) fn mark_header(channel: u64, message: u64) {
    trace_header("header built", message);
    let mut headers = HEADERS.lock().unwrap_or_else(|error| error.into_inner());
    let headers = headers.get_or_insert_default();
    if headers.len() >= MAX_HEADERS {
        headers.clear();
    }
    headers.insert((channel, message));
}

/// Whether this accessory is drawn in the header of the message, so the body leaves it out. A row without
/// a header, such as a grouped one, keeps it below the text.
pub(crate) fn drawn_in_header(entry: &ExtensionEntry, channel: u64, message: u64) -> bool {
    places_in_header(entry)
        && HEADERS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_some_and(|headers| headers.contains(&(channel, message)))
}

/// The rendered nodes of header accessories. The body requests them together with its own, so this only
/// reads what the body has already asked for.
pub(crate) fn header_nodes(channel: u64, message: u64, entries: Vec<ExtensionEntry>) -> Vec<ExtensionEntry> {
    let cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let Some(row) = cache
        .as_ref()
        .and_then(|cache| cache.rows.get(&(ACCESSORY, channel, message)))
    else {
        return Vec::new();
    };
    let nodes: Vec<_> = entries
        .into_iter()
        .filter_map(|mut entry| {
            let node = row.nodes.get(&factory_id(&entry))?;
            if matches!(node["type"].as_str(), Some("hide_message" | "content_warning")) {
                return None;
            }
            entry.meta["node"] = node.clone();
            Some(entry)
        })
        .collect();
    drop(cache);
    if !nodes.is_empty() {
        trace_header("drawn", message);
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accessory(position: Value) -> ExtensionEntry {
        ExtensionEntry {
            slot: ACCESSORY.to_owned(),
            target: String::new(),
            id: "icons".to_owned(),
            owner: "Plugin".to_owned(),
            meta: json!({ FACTORY: true, "position": position }),
            hidden: false,
        }
    }

    #[test]
    fn header_nodes_read_what_the_body_rendered() {
        let (channel, message) = (7_000_000_000_000_011, 7_000_000_000_000_012);
        let entry = accessory(json!("header"));
        assert!(header_nodes(channel, message, vec![entry.clone()]).is_empty());
        let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
        let row = cache
            .get_or_insert_default()
            .rows
            .entry((ACCESSORY, channel, message))
            .or_default();
        row.nodes.insert(factory_id(&entry), json!({ "type": "row" }));
        drop(cache);
        let drawn = header_nodes(channel, message, vec![entry]);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].meta["node"]["type"], "row");
    }

    #[test]
    fn header_accessories_leave_the_body_only_once_the_header_is_built() {
        let header = accessory(json!("header"));
        assert!(places_in_header(&header));
        assert!(!places_in_header(&accessory(json!("afterMessage"))));
        assert!(!places_in_header(&accessory(json!(2))));
        let (channel, message) = (7_000_000_000_000_001, 7_000_000_000_000_002);
        assert!(!drawn_in_header(&header, channel, message));
        mark_header(channel, message);
        assert!(drawn_in_header(&header, channel, message));
        assert!(!drawn_in_header(&header, channel, message + 1));
        assert!(!drawn_in_header(&accessory(json!("afterMessage")), channel, message));
    }
}
