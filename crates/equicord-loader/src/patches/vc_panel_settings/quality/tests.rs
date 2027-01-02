use super::super::registration;
use super::*;

fn row(kind: u32, value: u32, action: u32, selected: u8) -> Row {
    Row {
        kind,
        value,
        action,
        payload: value,
        selected,
    }
}

#[test]
fn vc_panel_settings_stream_quality_only_offers_native_actions() {
    let choices = read_choices(&[
        row(FPS, 15, FPS, 0),
        row(FPS, 30, FPS, 1),
        row(FPS, 60, 2, 0),
        row(RESOLUTION, 480, 3, 0),
        row(RESOLUTION, 720, RESOLUTION, 0),
        row(RESOLUTION, 0, RESOLUTION, 1),
    ])
    .unwrap();
    let observed = Snapshot {
        channel: 99,
        session: 1,
        token: 3,
        choices,
    };
    assert_eq!(
        observed.describe(),
        json!({
            "frameRates": [15, 30], "frameRate": 30,
            "resolutions": [720, 0], "resolution": 0
        })
    );
    assert!(read_choices(&[row(FPS, 60, 2, 0), row(RESOLUTION, 1080, 3, 0)]).is_none());
    assert!(read_choices(&[row(FPS, 0, FPS, 0)]).is_none());
    assert!(read_choices(&[row(FPS, 30, RESOLUTION, 0)]).is_none());
    assert!(
        read_choices(&[Row {
            payload: 60,
            ..row(FPS, 30, FPS, 0)
        }])
        .is_none()
    );
    assert!(read_choices(&[row(FPS, 30, FPS, 1), row(FPS, 60, FPS, 1)]).is_none());
    assert!(read_choices(&[row(FPS, 30, FPS, 0), row(FPS, 30, FPS, 1)]).is_none());
    assert!(read_choices(&[row(FPS, 30, FPS, 2)]).is_none());
}

#[test]
fn vc_panel_settings_stream_quality_expires_on_changes_of_owner_or_voice_channel() {
    assert!(registration(&json!([{"streamQuality": 1}, "First"])).is_err());
    let (_, options) = registration(&json!([{
        "streamQuality": true, "inputVolume": false, "outputVolume": false
    }, "First"]))
    .unwrap();
    let mut panel = Panel::default();
    assert!(!enabled(&panel));
    panel.set("First", options);
    assert!(enabled(&panel));
    let snapshot = || {
        Some(Arc::new(Snapshot {
            channel: 9,
            session: 1,
            token: 3,
            choices: vec![],
        }))
    };
    panel.sync_connection(Some(9));
    panel.quality = snapshot();
    panel.sync_connection(Some(9));
    assert!(panel.quality.is_some());
    panel.sync_connection(Some(8));
    assert!(panel.quality.is_none());
    panel.sync_window(5);
    panel.sync_connection(Some(9));
    panel.quality = snapshot();
    let old = format!("{}:toggle", panel.generation);
    assert!(panel.toggle(&old, Some(9)));
    assert!(panel.quality.is_none());
    panel.quality = snapshot();
    assert!(!panel.toggle(&old, Some(9)));
    assert!(panel.quality.is_some());
    panel.sync_window(6);
    assert!(panel.quality.is_none());
    panel.sync_connection(Some(9));
    panel.quality = snapshot();
    panel.set("First", None);
    assert!(panel.quality.is_none());
    assert!(!enabled(&panel));
}

#[test]
fn vc_panel_settings_stream_quality_requests_validate_and_plan_only_offered_rows() {
    assert_eq!(
        request(&json!(["99", {"resolution": 0, "frameRate": 60}])).unwrap(),
        Request {
            channel: 99,
            wanted: vec![(FPS, 60), (RESOLUTION, 0)]
        }
    );
    assert_eq!(
        request(&json!(["99", {"frameRate": null, "resolution": 720}]))
            .unwrap()
            .wanted,
        [(RESOLUTION, 720)]
    );
    for bad in [
        json!([]),
        json!(["abc", {"frameRate": 30}]),
        json!(["0", {"frameRate": 30}]),
        json!(["99"]),
        json!(["99", {}]),
        json!(["99", {"frameRate": null}]),
        json!(["99", {"frameRate": 0}]),
        json!(["99", {"frameRate": 29.97}]),
        json!(["99", {"frameRate": -1}]),
        json!(["99", {"resolution": "1080"}]),
        json!(["99", {"bitrate": 1}]),
        json!(["99", {"resolution": 4_294_967_296u64}]),
    ] {
        assert!(request(&bad).is_err(), "{bad}");
    }
    let choices = read_choices(&[
        row(FPS, 15, FPS, 0),
        row(FPS, 30, FPS, 1),
        row(FPS, 60, 2, 0),
        row(RESOLUTION, 720, RESOLUTION, 1),
        row(RESOLUTION, 1080, 3, 0),
        row(RESOLUTION, 0, RESOLUTION, 0),
    ])
    .unwrap();
    let planned = plan(&choices, &[(FPS, 15), (RESOLUTION, 0)]).unwrap();
    assert_eq!(
        planned
            .iter()
            .map(|c| (c.kind, c.value, c.selected))
            .collect::<Vec<_>>(),
        [(FPS, 15, false), (RESOLUTION, 0, false)]
    );
    assert!(plan(&choices, &[(FPS, 30)]).unwrap()[0].selected);
    // An upsell or a disabled row is not offered, so nothing is applied.
    assert!(plan(&choices, &[(FPS, 15), (FPS, 60)]).is_none());
    assert!(plan(&choices, &[(RESOLUTION, 1080)]).is_none());
    assert!(plan(&choices, &[(RESOLUTION, 480)]).is_none());
}

#[test]
fn vc_panel_settings_stream_quality_setter_refuses_without_an_own_stream() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    crate::api::state::reset();
    assert_eq!(
        set(&json!(["99", {"frameRate": 30}]), RequestScope::account()).unwrap(),
        json!(false)
    );
    assert!(set(&json!(["99", {"fps": 30}]), RequestScope::account()).is_err());
}

#[test]
fn vc_panel_settings_stream_quality_rejects_retired_scopes_with_a_live_stream() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    state::reset();
    let share = |user: &str| {
        state::ingest("READY", &json!({"user": {"id": user}}).to_string());
        state::ingest(
            "VOICE_STATE_UPDATE",
            &json!({"user_id": user, "channel_id": "99", "self_stream": true}).to_string(),
        );
    };
    share("1");
    let plugin = std::sync::Arc::new(());
    let plugin_scope = RequestScope::plugin(&plugin);
    let account_scope = RequestScope::account();
    let first = owned_stream(&plugin_scope, 99).unwrap();
    drop(plugin);
    assert_eq!(owned_stream(&plugin_scope, 99), None);
    assert_eq!(owned_stream(&account_scope, 99), Some(first));

    share("2");
    assert_eq!(owned_stream(&account_scope, 99), None);
    assert_ne!(owned_stream(&RequestScope::account(), 99).unwrap(), first);
}
