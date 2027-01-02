// Cached Discord user settings populated from Gateway READY / USER_SETTINGS_UPDATE
// / USER_SETTINGS_PROTO_UPDATE, mirroring original Equicord's @api/UserSettings.

mod folders;
pub(super) mod proto;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use serde_json::{Map, Value, json};

use crate::api::RequestScope;
use crate::api::local_net::base64_encode;
use crate::api::rest;
use crate::bridge::b64_decode;

#[derive(Default)]
struct UserSettingsState {
    account: Option<Box<str>>,
    settings: Map<String, Value>,
    proto: Option<String>,
    folders: OnceLock<folders::Folders>,
    folder_load: Option<u64>,
    folder_revision: u64,
    folder_group_revision: u64,
    folder_version_floor: u32,
    folder_basis: Option<FolderBasis>,
    // A settings PATCH replaces one complete group.
    pending_groups: BTreeMap<String, u64>,
}

#[derive(Clone)]
struct FolderBasis {
    version: u32,
    group: Vec<u8>,
}

impl FolderBasis {
    fn read(bytes: &[u8]) -> Option<Self> {
        let version = proto::data_version(bytes).filter(|version| *version != 0)?;
        let group = proto::group_bytes(bytes, "guildFolders").filter(|group| !group.is_empty())?;
        Some(Self { version, group })
    }
}

impl UserSettingsState {
    fn invalidate_folder_basis(&mut self) {
        self.folder_revision += 1;
        self.folder_basis = None;
    }

    fn install_folder_basis(&mut self, basis: Option<FolderBasis>) {
        self.invalidate_folder_basis();
        if let Some(basis) = basis.filter(|basis| basis.version >= self.folder_version_floor) {
            self.folder_version_floor = basis.version;
            self.folder_basis = Some(basis);
        }
    }

    fn ingest_proto(&mut self, encoded: &str, partial: bool) {
        let incoming = b64_decode(encoded);
        let version = proto::data_version(&incoming);
        let folder_group = proto::group_bytes(&incoming, "guildFolders");
        if version.is_some_and(|version| version < self.folder_version_floor) {
            // An older type-1 snapshot may arrive after a REST result.
            return;
        }
        if !partial || folder_group.as_ref().is_none_or(|group| !group.is_empty()) {
            self.folder_group_revision += 1;
            self.install_folder_basis(FolderBasis::read(&incoming));
        } else if version.is_some_and(|version| self.folder_basis.as_ref().is_none_or(|basis| basis.version != version))
        {
            self.invalidate_folder_basis();
        }
        if let Some(version) = version {
            self.folder_version_floor = self.folder_version_floor.max(version);
        }
        let merged = partial
            .then(|| proto::merge(&b64_decode(self.proto.as_deref().unwrap_or_default()), &incoming))
            .flatten();
        self.proto = Some(merged.map_or_else(|| encoded.to_owned(), |bytes| base64_encode(&bytes)));
    }

    fn patch_legacy(&mut self, patch: &Map<String, Value>) {
        if LEGACY_FOLDER_KEYS.iter().any(|key| {
            patch
                .get(*key)
                .is_some_and(|value| self.settings.get(*key) != Some(value))
        }) {
            self.invalidate_folder_basis();
        }
        self.settings.extend(patch.clone());
    }
}

static STATE: RwLock<Option<UserSettingsState>> = RwLock::new(None);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(0);
pub(crate) const PROTO_ROUTE: &str = "/users/@me/settings-proto/1";
const MAX_PROTO_SIZE: usize = 5 * 1024 * 1024;
const LEGACY_FOLDER_KEYS: [&str; 2] = ["guild_folders", "guild_positions"];

fn with_mut(f: impl FnOnce(&mut UserSettingsState)) {
    if let Ok(mut guard) = STATE.write() {
        let state = guard.get_or_insert_with(UserSettingsState::default);
        state.folders.take();
        f(state);
    }
}

pub fn ingest(event: &str, data: &Value) {
    match event {
        "READY" => {
            with_mut(|s| {
                // A reconnect may omit either settings payload. Reuse it only
                // while the account stays the same.
                if let Some(id) = data["user"]["id"].as_str()
                    && s.account.as_deref() != Some(id)
                {
                    if s.account.is_some() {
                        *s = UserSettingsState::default();
                    }
                    s.account = Some(id.into());
                }
                if let Some(obj) = data.get("user_settings").and_then(Value::as_object) {
                    if LEGACY_FOLDER_KEYS
                        .iter()
                        .any(|key| s.settings.get(*key) != obj.get(*key))
                    {
                        s.invalidate_folder_basis();
                    }
                    s.settings = obj.clone();
                }
                if let Some(proto) = data.get("user_settings_proto").and_then(Value::as_str) {
                    s.ingest_proto(proto, false);
                }
            });
        }
        "USER_SETTINGS_UPDATE" => {
            if let Some(obj) = data.as_object() {
                with_mut(|s| s.patch_legacy(obj));
            }
        }
        "USER_SETTINGS_PROTO_UPDATE" => {
            let settings = data.get("settings").unwrap_or(data);
            if settings.get("type").and_then(Value::as_u64).is_some_and(|t| t != 1) {
                return;
            }
            if let Some(proto) = settings.get("proto").and_then(Value::as_str) {
                with_mut(|s| s.ingest_proto(proto, data["partial"] == true));
            }
        }
        _ => {}
    }
}

