use super::*;
use crate::utils::pins::{Offset, Pins};

#[test]
fn locates_only_the_native_media_viewer_and_its_clock_controls_and_drop() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let player = locate::player(&image).unwrap();
    locate::check_backend(&image, &player);
    let inline = locate::inline(&image, player.create).unwrap();
    native::check_identity(&inline);
    let mut pins = Pins::open(&image, "video_playback");
    for (key, call) in [
        ("create", player.create),
        ("inline", inline.create),
        ("render", player.render),
        ("backend", player.backend),
        ("playing", player.playing),
    ] {
        pins.address(key, call.method);
        pins.address(&format!("{key}_site"), call.site);
    }
    pins.address("inline_renderer", inline.renderer);
    pins.address("inline_name", inline.name);
    pins.address("drop", player.drop);
    pins.address("release", player.release);
    pins.address("toggle", player.toggle);
    pins.address("set_rate", player.set_rate);
    pins.address("seek", player.seek);
    pins.address("snapshot", player.snapshot);
    pins.addresses("snapshot_sites", player.sites);
    pins.pin("model_offset", Offset(player.model));
    pins.pin("ready_offset", Offset(player.ready));
    pins.pin("position_offset", Offset(player.position));
    pins.pin("duration_offset", Offset(player.duration));
    pins.pin("rate_offset", Offset(player.rate));
}

#[test]
fn locates_plain_audio_view_and_shared_rate_dispatch() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let mut video = locate::player(&image).unwrap();
    let player = audio::locate(&image, &video).unwrap();
    let clock = audio::video_clock(&image, &video).expect("independent VideoPlayer clock");
    assert_eq!(clock.getter, player.clock.method);
    assert_eq!(clock.rate, player.rate);
    assert!(locate::audio_backend(
        &image,
        player.backend.method,
        player.playing.method
    ));
    assert!(!locate::audio_backend(
        &image,
        player.playing.method,
        player.backend.method
    ));
    let mut pins = Pins::open(&image, "audio_playback");
    for (key, sites) in [("create", player.create), ("render", player.render)] {
        pins.address(key, sites[0].method);
        pins.addresses(&format!("{key}_sites"), sites.map(|call| call.site));
    }
    for (key, call) in [
        ("backend", player.backend),
        ("playing", player.playing),
        ("clock", player.clock),
    ] {
        pins.address(key, call.method);
        pins.address(&format!("{key}_site"), call.site);
    }
    pins.address("drop", player.drop);
    pins.address("set_rate", player.set_rate);
    pins.pin("model_offset", Offset(player.model));
    pins.pin("rate_offset", Offset(player.rate));
    video.rate = video.position;
    assert!(audio::locate(&image, &video).is_err());
    assert!(audio::video_clock(&image, &video).is_none());
}

impl Cache {
    fn draw(&mut self, entity: u64, account: u64, address: usize, playback: Option<Playback>) -> Option<Session> {
        self.draw_in(entity, account, address, 1, playback)
    }
}

pub(super) fn playback(entity: u64, backend: u64) -> Playback {
    Playback {
        target: Target {
            account: 4,
            entity,
            backend,
            window: 1,
        },
        address: entity as usize + 32,
        handle: [entity, 0, 0, 0],
        playing: false,
        timeline: Timeline::checked(0.0, Some(2.0), 1.0).unwrap(),
    }
}

#[test]
fn inline_draws_and_unknown_or_competing_viewers_never_become_the_control_target() {
    let mut cache = Cache::default();
    let main = playback(5, 7);
    let other = playback(6, 8);
    cache.draw(5, 4, main.address, Some(main));
    assert!(cache.unique(4, 1).is_none());
    cache.register(5, 4, main.address, Surface::Viewer);
    cache.draw(5, 4, main.address, Some(main));
    let id = cache.unique(4, 1).unwrap().id;
    assert!(cache.unique(4, 2).is_none());
    assert!(cache.unique(3, 1).is_none());
    cache.draw(6, 4, other.address, Some(other));
    assert_eq!(cache.unique(4, 1).unwrap().id, id);
    cache.register(6, 4, other.address, Surface::Viewer);
    cache.draw(6, 4, other.address, Some(other));
    assert!(cache.unique(4, 1).is_none());
    cache.retire(other.address);
    assert_eq!(cache.unique(4, 1).unwrap().id, id);
    cache.retire(main.address);
    assert!(cache.unique(4, 1).is_none());
}

