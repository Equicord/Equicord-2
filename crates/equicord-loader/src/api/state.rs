// Shared live Discord client state populated once in Rust from inbound Gateway events,
// mirroring original Equicord's core stores (UserStore, GuildStore, ChannelStore,
// RelationshipStore, VoiceStateStore, PresenceStore, MessageStore) without every plugin
// re-parsing multi-megabyte READY payloads in JS.

use std::collections::{HashMap, VecDeque};
use std::sync::RwLock;

use serde_json::{json, Value};

const MAX_CHANNELS_TRACKED: usize = 200;
const MAX_MESSAGES_PER_CHANNEL: usize = 50;

#[derive(Default)]
struct ClientState {
    me: Option<Value>,
    status: String,
    self_activities: Vec<Value>,
    users: HashMap<String, Value>,
    guilds: HashMap<String, Value>,
    channels: HashMap<String, Value>,
    relationships: HashMap<String, Value>,
    voice_states: HashMap<String, Value>,
    presences: HashMap<String, Value>,
    messages: HashMap<String, VecDeque<Value>>,
    message_channel_order: VecDeque<String>,
}

static STATE: RwLock<Option<ClientState>> = RwLock::new(None);

fn with_state_mut(f: impl FnOnce(&mut ClientState)) {
    if let Ok(mut guard) = STATE.write() {
        let state = guard.get_or_insert_with(|| ClientState {
            status: "online".to_owned(),
            ..ClientState::default()
        });
        f(state);
    }
}

fn with_state<R>(f: impl FnOnce(&ClientState) -> R) -> Option<R> {
    let guard = STATE.read().ok()?;
    guard.as_ref().map(f)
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
    state.users.insert(id.to_owned(), user.clone());
}

