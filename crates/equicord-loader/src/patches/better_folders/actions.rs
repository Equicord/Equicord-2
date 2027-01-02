//! Native folder actions borrow the live RailModel and its Context. After
//! changing a preference Phoenix reloads that model's expanded set and notifies it.

use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use iced_x86::Mnemonic;
use serde_json::Value;

use super::{FolderAction, expanded, selection};
use crate::api::state;
use crate::components::gpui::{self, Gpui};
use crate::patches::locate::x86_code;
use crate::patches::open_channel;
use crate::patches::window_action::Ticket;
use crate::plugin_api::{notifications, server_list};
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Value as Source};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

const MODEL: &str = "discord_desktop_guild_rail::rail::view::RailModel";

pub(crate) struct Actions {
    context: usize,
    client: usize,
    reload: usize,
    pub(crate) release: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Rail {
    generation: u64,
    handle: [u64; 4],
    // Compared only with the typed Any destructor, never dereferenced.
    address: usize,
}

struct Mounted {
    rail: Rail,
    retry: bool,
}

static ACTIONS: OnceLock<Actions> = OnceLock::new();
static RAIL: Mutex<Option<Mounted>> = Mutex::new(None);
static RELEASE: AtomicUsize = AtomicUsize::new(0);

// The erased render adapter checks RailModel's TypeId and passes the same
// data pointer to render. Match that TypeId to the Any allocation made by
// the named entity constructor, not to a temporary rail or one of its rows.
fn release_target(image: &Image, render: usize) -> Option<usize> {
    let site = image.only_caller(render)?;
    let (start, end) = image.function_bounds(site)?;
    let mut borrowed = false;
    flow::walk::<()>(image, start, end, |ins, state| {
        if ins.at == site {
            borrowed = state.argument(1) == Source::Argument(1);
        }
        ControlFlow::Continue(())
    });
    if !borrowed {
        return None;
    }
    let code = x86_code(image, start, site);
    let mut ids = code
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Pcmpeqb && ins.is_ip_rel_memory_operand())
        .map(|ins| ins.ip_rel_memory_address() as usize);
    let id = ids.next()?;
    if ids.next().is_some() {
        return None;
    }
    let value = image.read(id, 16)?;
    let mut targets = std::collections::BTreeSet::new();
    for name in image.find(MODEL.as_bytes()) {
        let Some(label) = name.checked_sub(16).filter(|&at| image.read(at, 16) == Some(value)) else {
            continue;
        };
        for site in image.lea_refs(name) {
            let (start, end) = image.function_bounds(site)?;
            if !x86_code(image, start, end).iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Movups
                    && ins.is_ip_rel_memory_operand()
                    && ins.ip_rel_memory_address() as usize == label
            }) {
                continue;
            }
            for caller in image.call_refs(start) {
                let constructor = image.function_start(caller)?;
                for method in image.callees(constructor, Callees::CALLS) {
                    if let Some(layout) = gpui::entity::allocation(image, method, id) {
                        targets.insert(layout);
                    }
                }
            }
        }
    }
    let [(release, _)] = targets.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    arguments::forwards(image, release, 1).ok()?;
    Some(release)
}

