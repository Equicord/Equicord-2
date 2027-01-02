//! Project guild notification settings at ingestion. Looking up a single
//! server never needs to send channel overrides or other servers to JS.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::thread_mutes::Mute;

#[derive(Default)]
pub(super) struct GuildSettings {
    pub(super) raw: Option<Box<str>>,
    unavailable: bool,
    default_level: Option<u8>,
    messages: Messages,
    muted: Option<Mute>,
    channel_mutes: Option<HashMap<u64, Option<Mute>>>,
    suppress_everyone: Option<bool>,
    suppress_roles: Option<bool>,
}

#[derive(Default)]
enum Messages {
    #[default]
    Inherit,
    Explicit(Option<u8>),
}

fn level(value: &Value) -> Option<u8> {
    value.as_u64().filter(|number| *number <= 2).map(|number| number as u8)
}

impl GuildSettings {
    pub(super) fn guild(&mut self, unavailable: bool, default: Option<&Value>) {
        self.unavailable = unavailable;
        if let Some(default) = default {
            self.default_level = level(default);
        }
    }

    pub(super) fn update(&mut self, settings: &Value) {
        if let Some(messages) = settings.get("message_notifications") {
            self.messages = match messages {
                Value::Null => Messages::Inherit,
                _ => Messages::Explicit(level(messages)),
            };
        }
        self.muted = Mute::update(self.muted, settings);
        if let Some(overrides) = settings.get("channel_overrides") {
            // An override list replaces the previous list. An update to a
            // retained entry can omit its mute flag or timer.
            self.channel_mutes = overrides.as_array().map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let channel = entry["channel_id"].as_str()?.parse::<u64>().ok()?;
                        let previous = self
                            .channel_mutes
                            .as_ref()
                            .and_then(|mutes| mutes.get(&channel))
                            .copied()
                            .flatten();
                        Some((channel, Mute::update(previous, entry)))
                    })
                    .collect()
            });
        }
        if let Some(value) = settings.get("suppress_everyone") {
            self.suppress_everyone = value.as_bool();
        }
        if let Some(value) = settings.get("suppress_roles") {
            self.suppress_roles = value.as_bool();
        }
    }

    pub(super) fn channel_muted(&self, channel: u64, parent: Option<u64>) -> Option<bool> {
        if self.unavailable {
            return None;
        }
        // Phoenix checks the guild, channel and immediate parent. An explicit
        // unmute on the child cannot cancel a still-active parent mute.
        let active = |id| {
            let mutes = self.channel_mutes.as_ref()?;
            mutes.get(&id).copied().unwrap_or(Some(Mute::Off)).map(Mute::active)
        };
        let checks = [
            self.muted.map(Mute::active),
            active(channel),
            parent.map_or(Some(false), active),
        ];
        if checks.contains(&Some(true)) {
            return Some(true);
        }
        (!checks.contains(&None)).then_some(false)
    }

    pub(super) fn notifications(&self) -> Option<String> {
        if self.unavailable {
            return None;
        }
        // The guild notification preset reads the guild default only
        // when the user's override is absent. Unknown levels stay unknown.
        let level = match self.messages {
            Messages::Inherit => self.default_level,
            Messages::Explicit(level) => level,
        };
        let mut out = json!({});
        if let Some(level) = level {
            out["messageNotifications"] = json!(level);
        }
        for (key, value) in [
            ("muted", self.muted.map(Mute::active)),
            ("suppressEveryone", self.suppress_everyone),
            ("suppressRoles", self.suppress_roles),
        ] {
            if let Some(value) = value {
                out[key] = json!(value);
            }
        }
        out.as_object()
            .is_some_and(|fields| !fields.is_empty())
            .then(|| out.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::state::{ingest, query, reset};

    fn emit(event: &str, data: Value) {
        ingest(event, &data.to_string());
    }

    #[test]
    fn channel_mutes_combine_guild_child_and_immediate_parent_with_independent_expiry() {
        let mut settings = GuildSettings::default();
        assert_eq!(settings.channel_muted(11, None), None);
        settings.update(&json!({
            "muted":false,
            "channel_overrides":[
                {"channel_id":"10","muted":true,"mute_config":{"end_time":"2090-01-01T00:00:00Z"}},
                {"channel_id":"11","muted":false},
                {"channel_id":"12","muted":true,"mute_config":{"end_time":"2000-01-01T00:00:00Z"}},
                {"channel_id":"13","muted":true,"mute_config":{"end_time":"invalid"}}
            ]
        }));
        assert_eq!(settings.channel_muted(11, Some(10)), Some(true));
        assert_eq!(settings.channel_muted(11, None), Some(false));
        assert_eq!(settings.channel_muted(12, Some(11)), Some(false));
        assert_eq!(settings.channel_muted(13, None), None);
        assert_eq!(settings.channel_muted(13, Some(10)), Some(true));
        settings.update(&json!({"suppress_everyone":true}));
        assert_eq!(settings.channel_muted(11, Some(10)), Some(true));
        settings.update(&json!({"channel_overrides":[{"channel_id":"10","message_notifications":1}]}));
        assert_eq!(settings.channel_muted(11, Some(10)), Some(true));
        assert_eq!(settings.channel_muted(13, None), Some(false));
        settings.update(&json!({"channel_overrides":[]}));
        assert_eq!(settings.channel_muted(11, Some(10)), Some(false));
        settings.update(&json!({"muted":true,"channel_overrides":[{"channel_id":"11","muted":false}]}));
        assert_eq!(settings.channel_muted(11, Some(10)), Some(true));
        settings.guild(true, None);
        assert_eq!(settings.channel_muted(11, Some(10)), None);
    }

    #[test]
    fn guild_notifications_distinguish_defaults_and_overrides_without_synthesizing_settings() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset();
        let read = |id| query("guildNotificationSettings", id, "");
        emit(
            "READY",
            json!({
                "user":{"id":"42"},
                "guilds":[
                    {"id":"20","properties":{"default_message_notifications":0}},
                    {"id":"21","default_message_notifications":1},
                    {"id":"22"}
                ],
                "user_guild_settings":{"entries":[
                    {"guild_id":"20","message_notifications":2,"suppress_roles":true,
                     "channel_overrides":[{"channel_id":"90","muted":false}]},
                    {"guild_id":null,"channel_overrides":[]}
                ]}
            }),
        );
        assert_eq!(read("20"), json!({"messageNotifications":2,"suppressRoles":true}));
        assert_eq!(read("21"), json!({"messageNotifications":1}));
        assert_eq!(read("22"), Value::Null);
        assert_eq!(read("@me"), Value::Null);
        assert_eq!(query("guildSettings", "", "").as_array().unwrap().len(), 2);
        emit("GUILD_UPDATE", json!({"id":"20","default_message_notifications":1}));
        assert_eq!(read("20")["messageNotifications"], 2);
        emit(
            "USER_GUILD_SETTINGS_UPDATE",
            json!({"guild_id":"20","message_notifications":null,"suppress_everyone":false}),
        );
        assert_eq!(
            read("20"),
            json!({"messageNotifications":1,"suppressEveryone":false,"suppressRoles":true})
        );
        emit(
            "USER_GUILD_SETTINGS_UPDATE",
            json!({"guild_id":"20","message_notifications":99}),
        );
        assert_eq!(read("20"), json!({"suppressEveryone":false,"suppressRoles":true}));
        reset();
    }

    #[test]
    fn guild_notifications_expire_timed_mutes_and_forget_inaccessible_guilds_and_accounts() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset();
        let read = || query("guildNotificationSettings", "20", "");
        emit(
            "READY",
            json!({
                "user":{"id":"42"}, "guilds":[{"id":"20","unavailable":true}],
                "user_guild_settings":[{"guild_id":"20","muted":true,"mute_config":{"end_time":"2090-01-01T00:00:00Z"}}]
            }),
        );
        assert_eq!(read(), Value::Null);
        emit("GUILD_CREATE", json!({"id":"20"}));
        assert_eq!(read(), json!({"muted":true}));
        emit(
            "USER_GUILD_SETTINGS_UPDATE",
            json!({"guild_id":"20","mute_config":{"end_time":"2000-01-01T00:00:00Z"}}),
        );
        assert_eq!(read(), json!({"muted":false}));
        emit(
            "USER_GUILD_SETTINGS_UPDATE",
            json!({"guild_id":"20","mute_config":null}),
        );
        assert_eq!(read(), json!({"muted":true}));
        emit("GUILD_DELETE", json!({"id":"20","unavailable":true}));
        emit("GUILD_UPDATE", json!({"id":"20","default_message_notifications":1}));
        assert_eq!(read(), Value::Null);
        emit("GUILD_CREATE", json!({"id":"20"}));
        assert_eq!(read(), json!({"muted":true}));
        emit("GUILD_DELETE", json!({"id":"20"}));
        emit("USER_GUILD_SETTINGS_UPDATE", json!({"guild_id":"20","muted":true}));
        emit("GUILD_UPDATE", json!({"id":"20","default_message_notifications":0}));
        assert_eq!(read(), Value::Null);
        emit("GUILD_CREATE", json!({"id":"20"}));
        assert_eq!(read(), Value::Null);
        emit("USER_GUILD_SETTINGS_UPDATE", json!({"guild_id":"20","muted":false}));
        assert_eq!(read(), json!({"muted":false}));
        emit("READY", json!({"user":{"id":"43"},"guilds":[{"id":"20"}]}));
        assert_eq!(read(), Value::Null);
        reset();
    }
}
