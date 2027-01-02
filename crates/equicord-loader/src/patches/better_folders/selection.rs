//! Apply BetterFolders selection options only after both the channel cache
//! and the rail have reached the requested guild. A nested view or a reload
//! can replace the borrowed rail before a queued update gets its lease.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::{FolderAction, actions, expanded, settings_model};
use crate::api::state;
use crate::plugin_api::{
    extensions,
    server_list::{self, GuildLocation},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    generation: u64,
    revision: u64,
    channel: u64,
    guild: u64,
}

#[derive(Default)]
struct Selection {
    pending: Option<Target>,
    previous: u64,
    revision: u64,
    queued: bool,
}

impl Selection {
    fn begin(&mut self, generation: u64, channel: u64) {
        // The selection hook can run before the header confirms the same
        // channel. Keep any resolved guild and the rail's reservation.
        if self
            .pending
            .is_some_and(|target| target.generation == generation && target.channel == channel)
        {
            return;
        }
        self.pending = Some(Target {
            generation,
            revision: self.revision,
            channel,
            guild: 0,
        });
    }

    fn hydrated(&mut self, target: Target, guild: u64) {
        if self.pending != Some(target) || target.guild != 0 {
            return;
        }
        if guild == 0 || self.previous == guild {
            self.previous = guild;
            self.pending = None;
            return;
        }
        self.pending = Some(Target { guild, ..target });
    }

    fn finish(&mut self, target: Target) {
        if self.pending == Some(target) {
            self.previous = target.guild;
            self.pending = None;
        }
    }
}

static CURRENT: Mutex<Selection> = Mutex::new(Selection {
    pending: None,
    previous: 0,
    revision: 0,
    queued: false,
});
static AFTER_HOME: AtomicBool = AtomicBool::new(false);

fn current() -> MutexGuard<'static, Selection> {
    CURRENT.lock().unwrap_or_else(|err| err.into_inner())
}

pub(super) fn clear() {
    AFTER_HOME.store(false, Ordering::Release);
    *current() = Selection::default();
}

pub(crate) fn cancel() {
    AFTER_HOME.store(false, Ordering::Release);
    let mut selected = current();
    *selected = Selection {
        revision: selected.revision.wrapping_add(1),
        ..Selection::default()
    };
}

// Revoke the reservation before a deleted selection can act on a retained
// rail. An outage can resume only after the same channel and guild return.
pub(crate) fn retire(generation: u64, guild: Option<u64>, channels: &[String], unavailable: bool) {
    let mut selected = current();
    if generation != state::account_generation() {
        return;
    }
    if !unavailable && guild == Some(selected.previous) {
        selected.previous = 0;
    }
    let Some(target) = selected.pending else { return };
    if target.generation != generation
        || guild != Some(target.guild) && !channels.iter().any(|id| id.parse() == Ok(target.channel))
    {
        return;
    }
    selected.queued = false;
    selected.revision = selected.revision.wrapping_add(1);
    selected.pending = unavailable.then_some(Target {
        revision: selected.revision,
        ..target
    });
}

pub(super) fn home() {
    cancel();
    // A route with no channel can skip the toolbar entirely. Returning
    // from Home may therefore mount the same ID the last header reported.
    AFTER_HOME.store(true, Ordering::Release);
}

pub(crate) fn main_header(previous: u64, channel: u64) {
    if previous == channel && !AFTER_HOME.load(Ordering::Acquire) {
        return;
    }
    AFTER_HOME.store(false, Ordering::Release);
    // The workspace passes its RouteModel selection to this toolbar.
    // The side pane has a separate header. Promoting its ID is a real move.
    if super::SHARED_CLIENT.load(Ordering::Acquire) {
        select(channel);
    }
}

pub(super) fn select(channel: u64) {
    if !extensions::is_snowflake(channel)
        || !settings_model::get_or("plugins.BetterFolders.enabled", false)
        || !(settings_model::get_or("plugins.BetterFolders.closeAllFolders", false)
            || settings_model::get_or("plugins.BetterFolders.closeServerFolder", false)
            || settings_model::get_or("plugins.BetterFolders.forceOpen", false))
    {
        cancel();
        return;
    }
    current().begin(state::account_generation(), channel);
    metadata_updated();
}

