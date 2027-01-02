#[cfg(feature = "quickjs")]
mod engine;
#[cfg(not(feature = "quickjs"))]
#[path = "stardust.rs"]
mod engine;
mod host;
pub(crate) mod playback;
#[cfg(feature = "quickjs")]
mod prelude_bytecode;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod shortcuts;
#[cfg(not(feature = "quickjs"))]
pub(crate) use engine::fetch_public;

use std::borrow::Cow;
use std::collections::BTreeMap;
#[cfg(feature = "quickjs")]
use std::collections::BTreeSet;
use std::path::PathBuf;
#[cfg(windows)]
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use crate::api::gateway::Verdict;
use crate::api::settings_model;
use crate::patches::declared;
use crate::plugins::{self, Dev};
use crate::utils::image::Image;
use crate::{home, log};

include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

// How long a Phoenix thread may wait on plugins before its data goes through unchanged.
// One-time multi-megabyte session bootstrap payloads (READY / READY_SUPPLEMENTAL) need more
// headroom for JSON parse/stringify across plugins than hot-path message events.
const BEFORE_LIMIT: Duration = Duration::from_millis(100);
const READY_BEFORE_LIMIT: Duration = Duration::from_millis(1500);

pub(crate) fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() / 4) * 3);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in s.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

pub(crate) fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn before_limit(event: &str) -> Duration {
    match event {
        "READY" | "READY_SUPPLEMENTAL" => READY_BEFORE_LIMIT,
        _ => BEFORE_LIMIT,
    }
}

pub enum Task {
    #[cfg(windows)]
    ToolboxClick {
        owner: &'static plugins::Plugin,
        label: &'static str,
    },
    #[cfg(windows)]
    ToolboxRefresh,
    #[cfg(all(windows, target_arch = "x86_64"))]
    Shortcut(shortcuts::Action),
    #[cfg(all(windows, target_arch = "x86_64"))]
    ProfileDraft(Box<crate::plugin_api::profile_sections::draft::Action>),
    EditPaste(Box<crate::patches::edit_attachments::paste::Action>),
    Before {
        event: String,
        data: String,
        account: Option<u64>,
        deadline: Instant,
        reply: SyncSender<Verdict>,
        ticket: Option<SubmitTicket>,
    },
    #[cfg(any(all(windows, target_arch = "x86_64"), all(test, feature = "quickjs")))]
    HandleSubmit {
        owner: String,
        callback: u32,
        ticket: usize,
        scope: SubmitTicket,
        deadline: Instant,
    },
    After {
        event: String,
        data: String,
        account: Option<u64>,
    },
    LocalActivity {
        id: String,
        activity: Value,
    },
    // Carries nothing. The engine taking it shows the JS thread runs again.
    Alive,
    #[cfg(all(test, feature = "quickjs"))]
    MirrorBarrier(SyncSender<()>),
    RefreshSurface {
        owner: String,
        surface: String,
    },
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    RenderSurface {
        surface: &'static str,
        deadline: Instant,
        reply: SyncSender<()>,
    },
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    SurfaceFrame {
        window: u64,
        elements: String,
    },
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    SurfacePointer {
        surface: &'static str,
        element: u64,
        event: crate::plugin_api::surface_classes::SurfaceEvent,
        input: crate::plugin_api::surface_classes::MouseData,
        targets: crate::plugin_api::surface_classes::PointerTargets,
        flags: u8,
        deadline: Instant,
        reply: SyncSender<u8>,
    },
    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    SurfaceFocus {
        path: Vec<(u64, &'static str)>,
        event: crate::plugin_api::surface_classes::SurfaceEvent,
        target: crate::plugin_api::surface_classes::FocusTarget,
        related: Option<crate::plugin_api::surface_classes::FocusTarget>,
    },
    Setting(String),
    Image {
        request: host::FileRequest,
        result: Result<crate::plugin_api::images::Output, String>,
        slot: crate::plugin_api::images::Slot,
    },
    NetworkReply(host::NetworkReply),
    UserSettingsLoaded(Option<String>, Result<String, String>),
    Settled {
        plugin: String,
        id: u32,
        json: String,
    },
    // Unloads the plugin with this name, then loads the source if there is one.
    Reload {
        name: String,
        source: Option<Source>,
    },
    // check is a setting's key and the value the user entered, None asks how the settings show.
    CheckSettings {
        plugin: String,
        check: Option<(String, String)>,
        deadline: Instant,
        reply: SyncSender<Option<String>>,
    },
    RenderUi {
        plugin: String,
        key: String,
        deadline: Instant,
        reply: SyncSender<Option<String>>,
    },
    UiAction {
        plugin: String,
        key: String,
        action: String,
        value: Option<String>,
        reply: SyncSender<()>,
    },
    LocalWsEvent {
        plugin: String,
        id: u64,
        kind: String,
        data: String,
    },
    AudioEvent {
        plugin: String,
        id: u32,
        kind: &'static str,
        data: String,
        scope: crate::api::RequestScope,
    },
    // Internal wake sentinel pushed to TASKS to wake a sleeping engine when HIGH_TASKS receives work.
    Wake,
}

pub struct Source {
    name: String,
    manifest: Value,
    authors: &'static [Dev],
    tags: &'static [&'static str],
    search_terms: &'static [&'static str],
    enabled: bool,
    required: bool,
    vencord: bool,
    modified: bool,
    userplugin: bool,
    patches: Vec<Value>,
    code: Cow<'static, str>,
}

impl Source {
    fn enabled(&self) -> bool {
        plugins::is_enabled(&self.name, self.required, self.enabled)
    }
}

