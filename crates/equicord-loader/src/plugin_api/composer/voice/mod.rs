// A recording begins through the Workspace command behind the microphone
// control, from a plugin button's click or startVoiceRecording. Both need the
// foreground main window, its focused chat and a closed recorder. Stopping
// opens Phoenix's own preview. Plugins never read audio. Phoenix owns
// permission checks, capture, preview, discard and Send.
mod locate;
mod phase;

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::{ACCOUNT, Composer, FIELDS, Fields, PANE_TYPE, attachments, entity_state, owner, queue_window_edit};
use crate::api::RequestScope;
use crate::components::gpui::{self, Div, Gpui};
use crate::patches::open_channel;
use crate::plugin_api::extensions::{self, ExtensionEntry};
use crate::plugin_api::{localization, notifications, user_settings};
use crate::plugins::natives;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

const ACTION_ID: &str = "record-voice-message";
const LABEL: &str = "Record Voice Message";

struct Bar {
    site: usize,
    getter: usize,
    channel: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Recording {
    pub(super) view: u64,
    pub(super) phase: Option<&'static str>,
}

impl Recording {
    fn update(&mut self, current: Self) -> bool {
        if self.view == 0 || self.view != current.view || self.phase == current.phase {
            return false;
        }
        *self = current;
        true
    }
}

#[derive(Clone, Copy)]
struct Action {
    context: usize,
    gate: usize,
    focused: usize,
    command: usize,
}

static BAR: OnceLock<Bar> = OnceLock::new();
static ACTION: OnceLock<Action> = OnceLock::new();
static QUEUED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Frame {
    pane: usize,
    channel: u64,
    window: usize,
    cx: usize,
    recorder: Option<Recording>,
    fresh: Option<Composer>,
}

thread_local! {
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
    static TOOLTIP: std::cell::RefCell<(String, String)> = const { std::cell::RefCell::new((String::new(), String::new())) };
}

pub(in crate::plugin_api) struct Draw(Option<Frame>);

/// # Safety
/// The pane and Context stay live until the draw guard is dropped on this thread.
pub(in crate::plugin_api) unsafe fn begin_draw(pane: usize, channel: u64, window: usize, cx: usize) -> Draw {
    Draw(FRAME.replace(Some(Frame {
        pane,
        channel,
        window,
        cx,
        recorder: None,
        fresh: None,
    })))
}

impl Drop for Draw {
    fn drop(&mut self) {
        FRAME.set(self.0);
    }
}

pub(super) fn observed(channel: u64) -> Option<Recording> {
    FRAME.get().filter(|frame| frame.channel == channel)?.recorder
}

// A button is built before remember() publishes the editor. Reserve an
// identity only for a new mount. An existing mount must never be restored
// if its pane closes between drawing the control and publishing the editor.
fn button_mount(composer: Composer, previous: Option<Composer>) -> usize {
    if let Some(previous) = previous.filter(|&old| super::same_mount(composer, old)) {
        return previous.mount;
    }
    if let Some(fresh) = reserved_mount(composer) {
        return fresh.mount;
    }
    let mount = super::next_mount();
    if let Some(mut frame) = FRAME.get() {
        frame.fresh = Some(Composer { mount, ..composer });
        FRAME.set(Some(frame));
    }
    mount
}

pub(super) fn reserved_mount(composer: Composer) -> Option<Composer> {
    FRAME.get()?.fresh.filter(|&fresh| super::same_mount(composer, fresh))
}

type Query = extern "C-unwind" fn(*mut u32, u64, *mut c_void, u32, u32, *mut c_void) -> *mut u32;
type Context = extern "C-unwind" fn(*mut c_void) -> *mut c_void;
type Allowed = extern "C-unwind" fn(u64, *mut c_void) -> u8;
type Focused = extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void) -> u8;
type Command = extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void);

