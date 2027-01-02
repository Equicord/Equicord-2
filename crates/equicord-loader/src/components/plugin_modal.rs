// Rich declarative GPUI View Modal renderer for JS plugins (`equicord.ui.modals.open(...)`).
// Renders real Phoenix Mana Modals (Sm/Md/Lg/Xl) with native scrolling panes, tabs, split
// sidebars, TextInputs, Avatars, colored role dots, permission checkmark rows, tooltips, and
// pinned footer action bars.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::plugin_markdown::{self, Block, Span, Style};

use super::gpui::{
    Div, Gpui, MODAL_SIZE_LG, MODAL_SIZE_MD, MODAL_SIZE_SM, MODAL_SIZE_XL, Places, SharedString, close_view_modal,
    forget_text_inputs, interned_placeholder, open_custom_view_modal, redraw_view, set_view_modal_meta, slider_value,
};

const MODAL_PLACE_PREFIX: &str = "modal\x1f";
const MOST_PLACES: usize = 256;
const CLOSE_ACTION: &str = "__eq_close__";
const CONFIRM_ACTION: &str = "__eq_confirm__";
const CLOSE_PLACE: &str = "modal\x1fclose";
const CONFIRM_PLACE: &str = "modal\x1fconfirm";

static PLACE_IDS: Places<MOST_PLACES> = Places::new();
/// The place each node of the open modal holds, by its kind, its id (or action) and which occurrence of that it is.
static PLACE_KEYS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
static PLACES_FULL_LOGGED: AtomicBool = AtomicBool::new(false);
static INPUT_ACTIONS: Mutex<BTreeMap<&'static str, String>> = Mutex::new(BTreeMap::new());

thread_local! {
    static SEEN_THIS_RENDER: RefCell<HashMap<String, usize>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy)]
enum PlaceKind {
    Scroll,
    Info,
    Input,
    Select,
    Switch,
    Button,
    Footer,
}

impl PlaceKind {
    fn name(self) -> &'static str {
        match self {
            PlaceKind::Scroll => "scroll",
            PlaceKind::Info => "info",
            PlaceKind::Input => "input",
            PlaceKind::Select => "select",
            PlaceKind::Switch => "switch",
            PlaceKind::Button => "button",
            PlaceKind::Footer => "footer",
        }
    }
}
pub(crate) const TEXT: [f32; 4] = [0.0, 0.0, 0.96, 1.0];
pub(crate) const MUTED: [f32; 4] = [0.63, 0.06, 0.65, 1.0];
/// Body text on a light host when the theme token cannot be read.
pub(crate) const TEXT_ON_LIGHT: [f32; 4] = [0.62, 0.08, 0.2, 1.0];
pub(crate) const RED: [f32; 4] = [0.996, 0.87, 0.60, 1.0];
const GREEN: [f32; 4] = [0.402, 0.65, 0.39, 1.0];
const BRAND: [f32; 4] = [0.653, 0.86, 0.65, 1.0];
const LINK: [f32; 4] = [0.556, 0.95, 0.50, 1.0];
const YELLOW: [f32; 4] = [0.105, 0.86, 0.57, 1.0];
const SURFACE: [f32; 4] = [0.65, 0.05, 0.14, 1.0];
const ACTIVE_PILL: [f32; 4] = [0.65, 0.05, 0.65, 0.14];
const HOVER_PILL: [f32; 4] = [0.65, 0.05, 0.65, 0.08];
const DIVIDER: [f32; 4] = [0.65, 0.05, 0.65, 0.16];
const PERM_BOX_BG: [f32; 4] = [0.0, 0.0, 1.0, 0.03];
const PERM_BOX_BORDER: [f32; 4] = [0.65, 0.05, 0.65, 0.24];
const TRANSPARENT: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const CODE_BACKGROUND: [f32; 4] = [0.65, 0.05, 0.10, 1.0];
const CODE_FONT: &str = "gg sans mono";
const MOST_CODE_LINES: usize = 1000;
const MOST_CODE_BYTES: usize = 256 * 1024;
const MOST_CODE_SPANS: usize = 4096;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const PRIMARY: u8 = 0;
const SECONDARY: u8 = 1;
const DANGER: u8 = 2;
const DANGER_SECONDARY: u8 = 3;
const POSITIVE: u8 = 4;
const SMALL: u8 = 1;
const MEDIUM: u8 = 2;

const START: u8 = 0;
const FLEX_END: u8 = 1;
const CENTER: u8 = 4;
const STRETCH: u8 = 3;
const SPACE_BETWEEN: u8 = 6;
const SPACE_AROUND: u8 = 8;

#[derive(Clone)]
enum ModalMode {
    Custom { id: u64, owner: String },
    ScrollableAlert,
    ScrollableConfirm { id: u64, owner: String },
}

struct Preview(String);

impl Drop for Preview {
    fn drop(&mut self) {
        super::artwork::remove(&self.0);
    }
}

fn prepare_previews(node: &mut Value, previews: &mut Vec<Arc<Preview>>, depth: usize) {
    if depth >= MAX_NODE_DEPTH || previews.len() >= 8 {
        return;
    }
    if node["type"] == "image"
        && let Some(data) = node["src"]
            .as_str()
            .and_then(|src| src.strip_prefix("data:image/png;base64,"))
        && data.len() <= 512 * 1024
    {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let bytes = crate::bridge::b64_decode(data);
        let reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png);
        if let Ok((1..=512, 1..=512)) = reader.into_dimensions() {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = format!("equicord/modal/{id}.png");
            super::artwork::add(path.clone(), bytes);
            node["src"] = Value::String(path.clone());
            previews.push(Arc::new(Preview(path)));
        }
    }
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        for child in children {
            prepare_previews(child, previews, depth + 1);
        }
    }
}

struct ModalBody {
    node: Value,
    generation: u64,
    revealed_spoilers: Mutex<HashMap<usize, HashSet<usize>>>,
    expanded_links: Mutex<HashSet<usize>>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    syntax: super::gpui::CodeColors,
}

impl ModalBody {
    fn new(node: Value) -> Arc<Self> {
        static NEXT_GENERATION: AtomicU64 = AtomicU64::new(0);
        Arc::new(Self {
            node,
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            revealed_spoilers: Mutex::new(HashMap::new()),
            expanded_links: Mutex::new(HashSet::new()),
            #[cfg(all(windows, target_arch = "x86_64"))]
            syntax: super::gpui::CodeColors::default(),
        })
    }
}

#[derive(Clone)]
struct ActivePluginModal {
    preview: Option<Arc<Preview>>,
    recorder: Option<Recorder>,
    mode: ModalMode,
    previews: Vec<Arc<Preview>>,
    title: String,
    size: u8,
    body: Arc<ModalBody>,
    footer: Vec<Value>,
}

static ACTIVE_MODAL: Mutex<Option<ActivePluginModal>> = Mutex::new(None);

fn parse_size(raw: Option<&str>) -> u8 {
    match raw.unwrap_or("lg") {
        "sm" | "small" => MODAL_SIZE_SM,
        "md" | "medium" => MODAL_SIZE_MD,
        "xl" | "xlarge" | "large-xl" => MODAL_SIZE_XL,
        _ => MODAL_SIZE_LG,
    }
}

const MAX_NODE_DEPTH: usize = 32;

pub(crate) fn hex_to_hsla(hex: &str) -> Option<[f32; 4]> {
    let s = hex.trim().strip_prefix('#')?;
    if !s.is_ascii() {
        return None;
    }
    let (r, g, b, a) = match s.len() {
        6 => (
            u8::from_str_radix(&s[0..2], 16).ok()?,
            u8::from_str_radix(&s[2..4], 16).ok()?,
            u8::from_str_radix(&s[4..6], 16).ok()?,
            255u8,
        ),
        8 => (
            u8::from_str_radix(&s[0..2], 16).ok()?,
            u8::from_str_radix(&s[2..4], 16).ok()?,
            u8::from_str_radix(&s[4..6], 16).ok()?,
            u8::from_str_radix(&s[6..8], 16).ok()?,
        ),
        _ => return None,
    };
    let (rf, gf, bf, af) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return Some([0.0, 0.0, l, af]);
    }
    let d = max - min;
    let sat = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < 1e-6 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-6 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    Some([h, sat, l, af])
}

pub(crate) fn node_text_color(g: &Gpui, color: Option<&str>, fallback: [f32; 4]) -> [f32; 4] {
    let Some(token) = color.and_then(|c| c.strip_prefix("theme:")) else {
        return fallback;
    };
    g.theme_color(token).unwrap_or_else(|| match token {
        "text-muted" => MUTED,
        "text-default" if crate::api::styles::host_light_mode() => TEXT_ON_LIGHT,
        "text-danger" => g.theme_color("status-danger").unwrap_or(RED),
        "text-positive" => g.theme_color("status-positive").unwrap_or(GREEN),
        _ => fallback,
    })
}

pub(crate) fn parse_color(raw: Option<&str>, fallback: [f32; 4]) -> [f32; 4] {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if s.starts_with('#') {
        return hex_to_hsla(s).unwrap_or(fallback);
    }
    match s {
        "text" | "default" | "primary" => TEXT,
        "muted" | "secondary" => MUTED,
        "danger" | "red" | "critical" => RED,
        "positive" | "green" | "success" => GREEN,
        "brand" | "blurple" => BRAND,
        "link" => LINK,
        "warn" | "warning" | "yellow" => YELLOW,
        "surface" => SURFACE,
        "active" => ACTIVE_PILL,
        "transparent" => TRANSPARENT,
        _ => fallback,
    }
}

fn parse_variant(raw: Option<&str>) -> u8 {
    match raw {
        Some("primary") => PRIMARY,
        Some("danger") | Some("critical-primary") => DANGER,
        Some("danger_secondary") | Some("critical-secondary") => DANGER_SECONDARY,
        Some("positive") => POSITIVE,
        _ => SECONDARY,
    }
}

pub(super) fn dispatch_modal_action(action: &str, value: Option<&str>, pointer: Option<[f32; 2]>) {
    let snapshot = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(modal) = snapshot else {
        return;
    };
    match modal.mode {
        ModalMode::Custom { id, owner } => {
            if action == CLOSE_ACTION {
                let _ = close_view_modal();
                return;
            }
            let mut payload = json!({
                "id": id,
                "owner": owner,
                "action": action,
            });
            if let Some(v) = value {
                payload["value"] = json!(v);
            }
            if let Some([x, y]) = pointer {
                payload["pointer"] = json!({ "clientX": x, "clientY": y });
            }
            crate::bridge::dispatch_event("equicord:modal-action", payload);
        }
        ModalMode::ScrollableAlert => {
            if action == CLOSE_ACTION {
                let _ = close_view_modal();
            }
        }
        ModalMode::ScrollableConfirm { id, owner } => {
            if action == CONFIRM_ACTION {
                crate::bridge::dispatch_event("equicord:modal-confirm", json!({ "id": id, "owner": owner }));
                let _ = close_view_modal();
            } else if action == CLOSE_ACTION {
                let _ = close_view_modal();
            }
        }
    }
}

