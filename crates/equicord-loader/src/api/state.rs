// Shared live Discord client state populated once in Rust from inbound Gateway events,
// mirroring original Equicord's core stores (UserStore, GuildStore, ChannelStore,
// RelationshipStore, VoiceStateStore, PresenceStore, MessageStore) without every plugin
// re-parsing multi-megabyte READY payloads in JS.
//
// Entries are stored as compact serialized JSON (`Box<str>`) with strict cardinality caps
// rather than `serde_json::Value` BTreeMap trees (~8-12x lower memory footprint on large
// signed-in accounts, and zero re-serialization overhead on JS store queries).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::guild_notifications::GuildSettings;
use super::read_states::ReadStates;

const MAX_USERS: usize = 4096;
const MAX_PRESENCES: usize = 2048;
const MAX_CHANNELS_TRACKED: usize = 128;
const MAX_MESSAGES_PER_CHANNEL: usize = 100;
const MAX_PHOENIX_MESSAGES: usize = 256;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
const MAX_HISTORY_MESSAGES: usize = 256;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
const HISTORY_READ_INTERVAL: Duration = Duration::from_secs(4);
const MAX_HISTORY_REQUESTS: usize = 128;
const MAX_GUILD_MEMBERS: usize = 200;
const MAX_MESSAGE_OVERRIDES: usize = 4096;
const MAX_HYDRATED_CHANNELS: usize = 2048;
#[cfg(not(test))]
const MAX_HYDRATED_GUILDS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSegment {
    pub bold: bool,
    pub kind: String, // "unchanged" | "added" | "removed"
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditHistoryLine {
    pub segments: Vec<DiffSegment>,
    pub suffix: String, // e.g. "(edited)"
}

#[derive(Clone, Debug, Default)]
pub struct MessageRowOverride {
    pub hidden: bool,
    manually_hidden: bool,
    keyword_hidden: bool,
    pub keyword_collapsed: bool,
    pub keyword_expanded: bool,
    blocked_hidden: bool,
    local_hidden: bool,
    pub hide_media: bool,
    pub media_removed: bool,
    pub content: Option<String>,
    pub embed_title: Option<String>,
    pub embed_description: Option<String>,
    pub embed_url: Option<String>,
    pub deleted: bool,
    pub delete_style: String,
    pub reply_preview_deleted: Option<bool>,
    pub compact_history: bool,
    pub collapsed_label: Option<String>,
    /// Plugin-supplied words for a collapsed keyword match and its reveal hint.
    pub keyword_label: Option<String>,
    pub keyword_action: Option<String>,
    /// Plugin-supplied heading and body of the hidden-media card.
    pub media_title: Option<String>,
    pub media_body: Option<String>,
    pub collapsed_author: Option<String>,
    /// Localized tooltip and accessible name for the bar toggle when it expands.
    pub collapsed_show_label: Option<String>,
    /// Localized tooltip and accessible name for the bar toggle when it folds.
    pub collapsed_hide_label: Option<String>,
    pub collapsed_header: Option<Value>,
    pub highlight_hidden: bool,
    pub collapsed: bool,
    pub collapsed_expanded: bool,
    pub edit_lines: Vec<EditHistoryLine>,
    pub has_history: bool,
    pub diff_disabled: bool,
    pub show_edit_diffs: bool,
    historical_fields: Arc<Map<String, Value>>,
}

impl MessageRowOverride {
    fn deleted_text(&self) -> bool {
        self.deleted && !self.highlight_hidden && self.delete_style != "overlay"
    }

    // Phoenix paints the preview with the row palette. The message body has its own element.
    pub fn deleted_row_text(&self) -> bool {
        self.reply_preview_deleted.unwrap_or_else(|| self.deleted_text()) && self.delete_style != "overlay"
    }

    fn is_empty(&self) -> bool {
        !self.hidden
            && !self.keyword_collapsed
            && !self.hide_media
            && !self.media_removed
            && self.content.is_none()
            && self.embed_title.is_none()
            && self.embed_description.is_none()
            && self.embed_url.is_none()
            && !self.deleted
            && self.reply_preview_deleted != Some(true)
            && !self.highlight_hidden
            && !self.collapsed
            && !self.collapsed_expanded
            && !self.has_history
            && !self.diff_disabled
            && !self.show_edit_diffs
            && self.edit_lines.is_empty()
            && self.historical_fields.is_empty()
    }
}

#[derive(Default)]
struct OverrideCache {
    map: HashMap<u64, MessageRowOverride>,
    order: VecDeque<u64>,
}

impl OverrideCache {
    fn remove(&mut self, id: u64) {
        self.map.remove(&id);
        self.order.retain(|&existing| existing != id);
    }
}

static MESSAGE_OVERRIDES: RwLock<Option<OverrideCache>> = RwLock::new(None);
static HYDRATED_CHANNELS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
static PENDING_HYDRATE: AtomicU64 = AtomicU64::new(0);
static ACCOUNT_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn account_generation() -> u64 {
    ACCOUNT_GENERATION.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn profile_session(guild: Option<u64>) -> Option<(u64, u64)> {
    with_state(|s| {
        if guild.is_some_and(|id| !s.guilds.contains_key(&id.to_string())) {
            return None;
        }
        Some((s.me_id.as_deref()?.parse().ok()?, account_generation()))
    })
    .flatten()
}

static HYDRATE_FAILURE_LOGGED: OnceLock<()> = OnceLock::new();
#[cfg(not(test))]
static HYDRATED_GUILDS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
const HYDRATE_TTL: Duration = Duration::from_secs(60);

struct ClientState {
    me: Option<Box<str>>,
    me_id: Option<String>,
    premium_type: Option<u64>,
    ready_accounts: Vec<u64>,
    server_trace: Vec<String>,
    status: String,
    self_activities: Box<str>,
    session_platforms: Option<Box<str>>,
    users: HashMap<String, Box<str>>,
    mention_profiles: HashMap<String, Box<str>>,
    mention_names: HashMap<u64, String>,
    user_order: VecDeque<String>,
    guilds: HashMap<String, Box<str>>,
    member_requests: HashMap<String, Instant>,
    guild_settings: HashMap<String, GuildSettings>,
    guild_owners: HashMap<u64, u64>,
    member_avatars: HashMap<u64, std::collections::HashSet<u64>>,
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    role_icons: super::role_icons::RoleIcons,
    channels: HashMap<String, (Option<String>, Box<str>)>,
    dm_by_recipient: BTreeSet<(u64, u64)>,
    read_states: ReadStates,
    relationships: HashMap<String, (Option<u64>, Box<str>)>,
    voice_states: HashMap<String, (String, Box<str>)>,
    streams: HashMap<String, super::streams::Details>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    own_voice: Option<OwnVoice>,
    presences: HashMap<String, Box<str>>,
    presence_order: VecDeque<String>,
    messages: HashMap<String, VecDeque<CachedMessage>>,
    message_channel_order: VecDeque<String>,
    history: VecDeque<(String, CachedMessage)>,
    history_read: Option<HistoryRead>,
    recent_pages: HashMap<String, MessagePage>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_read_started: Option<Instant>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_queue: VecDeque<(u64, u64)>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    history_worker: Option<Instant>,
}

struct HistoryRead {
    channel: String,
    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    message: u64,
    page: MessagePage,
}

// Both the initial page and the accessory request can be in flight while
// edits and deletes arrive. An edit never revives a tombstone.
struct MessagePage {
    started: Instant,
    changed: HashMap<String, Option<Map<String, Value>>>,
    stale: bool,
}

impl MessagePage {
    fn new(started: Instant) -> Self {
        Self {
            started,
            changed: HashMap::new(),
            stale: false,
        }
    }

    fn update(&mut self, message: &str, fields: Option<&Map<String, Value>>) {
        if self.stale {
            return;
        }
        if self.changed.len() == MAX_HISTORY_REQUESTS && !self.changed.contains_key(message) {
            self.stale = true;
            self.changed.clear();
            return;
        }
        let Some(fields) = fields else {
            self.changed.insert(message.to_owned(), None);
            return;
        };
        if let Some(current) = self
            .changed
            .entry(message.to_owned())
            .or_insert_with(|| Some(Map::new()))
        {
            current.extend(
                fields
                    .iter()
                    .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
    }

    fn merge(&mut self, id: &str, fields: &mut Map<String, Value>) -> bool {
        match self.changed.get_mut(id) {
            Some(None) => return false,
            Some(Some(updated)) => fields.extend(std::mem::take(updated)),
            None => {}
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CachedMessage {
    id: String,
    author_id: Option<Box<str>>,
    author_username: Option<Box<str>>,
    json: Box<str>,
}

impl CachedMessage {
    fn new(id: &str, msg: &Value) -> Self {
        let mut cached = Self {
            id: id.to_owned(),
            author_id: None,
            author_username: None,
            json: Box::default(),
        };
        cached.set(msg);
        cached
    }

    fn set(&mut self, msg: &Value) {
        self.author_id = msg["author"]["id"].as_str().map(Box::from);
        self.author_username = msg["author"]["username"].as_str().map(Box::from);
        self.json = compact(msg);
    }
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            me: None,
            me_id: None,
            premium_type: None,
            ready_accounts: Vec::new(),
            server_trace: Vec::new(),
            status: "online".to_owned(),
            self_activities: "[]".into(),
            session_platforms: None,
            users: HashMap::new(),
            mention_profiles: HashMap::new(),
            mention_names: HashMap::new(),
            user_order: VecDeque::new(),
            guilds: HashMap::new(),
            member_requests: HashMap::new(),
            guild_settings: HashMap::new(),
            guild_owners: HashMap::new(),
            member_avatars: HashMap::new(),
            #[cfg(any(test, all(windows, target_arch = "x86_64")))]
            role_icons: super::role_icons::RoleIcons::default(),
            channels: HashMap::new(),
            dm_by_recipient: BTreeSet::new(),
            read_states: ReadStates::default(),
            relationships: HashMap::new(),
            voice_states: HashMap::new(),
            streams: HashMap::new(),
            #[cfg(all(windows, target_arch = "x86_64"))]
            own_voice: None,
            presences: HashMap::new(),
            presence_order: VecDeque::new(),
            messages: HashMap::new(),
            message_channel_order: VecDeque::new(),
            history: VecDeque::new(),
            history_read: None,
            recent_pages: HashMap::new(),
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_read_started: None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_queue: VecDeque::new(),
            #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
            history_worker: None,
        }
    }
}

impl ClientState {
    fn unread_messages(&self, cached: Vec<[u64; 3]>) -> HashMap<String, std::collections::HashSet<String>> {
        let mut unread = HashMap::<String, std::collections::HashSet<String>>::new();
        for (channel, messages) in &self.messages {
            if !self.channels.get(channel).is_some_and(|(guild, _)| guild.is_some()) {
                continue;
            }
            let Ok(id) = channel.parse() else { continue };
            let Some((acked, _)) = self.read_states.message_bounds(id) else {
                continue;
            };
            for message in messages {
                if acked != 0 && message.id.parse::<u64>().is_ok_and(|id| id > acked) {
                    unread.entry(channel.clone()).or_default().insert(message.id.clone());
                }
            }
        }
        for [channel, message, ack] in cached {
            let key = channel.to_string();
            if !self.channels.get(&key).is_some_and(|(guild, _)| guild.is_some()) {
                continue;
            }
            let live = self.read_states.message_bounds(channel).map_or(0, |(acked, _)| acked);
            if message > live.max(ack) {
                unread.entry(key).or_default().insert(message.to_string());
            }
        }
        unread
    }

    fn message(&self, channel: &str, id: &str) -> Option<&CachedMessage> {
        self.messages
            .get(channel)
            .and_then(|messages| messages.iter().find(|message| message.id == id))
            .or_else(|| {
                self.history
                    .iter()
                    .find_map(|(ch, message)| (ch == channel && message.id == id).then_some(message))
            })
    }

    fn message_mut(&mut self, channel: &str, id: &str) -> Option<&mut CachedMessage> {
        self.messages
            .get_mut(channel)
            .and_then(|messages| messages.iter_mut().find(|message| message.id == id))
            .or_else(|| {
                self.history
                    .iter_mut()
                    .find_map(|(ch, message)| (ch == channel && message.id == id).then_some(message))
            })
    }

    fn remove_channel_messages(&mut self, channel: &str) {
        self.messages.remove(channel);
        self.message_channel_order.retain(|id| id != channel);
        self.history.retain(|(id, _)| id != channel);
        #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
        if let Ok(channel) = channel.parse::<u64>() {
            self.history_queue.retain(|&(id, _)| id != channel);
        }
        self.supersede_history_read(channel);
    }

    fn update_history_read(&mut self, channel: &str, message: &str, fields: Option<&Map<String, Value>>) {
        #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
        if fields.is_none()
            && let (Ok(channel), Ok(message)) = (channel.parse::<u64>(), message.parse::<u64>())
        {
            self.history_queue.retain(|&row| row != (channel, message));
        }
        if let Some(read) = self.history_read.as_mut().filter(|read| read.channel == channel) {
            read.page.update(message, fields);
        }
        if let Some(page) = self.recent_pages.get_mut(channel) {
            page.update(message, fields);
        }
    }

    fn supersede_history_read(&mut self, channel: &str) {
        self.recent_pages.remove(channel);
        if let Some(read) = self.history_read.as_mut().filter(|read| read.channel == channel) {
            read.page.stale = true;
        }
    }
}

static STATE: RwLock<Option<ClientState>> = RwLock::new(None);

fn with_state_mut(f: impl FnOnce(&mut ClientState)) {
    if let Ok(mut guard) = STATE.write() {
        let state = guard.get_or_insert_with(ClientState::default);
        f(state);
    }
}

fn with_state<R>(f: impl FnOnce(&ClientState) -> R) -> Option<R> {
    let guard = STATE.read().ok()?;
    guard.as_ref().map(f)
}

fn compact(value: &Value) -> Box<str> {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".to_owned())
        .into_boxed_str()
}

fn join_json_array(items: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut out = String::from("[");
    let mut first = true;
    for item in items {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(item.as_ref());
    }
    out.push(']');
    out
}

pub fn interested(event: &str) -> bool {
    matches!(
        event,
        "READY"
            | "READY_SUPPLEMENTAL"
            | "USER_UPDATE"
            | "USER_SETTINGS_UPDATE"
            | "USER_GUILD_SETTINGS_UPDATE"
            | "USER_SETTINGS_PROTO_UPDATE"
            | "SESSIONS_REPLACE"
            | "GUILD_CREATE"
            | "GUILD_UPDATE"
            | "GUILD_DELETE"
            | "GUILD_EMOJIS_UPDATE"
            | "GUILD_STICKERS_UPDATE"
            | "GUILD_ROLE_CREATE"
            | "GUILD_ROLE_UPDATE"
            | "GUILD_ROLE_DELETE"
            | "GUILD_MEMBERS_CHUNK"
            | "GUILD_MEMBER_ADD"
            | "GUILD_MEMBER_REMOVE"
            | "GUILD_MEMBER_UPDATE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "CHANNEL_DELETE"
            | "CHANNEL_UNREAD_UPDATE"
            | "PASSIVE_UPDATE_V1"
            | "PASSIVE_UPDATE_V2"
            | "THREAD_CREATE"
            | "THREAD_UPDATE"
            | "THREAD_DELETE"
            | "THREAD_LIST_SYNC"
            | "THREAD_MEMBER_UPDATE"
            | "THREAD_MEMBERS_UPDATE"
            | "RELATIONSHIP_ADD"
            | "RELATIONSHIP_UPDATE"
            | "RELATIONSHIP_REMOVE"
            | "VOICE_STATE_UPDATE"
            | "STREAM_CREATE"
            | "STREAM_UPDATE"
            | "STREAM_DELETE"
            | "PRESENCE_UPDATE"
            | "GUILD_MEMBER_LIST_UPDATE"
            | "MESSAGE_CREATE"
            | "MESSAGE_REACTION_ADD"
            | "MESSAGE_REACTION_REMOVE"
            | "MESSAGE_REACTION_REMOVE_ALL"
            | "MESSAGE_REACTION_REMOVE_EMOJI"
            | "MESSAGE_ACK"
            | "MESSAGE_UPDATE"
            | "MESSAGE_DELETE"
            | "MESSAGE_DELETE_BULK"
    )
}

fn switch_account(state: &mut ClientState) {
    let accounts = std::mem::take(&mut state.ready_accounts);
    *state = ClientState::default();
    state.ready_accounts = accounts;
    clear_account();
}

fn clear_account() {
    ACCOUNT_GENERATION.fetch_add(1, Ordering::AcqRel);
    super::gateway::clear_account();
    crate::patches::messages::clear_account();
    *HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    PENDING_HYDRATE.store(0, Ordering::Relaxed);
    #[cfg(not(test))]
    {
        *HYDRATED_GUILDS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    *MESSAGE_OVERRIDES.write().unwrap_or_else(|e| e.into_inner()) = None;
    crate::plugin_api::commands::clear_account();
    crate::plugin_api::audio_player::clear_account();
    crate::plugin_api::notifications::card::retire(None);
    crate::plugin_api::composer::clear_account();
    crate::plugin_api::member_list_decorators::clear_account();
    crate::patches::better_folders::clear_account();
    crate::plugin_api::extensions::clear_message_context();
    crate::plugin_api::extensions::clear_account_mentions();
    crate::plugin_api::extensions::forget_message_rules(None);
    crate::plugin_api::context_menu::clear_account();
    crate::plugin_api::chat_buttons::MAIN_CHANNEL.store(0, Ordering::Relaxed);
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        crate::patches::sidebar_chat::clear_account();
        crate::patches::instant_screenshare::clear_account();
        crate::plugin_api::call_controls::clear_account();
        crate::patches::vc_panel_settings::clear_account();
        crate::plugin_api::video_playback::clear_account();
        crate::plugin_api::voice_playback::clear_account();
    }
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = STATE.write() {
        *guard = None;
    }
    crate::plugin_api::user_settings::reset();
    crate::plugin_api::frecency::reset();
    clear_account();
}

fn record_user(state: &mut ClientState, user: &Value) {
    let Some(id) = user.get("id").and_then(Value::as_str) else {
        return;
    };
    let encoded = compact(user);
    if !state.users.contains_key(id) {
        if state.users.len() >= MAX_USERS {
            while let Some(oldest) = state.user_order.pop_front() {
                if state.me_id.as_deref() == Some(oldest.as_str()) {
                    continue;
                }
                if state.users.remove(&oldest).is_some() {
                    state.mention_profiles.remove(&oldest);
                    if let Ok(id) = oldest.parse::<u64>() {
                        state.mention_names.remove(&id);
                    }
                    break;
                }
            }
        }
        state.user_order.push_back(id.to_owned());
    }
    if let Ok(id) = id.parse::<u64>()
        && id != 0
        && let Some(username) = user.get("username").and_then(Value::as_str)
    {
        let display = user.get("global_name").and_then(Value::as_str).unwrap_or_default();
        state
            .mention_names
            .insert(id, format!("{username}\n{display}").to_lowercase());
    }
    state.users.insert(id.to_owned(), encoded);
}

fn record_channel(state: &mut ClientState, ch: &Value, guild_id: Option<&str>) {
    record_channel_data(state, ch, guild_id, false);
}

// Only a one-to-one DM has a unique other participant. Some snapshots include self.
fn dm_recipient(channel: &Value, me: Option<&str>) -> Option<u64> {
    if channel["type"] != 1 || !channel["guild_id"].is_null() {
        return None;
    }
    let ids = channel["recipient_ids"].as_array()?;
    if channel["recipients"]
        .as_array()
        .is_some_and(|users| users.len() != ids.len())
    {
        return None;
    }
    let user = match ids.as_slice() {
        [user] => user.as_str()?,
        [a, b] if Some(a.as_str()?) == me => b.as_str()?,
        [a, b] if Some(b.as_str()?) == me => a.as_str()?,
        _ => return None,
    };
    if Some(user) == me || user.starts_with(['+', '0']) {
        return None;
    }
    user.parse().ok()
}

impl ClientState {
    fn direct_channel(&self, user: u64) -> Option<u64> {
        let mut matches = self.dm_by_recipient.range((user, 0)..=(user, u64::MAX));
        let &(_, channel) = matches.next()?;
        matches.next().is_none().then_some(channel)
    }

    // A second DM for one recipient makes the route ambiguous. Notify only
    // a sibling losing or regaining its unique recipient, after releasing STATE.
    fn index_dm(&mut self, channel: u64, previous: Option<u64>, current: Option<u64>) -> [Option<u64>; 2] {
        if previous == current {
            return [None; 2];
        }
        let restored = previous.and_then(|user| {
            self.dm_by_recipient.remove(&(user, channel));
            self.direct_channel(user)
        });
        let displaced = current.and_then(|user| {
            let other = self.direct_channel(user);
            self.dm_by_recipient.insert((user, channel));
            other
        });
        [restored, displaced]
    }
}

pub(crate) fn dm_channel_id(user: u64) -> Option<u64> {
    with_state(|state| state.direct_channel(user)).flatten()
}

fn record_channel_data(state: &mut ClientState, ch: &Value, guild_id: Option<&str>, partial: bool) -> [Option<u64>; 2] {
    let Some(id) = ch.get("id").and_then(Value::as_str) else {
        return [None; 2];
    };
    let existing_ch: Option<Value> = state
        .channels
        .get(id)
        .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok());
    // A partial rename cannot erase the owner or inherited access rules.
    // Explicit nulls and empty arrays still replace the previous fields.
    let previous = existing_ch.as_ref().filter(|_| partial);
    let field = |key: &str| ch.get(key).or_else(|| previous?.get(key));
    let resolved_guild = guild_id.or_else(|| field("guild_id").and_then(Value::as_str));
    // THREAD_UPDATE can archive or move a thread without repeating its type.
    let kind = field("type").and_then(Value::as_u64);
    state.read_states.channel_with_type(ch, resolved_guild, kind);
    if matches!(kind, Some(10..=12))
        && let Some(member) = ch.get("member")
    {
        state
            .read_states
            .thread_update(&ch["id"], member, state.me_id.as_deref());
    }
    let mut entry = json!({
        "id": id,
        "type": kind.unwrap_or(0),
        "name": field("name").and_then(Value::as_str).unwrap_or(""),
        "topic": field("topic").and_then(Value::as_str).unwrap_or(""),
        "rate_limit_per_user": field("rate_limit_per_user").and_then(Value::as_u64).unwrap_or(0),
        "last_message_id": field("last_message_id"),
        "parent_id": field("parent_id"),
        "user_limit": field("user_limit").and_then(Value::as_u64).unwrap_or(0),
        "nsfw": field("nsfw").and_then(Value::as_bool).unwrap_or(false),
        "thread_metadata": field("thread_metadata"),
        "permission_overwrites": field("permission_overwrites").cloned().unwrap_or_else(|| json!([])),
    });
    if let Some(previous) = previous.and_then(|old| old["thread_metadata"].as_object())
        && let Some(update) = ch["thread_metadata"].as_object()
    {
        let mut metadata = previous.clone();
        metadata.extend(update.clone());
        entry["thread_metadata"] = Value::Object(metadata);
    }
    if let Some(gid) = resolved_guild {
        entry["guild_id"] = Value::String(gid.to_owned());
    }
    if let Some(icon) = ch.get("icon").or_else(|| existing_ch.as_ref()?.get("icon"))
        && icon.is_string()
    {
        entry["icon"] = icon.clone();
    }
    if let Some(recipients) = ch.get("recipients").and_then(Value::as_array) {
        let mut ids = Vec::with_capacity(recipients.len());
        for u in recipients {
            record_user(state, u);
            if let Some(uid) = u.get("id").and_then(Value::as_str) {
                ids.push(Value::String(uid.to_owned()));
            }
        }
        entry["recipient_ids"] = Value::Array(ids);
        entry["recipients"] = Value::Array(recipients.clone());
    } else if let Some(recipient_ids) = ch.get("recipient_ids").and_then(Value::as_array) {
        entry["recipient_ids"] = Value::Array(recipient_ids.clone());
    } else if let Some(prev) = existing_ch.as_ref() {
        if let Some(prev_ids) = prev.get("recipient_ids") {
            entry["recipient_ids"] = prev_ids.clone();
        }
        if let Some(prev_recips) = prev.get("recipients") {
            entry["recipients"] = prev_recips.clone();
        }
    }
    let mut siblings = [None; 2];
    if (kind == Some(1) || existing_ch.as_ref().is_some_and(|ch| ch["type"] == 1))
        && let Ok(channel) = id.parse::<u64>()
        && channel != 0
    {
        let me = state.me_id.as_deref();
        let previous = existing_ch.as_ref().and_then(|ch| dm_recipient(ch, me));
        let current = dm_recipient(&entry, me);
        siblings = state.index_dm(channel, previous, current);
    }
    state
        .channels
        .insert(id.to_owned(), (resolved_guild.map(str::to_owned), compact(&entry)));
    siblings
}

fn synced_threads(threads: &[Value]) -> impl Iterator<Item = (&str, &Value)> {
    threads
        .iter()
        .filter(|thread| matches!(thread["type"].as_u64(), Some(10..=12)))
        .filter_map(|thread| Some((thread["id"].as_str()?, thread)))
}

fn record_thread_sync(state: &mut ClientState, data: &Value) {
    let (Some(guild), Some(threads)) = (data["guild_id"].as_str(), data["threads"].as_array()) else {
        return;
    };
    // A sync may be the first snapshot of a saved thread. Record its channel
    // and parent before applying the authoritative membership list.
    let mut synced = Vec::new();
    for (id, thread) in synced_threads(threads) {
        record_channel(state, thread, Some(guild));
        synced.push(id);
    }
    state.read_states.sync_threads(data, state.me_id.as_deref());
    if synced.is_empty() {
        return;
    }
    let Some(raw) = state.guilds.get_mut(guild) else { return };
    let Ok(mut summary) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(ids) = summary["channel_ids"].as_array_mut() else {
        return;
    };
    let mut known: std::collections::HashSet<_> = ids.iter().filter_map(Value::as_str).collect();
    synced.retain(|id| known.insert(id));
    if !synced.is_empty() {
        ids.extend(synced.into_iter().map(|id| Value::String(id.to_owned())));
        *raw = compact(&summary);
    }
}

#[derive(Default)]
struct RemovedRows {
    account: u64,
    guild: Option<u64>,
    channels: Vec<String>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    unavailable: bool,
}

impl RemovedRows {
    fn retire(self) {
        if self.guild.is_some() || !self.channels.is_empty() {
            #[cfg(all(windows, target_arch = "x86_64"))]
            crate::patches::better_folders::selection::retire(
                self.account,
                self.guild,
                &self.channels,
                self.unavailable,
            );
            crate::plugin_api::member_list_decorators::retire_rows(self.account, self.guild, &self.channels);
        }
    }
}

fn record_guild(state: &mut ClientState, guild: &Value, self_member: Option<Value>, removed: &mut RemovedRows) {
    let Some(gid) = guild.get("id").and_then(Value::as_str) else {
        return;
    };
    let existing: Option<Value> = state
        .guilds
        .get(gid)
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let is_partial = guild.get("data_mode").and_then(Value::as_str) == Some("partial");
    let partial = guild.get("partial_updates");

    let has_channels = guild.get("channels").and_then(Value::as_array).is_some();
    let mut channel_ids: Vec<Value> = if is_partial || !has_channels {
        existing
            .as_ref()
            .and_then(|e| e.get("channel_ids").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if !has_channels {
        for (cid, (ch_gid, _)) in &state.channels {
            if ch_gid.as_deref() == Some(gid) && !channel_ids.iter().any(|v| v.as_str() == Some(cid.as_str())) {
                channel_ids.push(Value::String(cid.clone()));
            }
        }
    }
    let mut push_channel = |ch: &Value| {
        if let Some(cid) = ch.get("id").and_then(Value::as_str)
            && !channel_ids.iter().any(|v| v.as_str() == Some(cid))
        {
            channel_ids.push(Value::String(cid.to_owned()));
        }
        record_channel(state, ch, Some(gid));
    };
    if let Some(channels) = guild.get("channels").and_then(Value::as_array) {
        for ch in channels {
            push_channel(ch);
        }
    }
    if let Some(channels) = partial.and_then(|p| p.get("channels")).and_then(Value::as_array) {
        for ch in channels {
            push_channel(ch);
        }
    }
    if let Some(threads) = guild.get("threads").and_then(Value::as_array) {
        for th in threads {
            push_channel(th);
        }
        for th in threads {
            // A moderator can see private threads they haven't joined.
            if th["type"] != 12 && th.get("member").is_none() {
                state.read_states.joined_thread(&th["id"], true);
            }
        }
    }
    state.read_states.channel_updates(gid, &guild["channel_updates"]);
    // A partial snapshot can omit live channels. Only explicit IDs owned
    // by this guild can evict cached rows, never a category's children.
    if let Some(ids) = guild["partial_updates"]["deleted_channel_ids"].as_array() {
        let mut deleted = std::collections::HashSet::new();
        for id in ids.iter().filter_map(Value::as_str) {
            if state
                .channels
                .get(id)
                .is_some_and(|(owner, _)| owner.as_deref() != Some(gid))
            {
                continue;
            }
            state.read_states.remove(id);
            if let Some((channel, _)) = state.channels.remove_entry(id) {
                state.remove_channel_messages(id);
                deleted.insert(id);
                removed.channels.push(channel);
            }
        }
        if !deleted.is_empty() {
            removed.account = account_generation();
            channel_ids.retain(|id| !id.as_str().is_some_and(|id| deleted.contains(id)));
        }
    }
    if let Some(members) = guild.get("members").and_then(Value::as_array) {
        for member in members {
            record_member_avatar(state, &guild["id"], member, None);
        }
        for m in members.iter().take(MAX_GUILD_MEMBERS) {
            if let Some(u) = m.get("user") {
                record_user(state, u);
            }
        }
    }
    if let Some(states) = guild.get("voice_states").and_then(Value::as_array) {
        for vs in states {
            record_voice_state(state, vs, Some(gid));
        }
    }
    if let Some(presences) = guild.get("presences").and_then(Value::as_array) {
        for p in presences {
            record_presence(state, p);
        }
    }
    let props = guild.get("properties");
    let field = |key: &str| {
        guild
            .get(key)
            .or_else(|| props.and_then(|p| p.get(key)))
            .or_else(|| existing.as_ref().and_then(|e| e.get(key)))
    };
    let array_field = |key: &str| -> Value {
        if let Some(arr) = guild.get(key).and_then(Value::as_array)
            && (!arr.is_empty() || !is_partial)
        {
            return Value::Array(arr.clone());
        }
        if let Some(arr) = partial.and_then(|p| p.get(key)).and_then(Value::as_array)
            && !arr.is_empty()
        {
            return Value::Array(arr.clone());
        }
        existing
            .as_ref()
            .and_then(|e| e.get(key).cloned())
            .unwrap_or_else(|| json!([]))
    };
    let mut members: Vec<Value> = match guild.get("members").and_then(Value::as_array) {
        Some(arr) if !arr.is_empty() => arr.iter().take(MAX_GUILD_MEMBERS).cloned().collect(),
        _ => existing
            .as_ref()
            .and_then(|e| e.get("members").and_then(Value::as_array).cloned())
            .unwrap_or_default(),
    };
    // A full guild snapshot can place our own roles past the ordinary
    // member cache limit. Explicit merged_members still takes precedence.
    let own = self_member.or_else(|| {
        let id = state.me_id.as_deref()?;
        guild
            .get("members")?
            .as_array()?
            .get(MAX_GUILD_MEMBERS..)?
            .iter()
            .find(|member| member_user_id(member) == Some(id))
            .cloned()
    });
    if let Some(me) = own {
        put_self_member(&mut members, me);
    }
    let summary = json!({
        "id": gid,
        "name": field("name").and_then(Value::as_str).unwrap_or_default(),
        "description": field("description"),
        "icon": field("icon").cloned().unwrap_or(Value::Null),
        "owner_id": field("owner_id").cloned().unwrap_or(Value::Null),
        "rules_channel_id": field("rules_channel_id"),
        "default_message_notifications": field("default_message_notifications"),
        "features": field("features").cloned().unwrap_or_else(|| json!([])),
        "roles": array_field("roles"),
        "emojis": array_field("emojis"),
        "stickers": array_field("stickers"),
        "members": members,
        "member_count": guild.get("member_count").or_else(|| existing.as_ref().and_then(|e| e.get("member_count"))).cloned().unwrap_or(Value::Null),
        "channel_ids": channel_ids,
    });
    if let (Ok(id), Some(owner)) = (gid.parse(), summary["owner_id"].as_str().and_then(|o| o.parse().ok())) {
        state.guild_owners.insert(id, owner);
    }
    if !state.read_states.guild_removed(gid) {
        #[cfg(any(test, all(windows, target_arch = "x86_64")))]
        if guild["roles"].is_array() || guild["partial_updates"]["roles"].is_array() {
            state.role_icons.replace(gid, &summary["roles"]);
        }
        state
            .guild_settings
            .entry(gid.to_owned())
            .or_default()
            .guild(guild["unavailable"] == true, field("default_message_notifications"));
    }
    state.guilds.insert(gid.to_owned(), compact(&summary));
}

fn member_user_id(member: &Value) -> Option<&str> {
    member
        .get("user")
        .and_then(|u| u.get("id"))
        .or_else(|| member.get("user_id"))
        .and_then(Value::as_str)
}

fn member_key(id: &str) -> Option<u64> {
    if id.starts_with(['+', '0']) {
        return None;
    }
    id.parse().ok()
}

fn member_event_user(data: &Value) -> Option<u64> {
    let user = member_user_id(data)?;
    if data["user_id"].as_str().is_some_and(|id| id != user) {
        return None;
    }
    member_key(user)
}

fn membership_target(data: &Value) -> Option<(u64, u64, u64)> {
    let guild = member_key(data["guild_id"].as_str()?)?;
    Some((account_generation(), guild, member_event_user(data)?))
}

fn includes_member_data(guild: &Value) -> bool {
    guild["members"].as_array().is_some_and(|members| !members.is_empty())
        || guild["roles"].is_array()
        || guild["partial_updates"]["roles"].is_array()
}

fn cache_members(existing: &mut Vec<Value>, members: &[Value]) {
    // Replacing a cached member remains possible at the cap. Index only
    // the bounded cache, never an entire incoming chunk.
    let mut positions: HashMap<_, _> = existing
        .iter()
        .enumerate()
        .filter_map(|(i, member)| Some((member_user_id(member)?.to_owned(), i)))
        .collect();
    for member in members {
        let Some(id) = member_user_id(member) else { continue };
        if let Some(&index) = positions.get(id) {
            existing[index] = member.clone();
        } else if existing.len() < MAX_GUILD_MEMBERS {
            positions.insert(id.to_owned(), existing.len());
            existing.push(member.clone());
        }
    }
}

fn put_self_member(members: &mut Vec<Value>, me: Value) {
    let me_id = member_user_id(&me).map(str::to_owned);
    members.retain(|m| member_user_id(m) != me_id.as_deref());
    members.insert(0, me);
    members.truncate(MAX_GUILD_MEMBERS);
}

fn ready_self_member(ready: &Value, guild_index: usize, me_id: &str) -> Option<Value> {
    let mut member = ready
        .get("merged_members")?
        .get(guild_index)?
        .as_array()?
        .iter()
        .find(|m| member_user_id(m) == Some(me_id))?
        .clone();
    member
        .as_object_mut()?
        .entry("user")
        .or_insert_with(|| json!({ "id": me_id }));
    Some(member)
}

fn record_guild_settings(state: &mut ClientState, settings: &Value) {
    let id = match &settings["guild_id"] {
        Value::String(id) => id.as_str(),
        Value::Null if settings["channel_overrides"].is_array() => "@me",
        _ => return,
    };
    if state.read_states.guild_removed(id) && !state.guild_settings.contains_key(id) {
        return;
    }
    let entry = state.guild_settings.entry(id.to_owned()).or_default();
    entry.update(settings);
    if let Some(previous) = entry.raw.as_mut()
        && let Ok(Value::Object(mut fields)) = serde_json::from_str(previous)
        && let Some(update) = settings.as_object()
    {
        fields.extend(update.clone());
        *previous = compact(&Value::Object(fields));
        return;
    }
    entry.raw = Some(compact(settings));
}

#[cfg(all(windows, target_arch = "x86_64"))]
struct OwnVoice {
    session: Option<u64>,
    joined: u64,
    activity: u64,
    stream_key: Option<String>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct VoiceConnection {
    pub channel: u64,
    pub joined: u64,
    pub activity: u64,
    pub sharing: bool,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl VoiceConnection {
    pub(crate) fn stream(self) -> Option<u64> {
        self.sharing.then_some(self.activity)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn voice_connection() -> Option<VoiceConnection> {
    with_state(|s| {
        let channel = s.voice_states.get(s.me_id.as_ref()?)?.0.parse().ok()?;
        let voice = s.own_voice.as_ref()?;
        Some(VoiceConnection {
            channel,
            joined: voice.joined,
            activity: voice.activity,
            sharing: voice.stream_key.is_some(),
        })
    })
    .flatten()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn in_voice() -> bool {
    voice_connection().is_some()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn matches_own_stream(key: &[u8]) -> bool {
    with_state(|s| {
        s.me_id.as_ref().is_some_and(|me| s.voice_states.contains_key(me))
            && s.own_voice
                .as_ref()
                .and_then(|v| v.stream_key.as_ref())
                .is_some_and(|expected| expected.as_bytes() == key)
    })
    .unwrap_or_default()
}

// Active streams by key: every sharing voice state, with any details the
// session observed, and streams it watches or shares from stream events.
fn stream_snapshot(state: &ClientState) -> std::collections::BTreeMap<String, Value> {
    let mut active = std::collections::BTreeMap::new();
    for (channel, raw) in state.voice_states.values() {
        let Ok(vs) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let Some(owner) = vs["user_id"].as_str().filter(|_| vs["self_stream"] == true) else {
            continue;
        };
        let key = super::streams::key(vs["guild_id"].as_str(), channel, owner);
        if let Some(stream) = super::streams::describe(&key, state.streams.get(&key)) {
            active.insert(key, stream);
        }
    }
    // A STREAM_CREATE can precede its owner's sharing voice state. Hide it
    // only when that owner is cached in another channel. A later voice state
    // that ends the share prunes the details in record_voice_state.
    for (key, details) in &state.streams {
        let elsewhere = super::streams::parse(key).is_some_and(|k| {
            state
                .voice_states
                .get(k.owner)
                .is_some_and(|(channel, _)| channel != k.channel)
        });
        if !elsewhere
            && !active.contains_key(key)
            && let Some(stream) = super::streams::describe(key, Some(details))
        {
            active.insert(key.clone(), stream);
        }
    }
    active
}

fn record_voice_state(state: &mut ClientState, vs: &Value, guild_id: Option<&str>) {
    let Some(uid) = vs.get("user_id").and_then(Value::as_str) else {
        return;
    };
    if let Some(u) = vs.get("member").and_then(|m| m.get("user")) {
        record_user(state, u);
    }
    let channel_id = vs.get("channel_id").and_then(Value::as_str);
    if let Some(cid) = channel_id {
        let previous = state
            .voice_states
            .get(uid)
            .filter(|(channel, _)| channel == cid)
            .and_then(|(_, raw)| serde_json::from_str::<Value>(raw).ok());
        // A READY snapshot only establishes when we first observed the connection.
        let observed = previous
            .as_ref()
            .and_then(|old| old["observed_since"].as_u64())
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            });
        let sharing = vs.get("self_stream").and_then(Value::as_bool).unwrap_or(false);
        let mut entry = json!({
            "observed_since": observed,
            "user_id": uid,
            "channel_id": cid,
            "self_mute": vs.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
            "self_deaf": vs.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
            "mute": vs.get("mute").and_then(Value::as_bool).unwrap_or(false),
            "deaf": vs.get("deaf").and_then(Value::as_bool).unwrap_or(false),
            "self_video": vs.get("self_video").and_then(Value::as_bool).unwrap_or(false),
            "self_stream": sharing,
        });
        if let Some(time) = vs["connected_at"]
            .as_u64()
            .or_else(|| previous.as_ref()?["connected_at"].as_u64())
        {
            entry["connected_at"] = time.into();
        }
        if let Some(gid) = guild_id.or_else(|| vs.get("guild_id").and_then(Value::as_str)) {
            entry["guild_id"] = Value::String(gid.to_owned());
            if let Some(nick) = vs["member"]["nick"].as_str() {
                entry["member"] = json!({ "nick": nick });
            }
            if let Some(roles) = vs["member"]["roles"]
                .as_array()
                .or_else(|| previous.as_ref()?["member"]["roles"].as_array())
            {
                entry["member"]["roles"] = Value::Array(roles.clone());
            }
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if state.me_id.as_deref() == Some(uid) {
            use std::hash::{BuildHasher, RandomState};

            // A same-channel reconnect can reuse both the stream key and the
            // public join timestamp. Keep the session ID out of cached JSON.
            static HASHER: OnceLock<RandomState> = OnceLock::new();
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let next = || NEXT.fetch_add(1, Ordering::Relaxed);
            let session = vs["session_id"]
                .as_str()
                .map(|id| HASHER.get_or_init(RandomState::new).hash_one(id));
            let same_call = state.own_voice.as_ref().filter(|voice| {
                previous
                    .as_ref()
                    .is_some_and(|old| old["connected_at"] == entry["connected_at"])
                    && session.is_none_or(|id| voice.session == Some(id))
            });
            let stream_key = sharing.then(|| match entry["guild_id"].as_str() {
                Some(gid) => format!("guild:{gid}:{cid}:{uid}"),
                None => format!("call:{cid}:{uid}"),
            });
            let joined = same_call.map_or_else(next, |voice| voice.joined);
            // A pending Go Live request must also expire across a complete
            // start and stop, when the stream key is absent again.
            let activity = same_call
                .filter(|voice| voice.stream_key == stream_key)
                .map_or_else(next, |voice| voice.activity);
            state.own_voice = Some(OwnVoice {
                joined,
                session: session.or_else(|| same_call?.session),
                activity,
                stream_key,
            });
        }
        state
            .voice_states
            .insert(uid.to_owned(), (cid.to_owned(), compact(&entry)));
        // A stream ends with its owner's share, channel or connection.
        let current = sharing.then(|| super::streams::key(entry["guild_id"].as_str(), cid, uid));
        state.streams.retain(|key, _| {
            super::streams::parse(key).is_none_or(|k| k.owner != uid) || current.as_deref() == Some(key)
        });
    } else {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if state.me_id.as_deref() == Some(uid) {
            state.own_voice = None;
        }
        state.voice_states.remove(uid);
        state
            .streams
            .retain(|key, _| super::streams::parse(key).is_none_or(|k| k.owner != uid));
    }
}

fn record_presence(state: &mut ClientState, p: &Value) {
    let Some(uid) = p
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(Value::as_str)
        .or_else(|| p.get("user_id").and_then(Value::as_str))
    else {
        return;
    };
    let entry = json!({
        "user_id": uid,
        "status": p.get("status").and_then(Value::as_str).unwrap_or("offline"),
        "client_status": p.get("client_status").cloned().unwrap_or_else(|| json!({})),
        "activities": p.get("activities").cloned().unwrap_or_else(|| json!([])),
    });
    if state.me_id.as_deref() == Some(uid) {
        if let Some(status) = p.get("status").and_then(Value::as_str) {
            state.status = status.to_owned();
        }
        if let Some(acts) = p.get("activities")
            && acts.is_array()
        {
            state.self_activities = compact(acts);
        }
    }
    if !state.presences.contains_key(uid) {
        if state.presences.len() >= MAX_PRESENCES {
            while let Some(oldest) = state.presence_order.pop_front() {
                if state.presences.remove(&oldest).is_some() {
                    break;
                }
            }
        }
        state.presence_order.push_back(uid.to_owned());
    }
    state.presences.insert(uid.to_owned(), compact(&entry));
}

fn recent_messages<'a>(state: &'a mut ClientState, ch: &str) -> &'a mut VecDeque<CachedMessage> {
    if !state.messages.contains_key(ch) {
        if state.message_channel_order.len() >= MAX_CHANNELS_TRACKED
            && let Some(oldest) = state.message_channel_order.pop_front()
        {
            state.messages.remove(&oldest);
        }
        state.message_channel_order.push_back(ch.to_owned());
    }
    state.messages.entry(ch.to_owned()).or_default()
}

fn record_message(state: &mut ClientState, msg: &Value) {
    let (Some(ch), Some(id)) = (
        msg.get("channel_id").and_then(Value::as_str),
        msg.get("id").and_then(Value::as_str),
    ) else {
        return;
    };
    if let Some(author) = msg.get("author") {
        record_user(state, author);
    }
    // A replay may replace a row already present in either cache.
    if crate::plugin_api::extensions::has_message_rules()
        && let Some(old) = state.message(ch, id)
        && (old.author_id.as_deref() != msg["author"]["id"].as_str()
            || serde_json::from_str::<Value>(&old.json)
                .ok()
                .is_none_or(|old| old["content"] != msg["content"]))
        && let Ok(id) = id.parse()
    {
        crate::plugin_api::extensions::forget_message_rules(Some(id));
    }
    state
        .history
        .retain(|(channel, message)| channel != ch || message.id != id);
    let list = recent_messages(state, ch);
    if let Some(existing) = list.iter_mut().find(|m| m.id == id) {
        existing.set(msg);
    } else {
        if list.len() >= MAX_MESSAGES_PER_CHANNEL {
            list.pop_front();
        }
        list.push_back(CachedMessage::new(id, msg));
    }
    if crate::plugin_api::message_accessories::invalidate(ch, id) {
        crate::plugin_api::message_decorations::request_redraw();
    }
}

fn apply_reaction(event: &str, data: &Value, message: &mut Value, own: bool) -> bool {
    if data["optimistic"] == true {
        return false;
    }
    if event == "MESSAGE_REACTION_REMOVE_ALL" {
        if !message["reactions"].as_array().is_some_and(|rows| !rows.is_empty()) {
            return false;
        }
        message["reactions"] = json!([]);
        return true;
    }
    let emoji = &data["emoji"];
    if !emoji["id"].is_string() && !emoji["name"].is_string() {
        return false;
    }
    let add = event == "MESSAGE_REACTION_ADD";
    if add && message["reactions"].is_null() {
        message["reactions"] = json!([]);
    }
    let Some(rows) = message["reactions"].as_array_mut() else {
        return false;
    };
    let index = rows.iter().position(|row| {
        let other = &row["emoji"];
        other["id"] == emoji["id"] && (!emoji["id"].is_null() || other["name"] == emoji["name"])
    });
    if event == "MESSAGE_REACTION_REMOVE_EMOJI" {
        let Some(index) = index else { return false };
        rows.remove(index);
        return true;
    }
    let index = if let Some(index) = index {
        index
    } else if add {
        rows.push(json!({ "emoji": emoji, "count": 0 }));
        rows.len() - 1
    } else {
        return false;
    };
    let row = &mut rows[index];
    let burst = data["burst"] == true || data["type"] == 1;
    let flag = if burst { "me_burst" } else { "me" };
    if own && row[flag].as_bool() == Some(add) {
        return false;
    }
    let count = row["count"].as_u64().unwrap_or_default();
    let mut special = row["count_details"]["burst"].as_u64().unwrap_or_default();
    let mut normal = row["count_details"]["normal"]
        .as_u64()
        .unwrap_or_else(|| count.saturating_sub(special));
    let selected = if burst { &mut special } else { &mut normal };
    if !add && *selected == 0 {
        return false;
    }
    *selected = if add { selected.saturating_add(1) } else { *selected - 1 };
    let total = normal.saturating_add(special);
    if total == 0 {
        rows.remove(index);
        return true;
    }
    row["count"] = json!(total);
    row["count_details"] = json!({ "normal": normal, "burst": special });
    if own {
        row[flag] = json!(add);
    }
    true
}

fn forget_guild_message_access(state: &ClientState, guild: Option<&str>) {
    crate::plugin_api::extensions::forget_message_access(|channel| {
        guild.is_none()
            || state
                .channels
                .get(channel)
                .is_none_or(|(owner, _)| owner.as_deref() == guild)
    });
}

// Gateway updates may repeat all fields on a rename. Compare the supplied
// access fields to the previous snapshot before replacing it in ingest.
fn unchanged_message_access(state: &ClientState, event: &str, data: &Value) -> bool {
    let Some(id) = data["id"].as_str() else { return false };
    let (snapshot, fields): (_, &[&str]) = match event {
        "GUILD_UPDATE" => (
            state.guilds.get(id),
            &["owner_id", "roles", "channels", "threads", "members", "partial_updates"],
        ),
        "CHANNEL_UPDATE" => (
            state.channels.get(id).map(|(_, raw)| raw),
            &[
                "guild_id",
                "permission_overwrites",
                "parent_id",
                "type",
                "nsfw",
                "recipients",
            ],
        ),
        _ => return false,
    };
    let Some(previous) = snapshot.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) else {
        return false;
    };
    fields.iter().all(|&key| {
        data.get(key)
            .or_else(|| data["properties"].get(key))
            .is_none_or(|value| previous.get(key) == Some(value))
    })
}

// Channel access can be inherited from a category or a thread parent. An
// access change can therefore affect other rows in the same guild. Local
// styles in unrelated guilds and DMs remain valid until their source changes.
fn expire_message_access(event: &str, data: &Value) {
    use crate::plugin_api::extensions::{forget_message_access, forget_message_rules};
    let guild = match event {
        "READY"
        | "GUILD_DELETE"
        | "CHANNEL_DELETE"
        | "THREAD_DELETE"
        | "RELATIONSHIP_ADD"
        | "RELATIONSHIP_UPDATE"
        | "RELATIONSHIP_REMOVE" => return forget_message_rules(None),
        "GUILD_UPDATE" => data["id"].as_str(),
        "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" | "GUILD_ROLE_DELETE" | "THREAD_LIST_SYNC" | "CHANNEL_UPDATE" => {
            data["guild_id"].as_str()
        }
        "THREAD_MEMBER_UPDATE" | "THREAD_MEMBERS_UPDATE" | "THREAD_UPDATE" => {
            return forget_message_access(|channel| data["id"].as_str().is_none_or(|id| id == channel));
        }
        _ => return,
    };
    if !crate::plugin_api::extensions::has_message_rules() {
        return;
    }
    let expired = with_state(|state| {
        if !unchanged_message_access(state, event, data) {
            forget_guild_message_access(state, guild);
        }
    });
    if expired.is_none() {
        forget_message_rules(None);
    }
}

/// Applies an inbound post-hook Gateway event payload to the shared Rust client state.
#[cfg(test)]
pub fn ingest(event: &str, data_json: &str) {
    ingest_gateway(event, data_json, None);
}

pub(super) fn ingest_gateway(event: &str, data_json: &str, original_user: Option<&Value>) {
    use crate::plugin_api::member_list_decorators as rows;

    if !interested(event) {
        return;
    }
    let Ok(data) = serde_json::from_str::<Value>(data_json) else {
        return;
    };
    crate::plugin_api::user_settings::ingest(event, &data);
    crate::plugin_api::frecency::ingest(event, &data);
    if matches!(event, "READY" | "MESSAGE_ACK" | "CHANNEL_DELETE" | "THREAD_DELETE") {
        crate::patches::better_backreading::ingest(event, &data);
    }
    expire_message_access(event, &data);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let mut deleted_sources = None;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let mut edited_source = None;
    if event == "READY"
        && let Some(map) = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
    {
        map.clear();
    }
    let mut membership = None;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let mut self_removed = false;
    let mut member_chunk = None;
    let mut dm_siblings = [None; 2];
    let mut removed_rows = RemovedRows::default();
    with_state_mut(|state| match event {
        "READY" => {
            if let Some(id) = data["user"]["id"].as_str()
                && state.me_id.as_deref() != Some(id)
            {
                switch_account(state);
            }
            let trace = &data["_trace"];
            let entries = trace.as_array().map_or(std::slice::from_ref(trace), Vec::as_slice);
            state.server_trace = entries
                .iter()
                .take(128)
                .filter_map(Value::as_str)
                .flat_map(str::lines)
                .filter(|line| !line.trim().is_empty())
                .take(128)
                .map(|line| line.chars().take(512).collect())
                .collect();
            state.read_states.ready(&data);
            state.users.clear();
            state.mention_profiles.clear();
            state.mention_names.clear();
            state.user_order.clear();
            state.guilds.clear();
            state.member_requests.clear();
            state.guild_settings.clear();
            let settings = &data["user_guild_settings"];
            if let Some(entries) = settings.as_array().or_else(|| settings["entries"].as_array()) {
                for entry in entries {
                    record_guild_settings(state, entry);
                }
            }
            state.guild_owners.clear();
            state.member_avatars.clear();
            #[cfg(any(test, all(windows, target_arch = "x86_64")))]
            {
                state.role_icons = super::role_icons::RoleIcons::default();
            }
            state.channels.clear();
            state.dm_by_recipient.clear();
            state.relationships.clear();
            state.voice_states.clear();
            #[cfg(all(windows, target_arch = "x86_64"))]
            {
                state.own_voice = None;
            }
            state.presences.clear();
            state.presence_order.clear();
            state.messages.clear();
            state.message_channel_order.clear();
            state.premium_type = original_user.unwrap_or(&data["user"])["premium_type"].as_u64();
            state.recent_pages.clear();
            state.history_read = None;
            if let Some(user) = data.get("user") {
                state.me_id = user.get("id").and_then(Value::as_str).map(str::to_owned);
                if let Some(id) = state.me_id.as_deref().and_then(|id| id.parse().ok())
                    && !state.ready_accounts.contains(&id)
                {
                    state.ready_accounts.push(id);
                }
                state.me = Some(compact(user));
                record_user(state, user);
            }
            record_sessions(state, &data["sessions"]);
            if let Some(users) = data.get("users").and_then(Value::as_array) {
                for u in users {
                    record_user(state, u);
                }
            }
            if let Some(rels) = data.get("relationships").and_then(Value::as_array) {
                for r in rels {
                    if let Some(id) = r.get("id").and_then(Value::as_str) {
                        if let Some(u) = r.get("user") {
                            record_user(state, u);
                        }
                        let kind = r.get("type").and_then(Value::as_u64);
                        state.relationships.insert(id.to_owned(), (kind, compact(r)));
                    }
                }
            }
            if let Some(dms) = data.get("private_channels").and_then(Value::as_array) {
                for ch in dms {
                    record_channel(state, ch, None);
                }
            }
            if let Some(guilds) = data.get("guilds").and_then(Value::as_array) {
                for (index, g) in guilds.iter().enumerate() {
                    let me = state
                        .me_id
                        .as_deref()
                        .and_then(|me_id| ready_self_member(&data, index, me_id));
                    for m in data["merged_members"][index].as_array().into_iter().flatten() {
                        record_member_avatar(state, &g["id"], m, None);
                    }
                    record_guild(state, g, me, &mut removed_rows);
                }
            }
        }
        "READY_SUPPLEMENTAL" => {
            for channel in data["lazy_private_channels"].as_array().into_iter().flatten() {
                state.read_states.channel(channel, None);
            }
            for (index, g) in data["guilds"].as_array().into_iter().flatten().enumerate() {
                if let Some(gid) = g["id"].as_str()
                    && let Some(uid) = state.me_id.as_deref()
                    && let Some(member) = ready_self_member(&data, index, uid)
                {
                    fill_self_member(state, gid, member);
                }
                for m in data["merged_members"][index].as_array().into_iter().flatten() {
                    record_member_avatar(state, &g["id"], m, None);
                }
            }
            if let Some(mp) = data.get("merged_presences") {
                if let Some(friends) = mp.get("friends").and_then(Value::as_array) {
                    for p in friends {
                        record_presence(state, p);
                    }
                }
                if let Some(guild_pres) = mp.get("guilds").and_then(Value::as_array) {
                    for list in guild_pres {
                        if let Some(arr) = list.as_array() {
                            for p in arr {
                                record_presence(state, p);
                            }
                        }
                    }
                }
            }
            if let Some(guilds) = data.get("guilds").and_then(Value::as_array) {
                for g in guilds {
                    let gid = g.get("id").and_then(Value::as_str);
                    if let Some(states) = g.get("voice_states").and_then(Value::as_array) {
                        for vs in states {
                            record_voice_state(state, vs, gid);
                        }
                    }
                }
            }
        }
        "GUILD_EMOJIS_UPDATE" | "GUILD_STICKERS_UPDATE" => {
            let field = if event == "GUILD_EMOJIS_UPDATE" {
                "emojis"
            } else {
                "stickers"
            };
            if let Some(gid) = data["guild_id"].as_str()
                && data[field].is_array()
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut guild) = serde_json::from_str::<Value>(raw)
            {
                guild[field] = data[field].clone();
                *raw = compact(&guild);
            }
        }
        "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
            if let (Some(gid), Some(role)) = (data.get("guild_id").and_then(Value::as_str), data.get("role"))
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(roles) = g.get_mut("roles").and_then(Value::as_array_mut)
            {
                let rid = role.get("id").and_then(Value::as_str);
                if let Some(existing) = roles.iter_mut().find(|r| r.get("id").and_then(Value::as_str) == rid) {
                    *existing = role.clone();
                } else {
                    roles.push(role.clone());
                }
                #[cfg(any(test, all(windows, target_arch = "x86_64")))]
                if !state.read_states.guild_removed(gid) {
                    state.role_icons.update(gid, role);
                }
                *raw = compact(&g);
            }
        }
        "GUILD_ROLE_DELETE" => {
            if let (Some(gid), Some(rid)) = (
                data.get("guild_id").and_then(Value::as_str),
                data.get("role_id").and_then(Value::as_str),
            ) && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(roles) = g.get_mut("roles").and_then(Value::as_array_mut)
            {
                roles.retain(|r| r.get("id").and_then(Value::as_str) != Some(rid));
                #[cfg(any(test, all(windows, target_arch = "x86_64")))]
                state.role_icons.remove(gid, rid);
                // A deleted role is no longer an outstanding assignment,
                // even when a member update has not arrived separately.
                for member in g.get_mut("members").and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(assigned) = member.get_mut("roles").and_then(Value::as_array_mut) {
                        assigned.retain(|id| id.as_str() != Some(rid));
                    }
                }
                *raw = compact(&g);
            }
        }
        "GUILD_MEMBER_REMOVE" => {
            membership = membership_target(&data);
            let (Some(_), Some(guild), Some(user)) = (membership, data["guild_id"].as_str(), member_user_id(&data))
            else {
                return;
            };
            if let (Ok(g), Ok(u)) = (guild.parse::<u64>(), user.parse::<u64>())
                && let Some(set) = state.member_avatars.get_mut(&g)
            {
                set.remove(&u);
            }
            if state.me_id.as_deref() == Some(user) {
                #[cfg(all(windows, target_arch = "x86_64"))]
                {
                    self_removed = true;
                }
                state.member_requests.remove(guild);
                forget_guild_message_access(state, Some(guild));
            }
            if let Some(raw) = state.guilds.get_mut(guild)
                && let Ok(mut summary) = serde_json::from_str::<Value>(raw)
                && let Some(members) = summary["members"].as_array_mut()
            {
                let count = members.len();
                members.retain(|member| member_user_id(member) != Some(user));
                if count != members.len() {
                    *raw = compact(&summary);
                }
            }
        }
        "GUILD_MEMBERS_CHUNK" | "GUILD_MEMBER_ADD" => {
            for m in data["members"].as_array().into_iter().flatten() {
                record_member_avatar(state, &data["guild_id"], m, None);
            }
            if event == "GUILD_MEMBER_ADD" {
                record_member_avatar(state, &data["guild_id"], &data, None);
            }
            let added;
            let members = if event == "GUILD_MEMBER_ADD" {
                membership = membership_target(&data);
                if membership.is_none() {
                    return;
                }
                let mut member = data.clone();
                if let Some(fields) = member.as_object_mut() {
                    fields.remove("guild_id");
                }
                added = [member];
                Some(added.as_slice())
            } else {
                let incoming = data["members"].as_array().map(Vec::as_slice);
                if let Some(members) = incoming
                    && !members.is_empty()
                    && let Some(guild) = data["guild_id"].as_str().and_then(member_key)
                {
                    member_chunk = Some((account_generation(), guild, members));
                }
                incoming
            };
            if let Some(members) = members {
                let own = state.me_id.as_deref().and_then(|me| {
                    members
                        .iter()
                        .find(|m| member_user_id(m) == Some(me) && m.get("roles").is_some())
                });
                if own.is_some() {
                    forget_guild_message_access(state, data["guild_id"].as_str());
                }
                for m in members {
                    if let Some(u) = m.get("user")
                        && (event != "GUILD_MEMBER_ADD" || u["username"].is_string())
                    {
                        record_user(state, u);
                    }
                }
                if let Some(gid) = data.get("guild_id").and_then(Value::as_str)
                    && let Some(raw) = state.guilds.get_mut(gid)
                    && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                    && let Some(existing) = g.get_mut("members").and_then(Value::as_array_mut)
                {
                    if let Some(me) = own {
                        put_self_member(existing, me.clone());
                    }
                    cache_members(existing, members);
                    *raw = compact(&g);
                }
            }
        }
        "GUILD_MEMBER_UPDATE" => {
            record_member_avatar(state, &data["guild_id"], &data, None);
            let uid = data.get("user").and_then(|u| u.get("id")).and_then(Value::as_str);
            if uid.is_some() && uid == state.me_id.as_deref() && data.get("roles").is_some() {
                forget_guild_message_access(state, data["guild_id"].as_str());
            }
            if uid.is_some()
                && uid == state.me_id.as_deref()
                && let Some(gid) = data.get("guild_id").and_then(Value::as_str)
                && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(members) = g.get_mut("members").and_then(Value::as_array_mut)
            {
                let mut me = data.clone();
                if let Some(fields) = me.as_object_mut() {
                    fields.remove("guild_id");
                }
                put_self_member(members, me);
                *raw = compact(&g);
            }
        }
        "USER_UPDATE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                if state.me_id.as_deref() != Some(id) {
                    switch_account(state);
                }
                state.me_id = Some(id.to_owned());
            }
            if let Some(tier) = original_user.unwrap_or(&data).get("premium_type") {
                state.premium_type = tier.as_u64();
            }
            state.me = Some(compact(&data));
            record_user(state, &data);
        }
        "SESSIONS_REPLACE" => record_sessions(state, &data),
        "USER_GUILD_SETTINGS_UPDATE" => record_guild_settings(state, &data),
        "GUILD_CREATE" | "GUILD_UPDATE" => {
            if event == "GUILD_CREATE" {
                state.read_states.restore_guild(&data);
            }
            record_guild(state, &data, None, &mut removed_rows);
        }
        "GUILD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.read_states.remove_guild(id);
                state.guilds.remove(id);
                state.member_requests.remove(id);
                #[cfg(any(test, all(windows, target_arch = "x86_64")))]
                state.role_icons.remove_guild(id);
                if data["unavailable"] != true {
                    state.guild_settings.remove(id);
                }
                if let Ok(id) = id.parse() {
                    state.guild_owners.remove(&id);
                    state.member_avatars.remove(&id);
                }
                let removed_channels: Vec<String> = state
                    .channels
                    .iter()
                    .filter(|(_, (gid, _))| gid.as_deref() == Some(id))
                    .map(|(cid, _)| cid.clone())
                    .collect();
                for cid in &removed_channels {
                    state.channels.remove(cid);
                    state.remove_channel_messages(cid);
                }
                state.voice_states.retain(|_, (cid, raw)| {
                    if removed_channels.iter().any(|c| c == cid) {
                        return false;
                    }
                    serde_json::from_str::<Value>(raw)
                        .ok()
                        .and_then(|v| v.get("guild_id").and_then(Value::as_str).map(|g| g != id))
                        .unwrap_or(true)
                });
                removed_rows = RemovedRows {
                    account: account_generation(),
                    guild: id.parse().ok(),
                    channels: removed_channels,
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    unavailable: data["unavailable"] == true,
                };
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
            if matches!(event, "CHANNEL_CREATE" | "THREAD_CREATE") {
                state.read_states.restore_channel(&data);
            }
            dm_siblings = record_channel_data(state, &data, None, matches!(event, "CHANNEL_UPDATE" | "THREAD_UPDATE"));
            if event == "THREAD_CREATE" {
                let own = state.me_id.is_some() && state.me_id.as_deref() == data["owner_id"].as_str();
                state.read_states.thread_created(&data, own);
            }
            if let (Some(cid), Some(gid)) = (
                data.get("id").and_then(Value::as_str),
                data.get("guild_id").and_then(Value::as_str),
            ) && let Some(raw) = state.guilds.get_mut(gid)
                && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                && let Some(cids) = g.get_mut("channel_ids").and_then(Value::as_array_mut)
                && !cids.iter().any(|v| v.as_str() == Some(cid))
            {
                cids.push(Value::String(cid.to_owned()));
                *raw = compact(&g);
            }
        }
        "CHANNEL_DELETE" | "THREAD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                removed_rows.account = account_generation();
                removed_rows.channels.push(id.to_owned());
                state.read_states.remove(id);
                let removed = state.channels.remove(id);
                if let Some((None, raw)) = &removed
                    && let Ok(channel) = id.parse::<u64>()
                    && let Ok(entry) = serde_json::from_str(raw)
                {
                    let previous = dm_recipient(&entry, state.me_id.as_deref());
                    dm_siblings = state.index_dm(channel, previous, None);
                }
                let cached_gid = removed.and_then(|(gid, _)| gid);
                state.remove_channel_messages(id);
                let gid = data
                    .get("guild_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or(cached_gid);
                if let Some(gid) = gid
                    && let Some(raw) = state.guilds.get_mut(&gid)
                    && let Ok(mut g) = serde_json::from_str::<Value>(raw)
                    && let Some(cids) = g.get_mut("channel_ids").and_then(Value::as_array_mut)
                {
                    let before = cids.len();
                    cids.retain(|v| v.as_str() != Some(id));
                    if cids.len() != before {
                        *raw = compact(&g);
                    }
                }
            }
        }
        "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                if let Some(u) = data.get("user") {
                    record_user(state, u);
                }
                let kind = data.get("type").and_then(Value::as_u64);
                state.relationships.insert(id.to_owned(), (kind, compact(&data)));
            }
        }
        "RELATIONSHIP_REMOVE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.relationships.remove(id);
            }
        }
        "VOICE_STATE_UPDATE" => record_voice_state(state, &data, None),
        "STREAM_CREATE" | "STREAM_UPDATE" => {
            if let Some(key) = data["stream_key"]
                .as_str()
                .filter(|key| super::streams::parse(key).is_some())
            {
                state.streams.entry(key.to_owned()).or_default().merge(&data);
            }
        }
        "STREAM_DELETE" => {
            if let Some(key) = data["stream_key"].as_str() {
                state.streams.remove(key);
            }
        }
        "PRESENCE_UPDATE" => record_presence(state, &data),
        "GUILD_MEMBER_LIST_UPDATE" => {
            for op in data["ops"].as_array().into_iter().flatten() {
                for item in op["items"].as_array().into_iter().flatten().chain(op.get("item")) {
                    let member = &item["member"];
                    record_member_avatar(state, &data["guild_id"], member, None);
                    if member["user"]["bot"].as_bool() == Some(true) {
                        record_user(state, &member["user"]);
                    }
                    record_presence(state, &member["presence"]);
                }
            }
        }
        "THREAD_LIST_SYNC" => record_thread_sync(state, &data),
        "THREAD_MEMBER_UPDATE" => state
            .read_states
            .thread_update(&data["id"], &data, state.me_id.as_deref()),
        "CHANNEL_UNREAD_UPDATE" | "PASSIVE_UPDATE_V1" | "PASSIVE_UPDATE_V2" => {
            if let Some(guild) = data["guild_id"].as_str() {
                let field = match event {
                    "CHANNEL_UNREAD_UPDATE" => "channel_unread_updates",
                    "PASSIVE_UPDATE_V1" => "channels",
                    _ => "updated_channels",
                };
                state.read_states.channel_updates(guild, &data[field]);
            }
        }
        "THREAD_MEMBERS_UPDATE" => {
            if let Some(me) = state.me_id.as_deref() {
                if data["removed_member_ids"]
                    .as_array()
                    .is_some_and(|members| members.iter().any(|id| id.as_str() == Some(me)))
                {
                    state.read_states.joined_thread(&data["id"], false);
                }
                if let Some(member) = data["added_members"]
                    .as_array()
                    .and_then(|members| members.iter().find(|member| member["user_id"].as_str() == Some(me)))
                {
                    state.read_states.thread_update(&data["id"], member, Some(me));
                }
            }
        }
        "MESSAGE_CREATE" => {
            record_member_avatar(state, &data["guild_id"], &data["member"], data["author"]["id"].as_str());
            let own = state.me_id.is_some() && state.me_id.as_deref() == data["author"]["id"].as_str();
            state
                .read_states
                .message(&data, own && data["type"].as_u64() != Some(46));
            record_message(state, &data);
        }
        "MESSAGE_REACTION_ADD"
        | "MESSAGE_REACTION_REMOVE"
        | "MESSAGE_REACTION_REMOVE_ALL"
        | "MESSAGE_REACTION_REMOVE_EMOJI" => {
            let (Some(ch), Some(id)) = (data["channel_id"].as_str(), data["message_id"].as_str()) else {
                return;
            };
            let own = state.me_id.as_deref().is_some_and(|me| data["user_id"] == me);
            if let Some(cached) = state.message_mut(ch, id)
                && let Ok(mut message) = serde_json::from_str::<Value>(&cached.json)
                && apply_reaction(event, &data, &mut message, own)
            {
                cached.set(&message);
                if crate::plugin_api::message_accessories::invalidate(ch, id) {
                    crate::plugin_api::message_decorations::request_redraw();
                }
            }
        }
        "MESSAGE_ACK" => state.read_states.ack(&data),
        "MESSAGE_UPDATE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                #[cfg(all(windows, target_arch = "x86_64"))]
                {
                    edited_source = Some((account_generation(), ch, id));
                }
                state.update_history_read(ch, id, data.as_object());
                let cached = state.message_mut(ch, id);
                if let Some(existing) = cached {
                    if let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
                        && let (Some(dst), Some(src)) = (parsed.as_object_mut(), data.as_object())
                    {
                        dst.extend(src.iter().map(|(key, value)| (key.clone(), value.clone())));
                        existing.set(&parsed);
                    }
                    clear_historical_message_fields(id, data.as_object());
                } else if let Some(fields) = data.as_object() {
                    reconcile_historical_message_fields(id, fields);
                }
                crate::api::gateway::supersede_message_patch(ch, id, data.as_object());
                let cleared = clear_rendered_message_fields(id, &data);
                if crate::plugin_api::message_accessories::invalidate(ch, id) || cleared {
                    crate::plugin_api::message_decorations::request_redraw();
                }
            }
        }
        "MESSAGE_DELETE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                #[cfg(all(windows, target_arch = "x86_64"))]
                {
                    deleted_sources = Some((account_generation(), ch, std::slice::from_ref(&data["id"])));
                }
                crate::api::gateway::supersede_message_patch(ch, id, None);
                clear_historical_message_fields(id, None);
                state.update_history_read(ch, id, None);
                state
                    .history
                    .retain(|(channel, message)| channel != ch || message.id != id);
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|m| m.id != id);
                }
            }
        }
        "MESSAGE_DELETE_BULK" => {
            if let (Some(ch), Some(ids)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("ids").and_then(Value::as_array),
            ) {
                #[cfg(all(windows, target_arch = "x86_64"))]
                {
                    deleted_sources = Some((account_generation(), ch, ids.as_slice()));
                }
                for id in ids.iter().filter_map(Value::as_str) {
                    crate::api::gateway::supersede_message_patch(ch, id, None);
                    clear_historical_message_fields(id, None);
                    state.update_history_read(ch, id, None);
                }
                let was_deleted = |message: &CachedMessage| ids.iter().any(|id| id.as_str() == Some(&message.id));
                state
                    .history
                    .retain(|(channel, message)| channel != ch || !was_deleted(message));
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|message| !was_deleted(message));
                }
            }
        }
        _ => {}
    });
    // Deleted and edited rows can miss MouseExit. Queue any paired leave only
    // after releasing STATE, including when the pointer has not moved.
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some((account, channel, id)) = edited_source {
        crate::components::gpui::surface_hooks::retire_edited_previews(account, channel, id, &data);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some((account, channel, ids)) = deleted_sources {
        crate::components::gpui::surface_hooks::retire_deleted_previews(account, channel, ids);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let guild = match event {
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" | "GUILD_ROLE_DELETE" => data["guild_id"].as_str(),
            "GUILD_CREATE" | "GUILD_UPDATE"
                if data["roles"].is_array() || data["partial_updates"]["roles"].is_array() =>
            {
                data["id"].as_str()
            }
            _ => None,
        };
        if let Some(guild) = guild.and_then(super::role_icons::id) {
            crate::plugin_api::message_decorations::refresh_role_mention_icons(guild);
        }
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::plugin_api::member_list_decorators::unread_bar::ingest(event, &data);
    // A cached shell may be replaced by the gateway after its rows rendered.
    #[cfg(all(windows, target_arch = "x86_64"))]
    if matches!(
        event,
        "READY"
            | "GUILD_CREATE"
            | "GUILD_UPDATE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "THREAD_CREATE"
            | "THREAD_UPDATE"
            | "THREAD_LIST_SYNC"
    ) {
        crate::patches::better_folders::selection::metadata_updated();
    }
    // Providers read the updated store on the worker. Never ask while holding STATE.
    if let Some((account, guild, user)) = membership {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self_removed {
            crate::patches::better_folders::selection::retire(account, Some(guild), &[], false);
        }
        rows::members_changed(account, guild, std::iter::once(user), event == "GUILD_MEMBER_REMOVE");
    }
    if let Some((account, guild, members)) = member_chunk {
        rows::members_changed(account, guild, members.iter().filter_map(member_event_user), false);
    }
    removed_rows.retire();
    for sibling in dm_siblings.into_iter().flatten() {
        rows::refresh_dm(sibling);
    }
    match event {
        "READY" => rows::channels_ready(),
        "GUILD_CREATE" | "GUILD_UPDATE" => {
            if let Some(guild) = data["id"].as_str().and_then(member_key) {
                rows::guild_updated(guild, includes_member_data(&data));
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
            let Some(channel) = data["id"].as_str().and_then(|id| id.parse().ok()) else {
                return;
            };
            // Partial renames can omit guild_id. Use the merged channel.
            if matches!(event, "CHANNEL_CREATE" | "CHANNEL_UPDATE")
                && data["guild_id"].is_null()
                && channel_guild_id(channel).is_none()
            {
                rows::refresh_dm(channel);
            } else {
                rows::refresh_channels(Some(channel));
            }
        }
        "THREAD_LIST_SYNC" if data["guild_id"].is_string() => {
            if let Some(threads) = data["threads"].as_array() {
                rows::threads_updated(synced_threads(threads).filter_map(|(id, _)| id.parse().ok()));
            }
        }
        _ => {}
    }
}

// Hydrate a partial READY once for all visible rows. Explicit read-all
// snapshots still refresh on each request. Never hold STATE across SQLite.
fn read_state_cache(force: bool) {
    let Some((user, generation)) = with_state(|s| {
        if !force && !s.read_states.partial {
            return None;
        }
        Some((s.me_id.as_deref()?.parse().ok()?, account_generation()))
    })
    .flatten() else {
        return;
    };
    let rows = ReadStates::cached(user).unwrap_or_default();
    with_state_mut(|s| {
        if generation == account_generation() && s.me_id.as_deref() == Some(&user.to_string()) {
            s.read_states.merge_cache(rows);
        }
    });
}

/// Fast zero-re-serialization JSON query interface called from QuickJS (`equicord.stores.*`).
pub fn query_json(op: &str, arg1: &str, arg2: &str) -> String {
    match op {
        "me" => with_state(|s| s.me.as_deref().unwrap_or("null").to_owned()).unwrap_or_else(|| "null".to_owned()),
        "premiumType" => json!(with_state(|s| s.premium_type).flatten()).to_string(),
        "sessionPlatforms" => with_state(|s| s.session_platforms.as_deref().unwrap_or("null").to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "status" => with_state(|s| {
            let status_json = serde_json::to_string(&s.status).unwrap_or_else(|_| "\"online\"".to_owned());
            format!(r#"{{"status":{status_json},"activities":{}}}"#, s.self_activities)
        })
        .unwrap_or_else(|| r#"{"status":"online","activities":[]}"#.to_owned()),
        "user" => {
            if let Some(Some(user)) = with_state(|s| s.users.get(arg1).map(|u| u.to_string())) {
                return user;
            }
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(user) = arg1.parse().ok().and_then(crate::api::users::get) {
                return user.to_string();
            }
            "null".to_owned()
        }
        "guild" => with_state(|s| s.guilds.get(arg1).map_or("null", |v| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "guildSettings" => with_state(|s| join_json_array(s.guild_settings.values().filter_map(|v| v.raw.as_deref())))
            .unwrap_or_else(|| "[]".to_owned()),
        "guildNotificationSettings" => with_state(|s| {
            if s.read_states.guild_removed(arg1) {
                return None;
            }
            s.guilds.get(arg1)?;
            s.guild_settings.get(arg1)?.notifications()
        })
        .flatten()
        .unwrap_or_else(|| "null".to_owned()),
        "isChannelMuted" => with_state(|s| {
            if s.read_states.guild_removed(arg1) || s.channels.get(arg2)?.0.as_deref() != Some(arg1) {
                return None;
            }
            s.guilds.get(arg1)?;
            let channel = arg2.parse().ok()?;
            let parent = s.read_states.channel_parent(arg1.parse().ok()?, channel)?;
            s.guild_settings.get(arg1)?.channel_muted(channel, parent)
        })
        .flatten()
        .map_or_else(|| "null".to_owned(), |muted| muted.to_string()),
        "guilds" => {
            with_state(|s| join_json_array(s.guilds.values().map(|v| v.as_ref()))).unwrap_or_else(|| "[]".to_owned())
        }
        "dmChannelId" => arg1
            .parse()
            .ok()
            .and_then(dm_channel_id)
            .map_or_else(|| "null".to_owned(), |id| format!("\"{id}\"")),
        "channel" => with_state(|s| {
            s.channels
                .get(arg1)
                .map(|(_, raw)| s.read_states.channel_json(arg1, raw).into_owned())
        })
        .flatten()
        .unwrap_or_else(|| "null".to_owned()),
        "threadMember" => with_state(|s| arg1.parse().ok().and_then(|id| s.read_states.thread_member(id)))
            .flatten()
            .map_or_else(|| "null".to_owned(), |joined| joined.to_string()),
        "channelReadState" => {
            let Ok(channel) = arg1.parse::<u64>() else {
                return "null".to_owned();
            };
            read_state_cache(false);
            with_state(|s| {
                let snapshot = s.read_states.snapshot(channel)?;
                #[cfg(all(windows, target_arch = "x86_64"))]
                let snapshot = crate::plugin_api::member_list_decorators::unread_bar::include(
                    snapshot,
                    channel,
                    s.read_states.message_bounds(channel),
                );
                Some(snapshot)
            })
            .flatten()
            .map_or_else(|| "null".to_owned(), |row| row.to_string())
        }
        "channels" => with_state(|s| {
            join_json_array(
                s.channels
                    .iter()
                    .filter(|(_, (gid, _))| arg1.is_empty() || gid.as_deref() == Some(arg1))
                    .map(|(id, (_, raw))| s.read_states.channel_json(id, raw)),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "cachedDmSummaries" => {
            let Some(user) = with_state(|s| s.me_id.as_deref()?.parse::<u64>().ok()).flatten() else {
                return "[]".to_owned();
            };
            let Some(cache) = crate::sqlite::Db::cache(user) else {
                return "[]".to_owned();
            };
            let rows = cache.rows::<6>(
                c"SELECT substr(c.k,22), substr(m.k,22),
                json_extract(CAST(m.v AS TEXT),'$.author.id'),
                instr(json_extract(CAST(m.v AS TEXT),'$.content'),'?')>0,
                json_extract(CAST(m.v AS TEXT),'$.author.bot'),
                json_extract(CAST(c.v AS TEXT),'$.type')
                FROM channels c JOIN messages m
                ON m.k=substr(c.k,22)||':'||printf('%020d',json_extract(CAST(c.v AS TEXT),'$.last_message_id'))
                WHERE c.k LIKE '00000000000000000000:%'
                AND json_extract(CAST(c.v AS TEXT),'$.type') IN (1,3)",
            );
            let entries: Vec<_> = rows
                .unwrap_or_default()
                .into_iter()
                .filter(|row| row[2] != 0)
                .map(|[channel, message, author, question, bot, kind]| {
                    json!({
                        "channel_id":channel.to_string(), "id":message.to_string(), "authorId":author.to_string(),
                        "hasQuestion":question != 0, "isBot":bot != 0, "group":kind == 3
                    })
                })
                .collect();
            serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_owned())
        }
        "cachedUnreadMessages" => {
            let Some(user) = current_user_id() else {
                return "{}".to_owned();
            };
            let rows = user
                .parse()
                .ok()
                .and_then(crate::sqlite::Db::cache)
                .and_then(|db| ReadStates::cached_unread_messages(&db))
                .unwrap_or_default();
            let unread = with_state(|s| (s.me_id.as_ref() == Some(&user)).then(|| s.unread_messages(rows)))
                .flatten()
                .unwrap_or_default();
            serde_json::to_string(&unread).unwrap_or_else(|_| "{}".to_owned())
        }
        "unreadChannels" => {
            if arg1.is_empty() {
                read_state_cache(true);
            }
            with_state(|s| s.read_states.unread(arg1)).unwrap_or_else(|| "[]".to_owned())
        }
        "relationship" => with_state(|s| s.relationships.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "relationships" => with_state(|s| {
            let want_type: Option<u64> = if arg1.is_empty() { None } else { arg1.parse().ok() };
            join_json_array(
                s.relationships
                    .values()
                    .filter(|(kind, _)| want_type.is_none_or(|t| *kind == Some(t)))
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "voiceState" => with_state(|s| s.voice_states.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "stream" => with_state(|s| stream_snapshot(s).remove(arg1))
            .flatten()
            .map_or_else(|| "null".to_owned(), |stream| stream.to_string()),
        "streams" => with_state(|s| Value::Array(stream_snapshot(s).into_values().collect()).to_string())
            .unwrap_or_else(|| "[]".to_owned()),
        "voiceStates" => with_state(|s| join_json_array(s.voice_states.values().map(|(_, v)| v.as_ref())))
            .unwrap_or_else(|| "[]".to_owned()),
        "voiceChannelUsers" => with_state(|s| {
            join_json_array(
                s.voice_states
                    .values()
                    .filter(|(cid, _)| cid == arg1)
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "presence" => with_state(|s| s.presences.get(arg1).map_or("null", |v| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "presenceByActivity" if !arg1.is_empty() => with_state(|s| {
            let needle = format!("\"id\":{}", json!(arg1));
            let mut matches = s.presences.values().filter(|raw| {
                raw.contains(&needle)
                    && serde_json::from_str::<Value>(raw).is_ok_and(|presence| {
                        presence["activities"]
                            .as_array()
                            .is_some_and(|activities| activities.iter().any(|activity| activity["id"] == arg1))
                    })
            });
            let first = matches.next()?;
            matches.next().is_none().then(|| first.to_string())
        })
        .flatten()
        .unwrap_or_else(|| "null".to_owned()),
        "messages" => {
            let limit: usize = arg2.parse().ok().unwrap_or(MAX_MESSAGES_PER_CHANNEL);
            let live: Vec<(String, Box<str>)> = with_state(|s| {
                s.messages
                    .get(arg1)
                    .map(|list| list.iter().map(|m| (m.id.clone(), m.json.clone())).collect())
            })
            .flatten()
            .unwrap_or_default();
            let mut merged = Vec::new();
            if live.len() < limit {
                merged.extend(
                    phoenix_messages(arg1, None, limit)
                        .into_iter()
                        .filter(|message| {
                            message
                                .get("id")
                                .and_then(Value::as_str)
                                .is_some_and(|id| live.iter().all(|(seen, _)| seen != id))
                        })
                        .map(|message| compact(&Value::Object(message))),
                );
            }
            merged.extend(live.into_iter().map(|(_, json)| json));
            let skip = merged.len().saturating_sub(limit);
            join_json_array(merged.iter().skip(skip).map(AsRef::as_ref))
        }
        "message" => {
            let mut cached = with_state(|s| s.message(arg1, arg2).map(|m| m.json.clone())).flatten();
            if cached.is_none() {
                cached = phoenix_messages(arg1, Some(arg2), 1)
                    .pop()
                    .map(|message| compact(&Value::Object(message)));
            }
            let Some(fields) = historical_message_fields(arg1, arg2, cached.is_some()) else {
                return cached.map_or_else(|| "null".to_owned(), String::from);
            };
            let mut message = cached
                .and_then(|m| serde_json::from_str::<Map<String, Value>>(&m).ok())
                .unwrap_or_else(|| {
                    Map::from_iter([
                        ("id".to_owned(), Value::from(arg2)),
                        ("channel_id".to_owned(), Value::from(arg1)),
                    ])
                });
            message.extend(Arc::unwrap_or_clone(fields));
            Value::Object(message).to_string()
        }
        // Phoenix keeps the profiles it fetched as their REST responses, keyed by user and guild.
        "profile" => {
            let guild = (!arg2.is_empty()).then_some(arg2);
            phoenix_cache(phoenix_profiles)
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry["key"][0] == arg1 && guild.is_none_or(|guild| entry["key"][1] == guild))
                .max_by_key(|entry| entry["fetched_at_ms"].as_u64())
                .map_or_else(
                    || "null".to_owned(),
                    |mut entry| {
                        let mut profile = entry["value"].take();
                        if crate::api::settings_model::get_or("plugins.NoProfileThemes.enabled", false) {
                            let me = with_state(|s| s.me_id.clone()).flatten();
                            strip_profile_theme(&mut profile, arg1, me.as_deref());
                        }
                        profile.to_string()
                    },
                )
        }
        "profilePronouns" => profile_pronouns(phoenix_cache(phoenix_profiles).unwrap_or_default()).to_string(),
        "profileBanners" => profile_banners(|id| phoenix_profiles(&crate::sqlite::Db::cache(id)?)).to_string(),
        _ => "null".to_owned(),
    }
}

fn strip_profile_theme(profile: &mut Value, user: &str, me: Option<&str>) {
    if me.is_none_or(|id| id == user) {
        return;
    }
    for key in ["user_profile", "guild_member_profile", "user"] {
        if let Some(fields) = profile.get_mut(key).and_then(Value::as_object_mut) {
            fields.remove("theme_colors");
        }
    }
}

fn profile_pronouns(mut profiles: Vec<Value>) -> Value {
    profiles.sort_by_key(|entry| entry["fetched_at_ms"].as_u64());
    let mut names = Map::new();
    for entry in profiles {
        let Some(user) = entry["key"][0].as_str() else { continue };
        for (key, field) in [
            (Some(user.to_owned()), "user_profile"),
            (
                entry["key"][1].as_str().map(|guild| format!("{guild}:{user}")),
                "guild_member_profile",
            ),
        ] {
            let Some(key) = key else { continue };
            let profile = &entry["value"][field];
            if !profile.is_object() {
                continue;
            }
            if let Some(value) = profile["pronouns"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                names.insert(key, Value::from(value));
            } else {
                names.remove(&key);
            }
        }
    }
    Value::Object(names)
}

fn profile_banners(read: impl Fn(u64) -> Option<Vec<Value>>) -> Value {
    let accounts = with_state(|s| s.ready_accounts.clone()).unwrap_or_default();
    let mut banners = Map::new();
    for entry in accounts.into_iter().filter_map(read).flatten() {
        let (Some(user), Some(banner), Some(time)) = (
            entry["key"][0].as_str(),
            entry["value"]["user_profile"]["banner"].as_str(),
            entry["fetched_at_ms"].as_u64(),
        ) else {
            continue;
        };
        if banners
            .get(user)
            .and_then(|b: &Value| b["fetchedAt"].as_u64())
            .is_some_and(|old| old >= time)
        {
            continue;
        }
        banners.insert(user.to_owned(), json!({ "banner": banner, "fetchedAt": time }));
    }
    Value::Object(banners)
}

fn phoenix_profiles(cache: &crate::sqlite::Db) -> Option<Vec<Value>> {
    let row = cache
        .texts(c"SELECT v FROM meta WHERE k='domain.profiles'", &[])?
        .pop()?;
    let mut domain = serde_json::from_str::<Value>(&row).ok()?;
    let Value::Array(profiles) = domain.get_mut("profiles")?.take() else {
        return None;
    };
    Some(profiles)
}

// SQLite reads can finish after a switch, including a switch away and back.
// Keep the state lock out of the database call and discard results from retired sessions.
fn read_account_cache<R>(read: impl FnOnce(u64, u64) -> Option<R>) -> Option<R> {
    let (user, generation) =
        with_state(|s| Some((s.me_id.as_deref()?.parse().ok()?, account_generation()))).flatten()?;
    let value = read(user, generation)?;
    (generation == account_generation()).then_some(value)
}

fn phoenix_cache<R>(read: impl FnOnce(&crate::sqlite::Db) -> Option<R>) -> Option<R> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, u64, crate::sqlite::Db)>> = const { std::cell::RefCell::new(None) };
    }
    read_account_cache(|user, generation| {
        CACHE.with_borrow_mut(|open| {
            if open
                .as_ref()
                .is_none_or(|&(owner, session, _)| (owner, session) != (user, generation))
            {
                *open = crate::sqlite::Db::cache(user).map(|db| (user, generation, db));
            }
            let (_, _, cache) = open.as_ref()?;
            read(cache)
        })
    })
}

// Phoenix keeps the messages it showed in its cache database, with empty and default fields left out.
fn phoenix_messages(channel: &str, message: Option<&str>, limit: usize) -> Vec<Map<String, Value>> {
    let Ok(channel_id) = channel.parse::<u64>() else {
        return Vec::new();
    };
    let rows = phoenix_cache(|cache| match message.map(str::parse::<u64>) {
        Some(Ok(id)) => cache.texts(
            c"SELECT v FROM messages WHERE k=?1",
            &[format!("{channel_id:020}:{id:020}").as_bytes()],
        ),
        Some(Err(_)) => None,
        None => cache.texts(
            c"SELECT v FROM messages WHERE k>?1 AND k<?2 ORDER BY k DESC LIMIT CAST(?3 AS INTEGER)",
            &[
                format!("{channel_id:020}:").as_bytes(),
                format!("{channel_id:020};").as_bytes(),
                limit.min(MAX_PHOENIX_MESSAGES).to_string().as_bytes(),
            ],
        ),
    });
    rows.unwrap_or_default()
        .iter()
        .rev()
        .filter_map(|row| {
            let Ok(Value::Object(mut fields)) = serde_json::from_str(row) else {
                return None;
            };
            if fields.get("channel_id").and_then(Value::as_str) != Some(channel) {
                return None;
            }
            for (key, value) in [
                ("content", json!("")),
                ("embeds", json!([])),
                ("attachments", json!([])),
                ("mentions", json!([])),
                ("mention_roles", json!([])),
                ("components", json!([])),
                ("flags", json!(0)),
                ("type", json!(0)),
                ("mention_everyone", json!(false)),
                ("pinned", json!(false)),
                ("tts", json!(false)),
                ("edited_timestamp", Value::Null),
            ] {
                fields.entry(key).or_insert(value);
            }
            Some(fields)
        })
        .collect()
}

/// Convenience JSON Value query helper (used by tests and Rust callers).
#[allow(dead_code)]
pub fn query(op: &str, arg1: &str, arg2: &str) -> Value {
    serde_json::from_str(&query_json(op, arg1, arg2)).unwrap_or(Value::Null)
}

/// Read cached author details for a rendered row without parsing JSON
/// or starting a history request during layout.
pub(crate) fn with_message_author<R>(
    channel: u64,
    message: &str,
    read: impl FnOnce(&str, Option<&str>, Option<bool>) -> R,
) -> Option<R> {
    let channel = channel.to_string();
    with_state(|s| {
        let row = s.message(&channel, message)?;
        let author = row.author_id.as_deref()?;
        Some(read(
            author,
            row.author_username.as_deref(),
            s.me_id.as_deref().map(|me| me == author),
        ))
    })
    .flatten()
}

/// A single account's cached inputs for validating a queued composer action.
/// Querying an evicted message here must never start a history read on GPUI.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn composer_message(channel: u64, message: u64) -> Option<(String, u64, Value)> {
    if MESSAGE_OVERRIDES
        .read()
        .ok()?
        .as_ref()
        .and_then(|cache| cache.map.get(&message))
        .is_some_and(|row| row.deleted)
    {
        return None;
    }
    let channel = channel.to_string();
    let message = message.to_string();
    let (viewer, channel_data, data) = with_state(|state| {
        visible_channel_owner(state, &channel)?;
        let (_, channel_data) = state.channels.get(&channel)?;
        let row = state.message(&channel, &message)?;
        Some((state.me_id.clone()?, channel_data.clone(), row.json.clone()))
    })??;
    let kind = serde_json::from_str::<Value>(&channel_data).ok()?["type"].as_u64()?;
    let row = serde_json::from_str::<Value>(&data).ok()?;
    (row["id"] == message && row["channel_id"] == channel && row["deleted"] != true).then_some((viewer, kind, row))
}

/// The raw `author.id` text of a cached message, without parsing its JSON.
pub fn message_author(channel_id: &str, message_id: &str) -> Option<String> {
    with_state(|s| {
        s.message(channel_id, message_id)?
            .author_id
            .as_deref()
            .map(str::to_owned)
    })
    .flatten()
}

/// Only expose rendered text that belongs to this account's cached message.
/// A selection can also include a name, timestamp or accessory from the row.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn matches_message_selection(channel: u64, message: u64, text: &str) -> bool {
    (1..=16 * 1024).contains(&text.len()) && original_body_matches(channel, message, |_, body| body.contains(text))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn matches_inline_link(channel: u64, message: u64, destination: u64, target: u64) -> bool {
    if !crate::plugin_api::message_decorations::link_hover::visible(channel)
        || ![channel, message, destination, target]
            .into_iter()
            .all(crate::plugin_api::extensions::is_snowflake)
        || crate::plugin_api::message_decorations::rendered_channel(message) != Some(channel)
    {
        return false;
    }
    let path = format!("/{destination}/{target}");
    original_body_matches(channel, message, |_, body| {
        body.match_indices(&path).any(|(index, _)| {
            let suffix = &body[index + path.len()..];
            let Some((_, guild)) = body[..index].rsplit_once("/channels/") else {
                return false;
            };
            !suffix.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && (guild == "@me" || guild.parse().is_ok_and(crate::plugin_api::extensions::is_snowflake))
        })
    })
}

// A native Forwarded header identifies its enclosing row. Verify that
// source locally without following the reference or exposing its snapshot.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn matches_forward_preview(channel: u64, message: u64) -> bool {
    original_body_matches(channel, message, |row, _| {
        if row["type"] != 0 {
            return false;
        }
        let reference = &row["message_reference"];
        if !reference.is_null() && reference["type"] != 1 {
            return false;
        }
        match &row["message_snapshots"] {
            Value::Null => !reference.is_null(),
            Value::Array(items) if items.is_empty() => !reference.is_null(),
            Value::Array(items) => items
                .iter()
                .all(|item| item["message"].as_object().is_some_and(|data| !data.is_empty())),
            _ => false,
        }
    })
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn visible_row_matches(message: u64, matches: impl FnOnce(&MessageRowOverride) -> bool) -> bool {
    // A selection or hover lookup should never clone the replacement text or edit history.
    let Ok(cache) = MESSAGE_OVERRIDES.read() else {
        return false;
    };
    cache.as_ref().and_then(|c| c.map.get(&message)).is_none_or(|row| {
        !row.hidden && !row.deleted && (!row.keyword_collapsed || row.keyword_expanded) && matches(row)
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn reply_header_visible(message: u64) -> bool {
    // A body-only replacement leaves the native reply header intact.
    visible_row_matches(message, |_| true)
}

/// A reply header belongs to the source row. Never trust a plugin to name
/// its destination, or treat a forwarded snapshot as a reply.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn reply_target(channel: u64, message: u64) -> Option<(u64, u64)> {
    if !reply_header_visible(message) {
        return None;
    }
    let raw = with_visible_message(channel, message, |cached, _| cached.json.clone())?;
    let row: Value = serde_json::from_str(&raw).ok()?;
    let reference = &row["message_reference"];
    if row["deleted"] == true
        || row["type"] != 19
        || !(reference["type"].is_null() || reference["type"] == 0)
        || row.get("referenced_message").is_some_and(Value::is_null)
    {
        return None;
    }
    let target = reference["message_id"].as_str()?.parse().ok()?;
    let destination = match &reference["channel_id"] {
        Value::Null => channel,
        id => id.as_str()?.parse().ok()?,
    };
    (destination == channel && target != message).then_some((destination, target))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn original_body_visible(message: u64) -> bool {
    visible_row_matches(message, |row| row.content.is_none())
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn original_body_matches(channel: u64, message: u64, matches: impl FnOnce(&Value, &str) -> bool) -> bool {
    use crate::plugin_api::content_warning::{Display, display};

    if !original_body_visible(message) {
        return false;
    }
    visible_message_body(channel, message, |row, body| {
        // Only ordinary messages and replies. The selected-text accessor
        // does not report which source spoiler ranges have been revealed.
        matches!(row["type"].as_u64(), Some(0 | 19))
            && !body.contains("||")
            && matches(row, body)
            && !matches!(display(message, || Some(body.to_owned())), Display::Cover { .. })
    })
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn matches_message_body(channel: u64, message: u64, matches: impl FnOnce(&str) -> bool) -> bool {
    visible_message_body(channel, message, |_, body| matches(body))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn visible_message_body(channel: u64, message: u64, matches: impl FnOnce(&Value, &str) -> bool) -> bool {
    with_visible_message(channel, message, |cached, _| cached.json.clone())
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .is_some_and(|row| row["deleted"] != true && row["content"].as_str().is_some_and(|body| matches(&row, body)))
}

/// Recheck a registered preview against the active account, native link
/// destination and live or historical author without starting a history read.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn message_link_target_available(channel: u64, message: u64, guild: Option<u64>) -> bool {
    original_body_visible(message) && with_visible_message(channel, message, |_, owner| guild == owner).unwrap_or(false)
}

/// The guild that owns a visible cached message: `Some(None)` for a DM, and
/// `None` when the message is not cached, hidden or from a blocked author.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn visible_message_owner(channel: u64, message: u64) -> Option<Option<u64>> {
    if !original_body_visible(message) {
        return None;
    }
    with_visible_message(channel, message, |_, owner| owner)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn cold_jump_channel_owner(channel: u64, message: u64) -> Option<Option<u64>> {
    if !original_body_visible(message) || super::gateway::private_preview(message) {
        return None;
    }
    with_state(|state| visible_channel_owner(state, &channel.to_string())).flatten()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn cold_jump_author_matches(channel: u64, message: u64, guild: Option<u64>, author: u64) -> bool {
    if !original_body_visible(message) || super::gateway::private_preview(message) {
        return false;
    }
    let channel = channel.to_string();
    let message = message.to_string();
    let author = author.to_string();
    with_state(|state| {
        visible_channel_owner(state, &channel) == Some(guild)
            && state
                .relationships
                .get(&author)
                .is_none_or(|(kind, _)| *kind != Some(2))
            && state
                .message(&channel, &message)
                .is_none_or(|cached| cached.author_id.as_deref() == Some(author.as_str()))
    })
    .unwrap_or(false)
}

// A known DM has no guild. A channel with no owner metadata is unknown.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn visible_channel_owner(state: &ClientState, channel: &str) -> Option<Option<u64>> {
    state.me_id.as_ref()?;
    let (owner, raw) = state.channels.get(channel)?;
    match owner.as_deref() {
        Some(id) if state.guilds.contains_key(id) => Some(Some(id.parse().ok()?)),
        None if serde_json::from_str::<Value>(raw).is_ok_and(|data| matches!(data["type"].as_u64(), Some(1 | 3))) => {
            Some(None)
        }
        _ => None,
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn with_visible_message<R>(
    channel: u64,
    message: u64,
    read: impl FnOnce(&CachedMessage, Option<u64>) -> R,
) -> Option<R> {
    // A later history insert must not expose a local-only row through
    // selection, body matching or a registered link preview.
    if super::gateway::private_preview(message) {
        return None;
    }
    let channel = channel.to_string();
    let message = message.to_string();
    with_state(|state| {
        let guild = visible_channel_owner(state, &channel)?;
        let cached = state.message(&channel, &message)?;
        let author = cached.author_id.as_deref()?;
        (author.parse().is_ok_and(crate::plugin_api::extensions::is_snowflake)
            && state.relationships.get(author).is_none_or(|(kind, _)| *kind != Some(2)))
        .then(|| read(cached, guild))
    })
    .flatten()
}

pub fn channel_message_bounds(channel: u64) -> Option<(u64, u64)> {
    with_state(|s| s.read_states.message_bounds(channel)).flatten()
}

// Rendering a chat must not wait for a gateway writer or hydrate history.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn mounted_read_context(channel: u64) -> Option<(Option<u64>, (u64, u64))> {
    let guard = STATE.try_read().ok()?;
    let state = guard.as_ref()?;
    let (acked, latest) = state.read_states.message_bounds(channel)?;
    if acked == 0 || latest <= acked {
        return None;
    }
    let guild = visible_channel_owner(state, &channel.to_string())?;
    Some((guild, (acked, latest)))
}

// The numeric channel index rejects delayed hydration after channel or
// guild removal. Read both indexes in one snapshot without blocking layout.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn role_mention_icon(channel: u64, role: u64) -> Option<std::sync::Arc<str>> {
    let guard = STATE.try_read().ok()?;
    let state = guard.as_ref()?;
    state.me_id.as_ref()?;
    state.role_icons.get(state.read_states.channel_owner(channel)??, role)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn try_channel_owner(channel: u64) -> Option<Option<u64>> {
    let guard = STATE.try_read().ok()?;
    let state = guard.as_ref()?;
    state.me_id.as_ref()?;
    state.read_states.channel_owner(channel)
}

/// Fast guild-id lookup for a cached channel snowflake.
pub fn channel_guild_id(channel_id: u64) -> Option<u64> {
    if channel_id == 0 {
        return None;
    }
    let key = channel_id.to_string();
    with_state(|s| {
        s.channels
            .get(&key)
            .and_then(|(gid, _)| gid.as_deref())
            .and_then(|gid| gid.parse::<u64>().ok())
    })
    .flatten()
}

fn has_self_member(guild: &Value, user: &str) -> bool {
    guild["members"].as_array().is_some_and(|members| {
        members
            .iter()
            .any(|m| member_user_id(m) == Some(user) && m["roles"].is_array())
    })
}

fn fill_self_member(state: &mut ClientState, guild: &str, member: Value) -> bool {
    let Some(user) = state.me_id.as_deref() else {
        return false;
    };
    if member_user_id(&member) != Some(user) || !member["roles"].is_array() {
        return false;
    }
    let Some(raw) = state.guilds.get_mut(guild) else {
        return false;
    };
    let Ok(mut summary) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    if has_self_member(&summary, user) {
        return false;
    }
    let Some(members) = summary["members"].as_array_mut() else {
        return false;
    };
    put_self_member(members, member);
    *raw = compact(&summary);
    state.member_requests.remove(guild);
    forget_guild_message_access(state, Some(guild));
    true
}

// Guild metadata can be complete while a cached READY omits our member.
fn guild_hydration(guild: &str) -> (bool, Option<String>) {
    with_state(|state| {
        let raw = state.guilds.get(guild)?;
        let v = serde_json::from_str::<Value>(raw).ok()?;
        let metadata = v["roles"].as_array().is_none_or(Vec::is_empty)
            || v["channel_ids"].as_array().is_none_or(Vec::is_empty)
            || v["owner_id"].as_str().is_none_or(str::is_empty);
        let user = state.me_id.as_deref().filter(|id| {
            v["owner_id"].as_str() != Some(*id)
                && !has_self_member(&v, id)
                && state
                    .member_requests
                    .get(guild)
                    .is_none_or(|at| at.elapsed() >= HYDRATE_TTL)
        });
        Some((metadata, user.map(str::to_owned)))
    })
    .flatten()
    .unwrap_or((true, None))
}

fn hydrate_self_member(generation: u64, guild_id: u64, user: &str) {
    let guild = guild_id.to_string();
    let started = Instant::now();
    let scope = super::RequestScope::account();
    let mut send = false;
    with_state_mut(|state| {
        if generation != account_generation()
            || state.me_id.as_deref() != Some(user)
            || !state.guilds.contains_key(&guild)
            || state
                .member_requests
                .get(&guild)
                .is_some_and(|at| at.elapsed() < HYDRATE_TTL)
        {
            return;
        }
        state.member_requests.insert(guild.clone(), started);
        send = true;
    });
    if !send {
        return;
    }
    let request = json!({ "method": "GET", "path": format!("/guilds/{guild}/members/{user}") });
    crate::api::rest::send_scoped(&request.to_string(), scope, move |result| {
        let Ok(response) = result else { return };
        if response.status != 200 {
            return;
        }
        let Ok(member) = serde_json::from_str::<Value>(&response.text) else {
            return;
        };
        let mut updated = false;
        with_state_mut(|state| {
            if generation == account_generation() && state.member_requests.get(&guild) == Some(&started) {
                updated = fill_self_member(state, &guild, member);
            }
        });
        if updated {
            crate::plugin_api::member_list_decorators::guild_updated(guild_id, true);
            crate::bridge::dispatch_account_event("equicord:guild-hydrated", json!({ "guildId": guild }), generation);
        }
    });
}

/// Passively hydrate a guild's metadata, roles, and channels via Phoenix's native REST client
/// when Gateway READY only delivered a partial/cached guild shell.
pub fn hydrate_guild_async(guild_id: u64) {
    #[cfg(test)]
    {
        let _ = guild_id;
    }
    #[cfg(not(test))]
    {
        let generation = ACCOUNT_GENERATION.load(Ordering::Acquire);
        if !crate::plugin_api::extensions::is_snowflake(guild_id) {
            return;
        }
        let (metadata, user) = guild_hydration(&guild_id.to_string());
        if let Some(user) = user {
            hydrate_self_member(generation, guild_id, &user);
        }
        if !metadata {
            return;
        }
        {
            let mut guard = HYDRATED_GUILDS.lock().unwrap_or_else(|e| e.into_inner());
            let map = guard.get_or_insert_with(HashMap::new);
            let now = Instant::now();
            if map.get(&guild_id).is_some_and(|t| now.duration_since(*t) < HYDRATE_TTL) {
                return;
            }
            if !map.contains_key(&guild_id) && map.len() >= MAX_HYDRATED_GUILDS {
                map.retain(|_, t| now.duration_since(*t) < HYDRATE_TTL);
                if map.len() >= MAX_HYDRATED_GUILDS
                    && let Some(oldest) = map.iter().min_by_key(|&(_, &t)| t).map(|(&k, _)| k)
                {
                    map.remove(&oldest);
                }
            }
            map.insert(guild_id, now);
        }
        let gid_str = guild_id.to_string();
        let req_guild = json!({ "method": "GET", "path": format!("/guilds/{gid_str}") }).to_string();
        crate::api::rest::send(&req_guild, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(guild_val) = serde_json::from_str::<Value>(&resp.text)
            {
                let mut removed = RemovedRows::default();
                hydrate_guild_part(generation, guild_id, includes_member_data(&guild_val), |s| {
                    record_guild(s, &guild_val, None, &mut removed)
                });
                removed.retire();
                if generation == account_generation()
                    && let Some(user) = guild_hydration(&gid_str).1
                {
                    hydrate_self_member(generation, guild_id, &user);
                }
            }
        });
        let gid_str2 = guild_id.to_string();
        let req_ch = json!({ "method": "GET", "path": format!("/guilds/{gid_str2}/channels") }).to_string();
        crate::api::rest::send(&req_ch, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(Value::Array(channels)) = serde_json::from_str::<Value>(&resp.text)
            {
                hydrate_guild_part(generation, guild_id, false, |s| {
                    let mut cids = Vec::with_capacity(channels.len());
                    for ch in &channels {
                        if let Some(cid) = ch.get("id").and_then(Value::as_str)
                            && !cids.iter().any(|v: &Value| v.as_str() == Some(cid))
                        {
                            cids.push(Value::String(cid.to_owned()));
                        }
                        record_channel(s, ch, Some(&gid_str2));
                    }
                    if let Some(raw) = s.guilds.get_mut(&gid_str2) {
                        if let Ok(mut g) = serde_json::from_str::<Value>(raw) {
                            let mut merged = g
                                .get("channel_ids")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            for cid in cids {
                                if cid
                                    .as_str()
                                    .is_some_and(|cid_str| !merged.iter().any(|v| v.as_str() == Some(cid_str)))
                                {
                                    merged.push(cid);
                                }
                            }
                            g["channel_ids"] = Value::Array(merged);
                            *raw = compact(&g);
                        }
                    } else {
                        let shell = json!({
                            "id": gid_str2,
                            "channel_ids": cids,
                        });
                        s.guilds.insert(gid_str2.clone(), compact(&shell));
                    }
                });
            }
        });
    }
}

// Roles and the channel list arrive independently. Notify after releasing the
// state lock so listeners can recheck access as soon as both are available.
#[cfg(not(test))]
fn hydrate_guild_part(generation: u64, guild: u64, members: bool, apply: impl FnOnce(&mut ClientState)) {
    if hydrate(generation, apply) {
        #[cfg(all(windows, target_arch = "x86_64"))]
        crate::plugin_api::message_decorations::refresh_role_mention_icons(guild);
        crate::plugin_api::member_list_decorators::guild_updated(guild, members);
        crate::bridge::dispatch_event("equicord:guild-hydrated", json!({ "guildId": guild.to_string() }));
    }
}

fn hydrate(generation: u64, apply: impl FnOnce(&mut ClientState)) -> bool {
    let mut current = false;
    with_state_mut(|state| {
        current = generation == ACCOUNT_GENERATION.load(Ordering::Acquire);
        if current {
            apply(state);
        }
    });
    #[cfg(all(windows, target_arch = "x86_64"))]
    if current {
        crate::patches::better_folders::selection::metadata_updated();
    }
    current
}

fn begin_message_page(generation: u64, channel: &str, started: Instant) -> bool {
    let mut started_read = false;
    with_state_mut(|state| {
        if generation != account_generation() {
            return;
        }
        let pages = &mut state.recent_pages;
        if pages.get(channel).is_some_and(|page| page.started >= started) {
            return;
        }
        if pages.len() >= MAX_CHANNELS_TRACKED
            && !pages.contains_key(channel)
            && let Some(oldest) = pages
                .iter()
                .min_by_key(|(_, page)| page.started)
                .map(|(id, _)| id.clone())
        {
            pages.remove(&oldest);
        }
        pages.insert(channel.to_owned(), MessagePage::new(started));
        started_read = true;
    });
    started_read
}

fn record_message_page(generation: u64, channel: &str, started: Instant, body: Option<&str>) -> bool {
    let rows = body.and_then(|body| serde_json::from_str::<Vec<Value>>(body).ok());
    let mut accepted = false;
    let mut redraw = false;
    with_state_mut(|state| {
        if generation != account_generation()
            || state
                .recent_pages
                .get(channel)
                .is_none_or(|page| page.started != started)
        {
            return;
        }
        let Some(mut page) = state.recent_pages.remove(channel) else {
            return;
        };
        let Some(rows) = rows.filter(|_| !page.stale) else {
            return;
        };
        accepted = true;
        for mut row in rows.into_iter().take(50) {
            if row["channel_id"] != channel {
                continue;
            }
            let Some(id) = row["id"].as_str().map(str::to_owned) else {
                continue;
            };
            let Ok(number) = id.parse::<u64>() else { continue };
            if state
                .messages
                .get(channel)
                .is_some_and(|rows| rows.iter().any(|m| m.id == id))
                || !row.as_object_mut().is_some_and(|fields| page.merge(&id, fields))
            {
                continue;
            }
            // Keep all live edits and reactions, including those on a row
            // already hydrated for a historical accessory.
            let cached = state
                .history
                .iter()
                .position(|(ch, m)| ch == channel && m.id == id)
                .and_then(|at| state.history.remove(at))
                .map(|(_, m)| m);
            let cached = cached.unwrap_or_else(|| {
                if let Some(author) = row.get("author") {
                    record_user(state, author);
                }
                CachedMessage::new(&id, &row)
            });
            let list = recent_messages(state, channel);
            let at = list.partition_point(|m| m.id.parse::<u64>().is_ok_and(|n| n < number));
            list.insert(at, cached);
            if list.len() > MAX_MESSAGES_PER_CHANNEL {
                list.pop_front();
            }
            redraw |= crate::plugin_api::message_accessories::invalidate(channel, &id);
        }
    });
    #[cfg(all(windows, target_arch = "x86_64"))]
    if accepted {
        crate::patches::better_folders::selection::metadata_updated();
    }
    if redraw {
        crate::plugin_api::message_decorations::request_redraw();
    }
    accepted
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn queue_history_read(channel: u64, message: u64, now: Instant) -> Option<Instant> {
    let channel_id = channel.to_string();
    let mut worker = None;
    with_state_mut(|state| {
        if state.message(&channel_id, &message.to_string()).is_some()
            || state
                .history_read
                .as_ref()
                .is_some_and(|read| read.channel == channel_id && read.message == message)
            || state.history_queue.contains(&(channel, message))
        {
            return;
        }
        if state.history_queue.len() == MAX_HISTORY_REQUESTS {
            state.history_queue.pop_front();
        }
        state.history_queue.push_back((channel, message));
        if state.history_worker.is_none() {
            state.history_worker = Some(now);
            worker = Some(now);
        }
    });
    worker
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
enum HistoryWork {
    Read {
        channel: u64,
        message: u64,
        started: Instant,
    },
    Wait(Duration),
    Done,
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn next_history_read(worker: Instant, visible: [u64; 2], now: Instant) -> HistoryWork {
    let mut work = HistoryWork::Done;
    with_state_mut(|state| {
        if state.history_worker != Some(worker) {
            return;
        }
        while let Some(&(channel, message)) = state.history_queue.front() {
            let channel_id = channel.to_string();
            if !visible.contains(&channel) || state.message(&channel_id, &message.to_string()).is_some() {
                state.history_queue.pop_front();
                continue;
            }
            if let Some(last) = state.history_read_started {
                let remaining = HISTORY_READ_INTERVAL.saturating_sub(now.duration_since(last));
                if !remaining.is_zero() {
                    work = HistoryWork::Wait(remaining);
                    return;
                }
            }
            state.history_queue.pop_front();
            state.history_read_started = Some(now);
            state.history_read = Some(HistoryRead {
                channel: channel_id,
                message,
                page: MessagePage::new(now),
            });
            work = HistoryWork::Read {
                channel,
                message,
                started: now,
            };
            return;
        }
        state.history_worker = None;
    });
    work
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
fn finish_history_read(started: Instant, page: Option<Vec<Value>>) {
    let mut redraw = false;
    with_state_mut(|state| {
        let Some(mut read) = state.history_read.take_if(|read| read.page.started == started) else {
            return;
        };
        let Some(page) = page.filter(|_| !read.page.stale) else {
            return;
        };
        for mut message in page.into_iter().take(50) {
            let Some(fields) = message.as_object_mut() else {
                continue;
            };
            let Some(id) = fields
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| id.parse().is_ok_and(crate::plugin_api::extensions::is_snowflake))
                .map(str::to_owned)
            else {
                continue;
            };
            if fields.get("channel_id").and_then(Value::as_str) != Some(&read.channel)
                || state.message(&read.channel, &id).is_some()
            {
                continue;
            }
            if !read.page.merge(&id, fields) {
                continue;
            }
            if state.history.len() == MAX_HISTORY_MESSAGES {
                state.history.pop_front();
            }
            state
                .history
                .push_back((read.channel.clone(), CachedMessage::new(&id, &message)));
            redraw |= crate::plugin_api::message_accessories::invalidate(&read.channel, &id);
        }
    });
    if redraw {
        crate::plugin_api::message_decorations::request_redraw();
    }
}

#[cfg(all(not(test), any(windows, target_os = "macos", target_os = "linux")))]
fn visible_channels() -> [u64; 2] {
    let main = crate::plugin_api::extensions::live_context().channel_id;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let side = crate::patches::sidebar_chat::active();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let side = 0;
    [main, side]
}

// Both visible timelines share one bounded, rate-limited history queue.
#[cfg(all(not(test), any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn hydrate_accessory_history(channel: u64, message: u64) {
    if !visible_channels().contains(&channel)
        || !crate::plugin_api::extensions::is_snowflake(channel)
        || !crate::plugin_api::extensions::is_snowflake(message)
    {
        return;
    }
    let Some(worker) = queue_history_read(channel, message, Instant::now()) else {
        return;
    };
    // The initial REST lookup can scan the host image. Keep it off the render thread.
    if std::thread::Builder::new()
        .name("equicord-history".to_owned())
        .spawn(move || {
            loop {
                let mut active = visible_channels();
                if !["message_accessory", "message_decoration"]
                    .into_iter()
                    .any(crate::plugin_api::extensions::has_visible_slot)
                    && !crate::plugin_api::message_accessories::needs_popover_history()
                {
                    active = [0, 0];
                }
                match next_history_read(worker, active, Instant::now()) {
                    HistoryWork::Read {
                        channel,
                        message,
                        started,
                    } => {
                        let (sender, receiver) = std::sync::mpsc::channel();
                        crate::api::rest::send_history(channel, message, move |response| {
                            let _ = sender.send(response);
                        });
                        let page = receiver
                            .recv()
                            .ok()
                            .and_then(Result::ok)
                            .filter(|response| (200..300).contains(&response.status))
                            .and_then(|response| serde_json::from_str::<Vec<Value>>(&response.text).ok());
                        finish_history_read(started, page);
                    }
                    HistoryWork::Wait(duration) => std::thread::sleep(duration),
                    HistoryWork::Done => break,
                }
            }
        })
        .is_err()
    {
        with_state_mut(|state| {
            state.history_worker.take_if(|started| *started == worker);
        });
    }
}

/// Passively hydrate an active channel's metadata, parent guild, and recent messages via
/// Phoenix's native REST client when opened from local SQLite cache without gateway history.
pub fn hydrate_channel_async(channel_id: u64) {
    if !crate::plugin_api::extensions::is_snowflake(channel_id) {
        return;
    }
    let key = channel_id.to_string();
    let generation = ACCOUNT_GENERATION.load(Ordering::Acquire);
    let (has_channel, existing_gid, msg_count) = with_state(|s| {
        let ch = s.channels.get(&key);
        let gid = ch.and_then(|(g, _)| g.as_deref()).and_then(|g| g.parse::<u64>().ok());
        let count = s.messages.get(&key).map_or(0, VecDeque::len);
        (ch.is_some(), gid, count)
    })
    .unwrap_or((false, None, 0));

    if let Some(gid) = existing_gid {
        hydrate_guild_async(gid);
    }
    if has_channel && msg_count >= 10 {
        return;
    }
    let started = {
        let mut guard = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        if map
            .get(&channel_id)
            .is_some_and(|t| now.duration_since(*t) < HYDRATE_TTL)
        {
            return;
        }
        if !map.contains_key(&channel_id) && map.len() >= MAX_HYDRATED_CHANNELS {
            map.retain(|_, t| now.duration_since(*t) < HYDRATE_TTL);
            if map.len() >= MAX_HYDRATED_CHANNELS
                && let Some(oldest) = map.iter().min_by_key(|&(_, &t)| t).map(|(&k, _)| k)
            {
                map.remove(&oldest);
            }
        }
        map.insert(channel_id, now);
        now
    };
    if !has_channel {
        let req_ch = json!({ "method": "GET", "path": format!("/channels/{key}") }).to_string();
        crate::api::rest::send(&req_ch, move |res| {
            if let Ok(resp) = res
                && (200..300).contains(&resp.status)
                && let Ok(ch_val) = serde_json::from_str::<Value>(&resp.text)
            {
                let gid = ch_val
                    .get("guild_id")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<u64>().ok());
                let mut siblings = [None; 2];
                if !hydrate(generation, |s| siblings = record_channel_data(s, &ch_val, None, false)) {
                    return;
                }
                for sibling in siblings.into_iter().flatten() {
                    crate::plugin_api::member_list_decorators::refresh_dm(sibling);
                }
                if let Some(gid) = gid {
                    crate::plugin_api::member_list_decorators::refresh_channels(Some(channel_id));
                    if crate::plugin_api::extensions::live_context().channel_id == channel_id {
                        crate::plugin_api::extensions::record_active_guild(gid);
                    }
                    hydrate_guild_async(gid);
                } else {
                    crate::plugin_api::member_list_decorators::refresh_dm(channel_id);
                }
            }
        });
    }
    if msg_count < 10 && begin_message_page(generation, &key, started) {
        let req_msgs =
            json!({ "method": "GET", "path": format!("/channels/{channel_id}/messages?limit=50") }).to_string();
        crate::api::rest::send(&req_msgs, move |res| {
            let reason = match res {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    if !record_message_page(generation, &key, started, Some(&resp.text)) {
                        return;
                    }
                    if crate::plugin_api::extensions::live_context().channel_id == channel_id {
                        crate::bridge::dispatch_event(
                            "equicord:channel-hydrated",
                            json!({ "channelId": channel_id.to_string() }),
                        );
                    }
                    return;
                }
                Ok(resp) => format!("status {}", resp.status),
                Err(err) => err,
            };
            record_message_page(generation, &key, started, None);
            {
                let mut guard = HYDRATED_CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
                if generation != ACCOUNT_GENERATION.load(Ordering::Acquire) {
                    return;
                }
                let Some(map) = guard.as_mut().filter(|map| map.get(&channel_id) == Some(&started)) else {
                    return;
                };
                map.remove(&channel_id);
                if reason == "Discord is not ready yet" {
                    PENDING_HYDRATE.store(channel_id, Ordering::Relaxed);
                    return;
                }
            }
            if HYDRATE_FAILURE_LOGGED.set(()).is_ok() {
                crate::log(&format!("state: loading a channel's messages failed: {reason}"));
            }
        });
    }
}

pub(crate) fn retry_pending_hydrate() {
    let channel = PENDING_HYDRATE.swap(0, Ordering::Relaxed);
    if channel == 0 {
        return;
    }
    // Called from Phoenix's spawn hook, and the first REST call can scan the host image.
    let _ = std::thread::Builder::new()
        .name("equicord-hydrate".to_owned())
        .spawn(move || hydrate_channel_async(channel));
}

/// Returns any live visual override applied via `equicord.messages.updateMessage(...)` for
/// the given message snowflake.
pub fn message_override(message_id: u64) -> Option<MessageRowOverride> {
    if message_id == 0 {
        return None;
    }
    MESSAGE_OVERRIDES
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|c| c.map.get(&message_id).cloned()))
}

/// The replacement body text of a visible row, without cloning the rest of its override.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn message_content_override(message_id: u64) -> Option<String> {
    let guard = MESSAGE_OVERRIDES.read().ok()?;
    let row = guard.as_ref()?.map.get(&message_id)?;
    let replaced = row.embed_title.is_some() || row.embed_description.is_some();
    if row.hidden || row.hide_media || row.media_removed || replaced {
        return None;
    }
    row.content.clone()
}

/// Override just the body when its text color differs from the reply preview.
pub fn reply_body_highlight(message_id: u64) -> Option<bool> {
    let guard = MESSAGE_OVERRIDES.read().ok()?;
    let row = guard.as_ref()?.map.get(&message_id)?;
    let body = row.deleted_text();
    (body != row.deleted_row_text()).then_some(body)
}

fn historical_message_fields(channel_id: &str, message_id: &str, cached: bool) -> Option<Arc<Map<String, Value>>> {
    let message_id = message_id.parse().ok()?;
    let fields = MESSAGE_OVERRIDES
        .read()
        .ok()?
        .as_ref()?
        .map
        .get(&message_id)?
        .historical_fields
        .clone();
    if fields.is_empty() {
        return None;
    }
    let owns_message = cached
        || channel_id
            .parse()
            .is_ok_and(|channel_id| crate::plugin_api::message_decorations::was_rendered(channel_id, message_id));
    owns_message.then_some(fields)
}

fn clear_historical_message_fields(message_id: &str, fields: Option<&Map<String, Value>>) {
    let Ok(id) = message_id.parse::<u64>() else { return };
    if fields.is_none() {
        crate::plugin_api::message_decorations::forget_spoilers(id);
        crate::plugin_api::extensions::forget_message_rules(Some(id));
    }
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return;
    };
    let Some(cache) = guard.as_mut() else { return };
    let Some(entry) = cache
        .map
        .get_mut(&id)
        .filter(|entry| !entry.historical_fields.is_empty())
    else {
        return;
    };
    if let Some(fields) = fields {
        Arc::make_mut(&mut entry.historical_fields).retain(|key, _| !fields.contains_key(key));
    } else {
        entry.historical_fields = Arc::default();
    }
    if entry.is_empty() {
        cache.remove(id);
    }
}

fn reconcile_historical_message_fields(message_id: &str, fields: &Map<String, Value>) {
    let Ok(id) = message_id.parse::<u64>() else { return };
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return;
    };
    let Some(entry) = guard.as_mut().and_then(|cache| cache.map.get_mut(&id)) else {
        return;
    };
    if entry.historical_fields.is_empty() {
        return;
    }
    let retained = Arc::make_mut(&mut entry.historical_fields);
    for (key, value) in fields {
        if let Some(local) = retained.get_mut(key) {
            *local = value.clone();
        }
    }
}

fn clear_rendered_message_fields(message_id: &str, patch: &Value) -> bool {
    let content_changed = patch.get("content").is_some();
    let embeds_changed = patch.get("embeds").is_some();
    let media_changed = embeds_changed || patch.get("attachments").is_some();
    if !content_changed && !media_changed {
        return false;
    }
    let Ok(id) = message_id.parse::<u64>() else {
        return false;
    };
    if content_changed {
        crate::plugin_api::message_decorations::forget_spoilers(id);
        crate::plugin_api::extensions::forget_message_rules(Some(id));
    }
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return false;
    };
    let Some(cache) = guard.as_mut() else { return false };
    let Some(entry) = cache.map.get_mut(&id) else {
        return false;
    };
    let mut changed = content_changed && entry.content.take().is_some();
    if embeds_changed {
        changed |= entry.embed_title.take().is_some();
        changed |= entry.embed_description.take().is_some();
        changed |= entry.embed_url.take().is_some();
    }
    if media_changed {
        changed |= std::mem::take(&mut entry.media_removed);
    }
    if entry.is_empty() {
        cache.remove(id);
    }
    changed
}

/// Toggles the expanded state of a collapsed deleted message (`collapseDeleted`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn toggle_deleted_collapsed(message_id: u64) {
    if message_id == 0 {
        return;
    }
    if let Ok(mut guard) = MESSAGE_OVERRIDES.write()
        && let Some(entry) = guard.as_mut().and_then(|c| c.map.get_mut(&message_id))
    {
        entry.collapsed_expanded = !entry.collapsed_expanded;
    }
}

pub fn reveal_keyword_message(message_id: u64) {
    if let Ok(mut guard) = MESSAGE_OVERRIDES.write()
        && let Some(entry) = guard.as_mut().and_then(|cache| cache.map.get_mut(&message_id))
        && entry.keyword_collapsed
    {
        entry.keyword_expanded = true;
    }
}

fn parse_edit_lines(val: &Value) -> Vec<EditHistoryLine> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut lines = Vec::with_capacity(arr.len().min(16));
    for item in arr.iter().take(16) {
        let suffix = item
            .get("suffix")
            .and_then(Value::as_str)
            .unwrap_or("(edited)")
            .to_owned();
        let mut segments = Vec::new();
        if let Some(segs) = item.get("segments").and_then(Value::as_array) {
            for seg in segs.iter().take(256) {
                let Some(text) = seg.get("text").and_then(Value::as_str) else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                let kind = seg
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unchanged")
                    .to_owned();
                segments.push(DiffSegment {
                    bold: seg["bold"].as_bool().unwrap_or(false),
                    kind,
                    text: text.to_owned(),
                });
            }
        }
        if !segments.is_empty() || (item.get("suffix").is_some_and(Value::is_string) && !suffix.is_empty()) {
            lines.push(EditHistoryLine { segments, suffix });
        }
    }
    lines
}

/// Applies a partial JSON patch onto a cached message in-place (for `@api/MessageUpdater` parity)
/// AND records a live `MessageRowOverride` so `MessageRow::render` immediately reflects hidden
/// messages, hidden media, edited text, deleted styling, colored edit diffs, or injected embeds
/// even for uncached historical rows.
pub fn patch_message(channel_id: &str, message_id: &str, patch: &Value) -> bool {
    let Some(fields) = patch.as_object() else {
        return false;
    };
    if let Some(display) = fields.get("__equicordDisplayContent") {
        let (Some(original), Some(text)) = (display["original"].as_str(), display["text"].as_str()) else {
            return false;
        };
        return with_state(|state| {
            let message = state.message(channel_id, message_id)?;
            let source: Value = serde_json::from_str(&message.json).ok()?;
            if source["content"].as_str() != Some(original) {
                return None;
            }
            let guild = source["guild_id"]
                .as_str()
                .or_else(|| state.channels.get(channel_id)?.0.as_deref());
            let fields = Map::from_iter([("content".to_owned(), Value::String(text.to_owned()))]);
            Some(crate::api::gateway::queue_message_patch(
                channel_id, message_id, guild, &fields, false,
            ))
        })
        .flatten()
        .unwrap_or(false);
    }
    let mut updated = false;
    let mut refresh_after_delivery = false;
    let message_number = message_id.parse::<u64>().ok();
    let rendered = channel_id
        .parse()
        .ok()
        .zip(message_number)
        .is_some_and(|(channel, message)| crate::plugin_api::message_decorations::was_rendered(channel, message));
    with_state_mut(|state| {
        let mut guild_id = state.channels.get(channel_id).and_then(|(guild, _)| guild.clone());
        if let Some(existing) = state.message_mut(channel_id, message_id) {
            if fields.is_empty() {
                updated = true;
            } else if let Ok(mut parsed) = serde_json::from_str::<Value>(&existing.json)
                && let Some(dst) = parsed.as_object_mut()
            {
                if guild_id.is_none() {
                    guild_id = dst.get("guild_id").and_then(Value::as_str).map(str::to_owned);
                }
                dst.extend(
                    fields
                        .iter()
                        .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
                existing.set(&parsed);
                updated = true;
            }
        }
        if fields.is_empty() {
            updated |= rendered;
            return;
        }
        if !updated && !rendered && !fields.keys().any(|key| key.starts_with("__equicord")) {
            return;
        }
        if let Some(mid) = message_number.filter(|id| *id != 0) {
            let cached = updated;
            let native = (cached || rendered)
                && crate::api::gateway::queue_message_patch(
                    channel_id,
                    message_id,
                    guild_id.as_deref(),
                    fields,
                    !cached,
                );
            refresh_after_delivery = native && !cached;
            if native {
                clear_rendered_message_fields(message_id, patch);
            }
            if cached {
                clear_historical_message_fields(message_id, Some(fields));
            }
            let visual = apply_rendered_message_patch(mid, patch, native, rendered && !cached);
            if !native && (visual || cached) && fields.contains_key("content") {
                crate::plugin_api::message_decorations::forget_spoilers(mid);
                crate::plugin_api::extensions::forget_message_rules(Some(mid));
            }
            updated |= native || visual;
        }
    });
    if updated {
        // Factories with a cached message can see the patch immediately. A
        // historical row must wait for the native message to change first.
        if !refresh_after_delivery {
            crate::plugin_api::message_accessories::invalidate(channel_id, message_id);
        }
        crate::plugin_api::message_decorations::request_redraw();
    }
    updated
}

fn apply_rendered_message_patch(mid: u64, patch: &Value, native: bool, historical: bool) -> bool {
    let Ok(mut guard) = MESSAGE_OVERRIDES.write() else {
        return false;
    };
    let cache = guard.get_or_insert_with(OverrideCache::default);
    let is_new = !cache.map.contains_key(&mid);
    if is_new && cache.map.len() >= MAX_MESSAGE_OVERRIDES {
        while let Some(oldest) = cache.order.pop_front() {
            if cache.map.remove(&oldest).is_some() {
                break;
            }
        }
    }
    if is_new {
        cache.order.push_back(mid);
    }
    let entry = cache.map.entry(mid).or_default();
    let mut touched = false;
    if historical && let Some(fields) = patch.as_object() {
        for (key, value) in fields
            .iter()
            .filter(|(key, _)| crate::api::gateway::is_message_patch_field(key))
        {
            Arc::make_mut(&mut entry.historical_fields).insert(key.clone(), value.clone());
            touched = true;
        }
    }
    for (key, flag) in [
        ("__equicordHidden", &mut entry.manually_hidden),
        ("__equicordKeywordHidden", &mut entry.keyword_hidden),
        ("__equicordBlockedHidden", &mut entry.blocked_hidden),
        ("__equicordLocalHidden", &mut entry.local_hidden),
    ] {
        if let Some(hidden) = patch.get(key).and_then(Value::as_bool) {
            *flag = hidden;
            touched = true;
        }
    }
    entry.hidden = entry.manually_hidden || entry.keyword_hidden || entry.blocked_hidden || entry.local_hidden;
    if let Some(collapsed) = patch.get("__equicordKeywordCollapsed").and_then(Value::as_bool) {
        if !collapsed || !entry.keyword_collapsed {
            entry.keyword_expanded = false;
        }
        entry.keyword_collapsed = collapsed;
        touched = true;
    }
    if let Some(labels) = patch.get("__equicordKeywordCollapsedLabels").and_then(Value::as_object) {
        let text = |key| {
            labels
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        entry.keyword_label = text("label");
        entry.keyword_action = text("action");
        touched = true;
    }
    if let Some(labels) = patch.get("__equicordHideMediaLabels").and_then(Value::as_object) {
        let text = |key| {
            labels
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        entry.media_title = text("title");
        entry.media_body = text("body");
        touched = true;
    }
    if patch.get("__equicordClearMessageLogger").and_then(Value::as_bool) == Some(true) {
        entry.deleted = false;
        entry.reply_preview_deleted = None;
        entry.compact_history = false;
        entry.collapsed_label = None;
        entry.collapsed_author = None;
        entry.collapsed_show_label = None;
        entry.collapsed_hide_label = None;
        entry.collapsed_header = None;
        entry.highlight_hidden = false;
        entry.collapsed = false;
        entry.collapsed_expanded = false;
        entry.edit_lines.clear();
        entry.has_history = false;
        entry.diff_disabled = false;
        entry.show_edit_diffs = false;
        touched = true;
    }
    if let Some(ml) = patch.get("__equicordMessageLogger").and_then(Value::as_object) {
        if let Some(v) = ml.get("deleted").and_then(Value::as_bool) {
            entry.deleted = v;
            touched = true;
        }
        if let Some(compact) = ml.get("compact").and_then(Value::as_bool) {
            entry.compact_history = compact;
            touched = true;
        }
        if let Some(label) = ml.get("collapsedLabel") {
            entry.collapsed_label = label.as_str().map(str::to_owned);
            touched = true;
        }
        if let Some(label) = ml.get("collapsedShowLabel") {
            entry.collapsed_show_label = label.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            touched = true;
        }
        if let Some(label) = ml.get("collapsedHideLabel") {
            entry.collapsed_hide_label = label.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            touched = true;
        }
        if let Some(author) = ml.get("collapsedAuthor") {
            entry.collapsed_author = author.as_str().map(str::to_owned);
            touched = true;
        }
        if let Some(header) = ml.get("collapsedHeader") {
            entry.collapsed_header = header.is_object().then(|| header.clone());
            touched = true;
        }
        if let Some(v) = ml.get("replyPreviewDeleted") {
            entry.reply_preview_deleted = v.as_bool();
            touched = true;
        }
        if let Some(v) = ml.get("deleteStyle").and_then(Value::as_str) {
            entry.delete_style = v.to_owned();
            touched = true;
        }
        if let Some(v) = ml.get("highlightHidden").and_then(Value::as_bool) {
            entry.highlight_hidden = v;
            touched = true;
        }
        if let Some(v) = ml.get("collapsed").and_then(Value::as_bool) {
            entry.collapsed = v;
            touched = true;
        }
        if let Some(v) = ml.get("hasHistory").and_then(Value::as_bool) {
            entry.has_history = v;
            touched = true;
        }
        if let Some(v) = ml.get("diffDisabled").and_then(Value::as_bool) {
            entry.diff_disabled = v;
            touched = true;
        }
        if let Some(v) = ml.get("showEditDiffs").and_then(Value::as_bool) {
            entry.show_edit_diffs = v;
            touched = true;
        }
        if let Some(v) = ml.get("editLines") {
            entry.edit_lines = parse_edit_lines(v);
            touched = true;
        }
    }
    if let Some(hide_media) = patch.get("__equicordHideMedia").and_then(Value::as_bool) {
        let native_media = native && (patch.get("attachments").is_some() || patch.get("embeds").is_some());
        entry.hide_media = hide_media && !native_media;
        entry.media_removed = false;
        touched = true;
    } else if !native
        && patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && patch.get("embeds").and_then(Value::as_array).is_some_and(Vec::is_empty)
    {
        entry.media_removed = true;
        touched = true;
    } else if !native
        && patch
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    {
        entry.media_removed = false;
        touched = true;
    }
    if !native && let Some(content) = patch.get("content").and_then(Value::as_str) {
        entry.content = Some(content.to_owned());
        touched = true;
    }
    if !native && let Some(embeds) = patch.get("embeds").and_then(Value::as_array) {
        if let Some(first) = embeds.first() {
            entry.embed_title = first.get("title").and_then(Value::as_str).map(str::to_owned);
            entry.embed_description = first.get("description").and_then(Value::as_str).map(str::to_owned);
            entry.embed_url = first
                .get("url")
                .or_else(|| first.get("image").and_then(|i| i.get("url")))
                .or_else(|| first.get("thumbnail").and_then(|i| i.get("url")))
                .and_then(Value::as_str)
                .map(str::to_owned);
            touched = true;
        } else {
            entry.embed_title = None;
            entry.embed_description = None;
            entry.embed_url = None;
            touched = true;
        }
    }
    if entry.is_empty() {
        cache.remove(mid);
    }
    touched
}

pub fn server_trace() -> Vec<String> {
    with_state(|state| state.server_trace.clone()).unwrap_or_default()
}

pub fn activities(user_id: u64) -> Vec<Value> {
    let id = user_id.to_string();
    let found = with_state(|s| {
        let bot = s
            .users
            .get(&id)
            .and_then(|user| serde_json::from_str::<Value>(user).ok())
            .is_some_and(|user| user["bot"].as_bool() == Some(true));
        s.presences.get(&id).filter(|_| !bot).cloned()
    })
    .flatten()
    .and_then(|presence| serde_json::from_str::<Value>(&presence).ok());
    match found {
        Some(mut presence) => match presence["activities"].take() {
            Value::Array(activities) => activities.into_iter().filter(|a| !a.is_null()).collect(),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

pub fn is_guild_owner(guild_id: u64, user_id: u64) -> bool {
    with_state(|s| s.guild_owners.get(&guild_id) == Some(&user_id)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::settings_model::tests::LOCK;

    #[test]
    fn guild_sticker_snapshots_replace_only_the_named_guild_collection() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        ingest(
            "GUILD_CREATE",
            r#"{"id":"20","stickers":[{"id":"8","name":"before"},{"id":"9"}],"emojis":[{"id":"7"}]}"#,
        );
        ingest("GUILD_CREATE", r#"{"id":"21","stickers":[{"id":"10"}]}"#);
        let guild = |id| serde_json::from_str::<Value>(&query_json("guild", id, "")).unwrap();
        ingest(
            "GUILD_STICKERS_UPDATE",
            r#"{"guild_id":"20","stickers":[{"id":"8","name":"after"}]}"#,
        );
        ingest("GUILD_STICKERS_UPDATE", r#"{"guild_id":"20","stickers":null}"#);
        assert_eq!(guild("20")["stickers"], json!([{"id":"8","name":"after"}]));
        ingest("GUILD_STICKERS_UPDATE", r#"{"guild_id":"20","stickers":[]}"#);
        assert_eq!(guild("20")["stickers"], json!([]));
        assert_eq!(guild("20")["emojis"], json!([{"id":"7"}]));
        assert_eq!(guild("21")["stickers"], json!([{"id":"10"}]));
        reset();
    }

    #[test]
    fn only_a_visible_body_replacement_is_offered_to_the_native_renderer() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let (channel, message) = ("123456789012345670", 123456789012345671u64);
        assert_eq!(message_content_override(message), None);
        let patch = |value: Value| patch_message(channel, &message.to_string(), &value);
        patch(json!({"content": "**edited**", "__equicordLocalHidden": false}));
        assert_eq!(message_content_override(message).as_deref(), Some("**edited**"));
        assert_eq!(message_content_override(message + 1), None);
        assert_eq!(message_content_override(0), None);
        // An embed replacement or hidden media uses the row's own cards instead.
        patch(json!({"embeds": [{"title": "t"}], "__equicordLocalHidden": false}));
        assert_eq!(message_content_override(message), None);
        reset();
    }

    #[test]
    fn collapsed_bar_labels_follow_the_logger_and_clear_with_it() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let (channel, message) = ("123456789012345680", 123456789012345681u64);
        let patch = |value: Value| patch_message(channel, &message.to_string(), &value);
        patch(
            json!({"__equicordMessageLogger": {"deleted": true, "collapsed": true, "collapsedShowLabel": "Anzeigen", "collapsedHideLabel": "Einklappen"}}),
        );
        let row = message_override(message).unwrap();
        assert_eq!(row.collapsed_show_label.as_deref(), Some("Anzeigen"));
        assert_eq!(row.collapsed_hide_label.as_deref(), Some("Einklappen"));
        // A locale change replaces them, and null or empty falls back to English.
        patch(json!({"__equicordMessageLogger": {"collapsedShowLabel": "Afficher", "collapsedHideLabel": ""}}));
        let row = message_override(message).unwrap();
        assert_eq!(row.collapsed_show_label.as_deref(), Some("Afficher"));
        assert_eq!(row.collapsed_hide_label, None);
        patch(json!({"__equicordClearMessageLogger": true}));
        assert!(message_override(message).is_none_or(|row| row.collapsed_show_label.is_none()));
        reset();
    }

    #[test]
    fn a_collapsed_row_keeps_its_author_until_the_logger_state_is_cleared() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let (channel, message) = ("123456789012345670", 123456789012345671u64);
        let patch = |value: Value| patch_message(channel, &message.to_string(), &value);
        patch(
            json!({"__equicordMessageLogger": {"deleted": true, "collapsed": true, "collapsedLabel": "Deleted", "collapsedAuthor": "Alex"}}),
        );
        let row = message_override(message).unwrap();
        assert_eq!(row.collapsed_author.as_deref(), Some("Alex"));
        patch(json!({"__equicordMessageLogger": {"collapsedAuthor": null}}));
        assert_eq!(message_override(message).unwrap().collapsed_author, None);
        patch(json!({"__equicordMessageLogger": {"collapsedAuthor": "Alex"}}));
        patch(json!({"__equicordClearMessageLogger": true}));
        assert!(message_override(message).is_none_or(|row| row.collapsed_author.is_none()));
        reset();
    }

    #[test]
    fn message_styles_survive_unrelated_updates_while_link_permissions_expire() {
        use crate::plugin_api::extensions::{code_block_tokens, inline_text_styles, message_link_tooltip, register};

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345670u64;
        let message = channel + 1;
        let id = message.to_string();
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        ingest(
            "GUILD_CREATE",
            r#"{"id":"20","owner_id":"2","roles":[],"channels":[{"id":"123456789012345670","type":0}]}"#,
        );
        let add = |slot, meta| register("StyleLifetime", slot, &id, "test", meta).unwrap();
        add(
            "inline_text_style",
            json!({"channelId":channel.to_string(),"text":"word","background":"#f336ad"}),
        );
        add(
            "code_block_tokens",
            json!({"channelId":channel.to_string(),"code":"x","tokens":[{"start":0,"end":1,"color":"#24dc99"}]}),
        );
        add(
            "message_link_tooltip",
            json!({"channelId":channel.to_string(),"targetChannelId":(channel+2).to_string(),
                "targetMessageId":(channel+3).to_string(),"tooltip":"preview"}),
        );
        let preview = || message_link_tooltip(channel, message, channel + 2, channel + 3);
        assert_eq!(preview().as_deref(), Some("preview"));
        ingest("GUILD_ROLE_UPDATE", r#"{"guild_id":"21","role":{"id":"7"}}"#);
        assert_eq!(preview(), None);
        ingest("GUILD_UPDATE", r#"{"id":"20","name":"Renamed"}"#);
        ingest(
            "GUILD_UPDATE",
            r#"{"id":"20","name":"Again","properties":{"owner_id":"2"},"roles":[]}"#,
        );
        ingest(
            "CHANNEL_UPDATE",
            r#"{"id":"123456789012345670","guild_id":"20","name":"renamed","type":0,"parent_id":null,
                "permission_overwrites":[],"nsfw":false}"#,
        );
        ingest(
            "THREAD_MEMBERS_UPDATE",
            r#"{"guild_id":"20","id":"8","removed_member_ids":["1"]}"#,
        );
        assert_eq!(inline_text_styles(channel, message).len(), 1);
        assert_eq!(code_block_tokens(channel, message, "x", "").unwrap().len(), 1);
        ingest(
            "GUILD_MEMBER_UPDATE",
            r#"{"guild_id":"20","user":{"id":"1"},"roles":[]}"#,
        );
        assert!(inline_text_styles(channel, message).is_empty());
        assert!(code_block_tokens(channel, message, "x", "").is_none());
        reset();
    }

    #[test]
    fn message_link_tooltips_expire_on_access_changes_at_either_end_only() {
        use crate::plugin_api::extensions::{message_link_tooltip, register};

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        let channel = 123456789012345670u64;
        let message = channel + 1;
        for (guild, room) in [("20", channel), ("21", channel + 2)] {
            ingest(
                "GUILD_CREATE",
                &json!({"id":guild, "channels":[{
                    "id":room.to_string(),"type":5,"parent_id":"8","permission_overwrites":[{"id":"9"}]
                }]})
                .to_string(),
            );
        }
        let add = || {
            register(
                "LinkLifetime",
                "message_link_tooltip",
                &message.to_string(),
                "test",
                json!({"channelId":channel.to_string(),"targetChannelId":(channel+2).to_string(),
                "targetMessageId":(channel+3).to_string(),"tooltip":"preview"}),
            )
            .unwrap()
        };
        let preview = || message_link_tooltip(channel, message, channel + 2, channel + 3);
        add();
        ingest("GUILD_ROLE_UPDATE", r#"{"guild_id":"22","role":{"id":"7"}}"#);
        ingest("GUILD_UPDATE", r#"{"id":"21","name":"Renamed"}"#);
        ingest("CHANNEL_UPDATE", r#"{"id":"123456789012345670","name":"Renamed"}"#);
        assert_eq!(preview().as_deref(), Some("preview"));
        let snapshot = || {
            with_state(|state| {
                let (owner, raw) = &state.channels[&channel.to_string()];
                assert_eq!(owner.as_deref(), Some("20"));
                serde_json::from_str::<Value>(raw).unwrap()
            })
            .unwrap()
        };
        let renamed = snapshot();
        assert_eq!(renamed["type"], 5);
        assert_eq!(renamed["parent_id"], "8");
        assert_eq!(renamed["permission_overwrites"][0]["id"], "9");
        ingest("GUILD_ROLE_UPDATE", r#"{"guild_id":"21","role":{"id":"8"}}"#);
        assert_eq!(preview(), None);
        add();
        ingest("GUILD_ROLE_UPDATE", r#"{"guild_id":"20","role":{"id":"9"}}"#);
        assert_eq!(preview(), None);
        add();
        ingest(
            "CHANNEL_UPDATE",
            r#"{"id":"123456789012345670","guild_id":"20","parent_id":null,"permission_overwrites":[]}"#,
        );
        assert_eq!(preview(), None);
        let cleared = snapshot();
        assert!(cleared["parent_id"].is_null());
        assert_eq!(cleared["permission_overwrites"], json!([]));
        reset();
    }

    #[test]
    fn role_mention_icon_uses_the_rendering_guild_and_follows_live_changes() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let guild = 123456789012345671u64;
        let channel = guild + 1;
        let role = guild + 2;
        let server = guild.to_string();
        let key = role.to_string();
        let first = "0123456789abcdef0123456789abcdef";
        let next = "fedcba9876543210fedcba9876543210";
        let lookup = || role_mention_icon(channel, role);
        let send = |event, value: Value| ingest(event, &value.to_string());
        let snapshot = json!({
            "id":server, "channels":[{"id":channel.to_string(),"type":0}],
            "roles":[{"id":key,"icon":first}]
        });
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        send("GUILD_CREATE", snapshot.clone());
        let original = lookup().unwrap();
        assert!(original.contains(first));
        send(
            "GUILD_UPDATE",
            json!({"id":server,"data_mode":"partial","name":"renamed"}),
        );
        assert!(std::sync::Arc::ptr_eq(&lookup().unwrap(), &original));
        send("CHANNEL_CREATE", json!({"id":(channel + 2).to_string(),"type":1}));
        send(
            "CHANNEL_CREATE",
            json!({"id":(channel + 3).to_string(),"type":0,"guild_id":(guild + 5).to_string()}),
        );
        assert!(role_mention_icon(channel + 2, role).is_none());
        assert!(role_mention_icon(channel + 3, role).is_none());
        send(
            "GUILD_ROLE_UPDATE",
            json!({"guild_id":server,"role":{"id":key,"icon":next}}),
        );
        assert!(lookup().unwrap().contains(next));
        send("GUILD_ROLE_DELETE", json!({"guild_id":server,"role_id":key}));
        assert!(lookup().is_none());
        send(
            "GUILD_ROLE_CREATE",
            json!({"guild_id":server,"role":{"id":key,"icon":first}}),
        );
        assert!(lookup().is_some());
        send("GUILD_UPDATE", json!({"id":server,"roles":[]}));
        assert!(lookup().is_none());
        send("GUILD_CREATE", snapshot.clone());
        send("CHANNEL_DELETE", json!({"id":channel.to_string(),"guild_id":server}));
        send("GUILD_UPDATE", snapshot.clone());
        assert!(lookup().is_none());
        send("GUILD_CREATE", snapshot.clone());
        assert!(lookup().is_some());
        send("GUILD_DELETE", json!({"id":server}));
        send("GUILD_UPDATE", snapshot.clone());
        send(
            "CHANNEL_CREATE",
            json!({"id":channel.to_string(),"type":0,"guild_id":server}),
        );
        assert!(lookup().is_none());
        send("GUILD_CREATE", snapshot);
        assert!(lookup().is_some());
        ingest("READY", r#"{"user":{"id":"2"}}"#);
        send(
            "CHANNEL_CREATE",
            json!({"id":channel.to_string(),"type":0,"guild_id":server}),
        );
        assert!(lookup().is_none());
        reset();
    }

    #[test]
    fn forward_preview_hover_accepts_only_visible_forwards_and_consistent_snapshots() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678u64;
        let message = 223456789012345678u64;
        let visible = || matches_forward_preview(channel, message);
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        ingest("CHANNEL_CREATE", r#"{"id":"123456789012345678","type":1}"#);
        let snapshot = json!([{"message":{"content":"original"}}]);
        let mut row = json!({
            "id": message.to_string(), "channel_id": channel.to_string(), "type": 0,
            "content": "", "author": {"id":"323456789012345678"}, "message_snapshots": snapshot
        });
        assert!(!visible());
        with_state_mut(|s| {
            s.history
                .push_back((channel.to_string(), CachedMessage::new(&message.to_string(), &row)));
        });
        assert!(visible());
        assert!(!matches_forward_preview(channel + 1, message));
        row["message_reference"] = json!({"type":1, "message_id":"423456789012345678"});
        row["message_snapshots"] = json!([]);
        ingest("MESSAGE_CREATE", &row.to_string());
        assert!(visible());
        row["message_snapshots"] = snapshot;
        for reference in [
            json!({"type":0}),
            json!({"type":"1"}),
            json!({"message_id":"423456789012345678"}),
            json!(true),
        ] {
            row["message_reference"] = reference;
            ingest("MESSAGE_UPDATE", &row.to_string());
            assert!(!visible());
        }
        row["message_reference"] = Value::Null;
        for malformed in [
            Value::Null,
            json!([]),
            json!({}),
            json!([null]),
            json!([{"message":false}]),
            json!([{"message":{}}]),
            json!([{"message":{"content":"valid"}}, {}]),
        ] {
            row["message_snapshots"] = malformed;
            ingest("MESSAGE_UPDATE", &row.to_string());
            assert!(!visible());
        }
        row["message_snapshots"] = json!([{"message":{"attachments":[{}]}}]);
        row["type"] = json!(19);
        ingest("MESSAGE_UPDATE", &row.to_string());
        assert!(!visible());
        row["type"] = json!(0);
        ingest("MESSAGE_UPDATE", &row.to_string());
        assert!(visible());
        apply_rendered_message_patch(message, &json!({"__equicordHidden":true}), false, false);
        assert!(!visible());
        apply_rendered_message_patch(message, &json!({"__equicordHidden":false}), false, false);
        assert!(visible());
        ingest("RELATIONSHIP_ADD", r#"{"id":"323456789012345678","type":2}"#);
        assert!(!visible());
        reset();
    }

    #[test]
    fn message_selection_rejects_unrelated_stale_or_blocked_content() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678u64;
        let message = 223456789012345678u64;
        let selected = |text| matches_message_selection(channel, message, text);
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        ingest("CHANNEL_CREATE", r#"{"id":"123456789012345678","type":1}"#);
        let mut target = json!({
            "id": message.to_string(), "channel_id": channel.to_string(), "type": 0, "content": "first مرحبا",
            "author": {"id":"323456789012345678"}
        });
        ingest("MESSAGE_CREATE", &target.to_string());
        assert!(selected("مرحبا"));
        assert!(!selected(""));
        assert!(!selected("different"));
        assert!(!matches_message_selection(channel + 1, message, "first"));
        apply_rendered_message_patch(message, &json!({"__equicordHidden":true}), false, false);
        assert!(!selected("first"));
        apply_rendered_message_patch(message, &json!({"__equicordHidden":false}), false, false);
        target["type"] = json!(6);
        ingest("MESSAGE_UPDATE", &target.to_string());
        assert!(!selected("first"));
        target["type"] = json!(19);
        target["content"] = json!("||first||");
        ingest("MESSAGE_UPDATE", &target.to_string());
        assert!(!selected("first"));
        target["content"] = json!("edited");
        ingest("MESSAGE_UPDATE", &target.to_string());
        assert!(!selected("first"));
        assert!(selected("edited"));
        ingest("RELATIONSHIP_ADD", r#"{"id":"323456789012345678","type":2}"#);
        assert!(!selected("edited"));
        ingest("READY", r#"{"user":{"id":"2"}}"#);
        assert!(!selected("edited"));
        reset();
    }

    #[test]
    fn message_link_targets_require_a_known_destination_and_respect_blocked_history() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678u64;
        let message = 223456789012345678u64;
        let available = |guild| message_link_target_available(channel, message, guild);
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        assert!(!available(None));
        ingest("CHANNEL_CREATE", r#"{"id":"123456789012345678","type":1}"#);
        assert!(!available(None));
        let mut target = json!({"id": message.to_string(), "channel_id": channel.to_string()});
        ingest("MESSAGE_CREATE", &target.to_string());
        assert!(!available(None));
        target["author"] = json!({"id":"323456789012345678"});
        ingest("MESSAGE_UPDATE", &target.to_string());
        assert!(available(None));
        assert!(!available(Some(20)));
        ingest("MESSAGE_DELETE", &target.to_string());
        assert!(!available(None));
        ingest(
            "GUILD_CREATE",
            r#"{"id":"20","channels":[{"id":"123456789012345678","type":0}]}"#,
        );
        assert!(!available(Some(20)));
        with_state_mut(|s| {
            s.history
                .push_back((channel.to_string(), CachedMessage::new(&message.to_string(), &target)));
        });
        assert!(available(Some(20)));
        assert!(!available(None));
        assert!(!available(Some(21)));
        for flag in [
            "__equicordHidden",
            "__equicordKeywordCollapsed",
            "__equicordLocalHidden",
        ] {
            apply_rendered_message_patch(message, &json!({(flag):true}), false, false);
            assert!(!available(Some(20)));
            apply_rendered_message_patch(message, &json!({(flag):false}), false, false);
            assert!(available(Some(20)));
        }
        ingest("RELATIONSHIP_ADD", r#"{"id":"323456789012345678","type":2}"#);
        assert!(!available(Some(20)));
        ingest("RELATIONSHIP_REMOVE", r#"{"id":"323456789012345678"}"#);
        assert!(available(Some(20)));
        ingest("READY", r#"{"user":{"id":"3"}}"#);
        assert!(!available(Some(20)));
        reset();
    }

    #[test]
    fn changing_accounts_invalidates_in_flight_pages_and_cached_history() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678u64;
        let message = 223456789012345678u64;
        let key = channel.to_string();
        let id = message.to_string();
        let page = json!([{"id":id,"channel_id":key,"content":"test"}]);
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        let generation = ACCOUNT_GENERATION.load(Ordering::Acquire);
        let now = Instant::now();
        assert!(begin_message_page(generation, &key, now));
        let worker = queue_history_read(channel, message, now).unwrap();
        let HistoryWork::Read { started, .. } = next_history_read(worker, [channel, 0], now) else {
            panic!("missing history read")
        };
        ingest("READY", r#"{"user":{"id":"848339671629299742"}}"#);
        finish_history_read(started, page.as_array().cloned());
        assert!(!record_message_page(generation, &key, now, Some(&page.to_string())));
        assert!(query("message", &key, &id).is_null());
        let next = account_generation();
        assert!(begin_message_page(next, &key, now));
        assert!(record_message_page(next, &key, now, Some(&page.to_string())));
        assert_eq!(query("message", &key, &id)["id"], id);
        reset();
    }

    #[test]
    fn recent_message_page_merges_edits_and_never_replays_deleted_or_newer_live_rows() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let generation = account_generation();
        let channel = "123456789012345678";
        let single = "223456789012345671";
        let bulk = "223456789012345672";
        let historical = "223456789012345673";
        let updated = "223456789012345674";
        let live = "223456789012345675";
        let row = |id, content| json!({"id":id, "channel_id":channel, "content":content});
        let now = Instant::now();
        assert!(begin_message_page(generation, channel, now));
        with_state_mut(|state| {
            state.history.push_back((
                channel.to_owned(),
                CachedMessage::new(historical, &row(historical, "historical")),
            ));
        });
        ingest("MESSAGE_CREATE", &row(live, "current").to_string());
        ingest("MESSAGE_UPDATE", &row(updated, "edited").to_string());
        ingest("MESSAGE_DELETE", &row(single, "").to_string());
        ingest(
            "MESSAGE_DELETE_BULK",
            &json!({"ids":[bulk], "channel_id":channel}).to_string(),
        );
        ingest("MESSAGE_UPDATE", &row(bulk, "late edit").to_string());
        let page = json!([
            row(live, "stale"),
            row(updated, "stale"),
            row(historical, "stale"),
            row(bulk, "removed"),
            row(single, "removed"),
            row(single, "duplicate"),
            {"id":"223456789012345676","channel_id":"123456789012345679","content":"wrong channel"}
        ]);
        assert!(record_message_page(generation, channel, now, Some(&page.to_string())));
        assert_eq!(
            query("messages", channel, ""),
            json!([
                row(historical, "historical"),
                row(updated, "edited"),
                row(live, "current")
            ])
        );
        assert!(query("message", "123456789012345679", "223456789012345676").is_null());
        assert!(with_state(|s| s.history.is_empty() && s.recent_pages.is_empty()).unwrap());
        reset();
    }

    #[test]
    fn recent_message_page_cancels_old_and_overfull_reads() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = "123456789012345678";
        let generation = account_generation();
        let now = Instant::now();
        let later = now + HYDRATE_TTL;
        assert!(begin_message_page(generation, channel, now));
        assert!(begin_message_page(generation, channel, later));
        assert!(!begin_message_page(generation, channel, now));
        assert!(!record_message_page(generation, channel, now, None));
        assert!(record_message_page(generation, channel, later, Some("[]")));
        assert!(!record_message_page(generation, channel, later, Some("[]")));
        assert!(begin_message_page(generation, channel, now));
        ingest("CHANNEL_DELETE", &json!({"id":channel}).to_string());
        assert!(!record_message_page(generation, channel, now, Some("[]")));
        assert!(begin_message_page(generation, channel, now));
        with_state_mut(|state| {
            for id in 0..=MAX_HISTORY_REQUESTS {
                state.update_history_read(channel, &id.to_string(), None);
            }
        });
        assert!(!record_message_page(generation, channel, now, Some("[]")));
        assert!(begin_message_page(generation, channel, now));
        assert!(!record_message_page(generation, channel, now, Some("invalid")));
        assert!(with_state(|s| s.recent_pages.is_empty()).unwrap());
        reset();
    }

    #[test]
    fn recent_message_replay_expires_preview_only_when_source_or_author_changes() {
        use crate::plugin_api::extensions::{message_link_tooltip, register};

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678u64;
        let source = 223456789012345678u64;
        let target = source + 1;
        let publish = |id: u64, author: &str, content: &str| {
            ingest(
                "MESSAGE_CREATE",
                &json!({"channel_id":channel.to_string(),"id":id.to_string(),"author":{"id":author},"content":content})
                    .to_string(),
            );
        };
        let add = || {
            register(
                "RecentPreview",
                "message_link_tooltip",
                &source.to_string(),
                "test",
                json!({"channelId":channel.to_string(),"targetChannelId":channel.to_string(),
                    "targetMessageId":target.to_string(),"tooltip":"preview"}),
            )
            .unwrap()
        };
        let preview = || message_link_tooltip(channel, source, channel, target);
        let author = "323456789012345678";
        publish(source, author, "source");
        publish(target, author, "target");
        add();
        publish(target, author, "target");
        assert_eq!(preview().as_deref(), Some("preview"));
        publish(target, "323456789012345679", "target");
        assert!(preview().is_none());
        add();
        publish(source, author, "edited");
        assert!(preview().is_none());
        reset();
    }

    #[test]
    fn accessory_history_serves_both_visible_chats_and_discards_closed_targets() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let main = 123456789012345678;
        let side = 223456789012345678;
        let first = 323456789012345678;
        let second = 423456789012345678;
        let now = Instant::now();
        let worker = queue_history_read(main, first, now).unwrap();
        assert!(queue_history_read(side, second, now).is_none());
        assert!(matches!(next_history_read(worker, [main, side], now),
            HistoryWork::Read { channel, message, .. } if channel == main && message == first));
        finish_history_read(now, None);
        let next = now + HISTORY_READ_INTERVAL;
        assert!(matches!(next_history_read(worker, [main, side], next),
            HistoryWork::Read { channel, message, .. } if channel == side && message == second));
        finish_history_read(next, None);
        assert!(queue_history_read(side, first, next).is_none());
        assert!(matches!(next_history_read(worker, [main, 0], next), HistoryWork::Done));
        reset();
    }

    #[test]
    fn accessory_history_keeps_recent_messages_and_updates_the_same_historical_record() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = "123456789012345678";
        let other_channel = "234567890123456789";
        let historical = "345678901234567890";
        let recent = "456789012345678901";
        let foreign = "567890123456789012";
        ingest(
            "MESSAGE_CREATE",
            &json!({ "id": recent, "channel_id": channel, "content": "current" }).to_string(),
        );

        let now = Instant::now();
        let channel_id = channel.parse().unwrap();
        let historical_id = historical.parse().unwrap();
        assert!(queue_history_read(channel_id, recent.parse().unwrap(), now).is_none());
        let worker = queue_history_read(channel_id, historical_id, now).expect("uncached accessory row");
        let HistoryWork::Read { started, .. } = next_history_read(worker, [channel_id, 0], now) else {
            panic!("first page should start")
        };
        assert!(queue_history_read(channel_id, historical_id, now).is_none());
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": recent, "channel_id": channel, "content": "older snapshot" }),
                json!({ "id": historical, "channel_id": channel, "content": "from history",
                "author": { "id": foreign, "username": "alice" }, "attachments": [{ "filename": "fixture.txt" }] }),
                json!({ "id": foreign, "channel_id": other_channel, "content": "wrong channel" }),
            ]),
        );

        assert_eq!(query("message", channel, recent)["content"], "current");
        assert_eq!(query("messages", channel, "")[0]["id"], recent);
        assert_eq!(query("messages", channel, "").as_array().unwrap().len(), 1);
        assert_eq!(
            query("message", channel, historical)["attachments"][0]["filename"],
            "fixture.txt"
        );
        assert_eq!(message_author(channel, historical).as_deref(), Some(foreign));
        let author_matches = || {
            with_message_author(channel_id, historical, |id, username, own| {
                id == foreign && username == Some("alice") && own.is_none()
            })
        };
        assert_eq!(author_matches(), Some(true));
        assert!(query("message", other_channel, foreign).is_null());
        assert!(patch_message(
            channel,
            historical,
            &json!({ "content": "local update" })
        ));
        assert_eq!(query("message", channel, historical)["content"], "local update");
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": historical, "channel_id": channel, "content": "newer" }).to_string(),
        );
        assert_eq!(query("message", channel, historical)["content"], "newer");
        assert_eq!(author_matches(), Some(true));
        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": historical, "channel_id": channel }).to_string(),
        );
        assert!(query("message", channel, historical).is_null());
        assert_eq!(author_matches(), None);
    }

    #[test]
    fn accessory_history_does_not_revive_a_deleted_message_from_an_in_flight_page() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = "123456789012345678";
        let historical = "345678901234567890";
        let neighbor = "456789012345678901";
        let now = Instant::now();
        let channel_id = channel.parse().unwrap();
        let worker = queue_history_read(channel_id, historical.parse().unwrap(), now).unwrap();
        let HistoryWork::Read { started, .. } = next_history_read(worker, [channel_id, 0], now) else {
            panic!("first page should start")
        };
        ingest(
            "MESSAGE_DELETE_BULK",
            &json!({ "channel_id": channel, "ids": [historical] }).to_string(),
        );
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": neighbor, "channel_id": channel, "content": "newer" }).to_string(),
        );
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": neighbor, "channel_id": channel, "pinned": true }).to_string(),
        );
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": historical, "channel_id": channel, "content": "stale" }),
                json!({ "id": neighbor, "channel_id": channel, "content": "still available" }),
            ]),
        );
        assert!(query("message", channel, historical).is_null());
        let retained = query("message", channel, neighbor);
        assert_eq!(retained["content"], "newer");
        assert_eq!(retained["pinned"], true);
    }

    #[test]
    fn requests_for_uncovered_accessory_rows_wait_without_being_lost() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let channel = 123456789012345678;
        let first = 234567890123456789;
        let neighbor = 345678901234567890;
        let further = 456789012345678901;
        let now = Instant::now();
        let worker = queue_history_read(channel, first, now).unwrap();
        let HistoryWork::Read { started, .. } = next_history_read(worker, [channel, 0], now) else {
            panic!("first page should start")
        };
        assert!(queue_history_read(channel, neighbor, now).is_none());
        assert!(queue_history_read(channel, further, now).is_none());
        finish_history_read(
            started,
            Some(vec![
                json!({ "id": neighbor.to_string(), "channel_id": channel.to_string(), "content": "from first page" }),
            ]),
        );
        assert!(
            matches!(next_history_read(worker, [channel, 0], now), HistoryWork::Wait(duration) if duration == HISTORY_READ_INTERVAL)
        );
        let second = now + HISTORY_READ_INTERVAL;
        let HistoryWork::Read {
            channel: read_channel,
            message,
            started,
        } = next_history_read(worker, [channel, 0], second)
        else {
            panic!("uncovered row should get a second page")
        };
        assert_eq!((read_channel, message), (channel, further));
        assert!(queue_history_read(channel, 543210987654321098, second).is_none());
        finish_history_read(started, None);
        assert!(matches!(
            next_history_read(worker, [765432109876543210, 0], second),
            HistoryWork::Done
        ));
    }

    #[test]
    fn local_message_patch_delivers_native_fields_without_a_second_message_card() {
        use crate::api::gateway;

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let channel = "123456789012345678";
        let message = "234567890123456789";
        let deleted_message = "345678901234567890";
        let guild = "456789012345678901";
        reset();
        for id in [message, deleted_message] {
            ingest(
                "MESSAGE_CREATE",
                &json!({ "id": id, "channel_id": channel, "guild_id": guild, "content": "original", "pinned": true })
                    .to_string(),
            );
        }
        gateway::enable_local();
        let patched = patch_message(
            channel,
            message,
            &json!({
                "id": "conflicting-id",
                "channel_id": "conflicting-channel",
                "guild_id": "conflicting-guild",
                "content": "**local**",
                "embeds": [{"title": "local embed"}],
                "attachments": [],
                "__equicordHideMedia": true
            }),
        );
        let after_patch = message_override(message.parse().unwrap());
        let cached: Value = serde_json::from_str(&query_json("message", channel, message)).unwrap();
        let patched_deleted = patch_message(channel, deleted_message, &json!({ "content": "pending" }));
        let refreshed = patch_message(channel, message, &json!({}));
        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": message, "channel_id": channel, "content": "server" }).to_string(),
        );
        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": deleted_message, "channel_id": channel }).to_string(),
        );
        let frames: Vec<_> = std::iter::from_fn(gateway::next_local_frame).collect();
        gateway::disable_local();
        reset();

        assert!(patched && patched_deleted && refreshed);
        assert!(after_patch.is_none());
        assert_eq!(cached["id"], message);
        assert_eq!(cached["channel_id"], channel);
        assert_eq!(cached["guild_id"], guild);
        assert_eq!(cached["content"], "**local**");
        assert_eq!(cached["pinned"], true);
        assert_eq!(frames.len(), 1);
        let update = frames[0].updated_message.as_ref().expect("local message patch");
        assert_eq!(
            (update.channel_id.as_str(), update.message_id.as_str()),
            (channel, message)
        );
        assert!(
            !update.refresh_accessories,
            "the cached message already refreshed its accessories"
        );
        let frame: Value = serde_json::from_slice(&frames[0].bytes).unwrap();
        assert_eq!(
            frame,
            json!({
                "op": 0, "s": null, "t": "MESSAGE_UPDATE", "d": {
                    "id": message, "channel_id": channel, "guild_id": guild,
                    "embeds": [{"title": "local embed"}], "attachments": []
                }
            })
        );
    }

    #[test]
    fn member_list_rows_bring_the_activities_of_members_but_not_of_bots() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let member = |id: &str, bot: bool, name: &str| {
            json!({ "member": {
                "user": { "id": id, "username": "nobody", "bot": bot },
                "presence": { "user": { "id": id }, "status": "online", "activities": [{ "name": name, "type": 0 }] }
            } })
        };
        let ops = json!({ "guild_id": "100", "ops": [
            { "op": "SYNC", "range": [0, 99], "items": [
                { "group": { "id": "online", "count": 2 } },
                member("848339671629299742", false, "Old"),
                member("1", true, "Bot game")
            ] },
            { "op": "UPDATE", "index": 1, "item": member("848339671629299742", false, "New") }
        ] });
        ingest("GUILD_MEMBER_LIST_UPDATE", &ops.to_string());
        assert_eq!(activities(848339671629299742)[0]["name"], "New");
        assert!(activities(1).is_empty());
        let gone = json!({ "user": { "id": "848339671629299742" }, "status": "online", "activities": [] });
        ingest("PRESENCE_UPDATE", &gone.to_string());
        assert!(activities(848339671629299742).is_empty());
    }

    #[test]
    fn a_cached_message_knows_its_author_through_edits_and_deletes() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        let message = |id: &str, author: &str| {
            let username = if author == "1" { "nobody" } else { "prism" };
            json!({ "id": id, "channel_id": "200", "content": "hi", "author": { "id": author, "username": username } })
                .to_string()
        };
        ingest("MESSAGE_CREATE", &message("300", "390884143749136386"));
        ingest("MESSAGE_CREATE", &message("301", "1"));
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));
        assert_eq!(message_author("200", "301").as_deref(), Some("1"));
        assert_eq!(message_author("200", "302"), None);
        assert_eq!(message_author("201", "300"), None);

        ingest(
            "MESSAGE_UPDATE",
            &json!({ "id": "300", "channel_id": "200", "content": "edited" }).to_string(),
        );
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));
        assert!(patch_message("200", "300", &json!({ "author": { "id": "1" } })));
        assert_eq!(message_author("200", "300").as_deref(), Some("1"));
        ingest("MESSAGE_CREATE", &message("300", "390884143749136386"));
        assert_eq!(message_author("200", "300").as_deref(), Some("390884143749136386"));

        ingest(
            "MESSAGE_DELETE",
            &json!({ "id": "300", "channel_id": "200" }).to_string(),
        );
        assert_eq!(message_author("200", "300"), None);
        assert_eq!(message_author("200", "301").as_deref(), Some("1"));

        ingest("MESSAGE_CREATE", &message("303", "+390884143749136386"));
        assert_eq!(message_author("200", "303").as_deref(), Some("+390884143749136386"));
        ingest(
            "MESSAGE_CREATE",
            &json!({ "id": "304", "channel_id": "200", "content": "hi" }).to_string(),
        );
        assert_eq!(message_author("200", "304"), None);

        ingest(
            "MESSAGE_DELETE_BULK",
            &json!({ "ids": ["301", "999"], "channel_id": "200" }).to_string(),
        );
        assert_eq!(message_author("200", "301"), None);
        assert_eq!(message_author("200", "303").as_deref(), Some("+390884143749136386"));

        let page = |id: &str, author: &str| json!({ "id": id, "channel_id": "201", "author": { "id": author } });
        let now = Instant::now();
        assert!(begin_message_page(account_generation(), "201", now));
        record_message_page(
            ACCOUNT_GENERATION.load(Ordering::Acquire),
            "201",
            now,
            Some(&json!([page("401", "390884143749136386"), page("400", "1")]).to_string()),
        );
        assert_eq!(message_author("201", "400").as_deref(), Some("1"));
        assert_eq!(message_author("201", "401").as_deref(), Some("390884143749136386"));

        for i in 0..=MAX_MESSAGES_PER_CHANNEL {
            let id = (500 + i).to_string();
            let author = if i == 0 { "1" } else { "390884143749136386" };
            ingest("MESSAGE_CREATE", &message(&id, author));
        }
        assert_eq!(message_author("200", "500"), None);
        assert_eq!(message_author("200", "501").as_deref(), Some("390884143749136386"));
        assert_eq!(message_author("200", "600").as_deref(), Some("390884143749136386"));
    }

    #[test]
    fn cached_profile_themes_are_hidden_only_for_other_users() {
        let original = json!({
            "user": { "id": "123", "theme_colors": [1, 2] },
            "user_profile": { "theme_colors": [3, 4], "banner": "image" },
            "guild_member_profile": { "theme_colors": [5, 6], "bio": "about" }
        });
        let mut profile = original.clone();
        for me in [None, Some("123")] {
            strip_profile_theme(&mut profile, "123", me);
            assert_eq!(profile, original);
        }
        strip_profile_theme(&mut profile, "123", Some("456"));
        assert_eq!(
            profile,
            json!({
                "user": { "id": "123" },
                "user_profile": { "banner": "image" },
                "guild_member_profile": { "bio": "about" }
            })
        );
    }

    #[test]
    fn account_cache_rejects_a_switch_during_a_read_even_if_the_original_user_returns() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        assert!(read_account_cache(|_, _| Some(())).is_none());
        ingest("READY", r#"{"user":{"id":"1"}}"#);
        assert_eq!(read_account_cache(|user, _| Some(user)), Some(1));
        let stale = read_account_cache(|user, _| {
            ingest("USER_UPDATE", r#"{"id":"2"}"#);
            ingest("USER_UPDATE", r#"{"id":"1"}"#);
            Some(user)
        });
        assert_eq!(stale, None);
        assert_eq!(read_account_cache(|user, _| Some(user)), Some(1));
        reset();
    }

    #[test]
    fn cached_pronouns_keep_guild_overrides_and_respect_cleared_profiles() {
        let profiles = vec![
            json!({"key":["1","10"],"fetched_at_ms":30,"value":{"user_profile":{"pronouns":" they "},"guild_member_profile":{"pronouns":null}}}),
            json!({"key":["1","10"],"fetched_at_ms":10,"value":{"user_profile":{"pronouns":"old"},"guild_member_profile":{"pronouns":"old"}}}),
            json!({"key":["1","11"],"fetched_at_ms":20,"value":{"guild_member_profile":{"pronouns":"she"}}}),
        ];
        assert_eq!(profile_pronouns(profiles), json!({"1":"they", "11:1":"she"}));
    }

    #[test]
    fn banner_refresh_uses_the_newest_profile_across_ready_accounts() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        for accounts in [["848339671629299742", "1"], ["1", "848339671629299742"]] {
            reset();
            for id in accounts {
                ingest("READY", &json!({ "user": { "id": id } }).to_string());
            }
            let banners = profile_banners(|id| {
                let (banner, time) = if id == 1 { ("old", 10) } else { ("new", 20) };
                Some(vec![json!({
                    "key": ["1", null],
                    "value": { "user_profile": { "banner": banner } },
                    "fetched_at_ms": time
                })])
            });
            assert_eq!(banners, json!({ "1": { "banner": "new", "fetchedAt": 20 } }));
        }
    }

    #[test]
    fn server_trace_only_contains_strings_from_the_latest_ready() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest("READY", r#"{"_trace":["first",null,42," ","second"]}"#);
        assert_eq!(server_trace(), ["first", "second"]);
        ingest("READY", "{}");
        assert!(server_trace().is_empty());
    }

    #[test]
    fn cached_guild_fetches_only_our_missing_member_and_keeps_newer_roles() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "42" },
                "guilds": [{
                    "id": "5000",
                    "owner_id": "12",
                    "roles": [{ "id": "5000" }],
                    "channels": [{ "id": "10",  "type": 0 }],
                    "members": [{ "user_id": "15",  "roles": [] }]
                }]
            })
            .to_string(),
        );
        assert_eq!(guild_hydration("5000"), (false, Some("42".into())));
        hydrate_self_member(account_generation().wrapping_sub(1), 5000, "42");
        assert_eq!(guild_hydration("5000"), (false, Some("42".into())));
        crate::api::rest::set_test_mock(Some(|request: &Value| {
            assert_eq!(guild_hydration("5000"), (false, None));
            assert_eq!(request["method"], "GET");
            assert_eq!(request["path"], "/guilds/5000/members/42");
            Ok(crate::api::rest::Response {
                status: 200,
                headers: Default::default(),
                bytes: Vec::new(),
                text: json!({ "user": { "id": "42" }, "roles": ["77"] }).to_string(),
            })
        }));
        hydrate_self_member(account_generation(), 5000, "42");
        crate::api::rest::clear_test_mock();
        assert_eq!(guild_hydration("5000"), (false, None));
        assert_eq!(query("guild", "5000", "")["members"][0]["roles"], json!(["77"]));
        ingest(
            "GUILD_MEMBER_UPDATE",
            r#"{ "guild_id": "5000", "user": { "id": "42" }, "roles": [] }"#,
        );
        with_state_mut(|state| {
            assert!(!fill_self_member(
                state,
                "5000",
                json!({ "user_id": "42", "roles": ["77"] })
            ));
        });
        assert_eq!(query("guild", "5000", "")["members"][0]["roles"], json!([]));
        reset();
    }

    #[test]
    fn supplemental_members_fill_missing_roles_without_accepting_another_user() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest("READY", r#"{ "user": { "id": "42" }, "guilds": [{ "id": "5000" }] }"#);
        with_state_mut(|state| {
            assert!(!fill_self_member(
                state,
                "5000",
                json!({ "user_id": "15", "roles": ["77"] })
            ));
            assert!(!fill_self_member(state, "5000", json!({ "user_id": "42" })));
        });
        ingest(
            "READY_SUPPLEMENTAL",
            &json!({
                "guilds": [{ "id": "5000" }],
                "merged_members": [[{ "user": { "id": "42", "username": "me" }, "roles": [] }]]
            })
            .to_string(),
        );
        let guild = query("guild", "5000", "");
        assert_eq!(guild["members"][0]["user"]["username"], "me");
        assert!(has_self_member(&guild, "42"));
        reset();
    }

    #[test]
    fn ready_keeps_the_self_member_of_each_guild_from_merged_members() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [
                    { "id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }] },
                    { "id": "5001" }
                ],
                "merged_members": [
                    [{ "user_id": "390884143749136386", "roles": ["6000"] }],
                    [{ "user_id": "1", "roles": ["6002"] }]
                ]
            })
            .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user_id": "390884143749136386", "user": { "id": "390884143749136386" }, "roles": ["6000"] },
                { "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }
            ])
        );
        assert_eq!(query("guild", "5001", "")["members"], json!([]));
        ingest("GUILD_UPDATE", &json!({ "id": "5000", "name": "Renamed" }).to_string());
        assert_eq!(query("guild", "5000", "")["members"][0]["roles"], json!(["6000"]));
        reset();
    }

    #[test]
    fn a_self_member_update_replaces_the_self_roles_and_ignores_other_members() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": [] }] }],
                "merged_members": [[{ "user_id": "390884143749136386", "roles": [] }]]
            })
            .to_string(),
        );
        ingest(
            "GUILD_MEMBER_UPDATE",
            &json!({ "guild_id": "5000", "user": { "id": "390884143749136386", "username": "prism" }, "roles": ["6000"] })
                .to_string(),
        );
        ingest(
            "GUILD_MEMBER_UPDATE",
            &json!({ "guild_id": "5000", "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }).to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user": { "id": "390884143749136386", "username": "prism" }, "roles": ["6000"] },
                { "user": { "id": "1", "username": "nobody" }, "roles": [] }
            ])
        );
        reset();
    }

    #[test]
    fn a_self_member_listed_by_user_id_alone_is_not_kept_twice() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [
                    { "user_id": "390884143749136386", "roles": ["6001"] },
                    { "user_id": "1", "roles": [] }
                ] }],
                "merged_members": [[{ "user_id": "390884143749136386", "roles": ["6000"] }]]
            })
            .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([
                { "user_id": "390884143749136386", "user": { "id": "390884143749136386" }, "roles": ["6000"] },
                { "user_id": "1", "roles": [] }
            ])
        );
        reset();
    }

    #[test]
    fn a_full_member_cache_keeps_updating_known_members_without_admitting_new_ones() {
        let mut existing: Vec<_> = (1..=MAX_GUILD_MEMBERS)
            .map(|id| json!({"user_id":id.to_string()}))
            .collect();
        let members = [
            json!({"user_id":"9000","nick":"Not cached"}),
            json!({"user":{"id":"2"},"nick":"Updated"}),
            json!({"user_id":"2","nick":"Latest"}),
        ];
        cache_members(&mut existing, &members);
        assert_eq!(existing.len(), MAX_GUILD_MEMBERS);
        assert_eq!(existing[1], members[2]);
        assert!(!existing.iter().any(|m| member_user_id(m) == Some("9000")));
    }

    #[test]
    fn a_member_chunk_replaces_a_member_stored_by_user_id_alone() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "390884143749136386", "username": "prism" },
                "guilds": [{ "id": "5000", "members": [{ "user_id": "1", "roles": [] }] }]
            })
            .to_string(),
        );
        ingest(
            "GUILD_MEMBERS_CHUNK",
            &json!({ "guild_id": "5000", "members": [{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }] })
                .to_string(),
        );
        assert_eq!(
            query("guild", "5000", "")["members"],
            json!([{ "user": { "id": "1", "username": "nobody" }, "roles": ["6001"] }])
        );
        reset();
    }

    #[test]
    fn a_guild_owner_is_known_from_ready_and_forgotten_on_delete() {
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        reset();
        ingest(
            "READY",
            &json!({
                "user": { "id": "848339671629299742", "username": "thororen" },
                "guilds": [{ "id": "100", "name": "Test", "owner_id": "848339671629299742" }]
            })
            .to_string(),
        );
        assert!(is_guild_owner(100, 848339671629299742));
        assert!(!is_guild_owner(100, 1));
        ingest("GUILD_DELETE", &json!({ "id": "100" }).to_string());
        assert!(!is_guild_owner(100, 848339671629299742));
    }
}

