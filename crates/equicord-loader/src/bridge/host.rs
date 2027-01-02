use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Task, b64_decode, b64_encode};
use crate::api::{RequestScope, gateway, rest, settings_model};
use crate::plugin_api::{audio_player, commands, images, message_accessories, settings as settings_api};
use crate::{home, log, plugins};

const MOST_AUDIO_OPS: usize = 4096;

pub struct NetworkReply {
    pub(super) file: bool,
    scope: RequestScope,
    plugin: String,
    id: u32,
    json: String,
}

impl NetworkReply {
    // The response may have been queued before unload or an account switch.
    // An empty payload retires the old JS promise without running callbacks.
    pub(super) fn deliver(self) -> Option<(String, u32, String)> {
        if !self.scope.owner_alive() {
            return None;
        }
        let json = if self.scope.active() { self.json } else { String::new() };
        Some((self.plugin, self.id, json))
    }
}

pub(super) struct MessageReply(Option<NetworkReply>);

impl MessageReply {
    pub(super) fn take(&mut self, owner: &str) -> Option<(u32, String)> {
        if self.0.as_ref()?.plugin != owner {
            return None;
        }
        let (_, id, json) = self.0.take()?.deliver()?;
        Some((id, json))
    }
}

impl Drop for MessageReply {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            super::send(Task::NetworkReply(reply));
        }
    }
}

#[derive(Default)]
struct RequestOwner {
    lease: Arc<()>,
    stop: Option<RequestScope>,
}

type AudioRequest = (String, u32, audio_player::Op, RequestScope);

#[derive(Default)]
pub(super) struct Shared {
    user_settings_waiters: Mutex<SettingsWaiters>,
    pub message_replies: Mutex<Option<std::sync::mpsc::Sender<MessageReply>>>,
    pub owner: gateway::Owner,
    next_timer: AtomicU32,
    next_request: AtomicU32,
    request_owners: Mutex<HashMap<String, RequestOwner>>,
    pub timers: Mutex<BTreeMap<(Instant, u32), String>>,
    #[allow(clippy::type_complexity)]
    pub subscriptions: Mutex<HashMap<(String, String), (u64, Vec<String>)>>,
    pub settings: Mutex<HashMap<String, Value>>,
    pub audio: Mutex<VecDeque<AudioRequest>>,
    pub running: Mutex<HashSet<String>>,
    pub scripted: Mutex<HashSet<String>>,
}

#[cfg(not(feature = "quickjs"))]
pub(super) const METHODS: &[&str] = &[
    "host.audioNames",
    "host.audioOp",
    "host.audioType",
    "host.badgeOp",
    "host.callNative",
    "host.clearTimer",
    "host.cloudRequest",
    "host.dataStoreOp",
    "host.defineSettings",
    "host.dispatchLocal",
    "host.extensionOp",
    "host.fetch",
    "host.frecencyOp",
    "host.gatewayOpName",
    "host.generateId",
    "host.getSetting",
    "host.getUser",
    "host.jumpToMessageAsync",
    #[cfg(all(windows, target_arch = "x86_64"))]
    "host.voiceAudioDeviceRequest",
    "host.iconNames",
    "host.image",
    "host.listCommands",
    "host.localSocketOp",
    "host.log",
    "host.memberDecoratorOp",
    "host.modalOp",
    "host.natives",
    "host.noticeOp",
    "host.notificationOp",
    "host.overlay",
    "host.pickFile",
    "host.pickFiles",
    "host.pluginInfo",
    "host.publishSurfaceProps",
    "host.readStorage",
    "host.readUpload",
    "host.registerCommand",
    "host.releaseUpload",
    "host.removeSurfaceProvider",
    "host.request",
    "host.requestId",
    "host.requestSurfaceRefresh",
    "host.restartTimer",
    "host.saveBytes",
    "host.analyzeVoiceMessage",
    #[cfg(windows)]
    "host.prepareVoicePreview",
    "host.stageAttachment",
    "host.saveFile",
    "host.sendBotMessage",
    "host.sendGateway",
    "host.setSetting",
    "host.setTimer",
    "host.settingsOp",
    "host.settingsTab",
    "host.soundpackMap",
    "host.soundpacks",
    "host.storeQuery",
    "host.styleOp",
    "host.subscribe",
    "host.surfaceClassesAvailable",
    "host.surfaceData",
    "host.syncOp",
    "host.takeCommandArgs",
    "host.takeUploadChunk",
    "host.unregisterCommand",
    "host.unsubscribe",
    "host.updateMessage",
    "host.userSettingsOp",
    "host.writeStorage",
    "host.zip",
];

// Sensitive calls require explicit grants for user/dev plugins; built-in plugins get them by default.
#[cfg(not(feature = "quickjs"))]
const SENSITIVE: &[&str] = &[
    "host.request",
    "host.jumpToMessageAsync",
    #[cfg(all(windows, target_arch = "x86_64"))]
    "host.voiceAudioDeviceRequest",
    "host.fetch",
    "host.cloudRequest",
    "host.sendGateway",
    "host.pickFile",
    "host.pickFiles",
    "host.saveFile",
    "host.saveBytes",
    "host.analyzeVoiceMessage",
    #[cfg(windows)]
    "host.prepareVoicePreview",
    "host.stageAttachment",
    "host.readUpload",
    "host.takeUploadChunk",
    "host.localSocketOp",
    "host.callNative",
];

#[cfg(not(feature = "quickjs"))]
pub(super) fn grants_for(owner: &str, userplugin: bool) -> Vec<&'static str> {
    settings_model::with_read(|all| {
        let allow_all = all.get(&format!("stardust.grants.{owner}.*")).and_then(Value::as_bool);
        METHODS
            .iter()
            .copied()
            .filter(|method| {
                let default = if userplugin {
                    allow_all.unwrap_or(!SENSITIVE.contains(method))
                } else {
                    allow_all.unwrap_or(true)
                };
                all.get(&format!("stardust.grants.{owner}.{method}"))
                    .and_then(Value::as_bool)
                    .unwrap_or(default)
            })
            .collect()
    })
}

fn fits_pending(def: &Value, value: &Value) -> bool {
    if def["component"] == true {
        return !def["default"].is_null() && value.to_string().len() <= settings_model::TEXT_LIMIT;
    }
    if def["custom"] == true {
        return value.to_string().len() <= settings_model::TEXT_LIMIT;
    }
    let choices = def["choices"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if !choices.is_empty() && def["marks"] != true {
        return choices.iter().any(|choice| {
            let expected = &choice["value"];
            match (expected.as_f64(), value.as_f64()) {
                (Some(a), Some(b)) => a == b,
                _ => expected == value,
            }
        });
    }
    match (&def["default"], value) {
        (Value::Bool(_), Value::Bool(_)) => true,
        (Value::Number(_), Value::Number(_)) => true,
        (Value::String(_), Value::String(text)) => text.len() <= settings_model::TEXT_LIMIT,
        _ => false,
    }
}

pub(super) fn fits(shared: &Shared, owner: &str, full_key: &str, raw_key: &str, value: &Value) -> bool {
    let declared = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == owner)
        .and_then(|plugin| plugin.settings.iter().find(|setting| setting.key == full_key));
    if let Some(setting) = declared {
        return setting.accepts(value);
    }
    if let Some(pending) = shared
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(owner)
        .and_then(Value::as_array)
        .and_then(|defs| defs.iter().find(|def| def["key"].as_str() == Some(raw_key)))
    {
        return fits_pending(pending, value);
    }
    match value {
        Value::Bool(_) | Value::Number(_) => true,
        Value::String(text) => text.len() <= settings_model::TEXT_LIMIT,
        Value::Array(_) | Value::Object(_) => value.to_string().len() <= settings_model::TEXT_LIMIT,
        Value::Null => false,
    }
}

fn storage_path(name: &str) -> PathBuf {
    if name == "MessageLogger" {
        return plugins::message_logger::archive();
    }
    home().join("plugins-data").join(format!("{name}.json"))
}

pub(super) fn surface_classes_available(surface: Option<String>) -> bool {
    crate::plugin_api::surface_classes::available(surface)
}

pub(super) fn surface_data(surface: &str) -> String {
    serde_json::to_string(&crate::plugin_api::surface_classes::data(surface)).unwrap_or_default()
}

pub(super) fn publish_surface_props(owner: &str, surface: &str, provider: u32, json: &str) -> Option<String> {
    crate::plugin_api::surface_classes::publish(owner, surface, provider, json).err()
}

pub(super) fn remove_surface_provider(owner: &str, surface: &str, provider: u32) {
    crate::plugin_api::surface_classes::remove(owner, surface, provider);
}

pub(super) fn request_surface_refresh(owner: &str, surface: String) {
    if !super::send(Task::RefreshSurface {
        owner: owner.to_owned(),
        surface,
    }) {
        crate::plugin_api::surface_classes::redraw();
    }
}

pub(super) fn log_message(owner: &str, level: &str, message: &str) {
    log(&format!(
        "{owner}: {}{message}",
        if level == "info" {
            String::new()
        } else {
            format!("{level}: ")
        }
    ));
}

pub(super) fn get_setting(shared: &Shared, owner: &str, key: &str) -> Option<String> {
    let full_key = format!("plugins.{owner}.{key}");
    settings_model::value(&full_key)
        .filter(|value| fits(shared, owner, &full_key, key, value))
        .map(|value| value.to_string())
}

pub(super) fn set_setting(shared: &Shared, owner: &str, key: &str, json: &str, quiet: bool) -> bool {
    let Ok(value) = serde_json::from_str(json) else {
        return false;
    };
    let full_key = format!("plugins.{owner}.{key}");
    if !fits(shared, owner, &full_key, key, &value) {
        return false;
    }
    match quiet {
        true => settings_model::write_quiet(&full_key, Some(value)),
        false => settings_model::put(&full_key, value),
    }
    true
}

pub(super) fn define_settings(shared: &Shared, owner: &str, json: &str) {
    let defined = serde_json::from_str(json).unwrap_or_default();
    shared
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(owner.to_owned(), defined);
}

