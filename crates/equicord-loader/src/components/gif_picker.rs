use std::{
    collections::hash_map::DefaultHasher,
    ffi::c_void,
    hash::{Hash, Hasher},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
};

use serde_json::{Value, json};

use crate::components::gpui::{self, Div, Gpui, interned_placeholder};
use crate::plugin_api::composer::picker::Target;
use crate::plugin_api::extensions::{self, ExtensionEntry};

pub(super) const SLOT: &str = "gif_picker";
const INPUT: &str = "gif-providers-query";
const SCROLL: &str = "gif-providers-results";
const HOME_SCROLL: &str = "gif-providers-home";
const HEIGHT: f32 = 360.0;
const GAP: f32 = 8.0;
const COLUMN_FRACTION: f32 = 0.49;
const TILE_REFERENCE_WIDTH: f32 = 228.0;
const TEXT: [f32; 4] = [0.0, 0.0, 0.98, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.73, 1.0];
const FIELD: [f32; 4] = [0.0, 0.0, 1.0, 0.08];
const SEARCH_FIELD: [f32; 4] = [0.66, 0.06, 0.13, 1.0];
const MENU: [f32; 4] = [0.66, 0.06, 0.20, 1.0];
const BORDER: [f32; 4] = [0.66, 0.06, 0.34, 1.0];
const BLURPLE: [f32; 4] = [0.6526, 0.8556, 0.6471, 1.0];
const PROVIDERS: [(&str, &str); 3] = [("tenor", "Tenor"), ("giphy", "Giphy"), ("klipy", "Klipy")];

static DRAFT: Mutex<String> = Mutex::new(String::new());
static VIEW: AtomicU64 = AtomicU64::new(0);
static SCROLL_REQUEST: AtomicU64 = AtomicU64::new(u64::MAX);
static TRACE_DRAW: AtomicBool = AtomicBool::new(false);
static TRACED_SCROLL: Mutex<Option<(u64, usize, i32)>> = Mutex::new(None);
static PROVIDERS_OPEN: AtomicBool = AtomicBool::new(false);
static NATIVE_FAVORITES: AtomicBool = AtomicBool::new(false);
static SELECT_FAVORITES: AtomicBool = AtomicBool::new(false);
static MODE_OFFSET: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Mounted {
    target: Target,
    instance: u64,
}

thread_local! {
    static MOUNTED: std::cell::Cell<Option<Mounted>> = const { std::cell::Cell::new(None) };
}

// An explicit channel registration takes precedence over a global one.
// Ties keep registry order. Read metadata and its action revision together.
fn provider(channel: u64) -> Option<(u64, ExtensionEntry)> {
    extensions::with_picker_entries(SLOT, Some(channel), |revision, entries| {
        entries
            .iter()
            .copied()
            .filter(|entry| entry.owner != "GifCollections")
            .min_by_key(|entry| entry.target.is_empty())
            .map(|entry| (revision, entry.clone()))
    })
}

fn current() -> Option<(Target, ExtensionEntry)> {
    let mounted = MOUNTED.get()?;
    let (_, channel) = mounted.target.destination()?;
    let (_, entry) = provider(channel)?;
    (entry.meta[extensions::PICKER_INSTANCE] == mounted.instance).then_some((mounted.target, entry))
}

fn reset(mount: Option<Mounted>, view: u64) -> bool {
    let previous = MOUNTED.replace(mount);
    let old_view = VIEW.swap(view, Relaxed);
    if previous == mount && (mount.is_none() || old_view == view) {
        return false;
    }
    NATIVE_FAVORITES.store(false, Relaxed);
    SELECT_FAVORITES.store(false, Relaxed);
    PROVIDERS_OPEN.store(false, Relaxed);
    SCROLL_REQUEST.store(u64::MAX, Relaxed);
    Gpui.reset_text_input(INPUT);
    set_draft("");
    true
}

pub(crate) fn redraw() {
    if VIEW.load(Relaxed) != 0 {
        let _ = crate::plugin_api::notifications::on_app(redraw_on_app);
    }
}

fn redraw_on_app(app: *mut c_void) {
    Gpui::notify_view(app, VIEW.load(Relaxed));
}

fn dispatch(target: Target, entry: &ExtensionEntry, action: &str, value: Option<&str>) {
    let Some((account, channel)) = target.destination() else {
        return;
    };
    let mut payload = json!({
        "slot": SLOT,
        "owner": entry.owner,
        "id": entry.id,
        "target": entry.target,
        "action": action,
        "value": value,
        "channelId": channel.to_string(),
    });
    if action == "pick" {
        extensions::add_click_modifiers(&mut payload);
    }
    extensions::dispatch_picker(entry, account, payload);
    if action == "pick" && entry.meta["closeOnPick"] == true {
        super::expression_picker::close_picker(target);
    }
}

fn edit_query(_: &'static str, value: &str) {
    if let Some((target, entry)) = current() {
        set_draft(value);
        dispatch(target, &entry, "query", Some(value));
    }
}

fn set_draft(value: &str) {
    value.clone_into(&mut DRAFT.lock().unwrap_or_else(|error| error.into_inner()));
}

fn close_providers(app: *mut c_void) {
    PROVIDERS_OPEN.store(false, Relaxed);
    redraw_on_app(app);
}

fn term<'a>(data: &'a Value, action: &str) -> Option<&'a str> {
    if let Some(index) = action.strip_prefix("category:") {
        data["categories"][index.parse::<usize>().ok()?]["name"].as_str()
    } else if let Some(index) = action.strip_prefix("suggestion:") {
        data["suggestions"][index.parse::<usize>().ok()?].as_str()
    } else {
        matches!(action, "home" | "trending" | "clear").then_some("")
    }
}