fn on_modal_button(action: &str) {
    if action.starts_with("record-") {
        let mut active = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(modal) = active.as_mut()
            && matches!(&modal.mode, ModalMode::Custom { owner, .. } if owner == "VoiceMessages")
        {
            match action {
                "record-open" => modal.recorder = Some(Recorder::open()),
                "record-cancel" => modal.recorder = None,
                _ => {
                    if let Some(recorder) = &modal.recorder {
                        recorder.click(action);
                    }
                }
            }
        }
    }

    dispatch_modal_action(action, None, None);
}

fn on_modal_slide(arg: &str, fraction: f32, _: *mut c_void) {
    let mut parts = arg.splitn(4, '\x1f');
    let (Some(stick), Some(markers), Some(action)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let markers: Vec<f64> = markers.split(',').filter_map(|marker| marker.parse().ok()).collect();
    if let Some(value) = slider_value(&markers, stick == "true", fraction) {
        dispatch_modal_action(action, Some(&value.to_string()), None);
    }
}

pub(super) fn on_modal_click(token: &str, _app: *mut c_void) {
    dispatch_modal_action(token, None, None);
}

fn on_modal_input(place: &'static str, value: &str) {
    if let Some(action) = input_action(place) {
        dispatch_modal_action(&action, Some(value), None);
    }
}

fn input_action(place: &str) -> Option<String> {
    INPUT_ACTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(place)
        .cloned()
}

/// Start counting the nodes of a new render, so a repeated key gets the same occurrence as last time.
fn begin_render() {
    SEEN_THIS_RENDER.with_borrow_mut(HashMap::clear);
}

/// The place of the node of `kind` named `name`: the same place on every render of this modal, whatever is added
/// or removed around it. `None` once the modal has used up its places.
fn place(kind: PlaceKind, name: &str) -> Option<&'static str> {
    let base = format!("{}\x1f{name}", kind.name());
    let occurrence = SEEN_THIS_RENDER.with_borrow_mut(|seen| {
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        *count - 1
    });
    let key = format!("{base}\x1f{occurrence}");
    let mut keys = PLACE_KEYS.lock().unwrap_or_else(|e| e.into_inner());
    let keys = keys.get_or_insert_with(HashMap::new);
    let index = match keys.get(&key) {
        Some(&index) => index,
        None if keys.len() < MOST_PLACES => {
            let index = keys.len();
            keys.insert(key, index);
            index
        }
        None => {
            if !PLACES_FULL_LOGGED.swap(true, Ordering::Relaxed) {
                crate::log(&format!(
                    "plugin modal: all {MOST_PLACES} places are taken, the {} {name:?} is left out",
                    kind.name()
                ));
            }
            return None;
        }
    };
    PLACE_IDS.get(index, || format!("{MODAL_PLACE_PREFIX}{index}"))
}

/// The place of a button, where Close and Confirm always have one of their own.
fn button_place(kind: PlaceKind, name: &str, action: &str) -> Option<&'static str> {
    match action {
        CLOSE_ACTION => Some(CLOSE_PLACE),
        CONFIRM_ACTION => Some(CONFIRM_PLACE),
        _ => place(kind, name),
    }
}

fn input_place(id: &str, action: &str) -> Option<&'static str> {
    let place = place(PlaceKind::Input, id)?;
    INPUT_ACTIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(place, action.to_owned());
    Some(place)
}

/// Forget the places, typed text and input actions of the modal that was open, so the next one starts afresh.
fn forget_places() {
    super::settings::tabs::plugins::mask_component_input();
    *PLACE_KEYS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    forget_text_inputs(MODAL_PLACE_PREFIX);
    INPUT_ACTIONS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[allow(clippy::too_many_arguments)]
fn modal_button(
    g: &Gpui,
    place: &'static str,
    action: &str,
    label: &str,
    variant: u8,
    size: u8,
    disabled: bool,
    icon: Option<&'static str>,
) -> Div {
    if disabled {
        g.button_for_with(g.div(), place, label, variant, size, true, on_noop_button)
    } else {
        g.button_for_icon_owned(g.div(), place, action, label, variant, size, icon, on_modal_button)
    }
}

fn on_noop_button(_: &'static str) {}

fn emit_modal_close(closed: Option<ActivePluginModal>) {
    if let Some(ActivePluginModal {
        mode: ModalMode::Custom { id, owner } | ModalMode::ScrollableConfirm { id, owner },
        ..
    }) = closed
    {
        crate::bridge::dispatch_event("equicord:modal-close", json!({ "id": id, "owner": owner }));
    }
}

pub fn open_custom(id: u64, owner: String, title: String, size: Option<&str>, body: Value, footer: Vec<Value>) -> bool {
    let modal_size = parse_size(size);
    #[cfg(test)]
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).push(body.clone());
    let shown_title = title.clone();
    let mut body = body;
    let mut previews = Vec::new();
    prepare_previews(&mut body, &mut previews, 0);
    let prev = ACTIVE_MODAL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(ActivePluginModal {
            preview: None,
            recorder: None,
            mode: ModalMode::Custom { id, owner },
            previews,
            title,
            size: modal_size,
            body: ModalBody::new(body),
            footer,
        });
    emit_modal_close(prev);
    Gpui::reset_scroll_boxes();
    forget_places();
    if !open_custom_view_modal(shown_title, modal_size, render_active_modal) {
        *ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return false;
    }
    true
}

#[cfg(test)]
pub(crate) static OPENED: Mutex<Vec<Value>> = Mutex::new(Vec::new());

fn format_timestamp_tags(text: &str, now: u64, local: fn(u64) -> [u16; 5]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("<t:") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find('>') else { break };
        let (seconds, style) = rest[3..end].split_once(':').unwrap_or((&rest[3..end], "f"));
        let known = matches!(style, "t" | "T" | "d" | "D" | "f" | "F" | "s" | "S" | "R");
        let Some(seconds) = seconds.parse::<u64>().ok().filter(|&s| known && s < 253_402_300_800) else {
            out.push_str("<t:");
            rest = &rest[3..];
            continue;
        };
        let [year, month, day, hour, minute] = local(seconds);
        let hour12 = if hour % 12 == 0 { 12 } else { hour % 12 };
        let noon = if hour < 12 { "AM" } else { "PM" };
        let time = format!("{hour12}:{minute:02} {noon}");
        let short_date = format!("{month:02}/{day:02}/{year}");
        let long_date = format!("{} {day}, {year}", MONTHS[usize::from(month.clamp(1, 12)) - 1]);
        let formatted = match style {
            "t" => time,
            "T" => format!("{hour12}:{minute:02}:{:02} {noon}", seconds % 60),
            "d" => short_date,
            "D" => long_date,
            "f" => format!("{long_date} {time}"),
            "F" => {
                let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][usize::from(month.clamp(1, 12)) - 1];
                let year = usize::from(if month < 3 { year - 1 } else { year });
                let weekday = (year + year / 4 - year / 100 + year / 400 + shift + usize::from(day)) % 7;
                format!("{}, {long_date} {time}", WEEKDAYS[weekday])
            }
            "s" => format!("{short_date} {time}"),
            "S" => format!("{short_date} {hour12}:{minute:02}:{:02} {noon}", seconds % 60),
            _ => {
                let distance = seconds.abs_diff(now);
                let days = (distance + 43_200) / 86_400;
                let span = match distance {
                    0..45 => "a few seconds".to_owned(),
                    45..90 => "a minute".to_owned(),
                    90..2_700 => format!("{} minutes", (distance + 30) / 60),
                    2_700..5_400 => "an hour".to_owned(),
                    5_400..79_200 => format!("{} hours", (distance + 1_800) / 3_600),
                    79_200..129_600 => "a day".to_owned(),
                    129_600..2_246_400 => format!("{days} days"),
                    2_246_400..3_974_400 => "a month".to_owned(),
                    3_974_400..27_648_000 => format!("{} months", (days * 100 + 1_522) / 3_044),
                    27_648_000..47_347_200 => "a year".to_owned(),
                    _ => format!("{} years", (days * 100 + 18_262) / 36_525),
                };
                if seconds < now {
                    format!("{span} ago")
                } else {
                    format!("in {span}")
                }
            }
        };
        out.push_str(&formatted);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Keep the preview alive while a render holds a snapshot of its modal.
pub(crate) fn set_preview(id: u64, owner: &str, png: &[u8]) -> Option<String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if png.len() > 4 * 1024 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(png))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if !(1..=2048).contains(&width) || !(1..=2048).contains(&height) {
        return None;
    }
    let mut guard = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let active = guard.as_mut()?;
    if !matches!(&active.mode, ModalMode::Custom { id: key, owner: name } if *key == id && name == owner) {
        return None;
    }
    let path = format!("equicord/preview/{}.png", NEXT.fetch_add(1, Ordering::Relaxed));
    crate::components::artwork::add(path.clone(), png.to_vec());
    active.preview = Some(Arc::new(Preview(path.clone())));
    Some(path)
}

pub fn update_custom(
    id: u64,
    owner: &str,
    title: Option<String>,
    size: Option<&str>,
    body: Option<Value>,
    footer: Option<Vec<Value>>,
) -> bool {
    let mut guard = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(active) = guard.as_mut() else {
        return false;
    };
    let matches = matches!(&active.mode, ModalMode::Custom { id: aid, owner: aowner } if *aid == id && aowner == owner);
    if !matches {
        return false;
    }
    if let Some(t) = title {
        active.title = t;
    }
    if let Some(s) = size {
        active.size = parse_size(Some(s));
    }
    if let Some(mut b) = body {
        active.previews.clear();
        prepare_previews(&mut b, &mut active.previews, 0);
        active.body = ModalBody::new(b);
    }
    if let Some(f) = footer {
        active.footer = f;
    }
    let next_title = active.title.clone();
    let next_size = active.size;
    drop(guard);
    set_view_modal_meta(next_title, Some(next_size));
    let _ = redraw_view();
    true
}

fn current_custom(id: u64, owner: &str) -> bool {
    let guard = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    matches!(
        guard.as_ref().map(|m| &m.mode),
        Some(ModalMode::Custom { id: aid, owner: aowner }) if *aid == id && aowner == owner
    )
}

pub fn close_custom(id: u64, owner: &str) -> bool {
    if !current_custom(id, owner) {
        return false;
    }
    // The next modal may have opened before this task reaches the UI thread.
    let owner = owner.to_owned();
    super::gpui::close_view_modal_if(move || current_custom(id, &owner))
}

pub fn forget_owner(owner: &str) -> bool {
    let mut guard = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let owned = matches!(
        guard.as_ref().map(|m| &m.mode),
        Some(ModalMode::Custom { owner: aowner, .. } | ModalMode::ScrollableConfirm { owner: aowner, .. })
            if aowner == owner
    );
    if owned {
        guard.take();
    }
    owned
}

pub fn clear_owner(owner: &str) {
    if forget_owner(owner) {
        let _ = super::gpui::close_view_modal_if(|| ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()).is_none());
    }
}

pub fn open_scrollable_alert(title: String, message: String) -> bool {
    let lines: Vec<Value> = message
        .split('\n')
        .map(|line| {
            json!({
                "type": "text",
                "text": if line.is_empty() { " " } else { line },
                "size": 14,
                "color": "text",
            })
        })
        .collect();
    let body = json!({
        "type": "scroll",
        "id": "eq-alert-scroll",
        "maxHeight": 420,
        "gap": 4,
        "paddingY": 4,
        "children": lines,
    });
    let footer = vec![json!({
        "id": "eq-alert-close",
        "label": "Close",
        "variant": "primary",
        "action": CLOSE_ACTION,
    })];
    let shown_title = title.clone();
    let prev = ACTIVE_MODAL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(ActivePluginModal {
            preview: None,
            recorder: None,
            mode: ModalMode::ScrollableAlert,
            previews: Vec::new(),
            title,
            size: MODAL_SIZE_LG,
            body: ModalBody::new(body),
            footer,
        });
    emit_modal_close(prev);
    Gpui::reset_scroll_boxes();
    forget_places();
    if !open_custom_view_modal(shown_title, MODAL_SIZE_LG, render_active_modal) {
        *ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return false;
    }
    true
}