pub fn apply_local_patch(patch: &Value) {
    if let Some(obj) = patch.as_object() {
        with_mut(|s| s.patch_legacy(obj));
    }
}

pub fn get(key: &str) -> Value {
    STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.settings.get(key).cloned()))
        .unwrap_or(Value::Null)
}

pub fn get_all() -> Value {
    let map = STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|s| s.settings.clone()))
        .unwrap_or_default();
    Value::Object(map)
}

pub fn get_proto() -> Value {
    STATE
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|s| s.proto.clone()))
        .map(Value::String)
        .unwrap_or(Value::Null)
}

pub fn definitions() -> Value {
    Value::Array(proto::list())
}

pub(crate) use folders::{folder_color, guild_folders};

pub fn get_setting(group: &str, name: &str) -> Value {
    let proto = get_proto();
    proto::get(&b64_decode(proto.as_str().unwrap_or_default()), group, name).unwrap_or_default()
}

fn legacy_folder_settings(settings: &Map<String, Value>) -> Value {
    Value::Object(
        LEGACY_FOLDER_KEYS
            .into_iter()
            .filter_map(|key| settings.get(key).map(|value| (key.to_owned(), value.clone())))
            .collect(),
    )
}

pub(crate) fn update_snapshot(group: &str, name: &str, folder_rows: bool) -> Value {
    let Ok(guard) = STATE.read() else { return Value::Null };
    let Some(state) = guard.as_ref() else {
        return Value::Null;
    };
    if state.pending_groups.contains_key(group) {
        return json!({ "error": format!("A {group} settings update is already in progress") });
    }
    let proto = b64_decode(state.proto.as_deref().unwrap_or_default());
    let raw_group = proto::group_bytes(&proto, group).unwrap_or_default();
    let value = if folder_rows {
        folders::rows(state).clone()
    } else {
        proto::get(&proto, group, name).unwrap_or_default()
    };
    let mut expected = json!({ "account": state.account, "group": base64_encode(&raw_group) });
    if folder_rows {
        expected["legacyFolders"] = legacy_folder_settings(&state.settings);
        expected["folderRevision"] = json!(state.folder_revision);
    }
    json!({ "value": value, "expected": expected })
}

struct FolderLoad {
    id: u64,
    account: Box<str>,
    previous: Option<String>,
    revision: u64,
    refresh: bool,
}

fn begin_folder_load(scope: &RequestScope, refresh: bool) -> Option<FolderLoad> {
    let mut guard = STATE.write().ok()?;
    let state = guard.as_mut()?;
    if !scope.active() || state.folder_load.is_some() || state.pending_groups.contains_key("guildFolders") {
        return None;
    }
    let account = state.account.clone()?;
    let previous = state.proto.as_ref();
    if !refresh
        && previous.is_some_and(|data| {
            proto::group_bytes(&b64_decode(data), "guildFolders").is_some_and(|group| !group.is_empty())
        })
    {
        return None;
    }
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    state.folder_load = Some(id);
    Some(FolderLoad {
        id,
        account,
        previous: previous.cloned(),
        revision: state.folder_revision,
        refresh,
    })
}

impl FolderLoad {
    fn finish(self, scope: &RequestScope, result: Result<rest::Response, String>) -> Result<(), String> {
        let next = result.and_then(|response| self.decode(response));
        let mut guard = STATE.write().map_err(|_| "User settings are not available")?;
        let state = guard.as_mut().ok_or("User settings are not available")?;
        if state.folder_load != Some(self.id) {
            return Err(FOLDER_REFRESH_STALE.into());
        }
        state.folder_load = None;
        if !scope.active()
            || state.account.as_deref() != Some(self.account.as_ref())
            || state.proto != self.previous
            || state.folder_revision != self.revision
        {
            return Err(FOLDER_REFRESH_STALE.into());
        }
        let (encoded, basis) = next?;
        if self.refresh && basis.is_none() {
            return Err("Discord's server folder snapshot did not include a usable data version".into());
        }
        if basis
            .as_ref()
            .is_some_and(|basis| basis.version < state.folder_version_floor)
        {
            return Err("Discord returned an older server folder snapshot".into());
        }
        state.proto = Some(encoded);
        state.folder_group_revision += 1;
        state.install_folder_basis(basis);
        state.folders.take();
        Ok(())
    }

