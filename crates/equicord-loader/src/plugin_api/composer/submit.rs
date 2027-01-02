// Observe ChatPaneView's own submit action before Phoenix normalizes text,
// builds an owned submit plan or removes anything from the composer. Only a
// ticket and the plugin result cross back into GPUI. Both native calls borrow
// their arguments for the duration of that invocation.
use std::cell::RefCell;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    Composer, EDITOR_TYPE, EDITS, Edit, FIELDS, Fields, PANE_TYPE, Pane, TEXT_LIMIT, attachments, delivery,
    entity_state, in_editor, loaded, observe, owner, still_open,
};
use crate::api::gateway::{self, Verdict};
use crate::bridge;
use crate::patches::edit_attachments::lifecycle::InlineEdit;
use crate::patches::{composer_reply, open_channel};
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::ops::{Op, Target};

struct Submit {
    entry: usize,
    interaction: usize,
}

// The validation operation in ops-chat is only reached after checking the
// pane's input state, its editor in the current window, then looking that
// exact editor up in the App. Cross-check the offsets with the typing path.
fn locate(image: &Image, fields: &Fields) -> Result<Submit, String> {
    let mut found = Vec::new();
    for (validate, _) in image.functions_at_column(b"ops-chat/src/submit.rs", 14) {
        for site in image.call_refs(validate) {
            let Some((entry, _)) = image.function_bounds(site) else {
                continue;
            };
            let mut interaction = None;
            let mut editor = false;
            let mut lookup = false;
            flow::walk(image, entry, site, |ins, state| {
                if let Some(test) = state.test(ins)
                    && test.rhs == flow::Value::Constant(2)
                    && let Some((offset, 4)) = loaded(test.lhs, Holder::Argument(0))
                    && offset >= 0
                {
                    interaction = Some(offset as usize);
                }
                if let Op::Call(Target::Direct(target)) = ins.op {
                    editor |= state.argument(0)
                        == flow::Value::Offset {
                            from: Holder::Argument(0),
                            offset: fields.editor as i64,
                        }
                        && state.argument(1) == flow::Value::Argument(2)
                        && loaded(state.argument(2), Holder::Argument(3)) == Some((0, 8));
                    if target == fields.lookup
                        && editor
                        && loaded(state.argument(1), Holder::Argument(0)) == Some((fields.editor as i64, 4))
                        && loaded(state.argument(2), Holder::Argument(0)) == Some((fields.editor as i64 + 4, 4))
                    {
                        lookup = true;
                        return ControlFlow::Break(());
                    }
                }
                ControlFlow::Continue(())
            });
            if lookup && let Some(offset) = interaction {
                found.push((entry, offset));
            }
        }
    }
    let [(entry, interaction)] = found[..] else {
        return Err(format!("composer submit action has {} candidates", found.len()));
    };
    arguments::forwards(image, entry, 4).map_err(|err| err.describe("composer submit"))?;
    Ok(Submit { entry, interaction })
}

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static SUBMIT: OnceLock<Submit> = OnceLock::new();
static NEXT: AtomicUsize = AtomicUsize::new(1);
const LIMIT: Duration = Duration::from_millis(250);
const CONFIRM_LIMIT: Duration = Duration::from_secs(10);
type Original = extern "C-unwind" fn(*mut c_void, u8, *mut c_void, *mut c_void);

#[derive(PartialEq, Eq)]
struct Input {
    text: String,
    selection: [usize; 2],
    interaction: u32,
    reply: Option<composer_reply::Reply>,
    edit: Option<InlineEdit>,
    files: Vec<attachments::Attachment>,
    sticker: attachments::Sticker,
}

impl Input {
    // Native replacement can move the caret. All other non-text state,
    // including the reply's mention permission and each staging ID, must
    // still belong to this submission.
    fn replaced_by(&self, text: &str, live: &Self) -> bool {
        live.text == text
            && live.interaction == self.interaction
            && live.files == self.files
            && live.sticker == self.sticker
            && live.reply == self.reply
            && live.edit == self.edit
    }
}

struct Pending {
    ticket: usize,
    scope: Arc<bridge::SubmitScope>,
    deadline: Instant,
    composer: Composer,
    mode: u8,
    input: Input,
    queued: Vec<u64>,
    handling: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Send(String),
    Handle { owner: String, callback: u32 },
    Confirmed,
}

