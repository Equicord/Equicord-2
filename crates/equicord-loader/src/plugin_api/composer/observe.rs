// One coherent snapshot per drawn editor. The draft cache already owns the
// text, so an unchanged draw neither clones it nor constructs a JS payload.
use std::cell::Cell;

use serde_json::{Value, json};

use super::owner::{self, Owner};
use super::{ACCOUNT, Composer, DRAFTS, PANES, Pane, attachments, events, id, selection_offsets};
use crate::components::gpui::Gpui;
use crate::patches::composer_reply::Reply;
use crate::patches::edit_attachments::lifecycle::{self, InlineEdit};
use crate::plugins::natives;

// Clearing and reselecting the same message can restore every public
// field. Queued actions belong to the original interaction in this mount.
#[derive(Clone, Copy, Default)]
pub(super) struct Revisions {
    pub(super) reply: usize,
    pub(super) edit: usize,
}

impl Revisions {
    pub(super) fn next(previous: Option<&Pane>, reply: Option<Reply>, edit: Option<InlineEdit>) -> Self {
        let Some(old) = previous else { return Self::default() };
        Self {
            reply: old.revisions.reply.wrapping_add(usize::from(old.reply != reply)),
            edit: old.revisions.edit.wrapping_add(usize::from(old.edit != edit)),
        }
    }
}

pub(crate) fn entered_edit(channel: u64, view: u64) {
    super::submit::entered_edit(channel, view);
    // A user can begin and cancel an edit before the next editor draw.
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pane) = panes
        .values_mut()
        .find(|pane| pane.composer.channel == channel && pane.composer.view[0] == view)
    {
        pane.revisions.edit = pane.revisions.edit.wrapping_add(1);
    }
}

pub(super) fn changed(previous: &Pane, current: &Pane) -> bool {
    previous.selection != current.selection
        || previous.marked != current.marked
        || previous.recorder != current.recorder
        || previous.reply != current.reply
        || previous.edit != current.edit
        || previous.attachments != current.attachments
        || previous.sticker != current.sticker
}

/// # Safety
/// The live pane is borrowed on the app thread.
pub(super) unsafe fn editing(pane: *const u8, channel: u64) -> Option<InlineEdit> {
    // SAFETY: the channel variant and id are read before the edit state.
    unsafe {
        if attachments::removal()?.channel(pane)? != channel {
            return None;
        }
        lifecycle::observed(pane)
    }
}

pub(super) fn describe_edit(edit: InlineEdit) -> Value {
    let message = match edit {
        InlineEdit::Idle => None,
        InlineEdit::Active { message, .. } => Some(message.to_string()),
    };
    json!({ "messageId": message })
}

pub(super) fn pane_name(owner: Owner) -> &'static str {
    match owner {
        Owner::Main => "main",
        Owner::Sidebar => "sidebar",
    }
}

fn describe(pane: &Pane, text: &str) -> Option<Value> {
    let owner = pane_name(pane.composer.owner?);
    let selection = pane
        .selection
        .and_then(|range| selection_offsets(text, range))
        .map(|[start, end]| json!({"start": start, "end": end}));
    let reply = pane.reply.map(crate::patches::composer_reply::Reply::describe);
    Some(json!({
        "channelId": pane.composer.channel.to_string(),
        "pane": owner,
        "draft": text,
        "selection": selection,
        "composing": pane.marked,
        "voiceRecorderOpen": pane.recorder.map(|bar| bar.view != 0),
        "voiceRecorderPhase": pane.recorder.and_then(|bar| bar.phase),
        "reply": reply,
        "edit": pane.edit.map(describe_edit),
        "attachments": pane.attachments.as_deref().map(attachments::describe),
        "stickerIds": pane.sticker.describe(),
    }))
}

fn state(channel: u64, require_sidebar: bool) -> Option<Value> {
    let composer = owner::target(channel)?;
    let mut state = {
        let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
        let pane = panes
            .get(&composer.handle[0])
            .filter(|pane| pane.composer == composer)?;
        snapshot(pane)?
    };
    if require_sidebar {
        if composer.owner != Some(Owner::Sidebar) {
            return None;
        }
        let token = crate::patches::sidebar_chat::current_view_token(channel, composer.view[0])?;
        state["sidebarMount"] = json!(token.to_string());
    }
    Some(state)
}

