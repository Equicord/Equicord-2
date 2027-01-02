//! The voice actor serves one active stream. Match the Arc that Phoenix
//! installs on the voice view with the one returned by the native start.
//! Only the UI thread sees this identity. It is never dereferenced or held
//! alive here. The plugin receives a fresh ID on every successful start.

use super::{Action, Observation, Player, Target, cache, notifications, state};
use crate::api::gateway;
use crate::bridge::playback::{self, VOICE as EVENT};
use crate::components::gpui::{Gpui, entity};
use crate::plugins::natives;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use serde_json::{Value, json};
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

pub(super) const OPTIONS: [f32; 4] = [0.75, 1.0, 1.5, 2.0];

#[derive(Clone, Copy)]
pub(super) struct Call {
    pub(super) method: usize,
    pub(super) site: usize,
}

pub(super) struct Sites {
    pub(super) start: Call,
    pub(super) set: Call,
    pub(super) clock_site: usize,
    pub(super) handle: usize,
    #[cfg(test)]
    pub(super) choices: usize,
}

static SITES: OnceLock<Sites> = OnceLock::new();
static START: AtomicUsize = AtomicUsize::new(0);
static SET: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
static WAITING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Active {
    account: u64,
    handle: usize,
    id: u64,
    original: f32,
    leased: Option<(u64, usize)>,
    rate: f32,
}

impl Active {
    fn matches(self, account: u64, handle: usize) -> bool {
        handle != 0 && self.account == account && self.handle == handle
    }
}

thread_local! {
    static ACTIVE: Cell<Option<Active>> = const { Cell::new(None) };
    static DRAW_VIEW: Cell<*const u8> = const { Cell::new(std::ptr::null()) };
}

#[derive(Default)]
pub(super) struct Stream {
    pub(super) id: Option<u64>,
    owner: Option<(String, u64)>,
    waiting: bool,
}

impl Stream {
    fn begin(&mut self, id: u64, interested: bool) {
        *self = Self {
            id: Some(id),
            owner: None,
            waiting: interested,
        };
    }

    fn restore_ticket(&self, owner: &str) -> Option<(u64, u64)> {
        let (name, ticket) = self.owner.as_ref()?;
        (name == owner).then_some((self.id?, *ticket))
    }

    fn owns(&self, id: u64, ticket: u64) -> bool {
        self.id == Some(id) && self.owner.as_ref().is_some_and(|(_, current)| *current == ticket)
    }
}

pub(super) fn parse(value: &Value) -> Option<Action> {
    let text = value["playerId"].as_str()?;
    let id = text.parse::<u64>().ok()?;
    let rate = value["rate"].as_f64()?;
    let speed = OPTIONS.into_iter().find(|&choice| f64::from(choice) == rate)?;
    (id != 0 && id.to_string() == text).then_some(Action::Rate(id, speed))
}