#[test]
fn only_a_proven_different_window_can_disambiguate_two_registered_viewers() {
    let mut cache = Cache::default();
    let main = playback(5, 7);
    let other = playback(6, 8);
    cache.register(5, 4, main.address, Surface::Viewer);
    cache.register(6, 4, other.address, Surface::Viewer);
    let first = cache.draw(5, 4, main.address, Some(main)).unwrap();
    assert!(cache.defer(first));
    assert!(cache.unique(4, 1).is_none());
    cache.draw_in(6, 4, other.address, 0, None);
    assert!(cache.find(4, 1, first.id).is_none());
    cache.draw(6, 4, other.address, None);
    assert!(cache.take_ready(4, 1).is_empty());
    cache.draw_in(6, 3, other.address, 2, None);
    cache.draw_in(6, 4, other.address + 1, 2, None);
    assert!(cache.unique(4, 1).is_none());

    // Secondary draws deliberately omit playback, but still identify the window.
    cache.draw_in(6, 4, other.address, 2, None);
    assert_eq!(cache.unique(4, 1).unwrap().id, first.id);
    assert_eq!(cache.find(4, 1, first.id).unwrap().id, first.id);
    assert!(cache.unique(4, 2).is_none());
    assert_eq!(cache.take_ready(4, 1)[0].id, first.id);
    assert!(cache.take_ready(4, 1).is_empty());
    cache.draw(6, 4, other.address, None);
    assert!(cache.unique(4, 1).is_none());
}

#[test]
fn returning_to_the_original_window_retires_the_previous_media_session() {
    for surface in [Surface::Viewer, Surface::Inline, Surface::Audio] {
        let mut cache = Cache::default();
        let media = playback(5, 7);
        cache.register(5, 4, media.address, surface);
        let old = cache.draw(5, 4, media.address, Some(media)).unwrap();
        let ticket = cache.reserve("A", old.id).unwrap();
        let unrelated = cache.reserve("A", old.id + 100).unwrap();
        assert!(cache.defer(old));
        cache.draw_in(5, 4, media.address, 2, None);
        assert!(!cache.waiting());
        assert!(!cache.claim(ticket));
        assert!(cache.claim(unrelated));
        assert!(cache.draw_in(5, 4, media.address, 2, Some(media)).is_none());
        let fresh = cache.draw(5, 4, media.address, Some(media)).unwrap();
        assert_ne!(fresh.id, old.id);
        assert!(!cache.defer(old));
        assert!(cache.find(4, 1, old.id).is_none());
        assert_eq!(cache.find(4, 1, fresh.id).unwrap().id, fresh.id);
    }
}

#[test]
fn changing_the_backend_invalidates_the_previous_token_even_in_the_same_view() {
    let mut cache = Cache::default();
    let first = playback(5, 7);
    let next = playback(5, 8);
    cache.register(5, 4, first.address, Surface::Viewer);
    cache.draw(5, 4, first.address, Some(first));
    let id = cache.unique(4, 1).unwrap().id;
    cache.draw(5, 4, first.address, Some(first));
    assert_eq!(cache.unique(4, 1).unwrap().id, id);
    cache.draw(5, 4, next.address, Some(next));
    assert_ne!(cache.unique(4, 1).unwrap().id, id);
    cache.draw(5, 4, next.address, None);
    assert!(cache.unique(4, 1).is_none());
    cache.reset();
    cache.draw(5, 4, next.address, Some(next));
    assert!(cache.unique(4, 1).is_none());
}

