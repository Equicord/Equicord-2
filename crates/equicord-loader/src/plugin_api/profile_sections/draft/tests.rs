use super::*;

#[test]
fn profile_draft_locates_the_native_bio_panel_and_shared_field_reader() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let found = locate::locate(&image).unwrap();
    // Both settings entries are labelled Profiles. Verify the hooked Bio
    // section actually builds the WYSIWYG field that owns the edit action.
    let editor = super::super::function_using(&image, b"wysiwyg-bio").unwrap();
    assert_eq!(
        super::super::function_using(&image, b"USER_PROFILE_EDITING_BIO_EDIT_BUTTON_LABEL").unwrap(),
        editor
    );
    assert!(
        image
            .callees(found.panel, crate::utils::image::Callees::CALLS)
            .contains(&editor)
    );
    let mut pins = crate::utils::pins::Pins::open(&image, "profile_draft");
    pins.address("panel", found.panel);
    pins.address("resolve", found.resolve);
    pins.pin("weak_offset", crate::utils::pins::Offset(found.weak));
    pins.pin("target_offset", crate::utils::pins::Offset(found.target));
    pins.pin("client_offset", crate::utils::pins::Offset(found.client));
    pins.pin("original_offset", crate::utils::pins::Offset(found.original));
}

#[test]
fn profile_draft_copies_empty_and_unicode_fields_and_rejects_bad_lengths() {
    let name = "🌱";
    let bio = "مرحبا";
    let mut native = [
        [name.len(), name.as_ptr() as usize, name.len()],
        [0, 1, 0],
        [bio.len(), bio.as_ptr() as usize, bio.len()],
    ];
    // SAFETY: the buffers stay live and malformed descriptors are rejected before dereference.
    unsafe {
        assert_eq!(copy_text(&native).unwrap(), [name, "", bio]);
        native[2][2] -= 1;
        assert!(copy_text(&native).is_none());
        native[2] = [0, 1, 1];
        assert!(copy_text(&native).is_none());
        native[2] = [usize::MAX, 1, 0];
        assert!(copy_text(&native).is_none());
        native[2] = [MAX_BYTES + 1, 1, MAX_BYTES + 1];
        assert!(copy_text(&native).is_none());
    }
}

#[test]
fn profile_draft_resolves_at_click_and_expires_on_account_guild_or_registration_change() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    state::reset();
    let ready = r#"{"user":{"id":"123"},"guilds":[{"id":"125000000000000002"}]}"#;
    state::ingest("READY", ready);
    let guild = 125000000000000002;
    let owner = "ProfileCapture";
    let instance = "125000000000000001";
    let register = |instance| {
        extensions::register(owner, SLOT, "", "save", json!({"label":"Save", "instance":instance})).unwrap();
    };
    register(instance);
    let button = |guild| {
        let panel = Arc::new(Panel {
            account: state::profile_session(guild).unwrap(),
            guild,
            original: ["Original".into(), "old".into(), "bio".into()],
            scope: None,
        });
        let button = Button {
            panel: Arc::clone(&panel),
            key: (owner.into(), "save".into(), instance.into()),
            field: None,
        };
        (panel, button)
    };
    let (_server_view, server) = button(Some(guild));
    let (_main_view, main) = button(None);
    let read = |user, scope, original: &Text| {
        assert_eq!(user, 123);
        assert_eq!(original[0], "Original");
        let name = if scope == Some(guild) { "Nickname" } else { "Name" };
        Some([name.into(), String::new(), "edited".into()])
    };
    // The hosted render node can be gone before the first click. Only
    // the displayed control owns the originals after that point.
    let (view, visible) = button(None);
    let retired = Arc::downgrade(&view);
    drop(view);
    assert!(visible.action(read).unwrap().target().is_some());
    drop(visible);
    assert!(retired.upgrade().is_none());
    let (_, _, data) = server.action(read).unwrap().target().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&data).unwrap(),
        json!({"userId":"123", "guildId":guild.to_string(), "displayName":"Nickname", "pronouns":"", "bio":"edited"})
    );
    let queued = server.action(read).unwrap();
    state::ingest("GUILD_DELETE", r#"{"id":"125000000000000002"}"#);
    assert!(queued.target().is_none());
    assert!(server.action(|_, _, _| unreachable!()).is_none());
    let queued = main.action(read).unwrap();
    register("125000000000000003");
    assert!(queued.target().is_none());
    assert!(main.action(|_, _, _| unreachable!()).is_none());
    register(instance);
    let queued = main.action(read).unwrap();
    state::ingest("READY", r#"{"user":{"id":"456"},"guilds":[]}"#);
    state::ingest("READY", ready);
    assert!(queued.target().is_none());
    assert!(main.action(|_, _, _| unreachable!()).is_none());
    let (_current_view, current) = button(None);
    let queued = current.action(read).unwrap();
    extensions::clear_owner(owner);
    assert!(queued.target().is_none());
    state::reset();
}
