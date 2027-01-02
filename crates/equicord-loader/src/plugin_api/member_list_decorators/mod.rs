pub(crate) mod channel_icons;
pub(crate) mod channel_order;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod channel_rows;
pub(crate) mod dm_order;
pub mod header;
mod list_sections;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use list_sections::delivery as section_delivery;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod navigation;
pub mod rows;
pub(crate) mod typing_dots;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) mod unread_bar;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod unread_navigation;

use std::collections::{BTreeSet, HashMap, HashSet};
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::api::styles;
use crate::components::gpui::Gpui;
use crate::components::plugin_modal::parse_color;
use crate::components::settings::tabs::plugins::MOST_NODE_CONTROLS;

const ASK_AGAIN: Duration = Duration::from_secs(1);
const MOST_ROWS: usize = 1024;
const RETIRE_BATCH: usize = MOST_ROWS / 16;
const MOST_ITEMS: usize = 8;
const MOST_TEXT: usize = 128;
const MOST_URL: usize = 512;
const MUTED: [f32; 4] = [0.63, 0.06, 0.65, 1.0];
const DEFAULT_SIZE: f32 = 16.0;

fn channels(value: &Value, seen: &mut HashSet<u64>) -> Result<Vec<u64>, String> {
    let ids = value.as_array().ok_or("channel lists must be arrays")?;
    if ids.len() > MOST_ROWS - seen.len() {
        return Err(format!("list order accepts at most {MOST_ROWS} channels"));
    }
    ids.iter()
        .map(|id| {
            let id = id
                .as_str()
                .filter(|s| !s.starts_with(['+', '0']))
                .and_then(|s| s.parse().ok())
                .filter(|&id| crate::plugin_api::extensions::is_snowflake(id))
                .ok_or("invalid channel ID")?;
            seen.insert(id)
                .then_some(id)
                .ok_or_else(|| "duplicate channel ID".into())
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Member { guild: u64, user: u64, owner: bool },
    Dm { channel: u64 },
    Voice { user: u64 },
    Channel { channel: u64 },
}

impl Row {
    fn event(self) -> &'static str {
        match self {
            Row::Channel { .. } => "equicord:channel-decorators",
            _ => "equicord:member-decorators",
        }
    }

    #[cfg(test)]
    pub(crate) fn request(self) -> Value {
        registry().asked[&self].payload(self)
    }

    fn scope(self) -> OnlyIn {
        match self {
            Row::Member { .. } => OnlyIn::Guilds,
            Row::Dm { .. } => OnlyIn::Dms,
            Row::Voice { .. } => OnlyIn::Voice,
            Row::Channel { .. } => OnlyIn::Channels,
        }
    }

    fn payload(self) -> Value {
        let id = |id: u64| if id == 0 { String::new() } else { id.to_string() };
        match self {
            Row::Member { guild, user, owner } => json!({
                "type": "guild", "guildId": id(guild), "userId": id(user), "channelId": "", "isOwner": owner,
            }),
            Row::Dm { channel } => json!({
                "type": "dm", "guildId": "", "userId": "", "channelId": id(channel), "isOwner": false,
            }),
            Row::Voice { user } => {
                json!({"type":"voice","guildId":"","userId":id(user),"channelId":"","isOwner":false})
            }
            Row::Channel { channel } => json!({
                "type": "channel", "guildId": "", "userId": "", "channelId": id(channel), "isOwner": false,
            }),
        }
    }

    fn parse(payload: &Value) -> Option<Row> {
        let id = |field: &str| payload[field].as_str().and_then(|id| id.parse().ok());
        match payload["type"].as_str()? {
            "guild" => Some(Row::Member {
                guild: id("guildId").unwrap_or(0),
                user: id("userId")?,
                owner: payload["isOwner"] == true,
            }),
            "dm" => Some(Row::Dm {
                channel: id("channelId")?,
            }),
            "voice" => Some(Row::Voice { user: id("userId")? }),
            "channel" => Some(Row::Channel {
                channel: id("channelId")?,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnlyIn {
    Guilds,
    Dms,
    Voice,
    Channels,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Native(String),
    Picture(String),
    TypingDots,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decoration {
    pub below_name: bool,
    pub activity_user: Option<u64>,
    pub inline: Vec<InlinePart>,
    pub theme_color: Option<String>,
    pub color_dm_name: bool,
    pub(crate) leading_icon: Option<u16>,
    pub icon: Option<Icon>,
    pub text: Option<String>,
    pub tooltip: Option<String>,
    pub color: [f32; 4],
    pub background: Option<[f32; 4]>,
    pub size: f32,
    // The payload of the click event, None when the plugin does not listen.
    pub click: Option<String>,
}

impl Decoration {
    fn accessory(&self) -> bool {
        self.icon.is_some() || self.text.is_some()
    }

    fn parse(value: &Value, row: Row) -> Option<Decoration> {
        let text = |field: &str| {
            let text: String = value[field].as_str()?.trim().chars().take(MOST_TEXT).collect();
            (!text.is_empty()).then_some(text)
        };
        let color = |field: &str, fallback: [f32; 4]| {
            let raw = value[field].as_str();
            raw.and_then(styles::parse_css_color)
                .map_or_else(|| parse_color(raw, fallback), |(color, _)| color)
        };
        let icon = if value["typingDots"] == true {
            let ready = match row {
                Row::Member { .. } | Row::Voice { .. } => false,
                Row::Dm { .. } => rows::dm_dots_ready(),
                Row::Channel { .. } => typing_dots::ready(),
            };
            if !ready || !value["icon"].is_null() {
                return None;
            }
            Some(Icon::TypingDots)
        } else {
            value["icon"].as_str().and_then(|icon| {
                if icon.starts_with("https://") {
                    return (icon.len() <= MOST_URL).then(|| Icon::Picture(icon.to_owned()));
                }
                Gpui.has_icon(icon).then(|| Icon::Native(icon.to_owned()))
            })
        };
        let inline = value["inline"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(|part| {
                let text = part["text"].as_str()?.chars().take(MOST_TEXT).collect();
                let emoji = part["emoji"]
                    .as_str()
                    .filter(|url| url.starts_with("https://cdn.discordapp.com/emojis/") && url.len() <= MOST_URL)
                    .map(str::to_owned);
                Some(InlinePart {
                    text,
                    emoji,
                    bold: part["bold"] == true,
                })
            })
            .collect();

        let decoration = Decoration {
            below_name: value["belowName"] == true,
            inline,
            activity_user: value["activityUserId"].as_str().and_then(|id| id.parse().ok()),
            theme_color: text("color").filter(|color| color.starts_with("theme:")),
            leading_icon: value["leadingIcon"]
                .as_str()
                .filter(|_| matches!(row, Row::Channel { .. }))
                .and_then(channel_icons::resolve),
            color_dm_name: matches!(row, Row::Dm { .. })
                && value["colorDmName"] == true
                && value["color"].as_str().and_then(styles::parse_css_color).is_some(),
            icon,
            text: text("text"),
            tooltip: text("tooltip"),
            color: color("color", MUTED),
            background: value["background"].is_string().then(|| color("background", MUTED)),
            size: value["size"]
                .as_f64()
                .map_or(DEFAULT_SIZE, |size| size.clamp(8.0, 24.0) as f32),
            click: None,
        };
        (decoration.accessory() || decoration.leading_icon.is_some()).then_some(decoration)
    }
}

struct Registration {
    owner: String,
    identifier: String,
    only_in: Option<OnlyIn>,
    revision: u64,
    shown: HashMap<Row, Vec<Decoration>>,
    leading_icons: usize,
}

impl Registration {
    fn clear_items(&mut self) {
        if self.only_in == Some(OnlyIn::Channels) && !self.shown.is_empty() {
            invalidate_channels();
        }
        self.shown.clear();
        self.leading_icons = 0;
    }

    fn replace_items(&mut self, row: Row, items: Vec<Decoration>) -> bool {
        let current = self.shown.get(&row).map_or(&[][..], Vec::as_slice);
        if current == items.as_slice() {
            return false;
        }
        if matches!(row, Row::Channel { .. }) {
            self.leading_icons -= usize::from(current.iter().any(|item| item.leading_icon.is_some()));
            self.leading_icons += usize::from(items.iter().any(|item| item.leading_icon.is_some()));
        }
        if items.is_empty() {
            self.shown.remove(&row);
        } else {
            self.shown.insert(row, items);
        }
        true
    }

    fn shows_in(&self, row: Row) -> bool {
        self.only_in
            .map_or(matches!(row.scope(), OnlyIn::Guilds | OnlyIn::Dms), |scope| {
                scope == row.scope()
            })
    }
}

struct RowSnapshot {
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    items: Option<Arc<[Decoration]>>,
    // The retained accessory and the wrapper layout can have distinct hosts.
    hosts: [u64; 2],
    more_hosts: bool,
}

#[derive(Clone, Copy)]
struct Request {
    // Members and DMs poll on draw. A channel uses the same backoff only
    // when the worker queue refused its request.
    asked: Option<Instant>,
    drawn: u64,
    account: u64,
    // JS holds callbacks by bounded slot. A new id rejects queued replies
    // and clicks when the slot or the same native row is used again.
    slot: usize,
    id: u64,
}

impl Request {
    fn payload(self, row: Row) -> Value {
        let mut payload = row.payload();
        payload["rowSlot"] = json!(self.slot);
        payload["requestId"] = json!(self.id);
        payload
    }
}

#[derive(Default)]
struct Registry {
    registrations: Vec<Registration>,
    asked: HashMap<Row, Request>,
    free_slots: Vec<usize>,
    snapshots: HashMap<Row, RowSnapshot>,
    list_views: BTreeSet<u64>,
    channel_views: [u64; 2],
    redraw_all: bool,
    revision: u64,
}

impl Registry {
    fn track_view(&mut self, view: u64) {
        if view == 0 {
            return;
        }
        if self.list_views.len() < MOST_ROWS {
            self.list_views.insert(view);
        } else {
            self.redraw_all = true;
        }
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn snapshot(&mut self, row: Row, view: u64) -> Arc<[Decoration]> {
        if let Some(snapshot) = self.snapshots.get_mut(&row)
            && let Some(items) = snapshot.items.as_ref().map(Arc::clone)
        {
            if view != 0 && !snapshot.hosts.contains(&view) {
                if let Some(slot) = snapshot.hosts.iter_mut().find(|host| **host == 0) {
                    *slot = view;
                } else {
                    // Several native instances can mount the same row before its next update.
                    snapshot.hosts = [snapshot.hosts[1], view];
                    snapshot.more_hosts = true;
                }
            }
            return items;
        }
        let items = self.shown(row).filter(|item| item.accessory()).cloned().collect();
        self.snapshots.insert(
            row,
            RowSnapshot {
                items: Some(Arc::clone(&items)),
                hosts: [view, 0],
                more_hosts: false,
            },
        );
        items
    }

    fn row_changed(&mut self, row: Row, structural: bool) {
        // Two providers can answer before the next render. Clear the contents
        // now, but keep the targets until the replacement row supplies its own.
        let (hosts, more_hosts) = self.snapshots.get_mut(&row).map_or(([0; 2], false), |snapshot| {
            #[cfg(any(test, all(windows, target_arch = "x86_64")))]
            snapshot.items.take();
            (snapshot.hosts, snapshot.more_hosts)
        });
        self.redraw_all |= structural || more_hosts || hosts == [0; 2];
        for view in hosts {
            self.track_view(view);
        }
        self.scope_changed(Some(row.scope()));
        if structural {
            invalidate_channels();
        }
    }

    fn take_redraw(&mut self) -> (bool, BTreeSet<u64>) {
        let broad = std::mem::take(&mut self.redraw_all);
        let views = std::mem::take(&mut self.list_views);
        (broad || views.is_empty(), views)
    }

    fn next_revision(&mut self) -> u64 {
        self.revision = self.revision.wrapping_add(1);
        self.revision
    }

    fn retire(&mut self, registration: Registration) {
        // The registration has already left the list. Keep the other owners'
        // answers and their unaffected snapshots, including animated leaves.
        self.scope_changed(registration.only_in);
        for (row, items) in registration.shown {
            let structural = matches!(row, Row::Channel { .. })
                && (!self.visible_channel_items(row) || items.iter().any(|item| item.leading_icon.is_some()));
            self.row_changed(row, structural);
        }
    }

    fn prune(&mut self) {
        self.asked.retain(|&row, request| {
            let keep = self.registrations.iter().any(|known| known.shows_in(row));
            if !keep {
                self.free_slots.push(request.slot);
            }
            keep
        });
        self.snapshots.retain(|row, _| self.asked.contains_key(row));
        self.publish_scopes();
    }

    // A long member list must not flush the active channel and DM views.
    // Refreshes caused by store updates do not count as native draws.
    fn make_room(&mut self) -> Vec<(Row, Request)> {
        let scope = [OnlyIn::Guilds, OnlyIn::Dms, OnlyIn::Channels, OnlyIn::Voice]
            .into_iter()
            .max_by_key(|scope| self.asked.keys().filter(|row| row.scope() == *scope).count())
            .unwrap();
        let mut oldest: Vec<_> = self
            .asked
            .iter()
            .filter(|(row, _)| row.scope() == scope)
            .map(|(&row, &request)| (row, request))
            .collect();
        oldest.select_nth_unstable_by_key(RETIRE_BATCH, |(_, request)| request.drawn);
        oldest.truncate(RETIRE_BATCH);
        self.evict(&oldest);
        oldest
    }

    fn evict(&mut self, retired: &[(Row, Request)]) {
        let mut invalidate = false;
        for &(row, request) in retired {
            if self.asked.remove(&row).is_none() {
                continue;
            }
            self.snapshots.remove(&row);
            self.free_slots.push(request.slot);
            for known in &mut self.registrations {
                invalidate |= known.replace_items(row, Vec::new()) && matches!(row, Row::Channel { .. });
            }
        }
        if invalidate {
            self.publish_icons();
            invalidate_channels();
        }
    }

    fn draw(&mut self, row: Row) -> (Option<Request>, Vec<(Row, Request)>) {
        let drawn = self.next_revision();
        let poll = || (!matches!(row, Row::Channel { .. })).then(Instant::now);
        if let Some(request) = self.asked.get_mut(&row) {
            request.drawn = drawn;
            if request.asked.is_none_or(|at| at.elapsed() < ASK_AGAIN) {
                return (None, Vec::new());
            }
            request.asked = poll();
            return (Some(*request), Vec::new());
        }
        let retired = if self.asked.len() == MOST_ROWS {
            self.make_room()
        } else {
            Vec::new()
        };
        let request = Request {
            asked: poll(),
            drawn,
            account: crate::api::state::account_generation(),
            slot: self.free_slots.pop().unwrap_or(self.asked.len()),
            id: drawn,
        };
        self.asked.insert(row, request);
        (Some(request), retired)
    }

    fn track_channel_views(&mut self) {
        for view in self.channel_views {
            self.track_view(view);
        }
    }

    fn track_dm_view(&mut self) {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let view = dm_order::view();
            if view != 0 {
                self.track_view(view);
                return;
            }
        }
        self.redraw_all = true;
    }

    fn scope_changed(&mut self, scope: Option<OnlyIn>) {
        match scope {
            Some(OnlyIn::Channels) => {
                self.track_channel_views();
                self.redraw_all |= self.channel_views == [0; 2];
            }
            Some(OnlyIn::Dms) => self.track_dm_view(),
            Some(OnlyIn::Voice | OnlyIn::Guilds) => self.redraw_all = true,
            None => {
                self.track_dm_view();
                self.redraw_all = true;
            }
        }
    }

    fn publish_scopes(&mut self) {
        MEMBERS.store(
            self.registrations
                .iter()
                .any(|known| matches!(known.only_in, None | Some(OnlyIn::Guilds))),
            Ordering::Release,
        );
        DMS.store(
            self.registrations
                .iter()
                .any(|known| matches!(known.only_in, None | Some(OnlyIn::Dms))),
            Ordering::Release,
        );
        self.publish_icons();
        let enabled = self
            .registrations
            .iter()
            .any(|known| known.only_in == Some(OnlyIn::Channels));
        let was_enabled = CHANNELS.swap(enabled, Ordering::AcqRel);
        if was_enabled != enabled {
            self.redraw_all = true;
            invalidate_channels();
        }
    }

    // Badge-only providers never need an extra registry lookup on glyph paint.
    fn publish_icons(&self) {
        LEADING_ICONS.store(
            self.registrations.iter().any(|known| known.leading_icons > 0),
            Ordering::Release,
        );
    }

    fn clear_rows(&mut self) -> Vec<(Row, Request)> {
        self.snapshots.clear();
        self.free_slots.clear();
        let revision = self.next_revision();
        for known in &mut self.registrations {
            known.revision = revision;
            known.clear_items();
        }
        self.publish_icons();
        self.asked.drain().collect()
    }

    fn shown(&self, row: Row) -> impl Iterator<Item = &Decoration> {
        self.registrations
            .iter()
            .filter_map(move |known| known.shown.get(&row))
            .flatten()
            .take(MOST_NODE_CONTROLS)
    }

    fn visible_channel_items(&self, row: Row) -> bool {
        matches!(row, Row::Channel { .. }) && self.shown(row).any(Decoration::accessory)
    }

    fn leading_icon(&self, row: Row) -> Option<u16> {
        if !matches!(row, Row::Channel { .. }) {
            return None;
        }
        self.shown(row).find_map(|item| item.leading_icon)
    }

    fn has_click(&self, row: Row, click: &str) -> bool {
        self.shown(row).any(|item| item.click.as_deref() == Some(click))
    }
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);
static DMS: AtomicBool = AtomicBool::new(false);
static MEMBERS: AtomicBool = AtomicBool::new(false);
static CHANNELS: AtomicBool = AtomicBool::new(false);
static LEADING_ICONS: AtomicBool = AtomicBool::new(false);

fn invalidate_channels() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::patches::declutter::invalidate_channel_entries();
}

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|err| err.into_inner())
}

// The list can already be cached before the first provider is enabled. Retain
// only the enclosing GPUI EntityIds, never Window, Div or Leyline pointers.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn capture_channel_view(name: &str, view: u64) {
    if view == 0 {
        return;
    }
    let index = match name {
        "channel-list" => 0,
        "channel-list-box" => 1,
        _ => return,
    };
    registry().channel_views[index] = view;
}

fn redraw() {
    registry().redraw_all = true;
    queue_redraw();
}

fn queue_redraw() {
    use super::notifications::ListRedraw;

    static REDRAW: ListRedraw = ListRedraw::new(|app| {
        let (broad, views) = registry().take_redraw();
        if broad {
            Gpui::notify_current_view(app);
        }
        for view in views {
            Gpui::notify_view(app, view);
        }
    });
    REDRAW.request();
}

pub(crate) fn clear_account() {
    let mut registry = registry();
    let decorators = !registry.registrations.is_empty();
    let retired = registry.clear_rows();
    registry.list_views.clear();
    registry.redraw_all = false;
    registry.channel_views = [0; 2];
    drop(registry);
    release_callbacks(&retired);
    #[cfg(all(windows, target_arch = "x86_64"))]
    unread_bar::clear_account();
    channel_order::clear_account();
    dm_order::clear_account();
    if decorators {
        redraw();
    }
}

pub fn register(owner: &str, payload: &Value) -> Result<(), String> {
    let identifier = payload["identifier"]
        .as_str()
        .filter(|identifier| !identifier.is_empty())
        .ok_or("a member list decorator needs an identifier")?;
    let only_in = match payload["onlyIn"].as_str() {
        None => None,
        Some("voice") => Some(OnlyIn::Voice),
        Some("guilds") => Some(OnlyIn::Guilds),
        Some("dms") => Some(OnlyIn::Dms),
        Some("channels") if rows::channel_rows_ready() => Some(OnlyIn::Channels),
        Some("channels") => return Err("native channel rows are unavailable".into()),
        Some(other) => return Err(format!("unknown decorator scope {other:?}")),
    };
    {
        let mut registry = registry();
        registry.scope_changed(only_in);
        let registration = Registration {
            owner: owner.to_owned(),
            identifier: identifier.to_owned(),
            only_in,
            revision: registry.next_revision(),
            shown: HashMap::new(),
            leading_icons: 0,
        };
        // Adding an identifier again keeps its place, like the Map in Equicord.
        match registry
            .registrations
            .iter_mut()
            .find(|known| known.owner == owner && known.identifier == identifier)
        {
            Some(known) => {
                let old = std::mem::replace(known, registration);
                registry.retire(old);
                registry.prune();
            }
            None => {
                registry.registrations.push(registration);
                registry.publish_scopes();
            }
        }
    }
    if only_in == Some(OnlyIn::Channels) {
        refresh_channels(None);
    } else {
        refresh_members(None, only_in);
    }
    queue_redraw();
    Ok(())
}

pub fn unregister(owner: &str, identifier: &str) {
    drop_where(|known| known.owner == owner && known.identifier == identifier);
}

pub fn clear_owner(owner: &str) {
    channel_order::clear_owner(owner);
    dm_order::clear_owner(owner);
    drop_where(|known| known.owner == owner);
}

fn drop_where(gone: impl Fn(&Registration) -> bool) {
    {
        let mut registry = registry();
        let removed: Vec<_> = registry.registrations.extract_if(.., |known| gone(known)).collect();
        if removed.is_empty() {
            return;
        }
        for registration in removed {
            registry.retire(registration);
        }
        registry.prune();
    }
    queue_redraw();
}

fn release_callbacks(rows: &[(Row, Request)]) {
    if rows.is_empty() {
        return;
    }
    for event in ["equicord:channel-decorators", "equicord:member-decorators"] {
        let retired: Vec<_> = rows
            .iter()
            .filter(|(row, _)| row.event() == event)
            .map(|(_, request)| (request.slot, request.id))
            .collect();
        if !retired.is_empty() {
            crate::bridge::dispatch_event(event, json!({ "rows": [], "retired": retired }));
        }
    }
}

fn ask(rows: &[(Row, Request)]) {
    ask_with(rows, crate::bridge::try_dispatch_account_event);
}

fn ask_with(rows: &[(Row, Request)], send: impl FnOnce(&str, Value, u64) -> bool) {
    let Some((row, first)) = rows.first() else { return };
    let event = row.event();
    let account = first.account;
    let payload: Vec<_> = rows
        .iter()
        .filter(|(_, request)| request.account == account)
        .map(|(row, request)| request.payload(*row))
        .collect();
    let queued = send(event, json!({ "rows": payload }), account);
    if !matches!(row, Row::Channel { .. }) || (queued && rows.iter().all(|(_, request)| request.asked.is_none())) {
        return;
    }
    // The request and its slot also belong to providers already showing
    // answers. Keep both intact, even when a later refresh cannot be queued.
    let retry = (!queued).then(Instant::now);
    let mut registry = registry();
    for (row, sent) in rows {
        if let Some(request) = registry.asked.get_mut(row)
            && request.account == account
            && request.id == sent.id
            && request.asked == sent.asked
        {
            request.asked = retry;
        }
    }
}

// A user-specific refresh reaches that user's guild rows and their unique
// one-to-one DM. Group DMs have their own channel-specific refresh.
pub fn refresh(user: Option<u64>) {
    refresh_members(user, None);
}

fn refresh_members(user: Option<u64>, only_in: Option<OnlyIn>) {
    // Account cleanup takes STATE before the registry.
    let dm = user.and_then(crate::api::state::dm_channel_id);
    refresh_matching(|row| {
        only_in.is_none_or(|scope| scope == row.scope())
            && match row {
                Row::Voice { user: shown } | Row::Member { user: shown, .. } => user.is_none_or(|id| id == shown),
                Row::Dm { channel } => user.is_none() || dm == Some(channel),
                Row::Channel { .. } => false,
            }
    });
}

fn refresh_matching(include: impl Fn(Row) -> bool) {
    let mut rows = Vec::new();
    let now = Instant::now();
    for (&row, asked) in &mut registry().asked {
        if !include(row) {
            continue;
        }
        asked.asked = Some(now);
        rows.push((row, *asked));
    }
    ask(&rows);
}

fn refresh_row(row: Row) {
    let request = registry().asked.get_mut(&row).map(|request| {
        request.asked = (!matches!(row, Row::Channel { .. })).then(Instant::now);
        *request
    });
    if let Some(request) = request {
        ask(&[(row, request)]);
    }
}

pub fn refresh_dm(channel: u64) {
    refresh_row(Row::Dm { channel });
}

pub fn refresh_channels(channel: Option<u64>) {
    match channel {
        Some(channel) => refresh_row(Row::Channel { channel }),
        None => ask(&channel_rows(None)),
    }
}

// A native list can render against a partial READY before either the
// guild or its channels are cached. A missing decoration then remains an
// empty answer until the provider gets another chance to read the store.
pub(crate) fn guild_updated(guild: u64, members: bool) {
    if CHANNELS.load(Ordering::Acquire) {
        ask(&channel_rows(Some(guild)));
    }
    if members && MEMBERS.load(Ordering::Acquire) {
        refresh_matching(|row| matches!(row, Row::Member { guild: shown, .. } if shown == guild));
    }
}

// A reconnect replaces both channel stores, but a same-account READY
// preserves the retained views and their requests.
pub(crate) fn channels_ready() {
    if CHANNELS.load(Ordering::Acquire) {
        refresh_channels(None);
    }
    refresh(None);
}

// Only explicit deletions and guild outages revoke requests. The owners,
// their orders and their sections survive until disposal or account change.
pub(crate) fn retire_rows(account: u64, guild: Option<u64>, channels: &[String]) {
    let registry = registry();
    if registry.asked.is_empty() || account != crate::api::state::account_generation() {
        return;
    }
    let mut retired = Vec::new();
    if let Some(id) = guild {
        for (&row, &request) in &registry.asked {
            if matches!(row, Row::Member { guild, .. } if guild == id) {
                retired.push((row, request));
            }
        }
    }
    for id in channels {
        if id.starts_with(['0', '+']) {
            continue;
        }
        let Ok(channel) = id.parse() else { continue };
        for row in [Row::Channel { channel }, Row::Dm { channel }] {
            if let Some(&request) = registry.asked.get(&row) {
                retired.push((row, request));
            }
        }
    }
    retire_requests(registry, &retired);
}

pub(crate) fn members_changed(account: u64, guild: u64, users: impl Iterator<Item = u64>, removed: bool) {
    if !MEMBERS.load(Ordering::Acquire) {
        return;
    }
    let mut registry = registry();
    if registry.asked.is_empty() || account != crate::api::state::account_generation() {
        return;
    }
    // The owner flag can change. Only retain observed keys, even for large
    // member chunks and repeated IDs. Other guilds and DMs are independent.
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let now = Instant::now();
    for user in users {
        for owner in [false, true] {
            let row = Row::Member { guild, user, owner };
            if let Some(request) = registry.asked.get_mut(&row)
                && seen.insert(row)
            {
                request.asked = Some(now);
                rows.push((row, *request));
            }
        }
    }
    if removed {
        retire_requests(registry, &rows);
    } else {
        drop(registry);
        ask(&rows);
    }
}

fn retire_requests(mut registry: MutexGuard<'_, Registry>, retired: &[(Row, Request)]) {
    let mut changed = false;
    for &(row, _) in retired {
        if registry.shown(row).next().is_some() {
            registry.row_changed(row, false);
            changed = true;
        }
    }
    registry.evict(retired);
    drop(registry);
    release_callbacks(retired);
    if changed {
        queue_redraw();
    }
}

pub(crate) fn threads_updated(ids: impl Iterator<Item = u64>) {
    if !CHANNELS.load(Ordering::Acquire) {
        return;
    }
    // Keep only observed rows, even for a sync containing the whole guild.
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let registry = registry();
    for channel in ids {
        let row = Row::Channel { channel };
        if let Some(&request) = registry.asked.get(&row)
            && seen.insert(channel)
        {
            rows.push((row, request));
        }
    }
    drop(registry);
    ask(&rows);
}

fn channel_rows(guild: Option<u64>) -> Vec<(Row, Request)> {
    // Account changes clear the registry while holding the state lock.
    // Release the registry before reading any channel metadata.
    let mut rows: Vec<_> = registry()
        .asked
        .iter()
        .filter(|(row, _)| matches!(row, Row::Channel { .. }))
        .map(|(&row, &request)| (row, request))
        .collect();
    if let Some(guild) = guild {
        rows.retain(|(row, _)| {
            matches!(*row, Row::Channel { channel } if crate::api::state::channel_guild_id(channel) == Some(guild))
        });
    }
    rows
}

pub fn answer(owner: &str, payload: &Value) -> bool {
    let (Some(row), Some(answered)) = (Row::parse(payload), payload["decorators"].as_array()) else {
        return false;
    };
    let mut accepted = false;
    let mut changed = false;
    {
        let mut registry = registry();
        let Some(&request) = registry.asked.get(&row) else {
            return false;
        };
        if request.account != crate::api::state::account_generation()
            || payload["requestId"].as_u64() != Some(request.id)
            || payload["rowSlot"].as_u64() != Some(request.slot as u64)
        {
            return false;
        }
        let was_visible = registry.visible_channel_items(row);
        let previous_icon = registry.leading_icon(row);
        for entry in answered {
            let Some(identifier) = entry["identifier"].as_str() else {
                continue;
            };
            let Some(known) = registry
                .registrations
                .iter_mut()
                .find(|known| known.owner == owner && known.identifier == identifier && known.shows_in(row))
            else {
                continue;
            };
            accepted = true;
            let items = entry["items"].as_array().map_or(&[][..], Vec::as_slice);
            let decorations: Vec<_> = items
                .iter()
                .take(MOST_ITEMS)
                .enumerate()
                .filter_map(|(index, item)| {
                    let decoration = Decoration::parse(item, row)?;
                    let click = (item["clickable"] == true && decoration.accessory()).then(|| {
                        let mut click = request.payload(row);
                        click["owner"] = json!(owner);
                        click["identifier"] = json!(identifier);
                        click["revision"] = json!(known.revision);
                        click["index"] = json!(index);
                        click.to_string()
                    });
                    Some(Decoration { click, ..decoration })
                })
                .collect();
            changed |= known.replace_items(row, decorations);
        }
        // A hosted view can return None until the first answer arrives.
        // Its leading icon is painted by the retained row itself.
        if !changed {
            return accepted;
        }
        if matches!(row, Row::Channel { .. }) {
            registry.publish_icons();
        }
        let structural =
            was_visible != registry.visible_channel_items(row) || previous_icon != registry.leading_icon(row);
        registry.row_changed(row, structural);
    }
    queue_redraw();
    true
}

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
pub fn for_row(row: Row) -> Vec<Decoration> {
    requested(row, |registry| registry.shown(row).cloned().collect())
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn for_view(row: Row, view: u64) -> Arc<[Decoration]> {
    requested(row, |registry| registry.snapshot(row, view))
}

fn requested<T: Default>(row: Row, read: impl FnOnce(&mut Registry) -> T) -> T {
    let (shown, request, retired) = {
        let mut registry = registry();
        if !registry.registrations.iter().any(|known| known.shows_in(row)) {
            return T::default();
        }
        let (request, retired) = registry.draw(row);
        let shown = read(&mut registry);
        (shown, request, retired)
    };
    release_callbacks(&retired);
    if let Some(request) = request {
        ask(&[(row, request)]);
    }
    shown
}

const CLICK: &str = "equicord:member-decorator-click";

// Another provider can keep a row and its request ID alive through a
// reload. Recheck the exact action, including its registration revision,
// before the worker hands the event to the current callbacks.
pub(crate) fn click_delivery(event: &str, data: String) -> Option<String> {
    if event != CLICK {
        return Some(data);
    }
    let row = Row::parse(&serde_json::from_str(&data).ok()?)?;
    registry().has_click(row, &data).then_some(data)
}

pub fn clicked(click: &str) {
    let Ok(payload) = serde_json::from_str::<Value>(click) else {
        return;
    };
    if payload["slot"] == "profile_section" {
        crate::bridge::dispatch_event("equicord:extension-click", payload);
        return;
    }
    let Some(row) = Row::parse(&payload) else {
        return;
    };
    let registry = registry();
    let Some(&request) = registry.asked.get(&row) else {
        return;
    };
    if !registry.has_click(row, click) {
        return;
    }
    drop(registry);
    crate::bridge::dispatch_account_event(CLICK, payload, request.account);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::settings_model::tests::LOCK;

    #[test]
    fn channel_leading_icon_registration_preserves_accessories_and_unload_order() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let mut registry = Registry::default();
        let row = Row::Channel {
            channel: 123456789012345678,
        };
        for (owner, id) in [("First", 7), ("Second", 9)] {
            let mut item = Decoration::parse(&json!({"text":"badge"}), row).unwrap();
            item.leading_icon = Some(id);
            if owner == "First" {
                item.text = None;
            }
            registry.registrations.push(Registration {
                owner: owner.into(),
                identifier: "style".into(),
                only_in: Some(OnlyIn::Channels),
                revision: 1,
                shown: HashMap::from([(row, vec![item])]),
                leading_icons: 1,
            });
        }
        registry.publish_icons();
        assert!(LEADING_ICONS.load(Ordering::Acquire));
        assert_eq!(registry.leading_icon(row), Some(7));
        assert!(
            registry
                .leading_icon(Row::Dm {
                    channel: 123456789012345678
                })
                .is_none()
        );
        assert_eq!(registry.snapshot(row, 17).len(), 1);
        let first = registry.registrations.remove(0);
        registry.retire(first);
        registry.publish_icons();
        assert!(LEADING_ICONS.load(Ordering::Acquire));
        assert_eq!(registry.leading_icon(row), Some(9));
        assert_eq!(registry.snapshot(row, 17)[0].text.as_deref(), Some("badge"));
        let mut second = registry.registrations.remove(0);
        let item = second.shown[&row].clone();
        assert!(second.replace_items(row, Vec::new()));
        assert_eq!(second.leading_icons, 0);
        assert!(second.replace_items(row, item.clone()));
        assert!(!second.replace_items(row, item));
        assert_eq!(second.leading_icons, 1);
        registry.registrations.push(second);
        assert!(registry.clear_rows().is_empty());
        assert!(!LEADING_ICONS.load(Ordering::Acquire));
        let second = registry.registrations.remove(0);
        assert_eq!(second.leading_icons, 0);
        registry.retire(second);
        assert_eq!(registry.leading_icon(row), None);
        assert!(registry.snapshot(row, 17).is_empty());
    }

    #[test]
    fn native_typing_dots_use_dm_and_channel_item_colors_and_exclude_icons() {
        let channel = Row::Channel {
            channel: 123456789012345678,
        };
        let dots = json!({ "typingDots": true, "color": "#ff0000", "tooltip": "Typing" });
        let item = Decoration::parse(&dots, channel).unwrap();
        assert_eq!(item.icon, Some(Icon::TypingDots));
        assert_eq!(item.color, [0.0, 1.0, 0.5, 1.0]);
        assert_eq!(item.tooltip.as_deref(), Some("Typing"));
        let dm = Row::Dm {
            channel: 123456789012345678,
        };
        assert_eq!(Decoration::parse(&dots, dm), Some(item));
        assert!(
            Decoration::parse(
                &dots,
                Row::Member {
                    guild: 1,
                    user: 2,
                    owner: false
                }
            )
            .is_none()
        );
        assert!(Decoration::parse(&json!({"typingDots":true,"icon":"icons/GameController.svg"}), dm).is_none());
        assert!(
            Decoration::parse(
                &json!({ "typingDots": true, "icon": "https://example.com/icon.png" }),
                channel
            )
            .is_none()
        );
    }

    fn reply(owner: &str, row: Row, count: usize) {
        let mut payload = row.request();
        let items = vec![json!({ "text": owner, "clickable": true }); count];
        payload["decorators"] = json!([{ "identifier": "shared", "items": items }]);
        answer(owner, &payload);
    }

    #[test]
    fn channel_decorators_retry_a_rejected_queue_without_retiring_sibling_answers() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        let row = Row::Channel { channel: 10 };
        let other = Row::Channel { channel: 11 };
        for owner in ["First", "Second"] {
            register(owner, &json!({"identifier":"shared", "onlyIn":"channels"})).unwrap();
        }
        let request = registry().draw(row).0.unwrap();
        assert!(registry().draw(other).0.is_some());
        reply("First", row, 1);
        reply("Second", row, 1);
        let shown = registry().snapshot(row, 22);
        ask_with(&[(row, request)], |_, _, _| false);
        {
            let mut registry = registry();
            assert!(registry.asked[&other].asked.is_none());
            assert!(registry.asked[&row].asked.is_some());
            assert!(Arc::ptr_eq(&shown, &registry.snapshot(row, 22)));
            for item in shown.iter() {
                assert!(registry.has_click(row, item.click.as_deref().unwrap()));
            }
            assert!(registry.draw(row).0.is_none());
            registry.asked.get_mut(&row).unwrap().asked = Some(Instant::now() - ASK_AGAIN);
        }
        let retry = registry().draw(row).0.unwrap();
        assert_eq!(request.payload(row), retry.payload(row));
        ask_with(&[(row, retry)], |_, _, _| true);
        assert!(registry().asked[&row].asked.is_none());
        assert!(registry().draw(row).0.is_none());

        // A store refresh can arrive before the next draw, or the same slot
        // can already describe a different account by the time send returns.
        ask_with(&[(row, retry)], |_, _, _| false);
        ask_with(&channel_rows(None), |_, _, _| true);
        assert!(registry().asked[&row].asked.is_none());
        ask_with(&[(row, retry)], |_, _, _| {
            clear_account();
            let fresh = registry().draw(row).0.unwrap();
            assert_ne!(fresh.id, retry.id);
            false
        });
        assert!(registry().asked[&row].asked.is_none());
        clear_owner("First");
        clear_owner("Second");
        clear_account();
    }

    #[test]
    fn guild_hydration_refreshes_only_requested_rows_of_that_guild() {
        use crate::api::state;
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        state::reset();
        let guild = 123456789012345670_u64;
        let first = Row::Channel { channel: guild + 1 };
        let other = Row::Channel { channel: guild + 2 };
        register("Hydration", &json!({ "identifier": "shared", "onlyIn": "channels" })).unwrap();
        for_row(first);
        for_row(other);
        assert!(channel_rows(Some(guild)).is_empty());
        state::ingest(
            "GUILD_CREATE",
            &json!({
                "id":guild.to_string(),
                "channels":[{"id":(guild+1).to_string()}, {"id":(guild+3).to_string()}],
            })
            .to_string(),
        );
        assert_eq!(
            channel_rows(Some(guild))
                .into_iter()
                .map(|(row, _)| row)
                .collect::<Vec<_>>(),
            vec![first]
        );
        assert_eq!(channel_rows(None).len(), 2);
        clear_owner("Hydration");
        assert!(channel_rows(Some(guild)).is_empty());
        state::reset();
    }

    #[test]
    fn member_snapshots_share_clicks_and_release_only_the_retired_row() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        let owner = "MemberSnapshots";
        let row = Row::Member {
            guild: 10,
            user: 2,
            owner: false,
        };
        let sibling = Row::Member {
            guild: 20,
            user: 2,
            owner: false,
        };
        register(owner, &json!({ "identifier":"shared", "onlyIn":"guilds" })).unwrap();
        for target in [row, sibling] {
            assert!(for_view(target, 0).is_empty());
            reply(owner, target, 1);
        }
        let original = for_view(row, 0);
        let other = for_view(sibling, 0);
        // The old drawing path cloned the strings even when nothing changed.
        let owned = for_row(row);
        assert_eq!(owned.as_slice(), original.as_ref());
        let token = original[0].click.clone().unwrap();
        assert_ne!(
            owned[0].click.as_ref().unwrap().as_ptr(),
            original[0].click.as_ref().unwrap().as_ptr()
        );
        drop(owned);
        reply(owner, row, 1);
        assert!(Arc::ptr_eq(&original, &for_view(row, 0)));
        let expired = Arc::downgrade(&original);
        drop(original);
        assert_eq!(registry().take_redraw(), (true, BTreeSet::new()));
        members_changed(crate::api::state::account_generation(), 10, std::iter::once(2), true);
        assert_eq!(registry().take_redraw(), (true, BTreeSet::new()));
        assert!(expired.upgrade().is_none());
        assert!(Arc::ptr_eq(&other, &for_view(sibling, 0)));
        assert!(for_view(row, 0).is_empty());
        reply(owner, row, 1);
        assert!(click_delivery(CLICK, token).is_none());
        clear_owner(owner);
        assert!(registry().snapshots.is_empty());
        clear_account();
    }

    #[test]
    fn retained_channel_views_survive_an_empty_first_layout_and_stop_at_account_change() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        capture_channel_view("channel-list", 21);
        capture_channel_view("channel-list-box", 22);
        capture_channel_view("channel-list-box", 0);
        capture_channel_view("dm-list-box", 99);
        let pending = || std::mem::take(&mut registry().list_views);
        let roots = BTreeSet::from([21, 22]);
        register("First", &json!({ "identifier": "shared", "onlyIn": "channels" })).unwrap();
        assert_eq!(pending(), roots);
        let channel = Row::Channel {
            channel: 123456789012345678,
        };
        assert!(for_view(channel, 23).is_empty());
        reply("First", channel, 1);
        assert_eq!(pending(), BTreeSet::from([21, 22, 23]));
        reply("First", channel, 1);
        assert!(pending().is_empty());
        reply("First", channel, 2);
        assert_eq!(pending(), BTreeSet::from([21, 22, 23]));
        assert_eq!(for_view(channel, 24).len(), 2);
        clear_owner("First");
        assert_eq!(pending(), BTreeSet::from([21, 22, 24]));
        clear_account();
        assert_eq!(registry().channel_views, [0; 2]);
    }

    #[test]
    fn simultaneous_channel_answers_keep_targets_until_remount_and_release_dots_on_unload() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        let row = Row::Channel {
            channel: 123456789012345678,
        };
        let other = Row::Channel {
            channel: 123456789012345679,
        };
        let dots = |color| {
            let mut payload = row.request();
            payload["decorators"] = json!([{"identifier":"shared","items":[{"typingDots":true,"color":color}]}]);
            answer("Dots", &payload);
        };
        capture_channel_view("channel-list", 31);
        for owner in ["Dots", "Badges"] {
            register(owner, &json!({ "identifier": "shared", "onlyIn": "channels" })).unwrap();
        }
        for_view(row, 32);
        for_view(other, 33);
        dots("#ffffff");
        reply("Badges", row, 1);
        reply("Badges", other, 1);
        assert!(registry().take_redraw().0);
        let unchanged = for_view(other, 33);
        assert_eq!(for_view(row, 32).len(), 2);
        dots("#ff0000");
        reply("Badges", row, 2);
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([31, 32])));
        let remounted = for_view(row, 34);
        assert!(matches!(remounted[0].icon, Some(Icon::TypingDots)));
        let old = Arc::downgrade(&remounted);
        drop(remounted);
        clear_owner("Dots");
        assert!(old.upgrade().is_none());
        assert_eq!(registry().take_redraw().1, BTreeSet::from([31, 34]));
        assert!(Arc::ptr_eq(&for_view(other, 33), &unchanged));
        assert_eq!(for_view(row, 34).len(), 2);
        dots("#ffffff");
        assert!(registry().list_views.is_empty());
        clear_owner("Badges");
        assert!(!CHANNELS.load(Ordering::Acquire));
        assert!(registry().snapshots.is_empty());
    }

    #[test]
    fn channel_snapshots_reuse_items_and_scope_redraws_to_the_changed_row() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        let row = Row::Channel {
            channel: 123456789012345678,
        };
        let sibling = Row::Channel {
            channel: 123456789012345679,
        };
        capture_channel_view("channel-list", 21);
        capture_channel_view("channel-list-box", 22);
        register("Counts", &json!({ "identifier": "shared", "onlyIn": "channels" })).unwrap();
        registry().take_redraw();
        for_view(row, 23);
        for_view(sibling, 24);
        reply("Counts", row, 1);
        reply("Counts", sibling, 1);
        assert!(registry().take_redraw().0);

        let first = for_view(row, 23);
        let untouched = for_view(sibling, 24);
        reply("Counts", row, 1);
        assert!(Arc::ptr_eq(&for_view(row, 25), &first));
        assert!(registry().list_views.is_empty());
        reply("Counts", row, 2);
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([21, 22, 23, 25])));
        assert_eq!(first.len(), 1);
        assert_eq!(for_view(row, 23).len(), 2);
        assert!(Arc::ptr_eq(&for_view(sibling, 24), &untouched));

        // A structural change must widen a pending local redraw, in either order.
        reply("Counts", row, 1);
        reply("Counts", sibling, 0);
        assert!(registry().take_redraw().0);
        let old = for_view(row, 23);
        for_view(sibling, 24);
        reply("Counts", sibling, 1);
        reply("Counts", row, 2);
        assert!(registry().take_redraw().0);
        for_view(row, 23);
        clear_account();
        assert!(registry().snapshots.is_empty());
        assert!(!registry().has_click(row, old[0].click.as_deref().unwrap()));
        clear_owner("Counts");
    }

    #[test]
    fn full_list_retires_old_draws_in_one_scope_and_rejects_late_replies() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        let channel = Row::Channel { channel: 77 };
        let dm = Row::Dm { channel: 77 };
        let member = |user| Row::Member {
            guild: 55,
            user,
            owner: false,
        };
        register("Rows", &json!({"identifier":"shared"})).unwrap();
        register("Counts", &json!({"identifier":"shared","onlyIn":"channels"})).unwrap();
        for row in [channel, dm, member(1), member(2)] {
            for_view(row, 10);
            reply(if row == channel { "Counts" } else { "Rows" }, row, 1);
        }
        let kept = [channel, dm, member(1)].map(|row| (row, for_view(row, 10)));
        let old = for_view(member(2), 10)[0].click.clone().unwrap();
        let mut queued = member(2).request();
        queued["decorators"] = json!([{"identifier":"shared","items":[{"text":"late"}]}]);
        {
            let mut registry = registry();
            for user in 3..=(MOST_ROWS - 2) as u64 {
                assert!(registry.draw(member(user)).1.is_empty());
            }
            assert_eq!(registry.asked.len(), MOST_ROWS);
            registry.draw(member(1));
            // A store refresh on member 2 must not count as a new native draw.
            registry.asked.get_mut(&member(2)).unwrap().asked = Some(Instant::now());
            let (_, retired) = registry.draw(member(MOST_ROWS as u64));
            assert_eq!(retired.len(), RETIRE_BATCH);
            assert!(retired.iter().all(|(row, _)| row.scope() == OnlyIn::Guilds));
            assert_eq!(registry.asked.len(), MOST_ROWS - RETIRE_BATCH + 1);
            assert!(!registry.snapshots.contains_key(&member(2)));
            assert!(!registry.has_click(member(2), &old));
            let slots: HashSet<_> = registry.asked.values().map(|request| request.slot).collect();
            assert_eq!(slots.len(), registry.asked.len());
            assert!(slots.iter().all(|&slot| slot < MOST_ROWS));
        }
        for (row, shown) in kept {
            assert!(Arc::ptr_eq(&shown, &for_view(row, 10)));
            assert!(registry().has_click(row, shown[0].click.as_deref().unwrap()));
        }
        assert!(!answer("Rows", &queued));
        assert!(for_view(member(2), 11).is_empty());
        reply("Rows", member(2), 1);
        assert!(!answer("Rows", &queued));
        assert_eq!(for_view(member(2), 11)[0].text.as_deref(), Some("Rows"));
        assert!(!registry().has_click(member(2), &old));
        clear_owner("Rows");
        clear_owner("Counts");
        clear_account();
    }

    #[test]
    fn another_view_mount_widens_only_that_rows_next_invalidation() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        clear_account();
        capture_channel_view("channel-list", 20);
        let row = Row::Channel { channel: 77 };
        let other = Row::Channel { channel: 78 };
        register("Counts", &json!({"identifier":"shared","onlyIn":"channels"})).unwrap();
        for row in [row, other] {
            for_view(row, 21);
            reply("Counts", row, 1);
        }
        registry().take_redraw();
        for_view(other, 25);
        for view in 21..=23 {
            for_view(row, view);
        }
        assert!(registry().list_views.is_empty());
        reply("Counts", other, 2);
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([20, 25])));
        reply("Counts", row, 2);
        assert_eq!(registry().take_redraw(), (true, BTreeSet::from([20, 22, 23])));
        for_view(row, 24);
        reply("Counts", row, 1);
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([20, 24])));
        clear_owner("Counts");
        clear_account();
    }

    #[test]
    fn channel_rows_require_opt_in_and_only_accept_clicks_for_their_own_channel() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let id = 123456789012345678;
        let channel = Row::Channel { channel: id };
        let other = Row::Channel {
            channel: id + (1 << 32),
        };
        let dm = Row::Dm { channel: id };
        register("Legacy", &json!({ "identifier": "shared" })).unwrap();
        assert!(for_row(channel).is_empty());
        assert!(!registry().asked.contains_key(&channel));
        register("Counts", &json!({ "identifier": "shared", "onlyIn": "channels" })).unwrap();
        assert_eq!(channel.payload()["channelId"], "123456789012345678");
        assert_eq!(Row::parse(&channel.payload()), Some(channel));
        for row in [channel, other, dm] {
            assert!(for_row(row).is_empty());
            reply("Legacy", row, 1);
            reply("Counts", row, 1);
            let items = for_row(row);
            assert_eq!(items.len(), 1);
            assert_eq!(
                items[0].text.as_deref(),
                Some(if row == dm { "Legacy" } else { "Counts" })
            );
        }
        let click = for_row(channel).remove(0).click.unwrap();
        assert!(registry().has_click(channel, &click));
        assert!(!registry().has_click(other, &click));
        assert!(!registry().has_click(dm, &click));
        unregister("Counts", "shared");
        assert!(!registry().asked.contains_key(&channel));
        assert!(!registry().has_click(channel, &click));
        assert!(!for_row(dm).is_empty());
        clear_owner("Legacy");
    }

    #[test]
    fn dm_decorators_keep_their_order_and_clicks_when_another_owner_changes_scope() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let dm = Row::Dm {
            channel: 123456789012345678,
        };
        let dms = json!({ "identifier": "shared", "onlyIn": "dms" });
        register("First", &dms).unwrap();
        register("Second", &dms).unwrap();
        assert!(for_row(dm).is_empty());
        reply("Second", dm, 1);
        reply("First", dm, 9);
        let shown = for_row(dm);
        assert_eq!(shown.len(), 9);
        assert_eq!(shown[8].text.as_deref(), Some("Second"));
        let first = shown[0].click.as_deref().unwrap();
        let second = shown[8].click.as_deref().unwrap();
        register("First", &json!({ "identifier": "shared", "onlyIn": "guilds" })).unwrap();
        reply("First", dm, 1);
        assert_eq!(for_row(dm), &shown[8..]);
        assert!(!registry().has_click(dm, first));
        assert!(registry().has_click(dm, second));
        register("First", &dms).unwrap();
        assert_eq!(for_row(dm), &shown[8..]);
        reply("First", dm, 1);
        assert_eq!(for_row(dm)[0].text.as_deref(), Some("First"));
        assert!(!registry().has_click(dm, first));
        clear_owner("First");
        assert_eq!(for_row(dm), &shown[8..]);
        unregister("Second", "shared");
        assert!(!registry().asked.contains_key(&dm));
        assert!(!registry().has_click(dm, second));
    }

    #[test]
    fn account_change_drops_decorations_and_rejects_old_clicks_on_the_same_member() {
        let _guard = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let member = Row::Member {
            guild: 55,
            user: 1,
            owner: false,
        };
        register("Account", &json!({ "identifier": "shared" })).unwrap();
        assert!(for_row(member).is_empty());
        reply("Account", member, 1);
        let old = for_row(member).remove(0).click.unwrap();
        let mut stale = member.request();
        stale["decorators"] = json!([{"identifier":"shared","items":[{"text":"stale"}]}]);
        clear_account();
        assert!(!answer("Account", &stale));
        assert!(for_row(member).is_empty());
        assert!(!answer("Account", &stale));
        reply("Account", member, 1);
        let new = for_row(member).remove(0).click.unwrap();
        assert!(!registry().has_click(member, &old));
        assert!(registry().has_click(member, &new));
        clear_owner("Account");
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InlinePart {
    pub text: String,
    pub bold: bool,
    pub emoji: Option<String>,
}
