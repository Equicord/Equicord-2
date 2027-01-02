pub(crate) mod audio;
mod camera;
mod devices;
mod levels;
mod quality;
mod source;
mod streams;

use std::cell::Cell;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use super::locate::{caller_functions, functions_referencing};
use crate::api::state;
use crate::components::gpui::{Div, Gpui};
use crate::plugin_api::{localization, notifications, user_area, user_settings};
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::Op;

fn locate(image: &Image) -> Result<usize, String> {
    let output = functions_referencing(image, b"output volume");
    let sliders = functions_referencing(image, b"voice_output_volume_setting");
    let mut targets = Vec::new();
    for target in functions_referencing(image, b"voice_input_volume_setting")
        .intersection(&functions_referencing(image, b"microphone setting"))
        .copied()
    {
        let Some((_, end)) = image.function_bounds(target) else {
            continue;
        };
        let mut loads = [false; 2];
        let mut tables = Vec::new();
        let mut microphone = None;
        let mut speakers = None;
        flow::walk::<()>(image, target, end, |ins, state| {
            match ins.op {
                Op::Load { mem, size, .. } => {
                    let address = state.address(mem, 0);
                    loads[0] |= size == 4
                        && matches!(
                            address,
                            Value::Argument(1)
                                | Value::Offset {
                                    from: Holder::Argument(1),
                                    offset: 0
                                }
                        );
                    loads[1] |= size == 1
                        && matches!(
                            address,
                            Value::Offset {
                                from: Holder::Argument(1),
                                offset: 8
                            }
                        );
                }
                Op::Address { target: table, .. } => {
                    let branch = |offset| {
                        let delta = image.read_uint(table + offset, 4)? as i32;
                        table
                            .checked_add_signed(delta as isize)
                            .filter(|at| (ins.at..end).contains(at))
                    };
                    if let (Some(input), Some(output)) = (branch(0), branch(4))
                        && branch(8) == Some(input)
                        && branch(16) == Some(input)
                    {
                        tables.push((input, output));
                    }
                }
                Op::Call(_) => {
                    if state.argument(0) == Value::Argument(2)
                        && let Value::Address(label) = state.argument(1)
                        && image.read(label, 18) == Some(b"microphone setting")
                    {
                        microphone = Some(ins.at);
                    }
                    if state.argument(5) == Value::Argument(2)
                        && image
                            .branches(ins.at, ins.next(), Callees::CALLS)
                            .iter()
                            .any(|(_, callee)| {
                                output.contains(callee) && !caller_functions(image, *callee).is_disjoint(&sliders)
                            })
                    {
                        speakers = Some(ins.at);
                    }
                }
                _ => {}
            }
            ControlFlow::Continue(())
        });
        if loads == [true, true]
            && let [(input, output)] = tables[..]
            && let (Some(mic), Some(out)) = (microphone, speakers)
            && input < mic
            && mic < output
            && output < out
        {
            targets.push(target);
        }
    }
    let [target] = targets[..] else {
        return Err("voice slider dispatch not unique".into());
    };
    arguments::forwards(image, target, 3).map_err(|e| e.describe("voice sliders"))?;
    Ok(target)
}

static TARGET: AtomicUsize = AtomicUsize::new(0);
static PANEL: LazyLock<Mutex<Panel>> = LazyLock::new(|| Mutex::new(Panel::default()));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Options {
    enabled: [bool; 2],
    devices: [bool; 2],
    manage_streams: bool,
    change_source: bool,
    camera: bool,
    stream_quality: bool,
    headers: [bool; 2],
    expanded: bool,
}

