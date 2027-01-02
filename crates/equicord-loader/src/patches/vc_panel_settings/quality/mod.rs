//! Display Phoenix's live radio choices, including Source resolution. A
//! click, or setStreamQuality, can only invoke the native action with a
//! choice the native mapper offers for this account's own active stream.
//! The getter returns the latest observation for the active panel and voice session.

mod locate;

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

use super::{PANEL, Panel, streams};
use crate::api::{RequestScope, state};
use crate::components::gpui::{Div, Gpui};
use crate::patches::limitless_screenshare::require_native_quality;
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::image::Image;

struct Model {
    controller: streams::Controller,
    choices: usize,
    map: usize,
    release: usize,
    choose: usize,
}

static MODEL: OnceLock<Model> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Choice {
    kind: u32,
    value: u32,
    selected: bool,
}

const FPS: u32 = 0;
const RESOLUTION: u32 = 1;

#[repr(C)]
struct Row {
    kind: u32,
    value: u32,
    action: u32,
    payload: u32,
    selected: u8,
}

const _: () = assert!(size_of::<Row>() == 20 && align_of::<Row>() == 4);

#[repr(C)]
#[derive(Default)]
struct Rows {
    capacity: usize,
    data: *const Row,
    len: usize,
}

impl Rows {
    fn valid(&self) -> bool {
        (1..=64).contains(&self.len) && self.len <= self.capacity && !self.data.is_null() && self.data.is_aligned()
    }
}

type Get = unsafe extern "C-unwind" fn(*mut Rows, *mut c_void) -> *mut Rows;
type Map = unsafe extern "C-unwind" fn(*mut Rows, *const Row, *const Row) -> *mut Rows;
type Release = unsafe extern "C-unwind" fn(*mut Rows, usize, usize);
type Apply = unsafe extern "C-unwind" fn(u32, u32, *mut c_void);

struct NativeRows(Rows, Release);

impl Drop for NativeRows {
    fn drop(&mut self) {
        // SAFETY: both vectors own buffers allocated by Phoenix. Its own two
        // cleanup paths use this deallocator and the same verified layout.
        unsafe { (self.1)(&raw mut self.0, align_of::<Row>(), size_of::<Row>()) };
    }
}

fn read_choices(rows: &[Row]) -> Option<Vec<Choice>> {
    let mut choices = Vec::<Choice>::new();
    for row in rows {
        if row.kind > RESOLUTION || row.selected > 1 || (row.kind == FPS && row.value == 0) {
            return None;
        }
        // Phoenix maps upsells and disabled choices to separate actions.
        if matches!(row.action, 2 | 3) {
            continue;
        }
        if row.action != row.kind
            || row.payload != row.value
            || choices
                .iter()
                .any(|c| c.kind == row.kind && (c.value == row.value || (c.selected && row.selected == 1)))
        {
            return None;
        }
        choices.push(Choice {
            kind: row.kind,
            value: row.value,
            selected: row.selected == 1,
        });
    }
    (!choices.is_empty()).then_some(choices)
}

impl Model {
    unsafe fn read(&self, app: *mut c_void) -> Option<Vec<Choice>> {
        let _eligibility = require_native_quality();
        // SAFETY: the caller is on the GPUI thread with a live app. Resolve
        // the optional service first. Use the native mapper, which accounts
        // for this call's permissions, and copy only the public radio values.
        unsafe {
            let store = self.controller.current(app)?;
            let get: Get = std::mem::transmute(self.choices);
            let map: Map = std::mem::transmute(self.map);
            let release: Release = std::mem::transmute(self.release);
            let mut source = NativeRows(Rows::default(), release);
            get(&raw mut source.0, store);
            if !source.0.valid() {
                return None;
            }
            let mut mapped = NativeRows(Rows::default(), release);
            map(&raw mut mapped.0, source.0.data, source.0.data.add(source.0.len));
            if !mapped.0.valid() || mapped.0.len != source.0.len {
                return None;
            }
            read_choices(std::slice::from_raw_parts(mapped.0.data, mapped.0.len))
        }
    }
}

pub(super) struct Snapshot {
    channel: u64,
    pub(super) session: u64,
    token: u64,
    choices: Vec<Choice>,
}

impl Snapshot {
    fn describe(&self) -> Value {
        let values = |kind| {
            self.choices
                .iter()
                .filter(|c| c.kind == kind)
                .map(|c| c.value)
                .collect::<Vec<_>>()
        };
        let selected = |kind| {
            self.choices
                .iter()
                .find(|c| c.kind == kind && c.selected)
                .map(|c| c.value)
        };
        json!({
            "frameRates": values(FPS), "resolutions": values(RESOLUTION),
            "frameRate": selected(FPS), "resolution": selected(RESOLUTION)
        })
    }

    fn valid(&self) -> bool {
        state::voice_connection().is_some_and(|v| v.channel == self.channel && v.stream() == Some(self.session))
    }