pub(crate) fn reply_author(channel: &str, message: &str) -> Option<String> {
    let (target, id) = reply_target(channel.parse().ok()?, message.parse().ok()?)?;
    message_author(&target.to_string(), &id.to_string())
}

pub(crate) fn current_user_id() -> Option<String> {
    with_state(|s| s.me_id.clone()).flatten()
}

pub fn is_blocked(user_id: &str) -> bool {
    with_state(|s| matches!(s.relationships.get(user_id), Some((Some(2), _)))).unwrap_or(false)
}

pub(crate) fn message_author_details(channel: u64, message: u64) -> Option<(Value, bool)> {
    let (channel, message) = (channel.to_string(), message.to_string());
    with_state(|state| {
        let row = state.message(&channel, &message)?;
        let id = row.author_id.as_deref()?;
        let author = if let Some(user) = state.users.get(id) {
            serde_json::from_str(user).ok()?
        } else {
            serde_json::from_str::<Value>(&row.json).ok()?.get_mut("author")?.take()
        };
        Some((author, state.me_id.as_deref() == Some(id)))
    })
    .flatten()
}

pub(crate) fn cache_mention_user(args: &Value) -> Result<Value, String> {
    let user = &args[0];
    let id = user["id"].as_str().ok_or("missing user id")?;
    if !crate::plugin_api::extensions::is_snowflake(id.parse().unwrap_or_default())
        || user["username"].as_str().is_none_or(str::is_empty)
        || !args[1].is_array()
    {
        return Err("invalid mention user or badges".into());
    }
    with_state_mut(|state| {
        if state.me_id.as_deref() == Some(id) {
            return;
        }
        record_user(state, user);
        let profile = json!({
            "user_profile": {"accent_color": user["accent_color"], "banner": user["banner"]},
            "badges": args[1],
            "premium_type": user["premium_type"]
        });
        state.mention_profiles.insert(id.to_owned(), compact(&profile));
    });
    Ok(Value::Null)
}