thread_local! {
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

impl Pending {
    fn describe(&self) -> Option<Value> {
        let reply = self.input.reply.map(composer_reply::Reply::describe);
        Some(json!({
            "channelId": self.composer.channel.to_string(),
            "pane": observe::pane_name(self.composer.owner?),
            "content": self.input.text,
            "reply": reply,
            "edit": self.input.edit.map(observe::describe_edit),
            "attachments": attachments::describe(&self.input.files),
            "stickerIds": self.input.sticker.describe(),
            "pendingAttachments": !self.queued.is_empty(),
        }))
    }

    fn valid(&self, now: Instant, generation: usize, composer: Option<Composer>) -> bool {
        now < self.deadline && self.scope.valid(generation) && composer == Some(self.composer)
    }

    // A generated upload can be accepted on the JS thread before Phoenix
    // has a tray row for it. Keep the job identities private, including
    // when one unclaimed job has replaced another with the same filename.
    fn replacement(&self, text: &str, queued: &[u64]) -> Option<Edit> {
        (self.queued == queued).then(|| Edit::Replace {
            draft: self.input.text.clone(),
            start: 0,
            end: self.input.text.len(),
            text: text.to_owned(),
        })
    }

    fn plain(&self) -> bool {
        self.input.reply.is_none()
            && self.input.edit == Some(InlineEdit::Idle)
            && self.input.files.is_empty()
            && self.input.sticker == attachments::Sticker::Empty
            && self.queued.is_empty()
            && !self.input.text.trim().is_empty()
            && !self.input.text.trim_start().starts_with('/')
    }

    fn action(&self, verdict: Verdict) -> Option<Action> {
        match verdict {
            Verdict::Pass => Some(Action::Send(self.input.text.clone())),
            Verdict::Drop => None,
            Verdict::Replace(data) => {
                let data = serde_json::from_str::<Value>(&data).ok()?;
                if data["channelId"].as_str()? != self.composer.channel.to_string() {
                    return None;
                }
                if let Some(handled) = data.get("handled") {
                    let owner = data["owner"].as_str()?.to_owned();
                    let callback = u32::try_from(handled.as_u64()?).ok()?;
                    return (self.plain() && !owner.is_empty() && callback != 0 && data.get("content").is_none())
                        .then_some(Action::Handle { owner, callback });
                }
                let text = data["content"].as_str()?;
                (text.len() <= TEXT_LIMIT).then(|| Action::Send(text.to_owned()))
            }
        }
    }
}

// The submit entry has a leased pane. Its RichTextState is a separate entity,
// which the original looks up using the two halves of this very handle.
unsafe fn read_input(composer: Composer, pane: *mut c_void, cx: *mut c_void) -> Option<Input> {
    let fields = FIELDS.get()?;
    let edits = EDITS.get()?;
    let submit = SUBMIT.get()?;
    let bytes = pane.cast::<u8>();
    // SAFETY: the checked submit action and the composer draw use this same pane and Context layout.
    unsafe {
        if cx.cast::<u64>().add(1).read_unaligned() != composer.view[0]
            || bytes.add(fields.editor).cast::<u64>().read_unaligned() != composer.handle[0]
        {
            return None;
        }
        let state = entity_state(fields, cx.cast::<usize>().read(), composer.handle[0]);
        if state.is_null() || state.add(edits.marked_tag).read() != 0 {
            return None;
        }
        let [ptr, len] = state.add(fields.text).cast::<[usize; 2]>().read_unaligned();
        if ptr == 0 || len > TEXT_LIMIT {
            return None;
        }
        let text = std::str::from_utf8(std::slice::from_raw_parts(ptr as *const u8, len))
            .ok()?
            .to_owned();
        let selection = state.add(edits.selection).cast::<[usize; 2]>().read_unaligned();
        text.get(selection[0]..selection[1])?;
        let tray = attachments::removal()?;
        Some(Input {
            text,
            selection,
            interaction: bytes.add(submit.interaction).cast::<u32>().read_unaligned(),
            reply: composer_reply::controls()?.current(pane, cx)?,
            edit: observe::editing(pane.cast(), composer.channel),
            files: tray.current(pane, cx, composer.channel)?,
            sticker: tray.sticker(pane, cx, composer.channel)?,
        })
    }
}

// SAFETY: install verifies the four-argument pane action. The trampoline
// bypasses our detour, so a resumed action cannot notify the plugins twice.
fn original(pane: *mut c_void, mode: u8, window: *mut c_void, cx: *mut c_void) {
    let run: Original = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    run(pane, mode, window, cx);
}

// Closing a cached pane can leave the same entity handles alive. A later
// reopen must not revive a decision made for the discarded UI.
pub(super) fn forget_channel(channel: u64) {
    PENDING.with_borrow_mut(|pending| pending.retain(|request| request.composer.channel != channel));
}

// Reverting a changed draft before a delayed verdict arrives must not
// revive its ticket. Only compare data witnessed by this draw. The final
// pane lease still checks the complete native input, including the caret.
pub(super) fn observed(pane: &Pane, draft: &[u8], reply_observed: bool) {
    PENDING.with_borrow_mut(|pending| {
        pending.retain(|request| {
            let original = request.composer;
            let live = pane.composer;
            if live.window != original.window
                || (live.view[0] != original.view[0] && live.handle[0] != original.handle[0])
            {
                return true;
            }
            let input = &request.input;
            live == original
                && !pane.marked
                && draft == input.text.as_bytes()
                && (pane.edit.is_none() || pane.edit == input.edit)
                && (!reply_observed || pane.reply == input.reply)
                && (pane.sticker == attachments::Sticker::Unknown || pane.sticker == input.sticker)
                && pane.attachments.as_ref().is_none_or(|files| {
                    files.len() == input.files.len()
                        && files
                            .iter()
                            .zip(&input.files)
                            .all(|(row, staged)| row.same_file(staged))
                })
        });
    });
}

// Inline editing uses a different RichTextState from the composer, so
// entering that mode need not change any of the original draft's fields.
pub(crate) fn entered_edit(channel: u64, pane: u64) {
    PENDING.with_borrow_mut(|pending| {
        pending.retain(|request| request.composer.channel != channel || request.composer.view[0] != pane);
    });
}

fn take(ticket: usize) -> Option<Pending> {
    PENDING.with_borrow_mut(|pending| {
        let index = pending.iter().position(|request| request.ticket == ticket)?;
        Some(pending.swap_remove(index))
    })
}

fn resume(app: *mut c_void, ticket: usize, verdict: Verdict) {
    let Some(request) = take(ticket) else { return };
    let Some(action) = request.action(verdict) else { return };
    apply(app, request, action);
}

// A negative acknowledgment consumes the pending operation too. A late
// success, duplicate completion or another owner's callback cannot clear it.
fn confirmed(ticket: usize, owner: &str, success: bool, now: Instant) -> Option<Pending> {
    PENDING.with_borrow_mut(|pending| {
        let index = pending
            .iter()
            .position(|request| request.ticket == ticket && request.handling.as_deref() == Some(owner))?;
        let request = pending.swap_remove(index);
        (success && now < request.deadline && request.plain()).then_some(request)
    })
}

fn finish(args: &Value) -> Result<Value, String> {
    let ticket = args[0]
        .as_str()
        .and_then(|id| id.parse().ok())
        .ok_or("invalid submit ticket")?;
    let success = args[1].as_bool().ok_or("missing submit result")?;
    let owner = args[2].as_str().ok_or("missing submit owner")?.to_owned();
    let queued = notifications::run_on_app(move |app| {
        if let Some(request) = confirmed(ticket, &owner, success, Instant::now()) {
            apply(app, request, Action::Confirmed);
        }
    });
    if queued {
        notifications::wake();
    }
    Ok(json!(queued))
}

// All three paths revalidate the same native editor under a fresh pane
// lease. Only Send can reach the native submit action and create an echo.
fn apply(app: *mut c_void, mut request: Pending, action: Action) {
    let composer = request.composer;
    let Some(window) = composer.main_window() else { return };
    if !request.valid(Instant::now(), bridge::composer_submit_generation(), owner::target(composer.channel))
        || !gateway::has_before(bridge::COMPOSER_SUBMIT)
        // SAFETY: run_on_app invokes us at the start of GPUI's flush with the live App.
        || !unsafe { still_open(app, composer) }
    {
        return;
    }
    let mut started = None;
    open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
        // SAFETY: update leases the original pane with a fresh Context. No
        // Window, Context or borrowed native state was sent to the worker.
        if unsafe { read_input(composer, pane, cx) }.as_ref() != Some(&request.input)
            || !request.valid(
                Instant::now(),
                bridge::composer_submit_generation(),
                owner::target(composer.channel),
            )
        {
            return;
        }
        let text = match &action {
            Action::Send(text) => text.as_str(),
            Action::Handle { owner, callback } => {
                if delivery::unclaimed(composer.channel).is_empty()
                    && bridge::handle_submit(
                        owner.clone(),
                        *callback,
                        request.ticket,
                        Arc::downgrade(&request.scope),
                        request.deadline,
                    )
                {
                    started = Some(owner.clone());
                }
                return;
            }
            Action::Confirmed => "",
        };
        if text != request.input.text {
            let Some(edit) = request.replacement(text, &delivery::unclaimed(composer.channel)) else {
                return;
            };
            open_channel::update(app, composer.handle, EDITOR_TYPE, |state, cx| {
                if request.valid(
                    Instant::now(),
                    bridge::composer_submit_generation(),
                    owner::target(composer.channel),
                ) {
                    // SAFETY: the pane is still leased and in_editor checks
                    // the exact original bytes immediately before replacement.
                    unsafe { in_editor(&edit, state.cast(), cx) };
                }
            });
            if matches!(action, Action::Confirmed) {
                return;
            }
            // SAFETY: the editor lease has ended. The pane lease is still held.
            let Some(live) = (unsafe { read_input(composer, pane, cx) }) else {
                return;
            };
            if !request.input.replaced_by(text, &live)
                || !request.valid(
                    Instant::now(),
                    bridge::composer_submit_generation(),
                    owner::target(composer.channel),
                )
            {
                return;
            }
        }
        if matches!(action, Action::Send(_)) {
            original(pane, request.mode, window, cx);
        }
    });
    if let Some(owner) = started {
        request.handling = Some(owner);
        request.deadline = Instant::now() + CONFIRM_LIMIT;
        PENDING.with_borrow_mut(|pending| pending.push(request));
    }
}