pub fn open_scrollable_confirm(id: u64, owner: String, title: String, message: String, confirm_text: String) -> bool {
    let lines: Vec<Value> = message
        .split('\n')
        .map(|line| {
            json!({
                "type": "text",
                "text": if line.is_empty() { " " } else { line },
                "size": 14,
                "color": "text",
            })
        })
        .collect();
    let body = json!({
        "type": "scroll",
        "id": "eq-confirm-scroll",
        "maxHeight": 420,
        "gap": 4,
        "paddingY": 4,
        "children": lines,
    });
    let footer = vec![
        json!({
            "id": "eq-confirm-cancel",
            "label": "Cancel",
            "variant": "secondary",
            "action": CLOSE_ACTION,
        }),
        json!({
            "id": "eq-confirm-ok",
            "label": confirm_text,
            "variant": "primary",
            "action": CONFIRM_ACTION,
        }),
    ];
    let shown_title = title.clone();
    let prev = ACTIVE_MODAL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(ActivePluginModal {
            preview: None,
            recorder: None,
            mode: ModalMode::ScrollableConfirm { id, owner },
            previews: Vec::new(),
            title,
            size: MODAL_SIZE_LG,
            body: ModalBody::new(body),
            footer,
        });
    emit_modal_close(prev);
    Gpui::reset_scroll_boxes();
    forget_places();
    if !open_custom_view_modal(shown_title, MODAL_SIZE_LG, render_active_modal) {
        *ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return false;
    }
    true
}

pub fn on_closed() {
    forget_places();
    let closed = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()).take();
    emit_modal_close(closed);
}

pub(crate) fn render_badge(g: &Gpui, node: &Value) -> Div {
    let text = node["text"].as_str().unwrap_or_default();
    let fg = parse_color(node["color"].as_str(), TEXT);
    let bg = parse_color(node["bg"].as_str(), ACTIVE_PILL);
    let pill = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.align_items, CENTER);
        style.px::<1>(style.layout.padding, 2.0);
        style.px::<1>(style.layout.padding + 16, 2.0);
        style.px::<1>(style.layout.padding + 8, 8.0);
        style.px::<1>(style.layout.padding + 24, 8.0);
        style.px::<4>(style.layout.corner_radii, 10.0);
        style.flex_shrink(0.0);
        style.background(bg);
    });
    g.child(pill, g.text(text, 12.0, 500.0, fg))
}

pub(super) fn box_background(node: &Value) -> Option<[f32; 4]> {
    if node["active"] == true {
        return Some(parse_color(node["activeBackground"].as_str(), ACTIVE_PILL));
    }
    node["background"].as_str().map(|bg| parse_color(Some(bg), TRANSPARENT))
}

pub(super) fn apply_box_style(g: &Gpui, mut div: Div, node: &Value) -> (Div, Option<[f32; 4]>) {
    let active = node["active"].as_bool() == Some(true);
    let background = box_background(node);
    let hover = node["hover"].as_bool() == Some(true) || node["action"].as_str().is_some();

    div = g.style(div, |style| {
        if let Some(w) = node["width"].as_f64().filter(|&v| v > 0.0) {
            style.px::<1>(style.layout.size, w as f32);
        }
        if let Some(h) = node["height"].as_f64().filter(|&v| v > 0.0) {
            style.px::<1>(style.layout.size + 8, h as f32);
        }
        if let Some(mw) = node["minWidth"].as_f64().filter(|&v| v >= 0.0) {
            style.px::<1>(style.layout.min_size, mw as f32);
        }
        if let Some(mh) = node["minHeight"].as_f64().filter(|&v| v >= 0.0) {
            style.px::<1>(style.layout.min_size + 8, mh as f32);
        }
        if let Some(xw) = node["maxWidth"].as_f64().filter(|&v| v > 0.0) {
            style.px::<1>(style.layout.max_size, xw as f32);
        }
        if let Some(xh) = node["maxHeight"].as_f64().filter(|&v| v > 0.0) {
            style.px::<1>(style.layout.max_size + 8, xh as f32);
        }
        if let Some(grow) = node["flexGrow"].as_f64() {
            style.flex_grow(grow as f32);
            if grow > 0.0 && node["minWidth"].is_null() {
                style.px::<1>(style.layout.min_size, 0.0);
            }
        }
        if let Some(shrink) = node["flexShrink"].as_f64() {
            style.flex_shrink(shrink as f32);
        }
        if let Some(p) = node["padding"].as_f64() {
            style.px::<4>(style.layout.padding, p as f32);
        }
        if let Some(px) = node["paddingX"].as_f64() {
            style.px::<1>(style.layout.padding + 8, px as f32);
            style.px::<1>(style.layout.padding + 24, px as f32);
        }
        if let Some(py) = node["paddingY"].as_f64() {
            style.px::<1>(style.layout.padding, py as f32);
            style.px::<1>(style.layout.padding + 16, py as f32);
        }
        if let Some(r) = node["radius"].as_f64() {
            style.px::<4>(style.layout.corner_radii, r as f32);
        }
        if let Some(bg) = background {
            style.background(bg);
        }
        let border_all = node["border"].as_bool() == Some(true);
        let border_top = node["borderTop"].as_bool() == Some(true);
        let border_right = node["borderRight"].as_bool() == Some(true);
        let border_bottom = node["borderBottom"].as_bool() == Some(true);
        let border_left = node["borderLeft"].as_bool() == Some(true);
        if border_all || border_top || border_right || border_bottom || border_left {
            if border_all {
                style.px::<4>(style.layout.border_widths, 1.0);
            } else {
                if border_top {
                    style.px::<1>(style.layout.border_widths, 1.0);
                }
                if border_right {
                    style.px::<1>(style.layout.border_widths + 8, 1.0);
                }
                if border_bottom {
                    style.px::<1>(style.layout.border_widths + 16, 1.0);
                }
                if border_left {
                    style.px::<1>(style.layout.border_widths + 24, 1.0);
                }
            }
            style.put(style.layout.border_color, 1u32);
            style.put(
                style.layout.border_color + 4,
                parse_color(node["borderColor"].as_str(), DIVIDER),
            );
        }
        if node["overflowHidden"].as_bool() == Some(true) {
            style.put(style.layout.overflow, [2u8; 2]);
        }
    });

    if hover && !active {
        div = g.hover_background(div, HOVER_PILL);
    }
    (div, background)
}

fn modal_box(g: &Gpui, div: Div, node: &Value) -> Div {
    let (mut div, _) = apply_box_style(g, div, node);
    if let Some(action) = node["pressAction"].as_str().filter(|s| !s.is_empty()) {
        div = g.attach_left_press_owned(div, action, on_modal_click);
    }
    if let Some(action) = node["action"].as_str().filter(|s| !s.is_empty()) {
        div = g.attach_left_click_owned(div, action, on_modal_click);
    }
    if let Some(action) = node["contextAction"].as_str().filter(|s| !s.is_empty()) {
        div = g.attach_right_click_owned(div, action, |token, _| {
            let press = *super::gpui::LAST_PRESS.lock().unwrap_or_else(|err| err.into_inner());
            dispatch_modal_action(token, None, press.map(|(point, ..)| point));
        });
    }
    div
}

struct MarkdownLook {
    size: f32,
    weight: f32,
    color: [f32; 4],
    link: [f32; 4],
    muted: [f32; 4],
    reveal_all: bool,
    interaction: Option<MarkdownInteraction>,
}

struct MarkdownInteraction {
    generation: u64,
    node: usize,
    revealed: HashSet<usize>,
}

fn reveal_markdown_spoiler(token: &str, _: *mut c_void) {
    let mut fields = token.split(':');
    let (Some(generation), Some(node), Some(spoiler)) = (
        fields.next().and_then(|s| s.parse::<u64>().ok()),
        fields.next().and_then(|s| s.parse::<usize>().ok()),
        fields.next().and_then(|s| s.parse::<usize>().ok()),
    ) else {
        return;
    };
    let active = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(modal) = active.as_ref().filter(|modal| modal.body.generation == generation) else {
        return;
    };
    let changed = modal
        .body
        .revealed_spoilers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(node)
        .or_default()
        .insert(spoiler);
    drop(active);
    if changed {
        let _ = redraw_view();
    }
}

fn active_markdown_link(token: &str) -> Option<&str> {
    let (generation, url) = token.split_once(':')?;
    let generation = generation.parse::<u64>().ok()?;
    let active = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    (active.as_ref().is_some_and(|modal| modal.body.generation == generation) && plugin_markdown::is_web_link(url))
        .then_some(url)
}

fn open_markdown_link(token: &str, _: *mut c_void) {
    if let Some(url) = active_markdown_link(token) {
        let _ = crate::plugins::natives::call("openExternal", &json!([url]));
    }
}

fn open_markdown_link_button(token: &str) {
    open_markdown_link(token, std::ptr::null_mut());
}

fn toggle_markdown_links(token: &str) {
    let Some((generation, node)) = token.split_once(':') else {
        return;
    };
    let (Ok(generation), Ok(node)) = (generation.parse::<u64>(), node.parse::<usize>()) else {
        return;
    };
    let active = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(modal) = active.as_ref().filter(|modal| modal.body.generation == generation) else {
        return;
    };
    {
        let mut expanded = modal.body.expanded_links.lock().unwrap_or_else(|e| e.into_inner());
        if !expanded.remove(&node) {
            expanded.insert(node);
        }
    }
    drop(active);
    let _ = redraw_view();
}

fn markdown_links<'a>(
    blocks: &'a [Block],
    is_hidden: &impl Fn(&Span) -> bool,
    links: &mut Vec<Option<(&'a str, String)>>,
) {
    for block in blocks {
        let spans = match block {
            Block::Paragraph(spans) | Block::Heading(_, spans) | Block::Subtext(spans) | Block::Item(_, _, spans) => {
                spans
            }
            Block::Quote(inner) => {
                markdown_links(inner, is_hidden, links);
                continue;
            }
            Block::Code(_) => continue,
        };
        let mut spans = spans.iter().peekable();
        while let Some(span) = spans.next() {
            let Some(target) = &span.target else { continue };
            let mut label = span.text.clone();
            let mut hidden = is_hidden(span);
            while let Some(next) =
                spans.next_if(|next| next.target.as_ref().is_some_and(|url| Arc::ptr_eq(target, url)))
            {
                hidden |= is_hidden(next);
                label.push_str(&next.text);
            }
            // Keep a logical link's button ID stable when an earlier spoiler is revealed.
            let label = label.trim();
            links.push((!hidden && !label.is_empty()).then(|| (target.as_ref(), label.chars().take(72).collect())));
        }
    }
}