fn resolved_target() -> Option<Target> {
    let target = current().pending?;
    if target.generation != state::account_generation() {
        return None;
    }
    // The numeric ownership index distinguishes DMs from missing metadata
    // and rejects delayed cache reads after channel and guild removal.
    let guild = state::try_channel_owner(target.channel)?;
    if target.guild != 0 {
        return (guild == Some(target.guild)).then_some(target);
    }
    let mut selected = current();
    if selected.pending != Some(target) {
        return None;
    }
    selected.hydrated(target, guild.unwrap_or_default());
    selected.pending
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Waiting,
    Keep,
    Apply(FolderAction),
}

fn decide(
    location: Option<GuildLocation>,
    open: Option<bool>,
    close_all: bool,
    close_server: bool,
    force_open: bool,
) -> Decision {
    match (location, open) {
        (None, _) | (Some(GuildLocation::Folder(_)), None) => Decision::Waiting,
        (Some(GuildLocation::Ungrouped), _) if close_all => Decision::Apply(FolderAction::CollapseAll),
        (Some(GuildLocation::Folder(id)), Some(false)) if force_open => Decision::Apply(FolderAction::Expand(id, true)),
        (Some(GuildLocation::Folder(id)), Some(true)) if close_server => {
            Decision::Apply(FolderAction::Expand(id, false))
        }
        _ => Decision::Keep,
    }
}

fn decision(target: Target) -> Decision {
    if target.generation != state::account_generation()
        || !settings_model::get_or("plugins.BetterFolders.enabled", false)
    {
        return Decision::Keep;
    }
    let location = server_list::guild_location(target.guild);
    let open = match location {
        Some(GuildLocation::Folder(id)) => expanded::contains(id),
        _ => None,
    };
    decide(
        location,
        open,
        settings_model::get_or("plugins.BetterFolders.closeAllFolders", false),
        settings_model::get_or("plugins.BetterFolders.closeServerFolder", false),
        settings_model::get_or("plugins.BetterFolders.forceOpen", false),
    )
}

// A pending task belongs to the old rail. Its late drop must not release
// the new rail's reservation or leave the selection waiting for another draw.
pub(super) fn rail_replaced(generation: u64) {
    let mut selected = current();
    if !selected.queued || generation != state::account_generation() {
        return;
    }
    selected.queued = false;
    selected.revision = selected.revision.wrapping_add(1);
    let revision = selected.revision;
    if let Some(target) = selected.pending.as_mut() {
        target.revision = revision;
    }
}

pub(crate) fn metadata_updated() {
    let Some(target) = resolved_target() else { return };
    match decision(target) {
        Decision::Waiting => (),
        Decision::Keep => current().finish(target),
        Decision::Apply(_) => {
            let mut state = current();
            if state.pending != Some(target) || state.queued {
                return;
            }
            state.queued = true;
            drop(state);
            actions::queue_selection(Ticket {
                generation: target.generation,
                revision: target.revision,
            });
        }
    }
}

// The task owns the reservation. Failing to enqueue, losing the rail or an
// expired WeakEntity releases it without consuming the selection.
pub(super) struct Ticket {
    generation: u64,
    revision: u64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut selected = current();
        if self.generation == state::account_generation() && selected.revision == self.revision {
            selected.queued = false;
        }
    }
}