fn dispatch(request: Pending) {
    if !reserve(&request, Instant::now()) {
        return;
    }
    let Pending { ticket, deadline, .. } = request;
    let Some(payload) = request.describe() else { return };
    let data = payload.to_string();
    if !request.scope.valid(bridge::composer_submit_generation()) || Instant::now() >= deadline {
        return;
    }
    let (reply, answer) = mpsc::sync_channel(1);
    if !bridge::before_composer_submit(data, deadline, reply, Arc::downgrade(&request.scope)) {
        return;
    }
    PENDING.with_borrow_mut(|pending| pending.push(request));
    // The UI never waits on JS. Missing replies and a stalled plugin leave
    // the draft in place, without tripping the gateway's stalled path.
    let worker = std::thread::Builder::new()
        .name("composer-submit".into())
        .spawn(move || {
            let left = deadline.saturating_duration_since(Instant::now());
            let verdict = answer.recv_timeout(left).unwrap_or(Verdict::Drop);
            if notifications::run_on_app(move |app| resume(app, ticket, verdict)) {
                notifications::wake();
            }
        });
    if worker.is_err() {
        take(ticket);
    }
}

// A second Enter on the same draft cannot duplicate it. A changed draft
// supersedes the stale ticket without affecting the other pane.
fn reserve(next: &Pending, now: Instant) -> bool {
    PENDING.with_borrow_mut(|pending| {
        if pending.iter().any(|request| {
            request.valid(now, next.scope.generation, Some(next.composer))
                && request.mode == next.mode
                && request.queued == next.queued
                // Once an external operation has started, moving the caret
                // cannot start a second operation on the very same content.
                && (request.input == next.input
                    || (request.handling.is_some() && request.input.replaced_by(&request.input.text, &next.input)))
        }) {
            return false;
        }
        pending.retain(|request| {
            request.composer.owner != next.composer.owner
                && request.composer.account == next.composer.account
                && request.scope.valid(next.scope.generation)
                && now < request.deadline
        });
        true
    })
}