fn click(bound: &str, app: *mut c_void) {
    let Some((target, entry)) = current() else { return };
    // SAFETY: every control forwards its native release listener's App.
    if unsafe { Target::active(app) } != Some(target) {
        return;
    }
    let Some(action) = target.verify(&entry, bound) else {
        return;
    };
    match action {
        "providers" => {
            PROVIDERS_OPEN.fetch_xor(true, Relaxed);
        }
        "favorites" | "browse" => {
            NATIVE_FAVORITES.store(action == "favorites", Relaxed);
            SELECT_FAVORITES.store(action == "favorites", Relaxed);
            PROVIDERS_OPEN.store(false, Relaxed);
        }
        _ => {
            if let Some(id) = action.strip_prefix("pick:").filter(|id| !id.is_empty()) {
                dispatch(target, &entry, "pick", Some(id));
            } else if action.starts_with("provider:") {
                dispatch(target, &entry, action, None);
            } else if let Some(value) = term(&entry.meta, action) {
                set_draft(value);
                dispatch(target, &entry, action, Some(value));
            }
        }
    }
    redraw_on_app(app);
}

fn control(g: &Gpui, div: Div, prefix: &str, action: &str) -> Div {
    g.attach_left_click_owned(div, &format!("{prefix}{action}"), click)
}

fn button(g: &Gpui, label: Div, prefix: &str, action: &str, background: [f32; 4]) -> Div {
    let row = g.style(g.flex(g.div()), |s| {
        s.px::<1>(s.layout.size + 8, 32.0);
        s.px::<1>(s.layout.padding + 8, 8.0);
        s.px::<1>(s.layout.padding + 24, 8.0);
        s.px::<4>(s.layout.corner_radii, 6.0);
        s.px::<2>(s.layout.gap, 5.0);
        s.put(s.layout.align_items, 4u8);
        s.flex_shrink(0.0);
        s.background(background);
    });
    let row = g.child(g.hover_background(row, [0.0, 0.0, 1.0, 0.14]), label);
    control(g, row, prefix, action)
}

fn source(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|url| url.starts_with("https://") && url.len() <= 4096)
}

fn tile(g: &Gpui, label: Div, src: Option<&str>, height: f32, action: &str, badge: bool) -> Div {
    let tile = g.style(g.div(), |s| {
        s.width(COLUMN_FRACTION);
        s.px::<1>(s.layout.size + 8, height);
        s.px::<4>(s.layout.corner_radii, 5.0);
        s.put(s.layout.overflow, [2u8; 2]);
        s.flex_shrink(0.0);
        s.background(FIELD);
    });
    let mut tile = g.hover_background(tile, [0.0, 0.0, 1.0, 0.14]);
    if let Some(src) = src {
        let mut hasher = DefaultHasher::new();
        ("equicord/gif-providers", action, src).hash(&mut hasher);
        tile = g.child(tile, g.animated_cover_fill_width(src, height, 5.0, hasher.finish()));
    }
    let label = g.style(g.child(g.flex(g.div()), label), |s| {
        s.put(s.layout.position, 1u8);
        s.put(s.layout.align_items, 4u8);
        s.put(s.layout.justify_content, 4u8);
        if badge {
            s.px::<1>(s.layout.inset, height - 23.0);
            s.px::<1>(s.layout.inset + 24, 6.0);
            s.px::<1>(s.layout.size + 8, 17.0);
            s.px::<1>(s.layout.padding + 8, 6.0);
            s.px::<1>(s.layout.padding + 24, 6.0);
            s.px::<4>(s.layout.corner_radii, 9.0);
            s.background(BLURPLE);
        } else {
            s.width(1.0);
            s.px::<1>(s.layout.size + 8, height);
            s.px::<1>(s.layout.inset, 0.0);
            s.px::<1>(s.layout.inset + 24, 0.0);
            s.background(if action == "favorites" {
                [BLURPLE[0], BLURPLE[1], BLURPLE[2], 0.64]
            } else if src.is_some() {
                [0.0, 0.0, 0.0, 0.48]
            } else {
                FIELD
            });
        }
    });
    g.child(tile, label)
}

#[derive(Default)]
struct FolderGesture {
    press: Option<(usize, std::time::Instant)>,
    menu: Option<usize>,
    target: Option<usize>,
    source: String,
    first: usize,
    actions: Vec<Option<String>>,
}

impl FolderGesture {
    fn matches(&self, source: &str, folders: &[Value]) -> bool {
        self.source == source
            && self
                .actions
                .iter()
                .map(Option::as_deref)
                .eq(folders.iter().map(|f| f["action"].as_str()))
    }

    fn bind(&mut self, source: String, folders: &[Value]) {
        if self.matches(&source, folders) {
            return;
        }
        // A retained tile listener carries one opaque usize. Allocate a
        // fresh range for each layout, including its trailing create button.
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        *self = Self {
            source,
            first: NEXT.fetch_add(folders.len() + 1, Relaxed),
            actions: folders
                .iter()
                .map(|f| f["action"].as_str().map(str::to_owned))
                .collect(),
            ..Default::default()
        };
    }

    fn index(&self, token: usize) -> Option<usize> {
        let index = token.checked_sub(self.first)?;
        (self.first != 0 && (index == self.actions.len() || self.actions.get(index)?.is_some())).then_some(index)
    }
}

thread_local! {
    static GESTURE: std::cell::RefCell<FolderGesture> = std::cell::RefCell::default();
}

pub(super) fn close_folder_menu() {
    GESTURE.set(FolderGesture::default());
}