#[test]
fn cancelled_and_old_owner_requests_do_not_claim_new_tickets() {
    let mut cache = Cache::default();
    let old = cache.reserve("one", 4).unwrap();
    assert!(cache.reserve("one", 4).is_none());
    let concurrent = cache.reserve("one", 5).unwrap();
    assert!(cache.claim(concurrent));
    cache.pending.remove(&old);
    let new = cache.reserve("one", 4).unwrap();
    assert!(!cache.claim(old));
    assert!(cache.claim(new));
    assert!(!cache.claim(new));
    let queued = cache.reserve("two", 4).unwrap();
    cache.reset();
    assert!(!cache.claim(queued));
}

#[test]
fn inline_players_require_their_exact_id_and_emit_once_per_live_backend() {
    let mut cache = Cache::default();
    let video = playback(5, 7);
    let viewer = playback(6, 8);
    cache.register(5, 4, video.address, Surface::Inline);
    assert!(cache.draw(5, 4, video.address + 1, Some(video)).is_none());
    assert!(cache.draw(5, 3, video.address, Some(video)).is_none());
    let event = cache.draw(5, 4, video.address, Some(video)).unwrap();
    let id = event.id;
    assert_eq!(event.describe()["surface"], "inline");
    assert_eq!(player_id(&event.describe()["playerId"]), Some(id));
    assert!(cache.unique(4, 1).is_none());
    assert!(cache.find(3, 1, id).is_none());
    assert!(cache.find(4, 2, id).is_none());
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
    cache.draw(5, 4, video.address, None);
    assert!(cache.find(4, 1, id).is_none());
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
    cache.register(6, 4, viewer.address, Surface::Viewer);
    let main = cache.draw(6, 4, viewer.address, Some(viewer)).unwrap();
    assert_eq!(main.describe()["surface"], "viewer");
    assert_eq!(cache.unique(4, 1).unwrap().id, main.id);
    assert_eq!(cache.find(4, 1, id).unwrap().id, id);
    let next = cache.draw(5, 4, video.address, Some(playback(5, 9))).unwrap();
    assert_ne!(next.id, id);
    assert!(cache.find(4, 1, id).is_none());
    cache.retire(video.address);
    assert!(cache.find(4, 1, next.id).is_none());
    cache.register(7, 4, 123, Surface::Inline);
    cache.retire(123);
    assert!(!cache.views.contains_key(&7));
    for invalid in [json!(""), json!("01"), json!("+1"), json!(0), json!("0")] {
        assert_eq!(player_id(&invalid), None);
    }
}

#[test]
fn repeated_inline_registration_keeps_the_same_pending_and_delivered_session() {
    let mut cache = Cache::default();
    let video = playback(5, 7);
    cache.register(5, 4, video.address, Surface::Inline);
    let first = cache.draw(5, 4, video.address, Some(video)).unwrap();
    assert!(cache.defer(first));
    cache.register(5, 4, video.address, Surface::Inline);
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
    assert_eq!(cache.take_ready(4, 1)[0].id, first.id);
    cache.register(5, 4, video.address, Surface::Inline);
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
    assert!(cache.take_ready(4, 1).is_empty());
    cache.register(5, 4, video.address + 1, Surface::Inline);
    assert!(cache.find(4, 1, first.id).is_none());
    let replacement = Playback {
        address: video.address + 1,
        ..video
    };
    assert_ne!(
        cache.draw(5, 4, replacement.address, Some(replacement)).unwrap().id,
        first.id
    );
}

#[test]
fn foreground_commit_delivers_the_latest_clock_once_after_an_incomplete_frame() {
    let mut cache = Cache::default();
    let mut video = playback(5, 7);
    cache.register(5, 4, video.address, Surface::Inline);
    let pending = cache.draw(5, 4, video.address, Some(video)).unwrap();
    assert!(cache.defer(pending));
    assert!(cache.take_ready(4, 2).is_empty());
    assert!(cache.take_ready(3, 1).is_empty());
    cache.draw(5, 4, video.address, None);
    assert!(cache.take_ready(4, 1).is_empty());
    assert!(cache.waiting());
    video.timeline.position = Some(1.0);
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
    let ready = cache.take_ready(4, 1);
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].id, pending.id);
    assert_eq!(ready[0].playback.timeline.position, Some(1.0));
    assert!(!cache.waiting());
    cache.draw(5, 4, video.address, None);
    cache.draw(5, 4, video.address, Some(video));
    assert!(cache.take_ready(4, 1).is_empty());
}