#[derive(Clone, Copy)]
struct Source {
    account: usize,
    channel: u64,
    window: usize,
    rail: usize,
    view: u64,
    editor: u64,
    owner: Option<owner::Owner>,
}

enum Route {
    Native,
    Retry,
    Intercept(Composer, bridge::SubmitScope),
}

fn route(
    listener: Option<usize>,
    inspect: impl FnOnce() -> Option<(Composer, Source)>,
    retry: impl FnOnce() -> bool,
) -> Route {
    let Some(generation) = listener else {
        PENDING.take();
        return Route::Native;
    };
    let scope = bridge::SubmitScope::capture(generation);
    let Some((composer, source)) = inspect() else {
        return Route::Native;
    };
    if source.view == 0
        || source.editor == 0
        || composer.owner.is_none()
        || composer.account != source.account
        || composer.channel != source.channel
        || !composer.in_window(source.rail)
        || composer.window != source.window
        || composer.view[0] != source.view
        || composer.handle[0] != source.editor
    {
        return Route::Native;
    }
    if composer.owner == source.owner {
        return Route::Intercept(composer, scope);
    }

    // During a pane swap the selected channel can lead the header. This
    // is a known editor, but dispatching now would either skip its veto
    // or send the wrong pane to the handler. Invalidate only this mount.
    PENDING.with_borrow_mut(|pending| pending.retain(|request| request.composer != composer));
    if retry() { Route::Retry } else { Route::Native }
}

fn retry_notice() -> bool {
    const LABEL: &str = "Something went wrong. Please try again.";
    let labels = crate::plugin_api::localization::native_labels(&json!({"common":[LABEL]}));
    let text = labels[LABEL].as_str().unwrap_or(LABEL);
    natives::call("showToast", &json!([text, "warning"])).is_ok()
}

extern "C-unwind" fn submit(pane: *mut c_void, mode: u8, window: *mut c_void, cx: *mut c_void) {
    let generation = bridge::composer_submit_generation();
    let listener = gateway::has_before(bridge::COMPOSER_SUBMIT).then_some(generation);
    let inspect = || {
        // SAFETY: the action leases this ChatPaneView and its Context.
        // Its editor field and entity ID are independently checked in read_input.
        let (channel, view, editor) = unsafe {
            (
                attachments::removal()?.channel(pane.cast())?,
                cx.cast::<u64>().add(1).read_unaligned(),
                pane.cast::<u8>()
                    .add(FIELDS.get()?.editor)
                    .cast::<u64>()
                    .read_unaligned(),
            )
        };
        let source = Source {
            account: super::ACCOUNT.load(Ordering::Acquire),
            channel,
            window: window.addr(),
            rail: crate::components::gpui::Gpui::main_window(),
            view,
            editor,
            owner: owner::current(channel),
        };
        let panes = super::PANES.lock().unwrap_or_else(|error| error.into_inner());
        Some((super::latest(&panes, channel)?.composer, source))
    };
    let (composer, scope) = match route(listener, inspect, retry_notice) {
        Route::Native => return original(pane, mode, window, cx),
        Route::Retry => return,
        Route::Intercept(composer, scope) => (composer, scope),
    };
    let now = Instant::now();
    // SAFETY: the action was entered with the leased pane and its Context.
    let Some(input) = (unsafe { read_input(composer, pane, cx) }) else {
        return;
    };
    dispatch(Pending {
        ticket: NEXT.fetch_add(1, Ordering::Relaxed),
        scope: Arc::new(scope),
        deadline: now + LIMIT,
        composer,
        mode,
        input,
        queued: delivery::unclaimed(composer.channel),
        handling: None,
    });
}