fn folder_event(token: usize, kind: &str, _: f32, y: f32) {
    let action = GESTURE.with_borrow_mut(|state| {
        let index = state.index(token)?;
        let count = state.actions.len();
        if kind == "down" {
            state.press = Some((index, std::time::Instant::now()));
            state.target = None;
            if state.menu != Some(index) {
                state.menu = None;
            }
            return Some("hold".to_owned());
        }
        let (from, start) = state.press?;
        if kind == "drag" {
            if start.elapsed().as_millis() >= 350 && from < count && index < count && state.target != Some(index) {
                state.target = Some(index);
                return Some(String::new());
            }
            return None;
        }
        if kind != "up" {
            return None;
        }
        state.press = None;
        state.target = None;
        if index == count && from == count {
            return Some("create".to_owned());
        }
        let key = state.actions.get(from)?.as_ref()?;
        if state.menu.take() == Some(index) && from == index {
            let verb = if y < 0.5 { "edit" } else { "delete" };
            return Some(format!("{verb}-{key}"));
        }
        if start.elapsed().as_millis() >= 350 {
            if index != from && index < count {
                return Some(format!("move-{key}:{index}"));
            }
            state.menu = Some(from);
            return Some(String::new());
        }
        (from == index).then(|| key.clone())
    });
    if let Some(id) = action {
        if !id.is_empty() {
            // SAFETY: the native tile listener scopes click_app to pointer dispatch.
            let Some(target) = (unsafe { Target::active(gpui::click_app()) }) else {
                return;
            };
            let Some((source, entry)) = super::expression_picker::gif_collections(target) else {
                return;
            };
            let Some(folders) = entry.meta["categories"].as_array() else {
                return;
            };
            if !GESTURE.with_borrow(|state| state.index(token).is_some() && state.matches(&source, folders)) {
                return;
            }
            super::expression_picker::collection_action(target, &entry, &id);
        }
        super::expression_picker::refresh_folders();
    }
}

type FolderState = (usize, Option<usize>, Option<(usize, usize)>);

fn folder_state(source: String, folders: &[Value]) -> FolderState {
    GESTURE.with_borrow_mut(|state| {
        state.bind(source, folders);
        if let Some((from, start)) = state.press
            && start.elapsed().as_millis() >= 350
        {
            if let Some(to) = state.target
                && to != from
            {
                return (state.first, None, Some((from, to)));
            }
            return (state.first, Some(from), None);
        }
        (state.first, state.menu, None)
    })
}

fn folder_tile(g: &Gpui, folder: &Value, index: usize, (first, menu, drag): FolderState) -> Div {
    let (Some(name), Some(action)) = (folder["name"].as_str(), folder["action"].as_str()) else {
        return g.div();
    };
    let label = g.text(name, 16.0, 600.0, TEXT);
    let src =
        source(&folder["src"]).or_else(|| source(&folder["video"]).and_then(super::expression_picker::video_preview));
    let item = if menu == Some(index) {
        let mut menu = g.style(g.stack(4.0), |s| {
            s.width(COLUMN_FRACTION);
            s.px::<1>(s.layout.size + 8, 110.0);
            s.px::<4>(s.layout.padding, 8.0);
            s.px::<4>(s.layout.corner_radii, 6.0);
            s.background(FIELD);
        });
        for (label, ink) in [("Edit", TEXT), ("Delete", [0.99, 0.9, 0.72, 1.0])] {
            let choice = g.style(g.flex(g.div()), |s| {
                s.flex_grow(1.0);
                s.put(s.layout.align_items, 4u8);
                s.px::<1>(s.layout.padding + 24, 8.0);
                s.px::<4>(s.layout.corner_radii, 4.0);
            });
            menu = g.child(
                menu,
                g.child(g.hover_background(choice, FIELD), g.text(label, 15.0, 500.0, ink)),
            );
        }
        menu
    } else {
        tile(g, label, src, 110.0, action, drag.is_some_and(|(_, to)| to == index))
    };
    g.attach_right_click_owned(item, &(first + index).to_string(), |key, _| {
        let changed = GESTURE.with_borrow_mut(|state| {
            state.menu = Some(state.index(key.parse().ok()?)?);
            Some(())
        });
        if changed.is_some() {
            super::expression_picker::refresh_folders();
        }
    })
}

pub(crate) fn native_folder(g: &Gpui, index: usize) -> Div {
    let Some(target) = gpui::drawing_picker_target() else {
        return g.div();
    };
    let Some((source, entry)) = super::expression_picker::gif_collections(target) else {
        return g.div();
    };
    let Some(folders) = entry.meta["categories"].as_array() else {
        return g.div();
    };
    let state @ (first, _, drag) = folder_state(source, folders);
    let mut ordered: Vec<_> = folders.iter().collect();
    if let Some((from, to)) = drag {
        let item = ordered.remove(from);
        ordered.insert(to, item);
    }
    let item = if let Some(folder) = ordered.get(index) {
        folder_tile(g, folder, index, state)
    } else if folders.is_empty() && index == 0 {
        tile(
            g,
            g.text("+ New collection", 15.0, 600.0, TEXT),
            None,
            110.0,
            "create",
            false,
        )
    } else {
        return g.div();
    };
    folder_hitbox(g, item, first + index, 1.0)
}

fn folder_hitbox(g: &Gpui, item: Div, token: usize, width: f32) -> Div {
    let item = g.style(item, |s| s.width(1.0));
    // GPUI gives each fresh Div a single mouse-up listener slot. Keep the
    // context menu on the tile and the drag/long-press listener on its parent.
    let target = g.style(g.child(g.stack(0.0), item), |s| {
        s.width(width);
        s.px::<1>(s.layout.size + 8, 110.0);
    });
    g.attach_tile_pointer(target, token, folder_event)
}

