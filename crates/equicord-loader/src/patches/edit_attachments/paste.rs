// Pasted bytes are a private input to the active edit. Never send them
// through a gateway event, even when another plugin names the same event.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::{Edit, Pasted, current, read, while_editing};
use crate::api::{RequestScope, settings_model};
use crate::plugins::{self, Plugin};

pub(crate) const EVENT: &str = "equicord:edit-paste";
const OWNER: &str = "AddAttachments";
const ENABLED: &str = "plugins.AddAttachments.enabled";
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
static PENDING: AtomicUsize = AtomicUsize::new(0);

struct Listener {
    worker: &'static Plugin,
    lease: Arc<()>,
}

pub(crate) fn listen(owner: &str, subscribed: bool) {
    if owner != OWNER {
        return;
    }
    // A user plugin may legitimately shadow a bundled name. That never
    // grants it the bundled worker's private paste callback.
    let listener = if subscribed {
        plugins::all()
            .into_iter()
            .find(|worker| worker.name == OWNER && !worker.userplugin)
            .map(|worker| Listener {
                worker,
                lease: Arc::new(()),
            })
    } else {
        None
    };
    *LISTENER.lock().unwrap_or_else(|err| err.into_inner()) = listener;
}

fn destination(edit: Edit) -> Option<usize> {
    if !crate::plugin_api::notifications::card::focused() {
        return None;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        crate::plugin_api::composer::edit_mount(edit.channel, edit.pane, edit.message, edit.editor)
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        Some(edit.editor as usize)
    }
}

// Keep the read, app-thread check and queued worker callback under one
// shared bound. A busy, unloaded or unregistered handler leaves paste native.
pub(super) struct Request {
    edit: Edit,
    worker: &'static Plugin,
    scope: RequestScope,
    mount: usize,
    lookup: fn(Edit) -> Option<usize>,
}

impl Drop for Request {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Request {
    pub(super) fn capture(edit: Edit) -> Option<Self> {
        Self::at(edit, destination)
    }

    fn at(edit: Edit, lookup: fn(Edit) -> Option<usize>) -> Option<Self> {
        if !settings_model::get_or(ENABLED, false) || current(edit.ticket) != Some(edit) {
            return None;
        }
        let mount = lookup(edit)?;
        let listener = LISTENER.lock().unwrap_or_else(|err| err.into_inner());
        let listener = listener.as_ref()?;
        let scope = RequestScope::plugin(&listener.lease);
        PENDING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < 2).then_some(count + 1)
            })
            .ok()?;
        Some(Self {
            edit,
            worker: listener.worker,
            scope,
            lookup,
            mount,
        })
    }

    fn active(&self) -> bool {
        self.scope.active()
            && current(self.edit.ticket) == Some(self.edit)
            && settings_model::get_or(ENABLED, false)
            && (self.lookup)(self.edit) == Some(self.mount)
    }

    fn prepare(self, files: std::io::Result<Vec<Pasted>>) -> Option<Action> {
        if !self.active() {
            return None;
        }
        let mut payload = json!({
            "channelId": self.edit.channel.to_string(),
            "messageId": self.edit.message.to_string(),
        });
        match files.and_then(|files| read(files, || self.active())) {
            Ok(files) => payload["files"] = files.into(),
            Err(error) => payload["error"] = json!(error.to_string()),
        }
        self.active().then(|| Action {
            request: self,
            data: payload.to_string(),
        })
    }

    pub(super) fn queue(self, files: std::io::Result<Vec<Pasted>>) -> bool {
        if files.as_ref().is_ok_and(Vec::is_empty) {
            return false;
        }
        std::thread::Builder::new()
            .name("edit-paste".into())
            .spawn(move || {
                let Some(action) = self.prepare(files) else { return };
                while_editing(action.request.edit, move || {
                    if action.request.active() {
                        crate::bridge::dispatch_edit_paste(action);
                    }
                });
            })
            .is_ok()
    }
}

pub struct Action {
    request: Request,
    data: String,
}

