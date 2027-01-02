mod header;

pub(crate) use header::redraw as redraw_header;

use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Mnemonic, Register};
use serde_json::json;

use super::open_channel;
use crate::api::RequestScope;
use crate::components::gpui::Gpui;
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::hook::Hook;

use super::locate::{functions_referencing, x86_code, x86_entry, x86_has_immediate};
use crate::utils::flow::{self, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

#[derive(Debug, Clone, Copy)]
struct Pane {
    open: usize,
    close: usize,
    dismiss: usize,
    current: usize,
    header_icon: usize,
    channel_icon: usize,
}

// Phoenix uses the ordinary channel icon resolver for thread kinds, but
// substitutes a thread glyph for other kinds in this particular header.
fn header_icons(image: &Image) -> Result<(usize, usize), String> {
    let headers = functions_referencing(image, b"thread-pane-channel");
    let mut matches = Vec::new();
    for header in headers {
        for helper in image.callees(header, Callees::CALLS) {
            let Some((start, end)) = image.function_bounds(helper) else {
                continue;
            };
            let code = x86_code(image, start, end);
            // The mask selects channel types 10, 11, 12 and 19.
            let types = (1 << 10) | (1 << 11) | (1 << 12) | (1 << 19);
            if !code
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Mov && x86_has_immediate(i, types))
                || !code.iter().any(|i| i.mnemonic() == Mnemonic::Bt)
            {
                continue;
            }
            let Some(jump) = code
                .iter()
                .find(|i| i.is_jmp_short_or_near() && !(start..end).contains(&(i.near_branch_target() as usize)))
            else {
                continue;
            };
            let resolver = jump.near_branch_target() as usize;
            let shared = image.callees(helper, Callees::CALLS);
            if image
                .callees(resolver, Callees::CALLS)
                .iter()
                .filter(|f| shared.contains(f))
                .count()
                >= 2
            {
                matches.push((helper, resolver));
            }
        }
    }
    let [(helper, resolver)] = matches[..] else {
        return Err(format!("side header icons: {} matches", matches.len()));
    };
    Ok((x86_entry(image, helper, 5)?, x86_entry(image, resolver, 3)?))
}

type HeaderIcon = extern "C-unwind" fn(*const c_void, u64, u16, u8, u8) -> u16;
type ChannelIcon = extern "C-unwind" fn(*const c_void, u64, u16) -> u16;
static HEADER_ICON: AtomicUsize = AtomicUsize::new(0);

extern "C-unwind" fn header_icon(store: *const c_void, channel: u64, kind: u16, special: u8, custom: u8) -> u16 {
    header::observe_channel(channel);
    let side = active();
    if side != 0 && extensions::is_snowflake(channel) {
        check_replacement(side, channel);
    }
    if channel == side
        && channel != 0
        && special == 0
        && custom == 0
        && !matches!(kind, 10..=12 | 19)
        && let Some(pane) = PANE.get()
    {
        // SAFETY: the header tail-calls this resolver with these same three arguments.
        let resolve: ChannelIcon = unsafe { std::mem::transmute(pane.channel_icon) };
        return resolve(store, channel, kind);
    }
    // SAFETY: preserve Phoenix's own icons for native panes and special headers.
    let original: HeaderIcon = unsafe { std::mem::transmute(HEADER_ICON.load(Ordering::Acquire)) };
    original(store, channel, kind, special, custom)
}

