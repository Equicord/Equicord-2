// Shared live Discord client state populated once in Rust from inbound Gateway events,
// mirroring original Equicord's core stores (UserStore, GuildStore, ChannelStore,
// RelationshipStore, VoiceStateStore, PresenceStore, MessageStore) without every plugin
// re-parsing multi-megabyte READY payloads in JS.
//
// Entries are stored as compact serialized JSON (`Box<str>`) with strict cardinality caps
// rather than `serde_json::Value` BTreeMap trees (~8-12x lower memory footprint on large
// signed-in accounts, and zero re-serialization overhead on JS store queries).

use std::collections::{HashMap, VecDeque};
use std::sync::RwLock;

use serde_json::{json, Value};

const MAX_USERS: usize = 4096;
const MAX_PRESENCES: usize = 2048;
const MAX_CHANNELS_TRACKED: usize = 64;
const MAX_MESSAGES_PER_CHANNEL: usize = 25;
const MAX_GUILD_MEMBERS: usize = 200;

struct ClientState {
    me: Option<Box<str>>,
    me_id: Option<String>,
    status: String,
    self_activities: Box<str>,
    users: HashMap<String, Box<str>>,
    user_order: VecDeque<String>,
    guilds: HashMap<String, Box<str>>,
    channels: HashMap<String, (Option<String>, Box<str>)>,
    relationships: HashMap<String, (Option<u64>, Box<str>)>,
    voice_states: HashMap<String, (String, Box<str>)>,
    presences: HashMap<String, Box<str>>,
    presence_order: VecDeque<String>,
    messages: HashMap<String, VecDeque<(String, Box<str>)>>,
    message_channel_order: VecDeque<String>,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            me: None,
            me_id: None,
            status: "online".to_owned(),
            self_activities: "[]".into(),
            users: HashMap::new(),
            user_order: VecDeque::new(),
            guilds: HashMap::new(),
            channels: HashMap::new(),
            relationships: HashMap::new(),
            voice_states: HashMap::new(),
            presences: HashMap::new(),
            presence_order: VecDeque::new(),
            messages: HashMap::new(),
            message_channel_order: VecDeque::new(),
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

fn join_json_array<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::from("[");
    let mut first = true;
    for item in items {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(item);
    }
    out.push(']');
    out
}

pub fn interested(event: &str) -> bool {
    matches!(
        event,
        "READY"
            | "USER_UPDATE"
            | "USER_SETTINGS_UPDATE"
            | "USER_SETTINGS_PROTO_UPDATE"
            | "SESSIONS_REPLACE"
            | "GUILD_CREATE"
            | "GUILD_UPDATE"
            | "GUILD_DELETE"
            | "CHANNEL_CREATE"
            | "CHANNEL_UPDATE"
            | "CHANNEL_DELETE"
            | "RELATIONSHIP_ADD"
            | "RELATIONSHIP_UPDATE"
            | "RELATIONSHIP_REMOVE"
            | "VOICE_STATE_UPDATE"
            | "PRESENCE_UPDATE"
            | "MESSAGE_CREATE"
            | "MESSAGE_UPDATE"
            | "MESSAGE_DELETE"
            | "MESSAGE_DELETE_BULK"
    )
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = STATE.write() {
        *guard = None;
    }
    crate::api::user_settings::reset();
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
                    break;
                }
            }
        }
        state.user_order.push_back(id.to_owned());
    }
    state.users.insert(id.to_owned(), encoded);
}

fn record_channel(state: &mut ClientState, ch: &Value, guild_id: Option<&str>) {
    let Some(id) = ch.get("id").and_then(Value::as_str) else {
        return;
    };
    let resolved_guild = guild_id.or_else(|| ch.get("guild_id").and_then(Value::as_str));
    let mut entry = json!({
        "id": id,
        "type": ch.get("type").and_then(Value::as_u64).unwrap_or(0),
        "name": ch.get("name").and_then(Value::as_str).unwrap_or(""),
        "topic": ch.get("topic").and_then(Value::as_str).unwrap_or(""),
        "rate_limit_per_user": ch.get("rate_limit_per_user").and_then(Value::as_u64).unwrap_or(0),
        "last_message_id": ch.get("last_message_id").cloned().unwrap_or(Value::Null),
        "parent_id": ch.get("parent_id").cloned().unwrap_or(Value::Null),
        "user_limit": ch.get("user_limit").and_then(Value::as_u64).unwrap_or(0),
        "nsfw": ch.get("nsfw").and_then(Value::as_bool).unwrap_or(false),
        "permission_overwrites": ch.get("permission_overwrites").cloned().unwrap_or_else(|| json!([])),
    });
    if let Some(gid) = resolved_guild {
        entry["guild_id"] = Value::String(gid.to_owned());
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
    }
    state
        .channels
        .insert(id.to_owned(), (resolved_guild.map(str::to_owned), compact(&entry)));
}

