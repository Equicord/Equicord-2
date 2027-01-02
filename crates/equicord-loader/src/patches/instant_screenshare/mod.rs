pub(crate) mod choice;
mod preview;

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::locate::{caller_functions, functions_referencing};
use crate::api::{RequestScope, state};
use crate::components::gpui::{Gpui, surface_hooks};
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::Op;

fn locate(image: &Image) -> Result<usize, String> {
    let mut targets = Vec::new();
    for action in functions_referencing(image, b"voice::OpenGoLive") {
        for caller in caller_functions(image, action) {
            let Some((_, end)) = image.function_bounds(caller) else {
                continue;
            };
            flow::walk::<()>(image, caller, end, |ins, state| {
                if matches!(ins.op, Op::Call(_))
                    && state.argument(0) == Value::Constant(1)
                    && state.argument(1) == Value::Argument(0)
                    && state.argument(2) == Value::Argument(1)
                    && image
                        .branches(ins.at, ins.next(), Callees::CALLS)
                        .iter()
                        .any(|(_, callee)| *callee == action)
                {
                    targets.push(caller);
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            });
        }
    }
    let [target] = targets[..] else {
        return Err("Go Live window action not unique".into());
    };
    arguments::forwards(image, target, 2).map_err(|e| e.describe("Go Live"))?;
    Ok(target)
}

static OPEN: OnceLock<usize> = OnceLock::new();
static CHANGE: OnceLock<usize> = OnceLock::new();

pub(crate) fn install_change(target: usize) {
    let _ = CHANGE.set(target);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Destination {
    window: usize,
    hwnd: usize,
    workspace: u64,
}

impl Destination {
    fn current() -> Option<Self> {
        let window = Gpui::main_window();
        (window != 0).then_some(Self {
            window,
            hwnd: notifications::card::foreground_window()?,
            workspace: super::open_channel::workspace_accessory_id(),
        })
    }
}

struct Request {
    owner: String,
    scope: RequestScope,
    destination: Destination,
    voice: state::VoiceConnection,
    queued: Instant,
}

impl Request {
    fn current(&self, destination: Destination, voice: state::VoiceConnection) -> bool {
        self.destination == destination
            && self.voice == voice
            && self.scope.active()
            && self.queued.elapsed() <= Duration::from_secs(5)
    }
}

static PENDING: Mutex<Option<Arc<Request>>> = Mutex::new(None);
static WAITING: AtomicBool = AtomicBool::new(false);

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("Go Live: {error}"),
    };
    preview::install(image);
    let _ = OPEN.set(target);
    "Go Live: native picker located".into()
}

// Window::draw is installed later than the native picker. A dispatch-only
// hook cannot service a request queued after the click while the UI is idle.
pub(crate) fn enable() {
    if OPEN.get().is_some() {
        natives::register_scoped("openGoLive", |args, scope| {
            if !state::in_voice() {
                return Ok(false.into());
            }
            let Some(destination) = Destination::current() else {
                return Ok(false.into());
            };
            Ok(queue_for(args, scope, destination, surface_hooks::request_draw)?.into())
        });
    }
    if CHANGE.get().is_some() {
        choice::enable();
        natives::register_scoped("openCaptureSourcePicker", |args, scope| {
            let key = args[0].as_str().ok_or("Expected an active stream key")?;
            if key.len() > 128 || !state::matches_own_stream(key.as_bytes()) {
                return Ok(false.into());
            }
            let Some(voice) = state::voice_connection().filter(|voice| voice.sharing) else {
                return Ok(false.into());
            };
            let Some(destination) = Destination::current() else {
                return Ok(false.into());
            };
            if !state::matches_own_stream(key.as_bytes()) {
                return Ok(false.into());
            }
            let owner = request_owner(args)?;
            // Record the key first: the redraw can claim the request at once.
            queue_selection(owner, key, state::account_generation());
            let queued = queue_voice(owner, scope, destination, voice, surface_hooks::request_draw);
            if !queued {
                settle_queued(owner, Ended::Unavailable);
            }
            Ok(queued.into())
        });
        natives::register_scoped("captureSourceSelection", |args, scope| {
            let key = args[0].as_str().ok_or("Expected a stream key")?;
            let owner = request_owner(args)?;
            if !scope.active() {
                return Ok(serde_json::Value::Null);
            }
            let live = Live::read(Some(key));
            Ok(selection_json(owner, key, live))
        });
    }
}

fn request_owner(args: &serde_json::Value) -> Result<&str, String> {
    args[1]
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Missing owner".into())
}