fn locate(image: &Image) -> Result<Pane, String> {
    let at = |column| {
        let matches = image.functions_at_column(b"chat/thread_pane.rs", column);
        match matches[..] {
            [(start, _)] => Ok(start),
            _ => Err(format!("thread pane column {column}: {} matches", matches.len())),
        }
    };
    let open = at(37)?;
    let mount = at(19)?;

    let callers = |target| {
        let mut entries: Vec<_> = image
            .callers(target)
            .into_iter()
            .filter_map(|site| image.function_bounds(site))
            .collect();
        entries.sort_unstable();
        entries.dedup();
        entries
    };
    if !callers(mount).iter().any(|&(start, _)| start == open) {
        return Err("side pane opener does not mount chat".into());
    }
    // The four-argument adapter supplies the focus and placement flags itself.
    let adapters: Vec<_> = callers(open)
        .into_iter()
        .filter(|&(start, end)| {
            flow::walk(image, start, end, |ins, state| {
                if let Op::Call(Target::Direct(target)) = ins.op {
                    use Value::{Argument, Constant};
                    return ControlFlow::Break(
                        target == open
                            && [0, 1, 2, 3, 4, 5].map(|n| state.argument(n))
                                == [
                                    Argument(0),
                                    Argument(1),
                                    Constant(1),
                                    Constant(0),
                                    Argument(2),
                                    Argument(3),
                                ],
                    );
                }
                ControlFlow::Continue(())
            }) == Some(true)
        })
        .collect();
    let [(adapter, _)] = adapters[..] else {
        return Err(format!("open adapter: {} matches", adapters.len()));
    };
    // Phoenix's deferred dismissal checks the captured channel against the
    // workspace's current side pane before closing it.
    let guards: Vec<_> = image
        .functions_at_column(b"chat/thread_pane.rs", 14)
        .into_iter()
        .flat_map(|(close, _)| callers(close).into_iter().map(move |(start, end)| (close, start, end)))
        .filter_map(|(close, start, end)| {
            let calls = image.branches(start, end, Callees::CALLS);
            let [(_, current), (_, dismiss)] = calls[..] else {
                return None;
            };
            if dismiss != close || !callers(current).iter().any(|&(caller, _)| caller == open) {
                return None;
            }
            // The first call borrows the workspace, returning presence in AL
            // and the channel in RDX. The second call runs only on a match.
            let forwarded = flow::walk(image, start, end, |ins, state| {
                if ins.op == Op::Call(Target::Direct(current)) {
                    return ControlFlow::Break(state.argument(0));
                }
                ControlFlow::Continue(())
            });
            if forwarded != Some(Value::Argument(1)) {
                return None;
            }
            let code = x86_code(image, start, end);
            let guarded = code.iter().any(|i| {
                i.mnemonic() == Mnemonic::Mov
                    && i.memory_base() == Register::RCX
                    && i.memory_displacement64() == 8
                    && i.memory_size().size() == 1
            }) && code
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Cmp && i.op0_register() == Register::RDX)
                && code.iter().any(|i| {
                    matches!(i.mnemonic(), Mnemonic::And | Mnemonic::Test)
                        && [i.op0_register(), i.op1_register()].contains(&Register::AL)
                });
            guarded.then_some((close, start, current))
        })
        .collect();
    let [(close, dismiss, current)] = guards[..] else {
        return Err(format!("guarded dismissal: {} matches", guards.len()));
    };
    let (header_icon, channel_icon) = header_icons(image)?;
    Ok(Pane {
        header_icon,
        channel_icon,
        open: x86_entry(image, adapter, 4)?,
        close: x86_entry(image, close, 2)?,
        dismiss: x86_entry(image, dismiss, 3)?,
        current: x86_entry(image, current, 1)?,
    })
}

#[repr(C)]
struct Dismiss {
    channel: u64,
    navigate: bool,
}

type Close = extern "C-unwind" fn(*mut c_void, *mut c_void);
type Open = extern "C-unwind" fn(*mut c_void, u64, *mut c_void, *mut c_void);
type DismissChannel = extern "C-unwind" fn(*const Dismiss, *mut c_void, *mut c_void);

static PANE: OnceLock<Pane> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicU64 = AtomicU64::new(0);
static WAITING: AtomicU64 = AtomicU64::new(0);
static REQUEST: AtomicU64 = AtomicU64::new(0);
static HEADER_CHECK: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub(crate) fn active() -> u64 {
    ACTIVE.load(Ordering::Acquire)
}

// A voice row in a read-only thread can have no editor. Track its
// actual ChatPaneView from the successful workspace open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mount {
    revision: u64,
    channel: u64,
    workspace: u64,
    view: u64,
}

impl Mount {
    fn owns(self, channel: u64, workspace: u64, view: Option<u64>) -> bool {
        self.channel == channel && self.workspace == workspace && view == Some(self.view)
    }
}