fn markdown_link_controls(
    g: &Gpui,
    rendered: Div,
    blocks: &[Block],
    look: &MarkdownLook,
    modal: &ModalBody,
    controls: &Value,
) -> Div {
    let (Some(state), Some(id), Some(show), Some(hide)) = (
        &look.interaction,
        controls["id"].as_str(),
        controls["show"].as_str(),
        controls["hide"].as_str(),
    ) else {
        return rendered;
    };
    let mut links = Vec::new();
    markdown_links(blocks, &|span| look.hidden_spoiler(span).is_some(), &mut links);
    if links.iter().all(Option::is_none) {
        return rendered;
    }
    let Some(button) = place(PlaceKind::Button, &format!("markdown-links:{id}")) else {
        return rendered;
    };
    let expanded = modal
        .expanded_links
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&state.node);
    let token = format!("{}:{}", state.generation, state.node);
    let disclosure = g.button_for_icon_owned(
        g.div(),
        button,
        &token,
        if expanded { hide } else { show },
        SECONDARY,
        SMALL,
        None,
        toggle_markdown_links,
    );
    let mut root = g.child(g.child(g.stack(4.0), rendered), disclosure);
    if expanded {
        for (index, link) in links.into_iter().enumerate() {
            let Some((url, label)) = link else { continue };
            let Some(button) = place(PlaceKind::Button, &format!("markdown-link:{id}:{index}")) else {
                break;
            };
            let token = format!("{}:{url}", state.generation);
            let action = g.button_for_icon_owned(
                g.div(),
                button,
                &token,
                &label,
                SECONDARY,
                SMALL,
                None,
                open_markdown_link_button,
            );
            root = g.child(root, action);
        }
    }
    root
}

fn draw_markdown_blocks(g: &Gpui, blocks: &[Block], look: &MarkdownLook, depth: usize) -> Div {
    let mut stack = g.stack(2.0);
    for block in blocks {
        let row = match block {
            Block::Paragraph(spans) => draw_markdown_spans(g, spans, look, look.size, look.weight, look.color),
            Block::Heading(level, spans) => {
                let size = look.size + [8.0, 4.0, 2.0][usize::from(*level - 1).min(2)];
                draw_markdown_spans(g, spans, look, size, 700.0, look.color)
            }
            Block::Subtext(spans) => draw_markdown_spans(g, spans, look, look.size - 2.0, look.weight, look.muted),
            Block::Item(level, marker, spans) => {
                let indent = 16.0 * f32::from(*level);
                let row = g.style(g.flex(g.div()), |style| {
                    style.px::<2>(style.layout.gap, 6.0);
                    style.px::<1>(style.layout.padding + 24, indent);
                });
                let marker = g.style(g.text(marker, look.size, look.weight, look.muted), |style| {
                    style.flex_shrink(0.0);
                });
                let body = draw_markdown_spans(g, spans, look, look.size, look.weight, look.color);
                g.child(g.child(row, marker), body)
            }
            Block::Quote(inner) => {
                let row = g.style(g.flex(g.div()), |style| style.px::<2>(style.layout.gap, 8.0));
                let bar = g.style(g.div(), |style| {
                    style.px::<1>(style.layout.size, 4.0);
                    style.px::<4>(style.layout.corner_radii, 2.0);
                    style.flex_shrink(0.0);
                    style.background(look.muted);
                });
                let content = g.style(draw_markdown_blocks(g, inner, look, depth + 1), |style| {
                    style.flex_grow(1.0);
                    style.px::<1>(style.layout.min_size, 0.0);
                });
                g.child(g.child(row, bar), content)
            }
            Block::Code(text) => {
                let node = json!({ "type": "code", "text": text, "size": (look.size - 1.0).max(10.0) });
                draw_node(g, &node, depth + 1, None)
            }
        };
        stack = g.child(stack, row);
    }
    stack
}

impl MarkdownLook {
    fn hidden_spoiler(&self, span: &Span) -> Option<usize> {
        span.style.spoiler.filter(|id| {
            !self.reveal_all
                && !self
                    .interaction
                    .as_ref()
                    .is_some_and(|state| state.revealed.contains(id))
        })
    }
}

fn markdown_segment(g: &Gpui, span: &Span, look: &MarkdownLook, size: f32, weight: f32, color: [f32; 4]) -> Div {
    let style = span.style;
    let hidden = look.hidden_spoiler(span);
    let text = plugin_markdown::shown(span, hidden.is_none());
    let text = text.as_ref();
    let ink = match (hidden, style) {
        (Some(_), _)
        | (
            None,
            Style {
                strike: true,
                link: false,
                ..
            },
        ) => look.muted,
        (None, Style { link: true, .. }) => look.link,
        _ => color,
    };
    let weight = if style.bold { 700.0 } else { weight };
    let div = g.style(g.text(text, size, weight, ink), |layout| {
        // Builds without the native decorations keep the plain text.
        if style.italic {
            layout.italic();
        }
        if style.underline || (hidden.is_none() && span.target.is_some() && look.interaction.is_some()) {
            layout.underline();
        }
        if style.strike {
            layout.strikethrough();
        }
        if style.code {
            layout.px::<4>(layout.layout.corner_radii, 3.0);
            layout.background(CODE_BACKGROUND);
            if let Some(family) = layout.layout.font_family {
                layout.put(family, SharedString::new(CODE_FONT));
            }
        }
    });
    let Some(state) = &look.interaction else {
        return div;
    };
    if let Some(spoiler) = hidden {
        let token = format!("{}:{}:{spoiler}", state.generation, state.node);
        return g.attach_left_click_owned(div, &token, reveal_markdown_spoiler);
    }
    if let Some(url) = span.target.as_deref() {
        let token = format!("{}:{url}", state.generation);
        return g.attach_left_click_owned(div, &token, open_markdown_link);
    }
    div
}

/// Inline markdown for one line of text, as one piece per word with its spacing kept,
/// so the caller can wrap them in its own row.
pub(crate) fn inline_markdown(
    g: &Gpui,
    text: &str,
    size: f32,
    weight: f32,
    color: [f32; 4],
    muted: [f32; 4],
) -> Vec<Div> {
    let look = MarkdownLook {
        size,
        weight,
        color,
        link: color,
        muted,
        reveal_all: false,
        interaction: None,
    };
    let space = || g.text(" ", size, weight, color);
    let lead = text.starts_with(char::is_whitespace);
    let tail = text.ends_with(char::is_whitespace);
    let spans = plugin_markdown::inline(text);
    let words = plugin_markdown::words(&spans);
    let count = words.len();
    let mut out = Vec::new();
    if lead {
        out.push(space());
    }
    for (index, word) in words.iter().enumerate() {
        let joined = word.iter().fold(g.flex(g.div()), |row, part| {
            g.child(row, markdown_segment(g, part, &look, size, weight, color))
        });
        out.push(g.style(joined, |style| style.flex_shrink(0.0)));
        if index + 1 < count || tail {
            out.push(space());
        }
    }
    out
}

fn draw_markdown_spans(g: &Gpui, spans: &[Span], look: &MarkdownLook, size: f32, weight: f32, color: [f32; 4]) -> Div {
    let segment = |span: &Span| markdown_segment(g, span, look, size, weight, color);
    let mut flow = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.flex_wrap, 1u8);
        style.px::<1>(style.layout.gap, 4.0);
        style.px::<1>(style.layout.gap + 8, 2.0);
        style.flex_grow(1.0);
        style.px::<1>(style.layout.min_size, 0.0);
    });
    let words = plugin_markdown::words(spans);
    if words.is_empty() {
        return g.child(flow, g.text(" ", size, weight, color));
    }
    for word in words {
        flow = match &word[..] {
            [only] => g.child(flow, segment(only)),
            parts => {
                let joined = parts
                    .iter()
                    .fold(g.flex(g.div()), |row, part| g.child(row, segment(part)));
                g.child(flow, g.style(joined, |style| style.flex_shrink(0.0)))
            }
        };
    }
    flow
}

fn visible_code(text: &str) -> &str {
    let text = &text[..text.floor_char_boundary(MOST_CODE_BYTES)];
    match text.match_indices('\n').nth(MOST_CODE_LINES - 1) {
        Some((end, _)) => text[..end].strip_suffix('\r').unwrap_or(&text[..end]),
        None => text,
    }
}

struct CodePalette {
    text: [f32; 4],
    background: [f32; 4],
    border: [f32; 4],
    property: [f32; 4],
    string: [f32; 4],
    number: [f32; 4],
    keyword: [f32; 4],
}

impl CodePalette {
    // The current Mana palette includes registered syntax themes. Resolve
    // it once per block so selection and line rendering use the same colors.
    fn resolve(json: bool, token: impl Fn(&str) -> Option<[f32; 4]>) -> Self {
        let syntax = |name| if json { token(name) } else { None };
        Self {
            text: token("text-code").unwrap_or(TEXT),
            background: token("background-code").unwrap_or(CODE_BACKGROUND),
            border: token("border-subtle").unwrap_or(DIVIDER),
            property: syntax("text-code-property").unwrap_or(LINK),
            string: syntax("text-code-string").unwrap_or(GREEN),
            number: syntax("text-code-number").unwrap_or(YELLOW),
            keyword: syntax("text-code-keyword").unwrap_or(RED),
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn code_id(view: u64, text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};

    // Give identical blocks independent state. A new view or changed text
    // must never inherit the selection offsets of an earlier block.
    let mut key = DefaultHasher::new();
    ("equicord-modal-code", view, text).hash(&mut key);
    SEEN_THIS_RENDER.with_borrow_mut(|seen| {
        let count = seen.entry(format!("code-{}", key.finish())).or_default();
        count.hash(&mut key);
        *count += 1;
    });
    key.finish()
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn code_colors(text: &str, palette: &CodePalette) -> Vec<(std::ops::Range<usize>, [f32; 4])> {
    let mut ranges = Vec::new();
    let mut remaining = MOST_CODE_SPANS;
    let mut offset = 0;
    for line in text.split('\n') {
        for (span, color) in json_spans(line, &mut remaining, palette) {
            let end = offset + span.len();
            if color != palette.text {
                ranges.push((offset..end, color));
            }
            offset = end;
        }
        if remaining == 0 {
            break;
        }
        offset += 1;
    }
    ranges
}

fn json_spans<'a>(
    mut line: &'a str,
    remaining: &mut usize,
    palette: &CodePalette,
) -> impl Iterator<Item = (&'a str, [f32; 4])> {
    const SEPARATORS: &[char] = &['{', '}', '[', ']', ':', ',', ' ', '\t', '\r'];
    std::iter::from_fn(move || {
        let first = *line.as_bytes().first()?;
        if *remaining == 0 {
            return Some((std::mem::take(&mut line), palette.text));
        }
        *remaining -= 1;
        let (end, color) = match first {
            b'"' => {
                let mut escaped = false;
                let Some(end) = line.bytes().enumerate().skip(1).find_map(|(i, byte)| {
                    let close = !escaped && byte == b'"';
                    escaped = !escaped && byte == b'\\';
                    close.then_some(i + 1)
                }) else {
                    return Some((std::mem::take(&mut line), palette.text));
                };
                let key = line[end..].trim_start().starts_with(':');
                (end, if key { palette.property } else { palette.string })
            }
            _ if line.starts_with(SEPARATORS) => {
                let rest = line.trim_start_matches(SEPARATORS);
                (line.len() - rest.len(), palette.text)
            }
            _ => {
                let end = line.find(|c| c == '"' || SEPARATORS.contains(&c)).unwrap_or(line.len());
                let color = match &line[..end] {
                    "true" | "false" | "null" => palette.keyword,
                    number if matches!(first, b'-' | b'0'..=b'9') && number.parse::<f64>().is_ok() => palette.number,
                    _ => palette.text,
                };
                (end, color)
            }
        };
        let (span, rest) = line.split_at(end);
        line = rest;
        Some((span, color))
    })
}

pub(crate) fn render_avatar(g: &Gpui, node: &Value) -> Div {
    let uid: u64 = node["userId"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let name = node["name"].as_str().unwrap_or("?");
    let px = node["size"].as_f64().unwrap_or(36.0) as f32;
    let original = node["src"].as_str();
    let custom = crate::plugin_api::user_avatars::source(uid, original);
    if let Some((asset, _)) = custom
        .as_deref()
        .or(original)
        .filter(|url| url.starts_with("https://"))
        .and_then(crate::plugin_api::notifications::loaded_image)
    {
        let avatar = g.style(g.rounded_image_with_radius(asset, px, px * 0.5), |style| {
            style.flex_shrink(0.0)
        });
        let Some((decoration, _)) = node["decorationSrc"]
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .and_then(crate::plugin_api::notifications::loaded_image)
        else {
            return avatar;
        };
        let size = px * 1.2;
        let frame = g.style(g.flex(g.div()), |style| {
            style.px::<2>(style.layout.size, size);
            style.put(style.layout.align_items, CENTER);
            style.put(style.layout.justify_content, CENTER);
            style.flex_shrink(0.0);
        });
        let overlay = g.style(g.image(decoration, size), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<4>(style.layout.inset, 0.0);
        });
        return g.child(g.child(frame, avatar), overlay);
    }
    let mana_size: u8 = if px <= 18.0 {
        0
    } else if px <= 22.0 {
        1
    } else if px <= 28.0 {
        2
    } else if px <= 36.0 {
        3
    } else {
        4
    };
    if uid != 0
        && let Some(av) = g.native_avatar(uid, name, mana_size)
    {
        return g.style(av, |style| style.flex_shrink(0.0));
    }
    // Fallback circular initial badge when user is not cached in Phoenix's user store.
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_owned());
    let bg = parse_color(node["fallbackColor"].as_str(), BRAND);
    let circle = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.align_items, CENTER);
        style.put(style.layout.justify_content, CENTER);
        style.px::<2>(style.layout.size, px);
        style.px::<4>(style.layout.corner_radii, px * 0.5);
        style.flex_shrink(0.0);
        style.background(bg);
    });
    g.child(circle, g.text(&initial, (px * 0.44).max(10.0), 700.0, TEXT))
}