fn collection_grid(g: &Gpui, source: String, folders: &[Value]) -> Div {
    let mut grid = g.style(g.flex(g.div()), |s| {
        s.width(1.0);
        s.flex_shrink(0.0);
        s.px::<1>(s.layout.padding + 8, 12.0);
        s.px::<1>(s.layout.padding + 24, 12.0);
        s.put(s.layout.flex_wrap, 1u8);
        s.put(s.layout.justify_content, 6u8);
        s.px::<1>(s.layout.gap + 8, 11.0);
    });
    let state @ (first, _, drag) = folder_state(source, folders);
    let mut ordered: Vec<_> = folders.iter().collect();
    if let Some((from, to)) = drag {
        let folder = ordered.remove(from);
        ordered.insert(to, folder);
    }
    for (index, folder) in ordered.into_iter().enumerate() {
        let item = folder_tile(g, folder, index, state);
        grid = g.child(grid, folder_hitbox(g, item, first + index, COLUMN_FRACTION));
    }
    let label = g.text("+ New collection", 15.0, 600.0, TEXT);
    let create = tile(g, label, None, 110.0, "create", false);
    g.child(grid, folder_hitbox(g, create, first + folders.len(), COLUMN_FRACTION))
}

fn label<'a>(labels: &'a Value, key: &str, default: &'a str) -> &'a str {
    labels[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
        .unwrap_or(default)
}

fn provider_labels(labels: &Value, chosen: &[(&str, &str)]) -> (String, String) {
    let title = match chosen {
        [(_, name)] => (*name).to_owned(),
        _ => label(labels, "providerCount", "{count} providers").replace("{count}", &chosen.len().to_string()),
    };
    let providers = if chosen.is_empty() {
        "GIFs".to_owned()
    } else {
        chosen.iter().map(|(_, name)| *name).collect::<Vec<_>>().join(", ")
    };
    let placeholder = label(labels, "search", "Search {providers}").replace("{providers}", &providers);
    (title, placeholder)
}

fn home(g: &Gpui, data: &Value, prefix: &str) -> Div {
    let mut grid = g.style(g.flex(g.div()), |s| {
        s.width(1.0);
        s.put(s.layout.flex_wrap, 1u8);
        s.put(s.layout.justify_content, 6u8);
        s.px::<1>(s.layout.gap + 8, GAP);
    });
    let favorites_cover = source(&data["categories"][1]["src"]);
    let labels = &data["labels"];
    for (name, action, src) in [
        (label(labels, "favorites", "Favourites"), "favorites", favorites_cover),
        (
            label(labels, "trending", "Trending GIFs"),
            "trending",
            source(&data["trendingPreview"]),
        ),
    ] {
        let preview = tile(g, g.text(name, 12.0, 600.0, TEXT), src, 88.0, action, false);
        grid = g.child(grid, control(g, preview, prefix, action));
    }
    let mut page = g.child(g.stack(GAP), grid);
    if let Some(mount) = MOUNTED.get()
        && let Some((source, entry)) = super::expression_picker::gif_collections(mount.target)
        && let Some(folders) = entry.meta["categories"].as_array()
    {
        page = g.child(page, collection_grid(g, source, folders));
        if entry.meta["onlyShowCollections"] == true {
            return page;
        }
    }
    let mut grid = g.style(g.flex(g.div()), |s| {
        s.width(1.0);
        s.put(s.layout.flex_wrap, 1u8);
        s.put(s.layout.justify_content, 6u8);
        s.px::<1>(s.layout.gap + 8, GAP);
    });
    if let Some(categories) = data["categories"].as_array() {
        for (index, category) in categories.iter().take(50).enumerate() {
            let Some(name) = category["name"].as_str() else {
                continue;
            };
            let label = g.text(label(category, "label", name), 12.0, 600.0, TEXT);
            let action = &format!("category:{index}");
            let preview = tile(g, label, source(&category["src"]), 86.0, action, false);
            grid = g.child(grid, control(g, preview, prefix, action));
        }
    }
    g.child(page, grid)
}

#[derive(Clone, Copy)]
pub(super) struct TileSlot {
    pub(super) right_column: bool,
    pub(super) top: f32,
    pub(super) height: f32,
}

impl TileSlot {
    pub(super) fn near(self, scroll: f32, viewport_height: f32) -> bool {
        self.top + self.height >= scroll - viewport_height && self.top <= scroll + viewport_height * 2.0
    }
}

pub(super) fn masonry(heights: impl IntoIterator<Item = f32>) -> (Vec<TileSlot>, f32) {
    let mut bottoms = [0.0, 0.0];
    let slots = heights
        .into_iter()
        .map(|height| {
            let column = usize::from(bottoms[1] < bottoms[0]);
            let top = bottoms[column];
            bottoms[column] += height + GAP;
            TileSlot {
                right_column: column == 1,
                top,
                height,
            }
        })
        .collect();
    (slots, (bottoms[0].max(bottoms[1]) - GAP).max(0.0))
}

fn results(g: &Gpui, data: &Value, viewport_height: f32, prefix: &str) -> (Div, f32, f32) {
    let items = data["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    let (slots, content_height) = masonry(items.iter().map(|item| {
        let width = item["width"].as_f64().unwrap_or(1.0).max(1.0);
        let height = item["height"].as_f64().unwrap_or(1.0).max(1.0);
        (TILE_REFERENCE_WIDTH * (height / width) as f32).clamp(72.0, 240.0)
    }));
    let scroll = (-g.menu_scroll_offset(SCROLL)).clamp(0.0, (content_height - viewport_height).max(0.0));
    let windowed = g.tracks_scroll_offsets();
    let mut canvas = g.style(g.div(), |s| {
        s.width(1.0);
        s.px::<1>(s.layout.size + 8, content_height);
        s.flex_shrink(0.0);
    });
    let mut mounted = 0;
    for (item, slot) in items
        .iter()
        .zip(slots)
        .filter(|(_, slot)| !windowed || slot.near(scroll, viewport_height))
    {
        let Some(id) = item["id"].as_str() else { continue };
        let Some((_, label)) = PROVIDERS.iter().find(|(key, _)| item["provider"] == *key) else {
            continue;
        };
        let preview = tile(
            g,
            g.text(label, 10.0, 600.0, TEXT),
            source(&item["preview"]),
            slot.height,
            id,
            true,
        );
        let preview = control(g, preview, prefix, &format!("pick:{id}"));
        canvas = g.child(
            canvas,
            g.style(preview, |s| {
                s.put(s.layout.position, 1u8);
                s.px::<1>(s.layout.inset, slot.top);
                let side = if slot.right_column { 8 } else { 24 };
                s.px::<1>(s.layout.inset + side, 0.0);
            }),
        );
        mounted += 1;
    }
    if TRACE_DRAW.load(Relaxed) {
        let state = (
            SCROLL_REQUEST.load(Relaxed),
            mounted,
            (scroll / viewport_height).floor() as i32,
        );
        let mut last = TRACED_SCROLL.lock().unwrap_or_else(|error| error.into_inner());
        if last.replace(state) != Some(state) {
            crate::log(&format!(
                "gif_picker: {} results, {mounted} mounted, offset {scroll:.0}/{:.0}, native scroll {windowed}",
                items.len(),
                (content_height - viewport_height).max(0.0)
            ));
        }
    }
    (canvas, content_height, scroll)
}