pub(super) fn subscribe(shared: &Shared, owner: &str, kind: &str, event: &str) {
    if kind == "after" && event == crate::patches::edit_attachments::paste::EVENT {
        return crate::patches::edit_attachments::paste::listen(owner, true);
    }
    let mut subscriptions = shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    let entry = subscriptions
        .entry((kind.to_owned(), event.to_owned()))
        .or_insert_with(|| {
            let id = if kind == "before" {
                gateway::before(shared.owner, event, super::ask)
            } else {
                gateway::after(shared.owner, event, |event, data| {
                    super::send_after(event, data);
                })
            };
            (id, Vec::new())
        });
    let submit = kind == "before" && event == super::COMPOSER_SUBMIT;
    let selection = kind == "after" && event == gateway::MESSAGE_SELECTION;
    let draft = kind == "after" && crate::plugin_api::composer::events::invalidate(event);
    if submit || selection || draft {
        if submit {
            super::SUBMIT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        // The gateway sees only the first and last observer. Additional
        // handlers must not receive a selection queued before they joined.
        #[cfg(all(windows, target_arch = "x86_64"))]
        if selection && !entry.1.is_empty() {
            crate::plugin_api::message_decorations::press::invalidate();
        }
        if entry.1.iter().any(|name| name == owner) {
            return;
        }
    }
    entry.1.push(owner.to_owned());
}

pub(super) fn unsubscribe(shared: &Shared, name: &str, kind: &str, event: &str) {
    if kind == "after" && event == crate::patches::edit_attachments::paste::EVENT {
        return crate::patches::edit_attachments::paste::listen(name, false);
    }
    let key = (kind.to_owned(), event.to_owned());
    let mut subscriptions = shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, names)) = subscriptions.get_mut(&key) {
        let count = names.len();
        names.retain(|other| other != name);
        if count != names.len() && kind == "after" {
            crate::plugin_api::composer::events::invalidate(event);
        }
        if count != names.len() && kind == "before" && event == super::COMPOSER_SUBMIT {
            super::SUBMIT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if count != names.len() && !names.is_empty() && kind == "after" && event == gateway::MESSAGE_SELECTION {
            crate::plugin_api::message_decorations::press::invalidate();
        }
        if names.is_empty() {
            gateway::remove(*id);
            subscriptions.remove(&key);
        }
    }
}

fn add_timer(shared: &Shared, name: &str, id: u32, wait: f64) {
    let wait = Duration::from_millis(wait.clamp(0.0, 1e10) as u64);
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((Instant::now() + wait, id), name.to_owned());
}

pub(super) fn set_timer(shared: &Shared, owner: &str, wait: f64) -> u32 {
    let id = shared
        .next_timer
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.wrapping_add(1).max(1)))
        .map_or(1, |n| n.wrapping_add(1).max(1));
    add_timer(shared, owner, id, wait);
    id
}

pub(super) fn restart_timer(shared: &Shared, owner: &str, id: u32, wait: f64) {
    add_timer(shared, owner, id, wait);
}

pub(super) fn clear_timer(shared: &Shared, owner: &str, id: u32) {
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(_, other), name| *other != id || name != owner);
}

pub(super) fn read_storage(owner: &str) -> Option<String> {
    match std::fs::read_to_string(storage_path(owner)) {
        Ok(data) => Some(data),
        Err(err) if owner == "MessageLogger" && err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::read_to_string(storage_path("MessageLoggerEnhanced")).ok()
        }
        Err(_) => None,
    }
}

pub(super) fn write_storage(owner: &str, json: &str) {
    let _guard = (owner == "MessageLogger").then(|| {
        plugins::message_logger::ARCHIVE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    });
    let path = storage_path(owner);
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::create_dir_all(path.parent().expect("plugin storage has a parent"))
        .and_then(|()| std::fs::write(&tmp, json))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(err) = written {
        log(&format!("{owner}: storage could not be saved: {err}"));
    }
}

pub(super) fn request_id(shared: &Shared) -> u32 {
    shared
        .next_request
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.wrapping_add(1).max(1)))
        .map_or(1, |n| n.wrapping_add(1).max(1))
}

// Only the explicit stop callback can restore presence after owner disposal.
// Keep its account even if teardown spans a switch. release_owner drops the entry.
pub(super) fn begin_stop(shared: &Shared, owner: &str) {
    let account = RequestScope::account();
    shared.running.lock().unwrap_or_else(|e| e.into_inner()).remove(owner);
    let mut owners = shared.request_owners.lock().unwrap_or_else(|e| e.into_inner());
    owners.entry(owner.to_owned()).or_default().stop = Some(account);
}

fn request_scope(shared: &Shared, owner: &str, presence: bool) -> RequestScope {
    let mut owners = shared.request_owners.lock().unwrap_or_else(|e| e.into_inner());
    let entry = owners.entry(owner.to_owned()).or_default();
    if presence && let Some(stop) = &entry.stop {
        return stop.clone();
    }
    RequestScope::plugin(&entry.lease)
}

fn settle(
    shared: &Shared,
    plugin: String,
    scope: RequestScope,
    id: u32,
    include_bytes: bool,
) -> impl FnOnce(Result<rest::Response, String>) + Send + 'static {
    let replies = shared.message_replies.lock().unwrap_or_else(|e| e.into_inner()).clone();
    move |result| {
        if !scope.owner_alive() {
            return;
        }
        let json = match result {
            _ if !scope.active() => Value::Null,
            Ok(mut response) => {
                let effective_url = response.headers.remove("x-equicord-effective-url");
                let mut payload = json!({
                    "status": response.status,
                    "headers": response.headers,
                    "text": response.text,
                });
                if let Some(url) = effective_url {
                    payload["url"] = Value::String(url);
                }
                if include_bytes && response.bytes.len() <= 8 * 1024 * 1024 {
                    payload["bytesBase64"] = Value::String(b64_encode(&response.bytes));
                }
                payload
            }
            Err(error) => json!({ "error": error }),
        };
        let reply = NetworkReply {
            file: false,
            plugin,
            id,
            scope,
            json: json.to_string(),
        };
        if let Some(replies) = replies {
            let _ = replies.send(MessageReply(Some(reply)));
        } else {
            super::send(Task::NetworkReply(reply));
        }
    }
}

pub(super) fn request(shared: &Shared, owner: &str, id: u32, json: &str, user_setting: bool) {
    let scope = request_scope(shared, owner, false);
    let done = settle(shared, owner.to_owned(), scope.clone(), id, false);
    if !user_setting {
        return rest::send_scoped(json, scope, done);
    }
    let payload: Value = serde_json::from_str(json).unwrap_or_default();
    if payload["loadGuildFolders"] == true {
        return crate::plugin_api::user_settings::load_guild_folders(scope, done);
    }
    let update = crate::plugin_api::user_settings::begin_update(
        &scope,
        payload["group"].as_str().unwrap_or_default(),
        payload["name"].as_str().unwrap_or_default(),
        &payload["value"],
        payload.get("expected"),
    );
    let update = match update {
        Ok(update) => update,
        Err(error) if error == crate::plugin_api::user_settings::FOLDER_SETTINGS_STALE => {
            return crate::plugin_api::user_settings::refresh_folder_settings(scope, done);
        }
        Err(error) => return done(Err(error)),
    };
    let request = json!({
        "method": "PATCH",
        "path": crate::plugin_api::user_settings::PROTO_ROUTE,
        "body": update.request_body(),
    });
    rest::send_scoped(&request.to_string(), scope.clone(), move |result| {
        update.finish_request(scope, result, done);
    });
}

fn scoped_value_reply(owner: &str, id: u32, scope: RequestScope) -> impl FnOnce(Value) + Send + 'static {
    let plugin = owner.to_string();
    move |value| {
        if scope.owner_alive() {
            super::send(Task::NetworkReply(NetworkReply {
                file: false,
                scope,
                plugin,
                id,
                json: json!({"value": value}).to_string(),
            }));
        }
    }
}

pub(super) fn jump_to_message(shared: &Shared, owner: &str, id: u32, channel: &str, message: &str, mount: &str) {
    let scope = request_scope(shared, owner, false);
    let done = scoped_value_reply(owner, id, scope.clone());
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::plugin_api::composer::request_message_jump(channel, message, mount, scope, move |dispatched| {
        done(Value::Bool(dispatched))
    });
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (channel, message, mount);
        done(Value::Bool(false));
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn voice_audio_device_request(shared: &Shared, owner: &str, id: u32, operation: &str) {
    let scope = request_scope(shared, owner, false);
    let done = scoped_value_reply(owner, id, scope.clone());
    let operation = serde_json::from_str(operation).unwrap_or_default();
    crate::patches::vc_panel_settings::audio::request(scope, operation, done);
}

pub(super) fn fetch(shared: &Shared, owner: &str, id: u32, json: &str) {
    let scope = request_scope(shared, owner, false);
    let request: Value = serde_json::from_str(json).unwrap_or_default();
    let body = request["bodyBase64"]
        .as_str()
        .map(b64_decode)
        .or_else(|| request["body"].as_str().map(|body| body.as_bytes().to_vec()));
    let done = settle(shared, owner.to_owned(), scope.clone(), id, true);
    rest::fetch_scoped(&request, body, scope, done);
}

pub(super) fn get_user(id: &str) -> Option<String> {
    #[cfg(any(windows, target_os = "macos"))]
    return id
        .parse()
        .ok()
        .and_then(crate::api::users::get)
        .map(|user| user.to_string());
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = id;
        None
    }
}

pub(super) fn pick_file(owner: &str, id: u32) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::pick_json_path(None) {
            None => json!({ "file": true, "cancelled": true }),
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) if text.len() <= settings_model::TEXT_LIMIT * 4 => {
                    json!({ "file": true, "text": text })
                }
                Ok(_) => json!({ "file": true, "error": "file is too large" }),
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

#[derive(Clone)]
pub struct FileRequest {
    scope: RequestScope,
    plugin: String,
    id: u32,
}

impl FileRequest {
    pub(super) fn new(shared: &Shared, owner: &str, id: u32) -> Self {
        Self {
            scope: request_scope(shared, owner, false),
            plugin: owner.to_owned(),
            id,
        }
    }

    fn finish(self, payload: Value) {
        // Recheck at worker delivery as well. The account can change even
        // after a picker, waveform or native staging operation finished.
        if self.scope.owner_alive() {
            let json = if self.scope.active() {
                payload.to_string()
            } else {
                String::new()
            };
            super::send(Task::NetworkReply(NetworkReply {
                file: true,
                scope: self.scope,
                plugin: self.plugin,
                id: self.id,
                json,
            }));
        }
    }

    fn fail(self, error: impl AsRef<str>) {
        self.finish(json!({"file":true,"error":error.as_ref()}));
    }