static TASKS: Mutex<Option<Sender<Task>>> = Mutex::new(None);
static HIGH_TASKS: Mutex<Option<Sender<Task>>> = Mutex::new(None);
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

fn send(task: Task) -> bool {
    let sender = TASKS.lock().ok().and_then(|tasks| tasks.clone());
    sender.is_some_and(|sender| sender.send(task).is_ok())
}

// Unsaved text belongs only to the clicked action. A gateway event would
// expose it to every plugin listening to extension clicks.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn dispatch_profile_draft(action: crate::plugin_api::profile_sections::draft::Action) {
    send(Task::ProfileDraft(Box::new(action)));
}

pub(crate) fn dispatch_edit_paste(action: crate::patches::edit_attachments::paste::Action) {
    send(Task::EditPaste(Box::new(action)));
}

#[test]
fn edit_paste_delivers_only_to_the_original_bundled_worker() {
    use crate::patches::edit_attachments::paste;

    let _home = settings_model::tests::Home::new("private-edit-paste");
    settings_model::set("plugins.AddAttachments.enabled", true);
    let subscriber = |name: &str, userplugin| {
        let code = r#"
            // @name Fixture
            // @enabled true
            equicord.definePlugin({
                gateway: {
                    "equicord:edit-paste"({ channelId, messageId, files }) {
                        const { name, bytesBase64 } = files[0];
                        equicord.storage.set("seen", [channelId, messageId, name, bytesBase64]);
                    }
                }
            });
        "#
        .replace("Fixture", name);
        parse(&code, userplugin).unwrap()
    };
    let mut engine = engine::Engine::new().unwrap();
    engine.load(subscriber("PasteObserver", false));
    assert!(paste::fixture().is_none());
    engine.load(subscriber("AddAttachments", false));
    let action = paste::fixture().unwrap();
    engine.handle(Task::EditPaste(Box::new(action)));
    let value: Value = serde_json::from_str(&host::read_storage("AddAttachments").unwrap()).unwrap();
    assert_eq!(value["seen"], json!(["20", "30", "image.gif", "R0lGOA=="]));
    assert!(host::read_storage("PasteObserver").is_none());
    let queued = paste::fixture().unwrap();
    drop(engine);
    assert!(queued.target().is_none());
    plugins::unregister("PasteObserver");
    plugins::unregister("AddAttachments");

    let mut replacement = engine::Engine::new().unwrap();
    replacement.load(subscriber("AddAttachments", true));
    assert!(paste::fixture().is_none());
    drop(replacement);
    plugins::unregister("AddAttachments");
    crate::patches::edit_attachments::clear_account();
}

#[test]
fn image_to_gif_transcodes_thirteen_320_pixel_frames_without_raw_worker_transit() {
    use crate::plugin_api::images::{Job, Output};
    use image::{Delay, Frame, Rgba, RgbaImage};

    let _home = settings_model::tests::Home::new("image-transcode");
    let frames = (0..13)
        .map(|i| {
            let image = RgbaImage::from_pixel(320, 320, Rgba([i, 0, 0, 255]));
            Frame::from_parts(image, 0, 0, Delay::from_numer_denom_ms(40, 1))
        })
        .collect();
    let Output::Bytes(source) = Job::Gif(frames).run().unwrap() else {
        panic!()
    };
    // Thirteen input frames exceed Stardust's 5 MiB raw buffer budget.
    #[cfg(not(feature = "quickjs"))]
    assert!(Job::Decode(source.clone()).run().is_err());
    let code = r#"
        // @name GifWorker
        // @enabled true
        equicord.definePlugin({
            async start() {
                const bytes = new Uint8Array(SOURCE_BYTES);
                try {
                    const gif = await equicord.images.toGif(bytes, 160, 160);
                    equicord.storage.set("header", [gif[0], gif[1], gif[2]]);
                } catch (error) {
                    equicord.storage.set("error", String(error));
                }
            }
        });
    "#
    .replace("SOURCE_BYTES", &serde_json::to_string(&source).unwrap());
    let mut engine = engine::Engine::new().unwrap();
    let plugin = parse(&code, false).unwrap();
    let (tx, rx) = channel();
    let previous = TASKS.lock().unwrap().replace(tx);
    engine.load(plugin);
    let response = rx.recv_timeout(Duration::from_secs(10));
    *TASKS.lock().unwrap() = previous;
    let task = response.unwrap();
    let Task::Image {
        result: Ok(Output::Bytes(gif)),
        ..
    } = &task
    else {
        panic!("expected encoded GIF bytes")
    };
    let Output::Frames(frames) = Job::Decode(gif.clone()).run().unwrap() else {
        panic!()
    };
    assert_eq!(frames.len(), 13);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.buffer().dimensions(), (160, 160));
        assert_eq!(frame.buffer()[(0, 0)], Rgba([index as u8, 0, 0, 255]));
        assert_eq!(frame.delay(), Delay::from_numer_denom_ms(40, 1));
    }
    engine.handle(task);
    drop(engine);
    let storage = host::read_storage("GifWorker").expect("GIF worker did not settle the image request");
    let storage: Value = serde_json::from_str(&storage).unwrap();
    assert_eq!(storage, json!({"header":b"GIF"}));
    plugins::unregister("GifWorker");
}