pub(crate) fn mention_users(query: &str, only_dm: bool, guild: Option<u64>) -> Option<Vec<u64>> {
    with_state(|s| {
        let mut matches = Vec::new();
        let mut add = |id: u64, nick: Option<&str>| {
            let Some(names) = s.mention_names.get(&id) else { return };
            let Some((username, display)) = names.split_once('\n') else {
                return;
            };
            let nick = nick.map(str::to_lowercase);
            let Some(rank) = [username, display]
                .into_iter()
                .chain(nick.as_deref())
                .filter_map(|name| name.find(query).map(|at| (name != query, at)))
                .min()
            else {
                return;
            };
            matches.push((rank, id));
        };
        if only_dm {
            for (guild, raw) in s.channels.values() {
                if guild.is_some() {
                    continue;
                }
                let Ok(ch) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if ch["type"] == 1
                    && let Some(id) = ch["recipient_ids"][0].as_str().and_then(|id| id.parse().ok())
                {
                    add(id, None);
                }
            }
        } else if let Some(guild) = guild {
            if let Some(raw) = s.guilds.get(&guild.to_string())
                && let Ok(guild) = serde_json::from_str::<Value>(raw)
                && let Some(members) = guild["members"].as_array()
            {
                for member in members {
                    if let Some(id) = member_user_id(member).and_then(|id| id.parse().ok()) {
                        add(id, member["nick"].as_str());
                    }
                }
            }
        } else {
            for &id in s.mention_names.keys() {
                add(id, None);
            }
        }
        matches.sort_unstable();
        matches.dedup();
        matches.into_iter().map(|(_, id)| id).collect()
    })
}