fn result_viewport(g: &Gpui, data: &Value, viewport_height: f32, prefix: &str) -> Div {
    let (canvas, content_height, scroll) = results(g, data, viewport_height, prefix);
    let mut contents = g.child(g.stack(0.0), canvas);
    if let Some(suggestions) = suggestion_row(g, data, prefix) {
        contents = g.child(contents, suggestions);
    }
    let viewport = g.scroll_box(SCROLL, Some(viewport_height), None, None, false, contents);
    if content_height <= viewport_height || !g.watch_scroll_view(SCROLL, VIEW.load(Relaxed)) {
        return viewport;
    }
    let track = viewport_height - 4.0;
    let height = (track * viewport_height / content_height).max(24.0);
    let top = 2.0 + scroll / (content_height - viewport_height) * (track - height);
    let thumb = g.style(g.div(), |s| {
        s.put(s.layout.position, 1u8);
        s.px::<1>(s.layout.inset, top);
        s.px::<1>(s.layout.inset + 8, -6.0);
        s.px::<1>(s.layout.size, 3.0);
        s.px::<1>(s.layout.size + 8, height);
        s.px::<4>(s.layout.corner_radii, 2.0);
        s.background([0.0, 0.0, 1.0, 0.24]);
    });
    g.child(g.child(g.div(), viewport), thumb)
}

fn provider_menu(g: &Gpui, chosen: &[(&str, &str)], prefix: &str) -> Div {
    let mut menu = g.style(g.stack(2.0), |s| {
        s.px::<1>(s.layout.size, 104.0);
        s.px::<4>(s.layout.padding, 4.0);
        s.px::<4>(s.layout.corner_radii, 7.0);
        s.background(MENU);
    });
    for (provider, label) in PROVIDERS {
        let selected = chosen.iter().any(|(key, _)| *key == provider);
        let row = g.style(g.flex(g.div()), |s| {
            s.px::<1>(s.layout.size, 86.0);
            s.put(s.layout.justify_content, 6u8);
            s.put(s.layout.align_items, 4u8);
        });
        let row = g.child(row, g.text(label, 12.0, 500.0, TEXT));
        let mark = g.style(g.flex(g.div()), |s| {
            s.px::<2>(s.layout.size, 15.0);
            s.px::<4>(s.layout.corner_radii, 8.0);
            s.put(s.layout.align_items, 4u8);
            s.put(s.layout.justify_content, 4u8);
            s.background(if selected { BLURPLE } else { FIELD });
        });
        let mark = if selected {
            g.child(mark, g.hover_icon("icons/CheckmarkSmall.svg", 11.0, TEXT, TEXT))
        } else {
            mark
        };
        menu = g.child(
            menu,
            button(g, g.child(row, mark), prefix, &format!("provider:{provider}"), MENU),
        );
    }
    menu
}