    pub(super) fn image(self, slot: images::Slot, job: images::Job) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name("equicord-image".into())
            .spawn(move || {
                if !self.scope.active() {
                    self.finish(Value::Null);
                    return;
                }
                let result = job.run_while(|| self.scope.active()).map_err(|err| err.to_string());
                if !self.scope.active() {
                    drop(result);
                    self.finish(Value::Null);
                    return;
                }
                super::send(Task::Image {
                    request: self,
                    result,
                    slot,
                });
            })?;
        Ok(())
    }

    // Check again before copying pixels into either JS engine. A stale account
    // only needs the empty settlement that releases the original promise.
    pub(super) fn image_target(self) -> Option<(String, u32, RequestScope)> {
        if !self.scope.active() {
            self.finish(Value::Null);
            return None;
        }
        Some((self.plugin, self.id, self.scope))
    }
}

fn read_picked_files(paths: &[PathBuf], scope: &RequestScope, mut remaining: usize) -> std::io::Result<Vec<Value>> {
    use std::io::{Error, Read};

    let mut files = Vec::new();
    for path in paths {
        if !scope.active() {
            return Err(Error::other("file request retired"));
        }
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        if size > remaining as u64 {
            return Err(Error::other("file is too large"));
        }
        // A chosen file can grow after the dialog closes. Bound the actual
        // read and charge its real length to the shared selection budget.
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(remaining as u64 + 1).read_to_end(&mut bytes)?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or_else(|| Error::other("file is too large"))?;
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        files.push(json!({"name":name.unwrap_or_default(),"bytesBase64":b64_encode(&bytes)}));
    }
    Ok(files)
}

pub(super) fn pick_files(request: FileRequest, accept: &str, multiple: bool) {
    let extensions: Vec<String> = accept
        .split(',')
        .filter_map(|entry| entry.trim().strip_prefix('.'))
        .filter(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .collect();
    let worker = request.clone();
    if std::thread::Builder::new()
        .name("file-picker".into())
        .spawn(move || {
            if !worker.scope.active() {
                return worker.finish(Value::Null);
            }
            let paths = crate::components::settings::tabs::backup_restore::pick_paths(&extensions, multiple);
            if paths.is_empty() {
                return worker.finish(json!({"file":true,"cancelled":true}));
            }
            match read_picked_files(&paths, &worker.scope, audio_player::voice::FILE_LIMIT) {
                Ok(files) => worker.finish(json!({"file":true,"files":files})),
                Err(err) => worker.fail(err.to_string()),
            }
        })
        .is_err()
    {
        request.fail("The file picker could not start.");
    }
}

pub(super) fn read_upload(owner: &str, id: u32, upload: u32, offset: f64) {
    let plugin = owner.to_owned();
    let settle = move |result: Result<u64, &'static str>| {
        let payload = match result {
            Ok(size) => json!({ "file": true, "size": size }),
            Err(err) => json!({ "file": true, "error": err }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        })
    };
    let read = match commands::UploadRead::reserve(owner, upload, offset) {
        Ok(read) => read,
        Err(err) => {
            settle(Err(err));
            return;
        }
    };
    if std::thread::Builder::new()
        .spawn(move || read.deliver(id, settle))
        .is_err()
    {
        super::send(Task::Settled {
            plugin: owner.to_owned(),
            id,
            json: json!({ "file": true, "error": "the file worker could not start" }).to_string(),
        });
    }
}

pub(super) fn take_upload_chunk(owner: &str, id: u32) -> Vec<u8> {
    commands::take_chunk(owner, id)
}

pub(super) fn save_file(owner: &str, id: u32, default_name: String, content: String) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::pick_json_path(Some(&default_name)) {
            None => json!({ "file": true, "saved": false }),
            Some(path) => match std::fs::write(&path, content) {
                Ok(()) => json!({ "file": true, "saved": true }),
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn analyze_voice_message(request: FileRequest, bytes: Option<&[u8]>) {
    let worker = request.clone();
    if let Err(error) = audio_player::voice::analyze(
        &request.plugin,
        request.id,
        request.scope.clone(),
        bytes.unwrap_or_default(),
        move |result| match result {
            Ok(value) => worker.finish(json!({"file":true,"value":value})),
            Err(error) => worker.fail(error),
        },
    ) {
        request.fail(error);
    }
}

pub(super) fn stage_attachment(
    request: FileRequest,
    channel: &str,
    bytes: Option<&[u8]>,
    name: Option<String>,
    voice: Option<&str>,
) {
    use crate::plugin_api::composer;
    use crate::plugin_api::composer::ledger::Voice;

    let Some(bytes) = bytes else {
        return request.fail("Attachment exceeds 25 MiB");
    };
    let voice = match (voice, name.as_deref()) {
        (None, _) => None,
        (Some(meta), Some(name)) => match Voice::parse(meta, name) {
            Ok(voice) => Some(voice),
            Err(error) => return request.fail(error),
        },
        (Some(_), None) => return request.fail("A voice message needs a filename."),
    };
    // Reserve the exact mounted editor, then recheck the caller. Decoding
    // and reserving a large file may already have spanned an account change.
    let target = match composer::attachment_target(&request.plugin, channel, bytes.len(), request.scope.clone()) {
        Ok(target) => target,
        Err(error) => return request.fail(error),
    };
    if !request.scope.active() {
        return request.finish(Value::Null);
    }
    let worker = request.clone();
    let owner = request.plugin.clone();
    let bytes = bytes.to_vec();
    if std::thread::Builder::new()
        .name("composer-attachment".into())
        .spawn(move || {
            let result = match name {
                Some(name) => composer::attach_file(target, &owner, &name, bytes, voice),
                None => composer::attach_image(target, &owner, bytes),
            };
            match result {
                Ok(()) => worker.finish(json!({"file":true,"saved":true})),
                Err(error) => worker.fail(error),
            }
        })
        .is_err()
    {
        request.fail("Could not start attachment staging.");
    }
}

pub(super) fn save_bytes(owner: &str, id: u32, default_name: String, bytes: Vec<u8>, open_text: bool, reveal: bool) {
    let plugin = owner.to_owned();
    std::thread::spawn(move || {
        let payload = match crate::components::settings::tabs::backup_restore::save_path(&default_name) {
            None => json!({ "file": true, "saved": false }),
            Some(path) => match std::fs::write(&path, bytes) {
                Ok(()) => {
                    if open_text
                        && path.is_absolute()
                        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
                    {
                        crate::components::settings::tabs::equicord::open(path.as_os_str());
                    } else if reveal {
                        crate::plugins::natives::reveal_saved_file(path);
                    }
                    json!({ "file": true, "saved": true })
                }
                Err(err) => json!({ "file": true, "error": err.to_string() }),
            },
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: payload.to_string(),
        });
    });
}

pub(super) fn zip(entries: &[(String, Vec<u8>)], level: u8) -> Vec<u8> {
    crate::patches::auto_zipper::zip(entries, level.min(10))
}

pub(super) fn store_query(op: &str, arg1: &str, arg2: &str) -> String {
    if op == "activeChannelId" {
        let channel_id = crate::plugin_api::extensions::live_context().channel_id;
        return if channel_id != 0 {
            Value::String(channel_id.to_string())
        } else {
            Value::Null
        }
        .to_string();
    }
    if op == "windowFocused" {
        return Value::Bool(crate::plugin_api::notifications::card::focused()).to_string();
    }
    crate::api::state::query_json(op, arg1, arg2)
}

pub(super) fn frecency_op(op: &str, proto: &str) -> String {
    match op {
        "set" => crate::plugin_api::frecency::set(proto),
        "encodeFavoriteGif" => {
            return serde_json::from_str(proto)
                .ok()
                .and_then(|input| crate::plugin_api::frecency::gif_patch(&input))
                .unwrap_or_else(|| "invalid".to_owned());
        }
        "encodeEmojiOrder" => {
            return serde_json::from_str::<Vec<String>>(proto)
                .map(|ids| crate::plugin_api::frecency::emoji_order(&ids))
                .unwrap_or_default();
        }
        "merge" => crate::plugin_api::frecency::ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({
                "settings": { "type": 2, "proto": proto }, "partial": true
            }),
        ),
        _ => {}
    }
    crate::plugin_api::frecency::current()
}

pub(super) fn register_command(owner: &str, cmd: &str, definition: &str) -> bool {
    let definition: Value = serde_json::from_str(definition).unwrap_or_default();
    crate::plugin_api::commands::register(owner, cmd, &definition)
}

pub(super) fn unregister_command(owner: &str, cmd: &str) {
    crate::plugin_api::commands::unregister(owner, cmd);
}

pub(super) fn dispatch_local(event: &str, data: &str) -> Option<String> {
    crate::api::gateway::dispatch_local(event, data).err()
}

pub(super) fn send_bot_message(shared: &Shared, owner: &str, channel_id: &str, message: &str) -> String {
    let message = serde_json::from_str(message).unwrap_or_default();
    crate::plugin_api::commands::send_bot_message_scoped(channel_id, &message, || request_scope(shared, owner, false))
        .to_string()
}

pub(super) fn generate_id() -> String {
    crate::plugin_api::commands::generate_id()
}

pub(super) fn take_command_args(owner: &str, content: &str) -> Option<String> {
    commands::take_native_args(owner, content)
}

pub(super) fn list_commands() -> String {
    crate::plugin_api::commands::list().to_string()
}

pub(super) fn data_store_op(store: Option<&str>, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match crate::api::datastore::dispatch(store, op, &payload) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn notification_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "show" => json!(crate::plugin_api::notifications::show_for(owner, &payload)).to_string(),
        "active" => json!(crate::plugin_api::notifications::active_ids(owner)).to_string(),
        "openLog" => {
            crate::components::settings::tabs::equicord::open_notification_log();
            Value::Null.to_string()
        }
        "log" => crate::plugin_api::notifications::log_entries().to_string(),
        "delete" => Value::Bool(
            payload["id"]
                .as_str()
                .is_some_and(crate::plugin_api::notifications::delete_entry),
        )
        .to_string(),
        "clear" => {
            crate::plugin_api::notifications::clear_log();
            Value::Null.to_string()
        }
        _ => Value::Null.to_string(),
    }
}