fn record_channel(state: &mut ClientState, ch: &Value, guild_id: Option<&str>) {
    let Some(id) = ch.get("id").and_then(Value::as_str) else {
        return;
    };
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
    if let Some(gid) = guild_id.or_else(|| ch.get("guild_id").and_then(Value::as_str)) {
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
    state.channels.insert(id.to_owned(), entry);
}

fn record_guild(state: &mut ClientState, guild: &Value) {
    let Some(gid) = guild.get("id").and_then(Value::as_str) else {
        return;
    };
    let mut channel_ids = Vec::new();
    if let Some(channels) = guild.get("channels").and_then(Value::as_array) {
        for ch in channels {
            if let Some(cid) = ch.get("id").and_then(Value::as_str) {
                channel_ids.push(Value::String(cid.to_owned()));
            }
            record_channel(state, ch, Some(gid));
        }
    }
    if let Some(members) = guild.get("members").and_then(Value::as_array) {
        for m in members {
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
            .cloned()
    };
    let summary = json!({
        "id": gid,
        "name": field("name").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
        "icon": field("icon").unwrap_or(Value::Null),
        "owner_id": field("owner_id").unwrap_or(Value::Null),
        "features": field("features").unwrap_or_else(|| json!([])),
        "roles": guild.get("roles").cloned().unwrap_or_else(|| json!([])),
        "emojis": guild.get("emojis").cloned().unwrap_or_else(|| json!([])),
        "stickers": guild.get("stickers").cloned().unwrap_or_else(|| json!([])),
        "members": guild.get("members").cloned().unwrap_or_else(|| json!([])),
        "member_count": guild.get("member_count").cloned().unwrap_or(Value::Null),
        "channel_ids": channel_ids,
    });
    state.guilds.insert(gid.to_owned(), summary);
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
        state.voice_states.insert(uid.to_owned(), entry);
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
    if state
        .me
        .as_ref()
        .and_then(|me| me.get("id"))
        .and_then(Value::as_str)
        == Some(uid)
    {
        if let Some(status) = p.get("status").and_then(Value::as_str) {
            state.status = status.to_owned();
        }
        if let Some(acts) = p.get("activities").and_then(Value::as_array) {
            state.self_activities = acts.clone();
        }
    }
    state.presences.insert(uid.to_owned(), entry);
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
    let list = state.messages.entry(ch.to_owned()).or_default();
    if let Some(existing) = list.iter_mut().find(|m| m.get("id").and_then(Value::as_str) == Some(id)) {
        *existing = msg.clone();
    } else {
        if list.len() >= MAX_MESSAGES_PER_CHANNEL {
            list.pop_front();
        }
        list.push_back(msg.clone());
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
            state.guilds.clear();
            state.channels.clear();
            state.relationships.clear();
            state.voice_states.clear();
            state.presences.clear();
            if let Some(user) = data.get("user") {
                state.me = Some(user.clone());
                record_user(state, user);
            }
            if let Some(sessions) = data.get("sessions").and_then(Value::as_array) {
                if let Some(first) = sessions.first() {
                    if let Some(s) = first.get("status").and_then(Value::as_str) {
                        state.status = s.to_owned();
                    }
                    if let Some(acts) = first.get("activities").and_then(Value::as_array) {
                        state.self_activities = acts.clone();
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
                        state.relationships.insert(id.to_owned(), r.clone());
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
            state.me = Some(data.clone());
            record_user(state, &data);
        }
        "SESSIONS_REPLACE" => {
            if let Some(first) = data.as_array().and_then(|arr| arr.first()) {
                if let Some(s) = first.get("status").and_then(Value::as_str) {
                    state.status = s.to_owned();
                }
                if let Some(acts) = first.get("activities").and_then(Value::as_array) {
                    state.self_activities = acts.clone();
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
                state.relationships.insert(id.to_owned(), data);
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
                    if let Some(existing) = list.iter_mut().find(|m| m.get("id").and_then(Value::as_str) == Some(id)) {
                        if let (Some(dst), Some(src)) = (existing.as_object_mut(), data.as_object()) {
                            for (k, v) in src {
                                dst.insert(k.clone(), v.clone());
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
                    list.retain(|m| m.get("id").and_then(Value::as_str) != Some(id));
                }
            }
        }
        "MESSAGE_DELETE_BULK" => {
            if let (Some(ch), Some(ids)) = (
                data.get("channel_id").and_then(Value::as_str),
                data.get("ids").and_then(Value::as_array),
            ) {
                if let Some(list) = state.messages.get_mut(ch) {
                    list.retain(|m| {
                        let mid = m.get("id").and_then(Value::as_str).unwrap_or("");
                        !ids.iter().any(|x| x.as_str() == Some(mid))
                    });
                }
            }
        }
        _ => {}
    });
}

/// Fast synchronous JSON query interface called from QuickJS (`equicord.stores.*`).
pub fn query(op: &str, arg1: &str, arg2: &str) -> Value {
    match op {
        "me" => with_state(|s| s.me.clone().unwrap_or(Value::Null)).unwrap_or(Value::Null),
        "status" => with_state(|s| {
            json!({
                "status": s.status,
                "activities": s.self_activities,
            })
        })
        .unwrap_or_else(|| json!({ "status": "online", "activities": [] })),
        "user" => {
            if let Some(Some(user)) = with_state(|s| s.users.get(arg1).cloned()) {
                return user;
            }
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(user) = arg1.parse().ok().and_then(crate::api::users::get) {
                return user;
            }
            Value::Null
        }
        "guild" => with_state(|s| s.guilds.get(arg1).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null),
        "guilds" => with_state(|s| Value::Array(s.guilds.values().cloned().collect())).unwrap_or_else(|| json!([])),
        "channel" => with_state(|s| s.channels.get(arg1).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null),
        "channels" => with_state(|s| {
            let list: Vec<Value> = s
                .channels
                .values()
                .filter(|ch| arg1.is_empty() || ch.get("guild_id").and_then(Value::as_str) == Some(arg1))
                .cloned()
                .collect();
            Value::Array(list)
        })
        .unwrap_or_else(|| json!([])),
        "relationship" => {
            with_state(|s| s.relationships.get(arg1).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null)
        }
        "relationships" => with_state(|s| {
            let want_type: Option<u64> = if arg1.is_empty() { None } else { arg1.parse().ok() };
            let list: Vec<Value> = s
                .relationships
                .values()
                .filter(|r| want_type.is_none_or(|t| r.get("type").and_then(Value::as_u64) == Some(t)))
                .cloned()
                .collect();
            Value::Array(list)
        })
        .unwrap_or_else(|| json!([])),
        "voiceState" => {
            with_state(|s| s.voice_states.get(arg1).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null)
        }
        "voiceChannelUsers" => with_state(|s| {
            let list: Vec<Value> = s
                .voice_states
                .values()
                .filter(|vs| vs.get("channel_id").and_then(Value::as_str) == Some(arg1))
                .cloned()
                .collect();
            Value::Array(list)
        })
        .unwrap_or_else(|| json!([])),
        "presence" => with_state(|s| s.presences.get(arg1).cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null),
        "messages" => with_state(|s| {
            let limit: usize = arg2.parse().ok().unwrap_or(MAX_MESSAGES_PER_CHANNEL);
            let Some(list) = s.messages.get(arg1) else {
                return json!([]);
            };
            let skip = list.len().saturating_sub(limit);
            Value::Array(list.iter().skip(skip).cloned().collect())
        })
        .unwrap_or_else(|| json!([])),
        "message" => with_state(|s| {
            s.messages
                .get(arg1)
                .and_then(|list| list.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(arg2)))
                .cloned()
                .unwrap_or(Value::Null)
        })
        .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// Applies a partial JSON patch onto a cached message in-place (for `@api/MessageUpdater` parity).
pub fn patch_message(channel_id: &str, message_id: &str, patch: &Value) -> bool {
    let mut updated = false;
    with_state_mut(|state| {
        if let Some(list) = state.messages.get_mut(channel_id) {
            if let Some(existing) = list
                .iter_mut()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(message_id))
            {
                if let (Some(dst), Some(src)) = (existing.as_object_mut(), patch.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                    updated = true;
                }
            }
        }
    });
    updated
}