#[derive(Default)]
struct Mounted {
    token: usize,
    current: Option<Mount>,
}

impl Mounted {
    fn observe(&mut self, next: Option<Mount>) {
        if next != self.current {
            self.token = self.token.wrapping_add(1).max(1);
            self.current = next;
        }
    }

    fn get(&self, channel: u64, active: u64, revision: u64) -> Option<(usize, Mount)> {
        let mount = self.current?;
        (channel != 0 && active == channel && mount.channel == channel && mount.revision == revision)
            .then_some((self.token, mount))
    }

    fn view_token(&self, channel: u64, active: u64, revision: u64, workspace: u64, view: u64) -> Option<usize> {
        let (token, mount) = self.get(channel, active, revision)?;
        mount.owns(channel, workspace, Some(view)).then_some(token)
    }

    fn retiring(&self, captured: Option<Mount>, latest: bool, active: u64, workspace: u64) -> Option<Mount> {
        self.current.filter(|mount| {
            (latest || captured == Some(*mount)) && mount.channel == active && mount.workspace == workspace
        })
    }
}

static MOUNTED: Mutex<Mounted> = Mutex::new(Mounted {
    token: 0,
    current: None,
});

fn observe(next: Option<Mount>) {
    MOUNTED.lock().unwrap_or_else(|error| error.into_inner()).observe(next);
}

fn current(channel: u64) -> Option<(usize, Mount)> {
    if channel == 0 || channel != active() {
        return None;
    }
    MOUNTED
        .lock()
        .ok()?
        .get(channel, active(), REQUEST.load(Ordering::Acquire))
}

pub(crate) fn mount_token(channel: u64) -> Option<usize> {
    current(channel).map(|(token, _)| token)
}

pub(crate) fn current_view_token(channel: u64, view: u64) -> Option<usize> {
    MOUNTED.lock().ok()?.view_token(
        channel,
        active(),
        REQUEST.load(Ordering::Acquire),
        open_channel::workspace_accessory_id(),
        view,
    )
}

/// # Safety
/// The caller borrows the live App on the GPUI thread.
pub(crate) unsafe fn still_mounted(app: *mut c_void, channel: u64, token: usize) -> bool {
    let (Some((current, mount)), Some(pane)) = (current(channel), PANE.get()) else {
        return false;
    };
    if token != current || open_channel::workspace_accessory_id() != mount.workspace {
        return false;
    }
    // SAFETY: inspect rejects a released or leased workspace. The
    // display check and side view accessor only borrow this entity.
    let same = unsafe {
        crate::components::gpui::entity::inspect(app, mount.workspace, |workspace| {
            let workspace = workspace.cast::<c_void>();
            displayed(pane, workspace) == Some(channel)
                && crate::plugin_api::composer::sidebar_view(workspace) == Some(mount.view)
        })
    };
    same && mount_token(channel) == Some(token)
}

fn navigation_scope(channel: Option<u64>, caller: RequestScope) -> RequestScope {
    // stop() dismisses the pane after its owner has retired. Only that
    // cleanup can outlive the caller, and never the current account.
    if channel.is_some() {
        caller
    } else {
        RequestScope::account()
    }
}

fn request(channel: Option<u64>, caller: RequestScope) -> bool {
    let scope = navigation_scope(channel, caller.clone());
    let workspace = open_channel::workspace_accessory_id();
    let closing = if channel.is_none() {
        MOUNTED.lock().unwrap_or_else(|error| error.into_inner()).current
    } else {
        None
    };
    let revision = REQUEST.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    open_channel::queue_navigation(move |app| {
        if !open_channel::channel_request_active(&scope, workspace, open_channel::workspace_accessory_id()) {
            return;
        }
        let latest = REQUEST.load(Ordering::Acquire) == revision;
        match channel {
            Some(channel) if latest => apply(app, channel, revision),
            // A reload can queue its restore before Phoenix processes the close.
            // Cleanup may still retire the original view, even for the same channel.
            None if latest || !caller.owner_alive() => retire(app, closing, latest),
            _ => {}
        }
    })
}