pub(super) fn render_node(g: &Gpui, node: &Value, depth: usize) -> Div {
    draw_node(g, node, depth, None)
}

fn draw_node(g: &Gpui, node: &Value, depth: usize, body: Option<&ModalBody>) -> Div {
    if depth >= MAX_NODE_DEPTH {
        return g.div();
    }
    let render_child = |child: &Value| draw_node(g, child, depth + 1, body);
    let kind = node["type"].as_str().unwrap_or_default();
    match kind {
        "stack" => {
            let gap = node["gap"].as_f64().unwrap_or(6.0) as f32;
            let mut stack = g.stack(gap);
            if let Some(align) = node["align"].as_str() {
                let code = match align {
                    "center" => CENTER,
                    "end" => FLEX_END,
                    "stretch" => STRETCH,
                    _ => START,
                };
                stack = g.style(stack, |style| style.put(style.layout.align_items, code));
            }
            if let Some(justify) = node["justify"].as_str() {
                let code = match justify {
                    "between" => SPACE_BETWEEN,
                    "center" => CENTER,
                    "end" => FLEX_END,
                    _ => START,
                };
                stack = g.style(stack, |style| style.put(style.layout.justify_content, code));
            }
            stack = modal_box(g, stack, node);
            for child in node["children"].as_array().into_iter().flatten() {
                stack = g.child(stack, render_child(child));
            }
            if node["dragGrid"] == true {
                stack = g.attach_image_pointer(stack, false, |kind, x, y| {
                    dispatch_modal_action("grid-pointer", Some(&format!("{kind},{x:.5},{y:.5}")), None);
                });
            }
            stack
        }
        "row" => {
            let gap = node["gap"].as_f64().unwrap_or(8.0) as f32;
            let justify = match node["justify"].as_str() {
                Some("between") => SPACE_BETWEEN,
                Some("around") => SPACE_AROUND,
                Some("center") => CENTER,
                Some("end") => FLEX_END,
                _ => START,
            };
            let align = match node["align"].as_str() {
                Some("start") => START,
                Some("end") => FLEX_END,
                Some("stretch") => STRETCH,
                _ => CENTER,
            };
            let wrap = node["wrap"].as_bool().unwrap_or(false);
            let mut container = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.align_items, align);
                style.put(style.layout.justify_content, justify);
                style.px::<2>(style.layout.gap, gap);
                if wrap {
                    style.put(style.layout.flex_wrap, 1u8);
                }
            });
            container = modal_box(g, container, node);
            for child in node["children"].as_array().into_iter().flatten() {
                container = g.child(container, render_child(child));
            }
            container
        }
        "scroll" => {
            let Some(id) = place(PlaceKind::Scroll, node["id"].as_str().unwrap_or("main")) else {
                return g.div();
            };
            let gap = node["gap"].as_f64().unwrap_or(4.0) as f32;
            let mut inner = g.stack(gap);
            inner = g.style(inner, |style| {
                if let Some(p) = node["padding"].as_f64() {
                    style.px::<4>(style.layout.padding, p as f32);
                }
                if let Some(px) = node["paddingX"].as_f64() {
                    style.px::<1>(style.layout.padding + 8, px as f32);
                    style.px::<1>(style.layout.padding + 24, px as f32);
                }
                if let Some(py) = node["paddingY"].as_f64() {
                    style.px::<1>(style.layout.padding, py as f32);
                    style.px::<1>(style.layout.padding + 16, py as f32);
                }
            });
            for child in node["children"].as_array().into_iter().flatten() {
                inner = g.child(inner, render_child(child));
            }
            let mut height = node["height"].as_f64().map(|v| v as f32);
            let mut max_height = node["maxHeight"].as_f64().map(|v| v as f32);
            if let Some(reserved) = node["reservedHeight"].as_f64().filter(|&v| v > 0.0) {
                let available = Gpui::render_viewport().map_or(340.0, |[_, h]| (h - reserved as f32).max(80.0));
                // A capped scroll area should still shrink to fit short content.
                if height.is_none() && max_height.is_some() {
                    max_height = max_height.map(|h| h.min(available));
                } else {
                    height = Some(height.map_or(available, |h| h.min(available)));
                }
            }
            let width = node["width"].as_f64().map(|v| v as f32);
            let grow = node["flexGrow"].as_f64().is_some_and(|v| v > 0.0);
            g.scroll_box(id, height, max_height, width, grow, inner)
        }
        "select" => {
            let id = node["id"].as_str().unwrap_or("select");
            let Some(place) = place(PlaceKind::Select, id) else {
                return g.div();
            };
            super::settings::tabs::plugins::modal_select(g, place, node)
        }
        "tabs" => {
            let active_id = node["active"].as_str().unwrap_or_default();
            let active = g
                .theme_color("interactive-text-active")
                .or_else(|| g.theme_color("text-default"))
                .unwrap_or(TEXT);
            let inactive = g.theme_color("text-muted").unwrap_or(MUTED);
            let indicator_color = g.theme_color("background-brand").unwrap_or(BRAND);
            let divider = g.theme_color("border-subtle").unwrap_or(DIVIDER);
            let hover = g.theme_color("interactive-background-hover").unwrap_or(HOVER_PILL);
            let action_prefix = node["action"].as_str().unwrap_or("tab");
            let mut bar = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.align_items, FLEX_END);
                style.put(style.layout.justify_content, SPACE_AROUND);
                style.px::<2>(style.layout.gap, 12.0);
                style.px::<1>(style.layout.border_widths + 16, 1.0);
                style.put(style.layout.border_color, 1u32);
                style.put(style.layout.border_color + 4, divider);
            });
            for item in node["items"].as_array().into_iter().flatten() {
                let item_id = item["id"].as_str().unwrap_or_default();
                let label = item["label"].as_str().unwrap_or(item_id);
                let is_active = item_id == active_id;
                let text_color = if is_active { active } else { inactive };
                let tab_text = g.text(label, 14.0, if is_active { 600.0 } else { 500.0 }, text_color);
                let indicator = g.style(g.div(), |style| {
                    style.width(1.0);
                    style.px::<1>(style.layout.size + 8, 2.5);
                    style.px::<4>(style.layout.corner_radii, 2.0);
                    style.background(if is_active { indicator_color } else { TRANSPARENT });
                });
                let mut tab = g.style(g.stack(8.0), |style| {
                    style.put(style.layout.align_items, CENTER);
                    style.px::<1>(style.layout.padding, 4.0);
                    style.px::<1>(style.layout.padding + 8, 14.0);
                    style.px::<1>(style.layout.padding + 24, 14.0);
                    style.px::<4>(style.layout.corner_radii, 6.0);
                });
                tab = g.child(tab, tab_text);
                tab = g.child(tab, indicator);
                if !is_active {
                    tab = g.hover_background(tab, hover);
                }
                tab = g.attach_left_click_owned(tab, &format!("{action_prefix}:{item_id}"), on_modal_click);
                bar = g.child(bar, tab);
            }
            bar
        }
        "card" => {
            let gap = node["gap"].as_f64().unwrap_or(8.0) as f32;
            let padding = node["padding"].as_f64().unwrap_or(12.0) as f32;
            let bordered = node["bordered"].as_bool().unwrap_or(true);
            let mut container = g.card(gap, padding, SURFACE, bordered);
            container = modal_box(g, container, node);
            for child in node["children"].as_array().into_iter().flatten() {
                container = g.child(container, render_child(child));
            }
            container
        }
        "divider" => {
            if node["vertical"].as_bool() == Some(true) {
                g.style(g.div(), |style| {
                    style.px::<1>(style.layout.size, 1.0);
                    style.flex_shrink(0.0);
                    style.background(DIVIDER);
                    if let Some(h) = node["height"].as_f64().filter(|&v| v > 0.0) {
                        style.px::<1>(style.layout.size + 8, h as f32);
                    }
                })
            } else {
                g.divider()
            }
        }
        "plugin_card" => {
            let name = node["name"].as_str().unwrap_or_default();
            super::settings::tabs::plugins::new_plugin_card(g, name, node["isNew"].as_bool().unwrap_or(false))
        }
        "plugin_settings" => {
            let name = node["name"].as_str().unwrap_or_default();
            super::settings::tabs::plugins::modal(g, name)
        }
        "switch" => {
            let action = node["action"].as_str().unwrap_or("toggle");
            let name = node["id"].as_str().unwrap_or(action);
            let Some(id) = place(PlaceKind::Switch, name) else {
                return g.div();
            };
            let change = super::gpui::SwitchAction::owned(action, |action, checked| {
                dispatch_modal_action(action, Some(if checked { "true" } else { "false" }), None);
            });
            g.switch_with_action(
                id,
                node["label"].as_str().unwrap_or_default(),
                node["description"].as_str().unwrap_or_default(),
                node["value"].as_bool() == Some(true),
                node["disabled"].as_bool() == Some(true),
                change,
            )
        }
        "checkbox" => {
            let checked = node["value"].as_bool() == Some(true);
            let box_div = g.style(g.flex(g.div()), |style| {
                style.px::<2>(style.layout.size, 20.0);
                style.px::<4>(style.layout.corner_radii, 5.0);
                style.put(style.layout.align_items, CENTER);
                style.put(style.layout.justify_content, CENTER);
                style.flex_shrink(0.0);
                if checked {
                    style.background(BRAND);
                } else {
                    style.border_with_color(MUTED);
                }
            });
            let box_div = if checked {
                g.child(box_div, g.hover_icon("icons/CheckmarkLargeBold.svg", 13.0, TEXT, TEXT))
            } else {
                box_div
            };
            let label = g.text(node["label"].as_str().unwrap_or_default(), 13.0, 500.0, TEXT);
            let row = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.align_items, CENTER);
                style.px::<2>(style.layout.gap, 8.0);
            });
            let row = g.child(g.child(row, box_div), label);
            let action = node["action"].as_str().unwrap_or_default();
            g.attach_left_click_owned(row, action, on_modal_click)
        }
        "heading" => {
            let title = node["title"].as_str().unwrap_or_default();
            let mut box_div = g.child(g.stack(4.0), g.text(title, 15.0, 700.0, TEXT));
            if let Some(desc) = node["description"].as_str().filter(|s| !s.is_empty()) {
                box_div = g.child(box_div, g.text(desc, 13.0, 0.0, MUTED));
            }
            box_div
        }
        "text" => {
            let text = node["text"].as_str().unwrap_or_default();
            let size = node["size"].as_f64().unwrap_or(14.0) as f32;
            let weight = node["weight"].as_f64().unwrap_or(0.0) as f32;
            let raw = node["color"].as_str();
            let color = node_text_color(g, raw, parse_color(raw, TEXT));
            let label = g.text(text, size, weight, color);
            let width = node["width"].as_f64().filter(|&w| w > 0.0);
            let grow = node["flexGrow"].as_f64().is_some_and(|v| v > 0.0);
            if width.is_some() || grow {
                let wrap = g.style(g.div(), |style| {
                    if let Some(w) = width {
                        style.px::<1>(style.layout.size, w as f32);
                        style.flex_shrink(0.0);
                    }
                    if grow {
                        style.flex_grow(1.0);
                        style.px::<1>(style.layout.min_size, 0.0);
                    }
                    style.put(style.layout.overflow, [2u8; 2]);
                });
                g.child(wrap, label)
            } else {
                label
            }
        }
        "dot" => {
            let size = node["size"].as_f64().unwrap_or(12.0) as f32;
            let color = parse_color(node["color"].as_str(), MUTED);
            g.style(g.div(), |style| {
                style.px::<2>(style.layout.size, size);
                style.px::<4>(style.layout.corner_radii, size * 0.5);
                style.flex_shrink(0.0);
                style.background(color);
            })
        }
        "badge" => render_badge(g, node),
        "user_mention" => {
            let id = node["userId"].as_str().unwrap_or_default();
            let name = node["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(id);
            if let Ok(user) = id.parse()
                && crate::plugin_api::extensions::is_snowflake(user)
                && let Some(place) = place(PlaceKind::Button, id)
                && let Some(mention) = g.user_mention(place, name, user)
            {
                return mention;
            }
            g.text(name, 14.0, 600.0, TEXT)
        }
        "avatar" => render_avatar(g, node),
        "perm_icon" => {
            let allowed = node["state"].as_str() != Some("denied");
            let (icon_path, color) = if allowed {
                ("icons/CheckmarkLargeBold.svg", GREEN)
            } else {
                ("icons/XLarge.svg", RED)
            };
            let box_div = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.align_items, CENTER);
                style.put(style.layout.justify_content, CENTER);
                style.px::<2>(style.layout.size, 24.0);
                style.px::<4>(style.layout.corner_radii, 4.0);
                style.px::<4>(style.layout.border_widths, 1.0);
                style.put(style.layout.border_color, 1u32);
                style.put(style.layout.border_color + 4, PERM_BOX_BORDER);
                style.flex_shrink(0.0);
                style.background(PERM_BOX_BG);
            });
            g.child(box_div, g.hover_icon(icon_path, 14.0, color, color))
        }
        "info_icon" => {
            let tooltip = node["tooltip"].as_str().unwrap_or_default();
            let name = node["id"].as_str().unwrap_or(tooltip);
            if let (false, Some(id)) = (tooltip.is_empty(), place(PlaceKind::Info, name)) {
                g.slot_icon_button(
                    id,
                    tooltip,
                    "icons/CircleInformation.svg",
                    22.0,
                    16.0,
                    11.0,
                    MUTED,
                    TEXT,
                    None,
                    on_noop_button,
                )
            } else {
                g.hover_icon("icons/CircleInformation.svg", 16.0, MUTED, TEXT)
            }
        }
        "icon" => {
            if let Some(icon_path) = g.valid_icon(node) {
                let size = node["size"].as_f64().unwrap_or(16.0) as f32;
                let color = parse_color(node["color"].as_str(), MUTED);
                g.hover_icon(icon_path, size, color, color)
            } else {
                g.div()
            }
        }
        "image" => {
            let src = node["src"].as_str().unwrap_or_default();
            let size = node["size"].as_f64().unwrap_or(48.0) as f32;
            let radius = node["radius"].as_f64().unwrap_or(8.0) as f32;
            let width = node["width"].as_f64().filter(|&w| w > 0.0).map(|w| w as f32);
            let height = node["height"].as_f64().filter(|&h| h > 0.0).map(|h| h as f32);
            if node["animated"] == true && src.starts_with("https://") {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let Some(asset) = (if node["video"] == true {
                    super::expression_picker::video_preview(src)
                } else {
                    Some(src)
                }) else {
                    return g.text("Video preview unavailable", 12.0, 500.0, [0.0, 0.0, 0.6, 1.0]);
                };
                let mut hasher = DefaultHasher::new();
                asset.hash(&mut hasher);
                if asset
                    .split(['?', '#'])
                    .next()
                    .is_some_and(|path| path.ends_with(".gif") || path.ends_with(".webp"))
                {
                    super::expression_picker::refresh_gallery();
                }
                let (w, h) = (width.unwrap_or(size), height.unwrap_or(size));
                let frame = g.style(g.flex(g.div()), |style| {
                    style.px::<1>(style.layout.size, w);
                    style.px::<1>(style.layout.size + 8, h);
                    style.put(style.layout.overflow, [2u8; 2]);
                    style.flex_shrink(0.0);
                });
                return g.child(frame, g.animated_cover(asset, w, h, radius, hasher.finish()));
            }
            let image = match (src.is_empty(), width, height) {
                (true, ..) => g.div(),
                (false, Some(width), Some(height)) => g.wide_image(src, width, height),
                (false, None, Some(height)) => g.animated_cover_fill_width(src, height, radius, 0),
                (false, ..) => g.rounded_image_with_radius(src, size, radius),
            };
            match node["pointer"].as_str() {
                Some(mode @ ("drag" | "hover")) => g.attach_image_pointer(image, mode == "hover", |kind, x, y| {
                    dispatch_modal_action("image-pointer", Some(&format!("{kind},{x:.5},{y:.5}")), None);
                }),
                _ => image,
            }
        }
        "code" => {
            let size = node["size"].as_f64().unwrap_or(13.0) as f32;
            let json = node["language"] == "json";
            let palette = CodePalette::resolve(json, |name| g.theme_color(name));
            let mut block = g.style(g.stack(0.0), |style| {
                style.px::<4>(style.layout.padding, 8.0);
                style.px::<4>(style.layout.corner_radii, 4.0);
                style.border_with_color(palette.border);
                style.background(palette.background);
                if let Some(family) = style.layout.font_family {
                    style.put(family, SharedString::new(CODE_FONT));
                }
            });
            let text = visible_code(node["text"].as_str().unwrap_or_default());
            #[cfg(all(windows, target_arch = "x86_64"))]
            if !text.is_empty()
                && let Some(view) = std::num::NonZeroU64::new(Gpui::active_render_view_id())
            {
                let mut json_colors = Vec::new();
                let native = if json {
                    json_colors = code_colors(text, &palette);
                    None
                } else {
                    body.and_then(|body| body.syntax.colors(node["language"].as_str()?, text, MOST_CODE_SPANS))
                };
                let colors = native.as_deref().unwrap_or(&json_colors);
                if let Some(content) = g.selectable_code(code_id(view.get(), text), text, colors) {
                    let content = g.style(content, |style| {
                        style.px::<1>(style.layout.font_size, size);
                        style.put(style.layout.text_color, 1u32);
                        style.put(style.layout.text_color + 4, palette.text);
                    });
                    return g.child(block, content);
                }
            }
            let mut remaining = if json { MOST_CODE_SPANS } else { 0 };
            for line in text.split('\n') {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if remaining == 0 || line.is_empty() {
                    block = g.child(
                        block,
                        g.text(if line.is_empty() { " " } else { line }, size, 0.0, palette.text),
                    );
                    continue;
                }
                let mut row = g.flex(g.div());
                for (span, color) in json_spans(line, &mut remaining, &palette) {
                    row = g.child(row, g.text(span, size, 0.0, color));
                }
                block = g.child(block, row);
            }
            block
        }
        "markdown" => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let text = node["text"].as_str().unwrap_or_default();
            let format_timestamps =
                |text: &str| format_timestamp_tags(text, now, super::settings::tabs::equicord::local_time);
            let size = node["size"].as_f64().unwrap_or(14.0) as f32;
            let weight = node["weight"].as_f64().unwrap_or(0.0) as f32;
            let raw = node["color"].as_str();
            let color = node_text_color(g, raw, parse_color(raw, TEXT));
            if node["blocks"] != false {
                let look = MarkdownLook {
                    size,
                    weight,
                    color,
                    link: node_text_color(g, Some("theme:text-link"), LINK),
                    muted: node_text_color(g, Some("theme:text-muted"), MUTED),
                    reveal_all: node["revealSpoilers"] == true,
                    interaction: body.map(|body| {
                        // The Value tree is immutable for this body generation.
                        let node = std::ptr::from_ref(node).addr();
                        let revealed = body
                            .revealed_spoilers
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&node)
                            .cloned()
                            .unwrap_or_default();
                        MarkdownInteraction {
                            generation: body.generation,
                            node,
                            revealed,
                        }
                    }),
                };
                let blocks = plugin_markdown::parse(text, &|tag| {
                    let formatted = format_timestamps(tag);
                    (formatted != tag).then_some(formatted)
                });

                let rendered = draw_markdown_blocks(g, &blocks, &look, depth);
                return if let Some(body) = body
                    && !node["linkControls"].is_null()
                {
                    markdown_link_controls(g, rendered, &blocks, &look, body, &node["linkControls"])
                } else {
                    rendered
                };
            }
            let mut lines = g.stack(0.0);
            for line in format_timestamps(text).lines() {
                lines = g.child(
                    lines,
                    g.text(if line.is_empty() { " " } else { line }, size, weight, color),
                );
            }
            lines
        }
        "notice" => {
            let text = node["text"].as_str().unwrap_or_default();
            let (icon, color) = match node["color"].as_str() {
                Some("danger") => ("icons/Warning.svg", RED),
                Some("warn") => ("icons/Warning.svg", YELLOW),
                _ => ("icons/CircleInformation.svg", LINK),
            };
            let icon = g.valid_icon(node).unwrap_or(icon);
            let content = g.rich_text(&[(text, None)], 13.0, color, |_| {});
            g.notice(icon, color, content)
        }
        "input" => {
            let action = node["action"].as_str().unwrap_or("input");
            let value = node["value"].as_str().unwrap_or_default();
            let placeholder =
                interned_placeholder(node["placeholder"].as_str().unwrap_or_default()).unwrap_or_default();
            let id = node["id"].as_str().filter(|id| !id.is_empty()).unwrap_or(action);
            let Some(place) = input_place(id, action) else {
                return g.text(value, 13.0, 0.0, MUTED);
            };
            let holder = || {
                g.style(g.div(), |style| {
                    style.flex_grow(1.0);
                })
            };
            (node["multiline"] == true)
                .then(|| g.text_area(holder, place, value, placeholder, on_modal_input))
                .flatten()
                .or_else(|| g.text_input(holder, place, value, placeholder, on_modal_input))
                .unwrap_or_else(|| g.text(value, 13.0, 0.0, MUTED))
        }
        "slider" => {
            let action = node["action"].as_str().unwrap_or("slider");
            let id = node["id"].as_str().filter(|id| !id.is_empty()).unwrap_or(action);
            let value = node["value"].as_f64().unwrap_or_default();
            let disabled = node["disabled"].as_bool().unwrap_or(false);
            let markers: Vec<f64> = node["markers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .collect();
            let marks: Vec<(f32, String)> = markers
                .iter()
                .map(|&marker| (marker as f32, marker.to_string()))
                .collect();
            let joined: Vec<String> = markers.iter().map(f64::to_string).collect();
            let arg = format!(
                "{}\x1f{}\x1f{action}\x1f{id}",
                node["stickToMarkers"] != false,
                joined.join(",")
            );
            g.slider(value as f32, &marks, disabled, &value.to_string(), &arg, on_modal_slide)
        }
        "color" => {
            let value = node["value"].as_str().unwrap_or_default();
            let swatch = g.style(g.div(), |style| {
                style.px::<2>(style.layout.size, 32.0);
                style.px::<4>(style.layout.corner_radii, 4.0);
                style.flex_shrink(0.0);
                style.border();
                style.background(parse_color(Some(value), TRANSPARENT));
            });
            let mut input = node.clone();
            input["type"] = "input".into();
            let row = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.align_items, CENTER);
                style.px::<2>(style.layout.gap, 8.0);
            });
            g.child(g.child(row, swatch), render_child(&input))
        }
        "button" => {
            let action = node["action"].as_str().unwrap_or("click");
            let name = node["id"].as_str().unwrap_or(action);
            let Some(place) = button_place(PlaceKind::Button, name, action) else {
                return g.div();
            };
            let label = node["label"].as_str().unwrap_or_default();
            let variant = parse_variant(node["variant"].as_str());
            let size = match node["size"].as_str() {
                Some("small") => SMALL,
                _ => MEDIUM,
            };
            let disabled = node["disabled"].as_bool().unwrap_or(false);
            let emoji = node["image"].as_str().filter(|url| {
                !disabled
                    && url
                        .strip_prefix("https://cdn.discordapp.com/emojis/")
                        .and_then(|s| s.strip_suffix(".png"))
                        .is_some_and(|id| id.parse::<u64>().is_ok())
            });
            let glyph = emoji
                .and_then(crate::plugin_api::notifications::loaded_image)
                .map(|(asset, _)| {
                    let side = if node["size"] == "small" { 18.0 } else { 22.0 };
                    (g.image(asset, side), side + 6.0)
                });
            if !disabled
                && label.is_empty()
                && let Some(tooltip) = node["tooltip"].as_str()
                && let Some(icon) = g.valid_icon(node)
            {
                let (color, hover, bg) = Gpui::slot_icon_colors(node);
                let glyph = g.hover_icon(icon, 18.0, color, hover);
                return g.slot_glyph_button_owned(place, action, tooltip, glyph, 32.0, 4.0, bg, on_modal_button);
            }
            let image = glyph.or_else(|| g.button_image(node, 28.0)).or_else(|| {
                let url = node["image"]
                    .as_str()
                    .filter(|url| !disabled && url.starts_with("https://"))?;
                let size = node["imageSize"].as_f64().unwrap_or(28.0).clamp(12.0, 128.0) as f32;
                let (asset, _) = crate::plugin_api::notifications::loaded_image(url)?;
                Some((g.raster_image(asset, size, 4.0), size))
            });
            if let Some((image, box_size)) = image {
                let tooltip = node["tooltip"].as_str().unwrap_or(label);
                let (_, _, bg) = Gpui::slot_icon_colors(node);
                return g.slot_glyph_button_owned(place, action, tooltip, image, box_size, 4.0, bg, on_modal_button);
            }
            modal_button(g, place, action, label, variant, size, disabled, g.valid_icon(node))
        }
        _ => g.div(),
    }
}

