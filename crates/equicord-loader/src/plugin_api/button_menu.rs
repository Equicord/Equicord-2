use core::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::{Value, json};

use crate::components::gpui::{self, Div, Gpui, MenuMark, Places};
use crate::plugin_api::extensions::{self, ExtensionEntry};
use crate::plugin_api::notifications::card;

const WIDTH: f32 = 220.0;
const GAP: f32 = 8.0;
const ROW_HEIGHT: f32 = 32.0;
const PADDING: f32 = 6.0;
const MOST_ROWS: usize = 64;
const ROW_PREFIX: &str = "button_menu\x1f";

/// IDs are stable focus positions. Pointer and keyboard handlers also carry
/// the active menu's scope so a retained row cannot click another owner.
static ROWS: Places<MOST_ROWS> = Places::new();
static ROWS_FULL_LOGGED: AtomicBool = AtomicBool::new(false);
static DRAWN: Mutex<Option<(usize, Drawn)>> = Mutex::new(None);

/// The menu last drawn: whose it is, and the item id of each row by position (`None` for a row with no click).
#[derive(PartialEq, Eq)]
struct Drawn {
    slot: String,
    target: String,
    owner: String,
    id: String,
    session: Option<String>,
    account: u64,
    rows: Vec<Option<String>>,
}

impl Drawn {
    fn entry(&self) -> Option<ExtensionEntry> {
        if self.account != crate::api::state::account_generation() {
            return None;
        }
        let [mut entries] = extensions::visible_matching([self.slot.as_str()], |entry| {
            entry.target == self.target
                && entry.owner == self.owner
                && entry.id == self.id
                && entry.meta["menu"].is_array()
                && entry.meta["menuSession"].as_str() == self.session.as_deref()
        });
        entries.pop()
    }
}

fn drawn() -> std::sync::MutexGuard<'static, Option<(usize, Drawn)>> {
    DRAWN.lock().unwrap_or_else(|err| err.into_inner())
}

fn record_drawn(entry: &ExtensionEntry, items: &[Value]) -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let next = Drawn {
        slot: entry.slot.clone(),
        target: entry.target.clone(),
        owner: entry.owner.clone(),
        id: entry.id.clone(),
        session: entry.meta["menuSession"].as_str().map(str::to_owned),
        account: crate::api::state::account_generation(),
        rows: items
            .iter()
            .take(MOST_ROWS)
            .map(|item| {
                item["id"]
                    .as_str()
                    .filter(|_| item["disabled"] != true)
                    .map(str::to_owned)
            })
            .collect(),
    };
    let mut active = drawn();
    if let Some((scope, previous)) = &*active
        && previous == &next
    {
        return *scope;
    }
    let scope = NEXT.fetch_add(1, Ordering::Relaxed);
    *active = Some((scope, next));
    scope
}

fn row_id(index: usize) -> Option<&'static str> {
    ROWS.get(index, || format!("{ROW_PREFIX}{index}"))
}

#[derive(Clone, Copy)]
pub enum Placement {
    Above(f32),
    Below(f32),
    Right(f32),
    Window { at: [f32; 2], size: [f32; 2] },
}

pub fn attach(g: &Gpui, cell: Div, entry: &ExtensionEntry, placement: Placement) -> Div {
    let Some(items) = entry.meta["menu"].as_array().filter(|items| !items.is_empty()) else {
        return cell;
    };
    g.begin_menu_navigation();
    let mut panel = g.menu_panel(WIDTH);
    let scope = record_drawn(entry, items);
    if items.len() > MOST_ROWS && !ROWS_FULL_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log(&format!(
            "button_menu: the {} menu {} has more rows than its {MOST_ROWS} places, the rest are left out",
            entry.owner, entry.id
        ));
    }
    let mut height = 2.0 * PADDING;
    for (index, item) in items.iter().take(MOST_ROWS).enumerate() {
        let Some(item_id) = item["id"].as_str() else {
            continue;
        };
        let label = item["label"].as_str().unwrap_or(item_id);
        let mark = item["checked"].as_bool().map_or(MenuMark::None, MenuMark::Checkbox);
        let row = if item["disabled"].as_bool() == Some(true) {
            g.disabled_menu_row(label, mark)
        } else if let Some(id) = row_id(index) {
            g.scoped_menu_row(id, label, mark, scope, index, on_item)
        } else {
            break;
        };
        panel = g.child(panel, row);
        height += ROW_HEIGHT;
    }
    let layer = g.style(panel, |style| {
        style.put(style.layout.position, 1u8);
        match placement {
            Placement::Above(height) => {
                style.px::<1>(style.layout.inset + 16, height + GAP);
                style.px::<1>(style.layout.inset + 24, 0.0);
            }
            Placement::Below(height) => {
                style.px::<1>(style.layout.inset, height + GAP);
                style.px::<1>(style.layout.inset + 8, 0.0);
            }
            Placement::Right(width) => {
                style.px::<1>(style.layout.inset, 0.0);
                style.px::<1>(style.layout.inset + 24, width + GAP);
            }
            Placement::Window { at, size } => {
                let [left, top] = window_position(at, size, height);
                style.px::<1>(style.layout.inset, top);
                style.px::<1>(style.layout.inset + 8, size[0] - card::CAPTIONS - left - WIDTH);
            }
        }
    });
    g.scoped_menu_overlay(cell, layer, scope, dismiss)
}