impl Ticket {
    pub(super) fn take(&self) -> Option<FolderAction> {
        let target = current().pending.filter(|target| {
            target.generation == self.generation && target.revision == self.revision && target.guild != 0
        })?;
        if state::try_channel_owner(target.channel)? != Some(target.guild) {
            return None;
        }
        let action = match decision(target) {
            Decision::Waiting => return None,
            Decision::Keep => None,
            Decision::Apply(action) => Some(action),
        };
        let mut state = current();
        if state.pending != Some(target) {
            return None;
        }
        state.finish(target);
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_selection_follows_cached_main_threads_without_replaying_side_or_stale_actions() {
        use super::super::SHARED_CLIENT;

        let _home = settings_model::tests::Home::new("folder-selection-cached");
        state::reset();
        let enabled = "plugins.BetterFolders.enabled";
        let force_open = "plugins.BetterFolders.forceOpen";
        settings_model::set(enabled, true);
        settings_model::set(force_open, true);
        let thread = 123456789012345670;
        let delayed = thread + 2;
        state::ingest(
            "READY",
            &serde_json::json!({
                "user":{"id":"1"},
                "guilds":[{"id":"90","threads":[{"id":thread.to_string(),"type":11,"parent_id":"10"}]}]
            })
            .to_string(),
        );
        let previous = SHARED_CLIENT.swap(true, Ordering::AcqRel);
        select(delayed);
        let old = current().pending.unwrap();
        assert_eq!(old.guild, 0);
        // A side pane redraw leaves the workspace route unchanged.
        main_header(delayed, delayed);
        assert_eq!(current().pending, Some(old));
        main_header(delayed, thread);
        let target = current().pending.unwrap();
        assert_eq!((target.channel, target.guild), (thread, 90));
        current().hydrated(old, 99);
        current().queued = true;
        let ticket = Ticket {
            generation: target.generation,
            revision: target.revision,
        };
        // A duplicate selection must neither lose the loaded guild nor
        // invalidate the pending ticket while waiting for the first rail.
        current().begin(target.generation, thread);
        assert_eq!(current().pending, Some(target));
        main_header(thread, thread);
        assert!(current().queued);
        current().finish(target);
        drop(ticket);
        main_header(thread, thread);
        assert!(current().pending.is_none());
        assert_eq!(current().previous, 90);
        home();
        main_header(thread, thread);
        assert_eq!(current().pending.unwrap().guild, 90);
        main_header(thread, 0);
        assert!(current().pending.is_none());
        assert_eq!(current().previous, 0);
        main_header(0, delayed);
        let before_reset = current().pending.unwrap();
        state::ingest("READY", r#"{"user":{"id":"2"},"guilds":[]}"#);
        assert!(current().pending.is_none());
        main_header(0, delayed);
        let next = current().pending.unwrap();
        assert_ne!(before_reset.generation, next.generation);
        current().hydrated(before_reset, 90);
        assert_eq!(current().pending, Some(next));
        state::reset();
        SHARED_CLIENT.store(previous, Ordering::Release);
        settings_model::remove(enabled);
        settings_model::remove(force_open);
    }

    #[test]
    fn folder_selection_retires_deleted_destinations_and_resumes_only_confirmed_outages() {
        use serde_json::json;

        let _home = settings_model::tests::Home::new("folder-selection-retire");
        state::reset();
        let enabled = "plugins.BetterFolders.enabled";
        let force = "plugins.BetterFolders.forceOpen";
        settings_model::set(enabled, true);
        settings_model::set(force, true);
        let channel = 123456789012345670_u64;
        let thread = channel + 1;
        let guild = json!({"id":"90","channels":[{"id":channel.to_string(),"type":0}],
            "threads":[{"id":thread.to_string(),"type":11,"parent_id":channel.to_string()}]});
        let send = |event, data: serde_json::Value| state::ingest(event, &data.to_string());
        send("READY", json!({"user":{"id":"1"},"guilds":[guild]}));
        select(thread);
        let target = resolved_target().unwrap();
        assert_eq!((target.channel, target.guild), (thread, 90));
        current().queued = true;
        let old = Ticket {
            generation: target.generation,
            revision: target.revision,
        };
        retire(target.generation.wrapping_sub(1), Some(90), &[], false);
        send("GUILD_MEMBER_REMOVE", json!({"guild_id":"90","user":{"id":"2"}}));
        send("GUILD_MEMBER_REMOVE", json!({"guild_id":"91","user":{"id":"1"}}));
        send("THREAD_DELETE", json!({"id":(thread+1).to_string(),"guild_id":"90"}));
        assert_eq!(current().pending, Some(target));
        assert!(current().queued);

        send("GUILD_DELETE", json!({"id":"90","unavailable":true}));
        assert!(!current().queued);
        let waiting = current().pending.unwrap();
        assert_ne!(waiting.revision, old.revision);
        assert!(resolved_target().is_none());
        send(
            "THREAD_UPDATE",
            json!({"id":thread.to_string(),"guild_id":"90","type":11}),
        );
        assert!(resolved_target().is_none());
        send("GUILD_CREATE", guild);
        assert_eq!(resolved_target(), Some(waiting));
        current().queued = true;
        assert!(old.take().is_none());
        drop(old);
        assert!(current().queued);

        send("THREAD_DELETE", json!({"id":thread.to_string(),"guild_id":"90"}));
        assert!(current().pending.is_none());
        assert!(!current().queued);
        select(channel);
        assert_eq!(resolved_target().unwrap().guild, 90);
        send("GUILD_MEMBER_REMOVE", json!({"guild_id":"90","user":{"id":"1"}}));
        assert!(current().pending.is_none());
        send("GUILD_MEMBER_ADD", json!({"guild_id":"90","user":{"id":"1"}}));
        select(channel);
        assert_eq!(resolved_target().unwrap().guild, 90);
        send(
            "GUILD_UPDATE",
            json!({"id":"90","data_mode":"partial",
            "partial_updates":{"deleted_channel_ids":[channel.to_string()]}}),
        );
        assert!(current().pending.is_none());
        current().previous = 90;
        send("GUILD_DELETE", json!({"id":"90"}));
        assert_eq!(current().previous, 0);
        state::reset();
        settings_model::remove(enabled);
        settings_model::remove(force);
    }

    #[test]
    fn folder_selection_keeps_its_target_after_queue_failure() {
        let _home = crate::api::settings_model::tests::Home::new("folder-selection-failure");
        let generation = state::account_generation();
        actions::clear_account();
        current().begin(generation, 10);
        let target = current().pending;
        current().queued = true;
        // No rendered rail can accept this task.
        actions::queue_selection(Ticket {
            generation,
            revision: 0,
        });
        assert!(!current().queued);
        assert_eq!(current().pending, target);
        current().queued = true;
        drop(Ticket {
            generation: generation.wrapping_sub(1),
            revision: 0,
        });
        assert!(current().queued);
        let old = Ticket {
            generation,
            revision: 0,
        };
        cancel();
        assert!(current().pending.is_none());
        assert!(!current().queued);
        current().begin(generation, 10);
        current().hydrated(target.unwrap(), 7);
        assert_eq!(current().pending.unwrap().guild, 0);
        let new = current().pending.unwrap();
        current().hydrated(new, 7);
        current().queued = true;
        assert!(old.take().is_none());
        drop(old);
        assert!(current().queued);
        assert_eq!(current().pending.unwrap().guild, 7);
        clear();
    }

    #[test]
    fn folder_selection_requeues_the_current_target_on_rail_replacement() {
        let _home = crate::api::settings_model::tests::Home::new("folder-selection-remount");
        let generation = state::account_generation();
        clear();
        current().begin(generation, 10);
        let target = current().pending.unwrap();
        current().hydrated(target, 7);
        let old = Ticket {
            generation,
            revision: target.revision,
        };
        current().queued = true;
        rail_replaced(generation.wrapping_sub(1));
        assert!(current().queued);
        rail_replaced(generation);
        assert!(!current().queued);
        let next = current().pending.unwrap();
        assert_eq!((next.channel, next.guild), (10, 7));
        assert_ne!(next.revision, old.revision);
        current().queued = true;
        assert!(old.take().is_none());
        drop(old);
        assert!(current().queued);
        assert_eq!(current().pending, Some(next));
        drop(Ticket {
            generation,
            revision: next.revision,
        });
        assert!(!current().queued);
        clear();
    }

    #[test]
    fn folder_selection_waits_for_channel_and_rail_and_drops_stale_hydration() {
        let mut selected = Selection::default();
        selected.begin(1, 10);
        let first = selected.pending.unwrap();
        selected.begin(1, 20);
        selected.hydrated(first, 5);
        let next = selected.pending.unwrap();
        assert_eq!(next.channel, 20);
        assert_eq!(next.guild, 0);
        selected.hydrated(next, 7);
        let hydrated = selected.pending.unwrap();
        assert_eq!(decide(None, None, true, true, true), Decision::Waiting);
        let id = (-4i64) as u64;
        let nested = Some(GuildLocation::Folder(id));
        assert_eq!(decide(nested, None, true, true, true), Decision::Waiting);
        assert_eq!(decide(nested, Some(false), true, true, false), Decision::Keep);
        assert_eq!(
            decide(nested, Some(false), true, true, true),
            Decision::Apply(FolderAction::Expand(id, true))
        );
        assert_eq!(
            decide(nested, Some(true), true, true, true),
            Decision::Apply(FolderAction::Expand(id, false))
        );
        assert_eq!(
            decide(Some(GuildLocation::Ungrouped), None, true, true, true),
            Decision::Apply(FolderAction::CollapseAll)
        );
        selected.finish(hydrated);
        selected.begin(1, 30);
        selected.hydrated(selected.pending.unwrap(), 7);
        assert_eq!(selected.pending, None);
        selected.begin(1, 40);
        selected.hydrated(selected.pending.unwrap(), 0);
        assert_eq!(selected.previous, 0);
        selected.begin(2, 10);
        selected.hydrated(first, 5);
        assert_eq!(selected.pending.unwrap().guild, 0);
    }
}