fn queue_for(
    args: &serde_json::Value,
    scope: RequestScope,
    destination: Destination,
    redraw: impl FnOnce(usize) -> bool,
) -> Result<bool, String> {
    let channel = args[0].as_str().ok_or("Expected a voice channel")?;
    let Some(channel) = channel
        .parse()
        .ok()
        .filter(|&id| extensions::is_snowflake(id) && id.to_string() == channel)
    else {
        return Err("Expected a voice channel ID".into());
    };
    let owner = request_owner(args)?;
    let Some(voice) = state::voice_connection().filter(|v| v.channel == channel && !v.sharing) else {
        return Ok(false);
    };
    Ok(queue_voice(owner, scope, destination, voice, redraw))
}

fn queue_voice(
    owner: &str,
    scope: RequestScope,
    destination: Destination,
    voice: state::VoiceConnection,
    redraw: impl FnOnce(usize) -> bool,
) -> bool {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if !scope.active()
        || pending
            .as_ref()
            .is_some_and(|request| request.current(destination, voice))
    {
        return false;
    }
    let request = Arc::new(Request {
        owner: owner.to_owned(),
        scope,
        destination,
        voice,
        queued: Instant::now(),
    });
    *pending = Some(request.clone());
    WAITING.store(true, Ordering::Release);
    drop(pending);
    if redraw(destination.hwnd) {
        return true;
    }
    retire(|pending| Arc::ptr_eq(pending, &request));
    false
}

fn retire(matches: impl FnOnce(&Arc<Request>) -> bool) -> bool {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if !pending.as_ref().is_some_and(matches) {
        return false;
    }
    *pending = None;
    WAITING.store(false, Ordering::Release);
    true
}

pub(crate) fn release_owner(owner: &str) {
    retire(|request| request.owner == owner);
    let mut chooser = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    if chooser.as_ref().is_some_and(|open| open.owner == owner) {
        *chooser = None;
    }
    drop(chooser);
    SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()).remove(owner);
}

// Runs under the state lock. Touch only this module's own locks.
pub(crate) fn clear_account() {
    retire(|_| true);
    *CHOOSER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    WATCHING.store(false, Ordering::Release);
    SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn take_frame_request(window: usize, active: bool, current: Option<Destination>) -> Option<Arc<Request>> {
    let request = PENDING.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    if !active && window != request.destination.window {
        return None;
    }
    // Account reset holds the state lock when clearing this queue. Reclaim
    // only this same request after checking state without the queue lock.
    claim(
        &request,
        current.filter(|d| active && d.window == window),
        state::voice_connection(),
    )
    .then_some(request)
}

fn claim(request: &Arc<Request>, current: Option<Destination>, voice: Option<state::VoiceConnection>) -> bool {
    retire(|active| Arc::ptr_eq(active, request))
        && current
            .zip(voice)
            .is_some_and(|(destination, voice)| request.current(destination, voice))
}

/// # Safety
/// Window::draw has committed its frame and still owns both borrows.
pub(crate) unsafe fn frame_drawn(window: usize, app: usize, active: impl FnOnce() -> bool) {
    if WATCHING.load(Ordering::Acquire) && app != 0 {
        // SAFETY: the committed frame still borrows this App.
        watch_chooser(unsafe { super::vc_panel_settings::capture_picker_identity(app as *mut c_void) });
        if !WAITING.load(Ordering::Acquire) {
            // SAFETY: the same committed frame still owns both borrows.
            unsafe { choice::after_draw(window, app, active) };
            return;
        }
    }
    // A concurrent opener or dismissed picker must not carry a retained
    // tile forward to a different draw.
    choice::discard();
    if !WAITING.load(Ordering::Acquire) || window == 0 || app == 0 {
        return;
    }
    let Some(request) = take_frame_request(window, active(), Destination::current()) else {
        return;
    };
    if !request.scope.active() || state::voice_connection() != Some(request.voice) {
        return;
    }
    if request.voice.sharing {
        let Some(&target) = CHANGE.get() else { return };
        type Change = unsafe extern "C-unwind" fn(&(), *mut c_void, *mut c_void);
        let app = app as *mut c_void;
        // SAFETY: query the native gate while the same App borrow is live.
        if !unsafe { super::vc_panel_settings::app_capture_picker_available(app) }
            || !request.scope.active()
            || state::voice_connection() != Some(request.voice)
        {
            settle_queued(&request.owner, Ended::Unavailable);
            return;
        }
        // Refuse while any stock chooser is live: its submission could not
        // be told apart from the one ours would open.
        // SAFETY: the same App borrow as the gate above.
        if unsafe { super::vc_panel_settings::capture_picker_identity(app) }.is_some() {
            settle_queued(&request.owner, Ended::Unavailable);
            return;
        }
        let account = state::account_generation();
        if !open_chooser(&request, account) {
            return;
        }
        // SAFETY: the stock empty-capture action borrows this Window and App
        // and opens the app picker for the same active share.
        unsafe { std::mem::transmute::<usize, Change>(target)(&(), window as *mut _, app) }
        // SAFETY: the same App borrow, right after the stock callback returns.
        bind_chooser(&request.owner, unsafe {
            super::vc_panel_settings::capture_picker_identity(app)
        });
        return;
    }
    let Some(&target) = OPEN.get() else { return };
    type Open = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void);
    // SAFETY: the two-argument wrapper forwards the live Window and App to OpenGoLive.
    unsafe { std::mem::transmute::<usize, Open>(target)(window as *mut _, app as *mut _) }
}