fn registration(args: &serde_json::Value) -> Result<(&str, Option<Options>), String> {
    let owner = args[1]
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or("Missing owner")?;
    if args[0].is_null() {
        return Ok((owner, None));
    }
    let settings = args[0].as_object().ok_or("Expected voice panel settings")?;
    let flag = |key: &str, default| {
        settings.get(key).map_or(Ok(default), |v| {
            v.as_bool().ok_or_else(|| format!("Expected a boolean for {key}"))
        })
    };
    let options = Options {
        enabled: [flag("inputVolume", true)?, flag("outputVolume", true)?],
        devices: [flag("inputDevice", false)?, flag("outputDevice", false)?],
        manage_streams: flag("manageStreams", false)?,
        change_source: flag("changeSource", false)?,
        camera: flag("cameraDevice", false)?,
        stream_quality: flag("streamQuality", false)?,
        headers: [
            flag("showInputVolumeHeader", true)?,
            flag("showOutputVolumeHeader", true)?,
        ],
        expanded: flag("expanded", false)?,
    };
    Ok((
        owner,
        (options.enabled.contains(&true)
            || options.devices.contains(&true)
            || options.manage_streams
            || options.change_source
            || options.camera
            || options.stream_quality)
            .then_some(options),
    ))
}

#[derive(Default)]
struct Panel {
    owners: Vec<(String, Options)>,
    generation: u64,
    window: usize,
    joined: Option<u64>,
    expanded: Option<bool>,
    levels: [Option<f32>; 2],
    drag: Option<(usize, f32)>,
    quality: Option<Arc<quality::Snapshot>>,
}

#[repr(C)]
struct Change {
    value: f32,
    previous: f32,
    committed: u8,
    padding: [u8; 3],
}

const INPUT: &str = "vc-panel-input";
const OUTPUT: &str = "vc-panel-output";

impl Panel {
    // Only one set of controls is drawn. Preserve the registration order on updates.
    fn set(&mut self, owner: &str, options: Option<Options>) -> bool {
        let first = self.owners.first().cloned();
        match (self.owners.iter().position(|(name, _)| name == owner), options) {
            (Some(i), Some(options)) => self.owners[i].1 = options,
            (None, Some(options)) => self.owners.push((owner.to_owned(), options)),
            (Some(i), None) => {
                self.owners.remove(i);
            }
            (None, None) => return false,
        }
        if self.owners.first() == first.as_ref() {
            return false;
        }
        self.reset();
        true
    }

    fn retire_controls(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.drag = None;
        self.quality = None;
    }

    fn reset(&mut self) {
        self.retire_controls();
        self.joined = None;
        self.expanded = None;
        self.levels = [None; 2];
    }

    fn sync_window(&mut self, window: usize) {
        if window != self.window {
            self.reset();
            self.window = window;
        }
    }

    fn in_window(&self, window: usize) -> bool {
        window != 0 && window == self.window
    }

    fn toggle(&mut self, arg: &str, joined: Option<u64>) -> bool {
        if self.current(arg, joined) != Some("toggle") {
            return false;
        }
        self.retire_controls();
        self.expanded = Some(!self.expanded.unwrap_or_default());
        true
    }

    fn sync_connection(&mut self, joined: Option<u64>) {
        if joined != self.joined {
            self.reset();
            self.joined = joined;
        }
    }

    fn controls(&mut self, joined: Option<u64>) -> Option<Controls> {
        let options = self.owners.first()?.1;
        self.sync_connection(joined);
        joined?;
        let expanded = *self.expanded.get_or_insert(options.expanded);
        let mut levels = self.levels;
        if let Some((i, value)) = self.drag {
            levels[i] = Some(value);
        }
        Some(Controls {
            generation: self.generation,
            options,
            expanded,
            levels,
            stream: None,
            change_source: None,
            camera: None,
            quality: self.quality.clone(),
        })
    }