fn snapshot(pane: &Pane) -> Option<Value> {
    let drafts = DRAFTS.lock().unwrap_or_else(|e| e.into_inner());
    let text = drafts
        .mounted
        .get(&pane.composer.channel)
        .map_or("", |draft| draft.text.as_str());
    describe(pane, text)
}

// The editor can render before the rail or toolbar. Keep only a listener
// token in that mount and rebuild its snapshot after the window draw.
thread_local! {
    static RETRY: Cell<bool> = const { Cell::new(false) };
}

type Listener = events::Listener<'static>;

pub(super) fn redrawn(previous: Option<&Pane>, composer: Composer) -> Option<Listener> {
    let listener = previous.filter(|pane| pane.composer == composer)?.pending_change?;
    RETRY.set(true);
    Some(listener)
}

fn take_change(pane: &mut Pane, target: Option<Composer>, current: Option<Listener>) -> Option<Listener> {
    if pane.pending_change != current || target.is_some_and(|active| active != pane.composer) {
        pane.pending_change = None;
    }
    if Some(pane.composer) != target {
        return None;
    }
    pane.pending_change.take()
}

fn publish(channel: u64, fresh: Option<Listener>) {
    let current = fresh.or_else(|| Listener::capture(events::COMPOSER));
    let target = owner::target(channel);
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pane) = panes.values_mut().find(|pane| pane.composer.channel == channel) else {
        return;
    };
    if fresh.is_some() {
        pane.pending_change = fresh;
    }
    let Some(listener) = take_change(pane, target, current) else {
        if fresh.is_some() {
            RETRY.set(true);
        }
        return;
    };
    let account = pane.composer.account;
    let snapshot = snapshot(pane);
    drop(panes);
    if let Some(state) = snapshot {
        listener.emit(account, &json!({"channelId": channel.to_string(), "state": state}));
    }
}

pub(crate) fn frame_drawn(window: usize) {
    if !RETRY.get() || Gpui::main_window() != window {
        return;
    }
    RETRY.set(false);
    let pending: Vec<_> = PANES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter(|pane| pane.composer.window == window && pane.pending_change.is_some())
        .map(|pane| pane.composer.channel)
        .collect();
    for channel in pending {
        publish(channel, None);
    }
}

pub(super) fn notify(channel: u64) {
    if let Some(listener) = Listener::capture(events::COMPOSER) {
        publish(channel, Some(listener));
    }
}

pub(super) fn closed(channel: u64) {
    let account = ACCOUNT.load(std::sync::atomic::Ordering::Acquire);
    if let Some(listener) = Listener::capture(events::COMPOSER) {
        listener.emit(
            account,
            &json!({"channelId": channel.to_string(), "state": Value::Null}),
        );
    }
}

