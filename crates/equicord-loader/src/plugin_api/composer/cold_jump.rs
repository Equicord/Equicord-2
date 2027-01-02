use super::{Composer, MOST_EDITS, PANE_TYPE, WAITING, notifications, open_channel, owner, snowflake, still_open};
use crate::api::{RequestScope, rest, state};
use crate::patches::{composer_reply::controls, sidebar_chat};
use serde_json::{Value, json};

struct Pending<F: FnOnce(bool)>(Option<F>);

impl<F: FnOnce(bool)> Pending<F> {
    fn finish(mut self, dispatched: bool) {
        if let Some(done) = self.0.take() {
            done(dispatched);
        }
    }
}

impl<F: FnOnce(bool)> Drop for Pending<F> {
    fn drop(&mut self) {
        WAITING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        if let Some(done) = self.0.take() {
            done(false);
        }
    }
}

fn exact_author(response: &rest::Response, channel: u64, message: u64, guild: Option<u64>) -> Option<u64> {
    const EPHEMERAL: u64 = 1 << 6;
    if response.status != 200 {
        return None;
    }
    let rows: Vec<Value> = serde_json::from_str(&response.text).ok()?;
    let [row] = rows.as_slice() else {
        return None;
    };
    let id = |value: &Value| snowflake(value.as_str()?);
    if id(&row["id"]) != Some(message)
        || id(&row["channel_id"]) != Some(channel)
        || row["deleted"] == true
        || row["flags"].as_u64().unwrap_or_default() & EPHEMERAL != 0
        || row.get("guild_id").is_some_and(|value| match guild {
            Some(guild) => id(value) != Some(guild),
            None => !value.is_null(),
        })
    {
        return None;
    }
    id(&row["author"]["id"])
}

fn capture(channel: u64, mount: &str) -> Option<(Composer, Option<usize>)> {
    let composer = owner::target(channel)?;
    match composer.owner? {
        owner::Owner::Main if mount.is_empty() => Some((composer, None)),
        owner::Owner::Sidebar => {
            let token = sidebar_chat::current_view_token(channel, composer.view[0])?;
            (token.to_string() == mount).then_some((composer, Some(token)))
        }
        _ => None,
    }
}

pub(super) fn request(
    channel: &str,
    message: &str,
    mount: &str,
    scope: RequestScope,
    done: impl FnOnce(bool) + Send + 'static,
) {
    use std::sync::atomic::Ordering;

    let (Some(channel), Some(message), Some(controls)) = (snowflake(channel), snowflake(message), controls()) else {
        return done(false);
    };
    let (Some((composer, sidebar)), Some(guild)) = (
        capture(channel, mount),
        state::cold_jump_channel_owner(channel, message),
    ) else {
        return done(false);
    };
    if !scope.active() || !controls.can_jump_to_message() || open_channel::update_entity().is_none() {
        return done(false);
    }
    if WAITING.fetch_add(1, Ordering::AcqRel) >= MOST_EDITS {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        return done(false);
    }
    let pending = Pending(Some(done));
    let request = json!({
        "method": "GET",
        "path": format!("/channels/{channel}/messages?around={message}&limit=1"),
    });
    rest::send_scoped(&request.to_string(), scope.clone(), move |result| {
        let author = result
            .ok()
            .and_then(|response| exact_author(&response, channel, message, guild));
        let Some(author) =
            author.filter(|&author| scope.active() && state::cold_jump_author_matches(channel, message, guild, author))
        else {
            return pending.finish(false);
        };
        if notifications::run_on_app(move |app| {
            // SAFETY: the closure runs on the GPUI thread with a live App.
            if !scope.active()
                || !unsafe { still_open(app, composer) }
                || sidebar.is_some_and(|token| !unsafe { sidebar_chat::still_mounted(app, channel, token) })
            {
                return pending.finish(false);
            }
            let mut dispatched = false;
            open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
                if scope.active() && state::cold_jump_author_matches(channel, message, guild, author) {
                    // SAFETY: update leases the captured pane and Context for this call.
                    dispatched = unsafe { controls.jump_to_message(pane, channel, message, cx) };
                }
            });
            pending.finish(dispatched);
        }) {
            notifications::wake();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_read_requires_matching_message_channel_and_author() {
        let (channel, message, author, guild) = (
            210000000000000001,
            210000000000000002,
            210000000000000003,
            210000000000000004,
        );
        let row = || {
            json!({
                "id": message.to_string(),
                "channel_id": channel.to_string(),
                "author": {"id": author.to_string()},
            })
        };
        let response = |status, text: Value| rest::Response {
            status,
            headers: Default::default(),
            text: text.to_string(),
            bytes: Vec::new(),
        };
        assert_eq!(
            exact_author(&response(200, json!([row()])), channel, message, Some(guild)),
            Some(author)
        );
        assert_eq!(exact_author(&response(403, row()), channel, message, Some(guild)), None);
        assert_eq!(exact_author(&response(200, row()), channel, message, Some(guild)), None);
        assert_eq!(
            exact_author(&response(200, json!([row(), row()])), channel, message, Some(guild)),
            None
        );
        assert_eq!(
            exact_author(&response(200, json!([row()])), channel, message + 1, Some(guild)),
            None
        );
        assert_eq!(
            exact_author(&response(200, json!([row()])), channel + 1, message, Some(guild)),
            None
        );
        let mut invalid = row();
        invalid["guild_id"] = (guild + 1).to_string().into();
        assert_eq!(
            exact_author(&response(200, json!([invalid])), channel, message, Some(guild)),
            None
        );
        let mut invalid = row();
        invalid["flags"] = json!(64);
        assert_eq!(
            exact_author(&response(200, json!([invalid])), channel, message, Some(guild)),
            None
        );
        let mut invalid = row();
        invalid["author"]["id"] = "unknown".into();
        assert_eq!(
            exact_author(&response(200, json!([invalid])), channel, message, None),
            None
        );
    }
}