pub(super) fn member_decorator_op(owner: &str, op: &str, payload: &str) -> String {
    use crate::plugin_api::member_list_decorators;
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "add" => match member_list_decorators::register(owner, &payload) {
            Ok(()) => return json!({ "ok": true }).to_string(),
            Err(error) => return json!({ "error": error }).to_string(),
        },
        "remove" => {
            member_list_decorators::unregister(owner, payload["identifier"].as_str().unwrap_or_default());
        }
        "answer" => {
            let accepted: Vec<_> = payload
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| member_list_decorators::answer(owner, row))
                .collect();
            return json!(accepted).to_string();
        }
        "setDmListOrder" | "setChannelListOrder" => {
            let result = if op == "setDmListOrder" {
                member_list_decorators::dm_order::set(owner, &payload)
            } else {
                member_list_decorators::channel_order::set(owner, &payload)
            };
            return match result {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error }),
            }
            .to_string();
        }
        "clearChannelListOrder" => member_list_decorators::channel_order::clear_owner(owner),
        "clearDmListOrder" => member_list_decorators::dm_order::clear_owner(owner),
        "channelLeadingIcon" => {
            return payload["icon"]
                .as_str()
                .and_then(member_list_decorators::channel_icons::resolve)
                .is_some()
                .to_string();
        }
        "typingDotsAvailable" => return json!(member_list_decorators::typing_dots::ready()).to_string(),
        "dmTypingDotsAvailable" => return json!(member_list_decorators::rows::dm_dots_ready()).to_string(),
        "refreshDm" => {
            if let Some(channel) = payload["channelId"]
                .as_str()
                .filter(|id| !id.starts_with(['+', '0']))
                .and_then(|id| id.parse().ok())
                .filter(|&id| crate::plugin_api::extensions::is_snowflake(id))
            {
                member_list_decorators::refresh_dm(channel);
            }
        }
        "refreshChannel" if payload.get("channelId").is_none() => member_list_decorators::refresh_channels(None),
        "refreshChannel" => {
            if let Some(channel) = payload["channelId"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .filter(|id| *id != 0)
            {
                member_list_decorators::refresh_channels(Some(channel));
            }
        }
        "refresh" if payload.is_object() && payload.get("userId").is_none() => member_list_decorators::refresh(None),
        "refresh" => {
            if let Some(user) = payload["userId"]
                .as_str()
                .filter(|id| !id.starts_with(['+', '0']))
                .and_then(|id| id.parse().ok())
                .filter(|&id| crate::plugin_api::extensions::is_snowflake(id))
            {
                member_list_decorators::refresh(Some(user));
            }
        }
        _ => {}
    }
    Value::Null.to_string()
}

pub(super) fn badge_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "add" => match crate::plugin_api::badges::register(owner, &payload) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "remove" => json!({
            "ok": payload["key"].as_u64().is_some_and(|key| crate::plugin_api::badges::unregister(owner, key))
        }),
        "answer" => {
            crate::plugin_api::badges::answer(owner, &payload);
            Value::Null
        }
        "get" => crate::plugin_api::badges::get_for_user(
            payload["userId"].as_str().unwrap_or_default(),
            payload["guildId"].as_str().unwrap_or_default(),
        ),
        "list" => crate::plugin_api::badges::list_plugin_badges(),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn settings_tab(owner: &str, op: &str) -> bool {
    use crate::components::{gpui, settings};
    match op {
        "open" => {
            return settings::tab_title(owner).is_some_and(|title| {
                gpui::open_custom_view_modal(title, gpui::MODAL_SIZE_XL, |g, title| {
                    const HEIGHT: f32 = 540.0;
                    #[cfg(all(windows, target_arch = "x86_64"))]
                    let scroll = g
                        .tracks_scroll_offsets()
                        .then(|| (-g.menu_scroll_offset("settings-tab"), HEIGHT));
                    #[cfg(not(all(windows, target_arch = "x86_64")))]
                    let scroll = None;
                    g.scroll_box(
                        "settings-tab",
                        None,
                        Some(HEIGHT),
                        None,
                        false,
                        settings::render_tab(g, title, scroll),
                    )
                })
            });
        }
        "refresh" => {
            let _ = crate::plugin_api::notifications::on_app(gpui::Gpui::notify_current_view);
            let _ = gpui::redraw_view();
        }
        _ => return false,
    }
    true
}

pub(super) fn icon_names() -> Vec<String> {
    crate::components::gpui::ICONS
        .get()
        .into_iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect()
}

pub(super) fn settings_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match settings_api::dispatch(op, &payload) {
        Ok(value) => value,
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn plugin_info(shared: &Shared, name: Option<&str>) -> String {
    let all = plugins::all();
    let Some(name) = name else {
        return json!(all.iter().map(|plugin| plugin.name).collect::<Vec<_>>()).to_string();
    };
    let Some(plugin) = all.into_iter().find(|plugin| plugin.name == name) else {
        return "null".to_owned();
    };
    let started = match shared
        .scripted
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(plugin.name)
    {
        true => shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(plugin.name),
        false => plugin.enabled(),
    };
    json!({
        "name": plugin.name,
        "description": plugin.description,
"searchTerms":plugin.search_terms,
        "authors": plugin.authors.iter().map(|dev| json!({ "name": dev.name, "id": dev.id.to_string() })).collect::<Vec<_>>(),
        "tags": plugin.tags,
        "required": plugin.required,
        "enabledByDefault": plugin.enabled_by_default,
        "requiresRestart": plugin.restart_needed,
        "started": started,
    })
    .to_string()
}

pub(super) fn cloud_request(owner: &str, op: &str, id: u32, payload: &str) {
    let plugin = owner.to_owned();
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    crate::plugin_api::settings_sync::request(op, &payload, move |result| {
        let json = match result {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: json.to_string(),
        });
    });
}

pub(super) fn sync_op(op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match crate::plugin_api::settings_sync::dispatch(op, &payload) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn gateway_op_name(code: f64) -> &'static str {
    let op = code as u8;
    if f64::from(op) == code {
        crate::api::gateway::op_name(op)
    } else {
        crate::api::gateway::UNKNOWN_OP
    }
}