fn content(g: &Gpui, entry: &ExtensionEntry, prefix: &str, viewport_height: f32) -> Div {
    let data = &entry.meta;
    let chosen: Vec<_> = PROVIDERS
        .into_iter()
        .filter(|(key, _)| {
            data["providers"]
                .as_array()
                .is_some_and(|values| values.iter().any(|value| value == key))
        })
        .collect();
    let labels = &data["labels"];
    let (title, placeholder) = provider_labels(labels, &chosen);
    let query = DRAFT.lock().unwrap_or_else(|error| error.into_inner()).clone();
    let mode = data["mode"].as_str().unwrap_or("home");
    let request = data["request"].as_u64().unwrap_or(0);
    if SCROLL_REQUEST.swap(request, Relaxed) != request {
        g.reset_menu_scroll(SCROLL);
        g.reset_menu_scroll(HOME_SCROLL);
    }
    let panel = g.style(g.stack(GAP), |s| {
        s.width(1.0);
        s.px::<4>(s.layout.padding, 10.0);
        s.px::<1>(s.layout.min_size + 8, 0.0);
    });
    let mut header = g.style(g.flex(g.div()), |s| {
        s.px::<2>(s.layout.gap, GAP);
        s.put(s.layout.align_items, 4u8);
        s.flex_shrink(0.0);
    });
    if mode != "home" {
        header = g.child(
            header,
            button(
                g,
                g.hover_icon("icons/ArrowSmallLeft.svg", 14.0, MUTED, TEXT),
                prefix,
                "home",
                [0.0; 4],
            ),
        );
    }
    let input = g
        .text_input(
            || g.div(),
            INPUT,
            &query,
            interned_placeholder(&placeholder).unwrap_or("Search GIFs"),
            edit_query,
        )
        .map(|input| {
            // Center the native text line in the clip that hides Mana's standalone border.
            g.style(input, |s| {
                s.put(s.layout.position, 1u8);
                s.px::<1>(s.layout.inset, -8.0);
                s.px::<1>(s.layout.inset + 8, -4.0);
                s.px::<1>(s.layout.inset + 24, -4.0);
            })
        })
        .unwrap_or_else(|| {
            g.text(
                label(labels, "searchUnavailable", "GIF search unavailable"),
                12.0,
                400.0,
                MUTED,
            )
        });
    let editor = g.style(g.child(g.flex(g.div()), input), |s| {
        s.flex_grow(1.0);
        s.px::<1>(s.layout.min_size, 0.0);
        s.px::<1>(s.layout.size + 8, 24.0);
        s.put(s.layout.align_items, 4u8);
        s.put(s.layout.overflow, [2u8; 2]);
    });
    let field = g.style(g.flex(g.div()), |s| {
        s.flex_grow(1.0);
        s.px::<1>(s.layout.min_size, 0.0);
        s.px::<1>(s.layout.size + 8, 32.0);
        s.px::<1>(s.layout.padding + 8, 8.0);
        s.px::<1>(s.layout.padding + 24, 8.0);
        s.px::<4>(s.layout.corner_radii, 6.0);
        s.put(s.layout.align_items, 4u8);
        s.px::<2>(s.layout.gap, 4.0);
        s.background(SEARCH_FIELD);
        s.border_with_color(BORDER);
    });
    let search = g.style(g.hover_icon("icons/MagnifyingGlass.svg", 14.0, MUTED, MUTED), |s| {
        s.flex_shrink(0.0);
    });
    let mut field = g.child(g.child(field, search), editor);
    if !query.is_empty() {
        let clear = g.style(g.flex(g.div()), |s| {
            s.px::<2>(s.layout.size, 18.0);
            s.put(s.layout.align_items, 4u8);
            s.put(s.layout.justify_content, 4u8);
            s.flex_shrink(0.0);
        });
        let clear = g.child(clear, g.hover_icon("icons/XSmall.svg", 12.0, MUTED, TEXT));
        field = g.child(field, control(g, clear, prefix, "clear"));
    }
    header = g.child(header, field);
    let open = PROVIDERS_OPEN.load(Relaxed);
    let arrow = if open {
        "icons/ChevronSmallUp.svg"
    } else {
        "icons/ChevronSmallDown.svg"
    };
    let select = g.style(g.flex(g.div()), |s| {
        s.px::<1>(s.layout.size, 84.0);
        s.put(s.layout.justify_content, 6u8);
        s.put(s.layout.align_items, 4u8);
    });
    let select = g.child(select, g.text(&title, 12.0, 600.0, TEXT));
    let select = g.child(select, g.hover_icon(arrow, 14.0, MUTED, TEXT));
    let select = button(g, select, prefix, "providers", FIELD);
    header = g.child(
        header,
        g.style(select, |s| {
            s.px::<4>(s.layout.border_widths, 1.0);
            s.put(s.layout.border_color, 1u32);
            s.put(s.layout.border_color + 4, BORDER);
        }),
    );
    let mut panel = g.child(panel, header);
    let body = match mode {
        "home" => g.scroll_box(
            HOME_SCROLL,
            Some(viewport_height),
            None,
            None,
            false,
            g.child(g.stack(0.0), g.style(home(g, data, prefix), |s| s.flex_shrink(0.0))),
        ),
        "results" => result_viewport(g, data, viewport_height, prefix),
        _ => {
            let status = match mode {
                "loading" => label(labels, "loading", "Searching GIFs…"),
                "rate-limited" => label(labels, "rateLimited", "Too many requests. Try again shortly."),
                "error" => label(labels, "error", "Could not load GIFs"),
                _ => label(labels, "empty", "No GIFs found"),
            };
            g.child(g.stack(GAP), g.text(status, 12.0, 400.0, MUTED))
        }
    };
    panel = g.child(panel, body);
    if open {
        let menu = g.style(provider_menu(g, &chosen, prefix), |s| {
            s.put(s.layout.position, 1u8);
            s.px::<1>(s.layout.inset, 53.0);
            s.px::<1>(s.layout.inset + 8, 10.0);
        });
        panel = g.deferred_overlay(panel, menu, Some(close_providers));
    }
    panel
}

fn suggestion_row(g: &Gpui, data: &Value, prefix: &str) -> Option<Div> {
    let items = data["suggestions"].as_array().filter(|items| !items.is_empty())?;
    let mut row = g.style(g.flex(g.div()), |s| {
        s.px::<2>(s.layout.gap, 4.0);
        s.put(s.layout.flex_wrap, 1u8);
        s.flex_shrink(0.0);
    });
    for (index, term) in items.iter().take(5).enumerate() {
        let Some(label) = term.as_str().map(|term| g.text(term, 11.0, 400.0, TEXT)) else {
            continue;
        };
        row = g.child(row, button(g, label, prefix, &format!("suggestion:{index}"), FIELD));
    }
    Some(row)
}

type Render = unsafe extern "C-unwind" fn(*mut [u64; 4], *mut c_void, *mut c_void, *const *mut c_void) -> *mut [u64; 4];

static ORIGINAL: std::sync::OnceLock<Render> = std::sync::OnceLock::new();

