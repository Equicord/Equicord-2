//! The only place we can borrow a live GPUI Window and App together and
//! lease the player again is after Window::draw returns. Require a fresh
//! draw of this exact AudioView before the next main frame commits.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{Action, Cache, Session, Surface, cache, current, native, notifications, playback};
use crate::components::gpui::Gpui;
use crate::plugins::natives;

pub(super) const LIMIT: usize = 32;
const MAX_AGE: Duration = Duration::from_millis(500);
static READY: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);

pub(super) fn enable() {
    if native::TOGGLE.get().is_some() {
        READY.store(true, Ordering::Release);
        natives::register("canToggleAudioPlayback", |_| Ok(true.into()));
    }
}

pub(super) fn enabled() -> bool {
    READY.load(Ordering::Acquire)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Queued,
    Armed,
    Drawn,
}

#[derive(Clone, Copy)]
pub(super) struct Request {
    want: bool,
    deadline: Instant,
    progress: Progress,
}

impl Request {
    pub(super) fn rendered(&mut self) {
        if self.progress == Progress::Armed {
            self.progress = Progress::Drawn;
        }
    }

    pub(super) fn live(self, now: Instant) -> bool {
        now < self.deadline
    }
}

impl Cache {
    fn reserve_audio(&mut self, owner: &str, id: u64, want: bool, now: Instant) -> Option<u64> {
        let request = Request {
            want,
            deadline: now + MAX_AGE,
            progress: Progress::Queued,
        };
        self.reserve_command(owner, id, Some(request), now)
    }

    fn arm(&mut self, ticket: u64, id: u64, now: Instant) -> bool {
        let Some(request) = self
            .pending
            .get_mut(&ticket)
            .filter(|entry| entry.id == id)
            .and_then(|entry| entry.request.as_mut())
            .filter(|request| request.live(now) && request.progress == Progress::Queued)
        else {
            return false;
        };
        request.progress = Progress::Armed;
        true
    }

    fn frame_tickets(&self) -> Vec<u64> {
        self.pending
            .iter()
            .filter_map(|(&ticket, entry)| {
                entry
                    .request
                    .filter(|request| request.progress != Progress::Queued)
                    .map(|_| ticket)
            })
            .collect()
    }

    fn take_audio(&mut self, ticket: u64, active: bool, now: Instant) -> Option<(u64, bool)> {
        let entry = self.pending.get(&ticket)?;
        let request = entry.request.filter(|request| request.progress != Progress::Queued)?;
        let id = entry.id;
        self.claim(ticket);
        (active && request.progress == Progress::Drawn && request.live(now)).then_some((id, request.want))
    }
}

pub(super) fn queue(owner: &str, session: Session, want: bool) -> bool {
    if session.surface != Surface::Audio || !enabled() {
        return false;
    }
    let id = session.id;
    let Some(ticket) = cache().reserve_audio(owner, id, want, Instant::now()) else {
        return false;
    };
    if !notifications::run_on_app(move |app| {
        let Some(live) = current(Some(id), playback::AUDIO) else {
            cache().claim(ticket);
            return;
        };
        if !cache().arm(ticket, id, Instant::now()) {
            cache().claim(ticket);
            return;
        }
        ARMED.store(true, Ordering::Release);
        Gpui::notify_view(app, live.playback.target.entity);
    }) {
        cache().claim(ticket);
        return false;
    }
    notifications::wake();
    true
}