extern "C-unwind" fn observe(
    out: *mut u32,
    channel: u64,
    client: *mut c_void,
    low: u32,
    high: u32,
    app: *mut c_void,
) -> *mut u32 {
    let bar = BAR
        .get()
        .expect("the recording query is published before replacing the call");
    // SAFETY: the replacement forwards all six arguments. The caller still owns the returned element.
    let query: Query = unsafe { std::mem::transmute(bar.getter) };
    let result = query(out, channel, client, low, high, app);
    if result == out
        && let Some(frame) = FRAME.get().filter(|frame| frame.channel == channel)
    {
        // SAFETY: the composer tests the first u32 for a populated element. A missing bar initializes only this tag.
        let recorder = unsafe {
            let view = if out.read_unaligned() == 0 {
                0
            } else {
                out.cast::<u64>().read_unaligned()
            };
            Some(phase::snapshot(app, channel, view))
        };
        FRAME.set(Some(Frame { recorder, ..frame }));
    }
    result
}

impl Action {
    /// # Safety
    /// The pane and its own Context are both borrowed by the same draw or GPUI update.
    unsafe fn allowed(self, pane: *mut c_void, cx: *mut c_void, channel: u64) -> bool {
        let Some(tray) = attachments::removal() else {
            return false;
        };
        // SAFETY: this is the Attach menu's channel guard and exact availability query.
        unsafe {
            if tray.channel(pane.cast()) != Some(channel) {
                return false;
            }
            let context: Context = std::mem::transmute(self.context);
            let allowed: Allowed = std::mem::transmute(self.gate);
            allowed(channel, context(cx)) == 1
        }
    }
}

fn recorder_instance(meta: &Value, sidebar: bool) -> Option<&str> {
    if meta["nativeAction"] != ACTION_ID || meta["disabled"] == true {
        return None;
    }
    match meta.get("chat").and_then(Value::as_str) {
        None | Some("any") => {}
        Some("main") if !sidebar => {}
        _ => return None,
    }
    meta["instance"].as_str()
}

fn tooltip() -> String {
    let locale = user_settings::get_setting("localization", "locale");
    let key = locale.as_str().unwrap_or("en-US");
    TOOLTIP.with_borrow_mut(|cached| {
        if cached.0 != key || cached.1.is_empty() {
            let labels = localization::native_labels(&json!({"common":[LABEL],"shared":[LABEL]}));
            *cached = (key.to_owned(), labels[LABEL].as_str().unwrap_or(LABEL).to_owned());
        }
        cached.1.clone()
    })
}

pub(in crate::plugin_api) fn button(g: &Gpui, entry: &ExtensionEntry) -> Option<Div> {
    let action = ACTION.get()?;
    let frame = FRAME.get()?;
    let owner = owner::current(frame.channel)?;
    let sidebar = owner == owner::Owner::Sidebar;
    let instance = recorder_instance(&entry.meta, sidebar)?;
    if frame.window == 0
        || frame.window != Gpui::main_window()
        || frame.recorder.is_some_and(|bar| bar.view != 0)
        || !extensions::is_snowflake(frame.channel)
    {
        return None;
    }
    let fields = FIELDS.get()?;
    // SAFETY: begin_draw scopes both borrows to this thread and draw.
    let composer = unsafe {
        let cx = frame.cx as *mut c_void;
        if !action.allowed(frame.pane as *mut c_void, cx, frame.channel) {
            return None;
        }
        Composer {
            account: ACCOUNT.load(Ordering::Acquire),
            mount: 0,
            channel: frame.channel,
            owner: Some(owner),
            window: frame.window,
            view: cx.cast::<u64>().add(1).cast::<[u64; 4]>().read_unaligned(),
            handle: ((frame.pane + fields.editor) as *const [u64; 4]).read_unaligned(),
        }
    };
    let previous = super::PANES
        .lock()
        .ok()?
        .get(&composer.handle[0])
        .map(|pane| pane.composer);
    let mount = button_mount(composer, previous);
    let arg = serde_json::to_string(&(
        entry.owner.as_str(),
        entry.id.as_str(),
        instance,
        frame.channel,
        composer.view[0],
        composer.account,
        mount,
        sidebar,
    ))
    .ok()?;
    let place = gpui::interned(&format!("chat_button\x1f{}\x1f{}", entry.owner, entry.id)).ok()?;
    let (color, hover, bg) = Gpui::bar_icon_colors(&Value::Null, false);
    let icon = g.valid_icon(&json!({"icon":"icons/Microphone.svg"}))?;
    let glyph = g.hover_icon(icon, 20.0, color, hover);
    Some(g.slot_glyph_button_owned(place, &arg, &tooltip(), glyph, 32.0, 4.0, bg, click))
}

