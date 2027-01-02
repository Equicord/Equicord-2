//! ThreadMember contains the current account's own notification settings.
//! Project only the mute fields and evaluate timed mutes at the point of use.

use jiff::Timestamp;
use serde_json::{Value, json};

pub(super) fn matches_member(thread: &Value, member: &Value, me: Option<&str>) -> bool {
    member.is_object()
        && member.get("id").is_none_or(|id| id == thread)
        && member.get("user_id").is_none_or(|user| me.is_some_and(|me| user == me))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mute {
    Off,
    On,
    Until(Timestamp),
}

impl Mute {
    pub(super) fn active(self) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Until(end) => end > Timestamp::now(),
        }
    }

    pub(super) fn update(previous: Option<Self>, member: &Value) -> Option<Self> {
        let enabled = member["muted"].as_bool();
        if enabled == Some(false) {
            return Some(Self::Off);
        }
        if enabled.is_none() && matches!(previous, None | Some(Self::Off)) {
            return previous;
        }
        let active = previous.filter(|value| *value != Self::Off).unwrap_or(Self::On);
        let Some(config) = member.get("mute_config") else {
            return Some(active);
        };
        if config.is_null() {
            return Some(Self::On);
        }
        match config.get("end_time") {
            None => Some(active),
            Some(Value::Null) => Some(Self::On),
            Some(end) => end.as_str()?.parse().ok().map(Self::Until),
        }
    }

    pub(super) fn include(self, raw: &str) -> String {
        // The cached channel is a compact object with an ID. Avoid parsing
        // and serializing its permission overrides again on every query.
        let Some(fields) = raw.strip_suffix('}') else {
            return raw.to_owned();
        };
        let mut member = json!({"muted":self.active()});
        if let Self::Until(end) = self {
            member["mute_config"] = json!({"end_time":end.to_string()});
        }
        format!("{fields},\"member\":{member}}}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::state::{ingest, query, reset};

    fn emit(event: &str, data: Value) {
        ingest(event, &data.to_string());
    }

    fn member() -> Value {
        let channel = query("channel", "11", "");
        let channels = query("channels", "90", "");
        let thread = channels
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "11")
            .unwrap();
        assert_eq!(thread, &channel);
        channel["member"].clone()
    }

    #[test]
    fn thread_mutes_expose_only_the_current_member_and_expire_on_read() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset();
        emit(
            "READY",
            json!({
                "user":{"id":"7"},
                "guilds":[{"id":"90","threads":[
                    {"id":"11","type":12,"parent_id":"20","member":{
                        "user_id":"7","flags":5,"muted":true,"mute_config":{"end_time":"2090-01-01T00:00:00Z","other":1}
                    }},
                    {"id":"12","type":12,"parent_id":"20","member":{"user_id":"8","muted":true}}
                ]}]
            }),
        );
        let active = json!({"muted":true,"mute_config":{"end_time":"2090-01-01T00:00:00Z"}});
        assert_eq!(member(), active);
        assert!(query("channel", "12", "")["member"].is_null());
        assert!(query("threadMember", "12", "").is_null());
        emit("THREAD_UPDATE", json!({"id":"11","name":"renamed"}));
        emit("THREAD_MEMBER_UPDATE", json!({"id":"11","user_id":"7","flags":3}));
        emit("THREAD_MEMBER_UPDATE", json!({"id":"11","user_id":"8","muted":false}));
        emit(
            "THREAD_UPDATE",
            json!({"id":"11","type":12,"member":{"id":"12","muted":false}}),
        );
        assert_eq!(member(), active);
        emit(
            "THREAD_MEMBER_UPDATE",
            json!({"id":"11","mute_config":{"end_time":"2000-01-01T00:00:00Z"}}),
        );
        assert_eq!(member()["muted"], false);
        emit(
            "THREAD_MEMBER_UPDATE",
            json!({"id":"11","muted":true,"mute_config":null}),
        );
        assert_eq!(member(), json!({"muted":true}));
        emit("THREAD_MEMBER_UPDATE", json!({"id":"11","muted":false}));
        assert_eq!(member(), json!({"muted":false}));
        emit(
            "THREAD_MEMBER_UPDATE",
            json!({"id":"11","muted":true,"mute_config":{"end_time":"bad"}}),
        );
        assert!(member().is_null());
        reset();
    }

    #[test]
    fn thread_mutes_follow_membership_sync_removal_and_account_changes() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset();
        let thread = json!({"id":"11","type":12,"parent_id":"20","guild_id":"90"});
        emit("READY", json!({"user":{"id":"7"}}));
        emit("THREAD_MEMBER_UPDATE", json!({"id":"11","muted":true}));
        emit("THREAD_CREATE", thread.clone());
        assert_eq!(member()["muted"], true);
        let sync = |parent: &str, members: Value| {
            emit(
                "THREAD_LIST_SYNC",
                json!({"guild_id":"90","channel_ids":[parent],"threads":[],"members":members}),
            );
        };
        sync("21", json!([]));
        sync("20", json!([{"id":"11","flags":2}]));
        assert_eq!(member()["muted"], true);
        emit("THREAD_MEMBERS_UPDATE", json!({"id":"11","removed_member_ids":["7"]}));
        assert!(member().is_null());
        assert_eq!(query("threadMember", "11", ""), false);
        emit(
            "THREAD_MEMBERS_UPDATE",
            json!({"id":"11","added_members":[
                {"user_id":"8","muted":false},{"user_id":"7","muted":true}
            ]}),
        );
        assert_eq!(member()["muted"], true);
        sync("20", json!([]));
        assert!(member().is_null());
        sync("20", json!([{"id":"11","user_id":"7","muted":false}]));
        assert_eq!(member()["muted"], false);
        emit("THREAD_UPDATE", json!({"id":"11","member":null}));
        assert!(member().is_null());
        emit("THREAD_MEMBER_UPDATE", json!({"id":"11","muted":true}));
        assert_eq!(member()["muted"], true);
        emit(
            "READY",
            json!({"user":{"id":"8"},"guilds":[{"id":"90","threads":[thread]}]}),
        );
        assert!(member().is_null());
        reset();
    }
}
