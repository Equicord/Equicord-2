// Validate on both sides of the queue. A cached row can remain in place
// while an update changes its type, ownership or eligibility for editing.
use super::{editable, reply_flags, snowflake};
use crate::api::state;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReplyTarget {
    author: u64,
    pub(super) mention: bool,
    pub(super) can_mention: bool,
}

pub(super) fn reply(channel: u64, message: u64, requested: bool) -> Option<ReplyTarget> {
    let (viewer, kind, row) = state::composer_message(channel, message)?;
    if !matches!(row["type"].as_u64(), Some(0 | 19)) || row["flags"].as_u64().unwrap_or_default() & (1 << 6) != 0 {
        return None;
    }
    let author = row["author"]["id"].as_str()?;
    snowflake(&viewer)?;
    let (mention, can_mention) = reply_flags(author, &viewer, kind, requested);
    Some(ReplyTarget {
        author: snowflake(author)?,
        mention,
        can_mention,
    })
}

pub(super) fn edit(channel: u64, message: u64) -> Option<u64> {
    let (viewer, _, row) = state::composer_message(channel, message)?;
    editable(&row, &viewer).then(|| snowflake(&viewer))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn composer_message_targets_follow_their_channel_and_expire_with_the_cached_row() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::reset();
        let main = 123_456_789_012_345_678;
        let side = main + 1;
        let message = main + 2;
        let me = main + 3;
        let other = main + 4;
        let ready = |user: u64| state::ingest("READY", &json!({"user":{"id":user.to_string()}}).to_string());
        ready(me);
        state::ingest(
            "GUILD_CREATE",
            &json!({"id":"20","channels":[{"id":main.to_string(),"type":0}]}).to_string(),
        );
        state::ingest("CHANNEL_CREATE", &json!({"id":side.to_string(),"type":1}).to_string());
        let send_event = |event: &str, channel: u64, author: u64, flags: u64| {
            state::ingest(
                event,
                &json!({
                    "channel_id":channel.to_string(), "id":message.to_string(), "author":{"id":author.to_string()},
                    "flags":flags, "type":0, "content":"test",
                })
                .to_string(),
            )
        };
        send_event("MESSAGE_CREATE", main, other, 0);
        let target = reply(main, message, true).unwrap();
        assert!(target.can_mention && target.mention);
        assert_eq!(reply(side, message, true), None);
        assert_eq!(edit(main, message), None);
        send_event("MESSAGE_CREATE", side, other, 0);
        assert!(!reply(side, message, true).unwrap().can_mention);
        assert_eq!(reply(main, message, true), Some(target));
        send_event("MESSAGE_UPDATE", main, other, 64);
        assert_eq!(reply(main, message, true), None);
        send_event("MESSAGE_UPDATE", main, me, 0);
        assert_ne!(reply(main, message, true), Some(target));
        assert_eq!(edit(main, message), Some(me));
        send_event("MESSAGE_UPDATE", main, me, 8192);
        assert_eq!(edit(main, message), None);
        send_event("MESSAGE_DELETE", main, me, 0);
        assert_eq!(reply(main, message, false), None);
        assert!(reply(side, message, false).is_some());
        ready(other);
        assert_eq!(reply(side, message, false), None);
        assert_eq!(edit(side, message), None);
        state::reset();
    }
}