    pub(super) fn render(&self, g: &Gpui, mut card: Div, text: [f32; 4], labels: [&str; 3]) -> Div {
        let [rate, resolution, source] = labels;
        let hover = g
            .theme_color("interactive-background-hover")
            .unwrap_or([0.0, 0.0, 1.0, 0.1]);
        for (kind, label) in [(FPS, rate), (RESOLUTION, resolution)] {
            if !self.choices.iter().any(|c| c.kind == kind) {
                continue;
            }
            card = g.child(card, g.text(label, 13.0, 500.0, text));
            let mut choices = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.flex_wrap, 1u8);
                style.px::<2>(style.layout.gap, 4.0);
            });
            for (index, choice) in self.choices.iter().enumerate().filter(|(_, c)| c.kind == kind) {
                let label = match (kind, choice.value) {
                    (RESOLUTION, 0) => source.to_owned(),
                    (RESOLUTION, height) => format!("{height}p"),
                    (_, fps) => fps.to_string(),
                };
                let label = if choice.selected { format!("✓ {label}") } else { label };
                let item = g.child(g.div(), g.text(&label, 13.0, 500.0, text));
                let item = g.style(item, |style| {
                    style.px::<4>(style.layout.padding, 4.0);
                    style.px::<4>(style.layout.corner_radii, 4.0);
                    if choice.selected {
                        style.background(hover);
                    } else {
                        style.put(style.layout.mouse_cursor, 5u8);
                    }
                });
                let item = if choice.selected {
                    item
                } else {
                    g.attach_anchored_click(g.hover_background(item, hover), [self.token, index as u64], click)
                };
                choices = g.child(choices, item);
            }
            card = g.child(card, choices);
        }
        card
    }
}

fn enabled(panel: &Panel) -> bool {
    panel.owners.first().is_some_and(|(_, options)| options.stream_quality)
}

fn current() -> Option<Arc<Snapshot>> {
    let panel = PANEL.lock().ok()?;
    let snapshot = panel.quality.clone()?;
    if !enabled(&panel) || !panel.in_window(Gpui::main_window()) {
        return None;
    }
    drop(panel);
    snapshot.valid().then_some(snapshot)
}

pub(super) unsafe fn observe(window: usize, app: *mut c_void) {
    let Some(model) = MODEL.get() else { return };
    if app.is_null() || window == 0 || window != Gpui::main_window() {
        return;
    }
    let Ok(panel) = PANEL.lock() else { return };
    if !enabled(&panel) {
        return;
    }
    drop(panel);
    let voice = state::voice_connection();
    let Ok(mut panel) = PANEL.lock() else { return };
    panel.sync_connection(voice.map(|v| v.joined));
    let generation = panel.generation;
    drop(panel);
    let observed = voice.and_then(|voice| {
        let session = voice.stream()?;
        // SAFETY: the panel render supplies the main window's live app.
        let choices = unsafe { model.read(app) }?;
        Some((voice.channel, session, choices))
    });
    let Ok(mut panel) = PANEL.lock() else { return };
    if generation != panel.generation || !enabled(&panel) {
        return;
    }
    let Some((channel, session, choices)) = observed else {
        panel.quality = None;
        return;
    };
    if panel
        .quality
        .as_ref()
        .is_some_and(|s| s.channel == channel && s.session == session && s.choices == choices)
    {
        return;
    }
    panel.quality = Some(Arc::new(Snapshot {
        channel,
        session,
        token: NEXT.fetch_add(1, Ordering::Relaxed),
        choices,
    }));
}

fn click([token, index]: [u64; 2], bounds: [f32; 4], window: *mut c_void, app: *mut c_void) {
    if !super::live_click(bounds, window, app) {
        return;
    }
    let (Some(model), Some(snapshot)) = (MODEL.get(), current()) else {
        return;
    };
    let Some(choice) = snapshot.choices.get(index as usize).filter(|c| !c.selected) else {
        return;
    };
    if snapshot.token != token {
        return;
    }
    // SAFETY: re-query the active native stream from the foreground click.
    let fresh = unsafe { streams::sharing(app).then(|| model.read(app)).flatten() };
    if fresh.as_ref() != Some(&snapshot.choices) || !snapshot.valid() {
        Gpui::notify_user_panels(app);
        return;
    }
    let Ok(mut panel) = PANEL.lock() else { return };
    if panel.expanded != Some(true) || panel.quality.as_ref().is_none_or(|s| s.token != token) {
        return;
    }
    panel.quality = None;
    drop(panel);
    // SAFETY: only the exact enabled row still offered by the native
    // mapper can reach this menu callback. No plugin supplies these values.
    unsafe {
        let _eligibility = require_native_quality();
        let apply: Apply = std::mem::transmute(model.choose);
        apply(choice.kind, choice.value, app);
    }
    Gpui::notify_user_panels(app);
}