fn window_position([left, top]: [f32; 2], [width, height]: [f32; 2], menu: f32) -> [f32; 2] {
    let top = if top + menu + GAP > height { top - menu } else { top };
    [left.min(width - WIDTH - GAP).max(GAP), top.max(GAP)]
}

pub fn window_menu(parent: Div) -> Div {
    let Some(entry) = extensions::visible_for_slot("window_menu")
        .into_iter()
        .rfind(|entry| entry.meta["menu"].is_array())
    else {
        return parent;
    };
    let (Some(x), Some(y), Some(size)) = (entry.meta["x"].as_f64(), entry.meta["y"].as_f64(), card::window_size())
    else {
        return parent;
    };
    let at = [x, y].map(|along| along as f32 / gpui::zoom());
    attach(&Gpui, parent, &entry, Placement::Window { at, size })
}

fn on_item(scope: usize, index: usize) {
    let Some((entry, account, drawn_item)) = drawn()
        .as_ref()
        .filter(|(active, _)| scope == *active)
        .and_then(|(_, menu)| Some((menu.entry()?, menu.account, menu.rows.get(index)?.clone()?)))
    else {
        return;
    };
    let Some(mut items) = entry.meta["menu"].as_array().cloned() else {
        return;
    };
    let Some(item) = items
        .get_mut(index)
        .filter(|item| item["disabled"].as_bool() != Some(true))
    else {
        return;
    };
    let Some(item_id) = item["id"].as_str().map(str::to_owned) else {
        return;
    };
    if item_id != drawn_item {
        let (owner, id) = (&entry.owner, &entry.id);
        return crate::log(&format!(
            "button_menu: row {index} of the {owner} menu {id} changed from {drawn_item} to {item_id} since it was drawn, the click is left alone"
        ));
    }
    let open = match item["checked"].as_bool() {
        Some(checked) => {
            item["checked"] = json!(!checked);
            true
        }
        None => item["dontCloseOnAction"].as_bool() == Some(true),
    };
    let menu = if open { Value::Array(items) } else { Value::Null };
    apply(&entry, account, Some(item_id), menu);
}

fn apply(entry: &ExtensionEntry, account: u64, item: Option<String>, menu: Value) {
    let open = menu.is_array();
    if account != crate::api::state::account_generation() || !extensions::update_menu(entry, menu) {
        return;
    }
    crate::bridge::dispatch_account_event(
        "equicord:extension-menu",
        json!({
            "slot": entry.slot, "target": entry.target, "owner": entry.owner, "id": entry.id,
            "menuSession": entry.meta["menuSession"], "item": item, "open": open,
        }),
        account,
    );
}

fn dismiss_drawn(scope: usize) {
    let menu = drawn().take_if(|(active, _)| *active == scope);
    if let Some((_, menu)) = menu
        && let Some(entry) = menu.entry()
    {
        apply(&entry, menu.account, None, Value::Null);
    }
}

