use super::*;
use serde_json::json;

const CHANNEL: u64 = 1_522_233_344_455_566_677;
const MESSAGE: u64 = CHANNEL + (1 << 32);
const SENDER: u64 = 848_339_671_629_299_742;

fn observe(entity: u64) -> Observation {
    Observation {
        player: None,
        target: Target {
            row: Row {
                channel: CHANNEL,
                message: MESSAGE,
            },
            pane: Pane::Main,
            sender: SENDER,
            account: 1,
            entity,
            window: 3,
        },
        address: entity as usize + 64,
        handle: [entity, 0, 0, 0],
        playback: Playback::checked(0, 0.0, Some(3.5)).unwrap(),
        rate: 1.0,
    }
}

#[test]
fn voice_controls_require_a_distinct_mounted_sidebar_and_a_settled_swap() {
    let main = CHANNEL;
    let side = CHANNEL + 1;
    assert_eq!(Pane::resolve(main, main, 0, 0, || None), Some(Pane::Main));
    assert_eq!(Pane::resolve(main, main, main, side, || None), Some(Pane::Main));
    assert_eq!(
        Pane::resolve(side, main, main, side, || Some(8)),
        Some(Pane::Sidebar(8))
    );
    for mount in [None, Some(0)] {
        assert_eq!(Pane::resolve(side, main, main, side, || mount), None);
    }
    for channel in [main, side] {
        assert_eq!(Pane::resolve(channel, side, main, side, || Some(8)), None);
        assert_eq!(Pane::resolve(channel, side, side, side, || Some(8)), None);
    }
    assert_eq!(Pane::resolve(side, side, side, main, || Some(8)), Some(Pane::Main));
    assert_eq!(
        Pane::resolve(main, side, side, main, || Some(9)),
        Some(Pane::Sidebar(9))
    );
    assert_eq!(Pane::resolve(side, main, main, 0, || Some(8)), None);
}

#[test]
fn voice_rate_tickets_expire_on_swaps_and_cached_sidebar_reopens() {
    let mut cache = Cache::default();
    let mut view = observe(13);
    view.target.pane = Pane::Sidebar(8);
    view.player = Some(97);
    view.playback.playing = true;
    cache.stream.id = view.player;
    cache.observe(view.address, Some(view));
    let session = view.session();
    let ticket = cache.reserve("owner").unwrap();
    for pane in [Pane::Main, Pane::Sidebar(9)] {
        view.target.pane = pane;
        cache.observe(view.address, Some(view));
        assert!(cache.unique(view.target.row).unwrap().session() != session);
        assert!(!cache.claim_rate("owner", ticket, session.target, 97));
    }
    cache.pending.remove("owner");
    let fresh = cache.reserve("owner").unwrap();
    assert!(!cache.claim_rate("owner", ticket, view.target, 97));
    assert!(cache.claim_rate("owner", fresh, view.target, 97));
}

#[test]
fn playback_target_requires_the_same_voice_message_and_sender() {
    let target = observe(1).target;
    let message = json!({
        "id": MESSAGE.to_string(), "channel_id": CHANNEL.to_string(),
        "author": { "id": SENDER.to_string() }, "flags": 1 << 13
    });
    assert!(target.matches_message(&message));
    for (key, value) in [
        ("id", json!(MESSAGE)),
        ("id", json!(format!("0{MESSAGE}"))),
        ("channel_id", json!(MESSAGE.to_string())),
        ("flags", json!(1 << 12)),
        ("author", json!({ "id": MESSAGE.to_string() })),
    ] {
        let mut changed = message.clone();
        changed[key] = value;
        assert!(!target.matches_message(&changed));
    }
}

#[test]
fn player_teardown_replacement_and_competing_views_never_select_an_arbitrary_entity() {
    let mut cache = Cache::default();
    let first = observe(11);
    let second = observe(12);
    let row = first.target.row;
    cache.observe(first.address, Some(first));
    assert!(cache.unique(row).unwrap().target == first.target);
    cache.observe(second.address, Some(second));
    assert!(cache.unique(row).is_none());
    cache.observe(first.address, None);
    assert!(cache.unique(row).unwrap().target == second.target);
    cache.observe(second.address, None);
    assert!(cache.unique(row).is_none());
    cache.observe(first.address, Some(first));
    cache.reset();
    assert!(cache.unique(row).is_none());
}