pub(super) fn available() -> bool {
    MODEL.get().is_some() && streams::available()
}

#[derive(Debug, PartialEq, Eq)]
struct Request {
    channel: u64,
    /// (kind, value) pairs, frame rate first, then resolution.
    wanted: Vec<(u32, u32)>,
}

fn request(args: &Value) -> Result<Request, String> {
    let channel = args[0]
        .as_str()
        .and_then(|id| id.parse::<u64>().ok())
        .filter(|&id| id != 0)
        .ok_or("Expected a voice channel ID")?;
    let options = args[1].as_object().ok_or("Expected stream quality options")?;
    let mut wanted = Vec::new();
    for (key, value) in options {
        let kind = match key.as_str() {
            "frameRate" => FPS,
            "resolution" => RESOLUTION,
            _ => return Err(format!("Unknown stream quality option {key}")),
        };
        if value.is_null() {
            continue;
        }
        let value = value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|&value| kind == RESOLUTION || value > 0)
            .ok_or_else(|| format!("Expected a whole number for {key}"))?;
        wanted.push((kind, value));
    }
    if wanted.is_empty() {
        return Err("Expected a frameRate or resolution".into());
    }
    wanted.sort_unstable();
    Ok(Request { channel, wanted })
}

// Every requested value must be one of the native mapper's enabled rows.
// An upsell or a disabled row is never offered, so never planned.
fn plan(choices: &[Choice], wanted: &[(u32, u32)]) -> Option<Vec<Choice>> {
    wanted
        .iter()
        .map(|&(kind, value)| choices.iter().find(|c| c.kind == kind && c.value == value).copied())
        .collect()
}

fn owned_stream(scope: &RequestScope, channel: u64) -> Option<u64> {
    if !scope.active() {
        return None;
    }
    state::voice_connection()
        .filter(|voice| voice.channel == channel)
        .and_then(|voice| voice.stream())
}

impl Model {
    /// # Safety
    /// Runs on the GPUI thread with the live app.
    unsafe fn apply(&self, request: &Request, session: u64, scope: &RequestScope, app: *mut c_void) -> bool {
        let current = || owned_stream(scope, request.channel) == Some(session);
        // SAFETY: the caller supplies the live app. Each read re-queries the
        // account's own stream key and the native mapper's offered rows.
        let offered = || unsafe { streams::sharing(app).then(|| self.read(app)).flatten() };
        if !current() || offered().and_then(|choices| plan(&choices, &request.wanted)).is_none() {
            return false;
        }
        for &(kind, value) in &request.wanted {
            // Choosing one value can change which others the mapper offers.
            let Some(choice) = offered().and_then(|choices| plan(&choices, &[(kind, value)])) else {
                return false;
            };
            if !current() {
                return false;
            }
            if choice[0].selected {
                continue;
            }
            // SAFETY: the same menu callback a click invokes, with a row
            // the mapper offers for this stream at this moment.
            unsafe {
                let _eligibility = require_native_quality();
                let apply: Apply = std::mem::transmute(self.choose);
                apply(kind, value, app);
            }
        }
        true
    }
}

fn set(args: &Value, scope: RequestScope) -> Result<Value, String> {
    let request = request(args)?;
    let account = state::account_generation();
    let Some(session) = owned_stream(&scope, request.channel).filter(|_| available()) else {
        return Ok(false.into());
    };
    let queued = notifications::run_on_app(move |app| {
        if !scope.active() {
            return;
        }
        let Some(model) = MODEL.get() else { return };
        // SAFETY: queued app tasks run on the GPUI thread with the live app.
        let applied = unsafe { model.apply(&request, session, &scope, app) };
        if !scope.active() {
            return;
        }
        if let Ok(mut panel) = PANEL.lock() {
            panel.quality = None;
        }
        Gpui::notify_user_panels(app);
        let value = |kind| request.wanted.iter().find(|w| w.0 == kind).map(|w| w.1);
        crate::bridge::dispatch_account_event(
            "equicord:stream-quality",
            json!({
                "channelId": request.channel.to_string(), "applied": applied,
                "frameRate": value(FPS), "resolution": value(RESOLUTION),
            }),
            account,
        );
    });
    if queued {
        notifications::wake();
    }
    Ok(queued.into())
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let model = locate::locate(image)?;
    MODEL.set(model).map_err(|_| "stream quality already installed")?;
    natives::register("getStreamQuality", |args| {
        let id = args[0].as_str().ok_or("Expected a channel ID")?;
        Ok(current()
            .filter(|s| s.channel.to_string() == id)
            .map_or(Value::Null, |s| s.describe()))
    });
    natives::register("canSetStreamQuality", |_| Ok(available().into()));
    natives::register_scoped("setStreamQuality", set);
    Ok(())
}

#[cfg(test)]
mod tests;