#[cfg(windows)]
type ToolboxRow = (&'static str, Option<bool>);

#[cfg(windows)]
type ToolboxChoice = (&'static str, &'static str, bool);

#[cfg(windows)]
struct ToolboxActions {
    owner: &'static plugins::Plugin,
    rows: Arc<[ToolboxRow]>,
    groups: BTreeMap<&'static str, Arc<[ToolboxChoice]>>,
}

#[cfg(windows)]
static TOOLBOX: Mutex<BTreeMap<&'static str, ToolboxActions>> = Mutex::new(BTreeMap::new());

#[cfg(windows)]
fn update_toolbox(owner: &'static plugins::Plugin, data: &str) {
    use crate::components::gpui::interned;
    type Item = (String, Option<bool>, Vec<(String, String, bool)>);
    let Ok(items) = serde_json::from_str::<Vec<Item>>(data) else {
        return;
    };
    let mut groups = BTreeMap::new();
    let rows: Arc<[ToolboxRow]> = items
        .into_iter()
        .filter_map(|(label, checked, choices)| {
            let label = interned(&label).ok()?;
            if !choices.is_empty() {
                let options: Arc<[ToolboxChoice]> = choices
                    .into_iter()
                    .filter_map(|(id, text, selected)| Some((interned(&id).ok()?, interned(&text).ok()?, selected)))
                    .collect();
                if options.is_empty() {
                    return None;
                }
                groups.insert(label, options);
            }
            Some((label, checked))
        })
        .collect();
    let mut toolbox = TOOLBOX.lock().unwrap_or_else(|error| error.into_inner());
    if toolbox
        .get(owner.name)
        .filter(|actions| std::ptr::eq(actions.owner, owner))
        .map_or(rows.is_empty(), |actions| {
            actions.rows == rows && actions.groups == groups
        })
    {
        return;
    }
    if rows.is_empty() {
        toolbox.remove(owner.name);
    } else {
        toolbox.insert(owner.name, ToolboxActions { owner, rows, groups });
    }
    drop(toolbox);
    let _ = crate::plugin_api::notifications::on_app(crate::components::gpui::Gpui::notify_current_view);
}

#[cfg(windows)]
fn with_toolbox<T: Default>(plugin: &plugins::Plugin, read: impl FnOnce(&ToolboxActions) -> T) -> T {
    TOOLBOX
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(plugin.name)
        .filter(|actions| std::ptr::eq(actions.owner, plugin) && plugin.enabled())
        .map(read)
        .unwrap_or_default()
}

#[cfg(windows)]
pub(crate) fn toolbox_rows(plugin: &plugins::Plugin) -> Arc<[ToolboxRow]> {
    with_toolbox(plugin, |actions| actions.rows.clone())
}

#[cfg(windows)]
pub(crate) fn toolbox_choices(plugin: &plugins::Plugin, label: &str) -> Arc<[ToolboxChoice]> {
    with_toolbox(plugin, |actions| actions.groups.get(label).cloned().unwrap_or_default())
}

#[cfg(windows)]
pub(crate) fn toolbox_click(owner: &'static plugins::Plugin, label: &'static str) {
    if with_toolbox(owner, |actions| {
        actions
            .rows
            .iter()
            .any(|row| row.0 == label && !actions.groups.contains_key(label))
            || actions
                .groups
                .values()
                .any(|options| options.iter().any(|choice| choice.0 == label))
    }) {
        send(Task::ToolboxClick { owner, label });
    }
}

#[cfg(windows)]
pub(crate) fn refresh_toolbox() {
    send(Task::ToolboxRefresh);
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) fn surface_frame(window: u64, elements: String) -> bool {
    send_priority(Task::SurfaceFrame { window, elements })
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) fn render_surface(surface: &'static str, deadline: Instant) {
    if Instant::now() >= deadline {
        return;
    }
    let (reply, answer) = sync_channel(1);
    if send_priority(Task::RenderSurface {
        surface,
        deadline,
        reply,
    }) {
        let _ = answer.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) fn surface_pointer(
    surface: &'static str,
    element: u64,
    event: crate::plugin_api::surface_classes::SurfaceEvent,
    input: crate::plugin_api::surface_classes::MouseData,
    targets: crate::plugin_api::surface_classes::PointerTargets,
    flags: u8,
    deadline: Instant,
) -> u8 {
    if Instant::now() >= deadline {
        return flags;
    }
    let (reply, answer) = sync_channel(1);
    // Frames, focus notifications and pointer capture share the queue so
    // capture can use the mount that GPUI drew before dispatching this input.
    if !send_priority(Task::SurfacePointer {
        surface,
        element,
        event,
        input,
        targets,
        flags,
        deadline,
        reply,
    }) {
        return flags;
    }
    answer
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or(flags)
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) fn surface_focus(
    path: &[(u64, &'static str)],
    event: crate::plugin_api::surface_classes::SurfaceEvent,
    target: crate::plugin_api::surface_classes::FocusTarget,
    related: Option<crate::plugin_api::surface_classes::FocusTarget>,
) {
    if !path.is_empty() {
        send_priority(Task::SurfaceFocus {
            path: path.to_vec(),
            event,
            target,
            related,
        });
    }
}

fn update_message(channel_id: &str, message_id: &str, patch: Value) -> bool {
    if !crate::api::state::patch_message(channel_id, message_id, &patch) {
        return false;
    }
    if let Value::Object(mut fields) = patch
        && !fields.is_empty()
    {
        fields.insert("id".to_owned(), Value::from(message_id));
        fields.insert("channel_id".to_owned(), Value::from(channel_id));
        send_after("MESSAGE_UPDATE", Value::Object(fields).to_string());
    }
    true
}

fn send_priority(task: Task) -> bool {
    let high = HIGH_TASKS.lock().ok().and_then(|tasks| tasks.clone());
    if let Some(high_sender) = high {
        if high_sender.send(task).is_ok() {
            if !WAKE_PENDING.swap(true, Ordering::SeqCst) {
                let _ = send(Task::Wake);
            }
            return true;
        }
        return false;
    }
    send(task)
}

fn clear_wake() {
    WAKE_PENDING.store(false, Ordering::SeqCst);
}

const AFTER_QUEUE: usize = 4096;
static AFTER_QUEUED: AtomicUsize = AtomicUsize::new(0);
static AFTER_DROPPED: AtomicUsize = AtomicUsize::new(0);
static DROPS_REPORTED: Mutex<Option<Instant>> = Mutex::new(None);
const DROPS_REPORTED_EVERY: Duration = Duration::from_secs(10);

thread_local! {
    static CLICK_ACCOUNT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

// The same click feeds native handlers and both JS queues. A nested click
// or an account change in a handler must not relabel an older selection.
pub(crate) fn message_click(account: u64, data: String) -> Option<Verdict> {
    use crate::api::{gateway, state};

    struct Scope(Option<u64>);
    impl Drop for Scope {
        fn drop(&mut self) {
            CLICK_ACCOUNT.set(self.0);
        }
    }

    let _scope = Scope(CLICK_ACCOUNT.replace(Some(account)));
    if state::account_generation() != account {
        return None;
    }
    if gateway::has_after(gateway::MESSAGE_CLICK) {
        gateway::emit(gateway::MESSAGE_CLICK, &data);
    }
    if state::account_generation() != account {
        return None;
    }
    gateway::local(gateway::MESSAGE_CLICK, data).filter(|_| state::account_generation() == account)
}

fn before_account(event: &str) -> Option<u64> {
    (event == crate::api::gateway::MESSAGE_CLICK).then(|| {
        CLICK_ACCOUNT
            .get()
            .unwrap_or_else(crate::api::state::account_generation)
    })
}

fn after_account(event: &str) -> Option<u64> {
    if let Some(account) = before_account(event) {
        return Some(account);
    }
    // Dispatch::finish ingests READY and USER_UPDATE before queuing their
    // observers. These frames therefore belong to the newly active account.
    (!event.starts_with("equicord:")
        || event.starts_with("equicord:out:")
        || event.starts_with("equicord:sidebar-chat-")
        || event.starts_with("equicord:channel-")
        || event == "equicord:guild-hydrated"
        || event == "equicord:spoiler-reveal"
        || event.starts_with("equicord:render-message-")
        || matches!(
            event,
            "equicord:reply-hover" | "equicord:mention-hover" | "equicord:message-link-hover"
        )
        || event.starts_with("equicord:extension-")
        || event.starts_with("equicord:notification-"))
    .then(crate::api::state::account_generation)
}

pub(crate) fn send_after(event: &str, data: impl Into<String>) -> bool {
    queue_after(event, data, after_account(event))
}

fn queue_after(event: &str, data: impl Into<String>, account: Option<u64>) -> bool {
    if AFTER_QUEUED.load(Ordering::Relaxed) >= AFTER_QUEUE {
        AFTER_DROPPED.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    AFTER_QUEUED.fetch_add(1, Ordering::Relaxed);
    if send(Task::After {
        event: event.to_owned(),
        data: data.into(),
        account,
    }) {
        return true;
    }
    after_taken();
    false
}

fn after_taken() {
    let waiting = AFTER_QUEUED
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |queued| queued.checked_sub(1))
        .map_or(0, |before| before - 1);
    if AFTER_DROPPED.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Ok(mut reported) = DROPS_REPORTED.lock() else {
        return;
    };
    if waiting > 0 && reported.is_some_and(|at| at.elapsed() < DROPS_REPORTED_EVERY) {
        return;
    }
    *reported = Some(Instant::now());
    drop(reported);
    log(&format!(
        "plugins: {} events never reached plugins, {AFTER_QUEUE} were already waiting",
        AFTER_DROPPED.swap(0, Ordering::Relaxed)
    ));
}

static STALLED: AtomicBool = AtomicBool::new(false);

fn task_done() {
    if STALLED.swap(false, Ordering::Relaxed) {
        log("plugins: the JS thread answers again, plugins see gateway data before Discord again");
    }
}

pub(crate) fn audio_event(plugin: &str, id: u32, kind: &'static str, data: Value, scope: &crate::api::RequestScope) {
    if plugin.is_empty() || !scope.owner_alive() {
        return;
    }
    send_priority(Task::AudioEvent {
        plugin: plugin.to_owned(),
        id,
        kind,
        data: data.to_string(),
        scope: scope.clone(),
    });
}

// A replacement plugin may have reused the same player and request IDs.
// A surviving worker gets only a private cancellation on account change.
fn audio_payload(scope: &crate::api::RequestScope, kind: &'static str, data: String) -> Option<(&'static str, String)> {
    if !scope.owner_alive() {
        return None;
    }
    if !scope.active() {
        let expired = if matches!(kind, "state" | "expiredRequest") {
            "expiredRequest"
        } else {
            "expired"
        };
        return Some((expired, "null".into()));
    }
    Some((kind, data))
}

pub fn dispatch_event(event: &str, data: Value) {
    try_dispatch_event(event, data);
}

pub(crate) fn queue_local_activity(id: String, activity: Value) -> bool {
    send(Task::LocalActivity { id, activity })
}

pub(crate) fn try_dispatch_event(event: &str, data: Value) -> bool {
    let account = after_account(event);
    queue_after(event, data.to_string(), account)
}

/// Keep the generation already validated by the native action through worker delivery.
pub(crate) fn dispatch_account_event(event: &str, data: Value, generation: u64) {
    try_dispatch_account_event(event, data, generation);
}

pub(crate) fn try_dispatch_account_event(event: &str, data: Value, generation: u64) -> bool {
    queue_after(event, data.to_string(), Some(generation))
}

fn after_payload(event: &str, data: String, account: Option<u64>) -> Option<String> {
    if account.is_some_and(|generation| generation != crate::api::state::account_generation()) {
        return None;
    }
    let data = playback::delivery(event, data)?;
    let data = crate::plugin_api::composer::events::delivery(event, data)?;
    let data = crate::plugin_api::member_list_decorators::click_delivery(event, data)?;
    let data = crate::plugin_api::server_list::badge_delivery(event, data)?;
    let data = crate::plugin_api::extensions::picker_delivery(event, data)?;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let data = native_after_payload(event, data)?;
    Some(data)
}

#[test]
fn queued_message_notifications_keep_native_fields_and_drop_old_accounts() {
    use crate::api::{settings_model::tests::LOCK, state};

    let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"1"}}"#);
    let account = state::account_generation();
    let click = json!({"event":{"selectedText":"a 🐎", "heldMs":27, "detail":2}});
    let spoiler = json!({"spanIndex":513, "ctrlKey":true, "shiftKey":false, "altKey":true});
    let render = json!({"request":"9", "factories":[["Owner","key"]], "renderedContent":"sample"});
    let events = [
        ("equicord:message-click", click),
        ("equicord:spoiler-reveal", spoiler),
        ("equicord:render-message-accessories", render),
        (
            "equicord:render-message-popover",
            json!({"request":"10", "authorId":"323456789012345678"}),
        ),
        (
            "equicord:render-message-decorations",
            json!({"request":"11", "compact":true}),
        ),
    ];
    for (event, data) in &events {
        assert_eq!(after_account(event), Some(account));
        let mut payload = data.clone();
        payload["messageId"] = json!("123456789012345678");
        payload["channelId"] = json!("223456789012345678");
        let data = payload.to_string();
        assert_eq!(after_payload(event, data.clone(), Some(account)), Some(data));
    }
    state::ingest("USER_UPDATE", r#"{"id":"2"}"#);
    for (event, data) in events {
        assert!(after_payload(event, data.to_string(), Some(account)).is_none());
    }
    assert!(message_click(account, "{}".to_owned()).is_none());
    assert_eq!(
        before_account(crate::api::gateway::MESSAGE_CLICK),
        Some(state::account_generation())
    );
    state::reset();
}

#[test]
fn queued_account_actions_expire_on_switch_without_altering_public_payloads() {
    use crate::api::{settings_model::tests::LOCK, state};

    let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"1"}}"#);
    let generation = state::account_generation();
    let data = r#"{"owner":"Test","id":"entry"}"#;
    let actions = [
        "READY",
        "MESSAGE_CREATE",
        "equicord:out:PRESENCE_UPDATE",
        "equicord:sidebar-chat-occupancy",
        "equicord:sidebar-chat-closed",
        "equicord:sidebar-chat-unavailable",
        "equicord:channel-mounted",
        "equicord:channel-unmounted",
        "equicord:channel-hydrated",
        "equicord:guild-hydrated",
        "equicord:reply-hover",
        "equicord:mention-hover",
        "equicord:message-link-hover",
        "equicord:extension-click",
        "equicord:extension-action",
        "equicord:extension-context",
        "equicord:notification-click",
        "equicord:notification-close",
    ];
    for event in actions {
        assert_eq!(after_account(event), Some(generation));
        assert_eq!(
            after_payload(event, data.to_owned(), after_account(event)).as_deref(),
            Some(data)
        );
    }
    state::ingest("USER_UPDATE", r#"{"id":"2"}"#);
    for event in actions {
        assert!(after_payload(event, data.to_owned(), Some(generation)).is_none());
        assert!(after_payload(event, data.to_owned(), after_account(event)).is_some());
    }
    assert_eq!(after_account("equicord:streamer-mode"), None);
    assert_eq!(
        after_payload("equicord:streamer-mode", data.to_owned(), None).as_deref(),
        Some(data)
    );
    state::reset();
}

// Native message events can wait in the worker queue through a reload or
// account change. Validate their private payload before calling any owner.
#[cfg(all(windows, target_arch = "x86_64"))]
fn native_after_payload(event: &str, data: String) -> Option<String> {
    use crate::api::gateway;
    use crate::components::gpui::surface_hooks;

    let data = crate::patches::sidebar_chat::delivery(event, data)?;
    let data = crate::plugin_api::member_list_decorators::section_delivery(event, data)?;
    let data = crate::plugin_api::context_menu::attachment_delivery(event, data)?;
    match event {
        gateway::INLINE_LINK_HOVER => surface_hooks::link_hover_delivery(&data),
        gateway::REPLY_PREVIEW_HOVER => surface_hooks::reply_hover_delivery(&data),
        gateway::FORWARD_PREVIEW_HOVER => surface_hooks::forward_hover_delivery(&data),
        _ => crate::plugin_api::message_decorations::selection::delivery(event, data),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn dispatch_input_notification(event: &str) {
    // Keep native input notifications ordered with SurfaceClasses capture.
    send_priority(Task::After {
        event: event.into(),
        data: "{}".into(),
        account: after_account(event),
    });
}

pub(crate) const COMPOSER_SUBMIT: &str = "equicord:composer-submit";
static SUBMIT_GENERATION: AtomicUsize = AtomicUsize::new(0);

// Each plugin owns a separate JS context. Pass the full native snapshot
// through every context, even though a composer handler may return only text.
struct BeforePayload {
    data: String,
    changed: bool,
    submit_result: Option<String>,
}

enum BeforeChange {
    Continue,
    Handled(String),
}

impl BeforePayload {
    fn new(data: String) -> Self {
        Self {
            data,
            changed: false,
            submit_result: None,
        }
    }

    fn replace(&mut self, submitting: bool, next: String, owner: &str) -> Option<BeforeChange> {
        if submitting {
            let mut draft: Value = serde_json::from_str(&self.data).ok()?;
            let mut replacement: Value = serde_json::from_str(&next).ok()?;
            if replacement.as_object()?.len() != 2
                || replacement["channelId"].as_str()? != draft["channelId"].as_str()?
            {
                return None;
            }
            // Only the worker knows which owner supplied the callback. End
            // the chain here and wait for the UI to recheck the native draft.
            if let Some(id) = replacement["handled"].as_u64()
                && (1..=u64::from(u32::MAX)).contains(&id)
            {
                replacement["owner"] = json!(owner);
                return Some(BeforeChange::Handled(replacement.to_string()));
            }
            replacement["content"].as_str()?;
            draft["content"] = replacement["content"].take();
            self.data = draft.to_string();
            self.submit_result = Some(next);
        } else {
            self.data = next;
        }
        self.changed = true;
        Some(BeforeChange::Continue)
    }

    fn finish(self) -> Verdict {
        if self.changed {
            Verdict::Replace(self.submit_result.unwrap_or(self.data))
        } else {
            Verdict::Pass
        }
    }
}

pub(crate) fn composer_submit_generation() -> usize {
    SUBMIT_GENERATION.load(Ordering::Acquire)
}

// The UI owns the only strong reference. Closing the pane, entering edit
// mode or superseding this draft invalidates delivery even before replay.
pub(crate) struct SubmitScope {
    pub(crate) generation: usize,
    account: u64,
}

pub(crate) type SubmitTicket = std::sync::Weak<SubmitScope>;

impl SubmitScope {
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    pub(crate) fn capture(generation: usize) -> Self {
        Self {
            generation,
            account: crate::api::state::account_generation(),
        }
    }

    pub(crate) fn valid(&self, generation: usize) -> bool {
        self.generation == generation && self.account == crate::api::state::account_generation()
    }
}

fn submit_active(ticket: Option<&SubmitTicket>) -> bool {
    ticket
        .and_then(SubmitTicket::upgrade)
        .is_some_and(|scope| scope.valid(composer_submit_generation()))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn handle_submit(
    owner: String,
    callback: u32,
    ticket: usize,
    scope: SubmitTicket,
    deadline: Instant,
) -> bool {
    send_priority(Task::HandleSubmit {
        owner,
        callback,
        ticket,
        scope,
        deadline,
    })
}

// The submit action cannot block the UI thread or inherit the gateway's
// pass-through timeout. The caller checks the editor and generation on replay.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn before_composer_submit(
    data: String,
    deadline: Instant,
    reply: SyncSender<Verdict>,
    ticket: SubmitTicket,
) -> bool {
    send_priority(Task::Before {
        event: COMPOSER_SUBMIT.into(),
        data,
        account: None,
        deadline,
        reply,
        ticket: Some(ticket),
    })
}

fn ask(event: &str, data: &str) -> Verdict {
    if STALLED.load(Ordering::Relaxed) {
        return Verdict::Pass;
    }
    let (reply, answer) = sync_channel(1);
    let limit = before_limit(event);
    let deadline = Instant::now() + limit;
    if !send_priority(Task::Before {
        event: event.to_owned(),
        data: data.to_owned(),
        account: before_account(event),
        deadline,
        reply,
        ticket: None,
    }) {
        return Verdict::Pass;
    }
    answer.recv_timeout(limit).unwrap_or_else(|_| {
        if !STALLED.swap(true, Ordering::Relaxed) {
            log(&format!(
                "gateway: plugins took too long on {event}, gateway data goes through unchanged until the JS thread answers"
            ));
            send_priority(Task::Alive);
        }
        Verdict::Pass
    })
}

fn ask_settings(plugin: &str, check: Option<(String, String)>) -> Option<String> {
    if STALLED.load(Ordering::Relaxed) {
        return None;
    }
    let (reply, answer) = sync_channel(1);
    let deadline = Instant::now() + BEFORE_LIMIT;
    if !send_priority(Task::CheckSettings {
        plugin: plugin.to_owned(),
        check,
        deadline,
        reply,
    }) {
        return None;
    }
    answer.recv_timeout(BEFORE_LIMIT).ok()?
}

// { key: { hidden, disabled, placeholder, multiline, password } } for a plugin with a setting that has one of those or a check.
pub fn setting_states(plugin: &str) -> Value {
    ask_settings(plugin, None)
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

// Why the plugin does not take the value the user entered.
pub fn setting_error(plugin: &str, key: &str, value: &Value) -> Option<String> {
    ask_settings(plugin, Some((key.to_owned(), value.to_string())))
}

pub fn render_ui(plugin: &str, key: &str) -> Option<Value> {
    if STALLED.load(Ordering::Relaxed) {
        return None;
    }
    let (reply, answer) = sync_channel(1);
    let deadline = Instant::now() + BEFORE_LIMIT;
    if !send_priority(Task::RenderUi {
        plugin: plugin.to_owned(),
        key: key.to_owned(),
        deadline,
        reply,
    }) {
        return None;
    }
    let json = answer.recv_timeout(BEFORE_LIMIT).ok()??;
    serde_json::from_str(&json).ok()
}

pub fn ui_action(plugin: &str, key: &str, action: &str, value: Option<String>) {
    let (reply, answer) = sync_channel(1);
    if send_priority(Task::UiAction {
        plugin: plugin.to_owned(),
        key: key.to_owned(),
        action: action.to_owned(),
        value,
        reply,
    }) {
        let _ = answer.recv_timeout(BEFORE_LIMIT);
    }
}

fn parse_cow(code: Cow<'static, str>, userplugin: bool) -> Result<Source, String> {
    let mut manifest = json!({ "name": "", "description": "", "authors": [] });
    let mut authors = Vec::new();
    let mut enabled = false;
    let mut required = false;
    let mut vencord = false;
    let mut modified = false;
    let mut patches = Vec::new();
    let mut tags: Vec<&'static str> = Vec::new();
    let mut search_terms = Vec::new();
    for line in code
        .lines()
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with("//"))
    {
        let Some((field, value)) = line
            .trim_start_matches('/')
            .trim()
            .strip_prefix('@')
            .and_then(|rest| rest.split_once(' '))
        else {
            continue;
        };
        let value = value.trim();
        match field {
            "name" | "description" => manifest[field] = Value::from(value),
            "enabled" => enabled = value == "true",
            "required" => required = value == "true",
            "requiresRestart" => manifest[field] = Value::Bool(value == "true"),
            "vencord" => vencord = value == "true",
            "modified" => modified = value == "true",
            "patch" => patches.push(serde_json::from_str(value).map_err(|err| format!("a @patch is not JSON: {err}"))?),
            "tags" | "searchTerms" => {
                let items: Vec<_> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(|tag| &*Box::leak(tag.to_owned().into_boxed_str()))
                    .collect();
                manifest[field] = Value::from(items.clone());
                if field == "tags" {
                    tags = items;
                } else {
                    search_terms = items;
                }
            }
            "author" => {
                let (name, id) = value.rsplit_once(' ').unwrap_or((value, ""));
                let (name, id) = id.parse().map_or((value, 0), |id| (name, id));
                authors.push(Dev {
                    name: Box::leak(name.to_owned().into_boxed_str()),
                    id,
                });
                manifest["authors"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({ "name": name, "id": id.to_string() }));
            }
            _ => {}
        }
    }
    let name = manifest["name"].as_str().unwrap_or_default().to_owned();
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("its @name must be letters and digits".to_owned());
    }
    Ok(Source {
        name,
        manifest,
        authors: Vec::leak(authors),
        tags: Vec::leak(tags),
        search_terms: Vec::leak(search_terms),
        enabled,
        required,
        vencord,
        modified,
        userplugin,
        patches,
        code,
    })
}

#[allow(dead_code)]
fn parse(code: &str, userplugin: bool) -> Result<Source, String> {
    parse_cow(Cow::Owned(code.to_owned()), userplugin)
}

fn parse_static(code: &'static str) -> Result<Source, String> {
    parse_cow(Cow::Borrowed(code), false)
}

#[cfg(feature = "quickjs")]
pub(super) struct MetaEntry {
    code_hash: u64,
    settings: Value,
}

#[cfg(feature = "quickjs")]
fn meta_cache_path() -> PathBuf {
    home().join("cache").join("plugin-meta.json")
}

#[cfg(feature = "quickjs")]
fn load_meta_cache(path: &PathBuf) -> BTreeMap<String, MetaEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(entries)) = serde_json::from_str(&text) else {
        return BTreeMap::new();
    };
    entries
        .into_iter()
        .filter_map(|(name, mut entry)| {
            let code_hash = entry["hash"].as_u64()?;
            let settings = entry.get_mut("settings")?.take();
            Some((name, MetaEntry { code_hash, settings }))
        })
        .collect()
}

#[cfg(feature = "quickjs")]
fn prune_meta_cache(cache: &mut BTreeMap<String, MetaEntry>, sources: &[Source]) -> bool {
    let names: BTreeSet<&str> = sources.iter().map(|source| source.name.as_str()).collect();
    let cached = cache.len();
    cache.retain(|name, _| names.contains(name.as_str()));
    cache.len() != cached
}

#[cfg(feature = "quickjs")]
fn meta_cache_json(cache: &BTreeMap<String, MetaEntry>) -> serde_json::Result<Vec<u8>> {
    let mut out = vec![b'{'];
    for (index, (name, entry)) in cache.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut out, name)?;
        out.extend_from_slice(format!(r#":{{"hash":{},"settings":"#, entry.code_hash).as_bytes());
        serde_json::to_writer(&mut out, &entry.settings)?;
        out.push(b'}');
    }
    out.push(b'}');
    Ok(out)
}

#[cfg(feature = "quickjs")]
fn save_meta_cache(path: &PathBuf, cache: &BTreeMap<String, MetaEntry>) {
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(bytes) = meta_cache_json(cache) else {
        return;
    };
    let staged = path.with_extension(format!("{}.new", std::process::id()));
    if std::fs::write(&staged, &bytes)
        .and_then(|()| std::fs::rename(&staged, path))
        .is_err()
    {
        let _ = std::fs::remove_file(&staged);
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("plugin-meta-") && name.ends_with(".json") && entry.path() != *path {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// A user plugin replaces a built-in one with the same name. Rust plugins are never replaced.
fn sources() -> Vec<Source> {
    let mut sources: Vec<Source> = Vec::with_capacity(BUILTIN.len());
    let mut add = |label: &str, parsed: Result<Source, String>| match parsed {
        Ok(source) if plugins::all().iter().any(|plugin| plugin.name == source.name) => {
            log(&format!(
                "plugins: {label} uses the name of a native plugin, {}",
                source.name
            ));
        }
        Ok(source) => match sources.iter_mut().find(|other| other.name == source.name) {
            Some(slot) => *slot = source,
            None => sources.push(source),
        },
        Err(err) => log(&format!("plugins: {label} could not be read: {err}")),
    };
    for &(label, code) in BUILTIN {
        add(label, parse_static(code));
    }
    for path in plugin_files().into_keys() {
        match std::fs::read_to_string(&path) {
            Ok(code) => add(&path.display().to_string(), parse_cow(Cow::Owned(code), true)),
            Err(err) => log(&format!("plugins: {} could not be read: {err}", path.display())),
        }
    }
    sources
}

fn has_patch_header(code: &str) -> bool {
    code.lines()
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with("//"))
        .any(|line| line.trim_start_matches('/').trim().starts_with("@patch "))
}

// Built-ins patch here, before Phoenix runs. User plugins patch when they load, which is too late for code that only runs at startup.
pub fn patch_builtins(image: &Image) -> Vec<String> {
    BUILTIN
        .iter()
        .filter(|&&(_, code)| has_patch_header(code))
        .filter_map(|&(_, code)| parse_static(code).ok())
        .filter(|source| !source.patches.is_empty())
        .filter_map(|source| declared::load(image, &source.name, &source.patches, source.enabled()))
        .collect()
}

// Any file there runs as code, so only dev builds read it.
fn plugin_files() -> BTreeMap<PathBuf, SystemTime> {
    if !cfg!(feature = "dev") {
        return BTreeMap::new();
    }
    std::fs::read_dir(home().join("plugins"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "js"))
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?.modified().ok()?)))
        .collect()
}

// Reloads a user plugin when its file changes, and brings back the built-in it
// replaced when the file is removed.
fn watch() {
    let mut seen = plugin_files();
    let mut names: BTreeMap<PathBuf, String> = seen
        .keys()
        .filter_map(|path| {
            Some((
                path.clone(),
                parse(&std::fs::read_to_string(path).ok()?, true).ok()?.name,
            ))
        })
        .collect();
    let spawned = std::thread::Builder::new()
        .name("equicord-plugin-watch".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = plugin_files();
                for (path, modified) in &now {
                    if seen.get(path) == Some(modified) {
                        continue;
                    }
                    let source = std::fs::read_to_string(path)
                        .map_err(|err| err.to_string())
                        .and_then(|code| parse(&code, true));
                    match source {
                        Ok(source) => {
                            if let Some(old) = names
                                .insert(path.clone(), source.name.clone())
                                .filter(|old| *old != source.name)
                            {
                                send_priority(Task::Reload {
                                    name: old.clone(),
                                    source: builtin(&old),
                                });
                            }
                            send_priority(Task::Reload {
                                name: source.name.clone(),
                                source: Some(source),
                            });
                        }
                        Err(err) => log(&format!("plugins: {} could not be read: {err}", path.display())),
                    }
                }
                for path in seen.keys().filter(|path| !now.contains_key(*path)) {
                    if let Some(name) = names.remove(path) {
                        send_priority(Task::Reload {
                            source: builtin(&name),
                            name,
                        });
                    }
                }
                seen = now;
            }
        });
    if let Err(err) = spawned {
        log(&format!("plugins: the plugin folder watch could not start: {err}"));
    }
}