pub(super) fn send_gateway(shared: &Shared, owner: &str, op: u8, d_json: &str) -> String {
    let scope = request_scope(shared, owner, op == 3);
    let d: Value = serde_json::from_str(d_json).unwrap_or(Value::Null);
    match gateway::enqueue_scoped(op, &d, scope) {
        Ok(()) => json!({ "ok": true }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

pub(super) fn update_message(channel_id: &str, message_id: &str, patch_json: &str) -> bool {
    let Ok(patch @ Value::Object(_)) = serde_json::from_str(patch_json) else {
        return false;
    };
    super::update_message(channel_id, message_id, patch)
}

pub(super) fn overlay(owner: &str, frame: &str) -> String {
    crate::plugin_api::overlay::update(owner, frame)
}

pub(super) fn extension_op(shared: &Shared, owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "playbackSubscription" => Value::from(super::playback::subscribe()),
        "registerShortcut" if !shared.running.lock().unwrap_or_else(|e| e.into_inner()).contains(owner) => {
            json!({ "error": "register shortcuts while the plugin is running" })
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        "shortcutsAvailable" => Value::Bool(super::shortcuts::available()),
        #[cfg(all(windows, target_arch = "x86_64"))]
        "registerShortcut" => match super::shortcuts::register(owner, &payload) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        #[cfg(all(windows, target_arch = "x86_64"))]
        "unregisterShortcut" => {
            if let Some(id) = payload["id"].as_str() {
                super::shortcuts::remove(owner, Some(id));
            }
            Value::Null
        }
        "register" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            let meta = payload["meta"].clone();
            match crate::plugin_api::extensions::register(owner, slot, target, id, meta) {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error }),
            }
        }
        "unregister" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            json!({ "ok": crate::plugin_api::extensions::unregister(owner, slot, target, id) })
        }
        "update" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target = payload["target"].as_str().unwrap_or_default();
            let id = payload["id"].as_str().unwrap_or_default();
            let patch = payload["patch"].clone();
            json!({ "ok": crate::plugin_api::extensions::update(owner, slot, target, id, patch) })
        }
        "list" => crate::plugin_api::extensions::list_for(
            Some(owner),
            payload["slot"].as_str().filter(|s| !s.is_empty()),
            payload["target"].as_str().filter(|s| !s.is_empty()),
        ),
        "counts" => crate::plugin_api::extensions::counts_for(Some(owner)),
        "addNicknameIcon" => {
            let priority = match payload["priority"].as_str() {
                Some("Infinity") => f64::INFINITY,
                Some("-Infinity") => f64::NEG_INFINITY,
                _ => payload["priority"].as_f64().unwrap_or_default(),
            };
            crate::plugin_api::nickname_icons::register(owner, payload["id"].as_str().unwrap_or_default(), priority);
            json!({ "ok": true })
        }
        "removeNicknameIcon" => json!({
            "ok": crate::plugin_api::nickname_icons::remove(payload["id"].as_str().unwrap_or_default())
        }),
        "nicknameIconResult" => json!({
            "ok": crate::plugin_api::nickname_icons::accept(owner, &payload)
        }),
        "addProfileSection" => {
            let priority = match payload["priority"].as_str() {
                Some("Infinity") => f64::INFINITY,
                Some("-Infinity") => f64::NEG_INFINITY,
                _ => payload["priority"].as_f64().unwrap_or_default(),
            };
            crate::plugin_api::profile_sections::register(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                priority,
                crate::plugin_api::profile_sections::kind(&payload),
                payload["includeModal"].as_bool() == Some(true),
                payload["label"].as_str().unwrap_or_default(),
            );
            json!({ "ok": true })
        }
        "removeProfileSection" => json!({
            "ok": crate::plugin_api::profile_sections::remove(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                crate::plugin_api::profile_sections::kind(&payload),
            )
        }),
        "profileTabSelected" => json!({
            "ok": crate::plugin_api::profile_sections::tab_selected(owner, &payload)
        }),
        "openProfileTab" => json!({
            "ok": crate::plugin_api::profile_sections::open_tab(owner, &payload)
        }),
        "refreshProfileTab" | "refreshProfileSection" => {
            if let Some(user) = payload["userId"].as_str().and_then(|id| id.parse().ok())
                && let Some(id) = payload["id"].as_str()
            {
                if op == "refreshProfileSection" {
                    crate::plugin_api::profile_sections::refresh_section(user, owner, id);
                } else {
                    crate::plugin_api::profile_sections::refresh_tab(user, owner, id, None);
                }
            }
            Value::Null
        }
        "profileSectionResult" => json!({
            "ok": crate::plugin_api::profile_sections::accept(owner, &payload)
        }),
        "removeMessageAccessory" => json!({
            "ok": crate::plugin_api::extensions::unregister_accessory_factory(payload["id"].as_str().unwrap_or_default())
        }),
        "messageAccessoryResult" => json!({
            "ok": message_accessories::accept(message_accessories::ACCESSORY, owner, &payload)
        }),
        "messageDecorationResult" => json!({
            "ok": message_accessories::accept(message_accessories::DECORATION, owner, &payload)
        }),
        "refreshMessageAccessories" => {
            message_accessories::refresh_accessories(payload["messageId"].as_str());
            Value::Null
        }
        "refreshMessageDecorations" => {
            message_accessories::refresh_decorations(payload["userId"].as_str());
            Value::Null
        }
        "messagePopoverResult" => json!({
            "ok": message_accessories::accept(message_accessories::POPOVER, owner, &payload)
        }),
        "setHidden" => {
            let slot = payload["slot"].as_str().unwrap_or_default();
            let target_owner = payload["owner"].as_str().unwrap_or(owner);
            let id = payload["id"].as_str().unwrap_or_default();
            let hidden = payload["hidden"].as_bool().unwrap_or(false);
            crate::plugin_api::extensions::set_hidden(slot, target_owner, id, hidden);
            json!({ "ok": true })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn notice_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "show" => match crate::plugin_api::notices::show(owner, &payload) {
            Ok(id) => json!({ "id": id }),
            Err(error) => json!({ "error": error }),
        },
        "pop" => crate::plugin_api::notices::pop().unwrap_or(Value::Null),
        "dismiss" => json!({
            "ok": payload["id"].as_str().is_some_and(crate::plugin_api::notices::dismiss)
        }),
        "current" => crate::plugin_api::notices::current().unwrap_or(Value::Null),
        "list" => crate::plugin_api::notices::list(),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn style_op(shared: &Shared, owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "colorTokens" => json!({"value":crate::components::theme_engine::color_tokens()}),
        "getQuickCss" => json!({ "value": crate::api::styles::get_quick_css() }),
        "setQuickCss" => match crate::api::styles::set_quick_css(payload["css"].as_str().unwrap_or_default()) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "listThemes" => json!({ "value": crate::api::styles::list_themes() }),
        "readTheme" => match crate::api::styles::read_theme(payload["name"].as_str().unwrap_or_default()) {
            Ok(css) => json!({ "value": css }),
            Err(error) => json!({ "error": error }),
        },
        "writeTheme" => match crate::api::styles::write_theme(
            payload["name"].as_str().unwrap_or_default(),
            payload["css"].as_str().unwrap_or_default(),
        ) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "deleteTheme" => match crate::api::styles::delete_theme(payload["name"].as_str().unwrap_or_default()) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "register" if !shared.running.lock().unwrap_or_else(|e| e.into_inner()).contains(owner) => {
            json!({ "ok": false })
        }
        "register" => match crate::api::styles::register_style(
            owner,
            payload["id"].as_str().unwrap_or_default(),
            payload["css"].as_str().unwrap_or_default(),
        ) {
            Ok(()) => json!({ "ok": true }),
            Err(error) => json!({ "error": error }),
        },
        "setEnabled" => json!({
            "ok": crate::api::styles::set_style_enabled(
                owner,
                payload["id"].as_str().unwrap_or_default(),
                payload["enabled"].as_bool().unwrap_or(true),
            )
        }),
        "unregister" => json!({
            "ok": crate::api::styles::unregister_style(owner, payload["id"].as_str().unwrap_or_default())
        }),
        "list" => json!({ "value": crate::api::styles::list_styles() }),
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn user_settings_op(shared: &Shared, owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "get" => {
            json!({ "value": crate::plugin_api::user_settings::get(payload["key"].as_str().unwrap_or_default()) })
        }
        "getAll" => json!({ "value": crate::plugin_api::user_settings::get_all() }),
        "getProto" => json!({ "value": crate::plugin_api::user_settings::get_proto() }),
        "getGuildFolders" => json!({ "value": crate::plugin_api::user_settings::guild_folders() }),
        "getGuildFoldersForUpdate" => {
            crate::plugin_api::user_settings::update_snapshot("guildFolders", "folders", true)
        }
        "nativeLabels" => crate::plugin_api::localization::native_labels(&payload),
        "definitions" => json!({ "value": crate::plugin_api::user_settings::definitions() }),
        "getSetting" => json!({
            "value": crate::plugin_api::user_settings::get_setting(
                payload["group"].as_str().unwrap_or_default(),
                payload["name"].as_str().unwrap_or_default()
            )
        }),
        "getSettingForUpdate" => crate::plugin_api::user_settings::update_snapshot(
            payload["group"].as_str().unwrap_or_default(),
            payload["name"].as_str().unwrap_or_default(),
            false,
        ),
        "updateGroup" => crate::plugin_api::user_settings::update_group(
            payload["group"].as_str().unwrap_or_default(),
            &payload["fields"],
        ),
        "loadProto" => {
            let Some(id) = payload.as_u64().and_then(|n| u32::try_from(n).ok()) else {
                return Value::Null.to_string();
            };
            let account = crate::api::state::current_user_id();
            {
                let mut requests = shared.user_settings_waiters.lock().unwrap_or_else(|e| e.into_inner());
                let waiters = requests.entry(account.clone()).or_default();
                waiters.push((owner.to_owned(), id));
                if waiters.len() > 1 {
                    return Value::Null.to_string();
                }
            }
            rest::send(
                r#"{"method":"GET","path":"/users/@me/settings-proto/1"}"#,
                move |result| {
                    let proto = result.and_then(|response| {
                        if !(200..300).contains(&response.status) {
                            return Err(format!("request failed with status {}", response.status));
                        }
                        let body: Value = serde_json::from_str(&response.text).unwrap_or_default();
                        body["settings"]
                            .as_str()
                            .filter(|proto| !proto.is_empty())
                            .map(str::to_owned)
                            .ok_or_else(|| "User settings are not loaded yet".to_owned())
                    });
                    super::send(Task::UserSettingsLoaded(account, proto));
                },
            );
            Value::Null
        }
        "applyPatch" => {
            crate::plugin_api::user_settings::apply_local_patch(&payload["patch"]);
            json!({ "ok": true })
        }
        _ => Value::Null,
    }
    .to_string()
}

#[cfg(windows)]
pub(super) fn prepare_voice_preview(
    shared: &Shared,
    owner: &str,
    id: u32,
    bytes: Option<&[u8]>,
) -> Option<&'static str> {
    let scope = request_scope(shared, owner, false);
    let clip = match audio_player::voice::Preview::new(owner, id, scope.clone(), bytes.unwrap_or_default()) {
        Ok(clip) => clip,
        Err(error) => return Some(error),
    };
    let mut queue = shared.audio.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() >= MOST_AUDIO_OPS {
        return Some("The audio player is busy.");
    }
    queue.push_back((owner.to_owned(), id, audio_player::Op::Preview(clip), scope));
    None
}

pub(super) fn audio_op(shared: &Shared, owner: &str, op: &str, id: u32, value: &str) {
    let value = serde_json::from_str(value).unwrap_or_default();
    let Some(op) = audio_player::Op::read(op, &value) else {
        return;
    };
    let scope = request_scope(shared, owner, false);
    let mut queue = shared.audio.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() >= MOST_AUDIO_OPS {
        if op != audio_player::Op::Delete || !scope.active() {
            return;
        }
        // JS has already rejected this player's pending reads on deletion.
        // Preserve the order of all other players, including reused IDs.
        let before = queue.len();
        queue.retain(|(other, player, _, _)| other != owner || *player != id);
        if queue.len() == before {
            // An open preview can still hold its entire reservation while the
            // queue is full of other players. Reserve one cleanup slot per clip.
            #[cfg(windows)]
            let reserved = before < MOST_AUDIO_OPS + audio_player::voice::MAX_JOBS
                && audio_player::voice::Preview::reserved(owner, id);
            #[cfg(not(windows))]
            let reserved = false;
            if !reserved {
                return;
            }
        }
    }
    queue.push_back((owner.to_owned(), id, op, scope));
}

pub(super) fn next_audio(shared: &Shared) -> Option<AudioRequest> {
    loop {
        let (owner, id, op, scope) = shared.audio.lock().unwrap_or_else(|e| e.into_inner()).pop_front()?;
        if scope.active() {
            return Some((owner, id, op, scope));
        }
        if let Some((target, kind)) = op.cancelled(id) {
            super::audio_event(&owner, target, kind, Value::Null, &scope);
        }
    }
}

pub(super) fn audio_type(audio: &str) -> &'static str {
    audio_player::kind(audio)
}

pub(super) fn audio_names() -> Vec<&'static str> {
    audio_player::default_audio_names()
}

pub(super) fn soundpacks() -> Vec<&'static str> {
    audio_player::soundpacks()
}

pub(super) fn soundpack_map(pack: String) -> BTreeMap<String, String> {
    audio_player::soundpack_map(pack)
}

pub(super) fn local_socket_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    match op {
        "sendUdp" => match payload["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p >= 1)
        {
            Some(port) => {
                let data = payload["data"].as_str().unwrap_or_default();
                match crate::api::local_net::send_udp(port, data.as_bytes()) {
                    Ok(bytes) => json!({ "ok": true, "bytes": bytes }),
                    Err(error) => json!({ "error": error }),
                }
            }
            None => json!({ "error": "UDP port must be between 1 and 65535" }),
        },
        "connectWs" => {
            let url = payload["url"].as_str().unwrap_or_default();
            let plugin_name = owner.to_owned();
            let sink = Arc::new(move |id: u64, kind: &str, data: Value| {
                super::send(Task::LocalWsEvent {
                    plugin: plugin_name.clone(),
                    id,
                    kind: kind.to_owned(),
                    data: data.to_string(),
                });
            });
            match crate::api::local_net::connect_ws(owner, url, sink) {
                Ok(id) => json!({ "id": id }),
                Err(error) => json!({ "error": error }),
            }
        }
        "sendWs" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let data = payload["data"].as_str().unwrap_or_default();
            match crate::api::local_net::send_ws(owner, id, data) {
                Ok(()) => json!({ "ok": true }),
                Err(error) => json!({ "error": error }),
            }
        }
        "closeWs" => {
            json!({ "ok": crate::api::local_net::close_ws(owner, payload["id"].as_u64().unwrap_or(0)) })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn modal_op(owner: &str, op: &str, payload: &str) -> String {
    let payload: Value = serde_json::from_str(payload).unwrap_or_default();
    let title = payload["title"].as_str().unwrap_or("Equicord").to_owned();
    let body = payload["body"]
        .as_str()
        .or_else(|| payload["message"].as_str())
        .unwrap_or_default()
        .to_owned();
    match op {
        "alert" => {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::gpui::open_plugin_info(title.clone(), body.clone());
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            if !opened {
                let toast = if body.is_empty() {
                    title
                } else {
                    format!("{title}: {body}")
                };
                crate::plugin_api::notifications::show_with_kind(toast, 0);
            }
            json!({ "ok": true, "native": opened })
        }
        "confirm" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let confirm = payload["confirmText"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Confirm")
                .to_owned();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::gpui::open_plugin_confirm(
                id,
                owner.to_owned(),
                title.clone(),
                body.clone(),
                confirm,
            );
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            if !opened {
                let toast = if body.is_empty() {
                    title
                } else {
                    format!("{title}: {body}")
                };
                crate::plugin_api::notifications::show_with_kind(toast, 0);
            }
            json!({ "ok": true, "native": opened, "id": id })
        }
        "openCustom" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let title = payload["title"].as_str().unwrap_or("").to_owned();
            let size = payload["size"].as_str();
            let body = payload["body"].clone();
            let footer = payload["footer"].as_array().cloned().unwrap_or_default();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let opened = crate::components::plugin_modal::open_custom(id, owner.to_owned(), title, size, body, footer);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let opened = false;
            json!({ "ok": true, "native": opened, "id": id })
        }
        "updateCustom" => {
            let id = payload["id"].as_u64().unwrap_or(0);
            let title = payload["title"].as_str().map(str::to_owned);
            let size = payload["size"].as_str();
            let body = payload.get("body").cloned();
            let footer = payload["footer"].as_array().cloned();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let updated = crate::components::plugin_modal::update_custom(id, owner, title, size, body, footer);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let updated = false;
            json!({ "ok": updated, "id": id })
        }
        "closeCustom" | "actionFailed" => {
            let failed = op == "actionFailed";
            let id = payload["id"].as_u64().unwrap_or(0);
            if failed
                && (!plugins::is_enabled("CrashHandler", false, true)
                    || !settings_model::get_or("plugins.CrashHandler.attemptToPreventCrashes", true))
            {
                return json!({ "ok": false, "id": id }).to_string();
            }
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let closed = crate::components::plugin_modal::close_custom(id, owner);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let closed = false;
            if closed && failed {
                super::dispatch_event("equicord:modal-failed", json!({ "owner": owner }));
            }
            json!({ "ok": closed, "id": id })
        }
        _ => Value::Null,
    }
    .to_string()
}

pub(super) fn natives() -> Vec<&'static str> {
    plugins::natives::names()
}