    fn decode(&self, response: rest::Response) -> Result<(String, Option<FolderBasis>), String> {
        if !(200..300).contains(&response.status) {
            return Err(format!("request failed with status {}", response.status));
        }
        if response.text.len() > MAX_PROTO_SIZE * 2 {
            return Err("User settings response is too large".into());
        }
        let data: Value = serde_json::from_str(&response.text).map_err(|_| "Invalid user settings response")?;
        let encoded = data["settings"]
            .as_str()
            .filter(|data| data.len() <= MAX_PROTO_SIZE)
            .ok_or("Invalid user settings response")?;
        let bytes = b64_decode(encoded);
        if base64_encode(&bytes) != encoded {
            return Err("Invalid user settings encoding".into());
        }
        let group = proto::group_bytes(&bytes, "guildFolders")
            .filter(|group| !group.is_empty())
            .ok_or("The user settings response did not include server folders")?;
        let basis = FolderBasis::read(&bytes);
        let Some(previous) = &self.previous else {
            return Ok((encoded.to_owned(), basis));
        };
        let previous = b64_decode(previous);
        proto::group_bytes(&previous, "guildFolders").ok_or("Invalid cached user settings")?;
        let merged = proto::merge(&previous, &group).ok_or("Invalid server folder settings")?;
        Ok((base64_encode(&merged), basis))
    }
}

fn empty_response() -> rest::Response {
    rest::Response {
        status: 204,
        headers: BTreeMap::new(),
        text: String::new(),
        bytes: Vec::new(),
    }
}

pub(crate) fn load_guild_folders(
    scope: RequestScope,
    done: impl FnOnce(Result<rest::Response, String>) + Send + 'static,
) {
    load_folder_snapshot(scope, false, move |result| done(result.map(|()| empty_response())));
}

fn load_folder_snapshot(scope: RequestScope, refresh: bool, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let Some(load) = begin_folder_load(&scope, refresh) else {
        return if refresh {
            done(Err("Server folders could not be refreshed".into()))
        } else {
            done(Ok(()))
        };
    };
    let request = json!({"method": "GET", "path": PROTO_ROUTE});
    rest::send_scoped(&request.to_string(), scope.clone(), move |response| {
        let result = load.finish(&scope, response);
        if !refresh && result.as_ref().err().is_some_and(|error| error == FOLDER_REFRESH_STALE) {
            return done(Ok(()));
        }
        done(result);
    });
}

const FOLDER_REFRESH_STALE: &str = "The server folder refresh is no longer current";
pub(crate) const FOLDER_SETTINGS_STALE: &str = "Server folder settings need to be refreshed";
const FOLDER_CONFLICT: &str = "Server folder settings changed before Discord applied the update";
const FOLDER_UNCONFIRMED: &str = "Discord's server folder update could not be confirmed";

pub(crate) fn refresh_folder_settings(
    scope: RequestScope,
    done: impl FnOnce(Result<rest::Response, String>) + Send + 'static,
) {
    load_folder_snapshot(scope, true, move |result| {
        done(result.and(Err(
            "Server folder settings were refreshed. Review them and try again.".into(),
        )));
    });
}

pub(crate) struct SettingUpdate {
    id: u64,
    group: String,
    applied: Vec<u8>,
    previous: Vec<u8>,
    folder_basis: Option<FolderBasis>,
    folder_revision: u64,
    folder_group_revision: u64,
}

pub(crate) fn begin_update(
    scope: &RequestScope,
    group: &str,
    name: &str,
    value: &Value,
    expected: Option<&Value>,
) -> Result<SettingUpdate, String> {
    let unavailable = || "User settings are not loaded yet".to_owned();
    let mut guard = STATE.write().map_err(|_| unavailable())?;
    if !scope.active() {
        return Err("The settings update was cancelled".into());
    }
    let state = guard.as_mut().ok_or_else(unavailable)?;
    if state.pending_groups.contains_key(group) {
        return Err(format!("A {group} settings update is already in progress"));
    }
    let bytes = b64_decode(state.proto.as_deref().unwrap_or_default());
    if group != "guildFolders" && state.proto.is_none() {
        return Err(unavailable());
    }
    let unknown = || format!("Unknown user setting {group}.{name}");
    let previous = proto::group_bytes(&bytes, group).ok_or_else(unknown)?;
    if let Some(expected) = expected
        && (state.account.as_deref() != expected["account"].as_str()
            || expected["group"]
                .as_str()
                .is_none_or(|group| b64_decode(group) != previous)
            || expected
                .get("folderRevision")
                .is_some_and(|revision| revision.as_u64() != Some(state.folder_revision))
            || expected
                .get("legacyFolders")
                .is_some_and(|legacy| *legacy != legacy_folder_settings(&state.settings)))
    {
        return Err(format!("The {group} settings changed before the update"));
    }
    if group == "guildFolders" && name == "folders" && !proto::folder_rows_match_schema(&previous) {
        return Err("Server folders contain fields this client cannot safely edit".into());
    }
    let folder_basis = if group == "guildFolders" {
        if state.account.is_none() {
            return Err(unavailable());
        }
        if state.folder_load.is_some() {
            return Err("Server folder settings are being loaded".into());
        }
        let basis = state
            .folder_basis
            .as_ref()
            .filter(|basis| basis.group == previous)
            .ok_or(FOLDER_SETTINGS_STALE)?;
        Some(basis.clone())
    } else {
        None
    };
    let (next, applied) = proto::set(&bytes, group, name, value).ok_or_else(unknown)?;
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    state.pending_groups.insert(group.to_owned(), id);
    state.proto = Some(base64_encode(&next));
    state.folders.take();
    Ok(SettingUpdate {
        id,
        group: group.to_owned(),
        applied,
        previous,
        folder_basis,
        folder_revision: state.folder_revision,
        folder_group_revision: state.folder_group_revision,
    })
}