#[test]
fn released_owners_and_accounts_cannot_claim_reloaded_controls() {
    let mut cache = Cache::default();
    let old = cache.reserve("first").unwrap();
    assert!(cache.reserve("first").is_none());
    let other = cache.reserve("second").unwrap();
    cache.pending.remove("first");
    let new = cache.reserve("first").unwrap();
    assert!(!cache.claim("first", old));
    assert!(cache.claim("first", new));
    assert!(!cache.claim("first", new));
    cache.reset();
    assert!(!cache.claim("second", other));
    assert!(!control(&json!([{"action": "play"}])));
    assert!(!control(&json!([{"action": "play"}, ""])));
}

#[test]
fn queued_voice_controls_expire_on_same_view_replay_and_manual_speed_changes() {
    let mut cache = Cache::default();
    let mut view = observe(13);
    let row = view.target.row;
    let idle = view.session();
    view.player = Some(71);
    view.playback.playing = true;
    cache.stream.id = view.player;
    cache.observe(view.address, Some(view));
    let playing = cache.unique(row).unwrap().session();
    assert!(idle != playing);
    view.playback.position = 1.0;
    cache.observe(view.address, Some(view));
    assert!(cache.unique(row).unwrap().session() == playing);
    cache.stream.id = Some(72);
    assert!(cache.unique(row).is_none());
    view.player = Some(72);
    cache.observe(view.address, Some(view));
    assert!(cache.unique(row).unwrap().session() != playing);
    assert!(cache.unique(row).unwrap().session() != idle);
}

#[test]
fn overlapping_voice_rows_never_treat_the_previous_actor_as_idle() {
    let mut cache = Cache::default();
    let mut main = observe(10);
    main.player = Some(41);
    main.playback.playing = true;
    cache.stream.id = main.player;
    cache.observe(main.address, Some(main));
    let first = cache.unique(main.target.row).unwrap().session();

    let mut side = observe(11);
    side.target.pane = Pane::Sidebar(7);
    side.target.row.channel += 1;
    side.target.row.message += 1;
    side.player = Some(42);
    cache.stream.id = side.player;
    cache.observe(side.address, Some(side));
    assert!(cache.unique(main.target.row).is_none());
    let paused = cache.unique(side.target.row).unwrap();
    assert!(Action::Playing(true).targets(paused.playback, paused.player));
    assert!(Action::Seek(1.0).targets(paused.playback, paused.player));
    assert!(Action::CycleRate.targets(paused.playback, paused.player));
    assert!(!Action::Rate(42, 1.5).targets(paused.playback, paused.player));

    main.player = None;
    main.playback.playing = false;
    cache.observe(main.address, Some(main));
    let idle = cache.unique(main.target.row).unwrap();
    assert!(idle.session() != first);
    assert!(Action::Playing(true).targets(idle.playback, idle.player));
    assert!(Action::Seek(1.0).targets(idle.playback, idle.player));
    for action in [Action::Playing(false), Action::CycleRate, Action::Rate(42, 1.5)] {
        assert!(!action.targets(idle.playback, idle.player));
    }
}

#[test]
fn temporary_rate_claims_require_the_exact_account_row_playback_and_unreleased_owner() {
    let mut cache = Cache::default();
    let mut view = observe(13);
    view.player = Some(74);
    view.playback.playing = true;
    cache.stream.id = Some(74);
    cache.observe(view.address, Some(view));
    let ticket = cache.reserve("owner").unwrap();
    let wrong = Target {
        account: 2,
        ..view.target
    };
    assert!(!cache.claim_rate("owner", ticket, wrong, 74));
    assert!(!cache.claim_rate("owner", ticket, view.target, 75));
    assert!(!cache.claim_rate("other", ticket, view.target, 74));
    cache.pending.remove("owner");
    assert!(!cache.claim_rate("owner", ticket, view.target, 74));

    // A manual native change expires the previous ID immediately. Even
    // the new ID is unusable until that player renders it on this row.
    let manual = cache.reserve("owner").unwrap();
    cache.stream.id = Some(75);
    assert!(!cache.claim_rate("owner", manual, view.target, 74));
    assert!(!cache.claim_rate("owner", manual, view.target, 75));
    cache.pending.remove("owner");
    view.player = Some(75);
    cache.observe(view.address, Some(view));
    let fresh = cache.reserve("owner").unwrap();
    assert!(cache.claim_rate("owner", fresh, view.target, 75));
    assert!(!cache.claim_rate("owner", fresh, view.target, 75));
}