/// A chooser without a submission or an observed dismissal expires here.
const CHOOSER_LIMIT: Duration = Duration::from_secs(300);
/// A queued request that no frame opened is reported unavailable after the
/// same limit as the frame claim itself.
const QUEUE_LIMIT: Duration = Duration::from_secs(5);

/// The source String the stock chooser submitted, copied before the stock
/// call consumes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SubmittedSource {
    Absent,
    Id(String),
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    Stopped,
    Account,
    Stream,
    Expired,
    Superseded,
    Unavailable,
    Dismissed,
}

impl Ended {
    fn name(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Account => "account",
            Self::Stream => "stream",
            Self::Expired => "expired",
            Self::Superseded => "superseded",
            Self::Unavailable => "unavailable",
            Self::Dismissed => "dismissed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Queued(Instant),
    Open,
    Submitted(SubmittedSource),
    Ended(Ended),
}

/// The latest openCaptureSourcePicker outcome of one plugin.
struct Selection {
    key: String,
    account: u64,
    phase: Phase,
    preview: Option<preview::Publication>,
}

/// The stock app chooser one request opened for one owned active stream.
/// Only its first stock submission in the same account, voice session and
/// stream, made while this chooser's GoLivePicker is the live one, is
/// attributed to it.
struct Chooser {
    owner: String,
    /// The GoLivePicker entity ID our callback created, bound on its frame.
    picker: Option<u64>,
    source_ids: Option<Vec<String>>,
    destination: Destination,
    choice: Option<Arc<choice::Choice>>,
    scope: RequestScope,
    account: u64,
    voice: state::VoiceConnection,
    key: String,
    opened: Instant,
}

/// Lock order: CHOOSER, then SELECTIONS. Neither is held across a state read.
static CHOOSER: Mutex<Option<Chooser>> = Mutex::new(None);
static SELECTIONS: Mutex<BTreeMap<String, Selection>> = Mutex::new(BTreeMap::new());
/// A bound chooser is open, so frames watch for its dismissal.
static WATCHING: AtomicBool = AtomicBool::new(false);

/// State read before taking this module's locks, for the chooser's key.
struct Live {
    key: Option<String>,
    account: u64,
    voice: Option<state::VoiceConnection>,
    own_stream: bool,
}

impl Live {
    fn read(key: Option<&str>) -> Self {
        Self {
            key: key.map(str::to_owned),
            account: state::account_generation(),
            voice: state::voice_connection(),
            own_stream: key.is_some_and(|key| state::matches_own_stream(key.as_bytes())),
        }
    }
}

impl Chooser {
    fn check(&self, live: &Live) -> Result<(), Ended> {
        if !self.scope.active() {
            return Err(Ended::Stopped);
        }
        if live.account != self.account {
            return Err(Ended::Account);
        }
        if live.key.as_deref() != Some(self.key.as_str()) || !live.own_stream || live.voice != Some(self.voice) {
            return Err(Ended::Stream);
        }
        if self.opened.elapsed() > CHOOSER_LIMIT {
            return Err(Ended::Expired);
        }
        Ok(())
    }
}

fn chooser_key() -> Option<String> {
    CHOOSER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|open| open.key.clone())
}

fn settle(selections: &mut BTreeMap<String, Selection>, chooser: &Chooser, phase: Phase) {
    if let Some(selection) = selections
        .get_mut(&chooser.owner)
        .filter(|s| s.key == chooser.key && s.account == chooser.account)
    {
        selection.preview = matches!(&phase, Phase::Submitted(SubmittedSource::Id(_))).then(|| preview::arm(chooser));
        selection.phase = phase;
    }
}

fn queue_selection(owner: &str, key: &str, account: u64) {
    SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        owner.to_owned(),
        Selection {
            key: key.to_owned(),
            account,
            phase: Phase::Queued(Instant::now()),
            preview: None,
        },
    );
}

fn settle_queued(owner: &str, ended: Ended) {
    let mut selections = SELECTIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(selection) = selections
        .get_mut(owner)
        .filter(|s| matches!(s.phase, Phase::Queued(_)))
    {
        selection.phase = Phase::Ended(ended);
    }
}