fn retire(app: *mut c_void, closing: Option<Mount>, latest: bool) {
    let Some(pane) = PANE.get() else { return };
    let workspace_id = open_channel::workspace_accessory_id();
    let (mount, untracked) = {
        let mounted = MOUNTED.lock().unwrap_or_else(|error| error.into_inner());
        (
            mounted.retiring(closing, latest, active(), workspace_id),
            mounted.current.is_none(),
        )
    };
    if latest {
        WAITING.store(0, Ordering::Release);
    }
    if latest && untracked {
        // The composer view locator can be unavailable even when SidebarChat loads.
        let previous = take_active(None);
        if previous != 0 {
            open_channel::update_workspace(app, |workspace, cx| dismiss(pane, previous, workspace, cx));
        }
        return;
    }
    let mut dismissed = false;
    if let Some(mount) = mount {
        open_channel::update_workspace(app, |workspace, cx| {
            let Some(channel) = displayed(pane, workspace) else {
                return;
            };
            // SAFETY: the workspace lease covers this read of the live pane entity ID.
            let view = unsafe { crate::plugin_api::composer::sidebar_view(workspace) };
            if mount.owns(channel, workspace_id, view) {
                dismissed = true;
                take_active(None);
                dismiss(pane, mount.channel, workspace, cx);
            }
        });
    }
    if latest && !dismissed {
        ACTIVE.store(0, Ordering::Release);
        observe(None);
    }
}

pub(crate) fn clear_account() {
    SELECTED.store(0, Ordering::Relaxed);
    REQUEST.fetch_add(1, Ordering::AcqRel);
    WAITING.store(0, Ordering::Release);
    *HEADER_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let old = ACTIVE.swap(0, Ordering::AcqRel);
    let previous = {
        let mut mounted = MOUNTED.lock().unwrap_or_else(|error| error.into_inner());
        let previous = mounted.current;
        mounted.observe(None);
        previous
    };
    let (Some(mount), Some(pane)) = (previous, PANE.get()) else {
        return;
    };
    // The new account may already have opened the same public thread.
    // A channel ID alone cannot identify the pane we are retiring.
    open_channel::queue_navigation(move |app| {
        let id = open_channel::workspace_accessory_id();
        if active() != 0 || id != mount.workspace {
            return;
        }
        open_channel::update_workspace(app, |workspace, cx| {
            // SAFETY: update_workspace holds the live Workspace lease for this read.
            let view = unsafe { crate::plugin_api::composer::sidebar_view(workspace) };
            if mount.owns(old, id, view) {
                dismiss(pane, old, workspace, cx);
            }
        });
    });
}

// Home and calls can replace the main view without mounting a different text
// channel. Reopen once when Phoenix selects the cached channel or rebuilds its toolbar.
static SELECTED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn selected(channel: u64) {
    SELECTED.store(channel, Ordering::Relaxed);
}

pub(crate) fn header_mounted(channel: u64, previous: u64, rebuilt: bool) {
    let selected = SELECTED.swap(0, Ordering::Relaxed);
    let side = active();
    if side == 0 || channel == side || channel != previous || !extensions::is_snowflake(channel) {
        return;
    }
    if rebuilt || selected == channel {
        let revision = REQUEST.load(Ordering::Acquire);
        notifications::run_on_app(move |app| {
            if REQUEST.load(Ordering::Acquire) == revision
                && active() == side
                && crate::plugin_api::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed) == channel
            {
                apply(app, side, revision);
            }
        });
    }
}

// Phoenix can retain the same side editor while rebuilding the main toolbar.
// Swapping a conversation into the main pane also keeps its channel mounted.
fn detached(previous: u64, main: u64, next: Option<u64>) -> bool {
    previous != 0 && previous != main && next != Some(previous)
}

fn take_active(next: Option<u64>) -> u64 {
    let previous = ACTIVE.swap(0, Ordering::AcqRel);
    forget_detached(previous, next);
    previous
}

fn forget_detached(previous: u64, next: Option<u64>) {
    if next != Some(previous) {
        observe(None);
    }
    let main = crate::plugin_api::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed);
    if detached(previous, main, next) {
        crate::plugin_api::composer::forget_channel(previous);
    }
}