#[test]
fn temporary_rates_require_native_options_and_a_canonical_playing_stream_id() {
    let playing = Playback::checked(1, 0.0, None).unwrap();
    let paused = Playback::checked(0, 0.0, None).unwrap();
    for rate in [0.75, 1.0, 1.5, 2.0] {
        let request = json!({"action":"setRate", "rate":rate, "playerId":"9007199254740993"});
        let action = Action::parse(&request, Some(9007199254740993)).unwrap();
        assert_eq!(action, Action::Rate(9007199254740993, rate as f32));
        assert!(action.allowed(playing));
        assert!(!action.allowed(paused));
    }
    for request in [
        json!({"action":"setRate","rate":1.25,"playerId":"4"}),
        json!({"action":"setRate","rate":2,"playerId":4}),
        json!({"action":"setRate","rate":1.5,"playerId":"04"}),
        json!({"action":"setRate","rate":0.75}),
        json!({"action":"setRate","rate":2,"playerId":"0"}),
        json!({"action":"setRate","rate":1.0,"playerId":"4","positionSeconds":1}),
        json!({"action":"cycleRate","rate":2}),
    ] {
        assert_eq!(Action::parse(&request, Some(4)), None);
    }
}

#[test]
fn voice_transport_can_pin_a_paused_player_without_retargeting_a_restart() {
    let paused = Playback::checked(0, 0.25, Some(1.0)).unwrap();
    for mut request in [
        json!({"action":"play"}),
        json!({"action":"pause"}),
        json!({"action":"cycleRate"}),
        json!({"action":"seek","positionSeconds":0.5}),
    ] {
        let original = Action::parse(&request, Some(4)).unwrap();
        assert!(original.targets(paused, Some(4)));
        request["playerId"] = json!("4");
        assert_eq!(Action::parse(&request, Some(4)), Some(original));
        assert_eq!(Action::parse(&request, Some(5)), None);
        assert_eq!(Action::parse(&request, None), None);
        for invalid in [json!("04"), json!("0"), json!(4), Value::Null] {
            request["playerId"] = invalid;
            assert_eq!(Action::parse(&request, Some(4)), None);
        }
    }
}

#[test]
fn seek_requires_finite_seconds_within_the_known_duration() {
    let playing = Playback::checked(1, 1.0, Some(2.0)).unwrap();
    assert!(Action::Seek(0.0).allowed(playing));
    assert!(Action::Seek(2.0).allowed(playing));
    assert!(!Action::Seek(0.0).allowed(Playback::checked(0, 0.0, None).unwrap()));
    for bad in [f64::NAN, -0.1, f64::INFINITY, 2.01] {
        assert!(!Action::Seek(bad).allowed(playing));
    }
    assert!(Playback::checked(2, 0.0, None).is_none());
    assert!(Playback::checked(1, f64::INFINITY, None).is_none());
    assert!(Playback::checked(1, 0.0, Some(f64::NAN)).is_none());
    for request in [
        json!({"action":"seek"}),
        json!({"action":"seek","positionSeconds":-1}),
        json!({"action":"seek","positionSeconds":"1"}),
        json!({"action":"play","positionSeconds":1}),
        json!({"action":"toggle"}),
    ] {
        assert_eq!(Action::parse(&request, None), None);
    }
    for (request, expected) in [
        (json!({"action":"play"}), Action::Playing(true)),
        (json!({"action":"pause"}), Action::Playing(false)),
        (json!({"action":"cycleRate"}), Action::CycleRate),
        (json!({"action":"seek","positionSeconds":0.5}), Action::Seek(0.5)),
    ] {
        assert_eq!(Action::parse(&request, None), Some(expected));
    }
}