/// Bind the chooser this request is about to open to its queued stream key.
fn open_chooser(request: &Request, account: u64) -> bool {
    let key = SELECTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&request.owner)
        .filter(|s| s.account == account && matches!(s.phase, Phase::Queued(_)))
        .map(|s| s.key.clone());
    let Some(key) = key else { return false };
    let live = Live::read(Some(&key));
    let chooser = Chooser {
        owner: request.owner.clone(),
        picker: None,
        source_ids: None,
        destination: request.destination,
        choice: None,
        scope: request.scope.clone(),
        account,
        voice: request.voice,
        key,
        opened: Instant::now(),
    };
    if let Err(ended) = chooser.check(&live) {
        settle_queued(&request.owner, ended);
        return false;
    }
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let mut selections = SELECTIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(previous) = open.take() {
        settle(&mut selections, &previous, Phase::Ended(Ended::Superseded));
    }
    let queued = selections
        .get(&chooser.owner)
        .is_some_and(|s| s.key == chooser.key && s.account == account && matches!(s.phase, Phase::Queued(_)));
    if !queued {
        return false;
    }
    settle(&mut selections, &chooser, Phase::Open);
    *open = Some(chooser);
    true
}

/// Bind the chooser our callback just opened to the live GoLivePicker. No
/// chooser was live before the callback, so a live one now is ours. Without
/// one the request cannot be attributed and ends.
fn bind_chooser(owner: &str, picker: Option<u64>) {
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(chooser) = open
        .as_mut()
        .filter(|chooser| chooser.owner == owner && chooser.picker.is_none())
    else {
        return;
    };
    if picker.is_some() {
        chooser.picker = picker;
        WATCHING.store(true, Ordering::Release);
        return;
    }
    let chooser = open.take().expect("chooser checked above");
    settle(
        &mut SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()),
        &chooser,
        Phase::Ended(Ended::Unavailable),
    );
}

/// Copy only the rows rendered for a plugin's bound picker. Neither closure
/// calls Phoenix or takes a lock. No native references survive the render.
pub(crate) fn chooser_sources(picker: impl FnOnce() -> u64, snapshot: impl FnOnce() -> Option<Vec<String>>) {
    if !WATCHING.load(Ordering::Acquire) {
        return;
    }
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(chooser) = open.as_mut()
        && chooser.picker == Some(picker())
    {
        chooser.source_ids = snapshot();
        if chooser.source_ids.is_none() {
            chooser.choice = None;
        }
    }
}

/// On a frame after binding: the chooser is dismissed once its GoLivePicker
/// is no longer the live one.
fn watch_chooser(live: Option<u64>) {
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(picker) = open.as_ref().map(|chooser| chooser.picker) else {
        WATCHING.store(false, Ordering::Release);
        return;
    };
    if picker.is_none() || picker == live {
        return;
    }
    let chooser = open.take().expect("chooser checked above");
    WATCHING.store(false, Ordering::Release);
    settle(
        &mut SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()),
        &chooser,
        Phase::Ended(Ended::Dismissed),
    );
}

/// A stock submission claimed by the open chooser, before the stock call.
pub(crate) struct Claim {
    chooser: Chooser,
    source: SubmittedSource,
}

/// Claim the open chooser for this stock submission. `identify` reads the
/// live GoLivePicker and copies the submitted String. It runs only when a
/// valid chooser is claimed. A submission from any other picker is not ours,
/// and means our chooser is no longer the live one.
pub(crate) fn chooser_submitting(identify: impl FnOnce() -> (Option<u64>, SubmittedSource)) -> Option<Claim> {
    preview::invalidate();
    let key = chooser_key()?;
    let live = Live::read(Some(&key));
    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let chooser = open.take_if(|chooser| chooser.key == key)?;
    drop(open);
    if let Err(ended) = chooser.check(&live) {
        settle(
            &mut SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()),
            &chooser,
            Phase::Ended(ended),
        );
        return None;
    }
    let (picker, source) = identify();
    if chooser.picker.is_none() || picker != chooser.picker {
        let ended = if chooser.picker.is_none() {
            Ended::Unavailable
        } else {
            Ended::Dismissed
        };
        settle(
            &mut SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()),
            &chooser,
            Phase::Ended(ended),
        );
        return None;
    }
    Some(Claim { chooser, source })
}

/// After the stock submission returns, the same owned stream must still be
/// the active share of the same account and voice session.
pub(crate) fn chooser_submitted(claim: Claim) {
    let live = Live::read(Some(&claim.chooser.key));
    let phase = match claim.chooser.check(&live) {
        Ok(()) => Phase::Submitted(claim.source),
        Err(ended) => Phase::Ended(ended),
    };
    settle(
        &mut SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()),
        &claim.chooser,
        phase,
    );
}

