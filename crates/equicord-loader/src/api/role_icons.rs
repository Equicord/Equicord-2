//! A guild's icon-bearing roles, built alongside its cached role list.
//! Native text layout never parses a guild or accepts a supplied URL.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::plugin_api::extensions::is_snowflake;

#[derive(Default)]
pub(super) struct RoleIcons(HashMap<u64, HashMap<u64, Arc<str>>>);

pub(super) fn id(raw: &str) -> Option<u64> {
    if raw.starts_with(['+', '0']) {
        return None;
    }
    raw.parse().ok().filter(|&n| is_snowflake(n))
}

fn url(role: u64, data: &Value) -> Option<Arc<str>> {
    let hash = data["icon"].as_str()?;
    let hex = hash.strip_prefix("a_").unwrap_or(hash);
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Arc::from(format!(
        "https://cdn.discordapp.com/role-icons/{role}/{hash}.webp?size=24&quality=lossless"
    )))
}

impl RoleIcons {
    pub(super) fn get(&self, guild: u64, role: u64) -> Option<Arc<str>> {
        self.0.get(&guild)?.get(&role).cloned()
    }

    pub(super) fn replace(&mut self, guild: &str, roles: &Value) {
        let Some(guild) = id(guild) else { return };
        self.0.remove(&guild);
        let Some(roles) = roles.as_array() else { return };
        for role in roles {
            if let Some(key) = role["id"].as_str().and_then(id)
                && let Some(icon) = url(key, role)
            {
                self.0.entry(guild).or_default().insert(key, icon);
            }
        }
    }

    pub(super) fn update(&mut self, guild: &str, role: &Value) {
        let (Some(guild), Some(key)) = (id(guild), role["id"].as_str().and_then(id)) else {
            return;
        };
        match url(key, role) {
            Some(icon) => {
                self.0.entry(guild).or_default().insert(key, icon);
            }
            None => self.remove_key(guild, key),
        }
    }

    fn remove_key(&mut self, guild: u64, key: u64) {
        if let Some(icons) = self.0.get_mut(&guild) {
            icons.remove(&key);
            if icons.is_empty() {
                self.0.remove(&guild);
            }
        }
    }

    pub(super) fn remove(&mut self, guild: &str, role: &str) {
        if let (Some(guild), Some(role)) = (id(guild), id(role)) {
            self.remove_key(guild, role);
        }
    }

    pub(super) fn remove_guild(&mut self, guild: &str) {
        if let Some(guild) = id(guild) {
            self.0.remove(&guild);
        }
    }
}

#[test]
fn role_mention_icon_metadata_tracks_guild_and_role_lifetimes() {
    use serde_json::json;

    let mut icons = RoleIcons::default();
    let guild = 123456789012345671u64;
    let role = guild + 1;
    let server = guild.to_string();
    let other = (guild + 2).to_string();
    let key = role.to_string();
    let hash = "0123456789abcdef0123456789abcdef";
    let valid = json!({"id":key,"icon":hash});
    icons.replace(&server, &json!([valid, {"id":other,"icon":null}]));
    assert_eq!(icons.0[&guild].len(), 1);
    assert_eq!(
        icons.get(guild, role).as_deref(),
        Some(
            "https://cdn.discordapp.com/role-icons/123456789012345672/0123456789abcdef0123456789abcdef.webp?size=24&quality=lossless"
        )
    );
    assert!(icons.get(guild + 2, role).is_none());
    icons.update(&other, &valid);
    icons.update(&server, &json!({"id":key,"icon":format!("a_{hash}")}));
    assert!(icons.get(guild, role).unwrap().contains("/a_012345"));
    icons.remove(&server, &key);
    assert!(!icons.0.contains_key(&guild));
    assert!(icons.get(guild + 2, role).is_some());
    icons.remove_guild(&other);
    assert!(icons.0.is_empty());
    for bad in [
        "",
        "a_",
        "../icon",
        "0123456789abcdef0123456789abcde/",
        "https://cdn.discordapp.com/a.png",
    ] {
        icons.update(&server, &valid);
        icons.update(&server, &json!({"id":key,"icon":bad}));
        assert!(icons.0.is_empty());
    }
    icons.update(&server, &valid);
    icons.replace(
        &server,
        &json!([{"id":"1","icon":hash}, {"id":format!("0{key}"),"icon":hash}]),
    );
    assert!(icons.0.is_empty());
}
