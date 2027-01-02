//! The MediaViewer and chat's inline video factory share a VideoView
//! renderer. Each session is bound to its exact view and player generation.
//! The plugin receives an opaque session identifier, never a media URL.

mod audio;
mod audio_commands;
mod audio_toggle;
mod locate;
mod native;
#[cfg(test)]
mod tests;
mod transport;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use serde_json::{Value, json};

use crate::api::{gateway, state};
use crate::bridge::playback::{self, VIDEO as EVENT};
use crate::components::gpui::{Gpui, entity};
use crate::patches::open_channel;
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::image::Image;

static WAITING: AtomicBool = AtomicBool::new(false);
static VIDEO_CLOCK: OnceLock<audio::RateClock> = OnceLock::new();

const TYPE: &str = "discord_desktop_media_viewer_view::video::VideoView";
const RATES: [f64; 7] = [0.5, 0.75, 1.0, 1.2, 1.5, 2.0, 3.0];

#[derive(Clone, Copy)]
struct Call {
    site: usize,
    method: usize,
}

struct Inline {
    create: Call,
    renderer: usize,
    name: usize,
}

struct Player {
    create: Call,
    render: Call,
    drop: usize,
    backend: Call,
    release: usize,
    playing: Call,
    toggle: usize,
    set_rate: usize,
    seek: usize,
    model: usize,
    ready: usize,
    snapshot: usize,
    sites: [usize; 2],
    position: usize,
    duration: usize,
    rate: usize,
}

static PLAYER: OnceLock<Player> = OnceLock::new();
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

fn cache() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Clone, Copy)]
struct Timeline {
    position: Option<f64>,
    duration: Option<f64>,
    rate: f64,
}

impl Timeline {
    fn checked(position: f64, duration: Option<f64>, rate: f64) -> Option<Self> {
        let seconds = |value: f64| value >= 0.0 && value.is_finite();
        if !seconds(position) || !duration.is_none_or(seconds) {
            return None;
        }
        Some(Self {
            position: Some(position),
            duration,
            ..Self::rate_only(rate)?
        })
    }