extern "C-unwind" fn start(source: *mut c_void, position: f64, rate: f32, volume: f32) -> usize {
    type Start = extern "C-unwind" fn(*mut c_void, f64, f32, f32) -> usize;
    // SAFETY: the only native constructor consumes the source and the original
    // time, speed and volume. The caller stores the resulting Arc unchanged.
    let start: Start = unsafe { std::mem::transmute(START.load(Ordering::Acquire)) };
    let account = state::account_generation();
    let handle = start(source, position, rate, volume);
    if SITES.get().is_none() || handle == 0 || account != state::account_generation() {
        return handle;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ACTIVE.set(Some(Active {
        account,
        handle,
        id,
        original: rate,
        leased: None,
        rate,
    }));
    let interested = gateway::has_after(EVENT);
    let mut cache = cache();
    if account == state::account_generation() {
        cache.stream.begin(id, interested);
        WAITING.store(false, Ordering::Release);
    }
    handle
}

fn send(rate: f32) {
    // SAFETY: this command is separate from the preference writer. Phoenix
    // passes a single f32 in XMM0 to the stream shared with seek and start.
    let set: extern "C-unwind" fn(f32) = unsafe { std::mem::transmute(SET.load(Ordering::Acquire)) };
    set(rate);
}

extern "C-unwind" fn changed(rate: f32) {
    send(rate);
    // A native wheel click takes ownership back. Expire the old ID so
    // neither a queued default nor a delayed restore can undo the click.
    if let Some(mut active) = ACTIVE.get().filter(|a| a.account == state::account_generation()) {
        active.id = NEXT.fetch_add(1, Ordering::Relaxed);
        active.original = rate;
        active.rate = rate;
        ACTIVE.set(Some(active));
        cache().stream.begin(active.id, false);
        WAITING.store(false, Ordering::Release);
    }
}

// SAFETY: caller holds the exact VoiceMessageView for the duration of this read.
unsafe fn stream_handle(view: *const u8) -> Option<usize> {
    let sites = SITES.get()?;
    if view.is_null() {
        return None;
    }
    // SAFETY: all three stream users check this field inside the entity allocation.
    Some(unsafe { view.add(sites.handle).cast::<usize>().read_unaligned() })
}

unsafe fn active(view: *const u8) -> Option<Active> {
    let current = ACTIVE.get()?;
    // SAFETY: the caller holds the typed player throughout this check.
    let handle = unsafe { stream_handle(view)? };
    current.matches(state::account_generation(), handle).then_some(current)
}

// None means that the row has a foreign or unverified stream. Only a
// genuinely empty handle can act as an idle row (Some(None)). Paused
// players keep their handle and therefore retain their actor identity.
fn actor(account: u64, handle: usize, current: Option<Active>) -> Option<Option<u64>> {
    if handle == 0 {
        return Some(None);
    }
    let current = current.filter(|a| a.matches(account, handle))?;
    Some(Some(current.id))
}

pub(super) unsafe fn player_id(view: *const u8) -> Option<Option<u64>> {
    // SAFETY: caller holds the typed player view. The same verified Arc
    // field gates the native play, pause, seek and speed commands.
    let handle = unsafe { stream_handle(view)? };
    actor(state::account_generation(), handle, ACTIVE.get())
}

pub(super) fn available() -> bool {
    SITES.get().is_some()
}

pub(super) unsafe fn draw<T>(view: *const u8, render: impl FnOnce() -> T) -> T {
    struct Reset(*const u8);
    impl Drop for Reset {
        fn drop(&mut self) {
            DRAW_VIEW.set(self.0);
        }
    }
    // Keep the view only for the duration of this borrow, including nested
    // renders. The stream may finish between the clock and the badge.
    let _reset = Reset(DRAW_VIEW.replace(view));
    render()
}

pub(super) fn displayed(native: f32) -> f32 {
    // SAFETY: draw supplies a scoped borrowed view on this same UI thread.
    unsafe { active(DRAW_VIEW.get()) }.map_or(native, |current| current.rate)
}

impl super::Cache {
    pub(super) fn claim_rate(&mut self, owner: &str, ticket: u64, target: Target, id: u64) -> bool {
        if self.stream.id != Some(id)
            || !self
                .unique(target.row)
                .is_some_and(|view| view.target == target && view.player == Some(id) && view.playback.playing)
            || !self.claim(owner, ticket)
        {
            return false;
        }
        self.stream.owner = Some((owner.to_owned(), ticket));
        true
    }
}

pub(super) unsafe fn apply(view: *const u8, target: Target, id: u64, rate: f32, owner: &str, ticket: u64) -> bool {
    // SAFETY: called inside a typed lease after checking the account, row,
    // sender, generation and current playing state a second time.
    let Some(mut current) = (unsafe { active(view) }).filter(|session| session.id == id) else {
        return false;
    };
    if current.account != target.account || !cache().claim_rate(owner, ticket, target, id) {
        return false;
    }
    send(rate);
    current.leased = Some((target.entity, view.addr()));
    current.rate = rate;
    ACTIVE.set(Some(current));
    true
}

fn restore(app: *mut c_void, id: u64, ticket: u64) {
    let Some(mut current) = ACTIVE
        .get()
        .filter(|s| s.id == id && s.account == state::account_generation())
    else {
        return;
    };
    let Some((entity_id, address)) = current.leased else {
        return;
    };
    // SAFETY: on the app thread. Match the original generation and allocation
    // before reading its live stream handle. Do not update a leased entity.
    let same = unsafe {
        entity::inspect(app, entity_id, |ptr| {
            ptr.addr() == address && player_id(ptr) == Some(Some(id))
        })
    };
    if !same {
        return;
    }
    {
        let mut cache = cache();
        if !cache.stream.owns(id, ticket) {
            return;
        }
        cache.stream.owner = None;
    }
    current.rate = current.original;
    send(current.rate);
    ACTIVE.set(Some(current));
    Gpui::notify_view(app, entity_id);
}

pub(super) fn retire(address: usize) {
    if ACTIVE
        .get()
        .and_then(|s| s.leased)
        .is_some_and(|(_, ptr)| ptr == address)
    {
        ACTIVE.set(None);
        cache().stream = Stream::default();
        clear();
    }
}

pub(super) fn clear() {
    WAITING.store(false, Ordering::Release);
}

pub(super) fn release_owner(owner: &str) {
    let interested = gateway::has_after(EVENT);
    let ticket = {
        let mut cache = cache();
        cache.pending.remove(owner);
        if !interested {
            cache.stream.waiting = false;
            WAITING.store(false, Ordering::Release);
        }
        cache.stream.restore_ticket(owner)
    };
    if let Some((id, ticket)) = ticket
        && notifications::run_on_app(move |app| restore(app, id, ticket))
    {
        notifications::wake();
    }
}

pub(super) fn describe(view: Observation) -> Value {
    json!({
        "playerId": view.player.map(|id| id.to_string()),
        "channelId": view.target.row.channel.to_string(),
        "messageId": view.target.row.message.to_string(),
        "playing": view.playback.playing,
        "positionSeconds": view.playback.position,
        "durationSeconds": view.playback.duration,
        "rate": view.rate,
    })
}

pub(super) fn observed(stream: &Stream, view: Option<Observation>) {
    if stream.waiting && view.is_some_and(|v| v.player.is_some() && v.player == stream.id && v.playback.playing) {
        WAITING.store(true, Ordering::Release);
    }
}

pub(crate) fn enable_ready() {
    if SITES.get().is_some() {
        natives::register("canObserveVoiceMessagePlayback", |_| Ok(Value::Bool(true)));
    }
}

pub(crate) fn frame_drawn(window: usize, active: impl FnOnce() -> bool) {
    if !WAITING.load(Ordering::Acquire) || window != Gpui::main_window() || !active() {
        return;
    }
    WAITING.store(false, Ordering::Release);
    let Some(id) = cache().stream.id else { return };
    let target: Option<Target> = {
        let views = cache();
        views
            .views
            .iter()
            .find(|view| view.player == Some(id) && view.target.window == window)
            .map(|v| v.target)
    };
    let Some(view) = target
        .and_then(|target| super::current(target.row))
        .filter(|v| v.player == Some(id) && v.playback.playing)
    else {
        return;
    };
    {
        let mut cache = cache();
        if cache.stream.id != Some(id) || !cache.stream.waiting {
            return;
        }
        cache.stream.waiting = false;
        WAITING.store(false, Ordering::Release);
    }
    playback::emit(EVENT, view.target.account, describe(view));
}

pub(super) fn install(image: &Image, player: &Player, sites: Sites) -> Result<(), String> {
    replace_direct_call(
        image,
        sites.start.site,
        sites.start.method,
        start as *const () as usize,
        || {
            START.store(sites.start.method, Ordering::Release);
            Ok(())
        },
    )?;
    replace_direct_call(
        image,
        sites.set.site,
        sites.set.method,
        changed as *const () as usize,
        || {
            SET.store(sites.set.method, Ordering::Release);
            Ok(())
        },
    )?;
    replace_direct_call(
        image,
        sites.clock_site,
        player.getter,
        super::rate as *const () as usize,
        || SITES.set(sites).map_err(|_| "voice playback rates already installed"),
    )?;
    natives::register("canSetVoiceMessageRate", |_| Ok(Value::Bool(true)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_and_manual_speed_changes_invalidate_owner_restore_tickets() {
        let mut stream = Stream::default();
        stream.begin(7, true);
        stream.owner = Some(("First".into(), 1));
        assert_eq!(stream.restore_ticket("First"), Some((7, 1)));
        assert_eq!(stream.restore_ticket("Other"), None);
        stream.owner = Some(("Other".into(), 2));
        assert!(!stream.owns(7, 1));
        assert!(stream.owns(7, 2));
        stream.owner = None;
        assert!(!stream.owns(7, 2));
        stream.owner = Some(("First".into(), 3));
        stream.begin(8, false);
        assert_eq!(stream.restore_ticket("First"), None);
        assert!(!stream.owns(7, 3));
        assert!(!stream.waiting);
    }

    #[test]
    fn only_the_current_account_and_live_handle_can_override_both_clock_and_badge() {
        let active = Active {
            id: 1,
            account: 7,
            handle: 23,
            original: 1.0,
            leased: None,
            rate: 1.5,
        };
        assert_eq!(actor(7, 23, Some(active)), Some(Some(1)));
        assert_eq!(actor(7, 0, Some(active)), Some(None));
        assert_eq!(actor(7, 0, None), Some(None));
        assert_eq!(actor(7, 23, None), None);
        assert_eq!(actor(7, 24, Some(active)), None);
        assert_eq!(actor(8, 23, Some(active)), None);
        assert!(active.matches(7, 23));
        assert!(!active.matches(7, 0));
        assert!(!active.matches(7, 24));
        assert!(!active.matches(8, 23));
        assert_eq!(displayed(1.0), 1.0);
        let outer = [0u8; 8];
        // SAFETY: the synthetic test has no player hook installed and never
        // dereferences the sentinel view. Exercise just the borrow scope.
        unsafe {
            draw(outer.as_ptr(), || {
                assert_eq!(DRAW_VIEW.get(), outer.as_ptr());
                draw(std::ptr::null(), || assert!(DRAW_VIEW.get().is_null()));
                assert_eq!(DRAW_VIEW.get(), outer.as_ptr());
            });
        }
        assert!(DRAW_VIEW.get().is_null());
    }
}