/// The owner's latest outcome for `key`. An open chooser that no longer
/// holds, or a queued request no frame opened, ends here.
fn selection_json(owner: &str, key: &str, live: Live) -> serde_json::Value {
    use serde_json::{Value, json};

    let mut open = CHOOSER.lock().unwrap_or_else(|e| e.into_inner());
    let mut selections = SELECTIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(chooser) = open
        .as_ref()
        .filter(|c| c.owner == owner && live.key.as_deref() == Some(c.key.as_str()))
        && let Err(ended) = chooser.check(&live)
    {
        settle(&mut selections, chooser, Phase::Ended(ended));
        *open = None;
    }
    let source_ids = open
        .as_ref()
        .filter(|c| c.owner == owner && c.key == key && c.account == live.account)
        .and_then(|c| c.source_ids.clone());
    drop(open);
    let Some(selection) = selections
        .get_mut(owner)
        .filter(|s| s.key == key && s.account == live.account)
    else {
        return Value::Null;
    };
    if let Phase::Queued(at) = selection.phase
        && at.elapsed() > QUEUE_LIMIT
    {
        selection.phase = Phase::Ended(Ended::Unavailable);
    }
    let applied = selection
        .preview
        .as_ref()
        .is_some_and(|p| p.applied && p.current(&live));
    let mut result = json!({ "streamKey": selection.key, "applied": applied });
    match &selection.phase {
        Phase::Queued(_) => result["state"] = "queued".into(),
        Phase::Open => {
            result["state"] = "open".into();
            if let Some(ids) = source_ids {
                result["sourceIds"] = ids.into();
            }
        }
        Phase::Submitted(source) => {
            result["state"] = "submitted".into();
            let (id, status) = match source {
                SubmittedSource::Id(id) => (Value::from(id.as_str()), "id"),
                SubmittedSource::Absent => (Value::Null, "none"),
                SubmittedSource::Unreadable => (Value::Null, "unreadable"),
            };
            result["sourceId"] = id;
            result["source"] = status.into();
        }
        Phase::Ended(ended) => {
            result["state"] = "ended".into();
            result["reason"] = ended.name().into();
        }
    }
    result
}

#[cfg(test)]
fn take_frame(window: usize, active: bool, current: Option<Destination>) -> bool {
    take_frame_request(window, active, current).is_some()
}

#[cfg(test)]
const MAIN: Destination = Destination {
    window: 10,
    hwnd: 20,
    workspace: 30,
};

#[cfg(test)]
fn queue(args: &serde_json::Value) -> Result<bool, String> {
    queue_for(args, RequestScope::account(), MAIN, |hwnd| hwnd == MAIN.hwnd)
}

#[cfg(test)]
fn take_request() -> bool {
    take_frame(MAIN.window, true, Some(MAIN))
}

#[test]
fn instant_screenshare_rechecks_voice_before_opening_once() {
    use serde_json::json;
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    let channel = "848339671629299742";
    let action = json!([channel, "Owner"]);
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    assert!(!queue(&action).unwrap());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742"}"#,
    );
    assert!(queue(&json!([channel])).is_err());
    assert!(queue(&json!(["oops", "Owner"])).is_err());
    assert!(!queue(&json!(["848339671629299743", "Owner"])).unwrap());
    assert!(queue(&action).unwrap());
    assert!(!queue(&json!([channel, "Other"])).unwrap());
    release_owner("Other");
    assert!(take_request());
    assert!(!take_request());
    assert!(queue(&action).unwrap());
    let stale = PENDING.lock().unwrap().clone().unwrap();
    release_owner("Owner");
    assert!(!take_request());
    assert!(queue(&action).unwrap());
    assert!(!claim(&stale, Some(MAIN), state::voice_connection()));
    assert!(take_request());
    assert!(queue(&action).unwrap());
    Arc::get_mut(PENDING.lock().unwrap().as_mut().unwrap()).unwrap().queued -= Duration::from_secs(6);
    assert!(!take_request());
    assert!(queue(&action).unwrap());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742","self_stream":true}"#,
    );
    assert!(!take_request());
    assert!(!queue(&action).unwrap());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742"}"#,
    );
    assert!(queue(&action).unwrap());
    state::ingest("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    assert!(!take_request());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742"}"#,
    );
    assert!(queue(&action).unwrap());
    state::reset();
    assert!(PENDING.lock().unwrap().is_none());
}