    fn rate_only(rate: f64) -> Option<Self> {
        if !rate.is_finite() || rate <= 0.0 {
            return None;
        }
        let rate = RATES
            .into_iter()
            .find(|&value| f64::from(value as f32) == rate)
            .unwrap_or(rate);
        Some(Self {
            position: None,
            duration: None,
            rate,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    account: u64,
    entity: u64,
    backend: u64,
    window: usize,
}

#[derive(Clone, Copy)]
struct Playback {
    target: Target,
    address: usize,
    handle: [u64; 4],
    playing: bool,
    timeline: Timeline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Surface {
    Viewer,
    Inline,
    Audio,
}

impl Surface {
    fn event(self) -> &'static str {
        match self {
            Self::Audio => playback::AUDIO,
            Self::Viewer | Self::Inline => EVENT,
        }
    }
}

#[derive(Clone, Copy)]
struct Session {
    id: u64,
    rate_revision: u64,
    surface: Surface,
    playback: Playback,
}

impl Session {
    // Playback position and pause can change between the observed frame
    // and dispatch. A manual speed change, even one later undone, wins.
    fn accepts(self, original: Self, action: Action) -> bool {
        self.id == original.id
            && self.playback.target == original.playback.target
            && action.allowed(self.playback.timeline)
            && (!matches!(action, Action::Rate(_)) || self.rate_revision == original.rate_revision)
    }

    fn ready_payload(self, revision: u64) -> Option<Value> {
        (self.rate_revision == revision).then(|| self.describe())
    }

    fn describe(self) -> Value {
        let playback = self.playback;
        let surface = match self.surface {
            Surface::Viewer => "viewer",
            Surface::Inline => "inline",
            Surface::Audio => {
                let mut state = json!({
                    "playerId": self.id.to_string(),
                    "playing": playback.playing,
                    "rate": playback.timeline.rate,
                });
                if let Some(position) = playback.timeline.position {
                    state["positionSeconds"] = json!(position);
                    state["durationSeconds"] = json!(playback.timeline.duration);
                }
                return state;
            }
        };
        json!({
            "playerId": self.id.to_string(),
            "surface": surface,
            "playing": playback.playing,
            "positionSeconds": playback.timeline.position,
            "durationSeconds": playback.timeline.duration,
            "rate": playback.timeline.rate,
        })
    }
}

#[derive(Default)]
struct Cache {
    serial: u64,
    views: HashMap<u64, View>,
    pending: HashMap<u64, Pending>,
}

struct Pending {
    owner: String,
    id: u64,
    request: Option<audio_commands::Request>,
}

struct View {
    account: u64,
    address: usize,
    // The factory has no Window. Only a draw can establish which window
    // owns the view, even when that window exposes no player controls.
    window: usize,
    surface: Surface,
    session: Option<Session>,
    active: bool,
    queued: bool,
}

impl Cache {
    fn next(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    fn register(&mut self, entity: u64, account: u64, address: usize, surface: Surface) {
        if entity == 0 || address == 0 {
            return;
        }
        // An inline factory can return the same live AnyView again. Keep its session
        // and pending first frame until either the view or its backend changes.
        if self
            .views
            .get(&entity)
            .is_some_and(|view| view.account == account && view.address == address && view.surface == surface)
        {
            return;
        }
        let previous = self.views.insert(
            entity,
            View {
                account,
                address,
                window: 0,
                surface,
                session: None,
                active: false,
                queued: false,
            },
        );
        if let Some(old) = previous.and_then(|view| view.session) {
            self.pending.retain(|_, entry| entry.id != old.id);
        }
    }

    // A frame without the clock makes actions temporarily unavailable.
    // Returning to the same live backend must not reapply a plugin default.
    fn draw_in(
        &mut self,
        entity: u64,
        account: u64,
        address: usize,
        window: usize,
        playback: Option<Playback>,
    ) -> Option<Session> {
        let view = self
            .views
            .get_mut(&entity)
            .filter(|v| v.account == account && v.address == address)?;
        if view.window != window {
            // A move back to the same window and backend must not revive
            // a previously published ID or an outstanding speed request.
            if let Some(old) = view.session.take() {
                self.pending.retain(|_, entry| entry.id != old.id);
            }
            view.window = window;
            view.queued = false;
        }
        let playback = playback.filter(|live| window != 0 && live.target.window == window);
        view.active = playback.is_some();
        let playback = playback?;
        if let Some(session) = &mut view.session
            && session.playback.target == playback.target
        {
            if session.playback.timeline.rate != playback.timeline.rate {
                session.rate_revision = session.rate_revision.wrapping_add(1);
                // A delayed first frame must not reapply a plugin default
                // over a native choice, even if the user changes it back.
                view.queued = false;
            }
            session.playback = playback;
            if view.surface == Surface::Audio && !self.pending.is_empty() {
                for entry in self.pending.values_mut().filter(|entry| entry.id == session.id) {
                    if let Some(request) = &mut entry.request {
                        request.rendered();
                    }
                }
            }
            return None;
        }
        if let Some(old) = view.session {
            self.pending.retain(|_, entry| entry.id != old.id);
        }
        self.serial = self.serial.wrapping_add(1);
        let session = Session {
            id: self.serial,
            rate_revision: 0,
            surface: view.surface,
            playback,
        };
        view.session = Some(session);
        view.queued = false;
        Some(session)
    }

    fn defer(&mut self, session: Session) -> bool {
        let Some(view) = self.views.get_mut(&session.playback.target.entity).filter(|view| {
            view.session
                .is_some_and(|current| current.id == session.id && current.rate_revision == session.rate_revision)
        }) else {
            return false;
        };
        view.queued = true;
        true
    }

    fn waiting(&self) -> bool {
        self.views.values().any(|view| view.queued)
    }

    fn take_ready(&mut self, account: u64, window: usize) -> Vec<Session> {
        let viewer = self.unique(account, window).map(|current| current.id);
        self.views
            .values_mut()
            .filter_map(|view| {
                if !view.queued || !view.active || view.account != account {
                    return None;
                }
                let session = view.session?;
                if session.playback.target.window != window
                    || (view.surface == Surface::Viewer && viewer != Some(session.id))
                {
                    return None;
                }
                view.queued = false;
                Some(session)
            })
            .collect()
    }

    fn retire(&mut self, address: usize) {
        self.views.retain(|_, view| {
            if view.address != address {
                return true;
            }
            if let Some(old) = view.session {
                self.pending.retain(|_, entry| entry.id != old.id);
            }
            false
        });
    }

    fn unique(&self, account: u64, window: usize) -> Option<Session> {
        let mut viewers = self
            .views
            .values()
            .filter(|v| v.account == account && v.surface == Surface::Viewer && (v.window == 0 || v.window == window));
        let view = viewers.next()?;
        let session = view.session?;
        (view.active && session.playback.target.window == window && viewers.next().is_none()).then_some(session)
    }

    fn find(&self, account: u64, window: usize, id: u64) -> Option<Session> {
        let session = self.views.values().find_map(|view| {
            view.session.filter(|session| {
                view.active && view.account == account && session.id == id && session.playback.target.window == window
            })
        })?;
        match session.surface {
            Surface::Viewer => self.unique(account, window).filter(|current| current.id == id),
            Surface::Inline | Surface::Audio => Some(session),
        }
    }

    fn reserve(&mut self, owner: &str, id: u64) -> Option<u64> {
        self.reserve_command(owner, id, None, Instant::now())
    }

    fn reserve_command(
        &mut self,
        owner: &str,
        id: u64,
        request: Option<audio_commands::Request>,
        now: Instant,
    ) -> Option<u64> {
        self.pending
            .retain(|_, entry| entry.request.is_none_or(|request| request.live(now)));
        if (request.is_some() && self.pending.len() >= audio_commands::LIMIT)
            || self
                .pending
                .values()
                .any(|entry| entry.id == id && (entry.owner == owner || (request.is_some() && entry.request.is_some())))
        {
            return None;
        }
        let ticket = self.next();
        self.pending.insert(
            ticket,
            Pending {
                owner: owner.to_owned(),
                id,
                request,
            },
        );
        Some(ticket)
    }

    fn claim(&mut self, ticket: u64) -> bool {
        self.pending.remove(&ticket).is_some()
    }

    fn release(&mut self, name: &str, video: bool, audio: bool) {
        self.pending.retain(|_, entry| entry.owner != name);
        for view in self.views.values_mut() {
            view.queued &= if view.surface == Surface::Audio { audio } else { video };
        }
    }

    fn reset(&mut self) {
        self.views.clear();
        self.pending.clear();
    }
}

pub(crate) fn clear_account() {
    let mut views = cache();
    views.reset();
    WAITING.store(false, Ordering::Release);
}

pub(crate) fn release_owner(name: &str) {
    let waiting = WAITING.load(Ordering::Acquire);
    let video = waiting && gateway::has_after(EVENT);
    let audio = waiting && gateway::has_after(playback::AUDIO);
    let mut views = cache();
    views.release(name, video, audio);
    WAITING.store(views.waiting(), Ordering::Release);
}

fn current(id: Option<u64>, event: &str) -> Option<Session> {
    if !notifications::card::focused() {
        return None;
    }
    let account = state::account_generation();
    let window = Gpui::main_window();
    let views = cache();
    match id {
        Some(id) => views.find(account, window, id),
        None => views.unique(account, window),
    }
    .filter(|session| session.surface.event() == event)
}

pub(crate) fn ready_payload(event: &str, id: &Value, revision: u64) -> Option<Value> {
    current(Some(player_id(id)?), event)?.ready_payload(revision)
}

fn player_id(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    let id: u64 = text.parse().ok()?;
    (id != 0 && text == id.to_string()).then_some(id)
}

// Called once during startup, after the GPUI frame swap callback and
// player hooks have both succeeded. The roots-only path has no active flag.
pub(crate) fn enable_ready() {
    if natives::names().contains(&"getVideoPlayback") {
        natives::register("canObserveVideoPlayback", |_| Ok(Value::Bool(true)));
    }
    if natives::names().contains(&"getAudioPlayback") {
        natives::register("canObserveAudioPlayback", |_| Ok(Value::Bool(true)));
        audio_commands::enable();
    }
}

fn ready(session: Session) {
    if gateway::has_after(session.surface.event()) && cache().defer(session) {
        WAITING.store(true, Ordering::Release);
    }
}

// Window::draw publishes its active flag after swapping frames. A background
// frame can keep a pending session without probing the OS or crossing the
// plugin bridge. A later foreground frame publishes its latest clock once.
/// # Safety
/// Window::draw must still hold Window and App after the frame swap.
pub(crate) unsafe fn frame_drawn(window: usize, app: usize, active: impl Fn() -> bool) {
    // SAFETY: the armed command borrows these only during this callback.
    unsafe { audio_commands::finish(window, app, &active) };
    if !WAITING.load(Ordering::Acquire) || window != Gpui::main_window() || !active() {
        return;
    }
    let sessions = {
        let mut views = cache();
        let ready = views.take_ready(state::account_generation(), window);
        WAITING.store(views.waiting(), Ordering::Release);
        ready
    };
    for session in sessions {
        playback::emit_ready(
            session.surface.event(),
            session.playback.target.account,
            session.describe(),
            Some(session.rate_revision),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Playing(bool),
    Rate(f64),
    Seek(f64),
}

impl Action {
    fn parse(value: &Value) -> Option<Self> {
        match (
            value["action"].as_str()?,
            value.get("rate"),
            value.get("positionSeconds"),
        ) {
            ("play", None, None) => Some(Self::Playing(true)),
            ("pause", None, None) => Some(Self::Playing(false)),
            ("seek", None, Some(input)) => input.as_f64().filter(|v| v.is_finite() && *v >= 0.0).map(Self::Seek),
            ("setRate", Some(input), None) => {
                let rate = input.as_f64()?;
                RATES.contains(&rate).then_some(Self::Rate(f64::from(rate as f32)))
            }
            _ => None,
        }
    }

    fn supported(self, event: &str, verified_clock: bool, audio_seek: bool, audio_toggle: bool) -> bool {
        match self {
            // The live rate check uses the shared player clock even for
            // VideoView. A rendered snapshot can lag the native speed menu.
            Self::Rate(_) => verified_clock,
            Self::Playing(_) => event == EVENT || (event == playback::AUDIO && verified_clock && audio_toggle),
            Self::Seek(_) => event == EVENT || (event == playback::AUDIO && verified_clock && audio_seek),
        }
    }

    fn allowed(self, timeline: Timeline) -> bool {
        match self {
            Self::Playing(_) | Self::Rate(_) => true,
            Self::Seek(seconds) => timeline
                .duration
                .is_some_and(|duration| seconds >= 0.0 && seconds <= duration),
        }
    }
}

fn control(args: &Value, event: &'static str) -> bool {
    let Some(owner) = args[1].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(action) = Action::parse(&args[0]) else {
        return false;
    };
    let Some(id) = player_id(&args[0]["playerId"]) else {
        return false;
    };
    if !action.supported(
        event,
        if event == EVENT {
            VIDEO_CLOCK.get().is_some()
        } else {
            audio::AUDIO.get().is_some()
        },
        native::TRANSPORT.get().is_some(),
        audio_commands::enabled(),
    ) {
        return false;
    }
    let Some(original) = current(Some(id), event).filter(|session| action.allowed(session.playback.timeline)) else {
        return false;
    };
    if let Action::Playing(want) = action
        && original.surface == Surface::Audio
    {
        return audio_commands::queue(owner, original, want);
    }
    let Some(ticket) = cache().reserve(owner, id) else {
        return false;
    };
    if !notifications::run_on_app(move |app| {
        if !cache().claim(ticket) {
            return;
        }
        if let Some(session) = current(Some(id), event)
            && session.accepts(original, action)
        {
            // SAFETY: the GPUI task queue lends App, never a Window.
            unsafe { native::apply(app, session, action, None) };
        }
    }) {
        cache().claim(ticket);
        return false;
    }
    notifications::wake();
    true
}

fn setup(image: &Image) -> Result<usize, String> {
    let update = open_channel::update_entity().ok_or("missing GPUI player update")?;
    if !entity::ready() || !notifications::app_tasks_available() {
        return Err("missing GPUI player lookup, update or task queue".into());
    }
    let player = locate::player(image)?;
    if let Some(clock) = audio::video_clock(image, &player) {
        VIDEO_CLOCK.set(clock).map_err(|_| "video clock already installed")?;
    } else {
        crate::log("video playback: live rate clock unavailable");
    }
    let site = player.render.site;
    let inline = locate::inline(image, player.create);
    let audio = audio::locate(image, &player).map(|audio| {
        let transport = transport::locate(image, &player, &audio);
        let toggle = audio_toggle::locate(image, &player, &audio, update);
        (audio, transport, toggle)
    });
    PLAYER.set(player).map_err(|_| "already installed")?;
    native::install(image, PLAYER.get().ok_or("missing player")?)?;
    if let Err(error) = inline.and_then(|factory| native::install_inline(image, factory)) {
        crate::log(&format!("inline video playback: {error}"));
    }
    natives::register("getVideoPlayback", |args| {
        let id = match args.get(0) {
            Some(value) => {
                let Some(id) = player_id(value) else {
                    return Ok(Value::Null);
                };
                Some(id)
            }
            None => None,
        };
        Ok(current(id, EVENT).map_or(Value::Null, Session::describe))
    });
    natives::register("controlVideo", |args| Ok(Value::Bool(control(args, EVENT))));
    match audio.and_then(|(audio, transport, toggle)| native::install_audio(image, audio).map(|()| (transport, toggle)))
    {
        Ok((transport, toggle)) => {
            if let Err(error) =
                toggle.and_then(|toggle| native::TOGGLE.set(toggle).map_err(|_| "already installed".into()))
            {
                crate::log(&format!("audio play and pause: {error}"));
            }
            match transport.and_then(|transport| native::install_transport(image, transport)) {
                Ok(()) => natives::register("canSeekAudioPlayback", |_| Ok(Value::Bool(true))),
                Err(error) => crate::log(&format!("audio timeline: {error}")),
            }
            natives::register("getAudioPlayback", |args| {
                Ok(player_id(&args[0])
                    .and_then(|id| current(Some(id), playback::AUDIO))
                    .map_or(Value::Null, Session::describe))
            });
            natives::register("controlAudioPlayback", |args| {
                Ok(Value::Bool(control(args, playback::AUDIO)))
            });
        }
        Err(error) => crate::log(&format!("audio playback: {error}")),
    }
    Ok(site)
}

pub(crate) fn install(image: &Image) -> String {
    match setup(image) {
        Ok(site) => format!("video playback: hooked viewer at {site:#x}"),
        Err(error) => format!("video playback: {error}"),
    }
}