pub(super) fn install() {
    natives::register("getComposerState", |args| {
        let require_sidebar = args.get(1).and_then(Value::as_bool) == Some(true);
        Ok(id(&args[0])
            .and_then(|channel| state(channel, require_sidebar))
            .unwrap_or(Value::Null))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn pane() -> Pane {
        Pane {
            composer: Composer {
                account: 1,
                mount: 1,
                owner: Some(Owner::Sidebar),
                view: [1; 4],
                handle: [2; 4],
                window: 3,
                channel: 123_456_789_012_345_678,
            },
            selection: Some([5, 5]),
            marked: false,
            recorder: None,
            reply: None,
            edit: None,
            revisions: Revisions::default(),
            pending_change: None,
            attachments: Some(vec![]),
            sticker: attachments::Sticker::Unknown,
            seen: Instant::now(),
        }
    }

    #[test]
    fn input_mention_avatar_requires_one_current_editor_in_its_own_window() {
        use crate::plugin_api::composer::mounted_view;
        use std::collections::HashMap;

        let active = pane();
        let original = active.composer;
        let mut panes = HashMap::from([(2, active)]);
        assert_eq!(mounted_view(&panes, 1, 1, None), Some(original));
        assert_eq!(mounted_view(&panes, 1, 2, None), None);
        assert_eq!(mounted_view(&panes, 1, 1, Some(3)), None);
        assert_eq!(mounted_view(&panes, 1, 2, Some(3)), Some(original));
        assert_eq!(mounted_view(&panes, 1, 2, Some(4)), None);
        assert_eq!(mounted_view(&panes, 2, 2, Some(3)), None);
        assert_eq!(mounted_view(&panes, 1, 0, Some(3)), None);
        panes.get_mut(&2).unwrap().edit = Some(InlineEdit::Idle);
        assert_eq!(mounted_view(&panes, 1, 1, Some(3)), None);
        assert_eq!(mounted_view(&panes, 1, 2, Some(3)), Some(original));
        assert_eq!(mounted_view(&panes, 1, (1 << 32) | 2, Some(3)), None);
        panes.get_mut(&2).unwrap().edit = Some(InlineEdit::Active { message: 10, editor: 9 });
        assert_eq!(mounted_view(&panes, 1, 1, Some(3)), None);
        assert_eq!(mounted_view(&panes, 1, 9, Some(3)), None);
        assert_eq!(mounted_view(&panes, 1, 2, Some(3)), Some(original));
        assert_eq!(mounted_view(&panes, 1, 1, None), Some(original));
        let mut ambiguous = pane();
        ambiguous.composer.channel += 1;
        ambiguous.composer.view[0] = 2;
        ambiguous.composer.handle[0] = 5;
        panes.insert(5, ambiguous);
        assert_eq!(mounted_view(&panes, 1, 2, Some(3)), None);
        let other = panes.get_mut(&5).unwrap();
        other.composer.view[0] = 7;
        other.composer.channel = original.channel;
        other.seen += std::time::Duration::from_secs(1);
        assert_eq!(mounted_view(&panes, 1, 2, Some(3)), None);
    }

    #[test]
    fn a_late_header_retries_only_the_original_mount_and_listener_once() {
        use crate::api::gateway;
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let subscription = || gateway::after(gateway::Owner::new(), events::COMPOSER, |_, _| {});
        let id = subscription();
        let listener = Listener::capture(events::COMPOSER).unwrap();
        let mut pane = pane();
        let original = pane.composer;
        pane.pending_change = Some(listener);
        assert!(take_change(&mut pane, None, Some(listener)).is_none());
        let switched = Composer {
            channel: original.channel + 1,
            ..original
        };
        let remount = Composer {
            mount: original.mount + 1,
            ..original
        };
        assert!(redrawn(Some(&pane), switched).is_none());
        assert!(redrawn(Some(&pane), remount).is_none());
        assert!(redrawn(Some(&pane), original).is_some());
        assert!(RETRY.replace(false));
        assert!(take_change(&mut pane, Some(original), Some(listener)).is_some());
        assert!(take_change(&mut pane, Some(original), Some(listener)).is_none());

        pane.pending_change = Some(listener);
        assert!(take_change(&mut pane, Some(switched), Some(listener)).is_none());
        assert!(take_change(&mut pane, Some(original), Some(listener)).is_none());

        pane.pending_change = Some(listener);
        gateway::remove(id);
        events::invalidate(events::COMPOSER);
        let replacement = subscription();
        let current = Listener::capture(events::COMPOSER);
        gateway::remove(replacement);
        assert!(current.is_some());
        assert!(take_change(&mut pane, Some(original), current).is_none());
        assert!(pane.pending_change.is_none());
    }

    #[test]
    fn queued_reply_and_edit_actions_expire_on_reselection_but_survive_unrelated_redraws() {
        let mut current = pane();
        let message = 123_456_789_012_345_678;
        let reply = Reply {
            message,
            mention: false,
            can_mention: Some(true),
        };
        let active = InlineEdit::Active { message, editor: 31 };
        let redraw = |pane: &mut Pane, reply, edit| {
            pane.revisions = Revisions::next(Some(pane), reply, Some(edit));
            pane.reply = reply;
            pane.edit = Some(edit);
        };
        redraw(&mut current, Some(reply), InlineEdit::Idle);
        let queued = current.revisions;
        current.selection = Some([0, 4]);
        current.sticker = attachments::Sticker::Selected(message);
        redraw(&mut current, Some(reply), InlineEdit::Idle);
        assert_eq!(current.revisions.reply, queued.reply);
        assert_eq!(current.revisions.edit, queued.edit);

        redraw(&mut current, None, InlineEdit::Idle);
        let empty = current.revisions;
        redraw(&mut current, Some(reply), InlineEdit::Idle);
        assert_ne!(current.revisions.reply, queued.reply);
        assert_ne!(current.revisions.reply, empty.reply);
        assert_eq!(current.revisions.edit, queued.edit);
        let reselected = current.revisions;

        redraw(&mut current, Some(reply), active);
        let cancel = current.revisions;
        redraw(&mut current, Some(reply), InlineEdit::Idle);
        assert_ne!(current.revisions.edit, queued.edit);
        redraw(&mut current, Some(reply), active);
        assert_ne!(current.revisions.edit, cancel.edit);
        assert_eq!(current.revisions.reply, reselected.reply);
    }

    #[test]
    fn sticker_preview_distinguishes_absent_selection_and_unavailable_observation() {
        let mut initial = pane();
        assert!(describe(&initial, "").unwrap()["stickerIds"].is_null());
        let mut current = pane();
        current.sticker = attachments::Sticker::Empty;
        assert!(changed(&initial, &current));
        assert_eq!(describe(&current, "").unwrap()["stickerIds"], json!([]));
        initial.sticker = current.sticker;
        current.sticker = attachments::Sticker::Selected(123_456_789_012_345_678);
        assert!(changed(&initial, &current));
        assert!(changed(&current, &initial));
        assert_eq!(
            describe(&current, "").unwrap()["stickerIds"],
            json!(["123456789012345678"])
        );
        initial.sticker = current.sticker;
        assert!(!changed(&initial, &current));
    }

    #[test]
    fn inline_edit_changes_do_not_expose_editor_handles_or_confuse_a_close_with_missing_state() {
        let mut current = pane();
        assert!(describe(&current, "").unwrap()["edit"].is_null());
        current.edit = Some(InlineEdit::Idle);
        assert_eq!(describe(&current, "").unwrap()["edit"], json!({"messageId":null}));
        let mut active = pane();
        active.edit = Some(InlineEdit::Active {
            message: 123_456_789_012_345_678,
            editor: 31,
        });
        assert!(changed(&current, &active));
        assert!(changed(&active, &current));
        assert_eq!(
            describe(&active, "").unwrap()["edit"],
            json!({"messageId":"123456789012345678"})
        );
        current.edit = Some(InlineEdit::Active {
            message: 123_456_789_012_345_678,
            editor: 32,
        });
        assert!(changed(&active, &current));
    }

    #[test]
    fn composer_observation_distinguishes_a_caret_ime_reply_and_unavailable_tray() {
        let original = pane();
        let mut current = pane();
        assert!(!changed(&original, &current));
        let initial = describe(&original, "a🦀").unwrap();
        assert_eq!(initial["selection"], json!({"start": 3, "end": 3}));
        assert_eq!(initial["attachments"], json!([]));
        assert!(initial["voiceRecorderOpen"].is_null());
        assert!(initial["voiceRecorderPhase"].is_null());
        current.recorder = Some(super::super::voice::Recording {
            view: 42,
            phase: Some("preview"),
        });
        assert_eq!(describe(&current, "a🦀").unwrap()["voiceRecorderPhase"], "preview");
        assert!(changed(&original, &current));
        assert_eq!(describe(&current, "a🦀").unwrap()["voiceRecorderOpen"], true);
        current.recorder = None;
        current.selection = Some([1, 1]);
        assert!(changed(&original, &current));
        current.selection = original.selection;
        current.marked = true;
        assert!(changed(&original, &current));
        current.marked = false;
        current.attachments = None;
        assert!(changed(&original, &current));
        assert!(describe(&current, "a🦀").unwrap()["attachments"].is_null());
        current.attachments = Some(vec![]);
        current.reply = Some(Reply {
            message: 987_654_321_098_765_432,
            mention: false,
            can_mention: Some(true),
        });
        assert!(changed(&original, &current));
        let state = describe(&current, "a🦀").unwrap();
        assert_eq!(state["pane"], "sidebar");
        assert_eq!(state["channelId"], "123456789012345678");
        assert_eq!(
            state["reply"],
            json!({"messageId": "987654321098765432", "mention": false, "canMention": true})
        );
        current.composer.owner = None;
        assert_eq!(describe(&current, "a🦀"), None);
    }
}
