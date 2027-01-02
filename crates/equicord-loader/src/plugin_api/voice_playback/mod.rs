//! Voice message controls operate on Phoenix's own live player. The renderer
//! supplies an observation and a weak handle. Nothing in the plugin API owns
//! the native entity, its audio stream or its preferences.

mod locate;
mod rates;
pub(crate) use rates::{enable_ready, frame_drawn};
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

use serde_json::Value;

use crate::api::state;
use crate::components::gpui::Gpui;
use crate::patches::{open_channel, sidebar_chat};
use crate::plugin_api::{chat_buttons, composer, extensions, message_decorations, notifications};
use crate::plugins::natives;
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::Image;

const TYPE: &str = "discord_desktop_chat::voice_messages::player::VoiceMessageView";
const MAX_VIEWS: usize = 64;

#[derive(Clone, Copy)]
struct Fields {
    message: usize,
    sender: usize,
    present: usize,
    duration: usize,
    position: usize,
    playing: usize,
}

struct Player {
    fields: Fields,
    size: usize,
    render: usize,
    site: usize,
    getter: usize,
    rate_site: usize,
    drop: usize,
    toggle: usize,
    seek: usize,
    cycle: usize,
}

static PLAYER: OnceLock<Player> = OnceLock::new();
static RENDER: AtomicUsize = AtomicUsize::new(0);
static GETTER: AtomicUsize = AtomicUsize::new(0);
static DROP: AtomicUsize = AtomicUsize::new(0);
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

fn cache() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Row {
    channel: u64,
    message: u64,
}

impl Row {
    fn parse(channel: &Value, message: &Value) -> Option<Self> {
        Some(Self {
            channel: id(channel)?,
            message: id(message)?,
        })
    }

    fn pane(self) -> Option<Pane> {
        if !message_decorations::was_rendered(self.channel, self.message) {
            return None;
        }
        Pane::resolve(
            self.channel,
            extensions::live_context().channel_id,
            chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed),
            sidebar_chat::active(),
            || sidebar_chat::mount_token(self.channel),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Main,
    Sidebar(usize),
}

impl Pane {
    fn resolve(
        channel: u64,
        selected: u64,
        header: u64,
        side: u64,
        mount: impl FnOnce() -> Option<usize>,
    ) -> Option<Self> {
        // A main read-only channel may have no editor. Once the sidebar is
        // open, selection and header must agree before either pane can act.
        if channel == 0 || (side != 0 && (selected == 0 || selected != header || selected == side)) {
            return None;
        }
        if channel == selected {
            return Some(Self::Main);
        }
        if channel != side {
            return None;
        }
        mount().filter(|id| *id != 0).map(Self::Sidebar)
    }
}

fn id(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    let id = text.parse().ok()?;
    (extensions::is_snowflake(id) && id.to_string() == text).then_some(id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    row: Row,
    pane: Pane,
    sender: u64,
    account: u64,
    entity: u64,
    window: usize,
}

impl Target {
    fn active(self) -> bool {
        self.window == Gpui::main_window()
            && self.row.pane() == Some(self.pane)
            && state::message_author(&self.row.channel.to_string(), &self.row.message.to_string())
                .is_some_and(|text| text == self.sender.to_string())
            && self.account == state::account_generation()
    }

    fn matches_message(self, message: &Value) -> bool {
        Row::parse(&message["channel_id"], &message["id"]) == Some(self.row)
            && id(&message["author"]["id"]) == Some(self.sender)
            && message["flags"].as_u64().is_some_and(|flags| flags & (1 << 13) != 0)
    }
}

#[derive(Clone, Copy)]
struct Playback {
    playing: bool,
    position: f64,
    duration: Option<f64>,
}

impl Playback {
    fn checked(playing: u8, position: f64, duration: Option<f64>) -> Option<Self> {
        if playing > 1 || !seconds(position) || duration.is_some_and(|time| !seconds(time)) {
            return None;
        }
        Some(Self {
            playing: playing != 0,
            position,
            duration,
        })
    }
}

fn seconds(time: f64) -> bool {
    time.is_finite() && time >= 0.0
}

impl Fields {
    /// The caller holds a live VoiceMessageView for this entire read.
    unsafe fn read(self, view: *const u8) -> Option<(u64, u64, Playback)> {
        // SAFETY: the locator checked these field widths against the type's
        // allocation and the native actions. Absent duration is uninitialized.
        unsafe {
            let message = view.add(self.message).cast::<u64>().read_unaligned();
            let sender = view.add(self.sender).cast::<u64>().read_unaligned();
            if !extensions::is_snowflake(message) || !extensions::is_snowflake(sender) {
                return None;
            }
            let duration = match *view.add(self.present) {
                0 => None,
                1 => Some(view.add(self.duration).cast::<f64>().read_unaligned()),
                _ => return None,
            };
            let position = view.add(self.position).cast::<f64>().read_unaligned();
            let playback = Playback::checked(*view.add(self.playing), position, duration)?;
            Some((message, sender, playback))
        }
    }
}

#[derive(Clone, Copy)]
struct Observation {
    target: Target,
    player: Option<u64>,
    address: usize,
    handle: [u64; 4],
    playback: Playback,
    rate: f32,
}

// A message can restart playback without replacing its GPUI view.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Session {
    target: Target,
    player: Option<u64>,
}

impl Observation {
    fn session(self) -> Session {
        Session {
            target: self.target,
            player: self.player,
        }
    }
}

#[derive(Default)]
struct Cache {
    views: Vec<Observation>,
    pending: HashMap<String, u64>,
    serial: u64,
    stream: rates::Stream,
}

impl Cache {
    fn observe(&mut self, address: usize, view: Option<Observation>) {
        self.views.retain(|old| old.address != address);
        if let Some(view) = view {
            if self.views.len() == MAX_VIEWS {
                self.views.remove(0);
            }
            self.views.push(view);
        }
    }