unsafe extern "C-unwind" fn render(
    out: *mut [u64; 4],
    view: *mut c_void,
    window: *mut c_void,
    context: *const *mut c_void,
) -> *mut [u64; 4] {
    let original = ORIGINAL.get().expect("GIF picker renderer installed before use");
    // A secondary window must not unmount the main window's picker.
    if window as usize != Gpui::main_window() {
        // SAFETY: forward all arguments to the native renderer.
        return unsafe { original(out, view, window, context) };
    }
    if !extensions::has_visible_slot(SLOT) || !gpui::controls_ready() {
        reset(None, Gpui::rendered_view_id(window));
        // SAFETY: forward all arguments to the native renderer.
        return unsafe { original(out, view, window, context) };
    }
    // SAFETY: the validated renderer reads its GPUI app from the first context word.
    let app = unsafe { context.read() };
    let view_id = Gpui::rendered_view_id(window);
    if app.is_null() || view_id == 0 {
        reset(None, view_id);
        static NO_RENDER_CONTEXT: std::sync::Once = std::sync::Once::new();
        NO_RENDER_CONTEXT.call_once(|| crate::log("gif_picker: no live GPUI render context"));
        // SAFETY: the original handles contexts that cannot host the custom controls.
        return unsafe { original(out, view, window, context) };
    }
    // SAFETY: the GIF child renderer borrows the App. Only an
    // unambiguous live composer can host the provider controls.
    let source = unsafe { Target::active(app) }.and_then(|target| {
        let (_, channel) = target.destination()?;
        let (revision, entry) = provider(channel)?;
        let instance = entry.meta[extensions::PICKER_INSTANCE].as_u64()?;
        Some((Mounted { target, instance }, revision, entry))
    });
    let Some((mount, revision, entry)) = source else {
        reset(None, view_id);
        // SAFETY: preserve stock controls when the pane has no provider.
        return unsafe { original(out, view, window, context) };
    };
    static FIRST_RENDER: std::sync::Once = std::sync::Once::new();
    FIRST_RENDER.call_once(|| crate::log("gif_picker: rendering provider picker"));
    if reset(Some(mount), view_id) {
        dispatch(mount.target, &entry, "open", None);
    }
    let prefix = mount.target.prefix_at(&entry, revision);
    let g = Gpui;
    let favorites = NATIVE_FAVORITES.load(Relaxed);
    let body = gpui::render_with_app(app, || {
        gpui::with_window(app, window, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if favorites {
                    let browse = label(&entry.meta["labels"], "browse", "Browse GIFs");
                    let back = button(
                        &g,
                        g.text(&format!("← {browse}"), 12.0, 500.0, TEXT),
                        &prefix,
                        "browse",
                        FIELD,
                    );
                    return g.child(g.stack(GAP), back);
                }
                // SAFETY: the native picker borrows Window for this render.
                let height = unsafe { Gpui::layout_viewport(window) }
                    .map_or(HEIGHT, |[_, height]| (height - 120.0).clamp(64.0, HEIGHT));
                content(&g, &entry, &prefix, height)
            }))
        })
    });
    let Ok(mut body) = body else {
        reset(None, view_id);
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| crate::log("gif_picker: custom render failed, using Phoenix's picker"));
        // SAFETY: fall back before writing to the native return slot.
        return unsafe { original(out, view, window, context) };
    };
    if favorites {
        let mode_offset = MODE_OFFSET.load(Relaxed);
        if SELECT_FAVORITES.swap(false, Relaxed) && mode_offset != 0 {
            // SAFETY: view is the live GifPicker. The native favourites locator
            // verified the mode field used by the BetterGifPicker hook.
            unsafe { crate::patches::better_gif_picker::set_favorites_mode(view.cast(), mode_offset) };
        }
        let mut stock = [0; 4];
        // SAFETY: Phoenix writes the same AnyElement as at the original call site.
        unsafe { original(&mut stock, view, window, context) };
        body = g.push_any(body, stock);
    }
    g.into_any(body, out.cast());
    out
}

fn locate(image: &crate::utils::image::Image) -> Result<(usize, usize), String> {
    use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};

    let renderers: std::collections::BTreeSet<_> = image
        .find(b"gif-picker-page")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    let mut candidates = Vec::new();
    for &renderer in &renderers {
        let Some((_, end)) = image.function_bounds(renderer) else {
            continue;
        };
        if !image
            .calls_in(renderer, end)
            .iter()
            .any(|&(_, target)| renderers.contains(&target) && target != renderer)
        {
            continue;
        }
        for site in image.call_refs(renderer) {
            let Some((start, end)) = image.function_bounds(site) else {
                continue;
            };
            let Some(bytes) = image.read(start, end - start) else {
                continue;
            };
            let body: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
                .into_iter()
                .collect();
            let Some(index) = body.iter().position(|ins| ins.ip() as usize == site) else {
                continue;
            };
            let Some(setup) = index.checked_sub(4).and_then(|start| body.get(start..index)) else {
                continue;
            };
            // The GPUI view adapter passes an AnyElement return slot, live view,
            // window and a context record whose first word points to the app.
            if setup[0].mnemonic() == Mnemonic::Lea
                && setup[0].op0_register() == Register::RCX
                && setup[0].memory_base() == Register::RBP
                && setup[1].mnemonic() == Mnemonic::Lea
                && setup[1].op0_register() == Register::R9
                && setup[1].memory_base() == Register::RBP
                && setup[2].code() == Code::Mov_rm64_r64
                && setup[2].op0_register() == Register::RDX
                && setup[3].code() == Code::Mov_rm64_r64
                && setup[3].op0_register() == Register::R8
            {
                candidates.push((site, renderer));
            }
        }
    }
    let [(site, renderer)] = candidates.as_slice() else {
        return Err(format!(
            "GIF picker view adapter not unique ({} matches)",
            candidates.len()
        ));
    };
    crate::utils::arguments::forwards(image, *renderer, 4).map_err(|error| error.describe("GIF picker renderer"))?;
    Ok((*site, *renderer))
}