#[test]
fn manual_speed_reversion_cancels_only_the_pending_first_frame_for_that_player() {
    for surface in [Surface::Viewer, Surface::Inline, Surface::Audio] {
        let mut cache = Cache::default();
        let mut changed = playback(5, 7);
        let mut other = playback(6, 8);
        let other_surface = if surface == Surface::Viewer {
            Surface::Inline
        } else {
            Surface::Viewer
        };
        cache.register(5, 4, changed.address, surface);
        cache.register(6, 4, other.address, other_surface);
        let pending = cache.draw(5, 4, changed.address, Some(changed)).unwrap();
        let unaffected = cache.draw(6, 4, other.address, Some(other)).unwrap();
        assert!(cache.defer(pending));
        assert!(cache.defer(unaffected));
        assert!(cache.take_ready(4, 2).is_empty());
        for rate in [1.5, 1.0] {
            changed.timeline.rate = rate;
            assert!(cache.draw(5, 4, changed.address, Some(changed)).is_none());
            assert!(!cache.defer(pending));
        }
        other.playing = true;
        other.timeline.position = Some(1.25);
        assert!(cache.draw(6, 4, other.address, Some(other)).is_none());
        let ready = cache.take_ready(4, 1);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].id, unaffected.id);
        assert_eq!(ready[0].playback.timeline.position, Some(1.25));
        assert!(!cache.waiting());
        assert_eq!(cache.find(4, 1, pending.id).unwrap().rate_revision, 2);
        let restarted = cache.draw(5, 4, changed.address, Some(playback(5, 9))).unwrap();
        assert!(cache.defer(restarted));
        assert_eq!(cache.take_ready(4, 1)[0].id, restarted.id);
    }
}

#[test]
fn competing_viewers_defer_publication_and_retired_backends_never_publish() {
    let mut cache = Cache::default();
    let video = playback(5, 7);
    let other = playback(6, 8);
    cache.register(5, 4, video.address, Surface::Viewer);
    cache.register(6, 4, other.address, Surface::Viewer);
    let old = cache.draw(5, 4, video.address, Some(video)).unwrap();
    assert!(cache.defer(old));
    assert!(cache.take_ready(4, 1).is_empty());
    let fresh = cache.draw(5, 4, video.address, Some(playback(5, 9))).unwrap();
    assert!(!cache.waiting());
    assert!(!cache.defer(old));
    assert!(cache.defer(fresh));
    cache.retire(other.address);
    assert_eq!(cache.take_ready(4, 1)[0].id, fresh.id);
    let pending = cache.draw(5, 4, video.address, Some(playback(5, 10))).unwrap();
    assert!(cache.defer(pending));
    cache.retire(video.address);
    assert!(!cache.waiting());
    assert!(cache.take_ready(4, 1).is_empty());
}

#[test]
fn the_final_listener_releases_deferred_events_and_queued_commands_stay_owner_scoped() {
    let mut cache = Cache::default();
    let video = playback(5, 7);
    cache.register(5, 4, video.address, Surface::Inline);
    let old = cache.draw(5, 4, video.address, Some(video)).unwrap();
    assert!(cache.defer(old));
    let a = cache.reserve("A", old.id).unwrap();
    let b = cache.reserve("B", old.id).unwrap();
    cache.release("A", true, false);
    assert!(!cache.claim(a));
    assert!(cache.waiting());
    cache.release("B", false, false);
    assert!(!cache.claim(b));
    assert!(!cache.waiting());
    assert!(cache.take_ready(4, 1).is_empty());
    assert!(cache.draw(5, 4, video.address, Some(video)).is_none());
}