#[test]
fn instant_screenshare_same_channel_does_not_reuse_a_previous_call_or_stream() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    let action = serde_json::json!(["848339671629299742", "Owner"]);
    let update = |session, sharing, muted| {
        let voice = serde_json::json!({
            "user_id":"100", "channel_id":"848339671629299742",
            "self_stream":sharing, "session_id":session, "self_mute":muted
        });
        state::ingest("VOICE_STATE_UPDATE", &voice.to_string());
    };
    update("first", false, false);
    assert!(state::query("voiceState", "100", "").get("session_id").is_none());
    assert!(queue(&action).unwrap());
    update("first", false, true);
    assert!(take_request());
    assert!(queue(&action).unwrap());
    update("first", true, true);
    update("first", false, true);
    assert!(!take_request());
    assert!(queue(&action).unwrap());
    update("second", false, false);
    assert!(!take_request());
    assert!(queue(&action).unwrap());
    state::ingest("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    update("second", false, false);
    assert!(!take_request());
    // A second explicit action must not wait for a frame to clear a stale
    // request after an intervening stream or same-channel reconnect.
    assert!(queue(&action).unwrap());
    update("second", true, false);
    update("second", false, false);
    assert!(queue(&action).unwrap());
    update("third", false, false);
    assert!(queue(&action).unwrap());
    assert!(take_request());
    assert!(!take_request());
    state::reset();
}

#[test]
fn instant_screenshare_claims_only_the_original_active_window_and_registration() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    let action = serde_json::json!(["848339671629299742", "Owner"]);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742"}"#,
    );
    let enqueue = |destination| queue_for(&action, RequestScope::account(), destination, |_| true).unwrap();
    assert!(!queue_for(&action, RequestScope::account(), MAIN, |_| false).unwrap());
    assert!(!WAITING.load(Ordering::Acquire));
    assert!(enqueue(MAIN));
    assert!(!take_frame(40, false, Some(MAIN)));
    assert!(take_request());
    assert!(!take_request());
    assert!(enqueue(MAIN));
    assert!(!take_frame(MAIN.window, false, Some(MAIN)));
    assert!(!take_request());
    assert!(enqueue(MAIN));
    assert!(!take_frame(MAIN.window, true, None));
    assert!(!take_request());
    for new in [
        Destination { window: 11, ..MAIN },
        Destination { hwnd: 21, ..MAIN },
        Destination { workspace: 31, ..MAIN },
    ] {
        assert!(enqueue(MAIN));
        assert!(!take_frame(new.window, true, Some(new)));
        assert!(!take_request());
        assert!(enqueue(MAIN));
        assert!(enqueue(new));
        assert!(take_frame(new.window, true, Some(new)));
    }
    let owner = Arc::new(());
    let scope = RequestScope::plugin(&owner);
    assert!(queue_for(&action, scope.clone(), MAIN, |_| true).unwrap());
    drop(owner);
    assert!(!take_request());
    assert!(!queue_for(&action, scope, MAIN, |_| true).unwrap());
    assert!(enqueue(MAIN));
    release_owner("Owner");
    assert!(!WAITING.load(Ordering::Acquire));
    assert!(!take_request());
    state::reset();
}