fn record_guild(state: &mut ClientState, guild: &Value) {
    let Some(gid) = guild.get("id").and_then(Value::as_str) else {
        return;
    };
    let mut channel_ids = Vec::new();
    if let Some(channels) = guild.get("channels").and_then(Value::as_array) {
        channel_ids.reserve(channels.len());
        for ch in channels {
            if let Some(cid) = ch.get("id").and_then(Value::as_str) {
                channel_ids.push(Value::String(cid.to_owned()));
            }
            record_channel(state, ch, Some(gid));
        }
    }
    if let Some(members) = guild.get("members").and_then(Value::as_array) {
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
    let field = |key: &str| guild.get(key).or_else(|| props.and_then(|p| p.get(key)));
    let members_capped: Value = match guild.get("members").and_then(Value::as_array) {
        Some(arr) if arr.len() > MAX_GUILD_MEMBERS => Value::Array(arr[..MAX_GUILD_MEMBERS].to_vec()),
        Some(arr) => Value::Array(arr.clone()),
        None => Value::Array(Vec::new()),
    };
    let summary = json!({
        "id": gid,
        "name": field("name").and_then(Value::as_str).unwrap_or_default(),
        "icon": field("icon").cloned().unwrap_or(Value::Null),
        "owner_id": field("owner_id").cloned().unwrap_or(Value::Null),
        "features": field("features").cloned().unwrap_or_else(|| json!([])),
        "roles": guild.get("roles").cloned().unwrap_or_else(|| json!([])),
        "emojis": guild.get("emojis").cloned().unwrap_or_else(|| json!([])),
        "stickers": guild.get("stickers").cloned().unwrap_or_else(|| json!([])),
        "members": members_capped,
        "member_count": guild.get("member_count").cloned().unwrap_or(Value::Null),
        "channel_ids": channel_ids,
    });
    state.guilds.insert(gid.to_owned(), compact(&summary));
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
        let mut entry = json!({
            "user_id": uid,
            "channel_id": cid,
            "self_mute": vs.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
            "self_deaf": vs.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
            "mute": vs.get("mute").and_then(Value::as_bool).unwrap_or(false),
            "deaf": vs.get("deaf").and_then(Value::as_bool).unwrap_or(false),
            "self_video": vs.get("self_video").and_then(Value::as_bool).unwrap_or(false),
            "self_stream": vs.get("self_stream").and_then(Value::as_bool).unwrap_or(false),
        });
        if let Some(gid) = guild_id.or_else(|| vs.get("guild_id").and_then(Value::as_str)) {
            entry["guild_id"] = Value::String(gid.to_owned());
        }
        state
            .voice_states
            .insert(uid.to_owned(), (cid.to_owned(), compact(&entry)));
    } else {
        state.voice_states.remove(uid);
    }
}

fn record_presence(state: &mut ClientState, p: &Value) {
    let Some(uid) = p.get("user").and_then(|u| u.get("id")).and_then(Value::as_str) else {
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
        if let Some(acts) = p.get("activities") {
            if acts.is_array() {
                state.self_activities = compact(acts);
            }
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
    if !state.messages.contains_key(ch) {
        if state.message_channel_order.len() >= MAX_CHANNELS_TRACKED {
            if let Some(oldest) = state.message_channel_order.pop_front() {
                state.messages.remove(&oldest);
            }
        }
        state.message_channel_order.push_back(ch.to_owned());
    }
    let encoded = compact(msg);
    let list = state.messages.entry(ch.to_owned()).or_default();
    if let Some(existing) = list.iter_mut().find(|(mid, _)| mid == id) {
        existing.1 = encoded;
    } else {
        if list.len() >= MAX_MESSAGES_PER_CHANNEL {
            list.pop_front();
        }
        list.push_back((id.to_owned(), encoded));
    }
}

/// Applies an inbound post-hook Gateway event payload to the shared Rust client state.
pub fn ingest(event: &str, data_json: &str) {
    if !interested(event) {
        return;
    }
    let Ok(data) = serde_json::from_str::<Value>(data_json) else {
        return;
    };
    crate::api::user_settings::ingest(event, &data);
    with_state_mut(|state| match event {
        "READY" => {
            state.users.clear();
            state.user_order.clear();
            state.guilds.clear();
            state.channels.clear();
            state.relationships.clear();
            state.voice_states.clear();
            state.presences.clear();
            state.presence_order.clear();
            if let Some(user) = data.get("user") {
                state.me_id = user.get("id").and_then(Value::as_str).map(str::to_owned);
                state.me = Some(compact(user));
                record_user(state, user);
            }
            if let Some(sessions) = data.get("sessions").and_then(Value::as_array) {
                if let Some(first) = sessions.first() {
                    if let Some(s) = first.get("status").and_then(Value::as_str) {
                        state.status = s.to_owned();
                    }
                    if let Some(acts) = first.get("activities").filter(|v| v.is_array()) {
                        state.self_activities = compact(acts);
                    }
                }
            }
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
                for g in guilds {
                    record_guild(state, g);
                }
            }
        }
        "USER_UPDATE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.me_id = Some(id.to_owned());
            }
            state.me = Some(compact(&data));
            record_user(state, &data);
        }
        "SESSIONS_REPLACE" => {
            if let Some(first) = data.as_array().and_then(|arr| arr.first()) {
                if let Some(s) = first.get("status").and_then(Value::as_str) {
                    state.status = s.to_owned();
                }
                if let Some(acts) = first.get("activities").filter(|v| v.is_array()) {
                    state.self_activities = compact(acts);
                }
            }
        }
        "GUILD_CREATE" | "GUILD_UPDATE" => record_guild(state, &data),
        "GUILD_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.guilds.remove(id);
            }
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" => record_channel(state, &data, None),
        "CHANNEL_DELETE" => {
            if let Some(id) = data.get("id").and_then(Value::as_str) {
                state.channels.remove(id);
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
        "PRESENCE_UPDATE" => record_presence(state, &data),
        "MESSAGE_CREATE" => record_message(state, &data),
        "MESSAGE_UPDATE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                if let Some(list) = state.messages.get_mut(ch) {
                    if let Some((_, existing)) = list.iter_mut().find(|(mid, _)| mid == id) {
                        if let Ok(mut parsed) = serde_json::from_str::<Value>(existing) {
                            if let (Some(dst), Some(src)) = (parsed.as_object_mut(), data.as_object()) {
                                for (k, v) in src {
                                    dst.insert(k.clone(), v.clone());
                                }
                                *existing = compact(&parsed);
                            }
                        }
                    }
                }
            }
        }
        "MESSAGE_DELETE" => {
            if let (Some(ch), Some(id)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("id").and_then(Value::as_str),
            ) {
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|(mid, _)| mid != id);
                }
            }
        }
        "MESSAGE_DELETE_BULK" => {
            if let (Some(ch), Some(ids)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("ids").and_then(Value::as_array),
            ) {
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|(mid, _)| !ids.iter().any(|x| x.as_str() == Some(mid.as_str())));
                }
            }
        }
        _ => {}
    });
}