impl Action {
    pub(crate) fn target(self) -> Option<(&'static Plugin, &'static str, String)> {
        self.request.active().then_some((self.request.worker, EVENT, self.data))
    }
}

// A manual save or cancel can race the queued callback after the app
// thread already validated the live editor. Retire only that pane's ticket.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn observed(channel: u64, pane: u64, live: Option<super::lifecycle::InlineEdit>) {
    use super::lifecycle::InlineEdit;

    if PENDING.load(Ordering::Acquire) == 0 {
        return;
    }
    let Some(live) = live else { return };
    let mut edits = super::EDITS.lock().unwrap_or_else(|err| err.into_inner());
    for place in &mut edits.places {
        if let Some(edit) = *place
            && edit.channel == channel
            && edit.pane == pane
            && live
                != (InlineEdit::Active {
                    message: edit.message,
                    editor: edit.editor,
                })
        {
            *place = None;
        }
    }
}

#[cfg(test)]
pub(crate) fn fixture() -> Option<Action> {
    let edit = Edit {
        ticket: super::NEXT_EDIT.fetch_add(1, Ordering::Relaxed),
        account: crate::api::state::account_generation(),
        #[cfg(all(windows, target_arch = "x86_64"))]
        pane: 10,
        channel: 20,
        message: 30,
        editor: 40,
    };
    super::EDITS.lock().unwrap().remember(edit);
    Request::at(edit, |_| Some(1))?.prepare(Ok(vec![Pasted::Image(b"GIF8".to_vec())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    static WORKER: Plugin = Plugin {
        name: OWNER,
        ..Plugin::DEFAULT
    };

    #[test]
    fn edit_paste_requires_opt_in_and_the_same_subscription_editor_and_account() {
        let _home = settings_model::tests::Home::new("edit-paste");
        super::super::clear_account();
        plugins::register(&WORKER);
        listen(OWNER, false);
        listen("Observer", true);
        settings_model::set(ENABLED, true);
        assert!(fixture().is_none());
        listen(OWNER, true);
        settings_model::set(ENABLED, false);
        assert!(fixture().is_none());
        settings_model::set(ENABLED, true);
        let old = fixture().unwrap();
        listen("Observer", false);
        listen(OWNER, false);
        listen(OWNER, true);
        assert!(old.target().is_none());
        let old = fixture().unwrap();
        let new = fixture().unwrap();
        assert!(old.target().is_none());
        assert!(new.target().is_some());
        let stale = fixture().unwrap();
        crate::api::state::reset();
        assert!(stale.target().is_none());
        let removed = fixture().unwrap();
        super::super::forget_channel(20);
        assert!(removed.target().is_none());
        listen(OWNER, false);
        plugins::unregister(OWNER);
        assert_eq!(PENDING.load(Ordering::Relaxed), 0);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn edit_paste_expires_on_manual_close_only_in_the_original_pane() {
        use super::super::lifecycle::InlineEdit;

        let _home = settings_model::tests::Home::new("edit-paste-pane");
        plugins::register(&WORKER);
        settings_model::set(ENABLED, true);
        listen(OWNER, true);
        let action = fixture().unwrap();
        let edit = action.request.edit;
        assert!(Request::at(edit, |_| None).is_none());
        let mut other = Request::at(edit, |_| Some(1)).unwrap();
        assert!(Request::at(edit, |_| Some(1)).is_none());
        other.lookup = |_| Some(2);
        assert!(!other.active());
        other.lookup = |_| None;
        assert!(!other.active());
        drop(other);
        observed(20, 11, Some(InlineEdit::Idle));
        observed(21, 10, Some(InlineEdit::Idle));
        observed(
            20,
            10,
            Some(InlineEdit::Active {
                message: 30,
                editor: 40,
            }),
        );
        assert!(action.request.active());
        observed(20, 10, Some(InlineEdit::Idle));
        assert!(action.target().is_none());
        listen(OWNER, false);
        plugins::unregister(OWNER);
    }
}