#[test]
fn instant_screenshare_locates_go_live() {
    use crate::utils::pins::{Address, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let target = locate(&image).unwrap();
    // The native stage-stream button's no-capture callback passes its live
    // Window and App (arguments 2 and 3) through a branch that discards the
    // click event. Require the same two arguments at the picker wrapper.
    let forwarding = |callee: usize, first: u8| {
        image
            .call_refs(callee)
            .into_iter()
            .filter_map(|site| {
                let (start, end) = image.function_bounds(site)?;
                flow::walk(&image, start, end, |ins, state| {
                    if ins.at == site
                        && matches!(ins.op, Op::Call(_))
                        && state.argument(0) == Value::Argument(first)
                        && state.argument(1) == Value::Argument(first + 1)
                    {
                        return ControlFlow::Break(start);
                    }
                    ControlFlow::Continue(())
                })
            })
            .collect::<Vec<_>>()
    };
    let panels = functions_referencing(&image, b"stage-stream");
    let mut buttons = std::collections::BTreeSet::new();
    for branch in forwarding(target, 0) {
        for callback in forwarding(branch, 2) {
            for slot in image.pointer_refs(callback) {
                let Some(table) = slot.checked_sub(24) else { continue };
                if image.read_uint(table, 8) != Some(0)
                    || image.read_uint(table + 8, 8) != Some(0)
                    || image.read_uint(table + 16, 8) != Some(1)
                {
                    continue;
                }
                for constructor in image
                    .lea_refs(table)
                    .into_iter()
                    .filter_map(|site| image.function_start(site))
                {
                    if image.call_refs(constructor).into_iter().any(|site| {
                        image
                            .function_start(site)
                            .is_some_and(|caller| panels.contains(&caller))
                    }) {
                        buttons.insert(callback);
                    }
                }
            }
        }
    }
    assert_eq!(buttons.len(), 1, "native Go Live button Window/App pair");
    let mut pins = Pins::open(&image, "instant_screenshare");
    pins.pin("open_go_live", Some(Address(target - image.base)));
}

#[cfg(test)]
fn sharing_request(owner: &str, scope: RequestScope) -> Request {
    Request {
        owner: owner.to_owned(),
        scope,
        destination: MAIN,
        voice: state::voice_connection().unwrap(),
        queued: Instant::now(),
    }
}

#[cfg(test)]
fn selection(owner: &str, key: &str) -> serde_json::Value {
    selection_json(owner, key, Live::read(Some(key)))
}

#[cfg(test)]
const PICKER: u64 = 0x0000_0007_0000_0003;

#[cfg(test)]
fn open_bound(owner: &str, key: &str, scope: RequestScope, account: u64) -> bool {
    queue_selection(owner, key, account);
    let opened = open_chooser(&sharing_request(owner, scope), account);
    if opened {
        bind_chooser(owner, Some(PICKER));
    }
    opened
}

#[test]
fn instant_screenshare_attributes_one_submission_to_the_owned_active_stream() {
    use serde_json::json;
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    let share = |sharing: bool| {
        let voice = json!({
            "user_id":"100", "channel_id":"848339671629299742", "session_id":"first", "self_stream":sharing
        });
        state::ingest("VOICE_STATE_UPDATE", &voice.to_string());
    };
    share(true);
    let key = "call:848339671629299742:100";
    assert!(state::matches_own_stream(key.as_bytes()));
    let account = state::account_generation();
    let ours = || (Some(PICKER), SubmittedSource::Id("window:B".into()));
    let open = || open_bound("Owner", key, RequestScope::account(), account);

    // No chooser: the stock submission passes through without a copy.
    assert!(chooser_submitting(|| unreachable!()).is_none());
    assert!(selection("Owner", key).is_null());

    queue_selection("Owner", key, account);
    assert_eq!(selection("Owner", key)["state"], "queued");
    assert!(selection("Owner", "call:1:100").is_null());
    assert!(selection("Other", key).is_null());
    assert!(open_chooser(
        &sharing_request("Owner", RequestScope::account()),
        account
    ));
    assert_eq!(selection("Owner", key)["state"], "open");
    // Before binding no submission is credited, and the request ends.
    assert!(chooser_submitting(|| (Some(PICKER), SubmittedSource::Absent)).is_none());
    assert_eq!(selection("Owner", key)["reason"], "unavailable");

    assert!(open());
    assert_eq!(selection("Owner", key)["state"], "open");
    let claim = chooser_submitting(ours).unwrap();
    // A second submission is not ours.
    assert!(chooser_submitting(|| unreachable!()).is_none());
    chooser_submitted(claim);
    assert_eq!(
        selection("Owner", key),
        json!({"streamKey": key, "state": "submitted", "sourceId": "window:B", "source": "id", "applied": false})
    );

    // A submission from another GoLivePicker is never credited.
    assert!(open());
    assert!(chooser_submitting(|| (Some(PICKER + 1), SubmittedSource::Id("window:C".into()))).is_none());
    assert_eq!(selection("Owner", key)["reason"], "dismissed");
    assert!(open());
    assert!(chooser_submitting(|| (None, SubmittedSource::Absent)).is_none());
    assert_eq!(selection("Owner", key)["reason"], "dismissed");

    // A submission without a source String is reported as such.
    assert!(open());
    chooser_submitted(chooser_submitting(|| (Some(PICKER), SubmittedSource::Absent)).unwrap());
    assert_eq!(selection("Owner", key)["sourceId"], serde_json::Value::Null);
    assert_eq!(selection("Owner", key)["source"], "none");

    // The stream ends while the stock submission runs.
    assert!(open());
    let claim = chooser_submitting(ours).unwrap();
    share(false);
    chooser_submitted(claim);
    assert_eq!(selection("Owner", key)["reason"], "stream");

    // A restarted share has the same key but a new activity.
    share(true);
    assert!(open());
    share(false);
    share(true);
    assert!(chooser_submitting(|| unreachable!()).is_none());
    assert_eq!(selection("Owner", key)["reason"], "stream");
    state::reset();
}

#[test]
fn instant_screenshare_chooser_binds_and_watches_its_own_picker() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742","session_id":"first","self_stream":true}"#,
    );
    let key = "call:848339671629299742:100";
    let account = state::account_generation();

    // The stock callback opened no picker on its frame.
    queue_selection("Owner", key, account);
    assert!(open_chooser(
        &sharing_request("Owner", RequestScope::account()),
        account
    ));
    bind_chooser("Owner", None);
    assert_eq!(selection("Owner", key)["reason"], "unavailable");
    assert!(!WATCHING.load(Ordering::Acquire));

    // Binding only applies to the owner's unbound chooser.
    assert!(open_bound("Owner", key, RequestScope::account(), account));
    assert!(WATCHING.load(Ordering::Acquire));
    bind_chooser("Owner", Some(PICKER + 1));
    bind_chooser("Other", Some(PICKER + 2));
    assert_eq!(CHOOSER.lock().unwrap().as_ref().unwrap().picker, Some(PICKER));

    chooser_sources(|| PICKER + 1, || unreachable!());
    assert!(selection("Owner", key).get("sourceIds").is_none());
    chooser_sources(|| PICKER, || Some(vec!["screen:0".to_owned()]));
    assert_eq!(selection("Owner", key)["sourceIds"][0], "screen:0");
    assert!(selection("Other", key).get("sourceIds").is_none());

    // Frames keep it while its picker is live and end it when it is not.
    watch_chooser(Some(PICKER));
    assert_eq!(selection("Owner", key)["state"], "open");
    watch_chooser(None);
    assert_eq!(selection("Owner", key)["reason"], "dismissed");
    assert!(!WATCHING.load(Ordering::Acquire));
    assert!(open_bound("Owner", key, RequestScope::account(), account));
    watch_chooser(Some(PICKER + 1));
    assert_eq!(selection("Owner", key)["reason"], "dismissed");
    watch_chooser(None);
    assert!(!WATCHING.load(Ordering::Acquire));
    state::reset();
    assert!(!WATCHING.load(Ordering::Acquire));
}