fn displayed(pane: &Pane, workspace: *const c_void) -> Option<u64> {
    // SAFETY: as in the native dismissal guard, the sole argument is the live
    // Workspace borrowed by this update. Only read a channel for Some.
    let [present, channel] = unsafe { Gpui::call_pair(pane.current, workspace) };
    (present as u8 == 1).then_some(channel)
}

// Account changes are already guarded by the bridge. A second open on
// this same account can reuse the channel before the worker sees a close.
pub(crate) fn delivery(event: &str, data: String) -> Option<String> {
    if !header::delivery(event, &data) {
        return None;
    }
    if !event.starts_with("equicord:sidebar-chat-") || !data.starts_with('[') {
        return Some(data);
    }
    let (revision, payload): (u64, serde_json::Value) = serde_json::from_str(&data).ok()?;
    (revision == REQUEST.load(Ordering::Acquire)).then(|| payload.to_string())
}

fn occupancy(channel: u64, occupied: bool, revision: u64) {
    crate::bridge::dispatch_event(
        "equicord:sidebar-chat-occupancy",
        json!([revision, {"channelId":channel.to_string(), "occupied":occupied}]),
    );
}

// A native thread may have the very ID the plugin wants to open. Only a pane
// we already mounted is ours to replace or dismiss.
fn occupied(owned: u64, shown: Option<u64>) -> bool {
    shown.is_some_and(|id| owned == 0 || id != owned)
}

fn wait_for_thread(channel: u64, revision: u64) {
    take_active(None);
    WAITING.store(channel, Ordering::Release);
    occupancy(channel, true, revision);
}

fn new_candidate(last: &mut Option<(u64, u64)>, revision: u64, side: u64, main: u64, channel: u64) -> bool {
    if channel == side {
        *last = None;
        return false;
    }
    if channel == main || *last == Some((revision, channel)) {
        return false;
    }
    *last = Some((revision, channel));
    true
}

fn check_replacement(side: u64, channel: u64) {
    let Some(pane) = PANE.get() else { return };
    let revision = REQUEST.load(Ordering::Acquire);
    let main = crate::plugin_api::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed);
    let mut last = HEADER_CHECK.lock().unwrap_or_else(|e| e.into_inner());
    if !new_candidate(&mut last, revision, side, main, channel) {
        return;
    }
    // The header can draw while the workspace is leased or in another
    // window. Recheck the main workspace after the draw has finished.
    if !notifications::run_on_app(move |app| {
        if REQUEST.load(Ordering::Acquire) != revision || active() != side {
            return;
        }
        open_channel::update_workspace(app, |workspace, _| {
            let main = crate::plugin_api::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed);
            if main != channel && displayed(pane, workspace) == Some(channel) {
                wait_for_thread(side, revision);
            }
        });
    }) {
        *last = None;
    }
}

#[derive(Debug, PartialEq, Eq)]
enum OnClose {
    Resume(u64),
    Forget(u64),
}

fn on_dismissed(owned: u64, waiting: u64, before: Option<u64>, after: Option<u64>) -> Option<OnClose> {
    let before = before?;
    if after.is_some() {
        return None;
    }
    if waiting != 0 {
        return Some(OnClose::Resume(waiting));
    }
    if owned == 0 {
        return None;
    }
    if before == owned {
        Some(OnClose::Forget(owned))
    } else {
        // A native thread may open and close before its first header draw.
        Some(OnClose::Resume(owned))
    }
}