// The collapse handler gets the client through the rail's Context, then
// reloads the model with that very same Context. Require both accesses.
pub(crate) fn locate(image: &Image, render: usize, collapse: usize) -> Result<Actions, String> {
    let site = image.only_caller(collapse).ok_or("no unique folder collapse action")?;
    let (start, end) = image.function_bounds(site).ok_or("folder action bounds missing")?;
    let mut calls = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op {
            calls.push((target, state.argument(0), state.argument(1)));
        }
        ControlFlow::Continue(())
    });
    let at = calls
        .iter()
        .position(|call| call.0 == collapse)
        .ok_or("no direct collapse")?;
    let [
        (context, Source::Stack(cx), _),
        (client, Source::Returned(Some(get)), _),
        (_, Source::Returned(Some(borrow)), _),
        (reload, Source::Argument(1), Source::Stack(same)),
    ] = calls[at.saturating_sub(2)..(at + 2).min(calls.len())]
    else {
        return Err("unknown folder action arguments".into());
    };
    if cx != same
        || context != get
        || client != borrow
        || !image.callees(render, Callees::CALLS).contains(&context)
        || !image.callees(reload, Callees::CALLS).starts_with(&[context, client])
    {
        return Err("folder actions do not share the rail client".into());
    }
    let (start, end) = image.function_bounds(context).ok_or("rail context not found")?;
    if !flow::references(image, start, end)
        .iter()
        .any(|&(_, at)| image.read(at, MODEL.len()) == Some(MODEL.as_bytes()))
    {
        return Err("unverified rail model type".into());
    }
    arguments::forwards(image, context, 1)
        .and_then(|_| arguments::forwards_leaf(image, client, 1))
        .and_then(|_| arguments::forwards(image, reload, 2))
        .map_err(|why| why.describe("folder action"))?;
    Ok(Actions {
        context,
        client,
        reload,
        release: release_target(image, render).ok_or("unverified rail model release")?,
    })
}

pub(crate) fn prepare(image: &Image, render: usize) -> Result<Actions, String> {
    if !super::SHARED_CLIENT.load(Ordering::Acquire) || open_channel::update_entity().is_none() {
        return Err("folder actions unavailable".into());
    }
    locate(image, render, super::COLLAPSE_ALL_FOLDERS_FN.load(Ordering::Acquire))
}

pub(crate) fn register(image: &Image, actions: Actions) {
    let Actions {
        reload,
        client,
        release,
        ..
    } = actions;
    // SAFETY: the typed Any vtable and the adapter's entity argument agree.
    if let Err(error) = unsafe { Hook::install(release, retire as *const () as usize, &RELEASE) } {
        crate::log(&format!("BetterFolders: {error}"));
        return;
    }
    if ACTIONS.set(actions).is_err() {
        return;
    }
    if let Err(error) = expanded::install(image, reload, client) {
        crate::log(&format!("BetterFolders: {error}"));
    }
    natives::register("setFolderExpanded", |args| {
        Ok(Value::Bool(expand(args).is_some_and(|change| {
            owned(&args[2], |ticket| Update::Set(ticket, change))
        })))
    });
    natives::register("collapseAllFolders", |args| {
        Ok(Value::Bool(owned(&args[0], |ticket| {
            Update::Set(ticket, FolderAction::CollapseAll)
        })))
    });
    natives::register("getExpandedFolders", |_| Ok(expanded::get()));
    natives::register("getGuildFolders", |_| Ok(server_list::guild_folders()));
    natives::register("toggleFolder", |args| {
        Ok(Value::Bool(folder_id(args).is_some_and(|id| {
            owned(&args[1], |ticket| Update::Toggle(ticket, id))
        })))
    });
}

pub(crate) fn clear_account() {
    selection::clear();
    *RAIL.lock().unwrap_or_else(|err| err.into_inner()) = None;
    server_list::clear_folders();
    expanded::clear_account();
}

extern "C-unwind" fn retire(model: *mut c_void) {
    let _ = std::panic::catch_unwind(|| release_rail(model.addr()));
    // SAFETY: Hook::install retained the original one-argument Any destructor.
    let original: extern "C-unwind" fn(*mut c_void) = unsafe { std::mem::transmute(RELEASE.load(Ordering::Acquire)) };
    original(model);
}

fn release_rail(address: usize) {
    let mut current = RAIL.lock().unwrap_or_else(|err| err.into_inner());
    if current.as_ref().is_none_or(|active| active.rail.address != address) {
        return;
    }
    *current = None;
    drop(current);
    server_list::clear_folders();
    expanded::clear_account();
}

pub(crate) unsafe fn remember(address: usize, cx: *const [u64; 5], generation: u64) {
    if ACTIONS.get().is_none() || !gpui::is_ready() || !gpui::entity::ready() || cx.is_null() || address == 0 {
        return;
    }
    // SAFETY: the verified renderer borrows Context<RailModel> for this call.
    // Copy the WeakEntity only. Both the app and the client are borrowed afresh.
    let [_, handle @ ..] = unsafe { cx.read() };
    remember_rail(
        Rail {
            generation,
            handle,
            address,
        },
        || !expanded::needs_refresh() || queue(Update::Reload),
    );
    selection::metadata_updated();
}