fn registered(plugin: &str, id: &str, instance: &str, sidebar: bool) -> bool {
    let [matches] = extensions::visible_matching(["chat_button"], |entry| {
        entry.owner == plugin && entry.id == id && recorder_instance(&entry.meta, sidebar) == Some(instance)
    });
    !matches.is_empty()
}

struct Queued;
impl Drop for Queued {
    fn drop(&mut self) {
        QUEUED.store(false, Ordering::Release);
    }
}

fn focused_owner(mode: u8) -> Option<owner::Owner> {
    match mode {
        0 => Some(owner::Owner::Main),
        1 => Some(owner::Owner::Sidebar),
        _ => None,
    }
}

fn ready_to_record(foreground: usize, current: Option<usize>, recorder: Option<Recording>) -> bool {
    current == Some(foreground) && recorder == Some(Recording { view: 0, phase: None })
}

fn available(composer: Composer, foreground: usize) -> bool {
    let recorder = super::drawn(composer, |pane| pane.recorder).flatten();
    ready_to_record(foreground, notifications::card::foreground_window(), recorder)
}

fn click(arg: &str) {
    let Ok((plugin, id, instance, channel, view, account, mount, sidebar)) =
        serde_json::from_str::<(String, String, String, u64, u64, usize, usize, bool)>(arg)
    else {
        return;
    };
    let Some(composer) = owner::target(channel) else {
        return;
    };
    if composer.mount != mount
        || composer.view[0] != view
        || composer.account != account
        || composer.owner != focused_owner(u8::from(sidebar))
        || !registered(&plugin, &id, &instance, sidebar)
    {
        return;
    }
    queue_start(composer, RequestScope::account(), move || {
        registered(&plugin, &id, &instance, sidebar)
    });
}

// Run the Workspace command when the requested chat is still the focused,
// foreground pane with a closed recorder, both now and when the task runs.
fn queue_start(composer: Composer, scope: RequestScope, still: impl Fn() -> bool + Send + 'static) -> bool {
    let (Some(action), Some(access), Some(fields)) = (ACTION.get(), owner::access(), FIELDS.get()) else {
        return false;
    };
    let Some(foreground) = notifications::card::foreground_window() else {
        return false;
    };
    let channel = composer.channel;
    let view = composer.view[0];
    let sidebar = composer.owner == Some(owner::Owner::Sidebar);
    if composer.owner.is_none() || !available(composer, foreground) || QUEUED.swap(true, Ordering::AcqRel) {
        return false;
    }
    let queued = Queued;
    queue_window_edit(composer, scope, move |app, window| {
        let _queued = queued;
        let mut allowed = false;
        open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
            // SAFETY: GPUI leases the exact pane and Context for this recheck.
            allowed = unsafe { action.allowed(pane, cx, channel) };
        });
        let workspace_id = open_channel::workspace_accessory_id();
        // SAFETY: the pane lease has ended. Skip a leased or missing Workspace.
        if !allowed || workspace_id == 0 || unsafe { entity_state(fields, app as usize, workspace_id) }.is_null() {
            return;
        }
        open_channel::update_workspace(app, |workspace, cx| {
            // SAFETY: the Workspace keyboard action takes these same three borrows.
            // Recheck both its focused pane and the resolved native view before it runs.
            unsafe {
                let focused: Focused = std::mem::transmute(action.focused);
                let mode = focused(workspace, window, app);
                if focused_owner(mode) != composer.owner
                    || access.view(workspace.cast(), sidebar) != Some(view)
                    || owner::target(channel) != Some(composer)
                    || !available(composer, foreground)
                    || !still()
                {
                    return;
                }
                let command: Command = std::mem::transmute(action.command);
                command(workspace, window, cx);
            }
        });
    })
    .is_ok()
}