fn record_member_avatar(state: &mut ClientState, guild: &Value, member: &Value, user: Option<&str>) {
    let Some(avatar) = member.get("avatar") else { return };
    let Some(guild) = guild.as_str().and_then(|id| id.parse().ok()) else {
        return;
    };
    let Some(user) = user.or_else(|| member_user_id(member)).and_then(|id| id.parse().ok()) else {
        return;
    };
    if avatar.as_str().is_some_and(|hash| !hash.is_empty()) {
        state.member_avatars.entry(guild).or_default().insert(user);
    } else if let Some(members) = state.member_avatars.get_mut(&guild) {
        members.remove(&user);
    }
}

pub fn has_member_avatar(guild_id: u64, user_id: u64) -> bool {
    with_state(|s| {
        s.member_avatars
            .get(&guild_id)
            .is_some_and(|users| users.contains(&user_id))
    })
    .unwrap_or(false)
}

pub fn hide_profile_theme(user: u64) -> bool {
    user != 0
        && crate::api::settings_model::get_or("plugins.NoProfileThemes.enabled", false)
        && with_state(|s| s.me_id.as_deref()?.parse::<u64>().ok())
            .flatten()
            .is_some_and(|me| me != 0 && me != user)
}

fn record_sessions(state: &mut ClientState, data: &Value) {
    let Some(sessions) = data.as_array() else {
        state.session_platforms = None;
        return;
    };
    let platforms = sessions
        .iter()
        .filter_map(|session| {
            let client = session["client_info"]["client"].as_str()?;
            let status = session["status"].as_str()?;
            Some(json!({ "client_info": { "client": client }, "status": status }))
        })
        .collect();
    state.session_platforms = Some(compact(&Value::Array(platforms)));
    let Some(first) = sessions.first() else { return };
    if let Some(status) = first["status"].as_str() {
        state.status = status.to_owned();
    }
    if first["activities"].is_array() {
        state.self_activities = compact(&first["activities"]);
    }
}