pub(super) fn call_native(shared: &Shared, owner: &str, name: &str, args: &str) -> String {
    if name == "restoreVoicePlayback" && owner != "VoiceMessagesInBackground" {
        return json!({"error": "Only VoiceMessagesInBackground can resume a voice message"}).to_string();
    }
    if name == "messageLoggerFiles" && owner != "MessageLogger" {
        return json!({"error": "Only MessageLogger can manage its archive"}).to_string();
    }
    let mut args: Value = serde_json::from_str(args).unwrap_or_default();
    if name == "removeComposerAttachment" {
        let Some(input) = args.as_array_mut().filter(|args| args.len() == 2) else {
            return json!({"error": "expected a channel and staging key"}).to_string();
        };
        input.push(Value::String(owner.to_owned()));
    }
    // The tray marks which rows this plugin staged, so it needs the caller.
    if name == "getComposerAttachments"
        && let Some(input) = args.as_array_mut().filter(|args| args.len() == 1)
    {
        input.push(Value::String(owner.to_owned()));
    }
    // Only the bridge knows which plugin owns the control or queued picker.
    if name == "finishComposerSubmit" {
        let Some(input) = args.as_array_mut().filter(|args| args.len() == 2) else {
            return json!({"error": "expected a submit ticket and acknowledgment"}).to_string();
        };
        input.push(Value::String(owner.to_owned()));
    }
    if name == "toggleQuickSwitcher"
        && let Some(input) = args.as_array_mut()
        && input.is_empty()
    {
        input.push(Value::Null);
    }
    if matches!(name, "collapseAllFolders" | "toggleFolder" | "setFolderExpanded") {
        let expected = match name {
            "collapseAllFolders" => 0,
            "toggleFolder" => 1,
            _ => 2,
        };
        let Some(input) = args.as_array_mut().filter(|args| args.len() == expected) else {
            return json!({"error": "unexpected folder action arguments"}).to_string();
        };
        input.push(Value::String(owner.to_owned()));
    }
    if matches!(
        name,
        "toggleQuickSwitcher"
            | "openGoLive"
            | "openCaptureSourcePicker"
            | "captureSourceSelection"
            | "selectCaptureSource"
            | "setVoicePanel"
            | "controlVoiceMessage"
            | "controlAudioPlayback"
            | "controlVideo"
            | "openUserSettings"
    ) {
        let Some(input) = args.as_array_mut().filter(|args| args.len() == 1) else {
            return json!({"error": "expected one native action argument"}).to_string();
        };
        input.push(Value::String(owner.to_owned()));
    }
    match plugins::natives::call_scoped(name, &args, || request_scope(shared, owner, false)) {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(super) fn surface_target_json(target: crate::plugin_api::surface_classes::PointerTarget) -> Value {
    let element = |target: &crate::plugin_api::surface_classes::PointerTarget| {
        json!({
            "id": target.id.to_string(),
            "surface": target.surface,
            "bounds": target.bounds,
            "nativeId": target.native_id,
            "nativeKey": target.native_key.map(|key| key.to_string()),
        })
    };
    let mut snapshot = element(&target);
    snapshot["parents"] = Value::Array(target.ancestors().map(element).collect());
    snapshot
}

#[cfg(any(
    all(any(windows, target_os = "linux"), target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(super) fn focus_target_json(target: crate::plugin_api::surface_classes::FocusTarget) -> Value {
    if let Some(element) = target.element {
        return surface_target_json(element);
    }
    let [generation, index] = target.key;
    json!({ "id": format!("focus:{generation}:{index}") })
}

pub(super) fn release_owner(shared: &Shared, name: &str) {
    shared
        .request_owners
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(name);
    gateway::discard_stale_sends();
    crate::components::settings::set_tab(name, false);
    for surface in crate::plugin_api::surface_classes::release(name) {
        super::send(Task::RefreshSurface {
            owner: name.to_owned(),
            surface: surface.to_owned(),
        });
    }
    #[cfg(windows)]
    super::TOOLBOX
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(name);
    let keys: Vec<_> = shared
        .subscriptions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .cloned()
        .collect();
    for (kind, event) in keys {
        unsubscribe(shared, name, &kind, &event);
    }
    shared
        .timers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|_, owner| owner != name);
    shared
        .audio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(owner, ..)| owner != name);
    shared.settings.lock().unwrap_or_else(|e| e.into_inner()).remove(name);
    clear_registries(name);
}

pub(super) fn clear_registries(name: &str) {
    if name == "MessageLogger" {
        plugins::message_logger::cancel_pending();
    }
    crate::components::settings::set_tab(name, false);
    crate::plugin_api::commands::clear_owner(name);
    crate::plugin_api::badges::clear_owner(name);
    crate::plugin_api::nickname_icons::clear_owner(name);
    crate::plugin_api::profile_sections::clear_owner(name);
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        super::shortcuts::remove(name, None);
        crate::patches::instant_screenshare::release_owner(name);
        crate::patches::window_action::release_owner(name);
        if name == "BetterFolders" {
            crate::patches::better_folders::selection::cancel();
        }
        crate::patches::vc_panel_settings::release_owner(name);
        crate::plugin_api::video_playback::release_owner(name);
        crate::plugin_api::voice_playback::release_owner(name);
    }
    crate::plugin_api::member_list_decorators::clear_owner(name);
    crate::plugin_api::extensions::clear_owner(name);
    crate::plugin_api::context_menu::clear_owner(name);
    crate::plugin_api::overlay::update(name, "[]");
    crate::plugin_api::notices::clear_owner(name);
    crate::api::styles::clear_owner(name);
    crate::plugin_api::composer::release_owner(name);
    crate::patches::edit_attachments::paste::listen(name, false);
    crate::plugin_api::notifications::release_owner(name);
    crate::plugin_api::audio_player::clear_owner(name);
    crate::api::local_net::clear_owner(name);
    crate::components::plugin_modal::clear_owner(name);
}

pub(super) fn drop_shared(shared: &Shared, names: impl IntoIterator<Item = &'static str>) {
    shared.request_owners.lock().unwrap_or_else(|e| e.into_inner()).clear();
    gateway::discard_stale_sends();
    super::SUBMIT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    for (id, _) in shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner()).values() {
        gateway::remove(*id);
    }
    #[cfg(windows)]
    super::TOOLBOX.lock().unwrap_or_else(|error| error.into_inner()).clear();
    shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for name in names {
        crate::plugin_api::surface_classes::release(name);
        clear_registries(name);
    }
}