    fn current<'a>(&self, arg: &'a str, joined: Option<u64>) -> Option<&'a str> {
        let (generation, id) = arg.split_once(':')?;
        (joined.is_some() && self.joined == joined && generation.parse() == Ok(self.generation)).then_some(id)
    }

    fn active(&self, generation: u64, joined: Option<u64>) -> Option<Options> {
        let joined = joined?;
        if self.generation != generation || self.expanded != Some(true) || self.joined != Some(joined) {
            return None;
        }
        Some(self.owners.first()?.1)
    }

    fn device_enabled(&self, generation: u64, index: usize, joined: Option<u64>) -> bool {
        self.active(generation, joined)
            .is_some_and(|options| options.devices.get(index) == Some(&true))
    }

    fn stream_enabled(&self, generation: u64, joined: Option<u64>) -> bool {
        self.active(generation, joined)
            .is_some_and(|options| options.manage_streams)
    }

    fn slide(&mut self, arg: &str, fraction: f32) {
        let (index, max) = match arg {
            INPUT => (0, 100.0),
            OUTPUT => (1, 200.0),
            _ => return,
        };
        if fraction.is_finite() {
            self.drag = Some((index, (fraction.clamp(0.0, 1.0) * max).round()));
        }
    }

    fn finish(&mut self, arg: &str, joined: Option<u64>, focused: bool) -> Option<(u8, Change)> {
        let id = self.current(arg, joined)?;
        let (index, _) = self.drag?;
        if [INPUT, OUTPUT].get(index) != Some(&id) {
            return None;
        }
        if !focused || self.expanded != Some(true) {
            self.drag = None;
            return None;
        }
        self.release()
    }

    fn release(&mut self) -> Option<(u8, Change)> {
        let (index, value) = self.drag.take()?;
        let previous = self.levels[index].replace(value).unwrap_or(value);
        Some((
            index as u8,
            Change {
                value,
                previous,
                committed: 1,
                padding: [0; 3],
            },
        ))
    }
}

pub fn install(image: &Image) -> String {
    if !user_area::panels_available() || !notifications::app_tasks_available() {
        return "Voice panel: user panels unavailable".into();
    }
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("Voice panel: {error}"),
    };
    TARGET.store(target, Ordering::Release);
    let levels = levels::install(image, target);
    let devices = devices::install(image);
    let streams = streams::install(image);
    let source = source::install(image);
    let camera = camera::install(image);
    let quality = quality::install(image);
    natives::register("setVoicePanel", |args| {
        let (owner, options) = registration(args)?;
        if options.is_some_and(|o| {
            (o.devices.contains(&true) && !devices::available())
                || (o.manage_streams && !streams::available())
                || (o.change_source && !source::available())
                || (o.camera && !camera::available())
                || (o.stream_quality && !quality::available())
        }) {
            return Ok(false.into());
        }
        set(owner, options);
        Ok(true.into())
    });
    let status = |result: Result<(), String>| {
        result.map_or_else(|reason| format!("unavailable ({reason})"), |()| "ready".to_owned())
    };
    format!(
        "Voice panel: volume controls ready, levels {}, devices {}, streams {}, source {}, camera {}, quality {}",
        status(levels),
        status(devices),
        status(streams),
        status(source),
        status(camera),
        status(quality)
    )
}

fn set(owner: &str, options: Option<Options>) {
    let changed = PANEL.lock().unwrap_or_else(|e| e.into_inner()).set(owner, options);
    if changed && notifications::on_app(Gpui::notify_user_panels).is_ok() {
        notifications::wake();
    }
}

pub(crate) fn release_owner(name: &str) {
    set(name, None);
}

pub(crate) fn clear_account() {
    PANEL.lock().unwrap_or_else(|e| e.into_inner()).reset();
}

/// # Safety
/// The caller borrows the live GPUI App on its owning thread.
pub(crate) unsafe fn app_capture_picker_available(app: *mut c_void) -> bool {
    !app.is_null() && unsafe { source::app_picker_available(app) }
}

/// The live stock Go Live chooser's entity ID, if one is open.
///
/// # Safety
/// The caller borrows the live GPUI App on its owning thread.
pub(crate) unsafe fn capture_picker_identity(app: *mut c_void) -> Option<u64> {
    unsafe { source::current_picker(app) }
}

thread_local! {
    static DRAWING: Cell<usize> = const { Cell::new(0) };
}

struct Draw(usize);

impl Drop for Draw {
    fn drop(&mut self) {
        DRAWING.set(self.0);
    }
}

impl Draw {
    fn begin(window: usize) -> Self {
        Self(DRAWING.replace(window))
    }
}

/// # Safety
/// The user panel renderer provides its current Window and App.
pub(crate) unsafe fn panel_render(window: usize, app: *mut c_void) -> (impl Drop, impl Drop, impl Drop) {
    let main = Gpui::main_window();
    if let Ok(mut panel) = PANEL.lock() {
        panel.sync_window(main);
    }
    // Secondary windows may draw their own UserPanels. A nested draw
    // cannot reuse a main-window strip or change its click destination.
    let draw = Draw::begin(if app.is_null() { 0 } else { window });
    // SAFETY: the native menu models are read only during this borrow.
    unsafe {
        levels::observe(window, app);
        quality::observe(window, app);
        (draw, source::render(window, app), camera::render(window))
    }
}