fn start(args: &Value, scope: RequestScope) -> Result<Value, String> {
    let channel = super::id(&args[0]).ok_or("Expected a channel ID")?;
    Ok(owner::target(channel)
        .is_some_and(|composer| queue_start(composer, scope, || true))
        .into())
}

fn stop(args: &Value, scope: RequestScope) -> Result<Value, String> {
    let channel = super::id(&args[0]).ok_or("Expected a channel ID")?;
    let Some(composer) = owner::target(channel) else {
        return Ok(false.into());
    };
    let Some(Recording {
        view,
        phase: Some("recording"),
    }) = super::drawn(composer, |pane| pane.recorder).flatten()
    else {
        return Ok(false.into());
    };
    if !phase::can_finish() {
        return Ok(false.into());
    }
    queue_window_edit(composer, scope, move |app, _| {
        // SAFETY: queued edits run on the GPUI thread outside any update,
        // after the chat input was confirmed to still be open.
        if !unsafe { phase::finish(app, view, channel) } {
            crate::log("composer: the voice recording had already ended");
        }
    })?;
    Ok(true.into())
}

pub(super) fn install(image: &Image, composer: usize, fields: &Fields) -> Result<(), String> {
    let bar = locate::bar(image, composer, fields)?;
    let finishes = match phase::install(image, &bar) {
        Ok(()) => phase::can_finish(),
        Err(reason) => {
            crate::log(&format!("Voice recorder phase unavailable: {reason}"));
            false
        }
    };
    replace_direct_call(image, bar.site, bar.getter, observe as *const () as usize, || {
        BAR.set(bar).map_err(|_| "recording bar already observed")
    })?;
    let access = owner::access().ok_or("no panel lookup for recorder")?;
    if attachments::removal().is_none() || !notifications::app_tasks_available() {
        return Err("no live pane check or GPUI queue for recorder".into());
    }
    let action = locate::action(image, fields, access)?;
    ACTION.set(action).map_err(|_| "voice control already registered")?;
    natives::register("canRecordVoiceMessage", |_| Ok(json!(true)));
    natives::register_scoped("startVoiceRecording", start);
    if finishes {
        natives::register("canStopVoiceRecording", |_| Ok(json!(true)));
        natives::register_scoped("stopVoiceRecording", stop);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_commands_require_a_foreground_pane_with_a_closed_recorder() {
        let closed = Some(Recording { view: 0, phase: None });
        assert!(ready_to_record(1, Some(1), closed));
        assert!(!ready_to_record(1, None, closed));
        assert!(!ready_to_record(1, Some(2), closed));
        assert!(!ready_to_record(1, Some(1), None));
        for phase in [None, Some("recording"), Some("preview"), Some("sending")] {
            assert!(!ready_to_record(1, Some(1), Some(Recording { view: 7, phase })));
        }
    }

    #[test]
    fn recorder_button_retains_only_the_same_continuous_editor_mount() {
        let editor = Composer {
            account: 1,
            mount: 0,
            view: [2; 4],
            handle: [3; 4],
            window: 4,
            owner: Some(owner::Owner::Main),
            channel: 5,
        };
        let draw = |current: Composer| {
            // SAFETY: the synthetic frame exercises only the action identity.
            unsafe { begin_draw(0, current.channel, current.window, 0) }
        };
        let first = {
            let _draw = draw(editor);
            let token = button_mount(editor, None);
            let published = super::super::identify_mount(editor, &mut Default::default());
            assert_eq!(token, published.mount);
            published
        };
        {
            let _draw = draw(editor);
            assert_eq!(button_mount(editor, Some(first)), first.mount);
            // A close during this draw cannot revive the previous mount.
            assert!(reserved_mount(editor).is_none());
        }
        for changed in [
            Composer { window: 9, ..editor },
            Composer {
                handle: [9; 4],
                ..editor
            },
            Composer {
                owner: Some(owner::Owner::Sidebar),
                ..editor
            },
        ] {
            let _draw = draw(changed);
            assert_ne!(button_mount(changed, Some(first)), first.mount);
            assert!(reserved_mount(editor).is_none());
        }
        let _reopened = draw(editor);
        assert_ne!(button_mount(editor, None), first.mount);
    }

    #[test]
    fn recorder_commands_require_the_original_registration_and_pane() {
        const OWNER: &str = "RecorderLease";
        const ID: &str = "record";
        const SLOT: &str = "chat_button";
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let add = || {
            extensions::register(OWNER, SLOT, "", ID, json!({"nativeAction": ACTION_ID, "chat": "main"})).unwrap();
        };
        let instance = || {
            extensions::with_visible_meta(SLOT, OWNER, ID, |meta| meta["instance"].as_str().map(str::to_owned)).unwrap()
        };
        add();
        let first = instance();
        assert!(registered(OWNER, ID, &first, false));
        assert!(!registered(OWNER, ID, &first, true));
        add();
        let second = instance();
        assert!(!registered(OWNER, ID, &first, false));
        assert!(registered(OWNER, ID, &second, false));
        assert!(extensions::update(
            OWNER,
            SLOT,
            "",
            ID,
            json!({"chat":"any","instance":first})
        ));
        let both = instance();
        assert!(!registered(OWNER, ID, &first, false));
        assert!(!registered(OWNER, ID, &second, false));
        assert!(registered(OWNER, ID, &both, true));
        assert!(extensions::update(OWNER, SLOT, "", ID, json!({"disabled":true})));
        assert!(!registered(OWNER, ID, &both, true));
        extensions::clear_owner(OWNER);
        add();
        assert!(!registered(OWNER, ID, &both, false));
        assert!(!registered(OWNER, ID, &first, false));
        extensions::clear_owner(OWNER);
    }

    #[test]
    fn recorder_natives_refuse_malformed_and_unmounted_channels() {
        let scope = RequestScope::account;
        for native in [start, stop] {
            assert!(native(&json!([]), scope()).is_err());
            assert!(native(&json!(["not an id"]), scope()).is_err());
            assert!(native(&json!([1234567890123456789u64]), scope()).is_err());
            assert_eq!(native(&json!(["1234567890123456789"]), scope()).unwrap(), json!(false));
        }
        assert!(!QUEUED.load(Ordering::Acquire), "a refused start never holds the queue");
    }

    #[test]
    fn recorder_commands_only_target_the_two_verified_focus_modes() {
        assert_eq!(focused_owner(0), Some(owner::Owner::Main));
        assert_eq!(focused_owner(1), Some(owner::Owner::Sidebar));
        for mode in [2, 3, u8::MAX] {
            assert_eq!(focused_owner(mode), None);
        }
    }

    #[test]
    fn native_recorder_signal_stays_with_its_draw() {
        // SAFETY: no native access is made in these synthetic frames.
        let _outer = unsafe { begin_draw(0, 1, 0, 0) };
        let frame = FRAME.get().unwrap();
        let recorder = Some(Recording {
            view: 2,
            phase: Some("preview"),
        });
        FRAME.set(Some(Frame { recorder, ..frame }));
        assert_eq!(observed(1), recorder);
        assert_eq!(observed(2), None);
        {
            // SAFETY: same as above, no native access.
            let _inner = unsafe { begin_draw(0, 2, 0, 0) };
            assert_eq!(observed(1), None);
            assert_eq!(observed(2), None);
        }
        assert_eq!(observed(1), recorder);
    }

    #[test]
    fn locates_native_voice_recording_bar_and_command() {
        use crate::utils::pins::Pins;
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let fields = super::super::locate(&image).unwrap();
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let access = owner::locate(&image).unwrap();
        let bar = locate::bar(&image, composer, &fields).unwrap();
        let action = locate::action(&image, &fields, &access).unwrap();
        let mut pins = Pins::open(&image, "composer_voice");
        pins.address("site", bar.site);
        pins.address("getter", bar.getter);
        pins.address("context", action.context);
        pins.address("gate", action.gate);
        pins.address("focused", action.focused);
        pins.address("command", action.command);
    }
}