/// Fast zero-re-serialization JSON query interface called from QuickJS (`equicord.stores.*`).
pub fn query_json(op: &str, arg1: &str, arg2: &str) -> String {
    match op {
        "me" => with_state(|s| s.me.as_deref().unwrap_or("null").to_owned()).unwrap_or_else(|| "null".to_owned()),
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
        "guilds" => with_state(|s| join_json_array(s.guilds.values().map(|v| v.as_ref())))
            .unwrap_or_else(|| "[]".to_owned()),
        "channel" => with_state(|s| s.channels.get(arg1).map_or("null", |(_, v)| v.as_ref()).to_owned())
            .unwrap_or_else(|| "null".to_owned()),
        "channels" => with_state(|s| {
            join_json_array(
                s.channels
                    .values()
                    .filter(|(gid, _)| arg1.is_empty() || gid.as_deref() == Some(arg1))
                    .map(|(_, v)| v.as_ref()),
            )
        })
        .unwrap_or_else(|| "[]".to_owned()),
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
        "messages" => with_state(|s| {
            let limit: usize = arg2.parse().ok().unwrap_or(MAX_MESSAGES_PER_CHANNEL);
            let Some(list) = s.messages.get(arg1) else {
                return "[]".to_owned();
            };
            let skip = list.len().saturating_sub(limit);
            join_json_array(list.iter().skip(skip).map(|(_, v)| v.as_ref()))
        })
        .unwrap_or_else(|| "[]".to_owned()),
        "message" => with_state(|s| {
            s.messages
                .get(arg1)
                .and_then(|list| list.iter().find(|(mid, _)| mid == arg2))
                .map_or("null", |(_, v)| v.as_ref())
                .to_owned()
        })
        .unwrap_or_else(|| "null".to_owned()),
        _ => "null".to_owned(),
    }
}

/// Convenience JSON Value query helper (used by tests and Rust callers).
#[allow(dead_code)]
pub fn query(op: &str, arg1: &str, arg2: &str) -> Value {
    serde_json::from_str(&query_json(op, arg1, arg2)).unwrap_or(Value::Null)
}

/// Applies a partial JSON patch onto a cached message in-place (for `@api/MessageUpdater` parity).
pub fn patch_message(channel_id: &str, message_id: &str, patch: &Value) -> bool {
    let mut updated = false;
    with_state_mut(|state| {
        if let Some(list) = state.messages.get_mut(channel_id) {
            if let Some((_, existing)) = list.iter_mut().find(|(mid, _)| mid == message_id) {
                if let Ok(mut parsed) = serde_json::from_str::<Value>(existing) {
                    if let (Some(dst), Some(src)) = (parsed.as_object_mut(), patch.as_object()) {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                        *existing = compact(&parsed);
                        updated = true;
                    }
                }
            }
        }
    });
    updated
}