pub(crate) fn controls() -> Option<Controls> {
    let window = DRAWING.get();
    if TARGET.load(Ordering::Acquire) == 0 || window == 0 || window != Gpui::main_window() {
        return None;
    }
    let panel = PANEL.lock().ok()?;
    if panel.owners.is_empty() || !panel.in_window(window) {
        return None;
    }
    drop(panel);
    let voice = state::voice_connection();
    let mut controls = PANEL.lock().ok()?.controls(voice.map(|v| v.joined))?;
    let voice = voice?;
    let options = controls.options;
    let sharing = voice.stream();
    controls.quality = controls.quality.filter(|quality| sharing == Some(quality.session));
    controls.stream = sharing.filter(|_| options.manage_streams);
    controls.change_source =
        sharing.filter(|&stream| options.change_source && source::claim(controls.generation, stream));
    if options.camera {
        controls.camera = camera::claim(voice.joined);
    }
    (controls.quality.is_some()
        || controls.stream.is_some()
        || controls.change_source.is_some()
        || controls.camera.is_some()
        || options.enabled.contains(&true)
        || options.devices.contains(&true))
    .then_some(controls)
}

fn live_click(bounds: [f32; 4], window: *mut c_void, app: *mut c_void) -> bool {
    !app.is_null()
        && !window.is_null()
        && window as usize == Gpui::main_window()
        && devices::valid_bounds(bounds)
        && notifications::card::focused()
        && PANEL.lock().is_ok_and(|panel| panel.in_window(window.addr()))
}

fn slide(arg: &str, fraction: f32, _: *mut c_void) {
    let joined = state::voice_connection().map(|v| v.joined);
    if let Ok(mut panel) = PANEL.lock()
        && panel.in_window(Gpui::main_window())
        && panel.expanded == Some(true)
        && let Some(id) = panel.current(arg, joined)
    {
        panel.slide(id, fraction);
    }
}

pub fn finish(handler: usize, arg: &str, app: *mut c_void) {
    if handler != slide as *const () as usize || app.is_null() {
        return;
    }
    let joined = state::voice_connection().map(|v| v.joined);
    let focused = notifications::card::focused();
    let Ok(mut panel) = PANEL.lock() else { return };
    if !panel.in_window(Gpui::main_window()) {
        return;
    }
    let Some((kind, change)) = panel.finish(arg, joined, focused) else {
        return;
    };
    drop(panel);
    let target = TARGET.load(Ordering::Acquire);
    if target == 0 {
        return;
    }
    // SAFETY: both native slider listeners pass the selector, a borrowed change and the live GPUI app.
    let apply: extern "C-unwind" fn(u8, &Change, *mut c_void) = unsafe { std::mem::transmute(target) };
    apply(kind, &change, app);
}

fn toggle(arg: &str, app: *mut c_void) {
    let joined = state::voice_connection().map(|v| v.joined);
    if let Ok(mut panel) = PANEL.lock()
        && panel.in_window(Gpui::main_window())
        && panel.toggle(arg, joined)
    {
        drop(panel);
        Gpui::notify_user_panels(app);
    }
}

fn labels() -> [String; 11] {
    const TEXT: [&str; 11] = [
        "Voice Settings",
        "Input Volume",
        "Output Volume",
        "Input Device",
        "Output Device",
        "Stream Settings",
        "More Camera Options",
        "Frame Rate",
        "Resolution",
        "Source",
        "Change Stream",
    ];
    thread_local! {
        static LABELS: std::cell::RefCell<(String, [String; 11])> = Default::default();
    }
    let locale = user_settings::get_setting("localization", "locale");
    let language = locale.as_str().unwrap_or("en-US");
    LABELS.with_borrow_mut(|cached| {
        if cached.0 != language || cached.1[0].is_empty() {
            let labels = localization::native_labels(
                &serde_json::json!({"common": TEXT, "app": ["Input Device", "Output Device"], "voice": ["Stream Settings", "Frame Rate", "Resolution", "Change Stream"]}),
            );
            *cached = (
                language.to_owned(),
                TEXT.map(|key| labels[key].as_str().unwrap_or(key).to_owned()),
            );
        }
        cached.1.clone()
    })
}

