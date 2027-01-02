use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::thread_mutes::{Mute, matches_member};

#[derive(Default)]
pub(super) struct ReadStates {
    channels: HashMap<u64, ChannelReadState>,
    removed_channels: HashSet<u64>,
    removed_guilds: HashSet<u64>,
    pub(super) partial: bool,
}

#[derive(Default)]
struct ChannelReadState {
    guild: Option<u64>,
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    direct: bool,
    latest: u64,
    acked: u64,
    manual_ack: bool,
    mentions: Option<u32>,
    unread: Option<bool>,
    live_mentions: bool,
    live_unread: bool,
    eligible: Option<bool>,
    archived: bool,
    parent: Option<u64>,
    is_thread: bool,
    thread_member: Option<bool>,
    thread_mute: Option<Box<Mute>>,
    thread_only: bool,
    vocal: bool,
    live: bool,
}

impl ChannelReadState {
    fn membership(&mut self, joined: bool) {
        self.is_thread = true;
        self.thread_member = Some(joined);
        self.eligible = Some(joined);
        if !joined {
            self.thread_mute = None;
        }
    }

    fn needs_ack(&self, target: u64) -> bool {
        self.eligible == Some(true)
            && !self.archived
            && target > 0
            && target <= self.latest.max(self.acked)
            && (target > self.acked
                || (target == self.acked && self.mentions.is_some_and(|n| n > 0) && self.latest <= target))
    }

    fn counts(&mut self, data: &Value) {
        if let Some(count) = mention_count(data) {
            self.mentions = Some(count);
            self.live_mentions = true;
        }
        if let Some(unread) = data["unread"].as_bool() {
            self.unread = Some(unread);
            self.live_unread = true;
        }
    }

    fn reset_counts(&mut self) {
        self.unread = None;
        self.mentions = None;
        self.live_mentions = false;
        self.live_unread = false;
    }

    fn advance(&mut self, latest: u64) {
        if latest > self.latest {
            // Initial channel metadata fills in a READY marker. A new message
            // supersedes that marker even if the channel had no latest ID.
            if (self.latest != 0 || self.live) && latest > self.acked {
                self.reset_counts();
            }
            self.latest = latest;
        }
    }

    fn received(&mut self, message: u64, own: bool) {
        self.live = true;
        self.advance(message);
        if !own || message < self.acked {
            return;
        }
        self.acked = message;
        self.manual_ack = false;
        self.mentions = Some(0);
        self.unread = None;
        self.live_mentions = true;
        self.live_unread = true;
    }
}

fn mention_count(data: &Value) -> Option<u32> {
    data["mention_count"].as_u64()?.try_into().ok()
}

fn id(value: &Value) -> Option<u64> {
    value.as_str()?.parse().ok().filter(|&id| id != 0)
}

impl ReadStates {
    pub(super) fn ready(&mut self, data: &Value) {
        self.channels.clear();
        self.removed_channels.clear();
        self.removed_guilds.clear();
        self.partial = data["read_state"]["partial"] == true || data["read_state"].is_null();
        let entries = data["read_state"]
            .as_array()
            .or_else(|| data["read_state"]["entries"].as_array());
        for entry in entries.into_iter().flatten() {
            if entry["read_state_type"].as_u64().unwrap_or(0) == 0
                && let Some(channel) = id(&entry["id"])
            {
                let state = self.channels.entry(channel).or_default();
                state.acked = id(&entry["last_message_id"])
                    .or_else(|| id(&entry["last_acked_id"]))
                    .unwrap_or(0);
                state.counts(entry);
            }
        }
    }

    pub(super) fn channel(&mut self, data: &Value, guild: Option<&str>) {
        self.channel_with_type(data, guild, data["type"].as_u64());
    }