pub(crate) fn prepare(image: &crate::utils::image::Image) {
    TRACE_DRAW.store(std::env::var_os("EQUICORD_TRACE_GIF_PICKER").is_some(), Relaxed);
    if ORIGINAL.get().is_none() {
        return;
    }
    match gpui::prepare_for_gif_picker(image) {
        Ok(()) => crate::log("gif_picker: controls and search input ready"),
        Err(error) => crate::log(&format!("gif_picker: could not prepare search controls: {error}")),
    }
}

pub(crate) fn install(image: &crate::utils::image::Image) -> String {
    let result = locate(image).and_then(|(site, renderer)| {
        if let Ok(targets) = crate::patches::better_gif_picker::locate_better_gif_picker(image) {
            MODE_OFFSET.store(targets.mode_off, Relaxed);
        }
        crate::utils::hook::replace_direct_call(image, site, renderer, render as *const () as usize, || {
            // SAFETY: locate verified the four-argument view adapter and return buffer.
            ORIGINAL
                .set(unsafe { std::mem::transmute::<usize, Render>(renderer) })
                .map_err(|_| "GIF picker renderer already installed")
        })?;
        Ok(site)
    });
    match result {
        Ok(site) => format!("gif_picker: view adapter hooked at {:#x}", site - image.base),
        Err(error) => format!("gif_picker: {error}"),
    }
}

#[cfg(test)]
#[test]
fn gif_picker_localized_labels_keep_the_provider_and_category_values() {
    let labels = json!({"search":"Rechercher avec {providers}", "providerCount":"{count} sources", "error":" "});
    let (title, search) = provider_labels(&labels, &PROVIDERS[..2]);
    assert_eq!(title, "2 sources");
    assert_eq!(search, "Rechercher avec Tenor, Giphy");
    assert_eq!(provider_labels(&labels, &PROVIDERS[2..]).0, "Klipy");
    assert_eq!(label(&labels, "error", "Could not load GIFs"), "Could not load GIFs");
    assert_eq!(provider_labels(&Value::Null, &[]).1, "Search GIFs");
    let data = json!({"categories":[{"name":"cats","label":"Chats"}]});
    assert_eq!(label(&data["categories"][0], "label", "cats"), "Chats");
    assert_eq!(term(&data, "category:0"), Some("cats"));
}

#[test]
fn gif_picker_collection_gestures_retire_on_replacement_without_renumbering_invalid_rows() {
    let folders = [
        json!({"action":"folder:1:0"}),
        json!({}),
        json!({"action":"folder:1:2"}),
    ];
    let mut state = FolderGesture::default();
    state.bind("pane-a:v1".into(), &folders);
    let first = state.first;
    assert_eq!(state.index(first), Some(0));
    assert_eq!(state.index(first + 1), None);
    assert_eq!(state.index(first + 2), Some(2));
    assert_eq!(state.index(first + 3), Some(3));
    assert_eq!(state.index(first + 4), None);
    state.press = Some((2, std::time::Instant::now()));
    state.menu = Some(2);
    // A metadata-only long-press redraw keeps the same listener identities.
    state.bind("pane-a:v1".into(), &folders);
    assert_eq!(state.index(first + 2), Some(2));
    assert!(state.press.is_some());
    state.bind("pane-a:v2".into(), &folders);
    assert!(state.press.is_none() && state.menu.is_none());
    assert_eq!(state.index(first + 2), None);
    let next = state.first;
    state.bind("pane-b:v2".into(), &folders);
    assert_eq!(state.index(next), None);
    let prior = state.first;
    state.bind("pane-b:v2".into(), &folders[..1]);
    assert_eq!(state.index(prior + 2), None);
    assert_eq!(state.index(state.first + 1), Some(1));
}

#[test]
fn gif_picker_selects_the_matching_pane_and_rejects_stale_indices() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let owner = "GifPaneTest";
    let side = 123456789012345679;
    let main = side - 1;
    let add = |target: &str, name: &str| {
        let meta = json!({"categories":[{"name":name}], "suggestions":[name]});
        extensions::register(owner, SLOT, target, "provider", meta).unwrap();
    };
    add("", "global");
    add(&side.to_string(), "side");
    let (revision, entry) = provider(side).unwrap();
    assert_eq!(term(&entry.meta, "category:0"), Some("side"));
    assert_eq!(term(&entry.meta, "category:1"), None);
    assert_eq!(term(&entry.meta, "suggestion:0"), Some("side"));
    assert_eq!(term(&entry.meta, "suggestion:1"), None);
    assert_eq!(term(&provider(main).unwrap().1.meta, "category:0"), Some("global"));
    add(&side.to_string(), "new");
    let (next, replacement) = provider(side).unwrap();
    assert_ne!(next, revision);
    assert_ne!(
        entry.meta[extensions::PICKER_INSTANCE],
        replacement.meta[extensions::PICKER_INSTANCE]
    );
    assert!(extensions::unregister(owner, SLOT, &side.to_string(), "provider"));
    assert_eq!(term(&provider(side).unwrap().1.meta, "category:0"), Some("global"));
    extensions::clear_owner(owner);
}

#[test]
fn locates_the_native_gif_picker_view_adapter() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (site, renderer) = locate(&image).expect("GIF picker view adapter");
    assert!(image.call_refs(renderer).contains(&site));
}

#[cfg(test)]
#[test]
fn masonry_keeps_later_tiles_reachable_without_mounting_the_whole_grid() {
    let (tiles, extent) = masonry([100.0; 90]);
    assert_eq!(tiles.len(), 90);
    assert!(!tiles[0].right_column);
    assert!(tiles[1].right_column);
    assert_eq!(tiles[2].top, 108.0);
    assert_eq!(extent, 4852.0);
    assert_eq!(tiles.iter().filter(|tile| tile.near(0.0, HEIGHT)).count(), 14);
    let end = extent - HEIGHT;
    assert!(!tiles[0].near(end, HEIGHT));
    assert!(tiles[89].near(end, HEIGHT));
}