pub(crate) struct Controls {
    generation: u64,
    options: Options,
    expanded: bool,
    levels: [Option<f32>; 2],
    stream: Option<u64>,
    change_source: Option<u64>,
    camera: Option<u64>,
    quality: Option<Arc<quality::Snapshot>>,
}

impl Controls {
    pub(crate) fn render(self, g: &Gpui) -> Div {
        let bg = g.theme_color("background-base-low").unwrap_or([0.64, 0.07, 0.15, 1.0]);
        let text = g.theme_color("text-default").unwrap_or([0.0, 0.0, 0.94, 1.0]);
        let mut card = g.card(6.0, 10.0, bg, true);
        let [
            title,
            input,
            output,
            microphone,
            speakers,
            stream,
            camera,
            rate,
            resolution,
            source,
            change_source,
        ] = labels();
        let arrow = if self.expanded { "▾" } else { "▸" };
        let header = g.text(&format!("{arrow}  {title}"), 14.0, 600.0, text);
        let header = g.style(g.child(g.div(), header), |style| {
            style.put(style.layout.mouse_cursor, 5u8)
        });
        let arg = |id| format!("{}:{id}", self.generation);
        card = g.child(card, g.attach_left_click_owned(header, &arg("toggle"), toggle));
        if !self.expanded {
            return card;
        }
        let picker = |title: &str| {
            let label = g.text(&format!("{title}  ▾"), 13.0, 500.0, text);
            let row = g.style(g.child(g.div(), label), |style| {
                style.put(style.layout.mouse_cursor, 5u8);
                style.px::<4>(style.layout.padding, 4.0);
                style.px::<4>(style.layout.corner_radii, 4.0);
            });
            let hover = g
                .theme_color("interactive-background-hover")
                .unwrap_or([0.0, 0.0, 1.0, 0.1]);
            g.hover_background(row, hover)
        };
        if let Some(token) = self.camera {
            card = g.child(
                card,
                g.attach_anchored_click(picker(&camera), [self.generation, token], camera::click),
            );
        }
        if let Some(session) = self.stream {
            card = g.child(
                card,
                g.attach_anchored_click(picker(&stream), [self.generation, session], streams::click),
            );
        }
        if let Some(session) = self.change_source {
            card = g.child(
                card,
                g.attach_anchored_click(picker(&change_source), [self.generation, session], source::click),
            );
        }
        if let Some(quality) = self.quality {
            card = quality.render(g, card, text, [&rate, &resolution, &source]);
        }
        for (index, id, title, device, max) in [
            (1, OUTPUT, output, speakers, 200.0),
            (0, INPUT, input, microphone, 100.0),
        ] {
            if self.options.devices[index] {
                card = g.child(
                    card,
                    g.attach_anchored_click(picker(&device), [self.generation, index as u64], devices::click),
                );
            }
            if !self.options.enabled[index] {
                continue;
            }
            let value = self.levels[index];
            let shown = value.map(|v| format!("{v:.0}%")).unwrap_or_default();
            let header = self.options.headers[index];
            if header {
                card = g.child(card, g.text(&format!("{title}  {shown}"), 13.0, 500.0, text));
            }
            let middle = if !header {
                title.as_str()
            } else if index == 0 {
                "50%"
            } else {
                "100%"
            };
            let marks = [
                (0.0, "0%"),
                (max / 2.0, middle),
                (max, if index == 0 { "100%" } else { "200%" }),
            ];
            card = g.child(card, g.slider(value, &marks, false, &shown, &arg(id), slide));
        }
        card
    }
}

#[test]
fn vc_panel_settings_only_follows_our_voice_channel() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"848339671629299742","username":"thororen"}}"#);
    state::ingest("VOICE_STATE_UPDATE", r#"{"user_id":"1","channel_id":"2"}"#);
    assert!(!state::in_voice());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"848339671629299742","channel_id":"2"}"#,
    );
    assert!(state::in_voice());
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"848339671629299742","channel_id":null}"#,
    );
    assert!(!state::in_voice());
    state::reset();
}