#[test]
fn instant_screenshare_chooser_expires_with_owner_account_and_time() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"848339671629299742","session_id":"first","self_stream":true}"#,
    );
    let key = "call:848339671629299742:100";
    let account = state::account_generation();
    let open = |owner: &str, scope: RequestScope| open_bound(owner, key, scope, account);

    // Plugin stop: the scope ends, then the host releases the owner.
    let lease = Arc::new(());
    assert!(open("Owner", RequestScope::plugin(&lease)));
    drop(lease);
    assert_eq!(selection("Owner", key)["reason"], "stopped");
    assert!(CHOOSER.lock().unwrap().is_none());
    release_owner("Owner");
    assert!(selection("Owner", key).is_null());

    // A later request supersedes an earlier chooser.
    assert!(open("First", RequestScope::account()));
    assert!(open("Second", RequestScope::account()));
    assert_eq!(selection("First", key)["reason"], "superseded");
    assert_eq!(selection("Second", key)["state"], "open");
    release_owner("First");
    assert_eq!(selection("Second", key)["state"], "open");
    release_owner("Second");
    assert!(CHOOSER.lock().unwrap().is_none());

    // No submission or observed dismissal within the limit.
    assert!(open("Owner", RequestScope::account()));
    CHOOSER.lock().unwrap().as_mut().unwrap().opened -= CHOOSER_LIMIT + Duration::from_secs(1);
    assert!(chooser_submitting(|| unreachable!()).is_none());
    assert_eq!(selection("Owner", key)["reason"], "expired");

    // A queued request that no frame opened, or whose gate refused.
    queue_selection("Owner", key, account);
    settle_queued("Owner", Ended::Unavailable);
    assert_eq!(selection("Owner", key)["reason"], "unavailable");
    queue_selection("Owner", key, account);
    if let Some(s) = SELECTIONS.lock().unwrap().get_mut("Owner") {
        s.phase = Phase::Queued(Instant::now() - QUEUE_LIMIT - Duration::from_secs(1));
    }
    assert_eq!(selection("Owner", key)["reason"], "unavailable");
    assert!(!open_chooser(
        &sharing_request("Owner", RequestScope::account()),
        account
    ));

    // Only a queued request for the owned stream opens a chooser.
    queue_selection("Owner", "call:848339671629299742:200", account);
    assert!(!open_chooser(
        &sharing_request("Owner", RequestScope::account()),
        account
    ));
    assert_eq!(selection("Owner", "call:848339671629299742:200")["reason"], "stream");

    // Account change clears the chooser and every result.
    assert!(open("Owner", RequestScope::account()));
    state::ingest("READY", r#"{"user":{"id":"101","username":"other"}}"#);
    assert!(CHOOSER.lock().unwrap().is_none());
    assert!(SELECTIONS.lock().unwrap().is_empty());
    assert!(!WATCHING.load(Ordering::Acquire));
    assert!(chooser_submitting(|| unreachable!()).is_none());
    state::reset();
}