/// # Safety
/// Window::draw must still own both borrows after the GPUI frame swap.
pub(super) unsafe fn finish(window: usize, app: usize, active: impl FnOnce() -> bool) {
    if !ARMED.load(Ordering::Acquire) || window != Gpui::main_window() {
        return;
    }
    ARMED.store(false, Ordering::Release);
    let active = app != 0 && window != 0 && active();
    let tickets = cache().frame_tickets();
    for ticket in tickets {
        let Some((id, want)) = cache().take_audio(ticket, active, Instant::now()) else {
            continue;
        };
        if let Some(live) = current(Some(id), playback::AUDIO)
            && live.playback.target.window == window
        {
            // SAFETY: both borrows were supplied by this Window::draw.
            unsafe {
                native::apply(
                    app as *mut c_void,
                    live,
                    Action::Playing(want),
                    Some(window as *mut c_void),
                )
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_api::video_playback::tests::playback;

    fn mounted() -> (Cache, Session) {
        let mut cache = Cache::default();
        let media = playback(5, 7);
        cache.register(5, 4, media.address, Surface::Audio);
        let session = cache.draw_in(5, 4, media.address, 1, Some(media)).unwrap();
        (cache, session)
    }

    #[test]
    fn audio_play_and_pause_require_an_exact_render_after_arming_and_one_active_commit() {
        let now = Instant::now();
        for want in [true, false] {
            let (mut cache, session) = mounted();
            let id = session.id;
            let media = session.playback;
            let ticket = cache.reserve_audio("Owner", id, want, now).unwrap();
            assert!(cache.reserve_audio("Other", id, !want, now).is_none());
            cache.draw_in(5, 4, media.address, 1, Some(media));
            assert!(cache.frame_tickets().is_empty());
            assert!(cache.arm(ticket, id, now));
            assert!(!cache.arm(ticket, id, now));
            let other = playback(6, 8);
            cache.register(6, 4, other.address, Surface::Audio);
            cache.draw_in(6, 4, other.address, 1, Some(other));
            assert_eq!(cache.frame_tickets(), [ticket]);
            assert_eq!(cache.take_audio(ticket, true, now), None);
            let ticket = cache.reserve_audio("Owner", id, want, now).unwrap();
            assert!(cache.arm(ticket, id, now));
            cache.draw_in(5, 4, media.address, 1, Some(media));
            assert_eq!(cache.take_audio(ticket, false, now), None);
            assert_eq!(cache.take_audio(ticket, true, now), None);
            let ticket = cache.reserve_audio("Owner", id, want, now).unwrap();
            assert!(cache.arm(ticket, id, now));
            cache.draw_in(5, 4, media.address, 1, Some(media));
            assert_eq!(cache.take_audio(ticket, true, now), Some((id, want)));
            assert_eq!(cache.take_audio(ticket, true, now), None);
        }
    }

    #[test]
    fn stale_audio_commands_retire_on_owner_account_window_and_player_replacement() {
        let now = Instant::now();
        for cause in [
            "owner",
            "account",
            "window",
            "retired",
            "backend",
            "replacement",
            "expired",
        ] {
            let (mut cache, session) = mounted();
            let media = session.playback;
            let ticket = cache.reserve_audio("Owner", session.id, true, now).unwrap();
            assert!(cache.arm(ticket, session.id, now));
            cache.draw_in(5, 4, media.address, 1, Some(media));
            let mut check = now;
            match cause {
                "owner" => cache.release("Owner", true, true),
                "account" => cache.reset(),
                "window" => {
                    cache.draw_in(5, 4, media.address, 2, None);
                }
                "retired" => cache.retire(media.address),
                "backend" => {
                    cache.draw_in(5, 4, media.address, 1, Some(playback(5, 8)));
                }
                "replacement" => cache.register(5, 4, media.address + 1, Surface::Audio),
                "expired" => check += MAX_AGE,
                _ => unreachable!(),
            }
            assert_eq!(cache.take_audio(ticket, true, check), None, "{cause}");
            assert!(!cache.claim(ticket));
        }
    }

    #[test]
    fn queued_audio_actions_are_bounded_and_expire_without_a_frame() {
        let mut cache = Cache::default();
        let now = Instant::now();
        let old = cache.reserve_audio("Owner", 1, true, now).unwrap();
        for id in 2..=LIMIT as u64 {
            assert!(cache.reserve_audio("Owner", id, true, now).is_some());
        }
        assert!(cache.reserve_audio("Owner", 100, true, now).is_none());
        assert!(!cache.arm(old, 1, now + MAX_AGE));
        let new = cache.reserve_audio("Owner", 1, true, now + MAX_AGE).unwrap();
        assert!(!cache.claim(old));
        assert!(cache.claim(new));
        assert!(cache.pending.is_empty());
    }
}