#[test]
fn seek_is_bounded_again_when_the_live_duration_changes_before_dispatch() {
    let valid = Timeline::checked(0.1, Some(2.0), 1.5).unwrap();
    let shorter = Timeline::checked(0.1, Some(1.9), 1.5).unwrap();
    let unknown = Timeline::checked(0.1, None, 1.5).unwrap();
    let action = Action::parse(&json!({"action":"seek","positionSeconds":2})).unwrap();
    assert!(action.allowed(valid));
    assert!(!action.allowed(shorter));
    assert!(!action.allowed(unknown));
    assert!(Action::Seek(0.0).allowed(valid));
    assert!(!Action::Seek(f64::NAN).allowed(valid));
    for request in [
        json!({"action":"seek"}),
        json!({"action":"seek","positionSeconds":-1}),
        json!({"action":"seek","positionSeconds":"1"}),
        json!({"action":"seek","positionSeconds":2,"rate":1}),
        json!({"action":"pause","positionSeconds":2}),
    ] {
        assert_eq!(Action::parse(&request), None);
    }
}

#[test]
fn plain_audio_and_video_sessions_do_not_share_events_or_control_targets() {
    let mut cache = Cache::default();
    let mut audio = playback(5, 7);
    audio.timeline = Timeline::rate_only(1.5).unwrap();
    let video = playback(6, 8);
    cache.register(5, 4, audio.address, Surface::Audio);
    cache.register(6, 4, video.address, Surface::Viewer);
    let plain = cache.draw(5, 4, audio.address, Some(audio)).unwrap();
    let viewer = cache.draw(6, 4, video.address, Some(video)).unwrap();
    assert_eq!(
        plain.describe(),
        json!({"playerId": plain.id.to_string(), "playing":false, "rate":1.5})
    );
    assert_eq!(plain.surface.event(), playback::AUDIO);
    assert_ne!(plain.surface.event(), viewer.surface.event());
    assert_eq!(cache.unique(4, 1).unwrap().id, viewer.id);
    assert!(cache.defer(plain));
    assert!(cache.defer(viewer));
    cache.release("last-video", false, true);
    assert_eq!(
        cache
            .take_ready(4, 1)
            .iter()
            .map(|session| session.id)
            .collect::<Vec<_>>(),
        [plain.id]
    );
    assert!(cache.draw(5, 4, audio.address, Some(audio)).is_none());
    assert!(cache.take_ready(4, 1).is_empty());
    cache.retire(audio.address);
    assert!(cache.find(4, 1, plain.id).is_none());
    assert_eq!(cache.unique(4, 1).unwrap().id, viewer.id);
}

#[test]
fn queued_media_rates_and_listeners_expire_on_a_reverted_native_change() {
    for surface in [Surface::Viewer, Surface::Inline, Surface::Audio] {
        let mut cache = Cache::default();
        let mut media = playback(5, 7);
        let other = playback(6, 8);
        cache.register(5, 4, media.address, surface);
        cache.register(6, 4, other.address, Surface::Inline);
        let original = cache.draw(5, 4, media.address, Some(media)).unwrap();
        let second = cache.draw(6, 4, other.address, Some(other)).unwrap();
        let rate = Action::Rate(1.5);
        let revision = original.rate_revision;
        assert!(!second.accepts(original, rate));
        media.playing = true;
        media.timeline.position = Some(0.5);
        cache.draw(5, 4, media.address, Some(media));
        let progressed = cache.find(4, 1, original.id).unwrap();
        assert!(progressed.accepts(original, rate));
        assert_eq!(progressed.ready_payload(revision).unwrap()["playing"], true);
        cache.draw(5, 4, media.address, None);
        assert!(cache.find(4, 1, original.id).is_none());
        media.playing = false;
        assert!(cache.draw(5, 4, media.address, Some(media)).is_none());
        let paused = cache.find(4, 1, original.id).unwrap();
        assert!(paused.accepts(original, rate));
        assert!(paused.ready_payload(revision).is_some());
        for speed in [2.0, 1.0] {
            media.timeline.rate = speed;
            assert!(cache.draw(5, 4, media.address, Some(media)).is_none());
            let changed = cache.find(4, 1, original.id).unwrap();
            assert!(!changed.accepts(original, rate));
            assert!(changed.ready_payload(revision).is_none());
            assert!(changed.accepts(changed, rate));
            assert!(changed.ready_payload(changed.rate_revision).is_some());
            assert!(cache.find(4, 1, second.id).unwrap().accepts(second, rate));
            if surface != Surface::Audio {
                assert!(changed.accepts(original, Action::Playing(true)));
                assert!(changed.accepts(original, Action::Seek(1.0)));
            }
        }
    }
}