    fn unique(&self, row: Row) -> Option<Observation> {
        let mut matches = self.views.iter().filter(|view| view.target.row == row);
        let view = *matches.next()?;
        if view.player.is_some() && view.player != self.stream.id {
            return None;
        }
        matches.next().is_none().then_some(view)
    }

    fn reserve(&mut self, owner: &str) -> Option<u64> {
        if self.pending.contains_key(owner) {
            return None;
        }
        self.serial = self.serial.wrapping_add(1);
        self.pending.insert(owner.to_owned(), self.serial);
        Some(self.serial)
    }

    fn claim(&mut self, owner: &str, ticket: u64) -> bool {
        if self.pending.get(owner) != Some(&ticket) {
            return false;
        }
        self.pending.remove(owner);
        true
    }

    fn reset(&mut self) {
        self.views.clear();
        self.pending.clear();
        self.stream = rates::Stream::default();
    }
}

pub(crate) fn clear_account() {
    cache().reset();
    rates::clear();
}

pub(crate) fn release_owner(name: &str) {
    rates::release_owner(name);
}

thread_local! {
    static RATE: Cell<Option<f32>> = const { Cell::new(None) };
}

extern "C-unwind" fn rate(client: *const c_void) -> f32 {
    // SAFETY: both native render reads use this same client getter. Only
    // the stream installed on this exact view has an active rate.
    let original: extern "C-unwind" fn(*const c_void) -> f32 =
        unsafe { std::mem::transmute(GETTER.load(Ordering::Acquire)) };
    let result = rates::displayed(original(client));
    RATE.set(Some(result));
    result
}

extern "C-unwind" fn retire(view: *mut c_void) {
    let _ = std::panic::catch_unwind(|| {
        rates::retire(view.addr());
        cache().observe(view.addr(), None);
    });
    // SAFETY: the typed drop glue's single argument is forwarded unchanged.
    let original: extern "C-unwind" fn(*mut c_void) = unsafe { std::mem::transmute(DROP.load(Ordering::Acquire)) };
    original(view);
}

type Render = extern "C-unwind" fn(*mut c_void, *mut u8, *mut c_void, *const [u64; 5]) -> *mut c_void;

extern "C-unwind" fn render(out: *mut c_void, view: *mut u8, window: *mut c_void, cx: *const [u64; 5]) -> *mut c_void {
    // SAFETY: the verified render wrapper passes its result, typed player,
    // window and Context<VoiceMessageView>. Forward the same four arguments.
    let original: Render = unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    let account = state::account_generation();
    let outer = RATE.take();
    // SAFETY: the caller holds this VoiceMessageView through the draw.
    let result = unsafe { rates::draw(view, || original(out, view, window, cx)) };
    let rate = RATE.replace(outer);
    if !out.is_null() && !view.is_null() && !cx.is_null() {
        // SAFETY: both locators agree on the renderer. It just initialized this four-word element.
        unsafe {
            crate::patches::voice_messages_in_background::after_render(view, cx as usize, &mut *out.cast::<[u64; 4]>())
        };
    }
    let observation = std::panic::catch_unwind(|| {
        let player = PLAYER.get()?;
        let rate = rate.filter(|v| v.is_finite() && *v > 0.0)?;
        if window.is_null() || window.addr() != Gpui::main_window() || view.is_null() || cx.is_null() {
            return None;
        }
        // SAFETY: the caller's lease and context both outlive the call.
        let ([_, handle @ ..], (message, sender, playback)) = unsafe { (cx.read(), player.fields.read(view)?) };
        let row = Row {
            channel: message_decorations::rendered_channel(message)?,
            message,
        };
        if handle[0] == 0 {
            return None;
        }
        let target = Target {
            row,
            pane: row.pane()?,
            sender,
            account,
            entity: handle[0],
            window: window.addr(),
        };
        Some(Observation {
            target,
            player: if rates::available() {
                // SAFETY: the current view is borrowed through this draw.
                unsafe { rates::player_id(view)? }
            } else {
                None
            },
            address: view.addr(),
            handle,
            playback,
            rate,
        })
    })
    .ok()
    .flatten();
    let mut cache = cache();
    if state::account_generation() == account {
        cache.observe(view.addr(), observation);
        rates::observed(&cache.stream, observation);
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Playing(bool),
    Seek(f64),
    CycleRate,
    Rate(u64, f32),
}

impl Action {
    fn parse(request: &Value, player: Option<u64>) -> Option<Self> {
        let position = request.get("positionSeconds");
        let action = request["action"].as_str()?;
        // A delayed control may refer to a previous play of this same row.
        // Pin it before queuing. The native dispatch checks this session again.
        if let Some(expected) = request.get("playerId")
            && expected.as_str()? != player.filter(|&id| id != 0)?.to_string()
        {
            return None;
        }
        if action == "setRate" && position.is_none() {
            return rates::parse(request);
        }
        if request.get("rate").is_some() {
            return None;
        }
        match (action, position) {
            ("play", None) => Some(Self::Playing(true)),
            ("pause", None) => Some(Self::Playing(false)),
            ("cycleRate", None) => Some(Self::CycleRate),
            ("seek", Some(value)) => value.as_f64().filter(|&time| seconds(time)).map(Self::Seek),
            _ => None,
        }
    }

    fn targets(self, playback: Playback, player: Option<u64>) -> bool {
        if !self.allowed(playback) {
            return false;
        }
        match player {
            // A seek without a stream only sets the row's start position.
            // Never cycle the account preference through an idle row.
            None => !playback.playing && matches!(self, Self::Playing(true) | Self::Seek(_)),
            Some(current) => !matches!(self, Self::Rate(id, _) if current != id),
        }
    }

    fn allowed(self, playback: Playback) -> bool {
        match self {
            Self::Seek(time) => playback
                .duration
                .is_some_and(|duration| seconds(time) && time <= duration),
            Self::Rate(..) => playback.playing,
            Self::Playing(_) | Self::CycleRate => true,
        }
    }
}

fn current(row: Row) -> Option<Observation> {
    let view = cache().unique(row)?;
    if !view.target.active() {
        return None;
    }
    let message = state::query("message", &row.channel.to_string(), &row.message.to_string());
    (view.target.matches_message(&message) && view.target.account == state::account_generation()).then_some(view)
}

fn apply(app: *mut c_void, session: Session, action: Action, owner: &str, ticket: u64) {
    let Some(player) = PLAYER.get() else { return };
    let target = session.target;
    if !notifications::card::focused() {
        return;
    }
    let Some(view) = current(target.row).filter(|view| view.session() == session) else {
        return;
    };
    // SAFETY: on the app thread. The lookup rejects released and leased
    // generations. Only compare the allocation here, before taking the lease.
    if !unsafe { composer::inspect_entity(app, target.entity, |entity| entity.addr() == view.address) } {
        return;
    }
    let mut rate_changed = false;
    open_channel::update(app, view.handle, TYPE, |entity, cx| {
        if entity.addr() != view.address
            || state::account_generation() != target.account
            || target.row.pane() != Some(target.pane)
        {
            return;
        }
        // SAFETY: the voice player is leased. The workspace is a separate
        // entity and must still display this exact side view.
        if let Pane::Sidebar(token) = target.pane
            && !unsafe { sidebar_chat::still_mounted(app, target.row.channel, token) }
        {
            return;
        }
        // SAFETY: the typed entity was just verified and leased for this callback.
        let Some((message, sender, playback)) = (unsafe { player.fields.read(entity.cast()) }) else {
            return;
        };
        if message != target.row.message || sender != target.sender || !action.targets(playback, session.player) {
            return;
        }
        // SAFETY: the entity is leased here. A restart can precede the next draw.
        if unsafe { rates::player_id(entity.cast()) } != Some(session.player) {
            return;
        }
        // SAFETY: these are the three native callbacks used by the player
        // with this same view and context. Seek receives seconds in XMM1.
        unsafe {
            type Command = extern "C-unwind" fn(*mut c_void, *mut c_void);
            type Seek = extern "C-unwind" fn(*mut c_void, f64, *mut c_void);
            match action {
                Action::Playing(want) if want == playback.playing => {}
                Action::Playing(_) => std::mem::transmute::<usize, Command>(player.toggle)(entity, cx),
                Action::Seek(time) => std::mem::transmute::<usize, Seek>(player.seek)(entity, time, cx),
                Action::CycleRate => std::mem::transmute::<usize, Command>(player.cycle)(entity, cx),
                Action::Rate(id, rate) if view.player == Some(id) => {
                    rate_changed = rates::apply(entity.cast(), target, id, rate, owner, ticket);
                }
                Action::Rate(..) => {}
            }
        }
    });
    if rate_changed {
        Gpui::notify_view(app, target.entity);
    }
}

fn control(args: &Value) -> bool {
    let request = &args[0];
    let Some(owner) = args[1].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(row) = Row::parse(&request["channelId"], &request["messageId"]) else {
        return false;
    };
    if !notifications::card::focused() {
        return false;
    }
    let Some(view) = current(row) else { return false };
    let Some(action) = Action::parse(request, view.player).filter(|a| a.targets(view.playback, view.player)) else {
        return false;
    };
    let Some(ticket) = cache().reserve(owner) else {
        return false;
    };
    let name = owner.to_owned();
    let session = view.session();
    if !notifications::run_on_app(move |app| {
        if matches!(action, Action::Rate(..)) {
            // Claim and assign the override together immediately before the
            // native command. Also cancel unclaimed tickets on stale views.
            apply(app, session, action, &name, ticket);
            cache().claim(&name, ticket);
        } else if cache().claim(&name, ticket) {
            apply(app, session, action, &name, ticket);
        }
    }) {
        cache().claim(owner, ticket);
        return false;
    }
    notifications::wake();
    true
}

fn setup(image: &Image) -> Result<usize, String> {
    if !composer::entity_lookup_ready()
        || open_channel::update_entity().is_none()
        || !notifications::app_tasks_available()
    {
        return Err("missing GPUI player lookup, update or task queue".into());
    }
    let player = locate::player(image)?;
    let site = player.site;
    let speed = locate::speed(image, &player);
    if PLAYER.get().is_some() {
        return Err("already installed".into());
    }
    // SAFETY: installed during loader startup. The VoiceMessageView vtable
    // identifies this one-argument destructor and its trampoline.
    let hook = unsafe { Hook::install(player.drop, retire as *const () as usize, &DROP) }?;
    std::mem::forget(hook);
    replace_direct_call(
        image,
        player.rate_site,
        player.getter,
        rate as *const () as usize,
        || {
            GETTER.store(player.getter, Ordering::Release);
            Ok(())
        },
    )?;
    replace_direct_call(image, site, player.render, render as *const () as usize, || {
        RENDER.store(player.render, Ordering::Release);
        PLAYER.set(player).map_err(|_| "already installed")
    })?;
    if let Err(reason) = speed.and_then(|sites| rates::install(image, PLAYER.get().ok_or("missing player")?, sites)) {
        crate::log(&format!("voice message playback rates: {reason}"));
    }
    natives::register("getVoiceMessagePlayback", |args| {
        let Some(view) = Row::parse(&args[0], &args[1]).and_then(current) else {
            return Ok(Value::Null);
        };
        Ok(rates::describe(view))
    });
    if rates::available() {
        natives::register("controlVoiceMessage", |args| Ok(Value::Bool(control(args))));
    }
    Ok(site)
}

pub(crate) fn install(image: &Image) -> Option<(usize, usize)> {
    match setup(image) {
        Ok(site) => Some((site, PLAYER.get()?.render)),
        Err(reason) => {
            crate::log(&format!("voice message playback: {reason}"));
            None
        }
    }
}