impl SettingUpdate {
    pub(crate) fn patch(&self) -> String {
        base64_encode(&self.applied)
    }

    pub(crate) fn request_body(&self) -> Value {
        let mut body = json!({"settings": self.patch()});
        if let Some(basis) = &self.folder_basis {
            body["required_data_version"] = json!(basis.version);
        }
        body
    }

    pub(crate) fn finish_request(
        self,
        scope: RequestScope,
        result: Result<rest::Response, String>,
        done: impl FnOnce(Result<rest::Response, String>) + Send + 'static,
    ) {
        let Some(basis) = self.folder_basis.as_ref() else {
            self.finish(
                result
                    .as_ref()
                    .is_ok_and(|response| (200..300).contains(&response.status)),
            );
            return done(result);
        };
        let version = basis.version;
        let no_change = self.previous == self.applied;
        let applied = self.applied.clone();

        let (result, refresh) = match result {
            Ok(response) if (200..300).contains(&response.status) => {
                let body = (response.text.len() <= MAX_PROTO_SIZE * 2)
                    .then(|| serde_json::from_str::<Value>(&response.text).ok())
                    .flatten();
                match body.as_ref().and_then(Value::as_object) {
                    Some(body) if body.get("out_of_date") == Some(&Value::Bool(true)) => {
                        (Err(FOLDER_CONFLICT.into()), true)
                    }
                    Some(body) if body.get("out_of_date").is_none_or(|flag| flag.as_bool() == Some(false)) => {
                        (Ok(response), true)
                    }
                    _ => (Err(FOLDER_UNCONFIRMED.into()), true),
                }
            }
            Ok(response) if (400..500).contains(&response.status) && ![408, 409, 412].contains(&response.status) => {
                (Ok(response), false)
            }
            other => (other, true),
        };

        let current = self.clear_folder_update(refresh);
        if !scope.active() || !current {
            return done(Err("The server folder update is no longer current".into()));
        }
        if !refresh {
            return done(result);
        }
        load_folder_snapshot(scope.clone(), true, move |refreshed| {
            done(result.and_then(|response| {
                refreshed?;
                if !(200..300).contains(&response.status) {
                    return Ok(response);
                }
                let guard = STATE.read().map_err(|_| FOLDER_UNCONFIRMED)?;
                let matches = guard
                    .as_ref()
                    .and_then(|state| state.folder_basis.as_ref())
                    .is_some_and(|basis| {
                        (basis.version > version || (no_change && basis.version == version)) && basis.group == applied
                    });
                if scope.active() && matches {
                    Ok(response)
                } else {
                    Err(FOLDER_UNCONFIRMED.into())
                }
            }));
        });
    }

    fn clear_folder_update(self, refresh: bool) -> bool {
        let Ok(mut guard) = STATE.write() else { return false };
        let Some(state) = guard.as_mut() else { return false };
        if state.pending_groups.get(&self.group) != Some(&self.id) {
            return false;
        }
        state.pending_groups.remove(&self.group);
        if refresh && state.folder_revision == self.folder_revision {
            state.invalidate_folder_basis();
        }
        if state.folder_group_revision == self.folder_group_revision {
            self.rollback(state);
        }
        true
    }

    fn rollback(&self, state: &mut UserSettingsState) {
        let Some(proto) = state.proto.as_deref() else { return };
        if let Some(restored) = proto::restore_group(&b64_decode(proto), &self.group, &self.applied, &self.previous) {
            state.proto = Some(base64_encode(&restored));
            state.folders.take();
        }
    }

    fn finish(self, accepted: bool) {
        let Ok(mut guard) = STATE.write() else { return };
        let Some(state) = guard.as_mut() else { return };
        if state.pending_groups.get(&self.group) != Some(&self.id) {
            return;
        }
        state.pending_groups.remove(&self.group);
        if !accepted {
            self.rollback(state);
        }
    }
}

#[cfg(test)]
pub fn update_setting(group: &str, name: &str, value: &Value) -> Value {
    match begin_update(&RequestScope::account(), group, name, value, None) {
        Ok(update) => {
            let patch = update.patch();
            update.finish(true);
            json!({ "settings": patch })
        }
        Err(error) => json!({ "error": error }),
    }
}