#[test]
fn vc_panel_settings_old_controls_expire_before_a_same_channel_reconnect_is_redrawn() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"1","username":"a"}}"#);
    let update = |session, connected| {
        let voice = serde_json::json!({
            "user_id":"1", "channel_id":"9", "session_id":session, "connected_at":connected, "self_stream":true
        });
        state::ingest("VOICE_STATE_UPDATE", &voice.to_string());
        state::voice_connection().unwrap()
    };
    let (_, options) = registration(&serde_json::json!([{"inputDevice": true, "expanded": true}, "First"])).unwrap();
    let mut panel = Panel::default();
    panel.set("First", options);
    let first = update("first", 1);
    let generation = panel.controls(Some(first.joined)).unwrap().generation;
    let old = format!("{generation}:{INPUT}");
    panel.slide(INPUT, 0.5);
    let same = update("first", 1);
    assert!(panel.device_enabled(generation, 0, Some(same.joined)));
    assert_eq!(panel.current(&old, Some(same.joined)), Some(INPUT));
    let next = update("second", 1);
    assert_ne!(first.stream(), next.stream());
    assert!(!panel.device_enabled(generation, 0, Some(next.joined)));
    assert_eq!(panel.current(&old, Some(next.joined)), None);
    assert_ne!(panel.controls(Some(next.joined)).unwrap().generation, generation);
    assert!(panel.release().is_none());
    let restarted = update("second", 2);
    assert_ne!(next.joined, restarted.joined);
    assert_ne!(next.stream(), restarted.stream());
    state::reset();
}

#[test]
fn vc_panel_settings_retire_retained_controls_across_window_and_owner_changes() {
    let (_, options) = registration(&serde_json::json!([{"expanded": true}, "First"])).unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", options));
    assert!(!panel.set("Second", options));
    panel.sync_window(1);
    let main = Draw::begin(1);
    assert!(panel.in_window(DRAWING.get()));
    {
        let _other = Draw::begin(2);
        assert!(!panel.in_window(DRAWING.get()));
    }
    assert!(panel.in_window(DRAWING.get()));
    drop(main);
    assert!(!panel.in_window(DRAWING.get()));

    let joined = Some(8);
    let old = panel.controls(joined).unwrap().generation;
    panel.slide(INPUT, 0.25);
    panel.sync_window(2);
    assert!(panel.release().is_none());
    let current = panel.controls(joined).unwrap().generation;
    assert!(!panel.toggle(&format!("{old}:toggle"), joined));
    panel.slide(INPUT, 0.4);
    assert!(panel.set("First", None));
    assert!(panel.release().is_none());

    let new = panel.controls(joined).unwrap().generation;
    panel.slide(OUTPUT, 0.5);
    assert!(panel.finish(&format!("{current}:{OUTPUT}"), joined, true).is_none());
    assert!(panel.finish(&format!("{new}:{INPUT}"), joined, true).is_none());
    assert_eq!(panel.finish(&format!("{new}:{OUTPUT}"), joined, true).unwrap().0, 1);
    panel.slide(OUTPUT, 0.4);
    assert!(panel.finish(&format!("{new}:{OUTPUT}"), joined, false).is_none());
    assert!(panel.release().is_none());
}

#[test]
fn vc_panel_settings_retire_active_drags_when_collapsed_and_reopened() {
    let (_, options) = registration(&serde_json::json!([{"expanded": true}, "First"])).unwrap();
    let mut panel = Panel::default();
    panel.set("First", options);
    let joined = Some(8);
    let old = panel.controls(joined).unwrap().generation;
    panel.slide(INPUT, 0.25);
    assert!(panel.toggle(&format!("{old}:toggle"), joined));
    assert!(panel.release().is_none());
    let closed = panel.controls(joined).unwrap();
    assert!(!closed.expanded);
    assert!(panel.toggle(&format!("{}:toggle", closed.generation), joined));
    assert!(panel.controls(joined).unwrap().expanded);
    assert!(panel.active(old, joined).is_none());
    assert!(panel.current(&format!("{old}:{INPUT}"), joined).is_none());
}