fn remember_rail(rail: Rail, hydrate: impl FnOnce() -> bool) {
    let replaced = {
        let mut current = RAIL.lock().unwrap_or_else(|err| err.into_inner());
        if rail.generation != state::account_generation() || rail.handle[0] == 0 {
            return;
        }
        let replaced = current.as_ref().is_none_or(|active| active.rail != rail);
        if !replaced && current.as_ref().is_some_and(|active| !active.retry) {
            return;
        }
        *current = Some(Mounted { rail, retry: false });
        replaced
    };
    if replaced {
        selection::rail_replaced(rail.generation);
    }
    if !hydrate() {
        retry(rail);
    }
}

fn mounted() -> Option<Rail> {
    RAIL.lock()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .map(|active| active.rail)
}

// Keep the model identity even when the queue is full or GPUI already
// leased it. Its destructor must still retire the published folder list.
fn retry(rail: Rail) {
    if let Some(active) = RAIL.lock().unwrap_or_else(|err| err.into_inner()).as_mut()
        && active.rail == rail
    {
        active.retry = true;
    }
}

fn folder_id(args: &Value) -> Option<u64> {
    // GuildFolder.id is a signed int64 wrapper. Keep negative IDs lossless.
    let text = args[0].as_str()?;
    let id = text.parse::<i64>().ok()?;
    (id != 0 && text == id.to_string()).then_some(id as u64)
}

fn expand(args: &Value) -> Option<FolderAction> {
    Some(FolderAction::Expand(folder_id(args)?, args[1].as_bool()?))
}

enum Update {
    Set(Arc<Ticket>, FolderAction),
    Selection(selection::Ticket),
    Toggle(Arc<Ticket>, u64),
    Reload,
}

impl Update {
    fn claim(&self) -> bool {
        match self {
            Self::Set(ticket, _) | Self::Toggle(ticket, _) => ticket.claim(Instant::now()),
            Self::Selection(_) | Self::Reload => true,
        }
    }
}

fn owned(owner: &Value, action: impl FnOnce(Arc<Ticket>) -> Update) -> bool {
    owner
        .as_str()
        .and_then(Ticket::for_owner)
        .is_some_and(|ticket| queue(action(ticket)))
}

pub(super) fn refresh() {
    expanded::home_collapsed();
    if !queue(Update::Reload)
        && let Some(rail) = mounted()
    {
        retry(rail);
    }
}

pub(super) fn queue_selection(ticket: selection::Ticket) {
    queue(Update::Selection(ticket));
}

fn current(rail: Rail, action: &Update) -> bool {
    if rail.generation != state::account_generation() || rail.handle[0] == 0 {
        return false;
    }
    match *action {
        Update::Set(_, FolderAction::Expand(id, _)) => server_list::has_folder(id),
        Update::Toggle(_, id) => server_list::has_folder(id) && expanded::contains(id).is_some(),
        Update::Selection(_) | Update::Reload | Update::Set(_, FolderAction::CollapseAll) => true,
    }
}