#[cfg(test)]
pub fn reset() {
    if let Ok(mut guard) = STATE.write() {
        *guard = None;
    }
}

#[cfg(test)]
pub(crate) fn folder_settings_response() -> rest::Response {
    let rows = json!([
        {"guildIds": ["10"]},
        {"id": {"value": "-7"}, "guildIds": ["20"], "name": {"value": "Work"}}
    ]);
    let (bytes, _) = proto::set(&[], "guildFolders", "folders", &rows).unwrap();
    let (bytes, _) = proto::set(&bytes, "guildFolders", "guildPositions", &json!(["20", "10"])).unwrap();
    let (bytes, _) = proto::set(&bytes, "versions", "dataVersion", &json!(7)).unwrap();
    folder_fixture_response(json!({"settings": base64_encode(&bytes)}))
}

#[cfg(test)]
pub(crate) fn folder_fixture_response(body: Value) -> rest::Response {
    rest::Response {
        status: 200,
        headers: BTreeMap::new(),
        text: body.to_string(),
        bytes: Vec::new(),
    }
}

#[cfg(test)]
pub(crate) fn folder_fixture_proto(rows: &Value) -> String {
    let (bytes, _) = proto::set(&[], "guildFolders", "folders", rows).unwrap();
    let (bytes, _) = proto::set(&bytes, "versions", "dataVersion", &json!(7)).unwrap();
    base64_encode(&bytes)
}

#[cfg(test)]
pub(crate) fn folder_fixture_rest(current: &mut String, request: &Value) -> rest::Response {
    assert_eq!(request["path"], PROTO_ROUTE);
    if request["method"] == "GET" {
        return folder_fixture_response(json!({"settings": current}));
    }
    assert_eq!(request["method"], "PATCH");
    let previous = b64_decode(current);
    let version = proto::data_version(&previous).unwrap();
    assert_eq!(request["body"]["required_data_version"], json!(version));
    let patch = b64_decode(request["body"]["settings"].as_str().unwrap());
    let version = if proto::group_bytes(&previous, "guildFolders") != proto::group_bytes(&patch, "guildFolders") {
        version + 1
    } else {
        version
    };
    let merged = proto::merge(&previous, &patch).unwrap();
    let (next, _) = proto::set(&merged, "versions", "dataVersion", &json!(version)).unwrap();
    *current = base64_encode(&next);
    folder_fixture_response(json!({}))
}

#[cfg(test)]
#[test]
fn folder_load_recovers_the_current_accounts_omitted_ready_settings_once() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    ingest("READY", &json!({"user": {"id": "1"}}));
    assert!(get_proto().is_null());
    assert!(guild_folders().is_null());

    let calls = std::sync::Arc::new(AtomicU64::new(0));
    let sent = calls.clone();
    rest::set_test_mock(Some(move |request: &Value| {
        assert_eq!(
            request,
            &json!({"method": "GET", "path": "/users/@me/settings-proto/1"})
        );
        assert!(begin_folder_load(&RequestScope::account(), false).is_none());
        sent.fetch_add(1, Ordering::Relaxed);
        Ok(folder_settings_response())
    }));
    load_guild_folders(RequestScope::account(), |result| {
        let response = result.unwrap();
        assert_eq!(response.status, 204);
        assert!(response.text.is_empty());
    });
    assert_eq!(
        guild_folders(),
        json!([{"guildIds": ["10"]}, {"folderId": "-7", "guildIds": ["20"], "name": "Work"}])
    );
    assert_eq!(get_setting("guildFolders", "guildPositions"), json!(["20", "10"]));
    load_guild_folders(RequestScope::account(), |result| assert!(result.is_ok()));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    rest::clear_test_mock();
    reset();
}

#[cfg(test)]
#[test]
fn folder_load_preserves_newer_gateway_settings_and_ignores_a_prior_account() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    ingest("READY", &json!({"user": {"id": "1"}}));
    rest::set_test_mock(Some(|_: &Value| {
        ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({"settings":{"type":1, "proto":"WgoKCAoGb25saW5l"}, "partial": true}),
        );
        Ok(folder_settings_response())
    }));
    load_guild_folders(RequestScope::account(), |result| assert!(result.is_ok()));
    assert_eq!(get_proto(), "WgoKCAoGb25saW5l");
    assert!(guild_folders().is_null());

    rest::set_test_mock(Some(|_: &Value| {
        ingest("READY", &json!({"user": {"id": "2"}}));
        Ok(folder_settings_response())
    }));
    load_guild_folders(RequestScope::account(), |result| assert!(result.is_ok()));
    assert!(get_proto().is_null());
    assert!(guild_folders().is_null());
    rest::clear_test_mock();
    reset();
}