#[test]
fn audio_seek_and_speed_require_their_own_native_capabilities() {
    for event in [EVENT, playback::AUDIO] {
        assert!(!Action::Rate(1.5).supported(event, false, true, true));
        assert!(Action::Rate(1.5).supported(event, true, false, false));
    }
    for action in [Action::Playing(true), Action::Playing(false), Action::Seek(1.0)] {
        assert!(action.supported(EVENT, false, false, false));
        assert!(!action.supported(playback::AUDIO, true, false, false));
    }
    for want in [true, false] {
        assert!(!Action::Playing(want).supported(playback::AUDIO, true, true, false));
        assert!(!Action::Playing(want).supported(playback::AUDIO, false, false, true));
        assert!(Action::Playing(want).supported(playback::AUDIO, true, false, true));
    }
    assert!(!Action::Seek(1.0).supported(playback::AUDIO, false, true, true));
    assert!(Action::Seek(1.0).supported(playback::AUDIO, true, true, false));
}

#[test]
fn plain_audio_timeline_rechecks_duration_and_backend_at_dispatch() {
    let mut cache = Cache::default();
    let mut audio = playback(5, 7);
    audio.timeline = Timeline::checked(0.25, Some(2.0), 1.5).unwrap();
    cache.register(5, 4, audio.address, Surface::Audio);
    let original = cache.draw(5, 4, audio.address, Some(audio)).unwrap();
    let snapshot = original.describe();
    assert_eq!(snapshot["positionSeconds"], 0.25);
    assert_eq!(snapshot["durationSeconds"], 2.0);
    let seek = Action::Seek(1.5);
    for (duration, valid) in [(None, false), (Some(1.0), false), (Some(1.5), true)] {
        audio.timeline = Timeline::checked(0.4, duration, 1.5).unwrap();
        assert!(cache.draw(5, 4, audio.address, Some(audio)).is_none());
        let current = cache.find(4, 1, original.id).unwrap();
        assert_eq!(current.accepts(original, seek), valid);
    }
    audio.target.backend += 1;
    let replacement = cache.draw(5, 4, audio.address, Some(audio)).unwrap();
    assert!(!replacement.accepts(original, seek));
    assert!(cache.find(4, 1, original.id).is_none());
}

#[test]
fn rates_round_trip_through_the_exact_native_choices() {
    for value in [0.5, 0.75, 1.0, 1.2, 1.5, 2.0, 3.0] {
        let Some(Action::Rate(rate)) = Action::parse(&json!({"action":"setRate","rate":value})) else {
            panic!("missing native rate {value}")
        };
        assert_eq!(rate, f64::from(value as f32));
        assert_eq!(Timeline::checked(1.0, None, rate).unwrap().rate, value);
    }
    for request in [
        json!({"action":"setRate","rate":0}),
        json!({"action":"setRate","rate":1.25}),
        json!({"action":"setRate","rate":"1"}),
        json!({"action":"play","rate":1}),
        json!({"action":"toggle"}),
    ] {
        assert_eq!(Action::parse(&request), None)
    }
    assert_eq!(Action::parse(&json!({"action":"play"})), Some(Action::Playing(true)));
    assert_eq!(Action::parse(&json!({"action":"pause"})), Some(Action::Playing(false)));
    assert!(Timeline::checked(-1.0, None, 1.0).is_none());
    assert!(Timeline::checked(f64::INFINITY, None, 1.0).is_none());
    assert!(Timeline::checked(1.0, Some(f64::NAN), 1.0).is_none());
    assert!(Timeline::checked(1.0, None, 0.0).is_none());
}