    pub(super) fn channel_with_type(&mut self, data: &Value, guild: Option<&str>, kind: Option<u64>) {
        let Some(channel) = id(&data["id"]) else { return };
        let guild = guild.and_then(|id| id.parse().ok());
        if self.removed_channels.contains(&channel) || guild.is_some_and(|id| self.removed_guilds.contains(&id)) {
            return;
        }
        let state = self.channels.entry(channel).or_default();
        state.guild = guild.or(state.guild);
        #[cfg(any(test, all(windows, target_arch = "x86_64")))]
        if let Some(kind) = kind {
            state.direct = matches!(kind, 1 | 3);
        }
        if let Some(parent) = data.get("parent_id") {
            state.parent = id(parent);
        }
        match kind {
            Some(10..=12) => {
                state.is_thread = true;
                if data.get("member").is_some_and(Value::is_null) {
                    state.membership(false);
                }
                // A passive update can arrive before the channel type is
                // known. Only thread membership can make that row eligible.
                state.eligible = Some(state.thread_member == Some(true));
                if let Some(archived) = data["thread_metadata"]["archived"].as_bool() {
                    state.archived = archived;
                }
            }
            Some(kind) => {
                state.is_thread = false;
                state.thread_member = None;
                state.thread_mute = None;
                state.eligible = Some(matches!(kind, 0..=3 | 5 | 13 | 15 | 16));
                state.thread_only = matches!(kind, 15 | 16);
                state.vocal = matches!(kind, 2 | 13);
            }
            None => {}
        }
        if let Some(latest) = id(&data["last_message_id"]) {
            state.advance(latest);
        }
    }

    pub(super) fn sync_threads(&mut self, data: &Value, me: Option<&str>) {
        let Some(guild) = id(&data["guild_id"]) else { return };
        let Some(threads) = data["threads"].as_array() else {
            return;
        };
        let Some(members) = data["members"].as_array() else {
            return;
        };
        // The list replaces membership in this parent scope. A retained
        // member may have a partial record with no notification fields.
        let joined: HashSet<_> = members
            .iter()
            .filter(|member| matches_member(&member["id"], member, me))
            .filter_map(|member| id(&member["id"]))
            .collect();
        let parents = data["channel_ids"]
            .as_array()
            .map(|ids| ids.iter().filter_map(id).collect::<HashSet<_>>());
        for (&channel, state) in &mut self.channels {
            if state.guild == Some(guild)
                && state.is_thread
                && let Some(parent) = state.parent
                && parents.as_ref().is_none_or(|ids| ids.contains(&parent))
                && !joined.contains(&channel)
            {
                state.membership(false);
            }
        }
        for thread in threads {
            if id(&thread["id"]).is_some_and(|thread| !joined.contains(&thread)) {
                self.joined_thread(&thread["id"], false);
            }
        }
        for member in members {
            self.thread_update(&member["id"], member, me);
        }
    }