#[cfg(test)]
#[test]
fn folder_load_keeps_membership_and_positions_updated_by_the_legacy_gateway() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    for (key, settings) in [
        ("guild_folders", json!({"guild_folders": [{"guild_ids": ["40"]}]})),
        ("guild_positions", json!({"guild_positions": ["40", "30"]})),
    ] {
        reset();
        ingest(
            "READY",
            &json!({"user": {"id": "1"}, "user_settings": {
                "guild_folders": [{"guild_ids": ["30"]}], "guild_positions": ["30"]
            }}),
        );
        let expected = settings[key].clone();
        rest::set_test_mock(Some(move |_: &Value| {
            ingest("USER_SETTINGS_UPDATE", &settings);
            Ok(folder_settings_response())
        }));
        load_guild_folders(RequestScope::account(), |result| assert!(result.is_ok()));
        assert!(get_proto().is_null());
        assert_eq!(get(key), expected);
    }
    rest::clear_test_mock();
    reset();
}

#[cfg(test)]
#[test]
fn folder_write_detects_legacy_changes_between_snapshot_and_send() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let response = folder_settings_response();
    let body: Value = serde_json::from_str(&response.text).unwrap();
    for (key, changed) in [
        ("guild_folders", json!([{"guild_ids":["20"]}])),
        ("guild_positions", json!(["10", "20"])),
    ] {
        reset();
        ingest(
            "READY",
            &json!({"user":{"id":"1"},"user_settings_proto":body["settings"]}),
        );
        let scope = RequestScope::account();
        let snapshot = update_snapshot("guildFolders", "folders", true);
        ingest("USER_SETTINGS_UPDATE", &json!({ key: changed }));
        assert_eq!(
            begin_update(&scope, "guildFolders", "folders", &json!([]), snapshot.get("expected"))
                .err()
                .as_deref(),
            Some("The guildFolders settings changed before the update")
        );
        assert_eq!(get_setting("guildFolders", "guildPositions"), json!(["20", "10"]));
        assert_eq!(get_proto(), body["settings"]);
    }
    reset();
}

#[cfg(test)]
#[test]
fn user_settings_partial_ready_cannot_reuse_another_accounts_folders_or_proto() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    ingest(
        "READY",
        &json!({
            "user": { "id": "1" },
            "user_settings": { "guild_folders": [{ "id": -4, "color": 123 }] },
            "user_settings_proto": "WgoKCAoGb25saW5l",
        }),
    );
    let folder = (-4i64) as u64;
    assert_eq!(folder_color(folder), Some(123));
    ingest("USER_SETTINGS_UPDATE", &json!({ "theme": "dark" }));
    ingest("READY", &json!({ "user": { "id": "1" } }));
    ingest("READY", &json!({}));
    assert_eq!(folder_color(folder), Some(123));
    assert_eq!(get("theme"), "dark");
    assert_eq!(get_proto(), "WgoKCAoGb25saW5l");
    ingest(
        "READY",
        &json!({ "user": { "id": "2" }, "user_settings": { "theme": "light" } }),
    );
    assert_eq!(folder_color(folder), None);
    assert_eq!(get("theme"), "light");
    assert_eq!(get_proto(), Value::Null);
    ingest(
        "READY",
        &json!({ "user": { "id": "3" }, "user_settings_proto": "CgIIAQ==" }),
    );
    assert_eq!(get("theme"), Value::Null);
    assert_eq!(get_proto(), "CgIIAQ==");
    reset();
}

#[cfg(test)]
#[test]
fn folder_write_uses_version_paired_with_hydration_even_when_the_cached_versions_group_is_older() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    let (other_settings, _) = proto::set(&[], "versions", "dataVersion", &json!(4)).unwrap();
    ingest(
        "READY",
        &json!({"user":{"id":"1"},"user_settings_proto":base64_encode(&other_settings)}),
    );
    let response = folder_settings_response();
    let mut server = serde_json::from_str::<Value>(&response.text).unwrap()["settings"]
        .as_str()
        .unwrap()
        .to_owned();
    rest::set_test_mock(Some(|request: &Value| {
        assert_eq!(request["method"], "GET");
        Ok(folder_settings_response())
    }));
    let scope = RequestScope::account();
    load_guild_folders(scope.clone(), |result| assert!(result.is_ok()));
    assert_eq!(get_setting("versions", "dataVersion"), 4);
    let update = begin_update(&scope, "guildFolders", "folders", &json!([]), None).unwrap();
    assert_eq!(update.request_body()["required_data_version"], 7);
    let simulated_reply = folder_fixture_rest(
        &mut server,
        &json!({
            "method": "PATCH", "path": PROTO_ROUTE, "body": update.request_body()
        }),
    );
    rest::set_test_mock(Some(move |request: &Value| {
        Ok(folder_fixture_rest(&mut server, request))
    }));
    update.finish_request(scope.clone(), Ok(simulated_reply), |result| assert!(result.is_ok()));
    rest::clear_test_mock();
    assert_eq!(guild_folders(), json!([]));
    assert_eq!(get_setting("guildFolders", "guildPositions"), json!(["20", "10"]));

    let next = begin_update(&scope, "guildFolders", "folders", &json!([]), None).unwrap();
    assert_eq!(next.request_body()["required_data_version"], 8);
    next.finish(false);
    let (_, version_only) = proto::set(&[], "versions", "dataVersion", &json!(9)).unwrap();
    ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({"settings":{"type":1,"proto":base64_encode(&version_only)},"partial":true}),
    );
    assert_eq!(
        begin_update(&scope, "guildFolders", "folders", &json!([]), None)
            .err()
            .as_deref(),
        Some(FOLDER_SETTINGS_STALE)
    );
    reset();
}