#[cfg(not(feature = "quickjs"))]
pub(super) fn call_json(shared: &Shared, owner: &str, method: &str, args: &[Value]) -> Result<Value, String> {
    let str_arg = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or_default();
    let opt_str = |i: usize| args.get(i).and_then(Value::as_str);
    let u32_arg = |i: usize| args.get(i).and_then(Value::as_u64).unwrap_or_default() as u32;
    let f64_arg = |i: usize| args.get(i).and_then(Value::as_f64).unwrap_or_default();
    let bool_arg = |i: usize| args.get(i).and_then(Value::as_bool).unwrap_or(false);

    Ok(match method {
        "host.surfaceClassesAvailable" => Value::Bool(surface_classes_available(opt_str(0).map(str::to_owned))),
        "host.surfaceData" => Value::String(surface_data(str_arg(0))),
        "host.publishSurfaceProps" => {
            publish_surface_props(owner, str_arg(0), u32_arg(1), str_arg(2)).map_or(Value::Null, Value::String)
        }
        "host.removeSurfaceProvider" => {
            remove_surface_provider(owner, str_arg(0), u32_arg(1));
            Value::Null
        }
        "host.requestSurfaceRefresh" => {
            request_surface_refresh(owner, str_arg(0).to_owned());
            Value::Null
        }
        "host.log" => {
            log_message(owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.getSetting" => get_setting(shared, owner, str_arg(0)).map_or(Value::Null, Value::String),
        "host.setSetting" => Value::Bool(set_setting(shared, owner, str_arg(0), str_arg(1), bool_arg(2))),
        "host.defineSettings" => {
            define_settings(shared, owner, str_arg(0));
            Value::Null
        }
        "host.subscribe" => {
            subscribe(shared, owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.unsubscribe" => {
            unsubscribe(shared, owner, str_arg(0), str_arg(1));
            Value::Null
        }
        "host.setTimer" => json!(set_timer(shared, owner, f64_arg(0))),
        "host.restartTimer" => {
            restart_timer(shared, owner, u32_arg(0), f64_arg(1));
            Value::Null
        }
        "host.clearTimer" => {
            clear_timer(shared, owner, u32_arg(0));
            Value::Null
        }
        "host.readStorage" => read_storage(owner).map_or(Value::Null, Value::String),
        "host.writeStorage" => {
            write_storage(owner, str_arg(0));
            Value::Null
        }
        "host.requestId" => json!(request_id(shared)),
        "host.request" => {
            request(shared, owner, u32_arg(0), str_arg(1), bool_arg(2));
            Value::Null
        }
        "host.jumpToMessageAsync" => {
            jump_to_message(shared, owner, u32_arg(0), str_arg(1), str_arg(2), str_arg(3));
            Value::Null
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        "host.voiceAudioDeviceRequest" => {
            voice_audio_device_request(shared, owner, u32_arg(0), str_arg(1));
            Value::Null
        }
        "host.fetch" => {
            fetch(shared, owner, u32_arg(0), str_arg(1));
            Value::Null
        }
        "host.getUser" => get_user(str_arg(0)).map_or(Value::Null, Value::String),
        "host.pickFile" => {
            pick_file(owner, u32_arg(0));
            Value::Null
        }
        "host.pickFiles" => {
            pick_files(FileRequest::new(shared, owner, u32_arg(0)), str_arg(1), bool_arg(2));
            Value::Null
        }
        "host.readUpload" => {
            read_upload(owner, u32_arg(0), u32_arg(1), f64_arg(2));
            Value::Null
        }
        "host.releaseUpload" => {
            commands::release_upload(owner, u32_arg(0));
            Value::Null
        }
        "host.takeUploadChunk" => Value::String(b64_encode(&take_upload_chunk(owner, u32_arg(0)))),
        "host.saveFile" => {
            save_file(owner, u32_arg(0), str_arg(1).to_owned(), str_arg(2).to_owned());
            Value::Null
        }
        "host.analyzeVoiceMessage" => {
            let request = FileRequest::new(shared, owner, u32_arg(0));
            let encoded = str_arg(1);
            let bytes = (encoded.len() <= audio_player::voice::FILE_LIMIT.div_ceil(3) * 4).then(|| b64_decode(encoded));
            analyze_voice_message(request, bytes.as_deref());
            Value::Null
        }
        #[cfg(windows)]
        "host.prepareVoicePreview" => {
            let encoded = str_arg(1);
            let bytes = (encoded.len() <= audio_player::voice::FILE_LIMIT.div_ceil(3) * 4).then(|| b64_decode(encoded));
            json!(prepare_voice_preview(shared, owner, u32_arg(0), bytes.as_deref()))
        }
        "host.stageAttachment" => {
            let request = FileRequest::new(shared, owner, u32_arg(0));
            let encoded = str_arg(2);
            let bytes = (encoded.len() <= crate::plugin_api::composer::ATTACHMENT_LIMIT.div_ceil(3) * 4)
                .then(|| b64_decode(encoded));
            stage_attachment(
                request,
                str_arg(1),
                bytes.as_deref(),
                opt_str(3).map(str::to_owned),
                opt_str(4),
            );
            Value::Null
        }
        "host.saveBytes" => {
            let bytes = b64_decode(str_arg(2));
            save_bytes(
                owner,
                u32_arg(0),
                str_arg(1).to_owned(),
                bytes,
                bool_arg(3),
                bool_arg(4),
            );
            Value::Null
        }
        "host.image" => {
            let request = FileRequest::new(shared, owner, u32_arg(0));
            let op = str_arg(1);
            let items = args.get(2).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let width = u32_arg(3);
            let height = u32_arg(4);
            match images::stardust::prepare(op, items, width, height) {
                Ok((slot, job)) => match request.image(slot, job) {
                    Ok(()) => Value::Null,
                    Err(err) => json!({ "error": err.to_string() }),
                },
                Err(error) => json!({ "error": error }),
            }
        }
        "host.zip" => {
            let names = args.first().and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let files = args.get(1).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let level = u32_arg(2) as u8;
            let entries: Vec<(String, Vec<u8>)> = names
                .iter()
                .zip(files)
                .map(|(name, file)| {
                    (
                        name.as_str().unwrap_or_default().to_owned(),
                        b64_decode(file.as_str().unwrap_or_default()),
                    )
                })
                .collect();
            Value::String(b64_encode(&zip(&entries, level)))
        }
        "host.storeQuery" => Value::String(store_query(str_arg(0), str_arg(1), str_arg(2))),
        "host.frecencyOp" => Value::String(frecency_op(str_arg(0), str_arg(1))),
        "host.registerCommand" => Value::Bool(register_command(owner, str_arg(0), str_arg(1))),
        "host.unregisterCommand" => {
            unregister_command(owner, str_arg(0));
            Value::Null
        }
        "host.dispatchLocal" => dispatch_local(str_arg(0), str_arg(1)).map_or(Value::Null, Value::String),
        "host.sendBotMessage" => Value::String(send_bot_message(shared, owner, str_arg(0), str_arg(1))),
        "host.generateId" => Value::String(generate_id()),
        "host.takeCommandArgs" => take_command_args(owner, str_arg(0)).map_or(Value::Null, Value::String),
        "host.listCommands" => Value::String(list_commands()),
        "host.dataStoreOp" => Value::String(data_store_op(opt_str(0), str_arg(1), str_arg(2))),
        "host.notificationOp" => Value::String(notification_op(owner, str_arg(0), str_arg(1))),
        "host.memberDecoratorOp" => Value::String(member_decorator_op(owner, str_arg(0), str_arg(1))),
        "host.badgeOp" => Value::String(badge_op(owner, str_arg(0), str_arg(1))),
        "host.settingsTab" => Value::Bool(settings_tab(owner, str_arg(0))),
        "host.iconNames" => json!(icon_names()),
        "host.settingsOp" => Value::String(settings_op(str_arg(0), str_arg(1))),
        "host.pluginInfo" => Value::String(plugin_info(shared, opt_str(0))),
        "host.cloudRequest" => {
            cloud_request(owner, str_arg(0), u32_arg(1), str_arg(2));
            Value::Null
        }
        "host.syncOp" => Value::String(sync_op(str_arg(0), str_arg(1))),
        "host.gatewayOpName" => Value::String(gateway_op_name(f64_arg(0)).to_owned()),
        "host.sendGateway" => Value::String(send_gateway(shared, owner, u32_arg(0) as u8, str_arg(1))),
        "host.updateMessage" => Value::Bool(update_message(str_arg(0), str_arg(1), str_arg(2))),
        "host.overlay" => Value::String(overlay(owner, str_arg(0))),
        "host.extensionOp" => Value::String(extension_op(shared, owner, str_arg(0), str_arg(1))),
        "host.noticeOp" => Value::String(notice_op(owner, str_arg(0), str_arg(1))),
        "host.styleOp" => Value::String(style_op(shared, owner, str_arg(0), str_arg(1))),
        "host.userSettingsOp" => Value::String(user_settings_op(shared, owner, str_arg(0), str_arg(1))),
        "host.audioOp" => {
            audio_op(shared, owner, str_arg(0), u32_arg(1), str_arg(2));
            Value::Null
        }
        "host.audioType" => Value::String(audio_type(str_arg(0)).to_owned()),
        "host.audioNames" => json!(audio_names()),
        "host.soundpacks" => json!(soundpacks()),
        "host.soundpackMap" => json!(soundpack_map(str_arg(0).to_owned())),
        "host.localSocketOp" => Value::String(local_socket_op(owner, str_arg(0), str_arg(1))),
        "host.modalOp" => Value::String(modal_op(owner, str_arg(0), str_arg(1))),
        "host.natives" => json!(natives()),
        "host.callNative" => Value::String(call_native(shared, owner, str_arg(0), str_arg(1))),
        _ => return Err(format!("unknown host method: {method}")),
    })
}

#[cfg(not(feature = "quickjs"))]
pub(super) fn public_fetch(request: &Value, allow: impl FnOnce(&str, &str) -> bool) -> Result<Value, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let url = request["path"].as_str().ok_or("missing URL")?;
    let origin = crate::api::fetch::origin(url)?;
    if !allow(&origin, url) {
        return Err("fetch origin is not granted".into());
    }
    if url.len() > 8192 || request["headers"].to_string().len() > 32768 {
        return Err("request headers or URL too large".into());
    }
    let body = match &request["body"] {
        Value::Null => None,
        Value::String(b64) if b64.len() <= 2 << 20 => Some((
            STANDARD.decode(b64).map_err(|_| "invalid request body")?,
            "application/octet-stream",
        )),
        _ => return Err("invalid or oversized request body".into()),
    };
    let mut response = crate::api::fetch::send(request, body, crate::api::fetch::Mode::Plugin)?;
    response.headers.remove("set-cookie");
    Ok(json!({"status": response.status, "headers": response.headers, "body": STANDARD.encode(response.bytes)}))
}

#[cfg(test)]
mod file_tests {
    use super::*;
    use crate::api::state;
    use crate::bridge::{TASKS, engine::Engine, parse};

    #[test]
    fn saturated_audio_queue_coalesces_only_the_deleted_owners_player() {
        use audio_player::Op;
        let _home = settings_model::tests::Home::new("audio-full");
        let shared = Shared::default();
        audio_op(&shared, "First", "play", 1, "null");
        audio_op(&shared, "Second", "play", 1, "null");
        audio_op(&shared, "First", "pause", 1, "null");
        audio_op(&shared, "First", "pause", 2, "null");
        for _ in 4..MOST_AUDIO_OPS {
            audio_op(&shared, "Other", "stop", 3, "null");
        }
        audio_op(&shared, "First", "delete", 1, "null");
        let queue = shared.audio.lock().unwrap();
        assert_eq!(queue.len(), MOST_AUDIO_OPS - 1);
        assert!(matches!(&queue[0], (owner, 1, Op::Play { .. }, _) if owner == "Second"));
        assert!(matches!(&queue[1], (owner, 2, Op::Pause, _) if owner == "First"));
        assert!(matches!(queue.back(), Some((owner, 1, Op::Delete, _)) if owner == "First"));
    }

    #[cfg(windows)]
    #[test]
    fn voice_preview_cleanup_slots_only_cover_live_reservations() {
        use audio_player::{Op, voice};
        if !voice::available() {
            return;
        }
        let _home = settings_model::tests::Home::new("voice-preview-full");
        let shared = Shared::default();
        let open = |id| {
            assert_eq!(prepare_voice_preview(&shared, "Clip", id, Some(&[1])), None);
            let (_, _, preview, _) = next_audio(&shared).unwrap();
            preview
        };
        let first = open(1);
        let second = open(2);
        for _ in 0..MOST_AUDIO_OPS {
            audio_op(&shared, "Other", "pause", 1, "null");
        }
        let len = || shared.audio.lock().unwrap().len();
        audio_op(&shared, "Unrelated", "delete", 1, "null");
        audio_op(&shared, "Clip", "delete", 3, "null");
        assert_eq!(len(), MOST_AUDIO_OPS);
        for id in [1, 2, 2] {
            audio_op(&shared, "Clip", "delete", id, "null");
        }
        assert_eq!(len(), MOST_AUDIO_OPS + 2);
        let mut queue = shared.audio.lock().unwrap();
        assert!(matches!(queue.pop_back(), Some((owner, 2, Op::Delete, _)) if owner == "Clip"));
        assert!(matches!(queue.pop_back(), Some((owner, 1, Op::Delete, _)) if owner == "Clip"));
        drop(queue);
        state::reset();
        audio_op(&shared, "Clip", "delete", 1, "null");
        assert_eq!(len(), MOST_AUDIO_OPS);
        drop((first, second));
    }

    #[cfg(windows)]
    #[test]
    fn voice_preview_waits_for_a_user_action_and_releases_its_private_player() {
        use audio_player::{Op, take_ops, voice};
        if !voice::available() {
            return;
        }
        let home = settings_model::tests::Home::new("voice-preview-bridge");
        state::reset();
        plugins::natives::register("canPreviewVoiceMessage", |_| Ok(json!(true)));
        let source = parse(
            r#"
            // @name PreviewWorker
            // @enabled true
            let clip;
            const save = (key, value) => equicord.storage.set(key, value);
            equicord.definePlugin({
                start() {
                    const audio = equicord.audio;
                    audio.addAudioProcessor("spy", () => save("leaked", true));
                    try { audio.createVoicePreview("wrong"); } catch (e) { save("type", e instanceof TypeError); }
                    try { audio.createVoicePreview(new Uint8Array(0)); } catch (e) { save("empty", e instanceof RangeError); }
                    clip = audio.createVoicePreview(new Uint8Array([1,2,3]), { onEnded: () => save("ended", true) });
                    save("private", !("audio" in clip) && !("samples" in clip) && !("volume" in clip));
                    clip.waveform.then(value => save("waveform", value));
                },
                gateway: {
                    CLICK() { clip.seek(1); clip.play(); clip.pause(); },
                    CLOSE() {
                        clip.delete();
                        clip.delete();
                        try { clip.play(); } catch (_) { save("disposed", clip.time === null); }
                    },
                }
            });
            "#,
            false,
        )
        .unwrap();
        take_ops();
        let mut engine = Engine::new().unwrap();
        engine.load(source);
        engine.handle(Task::Wake);
        let ops = take_ops();
        assert!(
            matches!(ops.as_slice(), [(owner, 1, Op::Preview(_))] if owner == "PreviewWorker"),
            "{ops:?}"
        );
        assert_eq!(ops[0].2.cancelled(1), Some((1, "expired")));
        let event = |kind, data: &str| Task::AudioEvent {
            plugin: "PreviewWorker".into(),
            id: 1,
            kind,
            data: data.into(),
            scope: RequestScope::account(),
        };
        let action = |name: &str| Task::After {
            event: name.into(),
            data: "{}".into(),
            account: None,
        };
        let commands = || take_ops().into_iter().map(|(_, _, op)| op).collect::<Vec<_>>();
        engine.handle(event("loaded", "null"));
        assert_eq!(commands(), [Op::GetWaveform { request: 1 }]);
        engine.handle(event("state", r#"{"waveform":"AP8="}"#));
        assert!(commands().is_empty());
        engine.handle(action("CLICK"));
        assert_eq!(commands(), [Op::Seek(1.0), Op::Play { looping: false }, Op::Pause]);
        engine.handle(event("ended", "null"));
        assert_eq!(commands(), [Op::Stop]);
        engine.handle(action("CLOSE"));
        assert_eq!(commands(), [Op::Delete]);
        engine.handle(event("ended", "null"));
        assert!(commands().is_empty());
        drop(engine);
        take_ops();
        let storage: Value = serde_json::from_str(&read_storage("PreviewWorker").unwrap()).unwrap();
        assert_eq!(
            storage,
            json!({"type":true,"empty":true,"private":true,"waveform":"AP8=","ended":true,"disposed":true})
        );
        assert!(!home.join("cache/audio").exists());
        plugins::unregister("PreviewWorker");
    }

    #[test]
    fn picked_files_share_one_limit_and_stop_before_reading_for_an_expired_account() {
        let home = settings_model::tests::Home::new("file-budget");
        std::fs::create_dir_all(&*home).unwrap();
        let paths = [home.join("a.txt"), home.join("b.txt")];
        std::fs::write(&paths[0], b"ab").unwrap();
        std::fs::write(&paths[1], b"c").unwrap();
        let scope = RequestScope::account();
        let files = read_picked_files(&paths, &scope, 3).unwrap();
        assert_eq!(
            files,
            [
                json!({"name":"a.txt","bytesBase64":"YWI="}),
                json!({"name":"b.txt","bytesBase64":"Yw=="})
            ]
        );
        assert!(read_picked_files(&paths, &scope, 2).is_err());
        state::reset();
        assert!(read_picked_files(&paths, &scope, 3).is_err());
    }

    #[test]
    fn queued_image_pixels_and_errors_belong_to_one_account_and_worker() {
        let _home = settings_model::tests::Home::new("image-callback");
        state::reset();
        let source = parse(
            r#"
            // @name ImageWorker
            // @enabled true
            equicord.definePlugin({ gateway: {
                DRAW({ tag }) {
                    const save = key => equicord.storage.set(tag + key, true);
                    equicord.images.canvas(1, 1).then(() => save("pixels"), () => save("failed"));
                    equicord.images.decode(new Uint8Array([1])).catch(() => save("error"));
                }
            }});
            "#,
            false,
        )
        .unwrap();
        let mut engine = Engine::new().unwrap();
        engine.load(source);
        let draw = |engine: &mut Engine, tag: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let previous = TASKS.lock().unwrap().replace(tx);
            engine.handle(Task::After {
                event: "DRAW".to_owned(),
                data: json!({"tag":tag}).to_string(),
                account: None,
            });
            let pair = [(); 2].map(|()| rx.recv_timeout(Duration::from_secs(3)));
            *TASKS.lock().unwrap() = previous;
            pair.map(Result::unwrap)
        };

        let old = draw(&mut engine, "old");
        state::reset();
        let (tx, rx) = std::sync::mpsc::channel();
        let previous = TASKS.lock().unwrap().replace(tx);
        for task in old {
            engine.handle(task);
        }
        *TASKS.lock().unwrap() = previous;
        let retired = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(retired.len(), 2);
        for task in retired {
            assert!(matches!(&task, Task::NetworkReply(reply) if reply.json.is_empty()));
            engine.handle(task);
        }
        for task in draw(&mut engine, "new") {
            engine.handle(task);
        }
        let unloaded = draw(&mut engine, "unloaded");
        drop(engine);
        for task in unloaded {
            let Task::Image { request, .. } = task else { panic!() };
            assert!(request.image_target().is_none());
        }
        let storage: Value = serde_json::from_str(&read_storage("ImageWorker").unwrap()).unwrap();
        assert_eq!(storage, json!({"newpixels":true,"newerror":true}));
        plugins::unregister("ImageWorker");
    }

    #[test]
    fn queued_file_results_retire_on_account_change_and_worker_unload() {
        let home = settings_model::tests::Home::new("file-callback");
        state::reset();
        let source = parse(
            r#"
            // @name FileWorker
            // @enabled true
            const settled = [];
            equicord.definePlugin({ gateway: {
                STAGE_FILES() {
                    for (const key of ["active", "retired", "unloaded"]) {
                        equicord.composer.addAttachment("0", "test.txt", new Uint8Array([1]))
                            .catch(() => settled.push(key));
                    }
                },
                CHECK_FILES() { equicord.storage.set("settled", settled); }
            }});
            "#,
            false,
        )
        .unwrap();
        let mut engine = Engine::new().unwrap();
        engine.load(source);
        let diagnostics = || {
            std::fs::read_to_string(home.join("equicord.log"))
                .unwrap_or_default()
                .lines()
                .filter(|line| line.contains("FileWorker:"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(engine.active_count(), 1, "FileWorker did not start: {}", diagnostics());
        let event = |name: &str| Task::After {
            event: name.into(),
            data: "{}".into(),
            account: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let previous = TASKS.lock().unwrap().replace(tx);
        engine.handle(event("STAGE_FILES"));
        *TASKS.lock().unwrap() = previous;
        // The invalid channel produces synchronous rejections without a
        // worker, file picker, UI action or composer mutation.
        let replies: Vec<_> = rx
            .try_iter()
            .filter_map(|task| match task {
                Task::NetworkReply(reply) if reply.file && reply.plugin == "FileWorker" => Some(reply),
                _ => None,
            })
            .collect();
        let [active, retired, unloaded]: [_; 3] = replies.try_into().unwrap_or_else(|replies: Vec<NetworkReply>| {
            panic!("expected 3 file replies, got {}: {}", replies.len(), diagnostics())
        });
        assert!(active.id < retired.id && retired.id < unloaded.id);
        engine.handle(Task::NetworkReply(active));
        let check = |engine: &mut Engine| {
            engine.handle(event("CHECK_FILES"));
            let saved = read_storage("FileWorker").and_then(|data| serde_json::from_str::<Value>(&data).ok());
            assert_eq!(saved, Some(json!({"settled":["active"]})), "{}", diagnostics());
        };
        check(&mut engine);
        state::reset();
        engine.handle(Task::NetworkReply(retired));
        check(&mut engine);
        drop(engine);
        assert!(unloaded.deliver().is_none());
        plugins::unregister("FileWorker");
    }
}

type SettingsWaiters = HashMap<Option<String>, Vec<(String, u32)>>;
pub(super) fn finish_user_settings(shared: &Shared, account: Option<String>, result: Result<String, String>) {
    let json = match crate::plugin_api::user_settings::fill_proto(account.as_deref(), result) {
        Ok(loaded) => json!({ "value": loaded }),
        Err(error) => json!({ "error": error }),
    }
    .to_string();
    let waiters = shared
        .user_settings_waiters
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&account)
        .unwrap_or_default();
    for (plugin, id) in waiters {
        super::send(Task::Settled {
            plugin,
            id,
            json: json.clone(),
        });
    }
}