fn queue(action: Update) -> bool {
    let (Some(rail), Some(actions)) = (mounted(), ACTIONS.get()) else {
        return false;
    };
    if !current(rail, &action) {
        return false;
    }
    let queued = notifications::run_on_app(move |app| {
        if mounted() != Some(rail) || !current(rail, &action) {
            return;
        }
        // SAFETY: run_on_app supplies the live App before any entity lease.
        if !unsafe { gpui::entity::inspect(app, rail.handle[0], |model| model.addr() == rail.address) } {
            retry(rail);
            return;
        }
        open_channel::update(app, rail.handle, MODEL, |model, cx| {
            if !action.claim() {
                return;
            }
            type Access = extern "C-unwind" fn(*mut c_void) -> *mut c_void;
            type Reload = extern "C-unwind" fn(*mut c_void, *mut c_void);
            // SAFETY: locate verified these calls on the leased rail and its Context.
            let context: Access = unsafe { std::mem::transmute(actions.context) };
            let client: Access = unsafe { std::mem::transmute(actions.client) };
            let reload: Reload = unsafe { std::mem::transmute(actions.reload) };
            let change = match action {
                Update::Set(_, change) => Some(change),
                Update::Selection(ref ticket) => {
                    let Some(change) = ticket.take() else { return };
                    Some(change)
                }
                Update::Toggle(_, id) => {
                    // Resolve at execution so two rapid toggles cancel each other.
                    let Some(open) = expanded::contains(id) else { return };
                    Some(FolderAction::Expand(id, !open))
                }
                Update::Reload => None,
            };
            match change {
                Some(FolderAction::CollapseAll) => super::collapse_all(client(context(cx))),
                Some(FolderAction::Expand(id, open)) => {
                    super::set_guild_folder_expanded_detour(client(context(cx)), id, u8::from(open));
                }
                None => {}
            }
            reload(model, cx);
            Gpui::notify_view(app, rail.handle[0]);
        });
    });
    if queued {
        notifications::wake();
    }
    queued
}

#[cfg(test)]
#[test]
fn folder_actions_retry_initial_hydration_and_keep_replacement_rails() {
    let _home = crate::api::settings_model::tests::Home::new("folder-actions-hydration");
    clear_account();
    let first = Rail {
        generation: state::account_generation(),
        handle: [1, 2, 3, 4],
        address: 11,
    };
    let next = Rail {
        handle: [5, 6, 7, 8],
        address: 12,
        ..first
    };
    let mut attempts = 0;
    for accepted in [false, true, true] {
        remember_rail(first, || {
            attempts += 1;
            accepted
        });
    }
    assert_eq!(attempts, 2);
    remember_rail(next, || true);
    retry(first);
    release_rail(first.address);
    remember_rail(next, || panic!("duplicate hydration"));
    assert_eq!(mounted().map(|rail| rail.handle), Some(next.handle));
    release_rail(next.address);
    assert!(mounted().is_none());
    remember_rail(first, || false);
    release_rail(first.address);
    assert!(mounted().is_none());
    remember_rail(next, || true);
    state::reset();
    remember_rail(next, || panic!("stale account"));
    assert!(mounted().is_none());
}

#[cfg(test)]
#[test]
fn folder_actions_reject_unloaded_owners_and_previous_accounts() {
    use crate::patches::window_action;
    use crate::plugins::{self, Plugin};

    let _home = crate::api::settings_model::tests::Home::new("folder-actions-owners");
    static OWNER: Plugin = Plugin {
        name: "FolderActionOwner",
        required: true,
        ..Plugin::DEFAULT
    };
    plugins::register(&OWNER);
    let ticket = || Ticket::for_owner(OWNER.name).unwrap();
    let old = Update::Set(ticket(), FolderAction::CollapseAll);
    window_action::release_owner(OWNER.name);
    let fresh = Update::Toggle(ticket(), 5);
    assert!(!old.claim());
    assert!(fresh.claim());
    assert!(!fresh.claim());
    let switched = Update::Set(ticket(), FolderAction::Expand(5, true));
    state::reset();
    assert!(!switched.claim());
    plugins::unregister(OWNER.name);
    assert!(Ticket::for_owner(OWNER.name).is_none());
}

#[cfg(test)]
#[test]
fn folder_actions_require_signed_decimal_ids_and_explicit_state() {
    use serde_json::json;

    assert_eq!(
        expand(&json!(["-4", true])),
        Some(FolderAction::Expand((-4i64) as u64, true))
    );
    assert_eq!(
        expand(&json!(["9223372036854775807", false])),
        Some(FolderAction::Expand(i64::MAX as u64, false))
    );
    for id in ["0", "+4", "04", "-0", "9223372036854775808"] {
        assert!(expand(&json!([id, true])).is_none());
    }
    assert!(expand(&json!([4, true])).is_none());
    assert!(expand(&json!(["4", 1])).is_none());
}