extern "C-unwind" fn on_close(workspace: *mut c_void, cx: *mut c_void) {
    let revision = REQUEST.load(Ordering::Acquire);
    let owned = active();
    let waiting = WAITING.load(Ordering::Acquire);
    let tracked = PANE.get().filter(|_| {
        // SAFETY: as in open_channel's show hook, Context<Workspace> contains
        // the borrowed App followed by the workspace WeakEntity.
        (owned != 0 || waiting != 0)
            && unsafe { cx.cast::<u64>().add(1).read() } == open_channel::workspace_accessory_id()
    });
    let before = tracked.and_then(|pane| displayed(pane, workspace));
    // SAFETY: the hook publishes Phoenix's original two-argument close before entry.
    let original: Close = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    original(workspace, cx);
    let _ = std::panic::catch_unwind(|| {
        if revision != REQUEST.load(Ordering::Acquire) || before.is_none() {
            return;
        }
        let after = tracked.and_then(|pane| displayed(pane, workspace));
        let Some(action) = on_dismissed(owned, waiting, before, after) else {
            return;
        };
        take_active(None);
        WAITING.store(0, Ordering::Release);
        match action {
            OnClose::Resume(channel) => occupancy(channel, false, revision),
            OnClose::Forget(channel) => {
                crate::bridge::dispatch_event(
                    "equicord:sidebar-chat-closed",
                    json!([revision, {"channelId":channel.to_string()}]),
                );
            }
        }
    });
}

fn dismiss(pane: &Pane, channel: u64, workspace: *mut c_void, cx: *mut c_void) {
    // SAFETY: Phoenix checks the captured channel against this workspace's current pane.
    let dismiss: DismissChannel = unsafe { std::mem::transmute(pane.dismiss) };
    dismiss(
        &Dismiss {
            channel,
            navigate: false,
        },
        workspace,
        cx,
    );
}

// The user hasn't dismissed anything when the window is still mounting.
fn unavailable(channel: u64, revision: u64) {
    crate::bridge::dispatch_event(
        "equicord:sidebar-chat-unavailable",
        json!([revision, {"channelId":channel.to_string()}]),
    );
}

fn apply(app: *mut c_void, id: u64, revision: u64) {
    let Some(pane) = PANE.get() else { return };
    WAITING.store(0, Ordering::Release);
    let window = Gpui::main_window() as *mut c_void;
    if window.is_null() {
        unavailable(id, revision);
        return;
    }
    let mut applied = false;
    open_channel::update_workspace(app, |workspace, cx| {
        applied = true;
        if occupied(active(), displayed(pane, workspace)) {
            wait_for_thread(id, revision);
            return;
        }
        let previous = take_active(Some(id));
        // SAFETY: locate verifies the adapter forwards Workspace, channel,
        // Window and Context in this order. All three borrows are UI-thread local.
        let open: Open = unsafe { std::mem::transmute(pane.open) };
        open(workspace, id, window, cx);
        if displayed(pane, workspace) == Some(id) {
            // SAFETY: the native getter confirmed this workspace is showing
            // the requested chat. The second Context word is its entity ID.
            let mount = unsafe {
                let workspace_id = cx.cast::<u64>().add(1).read_unaligned();
                crate::plugin_api::composer::sidebar_view(workspace).map(|view| Mount {
                    revision,
                    channel: id,
                    workspace: workspace_id,
                    view,
                })
            };
            observe(mount);
            ACTIVE.store(id, Ordering::Release);
            return;
        }
        // take_active preserves a cached editor when reopening the same
        // channel. A failed remount leaves no side editor for queued jobs.
        if previous == id {
            forget_detached(previous, None);
        }
        if previous != 0 {
            dismiss(pane, previous, workspace, cx);
        }
        unavailable(id, revision);
    });
    if !applied {
        unavailable(id, revision);
    }
}