fn builtin(name: &str) -> Option<Source> {
    BUILTIN
        .iter()
        .filter_map(|&(_, code)| parse_static(code).ok())
        .find(|source| source.name == name)
}

pub fn start() {
    let (high_sender, high_tasks) = channel();
    let (sender, tasks) = channel();
    if let Ok(mut slot) = HIGH_TASKS.lock() {
        *slot = Some(high_sender);
    }
    if let Ok(mut slot) = TASKS.lock() {
        *slot = Some(sender);
    }
    settings_model::on_change(|key| {
        send_priority(Task::Setting(key.to_owned()));
    });
    let spawned = std::thread::Builder::new()
        .name("equicord-js".to_owned())
        .stack_size(2 << 20)
        .spawn(move || {
            let mut engine = match engine::Engine::new() {
                Ok(engine) => engine,
                Err(err) => return log(&format!("plugins: the JS engine could not start: {err}")),
            };
            let list = sources();
            let has_userplugins = list.iter().any(|s| s.userplugin && !s.patches.is_empty());
            let host = has_userplugins.then(Image::host).flatten();
            #[cfg(feature = "quickjs")]
            let cache_path = meta_cache_path();
            #[cfg(feature = "quickjs")]
            let mut meta_cache = load_meta_cache(&cache_path);
            #[cfg(feature = "quickjs")]
            let mut cache_dirty = prune_meta_cache(&mut meta_cache, &list);
            let apply_patches = |source: &Source| {
                if let (true, Some(host)) = (source.userplugin, &host)
                    && let Some(status) = declared::load(host, &source.name, &source.patches, source.enabled())
                {
                    log(&status);
                }
            };
            #[cfg(not(feature = "quickjs"))]
            engine.load_all(list, apply_patches);
            #[cfg(feature = "quickjs")]
            for source in list {
                apply_patches(&source);
                engine.load_with_cache(source, &mut meta_cache, &mut cache_dirty);
            }
            drop(host);
            #[cfg(feature = "quickjs")]
            if cache_dirty {
                save_meta_cache(&cache_path, &meta_cache);
            }
            #[cfg(feature = "quickjs")]
            engine.trim_memory();
            log(&format!(
                "plugins: {} loaded ({} active)",
                plugins::all().len(),
                engine.active_count()
            ));
            if cfg!(feature = "dev") {
                watch();
            }
            engine.run_prioritized(&high_tasks, &tasks);
        });
    if let Err(err) = spawned {
        log(&format!("plugins: the JS thread could not start: {err}"));
    }
}

#[cfg(all(test, feature = "quickjs"))]
mod simulator;
#[cfg(all(test, feature = "quickjs"))]
mod tests;