#[test]
fn vc_panel_settings_clamps_each_range_and_commits_once_per_drag() {
    let mut panel = Panel::default();
    assert!(panel.release().is_none());
    panel.slide(INPUT, 1.1);
    panel.slide(OUTPUT, f32::NAN);
    let (kind, change) = panel.release().unwrap();
    assert_eq!((kind, change.value, change.committed), (0, 100.0, 1));
    assert!(panel.release().is_none());
    panel.slide(OUTPUT, 0.8);
    assert_eq!(panel.release().unwrap().1.value, 160.0);
    panel.slide(INPUT, -0.4);
    panel.slide(INPUT, 0.25);
    let (kind, change) = panel.release().unwrap();
    assert_eq!((kind, change.previous, change.value), (0, 100.0, 25.0));
    assert_eq!(panel.levels, [Some(25.0), Some(160.0)]);
}

#[test]
fn vc_panel_settings_scopes_controls_to_one_owner_and_connection() {
    use serde_json::json;
    assert!(registration(&json!([{}])).is_err());
    assert!(registration(&json!([null, ""])).is_err());
    assert!(registration(&json!([{"inputVolume":"yes"}, "First"])).is_err());
    assert_eq!(registration(&json!([null, "First"])).unwrap(), ("First", None));
    let (_, first) = registration(&json!([{"inputVolume":false, "expanded":true}, "First"])).unwrap();
    let (_, second) = registration(&json!([{"outputVolume":false}, "Second"])).unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", first));
    assert!(!panel.set("Second", second));
    assert!(!panel.set("Other", None));
    let controls = panel.controls(Some(1)).unwrap();
    assert_eq!(controls.options.enabled, [false, true]);
    assert!(controls.expanded);
    let old = format!("{}:{OUTPUT}", controls.generation);
    assert_eq!(panel.current(&old, Some(1)), Some(OUTPUT));
    assert_eq!(panel.current(&old, Some(2)), None);
    panel.slide(OUTPUT, 0.5);
    assert!(panel.set("First", None));
    assert!(panel.release().is_none());
    let next = panel.controls(Some(1)).unwrap();
    assert_eq!(panel.current(&old, Some(1)), None);
    assert_eq!(next.options.enabled, [true, false]);
    assert!(!next.expanded);
    let fresh = format!("{}:{INPUT}", next.generation);
    assert!(panel.controls(None).is_none());
    panel.controls(Some(1)).unwrap();
    assert_eq!(panel.current(&fresh, Some(1)), None);
    panel.slide(INPUT, 0.2);
    panel.reset();
    assert!(panel.release().is_none());
    assert!(panel.set("Second", None));
    assert!(panel.controls(Some(1)).is_none());
}

#[test]
fn vc_panel_settings_devices_are_opt_in_and_scoped_to_the_rendered_panel() {
    use serde_json::json;
    let (_, defaults) = registration(&json!([{}, "First"])).unwrap();
    assert_eq!(defaults.unwrap().devices, [false; 2]);
    assert!(registration(&json!([{"inputDevice": 1}, "First"])).is_err());
    let (_, devices) = registration(&json!([{
        "inputVolume": false, "outputVolume": false, "inputDevice": true, "expanded": true
    }, "First"]))
    .unwrap();
    let mut panel = Panel::default();
    assert!(panel.set("First", devices));
    let generation = panel.controls(Some(42)).unwrap().generation;
    assert!(panel.device_enabled(generation, 0, Some(42)));
    assert!(!panel.device_enabled(generation, 1, Some(42)));
    assert!(!panel.device_enabled(generation, 0, None));
    assert!(!panel.device_enabled(generation, 0, Some(43)));
    panel.expanded = Some(false);
    assert!(!panel.device_enabled(generation, 0, Some(42)));
    panel.reset();
    panel.controls(Some(42)).unwrap();
    assert!(!panel.device_enabled(generation, 0, Some(42)));
    let fresh = panel.controls(Some(42)).unwrap().generation;
    assert!(panel.set("First", None));
    assert!(!panel.device_enabled(fresh, 0, Some(42)));
}

#[test]
fn vc_panel_settings_locates_both_volume_actions() {
    use crate::utils::pins::{Address, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let target = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "vc_panel_settings");
    pins.pin("volume", Some(Address(target - image.base)));
}