pub fn install(image: &Image) -> String {
    if open_channel::update_entity().is_none() {
        return "SidebarChat: workspace unavailable".into();
    }
    let pane = match locate(image) {
        Ok(pane) => pane,
        Err(err) => return format!("SidebarChat: {err}"),
    };
    if PANE.set(pane).is_err() {
        return "SidebarChat: already installed".into();
    }
    // SAFETY: on_close forwards both verified arguments unchanged.
    if let Err(err) = unsafe { Hook::install(pane.close, on_close as *const () as usize, &ORIGINAL) } {
        return format!("SidebarChat: {err}");
    }
    // SAFETY: header_icon forwards the five arguments of the checked side header helper.
    if let Err(err) = unsafe { Hook::install(pane.header_icon, header_icon as *const () as usize, &HEADER_ICON) } {
        return format!("SidebarChat icon: {err}");
    }
    natives::register_scoped("setSidebarChat", |args, caller| {
        let channel = match args.get(0) {
            Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(id)) => Some(
                id.parse()
                    .ok()
                    .filter(|&id| extensions::is_snowflake(id))
                    .ok_or("invalid sidebar channel")?,
            ),
            _ => return Err("expected a channel ID or null".into()),
        };
        Ok(json!(request(channel, caller)))
    });
    if let Err(error) = header::install(image) {
        crate::log(&format!("SidebarChat header actions: {error}"));
    }
    "SidebarChat: native chat pane ready".into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sidebar_chat_drops_queued_opens_but_keeps_stop_cleanup() {
        let plugin = std::sync::Arc::new(());
        let caller = super::RequestScope::plugin(&plugin);
        let opening = super::navigation_scope(Some(123456789012345678), caller.clone());
        let closing = super::navigation_scope(None, caller);
        assert!(opening.active());
        drop(plugin);
        assert!(!opening.active());
        assert!(closing.active());
    }

    #[test]
    fn account_cleanup_leaves_replacement_workspaces_and_same_channel_threads_alone() {
        let mount = super::Mount {
            revision: 2,
            channel: 3,
            workspace: 4,
            view: 5,
        };
        assert!(mount.owns(3, 4, Some(5)));
        assert!(!mount.owns(0, 4, Some(5)));
        assert!(!mount.owns(3, 6, Some(5)));
        assert!(!mount.owns(3, 4, Some(7)));
        assert!(!mount.owns(3, 4, None));
    }

    #[test]
    fn sidebar_chat_close_only_retires_the_owned_view() {
        use super::{Mount, Mounted};

        let old = Mount {
            revision: 2,
            channel: 3,
            workspace: 4,
            view: 5,
        };
        let new = Mount {
            revision: 4,
            view: 6,
            ..old
        };
        let mut mounted = Mounted::default();
        mounted.observe(Some(old));
        assert_eq!(mounted.retiring(Some(old), false, 3, 4), Some(old));
        mounted.observe(Some(new));
        assert_eq!(mounted.retiring(Some(old), false, 3, 4), None);
        assert_eq!(mounted.retiring(Some(old), true, 3, 7), None);
        let retiring = mounted.retiring(Some(old), true, 3, 4).unwrap();
        assert_eq!(retiring, new);
        assert!(retiring.owns(3, 4, Some(6)));
        assert!(!retiring.owns(3, 4, Some(7)));
    }

    #[test]
    fn sidebar_chat_state_rejects_the_previous_view_after_the_same_channel_reopens() {
        use super::{Mount, Mounted};

        let old = Mount {
            revision: 2,
            channel: 3,
            workspace: 4,
            view: 5,
        };
        let mut mounted = Mounted::default();
        mounted.observe(Some(old));
        let token = mounted.view_token(3, 3, 2, 4, 5).unwrap();
        assert_eq!(mounted.view_token(3, 3, 3, 4, 5), None);
        mounted.observe(Some(Mount {
            revision: 3,
            view: 6,
            ..old
        }));
        assert_eq!(mounted.view_token(3, 3, 3, 4, 5), None);
        assert_eq!(mounted.view_token(3, 3, 3, 7, 6), None);
        assert_ne!(mounted.view_token(3, 3, 3, 4, 6).unwrap(), token);
    }

    #[test]
    fn sidebar_chat_read_only_view_survives_header_redraw_but_not_remount_or_a_second_request() {
        use super::{Mount, Mounted};

        let mut mounted = Mounted::default();
        let view = Mount {
            revision: 5,
            channel: 2,
            workspace: 9,
            view: 11,
        };
        mounted.observe(Some(view));
        let (token, _) = mounted.get(2, 2, 5).unwrap();
        assert_ne!(token, 0);
        mounted.observe(Some(view));
        assert_eq!(mounted.get(2, 2, 5), Some((token, view)));
        assert_eq!(mounted.get(1, 2, 5), None);
        assert_eq!(mounted.get(2, 0, 5), None);
        assert_eq!(mounted.get(2, 2, 6), None);
        for replacement in [
            Mount { view: 12, ..view },
            Mount { workspace: 10, ..view },
            Mount { revision: 6, ..view },
        ] {
            mounted.observe(Some(replacement));
            assert_ne!(mounted.get(2, 2, replacement.revision).unwrap().0, token);
        }
        mounted.observe(None);
        assert_eq!(mounted.get(2, 2, 5), None);
        mounted.observe(Some(view));
        assert_ne!(mounted.get(2, 2, 5).unwrap().0, token);
    }

    #[test]
    fn sidebar_chat_reopening_the_same_channel_retires_queued_pane_events() {
        use super::{Ordering, REQUEST, delivery, json};

        let _home = crate::api::settings_model::tests::Home::new("sidebar-delivery");
        let revision = REQUEST.load(Ordering::Acquire);
        let channel = "300000000000000002";
        for (event, payload) in [
            (
                "equicord:sidebar-chat-occupancy",
                json!({"channelId":channel,"occupied":false}),
            ),
            ("equicord:sidebar-chat-closed", json!({"channelId":channel})),
            ("equicord:sidebar-chat-unavailable", json!({"channelId":channel})),
        ] {
            let queued = |id| json!([id, payload]).to_string();
            assert_eq!(delivery(event, queued(revision)), Some(payload.to_string()));
            assert_eq!(delivery(event, queued(revision.wrapping_sub(1))), None);
            assert_eq!(delivery(event, "[invalid".into()), None);
        }
    }

    #[test]
    fn sidebar_chat_checks_each_replacement_header_once_per_request() {
        use super::new_candidate;

        let mut last = None;
        assert!(!new_candidate(&mut last, 5, 2, 1, 1));
        assert!(new_candidate(&mut last, 5, 2, 1, 3));
        assert!(!new_candidate(&mut last, 5, 2, 1, 1));
        assert!(!new_candidate(&mut last, 5, 2, 1, 3));
        assert!(new_candidate(&mut last, 6, 2, 1, 3));
        assert!(!new_candidate(&mut last, 6, 2, 1, 2));
        assert!(new_candidate(&mut last, 6, 2, 1, 3));
    }

    #[test]
    fn sidebar_chat_waits_for_native_threads_and_only_forgets_its_own_close() {
        use super::{OnClose, occupied, on_dismissed};

        assert!(!occupied(0, None));
        assert!(!occupied(2, Some(2)));
        assert!(occupied(0, Some(2)));
        assert!(occupied(2, Some(3)));
        assert_eq!(on_dismissed(2, 0, Some(2), None), Some(OnClose::Forget(2)));
        assert_eq!(on_dismissed(0, 2, Some(2), None), Some(OnClose::Resume(2)));
        assert_eq!(on_dismissed(0, 2, Some(3), None), Some(OnClose::Resume(2)));
        assert_eq!(on_dismissed(2, 0, Some(3), None), Some(OnClose::Resume(2)));
        assert_eq!(on_dismissed(0, 0, Some(3), None), None);
        assert_eq!(on_dismissed(0, 2, None, None), None);
        assert_eq!(on_dismissed(0, 2, Some(3), Some(4)), None);
        assert_eq!(on_dismissed(2, 0, Some(2), Some(2)), None);
    }

    #[test]
    fn sidebar_chat_only_forgets_a_composer_when_its_conversation_leaves_both_panes() {
        assert!(!super::detached(0, 1, Some(2)));
        assert!(!super::detached(2, 1, Some(2)));
        assert!(!super::detached(2, 2, Some(1)));
        assert!(!super::detached(2, 2, None));
        assert!(super::detached(2, 1, Some(3)));
        assert!(super::detached(2, 1, None));
    }

    #[test]
    fn sidebar_chat_locates_native_pane() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let pane = super::locate(&image).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "sidebar_chat");
        pins.address("open", pane.open);
        pins.address("close", pane.close);
        pins.address("dismiss", pane.dismiss);
        pins.address("current", pane.current);
        pins.address("header_icon", pane.header_icon);
        pins.address("channel_icon", pane.channel_icon);
    }
}