#[cfg(test)]
#[test]
fn folder_write_requires_a_version_and_rejects_a_refresh_older_than_the_gateway() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    let (without_version, _) = proto::set(&[], "guildFolders", "folders", &json!([])).unwrap();
    ingest(
        "READY",
        &json!({"user":{"id":"1"},"user_settings_proto":base64_encode(&without_version)}),
    );
    let scope = RequestScope::account();
    assert_eq!(guild_folders(), json!([]));
    assert_eq!(
        begin_update(&scope, "guildFolders", "folders", &json!([]), None)
            .err()
            .as_deref(),
        Some(FOLDER_SETTINGS_STALE)
    );
    let (versioned, _) = proto::set(&without_version, "versions", "dataVersion", &json!(9)).unwrap();
    ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({"settings":{"type":1,"proto":base64_encode(&versioned)}}),
    );
    let update = begin_update(&scope, "guildFolders", "folders", &json!([{"guildIds":["200"]}]), None).unwrap();
    let (gateway, _) = proto::set(&versioned, "guildFolders", "folders", &json!([{"guildIds":["300"]}])).unwrap();
    let (gateway, _) = proto::set(&gateway, "versions", "dataVersion", &json!(10)).unwrap();
    ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({"settings":{"type":1,"proto":base64_encode(&gateway)}}),
    );
    rest::set_test_mock(Some(|request: &Value| {
        assert_eq!(request["method"], "GET");
        Ok(folder_settings_response())
    }));
    update.finish_request(scope.clone(), Ok(folder_fixture_response(json!({}))), |result| {
        assert_eq!(
            result.err().as_deref(),
            Some("Discord returned an older server folder snapshot")
        );
    });
    rest::clear_test_mock();
    assert_eq!(guild_folders(), json!([{"guildIds":["300"]}]));
    assert_eq!(
        begin_update(&scope, "guildFolders", "folders", &json!([]), None)
            .unwrap()
            .request_body()["required_data_version"],
        10
    );
    reset();
}

#[cfg(test)]
#[test]
fn folder_conflict_response_rolls_back_only_the_pending_patch() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    let response = folder_settings_response();
    let body: Value = serde_json::from_str(&response.text).unwrap();
    ingest(
        "READY",
        &json!({"user":{"id":"1"},"user_settings_proto":body["settings"]}),
    );
    let scope = RequestScope::account();
    let update = begin_update(&scope, "guildFolders", "folders", &json!([]), None).unwrap();
    assert_eq!(guild_folders(), json!([]));
    let mut conflict = folder_settings_response();
    conflict.text = json!({"settings": body["settings"], "out_of_date": true}).to_string();
    assert_eq!(update.request_body()["required_data_version"], 7);
    rest::set_test_mock(Some(|request: &Value| {
        assert_eq!(request, &json!({"method": "GET", "path": PROTO_ROUTE}));
        Ok(folder_settings_response())
    }));
    update.finish_request(scope.clone(), Ok(conflict), |result| {
        assert_eq!(result.err().as_deref(), Some(FOLDER_CONFLICT));
    });
    rest::clear_test_mock();
    assert_eq!(guild_folders()[1]["name"], "Work");
    assert!(begin_update(&scope, "guildFolders", "folders", &json!([]), None).is_ok());
    reset();
}

#[cfg(test)]
#[test]
fn folder_write_refuses_to_discard_unknown_fields_inside_rows() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    for extension in [vec![0x28, 0x01], vec![0x1a, 0x04, 0x0a, 0x00, 0x10, 0x01]] {
        let mut group = Vec::new();
        let mut raw = Vec::new();
        proto::put_len(&mut group, 1, &extension);
        proto::put_len(&mut raw, 14, &group);
        let encoded = base64_encode(&raw);
        ingest("READY", &json!({"user":{"id":"1"},"user_settings_proto":encoded}));
        assert_eq!(guild_folders(), json!([{"guildIds":[]}]));
        assert_eq!(
            begin_update(&RequestScope::account(), "guildFolders", "folders", &json!([]), None)
                .err()
                .as_deref(),
            Some("Server folders contain fields this client cannot safely edit")
        );
        assert_eq!(get_proto(), encoded);
    }
    reset();
}