fn dismiss(scope: usize, app: *mut c_void) {
    dismiss_drawn(scope);
    Gpui::notify_current_view(app);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use std::sync::Mutex;

    use super::{MOST_ROWS, on_item, record_drawn, row_id, window_position};
    use crate::plugin_api::extensions;

    static DRAWN_TESTS: Mutex<()> = Mutex::new(());

    fn spotify_menu() -> serde_json::Value {
        json!([
            { "id": "vc-toggle-spotify-1", "label": "nobody", "checked": false },
            { "id": "vc-toggle-spotify-390884143749136386", "label": "prism", "checked": false },
        ])
    }

    fn draw(owner: &str) -> usize {
        let entry = extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == owner)
            .unwrap();
        record_drawn(&entry, entry.meta["menu"].as_array().unwrap())
    }

    fn menu_of(owner: &str) -> serde_json::Value {
        extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == owner)
            .unwrap()
            .meta["menu"]
            .clone()
    }

    #[test]
    fn every_row_below_the_cap_has_a_place_named_by_its_position() {
        assert!((0..MOST_ROWS).all(|row| row_id(row).is_some()));
        assert_eq!(row_id(MOST_ROWS), None);
        assert_eq!(row_id(2), Some("button_menu\x1f2"));
    }

    #[test]
    fn a_window_menu_opens_upward_and_stays_inside_near_an_edge() {
        let size = [1000.0, 800.0];
        assert_eq!(window_position([100.0, 100.0], size, 76.0), [100.0, 100.0]);
        assert_eq!(window_position([100.0, 780.0], size, 76.0), [100.0, 704.0]);
        assert_eq!(window_position([990.0, 100.0], size, 76.0), [772.0, 100.0]);
    }

    #[test]
    fn a_click_goes_to_the_drawn_menu_while_another_entry_has_a_menu() {
        let _serial = DRAWN_TESTS.lock().unwrap_or_else(|err| err.into_inner());
        let (drawn, other) = ("nobody-drawn-menu", "nobody-other-menu");
        extensions::register(drawn, "user_area", "", "button", json!({ "menu": spotify_menu() })).unwrap();
        extensions::register(other, "chat_button", "", "button", json!({ "menu": spotify_menu() })).unwrap();
        let old = draw(other);
        let scope = draw(drawn);
        assert_eq!(scope, draw(drawn));
        assert_ne!(old, scope);
        on_item(old, 1);
        super::dismiss_drawn(old);
        assert_eq!(menu_of(drawn), spotify_menu());
        on_item(scope, 1);
        let (drawn_menu, other_menu) = (menu_of(drawn), menu_of(other));
        extensions::clear_owner(drawn);
        extensions::clear_owner(other);
        assert_eq!(drawn_menu[0]["checked"], json!(false));
        assert_eq!(drawn_menu[1]["checked"], json!(true));
        assert_eq!(other_menu, spotify_menu());
    }

    #[test]
    fn button_menu_dismissal_only_closes_the_visible_drawn_session() {
        let _home = crate::api::settings_model::tests::Home::new("button-menu-lifetime");
        let _serial = DRAWN_TESTS.lock().unwrap_or_else(|err| err.into_inner());
        let (owner, other) = ("FirstRailOwner", "SecondRailOwner");
        let slot = "server_list";
        let show = |owner, session| {
            extensions::register(
                owner,
                slot,
                "",
                "button",
                json!({ "menu": spotify_menu(), "menuSession": session }),
            )
            .unwrap();
        };
        show(owner, "old");
        show(other, "other");
        let scope = draw(owner);
        let stale = super::drawn().as_ref().unwrap().1.entry().unwrap();
        show(owner, "new");
        assert!(!extensions::update_menu(&stale, serde_json::Value::Null));
        on_item(scope, 1);
        super::dismiss_drawn(scope);
        assert_eq!(menu_of(owner), spotify_menu());
        let scope = draw(owner);
        extensions::set_hidden(slot, owner, "button", true);
        on_item(scope, 1);
        super::dismiss_drawn(scope);
        assert_eq!(menu_of(owner), spotify_menu());
        extensions::set_hidden(slot, owner, "button", false);
        super::dismiss_drawn(draw(owner));
        assert!(menu_of(owner).is_null());
        assert_eq!(menu_of(other), spotify_menu());
        let scope = draw(other);
        extensions::clear_owner(other);
        super::dismiss_drawn(scope);
        extensions::clear_owner(owner);
    }

    #[test]
    fn a_click_after_the_items_reorder_is_refused() {
        let _serial = DRAWN_TESTS.lock().unwrap_or_else(|err| err.into_inner());
        let owner = "nobody-reordered-menu";
        extensions::register(owner, "user_area", "", "button", json!({ "menu": spotify_menu() })).unwrap();
        let scope = draw(owner);
        let reordered = json!([spotify_menu()[1], spotify_menu()[0]]);
        extensions::update(owner, "user_area", "", "button", json!({ "menu": reordered }));
        on_item(scope, 1);
        let menu = menu_of(owner);
        extensions::clear_owner(owner);
        assert_eq!(menu, reordered);
    }
}