    pub(super) fn thread_member(&self, channel: u64) -> Option<bool> {
        self.channels.get(&channel)?.thread_member
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    pub(super) fn channel_owner(&self, channel: u64) -> Option<Option<u64>> {
        let state = self.channels.get(&channel)?;
        // Missing guild data alone cannot identify a DM. A private channel
        // with a conflicting guild must not select either avatar scope.
        (state.direct != state.guild.is_some()).then_some(state.guild)
    }

    pub(super) fn channel_parent(&self, guild: u64, channel: u64) -> Option<Option<u64>> {
        let state = self.channels.get(&channel)?;
        (state.guild == Some(guild)).then_some(state.parent)
    }

    pub(super) fn joined_thread(&mut self, value: &Value, joined: bool) {
        if let Some(channel) = id(value)
            && !self.removed_channels.contains(&channel)
        {
            self.channels.entry(channel).or_default().membership(joined);
        }
    }

    pub(super) fn thread_update(&mut self, thread: &Value, member: &Value, me: Option<&str>) {
        if member.is_null() {
            return self.joined_thread(thread, false);
        }
        let Some(channel) = id(thread) else { return };
        if self.removed_channels.contains(&channel) || !matches_member(thread, member, me) {
            return;
        }
        let state = self.channels.entry(channel).or_default();
        state.membership(true);
        let current = state.thread_mute.as_deref().copied();
        let next = Mute::update(current, member);
        if next != current {
            state.thread_mute = next.map(Box::new);
        }
    }

    pub(super) fn channel_json<'a>(&self, id: &str, raw: &'a str) -> Cow<'a, str> {
        let mute = id
            .parse::<u64>()
            .ok()
            .and_then(|channel| self.channels.get(&channel))
            .and_then(|state| state.thread_mute.as_deref());
        mute.map_or(Cow::Borrowed(raw), |mute| Cow::Owned(mute.include(raw)))
    }

    pub(super) fn channel_updates(&mut self, guild: &str, updates: &Value) {
        let Ok(guild) = guild.parse::<u64>() else { return };
        if self.removed_guilds.contains(&guild) {
            return;
        }
        for update in updates.as_array().into_iter().flatten() {
            let Some(channel) = id(&update["id"]) else { continue };
            if self.removed_channels.contains(&channel) {
                continue;
            }
            let latest = id(&update["last_message_id"]);
            if latest.is_none()
                && (!update["last_message_id"].is_null()
                    || (mention_count(update).is_none() && !update["unread"].is_boolean()))
            {
                continue;
            }
            let state = self.channels.entry(channel).or_default();
            if state.guild.is_some_and(|known| known != guild) || latest.is_some_and(|id| id < state.latest) {
                continue;
            }
            state.guild = Some(guild);
            if let Some(latest) = latest {
                state.advance(latest);
            }
            state.counts(update);
            state.eligible.get_or_insert(true);
        }
    }

    pub(super) fn thread_created(&mut self, data: &Value, own: bool) {
        if data["newly_created"].as_bool() == Some(true)
            && let (Some(parent), Some(thread)) = (id(&data["parent_id"]), id(&data["id"]))
            && let Some(state) = self.channels.get_mut(&parent).filter(|state| state.thread_only)
        {
            state.received(thread, own);
        }
    }

    pub(super) fn remove(&mut self, channel: &str) {
        if let Ok(channel) = channel.parse() {
            self.channels.remove(&channel);
            self.removed_channels.insert(channel);
        }
    }

    pub(super) fn guild_removed(&self, guild: &str) -> bool {
        guild.parse::<u64>().is_ok_and(|id| self.removed_guilds.contains(&id))
    }

    pub(super) fn remove_guild(&mut self, guild: &str) {
        if let Ok(guild) = guild.parse() {
            self.removed_guilds.insert(guild);
            self.channels.retain(|&channel, state| {
                if state.guild != Some(guild) {
                    return true;
                }
                // A later cache read can lack the guild after the channel
                // row has gone but its read-state record is still present.
                self.removed_channels.insert(channel);
                false
            });
        }
    }

    // A delayed REST response also calls channel(). Only the gateway can
    // confirm a reopened DM, a rejoined guild or restored channel access.
    pub(super) fn restore_channel(&mut self, data: &Value) {
        if let Some(channel) = id(&data["id"]) {
            self.removed_channels.remove(&channel);
        }
    }

    pub(super) fn restore_guild(&mut self, data: &Value) {
        let Some(guild) = id(&data["id"]) else { return };
        self.removed_guilds.remove(&guild);
        if self.removed_channels.is_empty() {
            return;
        }
        for field in [
            &data["channels"],
            &data["threads"],
            &data["partial_updates"]["channels"],
            &data["channel_updates"],
        ] {
            for channel in field.as_array().into_iter().flatten() {
                self.restore_channel(channel);
            }
        }
    }

    pub(super) fn message(&mut self, data: &Value, own_message: bool) {
        if let (Some(channel), Some(message)) = (id(&data["channel_id"]), id(&data["id"]))
            && let Some(state) = self.channels.get_mut(&channel)
        {
            state.received(message, own_message);
        }
    }

    pub(super) fn ack(&mut self, data: &Value) {
        if data["ack_type"]
            .as_u64()
            .or_else(|| data["read_state_type"].as_u64())
            .unwrap_or(0)
            == 0
            && let (Some(channel), Some(message)) = (id(&data["channel_id"]), id(&data["message_id"]))
            && !self.removed_channels.contains(&channel)
        {
            let state = self.channels.entry(channel).or_default();
            let manual = data["manual"] == true;
            if message >= state.acked || manual {
                if message != state.acked {
                    state.reset_counts();
                }
                state.manual_ack = manual || (state.manual_ack && message == state.acked);
                state.acked = message;
                state.live_unread |= state.latest != 0;
                state.counts(data);
            }
        }
    }

    pub(super) fn cached_unread_messages(db: &crate::sqlite::Db) -> Option<Vec<[u64; 3]>> {
        db.rows(
            c"WITH bounds AS MATERIALIZED (
                SELECT k AS channel, json_extract(CAST(v AS TEXT), '$.ack_message_id') AS ack,
                    json_extract(CAST(v AS TEXT), '$.last_message_id') AS latest
                FROM read_states
            )
            SELECT b.channel, substr(m.k, 22), b.ack
            FROM bounds b JOIN messages m
              ON m.k > b.channel || ':' || printf('%020d', b.ack)
             AND m.k <= b.channel || ':' || printf('%020d', b.latest)
            WHERE CAST(b.ack AS INTEGER) > 0 AND CAST(b.latest AS INTEGER) > CAST(b.ack AS INTEGER)",
        )
    }
    pub(super) fn cached(user: u64) -> Option<Vec<[u64; 6]>> {
        crate::sqlite::Db::cache(user)?.rows(
            c"WITH guilds AS MATERIALIZED (
                SELECT substr(k, 22) AS channel, substr(k, 1, 20) AS guild FROM channels
            )
            SELECT k,
            json_extract(CAST(v AS TEXT), '$.last_message_id'),
            json_extract(CAST(v AS TEXT), '$.ack_message_id'),
            COALESCE(json_extract(CAST(v AS TEXT), '$.mention_count'), -1),
            guild, COALESCE(json_extract(CAST(v AS TEXT), '$.unread'), -1)
            FROM read_states LEFT JOIN guilds ON channel = k",
        )
    }

    pub(super) fn merge_cache(&mut self, rows: Vec<[u64; 6]>) {
        self.partial = false;
        if rows.is_empty() {
            return;
        }
        // A partial READY includes old last-message IDs even for inaccessible channels.
        for state in self.channels.values_mut() {
            if state.acked == 0 && !state.live && state.mentions.unwrap_or(0) == 0 && state.unread != Some(true) {
                state.latest = 0;
            }
        }
        for [channel, latest, acked, mentions, guild, unread] in rows {
            if self.removed_channels.contains(&channel) || self.removed_guilds.contains(&guild) {
                continue;
            }
            let state = self.channels.entry(channel).or_default();
            if guild != 0 && state.guild.is_some_and(|known| known != guild) {
                continue;
            }
            state.guild = state.guild.or((guild != 0).then_some(guild));
            state.eligible.get_or_insert(true);
            state.advance(latest);
            // Mark Unread moves the marker backwards. A larger cached ID
            // can predate that action, even in a newly requested snapshot.
            if acked > state.acked && !state.manual_ack {
                state.reset_counts();
                state.acked = acked;
            }
            // Only fill missing fields for this exact pair of message IDs.
            // A gateway payload can supply either field independently.
            if acked != state.acked || latest != state.latest {
                continue;
            }
            if !state.live_mentions {
                state.mentions = u32::try_from(mentions).ok();
            }
            if !state.live_unread {
                state.unread = match unread {
                    0 | 1 => Some(unread == 1),
                    _ => None,
                };
            }
        }
    }

    pub(super) fn message_bounds(&self, channel: u64) -> Option<(u64, u64)> {
        let state = self.channels.get(&channel)?;
        (state.eligible == Some(true) && !state.archived && !state.thread_only && state.latest != 0)
            .then_some((state.acked, state.latest))
    }

    pub(super) fn snapshot(&self, channel: u64) -> Option<Value> {
        let state = self.channels.get(&channel)?;
        if state.eligible != Some(true) || state.archived {
            return None;
        }
        // An unread marker and a mention count are independent. Older
        // gateway entries expose only the read and latest message IDs.
        let unread = state
            .unread
            .or_else(|| (state.latest != 0 && state.acked != 0).then_some(state.latest > state.acked));
        let mut snapshot = serde_json::Map::new();
        if let Some(flag) = unread {
            snapshot.insert("unread".into(), Value::Bool(flag));
        }
        if let Some(count) = state.mentions {
            snapshot.insert("mentionCount".into(), count.into());
        }
        (!snapshot.is_empty()).then_some(Value::Object(snapshot))
    }

    pub(super) fn unread(&self, batch: &str) -> String {
        let unread = if batch.is_empty() {
            self.channels
                .iter()
                .filter_map(|(channel, state)| {
                    let target = state.latest.max(state.acked);
                    state.needs_ack(target).then(|| {
                        json!({
                            "channel_id": channel.to_string(),
                            "message_id": target.to_string(),
                            "guild_id": state.guild.map(|guild| guild.to_string()),
                        })
                    })
                })
                .collect()
        } else {
            let mut batch: Vec<Value> = serde_json::from_str(batch).unwrap_or_default();
            batch.retain(|ack| {
                let (Some(channel), Some(target)) = (id(&ack["channel_id"]), id(&ack["message_id"])) else {
                    return false;
                };
                self.channels.get(&channel).is_some_and(|state| state.needs_ack(target))
            });
            batch
        };
        serde_json::to_string(&unread).unwrap_or_else(|_| "[]".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_count_badge_loads_only_messages_between_ack_and_latest() {
        let db = crate::sqlite::Db::open(c":memory:", 2 | 4).unwrap();
        for sql in [
            c"CREATE TABLE read_states(k TEXT PRIMARY KEY, v TEXT)",
            c"CREATE TABLE messages(k TEXT PRIMARY KEY, v TEXT)",
            c"INSERT INTO read_states VALUES ('00000000000000000011','{\"ack_message_id\":\"9\",\"last_message_id\":\"12\"}'),
               ('00000000000000000012','{\"ack_message_id\":\"5\",\"last_message_id\":\"5\",\"mention_count\":4}')",
            c"INSERT INTO messages(k) VALUES ('00000000000000000011:00000000000000000009'),
              ('00000000000000000011:00000000000000000010'),('00000000000000000011:00000000000000000012'),
              ('00000000000000000011:00000000000000000013'),('00000000000000000012:00000000000000000005')",
        ] {
            db.texts(sql, &[]).unwrap();
        }
        let mut rows = ReadStates::cached_unread_messages(&db).unwrap();
        rows.sort_unstable();
        assert_eq!(rows, [[11, 10, 9], [11, 12, 9]]);
    }

    #[test]
    fn opening_positions_follow_acknowledgements_and_skip_forum_parents() {
        let mut states = ReadStates::default();
        states.ready(&json!({"read_state": [{"id":"11","last_message_id":"8"}]}));
        assert_eq!(states.message_bounds(11), None);
        states.channel(&json!({"id":"11","type":0,"last_message_id":"15"}), None);
        assert_eq!(states.message_bounds(11), Some((8, 15)));
        states.ack(&json!({"channel_id":"11","message_id":"14"}));
        states.message(&json!({"channel_id":"11","id":"16"}), false);
        assert_eq!(states.message_bounds(11), Some((14, 16)));
        states.channel(&json!({"id":"12","type":15,"last_message_id":"18"}), None);
        assert_eq!(states.message_bounds(12), None);
    }

    #[test]
    fn backreading_leaves_voice_and_stage_navigation_alone_without_hiding_unreads() {
        for kind in [2, 13] {
            let mut states = ReadStates::default();
            states.channel(&json!({"id":"11","type":kind,"last_message_id":"15"}), Some("90"));
            states.channel(&json!({"id":"11","last_message_id":"16"}), Some("90"));
            assert_eq!(states.message_bounds(11), None);
            assert_eq!(
                serde_json::from_str::<Value>(&states.unread("")).unwrap(),
                json!([{"channel_id":"11","message_id":"16","guild_id":"90"}])
            );
            states.channel(&json!({"id":"11","type":0}), Some("90"));
            assert_eq!(states.message_bounds(11), Some((0, 16)));
        }
    }

    #[test]
    fn cached_channels_keep_their_guild_after_a_partial_ready() {
        let mut states = ReadStates::default();
        states.ready(&json!({ "read_state": { "entries": [], "partial": true } }));
        states.merge_cache(vec![
            [11, 15, 10, 0, 90, 1],
            [12, 16, 10, 0, 0, 1],
            [13, 10, 10, 0, 90, 0],
        ]);

        let mut unread: Vec<Value> = serde_json::from_str(&states.unread("")).unwrap();
        unread.sort_by_key(|ack| id(&ack["channel_id"]));
        assert_eq!(
            unread,
            [
                json!({ "channel_id": "11", "message_id": "15", "guild_id": "90" }),
                json!({ "channel_id": "12", "message_id": "16", "guild_id": null }),
            ]
        );
    }

    #[test]
    fn read_all_preserves_live_mention_counts_when_cache_ack_ids_match() {
        let mut states = ReadStates::default();
        states.ack(&json!({"channel_id":"11","message_id":"100","mention_count":0}));
        states.ack(&json!({"channel_id":"12","message_id":"200","mention_count":1}));
        states.merge_cache(vec![[11, 100, 100, 1, 90, 1], [12, 200, 200, 0, 90, 0]]);
        let snapshot = states.unread("");
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot).unwrap(),
            json!([{"channel_id":"12","message_id":"200","guild_id":"90"}])
        );
        states.message(&json!({"channel_id":"12","id":"201"}), false);
        assert_eq!(states.unread(&snapshot), "[]");
        assert_eq!(
            serde_json::from_str::<Value>(&states.unread("")).unwrap(),
            json!([{"channel_id":"12","message_id":"201","guild_id":"90"}])
        );
    }

    #[test]
    fn input_mention_avatar_distinguishes_dms_from_unresolved_and_conflicting_channels() {
        let mut states = ReadStates::default();
        states.channel(&json!({"id":"10"}), None);
        assert_eq!(states.channel_owner(10), None);
        states.channel(&json!({"id":"10","type":1}), None);
        states.channel(&json!({"id":"11","type":3}), None);
        assert_eq!(states.channel_owner(10), Some(None));
        assert_eq!(states.channel_owner(11), Some(None));
        states.channel(&json!({"id":"12","type":0}), Some("90"));
        assert_eq!(states.channel_owner(12), Some(Some(90)));
        states.channel(&json!({"id":"12","type":1}), None);
        assert_eq!(states.channel_owner(12), None);
        states.remove("10");
        states.channel(&json!({"id":"10","type":1}), None);
        assert_eq!(states.channel_owner(10), None);
        states.ready(&json!({}));
        assert_eq!(states.channel_owner(11), None);
    }

    #[test]
    fn read_all_fills_partial_ready_without_regressing_live_acks() {
        let mut states = ReadStates::default();
        states.channel_updates("1", &json!([{"id":"10","last_message_id":"200"}]));
        states.ack(&json!({"channel_id":"11","message_id":"300"}));
        states.merge_cache(vec![[11, 250, 100, 1, 1, 1], [12, 400, 350, 0, 1, 1]]);
        let snapshot = states.unread("");
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot).unwrap(),
            json!([{"channel_id":"12","message_id":"400","guild_id":"1"}])
        );
        states.ack(&json!({"channel_id":"12","message_id":"401"}));
        assert_eq!(states.unread(&snapshot), "[]");
    }

    #[test]
    fn read_all_cache_cannot_undo_mark_unread() {
        let mut states = ReadStates::default();
        let stale = [11, 200, 200, 0, 90, 0];
        states.merge_cache(vec![stale]);
        states.ack(&json!({"channel_id":"11","message_id":"100","manual":true,"mention_count":2}));
        states.ack(&json!({"channel_id":"11","message_id":"100"}));
        states.merge_cache(vec![stale]);
        assert_eq!(states.message_bounds(11), Some((100, 200)));
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":2})));
        let batch = states.unread("");
        assert_eq!(
            serde_json::from_str::<Value>(&batch).unwrap(),
            json!([{"channel_id":"11","message_id":"200","guild_id":"90"}])
        );
        states.ack(&json!({"channel_id":"11","message_id":"200","mention_count":0}));
        assert_eq!(states.unread(&batch), "[]");
        states.merge_cache(vec![[11, 300, 300, 0, 90, 0]]);
        assert_eq!(states.message_bounds(11), Some((300, 300)));
    }

    #[test]
    fn read_all_cache_does_not_revive_deleted_or_closed_channels() {
        let mut states = ReadStates::default();
        let dm = json!({"id":"11","type":1,"last_message_id":"200"});
        let stale = [11, 200, 100, 2, 0, 1];
        states.merge_cache(vec![stale]);
        let batch = states.unread("");
        states.remove("11");
        states.channel(&dm, None);
        states.ack(&json!({"channel_id":"11","message_id":"101"}));
        states.merge_cache(vec![stale, [12, 200, 100, 3, 91, 1]]);
        assert_eq!(states.unread(&batch), "[]");
        assert_eq!(states.snapshot(11), None);
        assert_eq!(states.snapshot(12), Some(json!({"unread":true,"mentionCount":3})));
        states.restore_channel(&dm);
        states.channel(&dm, None);
        states.merge_cache(vec![stale]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":2})));
        assert_eq!(states.unread(&batch), batch);
    }

    #[test]
    fn read_all_cache_respects_guild_removal_rejoin_and_ready() {
        let mut states = ReadStates::default();
        let channel = json!({"id":"11","type":0,"last_message_id":"200"});
        states.channel(&channel, Some("90"));
        states.remove_guild("90");
        // One stale read state lost its guild join. Another was never
        // hydrated. Neither should reappear while the guild is absent.
        let rows = [[11, 200, 100, 2, 0, 1], [12, 200, 100, 3, 90, 1]];
        states.channel(&channel, Some("90"));
        states.channel_updates("90", &json!([{"id":"12","unread":true}]));
        states.merge_cache(rows.to_vec());
        assert_eq!(states.unread(""), "[]");
        assert_eq!(states.snapshot(11), None);
        assert_eq!(states.snapshot(12), None);
        states.restore_guild(&json!({"id":"90","channels":[channel]}));
        states.channel(&channel, Some("90"));
        states.merge_cache(vec![[11, 200, 100, 9, 91, 1]]);
        assert_eq!(states.snapshot(11), None);
        states.merge_cache(rows.to_vec());
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":2})));
        states.remove_guild("90");
        states.ready(&json!({"read_state":{"partial":true}}));
        states.merge_cache(rows.to_vec());
        assert!(states.snapshot(11).is_some());
        assert!(states.snapshot(12).is_some());
    }

    #[test]
    fn channel_read_state_separates_unknown_counts_from_zero_and_updates_with_acks() {
        let mut states = ReadStates::default();
        states.ready(&json!({"read_state":{"entries":[{"id":"11","last_message_id":"100","mention_count":12}]}}));
        assert_eq!(states.snapshot(11), None);
        states.channel(&json!({"id":"11","type":0,"last_message_id":"102"}), Some("10"));
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":12})));
        states.ack(&json!({"channel_id":"11","message_id":"101"}));
        assert_eq!(states.snapshot(11), Some(json!({"unread":true})));
        states.ack(&json!({"channel_id":"11","message_id":"102","mention_count":0}));
        states.merge_cache(vec![[11, 102, 102, 8, 10, 1]]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":false,"mentionCount":0})));
        states.message(&json!({"channel_id":"11","id":"103"}), false);
        assert_eq!(states.snapshot(11), Some(json!({"unread":true})));
        states.channel_updates("10", &json!([{"id":"11","last_message_id":"103","mention_count":2}]));
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":2})));
        states.message(&json!({"channel_id":"11","id":"104"}), true);
        assert_eq!(states.snapshot(11), Some(json!({"unread":false,"mentionCount":0})));
        states.remove("11");
        assert_eq!(states.snapshot(11), None);
    }

    #[test]
    fn channel_read_state_handles_partial_snapshots_and_account_changes() {
        let mut states = ReadStates::default();
        states.ready(&json!({"read_state":{"partial":true,"entries":[]}}));
        assert!(states.partial);
        states.merge_cache(vec![
            [11, 0, 0, 7, 10, u64::MAX],
            [12, 0, 0, u64::MAX, 10, 0],
            [13, 0, 0, u64::MAX, 10, u64::MAX],
        ]);
        assert!(!states.partial);
        assert_eq!(states.snapshot(11), Some(json!({"mentionCount":7})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":false})));
        assert_eq!(states.snapshot(13), None);
        states.channel(&json!({"id":"11","type":11,"member":null}), Some("10"));
        assert_eq!(states.snapshot(11), None);
        states.ready(&json!({"read_state":[]}));
        assert_eq!(states.snapshot(12), None);
    }

    #[test]
    fn channel_read_state_tracks_partial_archive_changes_and_guild_availability() {
        use crate::api::state::{ingest, query, reset};

        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset();
        let emit = |event: &str, data: Value| ingest(event, &data.to_string());
        let guild = json!({
            "id":"90",
            "threads":[{"id":"11","guild_id":"90","type":12,"parent_id":"10","last_message_id":"102",
                        "thread_metadata":{"archived":false},"member":{"user_id":"7"}}],
            "channel_updates":[{"id":"11","last_message_id":"102","mention_count":3,"unread":true}]
        });
        let batch = r#"[{"channel_id":"11","message_id":"102","guild_id":"90"}]"#;
        let read = || query("channelReadState", "11", "");
        let pending = || query("unreadChannels", batch, "");
        let unread = json!({"unread":true,"mentionCount":3});
        emit("READY", json!({"user":{"id":"7"},"read_state":[],"guilds":[guild]}));
        assert_eq!(read(), unread);
        assert_eq!(pending()[0]["channel_id"], "11");
        emit("THREAD_UPDATE", json!({"id":"11","thread_metadata":{"archived":true}}));
        emit("THREAD_UPDATE", json!({"id":"11","thread_metadata":{"locked":true}}));
        assert_eq!(query("channel", "11", "")["thread_metadata"]["archived"], true);
        assert!(read().is_null());
        assert_eq!(pending(), json!([]));
        emit("THREAD_UPDATE", json!({"id":"11","thread_metadata":{"archived":false}}));
        assert_eq!(read(), unread);
        assert_eq!(pending()[0]["message_id"], "102");
        emit("GUILD_DELETE", json!({"id":"90","unavailable":true}));
        emit(
            "THREAD_UPDATE",
            json!({"id":"11","guild_id":"90","thread_metadata":{"archived":false}}),
        );
        assert!(read().is_null());
        assert_eq!(pending(), json!([]));
        emit("GUILD_CREATE", guild);
        assert_eq!(read(), unread);
        emit("READY", json!({"user":{"id":"8"},"read_state":[],"guilds":[]}));
        assert!(read().is_null());
        assert_eq!(pending(), json!([]));
        reset();
    }

    #[test]
    fn channel_read_state_accepts_independent_updates_before_a_guild_is_opened() {
        let mut states = ReadStates::default();
        states.channel_updates(
            "10",
            &json!([
                {"id":"11","mention_count":3},
                {"id":"12","unread":true},
                {"id":"13","last_message_id":"broken","mention_count":1},
                {"id":"14","mention_count":-1}
            ]),
        );
        assert_eq!(states.snapshot(11), Some(json!({"mentionCount":3})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":true})));
        assert!(!states.channels.contains_key(&13));
        assert!(!states.channels.contains_key(&14));
        states.channel_updates(
            "10",
            &json!([
                {"id":"11","unread":false},
                {"id":"12","last_message_id":"100","mention_count":0}
            ]),
        );
        states.channel_updates("20", &json!([{"id":"11","mention_count":0}]));
        states.channel_updates("10", &json!([{"id":"12","last_message_id":"99","unread":false}]));
        assert_eq!(states.snapshot(11), Some(json!({"mentionCount":3,"unread":false})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":true,"mentionCount":0})));
        let thread = json!({"id":"12","type":11,"parent_id":"14"});
        states.channel(&thread, Some("10"));
        assert_eq!(states.snapshot(12), None);
        states.joined_thread(&thread["id"], true);
        states.channel(&thread, Some("10"));
        assert_eq!(states.snapshot(12), Some(json!({"unread":true,"mentionCount":0})));
        states.remove_guild("10");
        assert_eq!(states.snapshot(11), None);
        assert_eq!(states.snapshot(12), None);
    }

    #[test]
    fn channel_read_state_first_message_supersedes_ready_markers_even_without_a_latest_id() {
        let mut states = ReadStates::default();
        states.ready(&json!({"read_state":[
            {"id":"11","last_message_id":"100","unread":false,"mention_count":0},
            {"id":"12","last_message_id":"100","unread":false,"mention_count":0}
        ]}));
        states.channel(&json!({"id":"11","type":0}), Some("10"));
        states.channel(&json!({"id":"12","type":15}), Some("10"));
        states.message(&json!({"channel_id":"11","id":"101"}), false);
        states.thread_created(&json!({"parent_id":"12","id":"102","newly_created":true}), false);
        assert_eq!(states.snapshot(11), Some(json!({"unread":true})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":true})));
        states.message(&json!({"channel_id":"11","id":"103"}), true);
        states.merge_cache(vec![[11, 103, 103, 8, 10, 1]]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":false,"mentionCount":0})));
    }

    #[test]
    fn channel_read_state_merges_only_independent_cache_fields_at_matching_ids() {
        let mut states = ReadStates::default();
        states.ready(&json!({"read_state":[
            {"id":"11","last_message_id":"100","unread":false},
            {"id":"12","last_message_id":"100","mention_count":3}
        ]}));
        states.channel_updates(
            "10",
            &json!([
                {"id":"11","last_message_id":"102"},
                {"id":"12","last_message_id":"102"}
            ]),
        );
        states.merge_cache(vec![[11, 102, 100, 4, 10, 1], [12, 102, 100, 9, 10, 0]]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":false,"mentionCount":4})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":false,"mentionCount":3})));
        states.merge_cache(vec![[11, 103, 100, 5, 10, 1], [12, 101, 100, 6, 10, 1]]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":true,"mentionCount":5})));
        assert_eq!(states.snapshot(12), Some(json!({"unread":false,"mentionCount":3})));
        states.ack(&json!({"channel_id":"11","message_id":"103"}));
        states.merge_cache(vec![[11, 103, 103, 0, 10, 1]]);
        assert_eq!(states.snapshot(11), Some(json!({"unread":false,"mentionCount":0})));
    }
}