pub(super) fn install(image: &Image, fields: &Fields) -> Result<(), String> {
    if !notifications::app_tasks_available() || composer_reply::controls().is_none() || attachments::removal().is_none()
    {
        return Err("app tasks or native reply and upload queries unavailable".into());
    }
    let submit_action = locate(image, fields)?;
    let entry = submit_action.entry;
    SUBMIT
        .set(submit_action)
        .map_err(|_| "composer submit already registered")?;
    // SAFETY: locate verifies the action's argument count, pane, Window and
    // Context before startup hands control back to the application.
    unsafe { Hook::install(entry, submit as *const () as usize, &TRAMPOLINE) }?;
    natives::register("canInterceptComposerSubmit", |_| Ok(json!(true)));
    natives::register("finishComposerSubmit", finish);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> Pending {
        Pending {
            ticket: 2,
            scope: Arc::new(bridge::SubmitScope::capture(7)),
            deadline: Instant::now() + LIMIT,
            mode: 1,
            queued: vec![],
            handling: None,
            composer: Composer {
                account: 5,
                mount: 9,
                owner: Some(super::super::owner::Owner::Main),
                view: [1; 4],
                handle: [2; 4],
                window: 14,
                channel: 123456789012345678,
            },
            input: Input {
                text: "hello".into(),
                interaction: 2,
                selection: [5, 5],
                reply: None,
                edit: None,
                files: vec![],
                sticker: attachments::Sticker::Unknown,
            },
        }
    }

    #[test]
    fn submit_exposes_only_the_confirmed_pane_reply_edit_target_and_public_staging_metadata() {
        let mut request = pending();
        assert_eq!(
            request.describe(),
            Some(json!({
                "channelId": "123456789012345678",
                "pane": "main",
                "content": "hello",
                "reply": null,
                "edit": null,
                "attachments": [],
                "stickerIds": null,
                "pendingAttachments": false,
            }))
        );
        request.composer.owner = Some(owner::Owner::Sidebar);
        request.input.reply = Some(composer_reply::Reply {
            message: 987_654_321_098_765_432,
            mention: false,
            can_mention: Some(true),
        });
        request.input.files.push(attachments::staged_file(0, "file.png", false));
        request.input.files.push(attachments::staged_file(7, "file.png", true));
        request.input.sticker = attachments::Sticker::Selected(123_456_789_012_345_679);
        request.queued = vec![42];
        request.input.edit = Some(InlineEdit::Active {
            message: 111_111_111_111_111_111,
            editor: 7,
        });
        assert_eq!(
            request.describe(),
            Some(json!({
                "channelId": "123456789012345678",
                "pane": "sidebar",
                "content": "hello",
                "reply": { "messageId": "987654321098765432", "mention": false, "canMention": true },
                "edit": { "messageId": "111111111111111111" },
                "stickerIds": ["123456789012345679"],
                "pendingAttachments": true,
                "attachments": [
                    { "id":"0", "filename":"file.png", "spoiler":false },
                    { "id":"7", "filename":"file.png", "spoiler":true },
                ],
            }))
        );
        request.composer.owner = None;
        assert!(request.describe().is_none());
    }

    #[test]
    fn deferred_submit_cannot_add_remove_or_replace_the_selected_sticker() {
        use attachments::Sticker;
        let mut original = pending().input;
        let mut live = pending().input;
        original.sticker = Sticker::Selected(42);
        for sticker in [Sticker::Unknown, Sticker::Empty, Sticker::Selected(43)] {
            live.sticker = sticker;
            assert!(original != live);
            assert!(!original.replaced_by("hello", &live));
            assert!(!live.replaced_by("hello", &original));
        }
        live.sticker = original.sticker;
        assert!(original == live);
        assert!(original.replaced_by("hello", &live));
    }

    #[test]
    fn inline_editor_changes_stop_deferred_text_replacements() {
        let mut original = pending().input;
        let message = 123_456_789_012_345_678;
        original.edit = Some(InlineEdit::Active { message, editor: 42 });
        let mut live = pending().input;
        for edit in [
            None,
            Some(InlineEdit::Idle),
            Some(InlineEdit::Active {
                message: message + 1,
                editor: 42,
            }),
            Some(InlineEdit::Active { message, editor: 43 }),
        ] {
            live.edit = edit;
            assert!(!original.replaced_by("hello", &live));
        }
        live.edit = original.edit;
        assert!(original.replaced_by("hello", &live));
    }

    #[test]
    fn handled_submit_requires_known_plain_text_without_pending_or_mixed_media() {
        let decision = |request: &Pending| {
            request.action(Verdict::Replace(
                json!({
                    "channelId":request.composer.channel.to_string(), "owner":"Editor", "handled":8,
                })
                .to_string(),
            ))
        };
        let mut request = pending();
        assert_eq!(decision(&request), None);
        request.input.edit = Some(InlineEdit::Idle);
        assert_eq!(decision(&request), None);
        request.input.sticker = attachments::Sticker::Empty;
        assert_eq!(
            decision(&request),
            Some(Action::Handle {
                owner: "Editor".into(),
                callback: 8
            })
        );
        request.queued.push(10);
        assert_eq!(decision(&request), None);
        request.queued.clear();
        request.input.files.push(attachments::staged_file(1, "file.png", false));
        assert_eq!(decision(&request), None);
        request.input.files.clear();
        request.input.sticker = attachments::Sticker::Selected(42);
        assert_eq!(decision(&request), None);
        request.input.sticker = attachments::Sticker::Empty;
        request.input.reply = Some(composer_reply::Reply {
            message: 42,
            mention: false,
            can_mention: Some(true),
        });
        assert_eq!(decision(&request), None);
        request.input.reply = None;
        request.input.edit = Some(InlineEdit::Active { message: 42, editor: 7 });
        assert_eq!(decision(&request), None);
        request.input.edit = Some(InlineEdit::Idle);
        for text in ["", "   ", "  /command"] {
            request.input.text = text.into();
            assert_eq!(decision(&request), None);
        }
    }

    #[test]
    fn handled_submit_requires_one_timely_success_from_the_original_owner() {
        let now = Instant::now();
        let queue = || {
            let mut request = pending();
            request.input.edit = Some(InlineEdit::Idle);
            request.input.sticker = attachments::Sticker::Empty;
            request.deadline = now + CONFIRM_LIMIT;
            request.handling = Some("Editor".into());
            PENDING.set(vec![request]);
        };
        queue();
        assert!(confirmed(2, "Other", true, now).is_none());
        assert!(confirmed(3, "Editor", true, now).is_none());
        let request = confirmed(2, "Editor", true, now).unwrap();
        assert!(confirmed(2, "Editor", true, now).is_none());
        assert!(request.replacement("", &[1]).is_none());
        assert!(
            matches!(request.replacement("", &[]),Some(Edit::Replace {draft,start:0,end:5,text}) if draft=="hello" && text.is_empty())
        );
        queue();
        assert!(confirmed(2, "Editor", false, now).is_none());
        assert!(confirmed(2, "Editor", true, now).is_none());
        queue();
        assert!(confirmed(2, "Editor", true, now + CONFIRM_LIMIT).is_none());
        queue();
        forget_channel(request.composer.channel);
        assert!(confirmed(2, "Editor", true, now).is_none());
    }

    #[test]
    fn submit_verdict_must_preserve_the_target_and_fit_the_editor() {
        let request = pending();
        let replace = |channel: &str, text: Value| {
            request.action(Verdict::Replace(
                json!({ "channelId": channel, "content": text }).to_string(),
            ))
        };
        let here = "123456789012345678";
        assert_eq!(request.action(Verdict::Pass), Some(Action::Send("hello".into())));
        assert_eq!(request.action(Verdict::Drop), None);
        assert_eq!(replace(here, json!("hello!")), Some(Action::Send("hello!".into())));
        assert_eq!(replace("123456789012345679", json!("changed")), None);
        assert_eq!(replace(here, Value::Null), None);
        assert_eq!(replace(here, json!("x".repeat(TEXT_LIMIT + 1))), None);
        assert_eq!(request.action(Verdict::Replace("{".into())), None);
    }

    #[test]
    fn submit_results_expire_and_never_cross_windows_accounts_or_listener_changes() {
        let request = pending();
        let composer = request.composer;
        let now = request.deadline - LIMIT;
        assert!(request.valid(now, 7, Some(composer)));
        assert!(!request.valid(request.deadline, 7, Some(composer)));
        assert!(!request.valid(now, 8, Some(composer)));
        assert!(!request.valid(now, 7, None));
        for other in [
            Composer { window: 15, ..composer },
            Composer { mount: 10, ..composer },
            Composer { account: 6, ..composer },
            Composer { channel: 1, ..composer },
            Composer {
                handle: [3; 4],
                ..composer
            },
            Composer {
                view: [4; 4],
                ..composer
            },
        ] {
            assert!(!request.valid(now, 7, Some(other)));
        }
        PENDING.set(vec![request]);
        assert!(take(1).is_none());
        assert!(take(2).is_some());
        assert!(take(2).is_none());
    }

    #[test]
    fn closing_a_cached_pane_forgets_the_submit_even_if_the_same_handles_reopen() {
        let main = pending();
        let mut side = pending();
        side.ticket += 1;
        side.composer.channel += 1;
        side.composer.owner = Some(owner::Owner::Sidebar);
        let channel = side.composer.channel;
        let reopened = Pending {
            composer: side.composer,
            ..pending()
        };
        let now = main.deadline - LIMIT;
        PENDING.set(vec![main, side]);
        forget_channel(channel);
        assert!(take(3).is_none());
        assert!(reserve(&reopened, now));
        assert!(take(2).is_some());
    }

    #[test]
    fn inline_editing_cancels_only_the_pending_submit_on_the_actual_pane() {
        let main = pending();
        let mut side = pending();
        side.ticket = 3;
        side.composer.channel += 1;
        side.composer.view[0] += 1;
        side.composer.owner = Some(owner::Owner::Sidebar);
        let channel = side.composer.channel;
        let pane = side.composer.view[0];
        PENDING.set(vec![main, side]);
        entered_edit(channel, pane - 1);
        entered_edit(channel - 1, pane);
        assert_eq!(PENDING.with_borrow(Vec::len), 2);
        entered_edit(channel, pane);
        assert!(take(3).is_none());
        assert!(take(2).is_some());
    }

    #[test]
    fn native_replacement_may_move_the_caret_but_never_change_the_reply_files_or_interaction() {
        let mut original = pending().input;
        let reply = composer_reply::Reply {
            message: 123_456_789_012_345_678,
            mention: true,
            can_mention: Some(true),
        };
        original.reply = Some(reply);
        original.files.push(attachments::staged_file(0, "file.png", false));
        let mut live = pending().input;
        live.text = "hello!".into();
        live.selection = [6, 6];
        live.reply = original.reply;
        live.files = original.files.clone();
        assert!(original.replaced_by("hello!", &live));
        assert!(!original.replaced_by("different", &live));
        live.interaction += 1;
        assert!(!original.replaced_by("hello!", &live));
        live.interaction = original.interaction;
        for changed in [
            None,
            Some(composer_reply::Reply {
                mention: false,
                ..reply
            }),
            Some(composer_reply::Reply {
                message: reply.message + 1,
                ..reply
            }),
            Some(composer_reply::Reply {
                can_mention: Some(false),
                ..reply
            }),
        ] {
            live.reply = changed;
            assert!(!original.replaced_by("hello!", &live));
        }
        live.reply = original.reply;
        live.files.clear();
        assert!(!original.replaced_by("hello!", &live));
        live.files.push(attachments::staged_file(1, "file.png", false));
        assert!(!original.replaced_by("hello!", &live));
        live.files[0] = attachments::staged_file(0, "renamed.png", false);
        assert!(!original.replaced_by("hello!", &live));
        live.files[0] = attachments::staged_file(0, "file.png", true);
        assert!(!original.replaced_by("hello!", &live));
    }

    #[test]
    fn a_rewrite_cannot_overwrite_the_draft_when_unclaimed_uploads_change() {
        let mut request = pending();
        assert!(request.replacement("changed", &[]).is_some());
        assert!(request.replacement("changed", &[1]).is_none());
        request.queued = vec![1];
        assert!(request.replacement("changed", &[1]).is_some());
        assert!(request.replacement("changed", &[2]).is_none());
        assert!(request.replacement("changed", &[]).is_none());
        assert_eq!(request.action(Verdict::Pass), Some(Action::Send("hello".into())));
    }

    #[test]
    fn reverting_an_observed_change_never_revives_a_submit_ticket() {
        for change in 0..8 {
            let request = pending();
            let ticket = Arc::downgrade(&request.scope);
            let original = request.composer;
            let draw = || Pane {
                composer: original,
                selection: Some([5, 5]),
                marked: false,
                attachments: None,
                sticker: attachments::Sticker::Unknown,
                recorder: None,
                reply: None,
                edit: None,
                revisions: Default::default(),
                pending_change: None,
                seen: Instant::now(),
            };
            PENDING.set(vec![request]);
            let mut other = draw();
            other.composer.view[0] += 1;
            other.composer.handle[0] += 1;
            other.composer.owner = Some(owner::Owner::Sidebar);
            observed(&other, b"other pane", true);
            other = draw();
            other.composer.window += 1;
            observed(&other, b"other window", true);
            observed(&draw(), b"hello", false);
            assert!(ticket.upgrade().is_some());

            let mut pane = draw();
            let mut text = "hello";
            match change {
                0 => text = "changed",
                1 => pane.marked = true,
                2 => pane.composer.mount += 1,
                3 => pane.composer.handle[0] += 1,
                4 => pane.attachments = Some(vec![attachments::staged_file(1, "file.png", false)]),
                5 => pane.sticker = attachments::Sticker::Selected(42),
                6 => pane.edit = Some(InlineEdit::Active { message: 42, editor: 7 }),
                _ => {
                    pane.reply = Some(composer_reply::Reply {
                        message: 42,
                        mention: false,
                        can_mention: Some(true),
                    })
                }
            }
            observed(&pane, text.as_bytes(), true);
            observed(&draw(), b"hello", false);
            assert!(ticket.upgrade().is_none());
            assert!(take(2).is_none());
        }
    }

    #[test]
    fn clearing_and_reselecting_a_reply_cannot_revive_a_pending_send() {
        let mut request = pending();
        let target = composer_reply::Reply {
            message: 123_456_789_012_345_679,
            mention: true,
            can_mention: Some(true),
        };
        request.input.reply = Some(target);
        let ticket = Arc::downgrade(&request.scope);
        let mut pane = Pane {
            composer: request.composer,
            selection: Some(request.input.selection),
            marked: false,
            attachments: Some(vec![]),
            sticker: request.input.sticker,
            recorder: None,
            reply: None,
            edit: request.input.edit,
            revisions: Default::default(),
            pending_change: None,
            seen: Instant::now(),
        };
        PENDING.set(vec![request]);
        observed(&pane, b"hello", false);
        pane.reply = Some(target);
        observed(&pane, b"hello", true);
        assert!(ticket.upgrade().is_some());

        pane.reply = None;
        observed(&pane, b"hello", true);
        pane.reply = Some(target);
        observed(&pane, b"hello", true);
        assert!(ticket.upgrade().is_none());
        assert!(take(2).is_none());
    }

    #[test]
    fn a_moved_caret_cannot_start_a_second_handled_operation_for_the_same_draft() {
        let mut request = pending();
        let mut next = pending();
        for input in [&mut request.input, &mut next.input] {
            input.edit = Some(InlineEdit::Idle);
            input.sticker = attachments::Sticker::Empty;
        }
        request.handling = Some("Editor".into());
        let now = request.deadline - LIMIT;
        next.ticket += 1;
        next.input.selection = [0, 3];
        PENDING.set(vec![request]);
        assert!(!reserve(&next, now));
        next.input.text.push('!');
        assert!(reserve(&next, now));
        assert!(confirmed(2, "Editor", true, now).is_none());
    }

    #[test]
    fn submitting_a_changed_draft_supersedes_only_the_previous_ticket() {
        for change in 0..5 {
            let request = pending();
            let ticket = Arc::downgrade(&request.scope);
            let now = request.deadline - LIMIT;
            let mut next = pending();
            next.ticket += 1;
            PENDING.set(vec![request]);
            assert!(!reserve(&next, now));
            assert!(ticket.upgrade().is_some());
            match change {
                0 => next.input.text.push('!'),
                1 => next.input.sticker = attachments::Sticker::Selected(42),
                2 => next.input.files.push(attachments::staged_file(0, "file.png", false)),
                3 => next.queued.push(1),
                _ => next.mode += 1,
            }
            assert!(reserve(&next, now));
            assert!(ticket.upgrade().is_none());
            assert!(take(2).is_none());
        }
    }

    #[test]
    fn submit_never_claims_an_unknown_editor_or_an_unsubscribed_window() {
        let unexpected = || -> bool { panic!("unrelated submits must not show a warning") };
        let request = pending();
        let composer = request.composer;
        let source = origin(composer);
        PENDING.set(vec![request]);
        assert!(matches!(
            route(None, || panic!("disabled submit inspected pane"), unexpected),
            Route::Native
        ));
        assert!(PENDING.take().is_empty());
        assert!(matches!(route(Some(7), || None, unexpected), Route::Native));
        for other in [
            Source {
                account: source.account + 1,
                ..source
            },
            Source {
                channel: source.channel + 1,
                ..source
            },
            Source {
                window: source.window + 1,
                ..source
            },
            Source {
                rail: source.window + 1,
                ..source
            },
            Source { rail: 0, ..source },
            Source {
                view: source.view + 1,
                ..source
            },
            Source {
                editor: source.editor + 1,
                ..source
            },
        ] {
            let unknown = Source { owner: None, ..other };
            assert!(matches!(
                route(Some(7), || Some((composer, unknown)), unexpected),
                Route::Native
            ));
        }
        let unknown = Composer {
            owner: None,
            ..composer
        };
        assert!(matches!(
            route(Some(7), || Some((unknown, source)), unexpected),
            Route::Native
        ));
    }

    fn origin(composer: Composer) -> Source {
        Source {
            account: composer.account,
            channel: composer.channel,
            window: composer.window,
            rail: composer.window,
            view: composer.view[0],
            editor: composer.handle[0],
            owner: composer.owner,
        }
    }

    #[test]
    fn submit_during_a_two_pane_swap_requires_exact_identity_and_retry_feedback() {
        let main = pending().composer;
        let side = Composer {
            owner: Some(owner::Owner::Sidebar),
            channel: main.channel + 1,
            view: [3; 4],
            handle: [4; 4],
            ..main
        };
        let (a, b) = (main.channel, side.channel);
        for (composer, sibling) in [(main, side), (side, main)] {
            let inspect = |selected, header, sidebar| {
                let owner = owner::resolve(selected, header, sidebar, composer.channel);
                Some((
                    composer,
                    Source {
                        owner,
                        ..origin(composer)
                    },
                ))
            };
            assert!(matches!(
                route(Some(7), || inspect(a, a, b), || panic!("settled pane")),
                Route::Intercept(target, scope) if target == composer && scope.generation == 7
            ));
            for (selected, header, sidebar) in [(b, a, b), (b, b, b), (b, b, a)] {
                let target = Pending { composer, ..pending() };
                let other = Pending {
                    composer: sibling,
                    ticket: 3,
                    ..pending()
                };
                PENDING.set(vec![target, other]);
                let read = || inspect(selected, header, sidebar);
                assert!(matches!(route(Some(7), read, || true), Route::Retry));
                assert!(take(2).is_none());
                assert_eq!(take(3).unwrap().composer, sibling);
                assert!(matches!(route(Some(7), read, || false), Route::Native));
            }
        }
    }

    #[test]
    fn submitting_in_another_pane_cannot_cancel_or_replay_the_first_ticket() {
        let request = pending();
        let now = request.deadline - LIMIT;
        let main = request.composer;
        let side = Composer {
            owner: Some(owner::Owner::Sidebar),
            channel: main.channel + 1,
            ..main
        };
        PENDING.set(vec![request]);
        assert!(!reserve(&pending(), now));
        assert!(reserve(
            &Pending {
                composer: side,
                ..pending()
            },
            now
        ));
        assert_eq!(take(2).unwrap().composer, main);
        assert!(take(2).is_none());
    }

    #[test]
    fn locates_native_composer_submit_before_validation() {
        use crate::utils::pins::{Offset, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let fields = super::super::locate(&image).unwrap();
        let submit = locate(&image, &fields).unwrap();
        let mut pins = Pins::open(&image, "composer_submit");
        pins.address("entry", submit.entry);
        pins.pin("interaction_offset", Offset(submit.interaction));
    }
}