#[cfg(test)]
#[test]
fn pending_writes_exclude_other_consumers_and_rollback_only_their_own_group() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    reset();
    let initial = folder_fixture_proto(&json!([]));
    ingest("READY", &json!({"user": {"id": "1"}, "user_settings_proto": initial}));
    let rename = |scope: &RequestScope, name| {
        begin_update(
            scope,
            "guildFolders",
            "folders",
            &json!([{"id":{"value":"-7"},"name":{"value":name},"guildIds":["20"]}]),
            None,
        )
    };
    let first_owner = std::sync::Arc::new(());
    let second_owner = std::sync::Arc::new(());
    let first_scope = RequestScope::plugin(&first_owner);
    let second_scope = RequestScope::plugin(&second_owner);
    let snapshot = update_snapshot("guildFolders", "folders", true);
    let first = rename(&first_scope, "First").unwrap();
    assert_eq!(
        rename(&second_scope, "Second").err().as_deref(),
        Some("A guildFolders settings update is already in progress")
    );
    assert_eq!(
        update_snapshot("guildFolders", "folders", true)["error"],
        "A guildFolders settings update is already in progress"
    );
    assert_eq!(guild_folders()[0]["name"], "First");
    assert!(update_setting("localization", "locale", &json!("es-ES"))["error"].is_null());
    drop(first_owner);
    first.finish(false);
    assert_eq!(guild_folders(), json!([]));
    assert_eq!(get_setting("localization", "locale"), "es-ES");
    let second = rename(&second_scope, "Second").unwrap();
    let mut server = initial.clone();
    let second_response = folder_fixture_rest(
        &mut server,
        &json!({
            "method": "PATCH", "path": PROTO_ROUTE, "body": second.request_body()
        }),
    );
    rest::set_test_mock(Some(move |request: &Value| {
        Ok(folder_fixture_rest(&mut server, request))
    }));
    second.finish_request(second_scope.clone(), Ok(second_response), |result| {
        assert!(result.is_ok())
    });
    rest::clear_test_mock();
    assert_eq!(get_setting("localization", "locale"), "es-ES");
    assert_eq!(guild_folders()[0]["name"], "Second");
    assert_eq!(
        begin_update(
            &second_scope,
            "guildFolders",
            "folders",
            &json!([]),
            snapshot.get("expected"),
        )
        .err()
        .as_deref(),
        Some("The guildFolders settings changed before the update")
    );

    let previous_account = rename(&second_scope, "Old Account").unwrap();
    ingest("READY", &json!({"user": {"id": "2"}, "user_settings_proto": initial}));
    let current_account = rename(&second_scope, "Current Account").unwrap();
    previous_account.finish(false);
    assert_eq!(guild_folders()[0]["name"], "Current Account");
    current_account.finish(false);
    assert_eq!(guild_folders(), json!([]));

    let replaced = rename(&second_scope, "Optimistic").unwrap();
    let proto = get_proto();
    let (_, patch) = proto::set(
        &b64_decode(proto.as_str().unwrap()),
        "guildFolders",
        "folders",
        &json!([{"id":{"value":"-7"},"name":{"value":"Gateway"},"guildIds":["20"]}]),
    )
    .unwrap();
    ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({"settings":{"type": 1, "proto": base64_encode(&patch)}, "partial": true}),
    );
    let mut rejection = folder_fixture_response(json!({}));
    rejection.status = 429;
    replaced.finish_request(second_scope, Ok(rejection), |result| {
        assert_eq!(result.unwrap().status, 429)
    });
    assert_eq!(guild_folders()[0]["name"], "Gateway");
    reset();
}

pub fn fill_proto(account: Option<&str>, result: Result<String, String>) -> Result<bool, String> {
    let mut guard = STATE.write().map_err(|_| "User settings are unavailable")?;
    let state = guard.get_or_insert_with(UserSettingsState::default);
    if state.account.as_deref() != account {
        return Err("Account changed".to_owned());
    }
    if state.proto.as_ref().is_some_and(|proto| !proto.is_empty()) {
        return Ok(false);
    }
    state.ingest_proto(&result?, false);
    state.folders.take();
    Ok(true)
}
pub fn update_group(group: &str, fields: &Value) -> Value {
    let Some(fields) = fields.as_object().filter(|map| !map.is_empty()) else {
        return json!({ "error": "No settings to update" });
    };
    let mut result = json!({ "error": "User settings are not loaded yet" });
    with_mut(|s| {
        if group == "guildFolders" || s.pending_groups.contains_key(group) {
            result = json!({"error":"Use the folder API or wait for the pending update"});
            return;
        }
        let Some(proto) = &s.proto else { return };
        let mut next = b64_decode(proto);
        let mut patch = Vec::new();
        for (name, value) in fields {
            let Some(encoded) = proto::set(&next, group, name, value) else {
                result = json!({ "error": format!("Unknown user setting {group}.{name}") });
                return;
            };
            (next, patch) = encoded;
        }
        result = json!({ "settings": base64_encode(&patch) });
        s.proto = Some(base64_encode(&next));
    });
    result
}
