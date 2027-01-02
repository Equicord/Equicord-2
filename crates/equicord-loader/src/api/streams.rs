//! Go Live stream state. Voice states say who is sharing. STREAM_CREATE,
//! STREAM_UPDATE and STREAM_DELETE only arrive for streams this session shares
//! or watches, so their viewers, pause flag and region are optional details.

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StreamKey<'a> {
    pub(crate) guild: Option<&'a str>,
    pub(crate) channel: &'a str,
    pub(crate) owner: &'a str,
}

// Discord IDs are decimal snowflakes. Plugins and tests may use other plain
// identifiers, but never a separator, which would make the key ambiguous.
fn id(part: &str) -> Option<&str> {
    (!part.is_empty()
        && part.len() <= 32
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then_some(part)
}

pub(crate) fn parse(key: &str) -> Option<StreamKey<'_>> {
    let parts: Vec<&str> = key.split(':').collect();
    match parts[..] {
        ["guild", guild, channel, owner] => Some(StreamKey {
            guild: Some(id(guild)?),
            channel: id(channel)?,
            owner: id(owner)?,
        }),
        ["call", channel, owner] => Some(StreamKey {
            guild: None,
            channel: id(channel)?,
            owner: id(owner)?,
        }),
        _ => None,
    }
}

pub(crate) fn key(guild: Option<&str>, channel: &str, owner: &str) -> String {
    match guild {
        Some(guild) => format!("guild:{guild}:{channel}:{owner}"),
        None => format!("call:{channel}:{owner}"),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Details {
    viewers: Option<Vec<String>>,
    paused: Option<bool>,
    region: Option<String>,
}

impl Details {
    // An update can omit fields. Keep the last value of each field it omits.
    pub(crate) fn merge(&mut self, data: &Value) {
        if let Some(viewers) = data["viewer_ids"].as_array() {
            let mut ids = Vec::new();
            for viewer in viewers {
                let viewer = match viewer {
                    Value::String(text) => text.clone(),
                    Value::Number(number) => number.to_string(),
                    _ => continue,
                };
                if id(&viewer).is_some() && !ids.contains(&viewer) {
                    ids.push(viewer);
                }
            }
            self.viewers = Some(ids);
        }
        if let Some(paused) = data["paused"].as_bool() {
            self.paused = Some(paused);
        }
        match &data["region"] {
            Value::String(region) => self.region = Some(region.clone()),
            Value::Null if data.get("region").is_some() => self.region = None,
            _ => {}
        }
    }
}

/// The plugin-facing shape. Fields this session has not observed are null.
pub(crate) fn describe(stream: &str, details: Option<&Details>) -> Option<Value> {
    let parsed = parse(stream)?;
    Some(json!({
        "streamKey": stream,
        "kind": if parsed.guild.is_some() { "guild" } else { "call" },
        "guildId": parsed.guild,
        "channelId": parsed.channel,
        "ownerId": parsed.owner,
        "viewerIds": details.and_then(|d| d.viewers.as_ref()),
        "paused": details.and_then(|d| d.paused),
        "region": details.and_then(|d| d.region.as_ref()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_keys_round_trip_and_reject_ambiguous_parts() {
        let guild = parse("guild:1:2:3").unwrap();
        assert_eq!(
            guild,
            StreamKey {
                guild: Some("1"),
                channel: "2",
                owner: "3"
            }
        );
        assert_eq!(key(guild.guild, guild.channel, guild.owner), "guild:1:2:3");
        let call = parse("call:20:30").unwrap();
        assert_eq!(call.guild, None);
        assert_eq!(key(None, call.channel, call.owner), "call:20:30");
        for bad in [
            "",
            "guild:1:2",
            "call:1:2:3",
            "guild::2:3",
            "call:1:",
            "stream:1:2",
            "guild:1:2:3:4",
            "call:1 :2",
            "call:1:2\n",
            "call:123456789012345678901234567890123:1",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn stream_details_merge_partial_updates_and_filter_viewers() {
        let mut details = Details::default();
        details.merge(&json!({"viewer_ids": ["5", 6, "5", "bad id", null], "paused": false, "region": "us-east"}));
        assert_eq!(
            describe("guild:1:2:3", Some(&details)).unwrap(),
            json!({"streamKey":"guild:1:2:3","kind":"guild","guildId":"1","channelId":"2","ownerId":"3",
                "viewerIds":["5","6"],"paused":false,"region":"us-east"})
        );
        details.merge(&json!({"paused": true}));
        assert_eq!(details.viewers.as_deref(), Some(&["5".to_owned(), "6".to_owned()][..]));
        assert_eq!(details.paused, Some(true));
        assert_eq!(details.region.as_deref(), Some("us-east"));
        details.merge(&json!({"region": null, "viewer_ids": []}));
        assert_eq!(details.region, None);
        assert_eq!(details.viewers, Some(Vec::new()));
        assert_eq!(
            describe("call:2:3", None).unwrap(),
            json!({"streamKey":"call:2:3","kind":"call","guildId":null,"channelId":"2","ownerId":"3",
                "viewerIds":null,"paused":null,"region":null})
        );
        assert_eq!(describe("nope", Some(&details)), None);
    }
}