fn render_active_modal(g: &Gpui, _title: &str) -> Div {
    let snapshot = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(modal) = snapshot else {
        return g.div();
    };
    begin_render();
    let min_width: Option<f32> = match modal.size {
        MODAL_SIZE_XL => Some(740.0),
        MODAL_SIZE_LG => Some(620.0),
        MODAL_SIZE_MD => Some(440.0),
        _ => None,
    };

    let mut root = g.stack(12.0);
    if let Some(width) = modal.body.node["width"]
        .as_f64()
        .filter(|&width| width.is_finite() && width > 0.0)
    {
        let width = Gpui::render_viewport().map_or(width as f32, |[w, _]| (width as f32).min((w - 96.0).max(100.0)));
        root = g.style(root, |style| {
            style.px::<1>(style.layout.size, width);
            style.px::<1>(style.layout.min_size, 0.0);
        });
    } else if let Some(limit) = modal.body.node["maxWidth"].as_f64().filter(|&v| v > 0.0) {
        // The native modal can be narrower than the window when another panel is open.
        root = g.style(root, |style| {
            style.width(1.0);
            style.px::<1>(style.layout.min_size, 0.0);
            style.px::<1>(style.layout.max_size, limit as f32);
        });
    } else if let Some(mw) = min_width {
        root = g.style(root, |style| {
            style.px::<1>(style.layout.min_size, mw);
        });
    }

    let body_div = draw_node(g, &modal.body.node, 0, Some(&modal.body));
    root = g.child(root, body_div);

    let header_action = &modal.body.node["headerAction"];
    if let Some(action) = header_action["action"].as_str()
        && let Some(place) = button_place(PlaceKind::Button, "header-action", action)
    {
        let label = header_action["label"].as_str().unwrap_or("Add");
        let glyph = g.style(g.div(), |style| {
            style.px::<2>(style.layout.size, 16.0);
            style.flex_shrink(0.0);
        });
        let horizontal = g.style(g.div(), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 7.25);
            style.px::<1>(style.layout.inset + 24, 0.0);
            style.px::<1>(style.layout.size, 16.0);
            style.px::<1>(style.layout.size + 8, 1.5);
            style.background(MUTED);
        });
        let vertical = g.style(g.div(), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 0.0);
            style.px::<1>(style.layout.inset + 24, 7.25);
            style.px::<1>(style.layout.size, 1.5);
            style.px::<1>(style.layout.size + 8, 16.0);
            style.background(MUTED);
        });
        let glyph = g.child(g.child(glyph, horizontal), vertical);
        let button = g.slot_glyph_button_owned(place, action, label, glyph, 28.0, 4.0, None, on_modal_button);
        let button = g.style(button, |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, -58.0);
            style.px::<1>(style.layout.inset + 8, -48.0);
        });
        root = g.deferred_overlay(root, button, None);
    }

    if !modal.footer.is_empty() {
        let mut footer = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, CENTER);
            style.put(style.layout.justify_content, FLEX_END);
            style.px::<2>(style.layout.gap, 10.0);
            style.px::<1>(style.layout.padding, 10.0);
            style.px::<1>(style.layout.border_widths, 1.0);
            style.put(style.layout.border_color, 1u32);
            style.put(style.layout.border_color + 4, DIVIDER);
        });
        for btn in &modal.footer {
            let action = btn["action"].as_str().unwrap_or("click");
            let name = btn["id"].as_str().unwrap_or(action);
            let Some(place) = button_place(PlaceKind::Footer, name, action) else {
                continue;
            };
            let label = btn["label"].as_str().unwrap_or_default();
            let variant = parse_variant(btn["variant"].as_str());
            let disabled = btn["disabled"].as_bool().unwrap_or(false);
            let el = modal_button(g, place, action, label, variant, MEDIUM, disabled, g.valid_icon(btn));
            footer = g.child(footer, el);
        }
        root = g.child(root, footer);
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_previews_only_register_small_pngs() {
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR5kAAAAASUVORK5CYII=";
        let mut body = json!({"type":"row","children":[
            {"type":"image","src":png},
            {"type":"image","src":"data:image/png;base64,AAAA"},
            {"type":"image","src":"icons/Image.svg"}
        ]});
        let mut previews = Vec::new();
        prepare_previews(&mut body, &mut previews, 0);
        assert_eq!(previews.len(), 1);
        assert_eq!(body["children"][0]["src"], previews[0].0);
        assert_eq!(body["children"][2]["src"], "icons/Image.svg");
    }

    #[test]
    fn modal_code_uses_active_colors_in_plain_and_selectable_json() {
        let text = r#"{"k":["雪",7,true]}"#;
        for (base, background) in [
            ([0.0, 0.0, 0.12, 1.0], [0.0, 0.0, 0.9, 0.8]),
            ([0.0, 0.0, 0.96, 1.0], [0.0, 0.0, 0.1, 0.65]),
        ] {
            let key = [0.7, 0.5, 0.6, 1.0];
            let value = [0.2, 0.4, 0.5, 1.0];
            let keyword = [0.35, 0.7, 0.45, 1.0];
            let border = [0.7, 0.05, 0.55, 0.18];
            let token = |name: &str| match name {
                "text-code" => Some(base),
                "background-code" => Some(background),
                "border-subtle" => Some(border),
                "text-code-property" => Some(key),
                "text-code-string" => Some(value),
                "text-code-keyword" => Some(keyword),
                "text-code-number" => None,
                _ => panic!("unexpected token {name}"),
            };
            let plain = CodePalette::resolve(false, |name| {
                assert!(!name.starts_with("text-code-"));
                token(name)
            });
            assert_eq!((plain.text, plain.background, plain.border), (base, background, border));
            let json = CodePalette::resolve(true, token);
            let mut remaining = MOST_CODE_SPANS;
            let colored = json_spans(text, &mut remaining, &json)
                .filter(|(_, color)| *color != base)
                .collect::<Vec<_>>();
            assert_eq!(
                colored,
                [("\"k\"", key), ("\"雪\"", value), ("7", YELLOW), ("true", keyword)]
            );
            #[cfg(all(windows, target_arch = "x86_64"))]
            assert_eq!(
                code_colors(text, &json)
                    .into_iter()
                    .map(|(range, color)| (&text[range], color))
                    .collect::<Vec<_>>(),
                colored
            );
        }
    }

    #[test]
    fn json_colors_keep_indentation_escapes_and_number_spelling() {
        let palette = CodePalette::resolve(true, |_| None);
        let mut remaining = MOST_CODE_SPANS;
        let line = "\t  \"a\\\"b\" : [\"雪\\\\\", -1.20e+3, true, false, null]  ";
        assert_eq!(
            json_spans(line, &mut remaining, &palette).collect::<Vec<_>>(),
            [
                ("\t  ", TEXT),
                ("\"a\\\"b\"", LINK),
                (" : [", TEXT),
                ("\"雪\\\\\"", GREEN),
                (", ", TEXT),
                ("-1.20e+3", YELLOW),
                (", ", TEXT),
                ("true", RED),
                (", ", TEXT),
                ("false", RED),
                (", ", TEXT),
                ("null", RED),
                ("]  ", TEXT),
            ]
        );
    }

    #[test]
    fn exhausted_json_budget_leaves_the_rest_of_the_block_plain() {
        let palette = CodePalette::resolve(true, |_| None);
        let mut remaining = 1;
        assert_eq!(
            json_spans("1, 2", &mut remaining, &palette).collect::<Vec<_>>(),
            [("1", YELLOW), (", 2", TEXT)]
        );
        assert_eq!(
            json_spans("true", &mut remaining, &palette).next(),
            Some(("true", TEXT))
        );
    }

    #[test]
    fn unfinished_json_strings_stay_plain() {
        let palette = CodePalette::resolve(true, |_| None);
        assert_eq!(json_spans("\"雪\\", &mut 10, &palette).next(), Some(("\"雪\\", TEXT)));
    }

    #[test]
    fn modal_code_selection_stops_at_the_visible_prefix() {
        let first = "a\r\n".repeat(MOST_CODE_LINES);
        assert_eq!(
            visible_code(&(first.clone() + "hidden")),
            first.trim_end_matches("\r\n")
        );
        let first = "a".repeat(MOST_CODE_BYTES - 1);
        assert_eq!(visible_code(&(first.clone() + "雪")), first);
        assert_eq!(visible_code("\t a\n\nb\n"), "\t a\n\nb\n");
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn modal_code_ranges_follow_the_original_text_and_isolate_siblings() {
        let palette = CodePalette::resolve(true, |_| None);
        let text = "{\r\n\t\"雪\": \"🌤️\",\r\n\r\n \"a\": 2\n}\n";
        let ranges = code_colors(text, &palette);
        assert_eq!(
            ranges
                .iter()
                .map(|(range, color)| (&text[range.clone()], *color))
                .collect::<Vec<_>>(),
            [("\"雪\"", LINK), ("\"🌤️\"", GREEN), ("\"a\"", LINK), ("2", YELLOW)]
        );
        assert_eq!(
            code_colors(&"1,".repeat(MOST_CODE_SPANS), &palette).len(),
            MOST_CODE_SPANS / 2
        );
        begin_render();
        let first = code_id(12, text);
        let second = code_id(12, text);
        assert_ne!(first, second);
        begin_render();
        assert_eq!(code_id(12, text), first);
        assert_eq!(code_id(12, text), second);
        assert_ne!(code_id(13, text), first);
        assert_ne!(code_id(12, "updated"), first);
    }

    static MODAL: Mutex<()> = Mutex::new(());

    #[test]
    fn markdown_link_controls_group_styled_words_and_omit_hidden_destinations() {
        let blocks = plugin_markdown::parse(
            "[one **styled** link](https://example.org/one)\n> ||[covered](https://example.org/hidden)|| `[code](https://example.org/ignored)`",
            &|_| None,
        );
        let mut links = Vec::new();
        markdown_links(&blocks, &|span| span.style.spoiler.is_some(), &mut links);
        assert_eq!(
            links,
            [Some(("https://example.org/one", "one styled link".into())), None]
        );
        links.clear();
        markdown_links(&blocks, &|_| false, &mut links);
        assert_eq!(links[1], Some(("https://example.org/hidden", "covered".into())));
    }

    #[test]
    fn modal_markdown_links_expire_when_the_body_is_replaced_or_unloaded() {
        let _modal = MODAL.lock().unwrap_or_else(|e| e.into_inner());
        let first = ModalBody::new(json!({}));
        let generation = first.generation;
        let token = format!("{generation}:https://example.org:443/docs");
        *ACTIVE_MODAL.lock().unwrap() = Some(ActivePluginModal {
            previews: Vec::new(),
            preview: None,
            recorder: None,
            mode: ModalMode::Custom {
                id: 9,
                owner: "TestMarkdown".into(),
            },
            title: String::new(),
            size: MODAL_SIZE_SM,
            body: first,
            footer: Vec::new(),
        });
        assert_eq!(active_markdown_link(&token), Some("https://example.org:443/docs"));
        assert_eq!(active_markdown_link(&format!("{generation}:file:///example")), None);

        let second = ModalBody::new(json!({}));
        let second_token = format!("{}:https://example.org/new", second.generation);
        ACTIVE_MODAL.lock().unwrap().as_mut().unwrap().body = second;
        assert_eq!(active_markdown_link(&token), None);
        assert_eq!(active_markdown_link(&second_token), Some("https://example.org/new"));
        assert!(forget_owner("TestMarkdown"));
        assert_eq!(active_markdown_link(&second_token), None);
    }

    #[test]
    fn an_input_keeps_its_place_and_action_when_a_node_is_added_before_it() {
        let _modal = MODAL.lock().unwrap_or_else(|e| e.into_inner());
        forget_places();
        begin_render();
        let a = input_place("a", "save a").unwrap();
        let b = input_place("b", "save b").unwrap();
        begin_render();
        let button = button_place(PlaceKind::Button, "nobody", "click").unwrap();
        assert_eq!(input_place("a", "save a"), Some(a));
        assert_eq!(input_place("b", "save b"), Some(b));
        assert!(![a, b].contains(&button));
        assert_eq!(input_action(a).as_deref(), Some("save a"));
    }

    #[test]
    fn close_and_confirm_keep_a_place_after_the_places_run_out() {
        let _modal = MODAL.lock().unwrap_or_else(|e| e.into_inner());
        forget_places();
        begin_render();
        for index in 0..MOST_PLACES {
            assert!(place(PlaceKind::Button, &index.to_string()).is_some());
        }
        assert_eq!(place(PlaceKind::Button, "nobody"), None);
        assert_eq!(
            button_place(PlaceKind::Footer, "cancel", CLOSE_ACTION),
            Some(CLOSE_PLACE)
        );
        assert_eq!(
            button_place(PlaceKind::Footer, "ok", CONFIRM_ACTION),
            Some(CONFIRM_PLACE)
        );
        forget_places();
    }

    #[test]
    fn timestamp_tags_render_in_every_discord_style() {
        fn utc(seconds: u64) -> [u16; 5] {
            assert_eq!(seconds, 1_798_000_000);
            [2026, 12, 23, 4, 26]
        }
        let now = 1_798_000_000 - 7_200;
        let styles = ["t", "T", "d", "D", "f", "F", "s", "S", "R"]
            .map(|style| format_timestamp_tags(&format!("<t:1798000000:{style}>"), now, utc));
        assert_eq!(
            styles,
            [
                "4:26 AM",
                "4:26:40 AM",
                "12/23/2026",
                "December 23, 2026",
                "December 23, 2026 4:26 AM",
                "Wednesday, December 23, 2026 4:26 AM",
                "12/23/2026 4:26 AM",
                "12/23/2026 4:26:40 AM",
                "in 2 hours",
            ]
        );
        assert_eq!(
            format_timestamp_tags("at <t:1798000000> ok", now, utc),
            "at December 23, 2026 4:26 AM ok"
        );
        for (now, relative) in [
            (1_798_000_000 + 10, "a few seconds ago"),
            (1_798_000_000 + 60, "a minute ago"),
            (1_798_000_000 + 600, "10 minutes ago"),
            (1_798_000_000 - 100_000, "in a day"),
            (1_798_000_000 - 864_000, "in 10 days"),
            (1_798_000_000 - 15_552_000, "in 6 months"),
            (1_798_000_000 - 157_680_000, "in 5 years"),
        ] {
            assert_eq!(format_timestamp_tags("<t:1798000000:R>", now, utc), relative);
        }
    }

    #[test]
    fn text_that_is_not_a_timestamp_tag_is_left_as_written() {
        fn never(_: u64) -> [u16; 5] {
            panic!("no tag should be formatted");
        }
        for text in [
            "<t:abc>",
            "<t:12:x>",
            "<t:1",
            "<t:99999999999999999999>",
            "a < b",
            "<t:<t:",
        ] {
            assert_eq!(format_timestamp_tags(text, 0, never), text);
        }
    }

    #[test]
    fn preview_is_scoped_to_its_modal_and_released_after_the_last_render() {
        let _modal = MODAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let png = bytes.into_inner();
        *ACTIVE_MODAL.lock().unwrap() = Some(ActivePluginModal {
            previews: Vec::new(),
            preview: None,
            recorder: None,
            mode: ModalMode::Custom {
                id: 9,
                owner: "Test".into(),
            },
            title: String::new(),
            size: MODAL_SIZE_SM,
            body: ModalBody::new(json!({})),
            footer: Vec::new(),
        });
        assert!(current_custom(9, "Test"));
        assert!(!current_custom(8, "Test"));
        assert!(!current_custom(9, "Other"));
        assert!(set_preview(8, "Test", &png).is_none());
        assert!(set_preview(9, "Other", &png).is_none());
        assert!(set_preview(9, "Test", b"invalid").is_none());
        let first = set_preview(9, "Test", &png).unwrap();
        let snapshot = ACTIVE_MODAL.lock().unwrap().clone().unwrap();
        let second = set_preview(9, "Test", &png).unwrap();
        assert_ne!(first, second);
        assert!(crate::components::artwork::has_runtime(&first));
        drop(snapshot);
        assert!(!crate::components::artwork::has_runtime(&first));
        assert!(!forget_owner("Other"));
        assert!(current_custom(9, "Test"));
        assert!(forget_owner("Test"));
        assert!(!current_custom(9, "Test"));
        assert!(!forget_owner("Test"));
        assert!(!crate::components::artwork::has_runtime(&second));
    }

    #[test]
    fn opening_a_second_modal_forgets_the_first_modals_fields() {
        let _modal = MODAL.lock().unwrap_or_else(|e| e.into_inner());
        forget_places();
        begin_render();
        let a = input_place("a", "save a").unwrap();
        super::super::gpui::remember_text_input(a);
        open_custom(2, "nobody".to_owned(), "Second".to_owned(), None, json!({}), Vec::new());
        assert!(!super::super::gpui::has_text_input(a));
        assert_eq!(input_action(a), None);
    }
}

use crate::plugins::voice_messages::record::Recorder;
pub(crate) fn voice_recording(id: u64) -> Option<Value> {
    let active = ACTIVE_MODAL.lock().unwrap_or_else(|e| e.into_inner());
    let modal = active.as_ref()?;
    if !matches!(&modal.mode, ModalMode::Custom { id: current, owner } if *current == id && owner == "VoiceMessages") {
        return None;
    }
    Some(modal.recorder.as_ref()?.status())
}
