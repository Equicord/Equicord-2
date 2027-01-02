use std::collections::HashSet;

use serde_json::Value;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use serde_json::json;

use super::channels;

pub(super) const MAX_SECTIONS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum List {
    Dm,
    Channel,
}

#[derive(PartialEq, Eq)]
pub(super) enum Members {
    Custom(Vec<u64>),
    Native(HashSet<u64>),
    Remaining,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KeyboardNavigation {
    Visible,
    ExpandedOnly,
    Always,
}

#[derive(PartialEq, Eq)]
pub(super) struct Section {
    pub(super) id: String,
    place: usize,
    pub(super) created: u64,
    label: String,
    color: Option<String>,
    pub(super) members: Members,
    pub(super) collapsed: bool,
    collapsible: bool,
    contextual: bool,
    pub(super) keep_selected: bool,
    pub(super) keyboard_navigation: KeyboardNavigation,
    pub(super) show_when_empty: bool,
}

// A section keeps its GPUI focus ID through reordering, hiding and changes
// to another provider. Reserve surviving IDs before assigning any new ones.
// Removed sections leave no records and their callbacks expire by revision.
pub(super) fn assign_places<'a>(
    owner: &str,
    sections: &mut [Section],
    revision: u64,
    owners: impl Iterator<Item = (&'a str, &'a [Section])>,
) {
    if sections.is_empty() {
        return;
    }
    let mut used = [false; MAX_SECTIONS];
    for (previous, registered) in owners {
        for section in registered {
            if previous == owner {
                let Some(kept) = sections.iter_mut().find(|next| next.id == section.id) else {
                    continue;
                };
                kept.place = section.place;
                kept.created = section.created;
            }
            used[section.place] = true;
        }
    }
    let mut free = (0..MAX_SECTIONS).filter(|&place| !used[place]);
    for section in sections.iter_mut().filter(|section| section.place == MAX_SECTIONS) {
        // Both list setters validate the combined limit before registration.
        section.place = free.next().expect("validated section count");
        section.created = revision;
    }
}

impl Section {
    pub(super) fn remaining(&self) -> bool {
        self.members == Members::Remaining
    }

    // A successful registration replaces these callbacks in the bridge,
    // even when the serialized label, rows and state are unchanged.
    pub(super) fn interactive(&self) -> bool {
        self.collapsible || self.contextual
    }
}

pub(super) fn parse(list: List, value: &Value, seen: &mut HashSet<u64>) -> Result<Vec<Section>, String> {
    let entries = value.as_array().ok_or("expected an array of list sections")?;
    if entries.len() > MAX_SECTIONS {
        return Err(format!("a list supports at most {MAX_SECTIONS} sections"));
    }
    let mut sections = Vec::new();
    let mut ids = HashSet::new();
    for entry in entries {
        let fields = entry.as_object().ok_or("invalid list section")?;
        if fields.keys().any(|k| {
            !(matches!(
                k.as_str(),
                "id" | "label" | "color" | "channels" | "collapsed" | "collapsible" | "contextual"
            ) || (list == List::Dm
                && matches!(
                    k.as_str(),
                    "order" | "keepSelected" | "keyboardNavigation" | "showWhenEmpty"
                )))
        }) {
            return Err("unknown list section field".into());
        }
        let text = |key: &str| {
            entry[key]
                .as_str()
                .filter(|text| {
                    !text.trim().is_empty() && text.chars().count() <= 128 && !text.contains(char::is_control)
                })
                .ok_or_else(|| format!("invalid list section {key}"))
        };
        let flag = |key: &str| match fields.get(key) {
            None => Ok(false),
            Some(v) => v.as_bool().ok_or_else(|| format!("invalid list section {key}")),
        };
        let id = text("id")?;
        if !ids.insert(id) {
            return Err("duplicate list section id".into());
        }
        let color = if let Some(value) = fields.get("color") {
            if !crate::plugin_api::extensions::valid_text_color(value) {
                return Err("invalid list section color".into());
            }
            Some(text("color")?.to_owned())
        } else {
            None
        };
        let collapsible = flag("collapsible")?;
        #[cfg(all(windows, target_arch = "x86_64", not(test)))]
        if collapsible && color.is_some() && !super::Gpui::button_foreground_ready() {
            return Err("native list section button colors are unavailable".into());
        }
        let members = match fields.get("order") {
            order if list == List::Dm && entry["channels"] == "remaining" && order.is_none_or(|v| v == "native") => {
                Members::Remaining
            }
            Some(order) if order == "native" => {
                Members::Native(channels(&entry["channels"], seen)?.into_iter().collect())
            }
            order if order.is_none_or(|v| v == "custom") => Members::Custom(channels(&entry["channels"], seen)?),
            _ => return Err("invalid list section order".into()),
        };
        let keyboard_navigation = match fields.get("keyboardNavigation") {
            policy if policy.is_none_or(|value| value == "visible") => KeyboardNavigation::Visible,
            Some(value) if value == "expandedOnly" => KeyboardNavigation::ExpandedOnly,
            Some(value) if value == "always" => KeyboardNavigation::Always,
            _ => return Err("invalid DM section keyboard navigation".into()),
        };
        // An editable empty category is distinct from one whose channels
        // are inaccessible, hidden, or claimed by a different owner.
        let show_when_empty = flag("showWhenEmpty")?
            && match &members {
                Members::Custom(ids) => ids.is_empty(),
                Members::Native(ids) => ids.is_empty(),
                Members::Remaining => return Err("remaining DMs cannot form an empty category".into()),
            };
        sections.push(Section {
            id: id.into(),
            place: MAX_SECTIONS,
            created: 0,
            label: text("label")?.into(),
            color,
            members,
            collapsed: flag("collapsed")?,
            collapsible,
            contextual: flag("contextual")?,
            keep_selected: flag("keepSelected")?,
            keyboard_navigation,
            show_when_empty,
        });
    }
    Ok(sections)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) struct Heading {
    pub slot: usize,
    pub place: usize,
    pub label: String,
    color: Option<String>,
    pub collapsed: bool,
    pub toggle: Option<String>,
    pub menu: Option<String>,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
impl Heading {
    #[cfg(all(test, windows, target_arch = "x86_64"))]
    pub(super) fn queued(&self, point: Option<[f32; 2]>) -> String {
        let token = if point.is_some() { &self.menu } else { &self.toggle };
        json!([token.as_deref().unwrap(), point]).to_string()
    }

    pub(super) fn new(section: &Section, owner: &str, revision: u64, slot: usize) -> Self {
        Self {
            slot,
            place: section.place,
            label: section.label.clone(),
            color: section.color.clone(),
            collapsed: section.collapsed,
            toggle: section.collapsible.then(|| {
                json!({
                    "owner": owner, "id": section.id, "collapsed": !section.collapsed,
                    "revision": revision,
                    "account": crate::api::state::account_generation(),
                })
                .to_string()
            }),
            menu: section.contextual.then(|| {
                json!({
                    "owner": owner, "id": section.id, "contextual": true,
                    "revision": revision, "account": crate::api::state::account_generation(),
                })
                .to_string()
            }),
        }
    }

    pub(super) fn event(&self, click: &str, account: u64) -> Option<Value> {
        if self.toggle.as_deref() != Some(click) && self.menu.as_deref() != Some(click) {
            return None;
        }
        let mut event = serde_json::from_str::<Value>(click).ok()?;
        let fields = event.as_object_mut()?;
        if fields.remove("account")?.as_u64()? != account {
            return None;
        }
        fields.remove("revision");
        Some(event)
    }

    fn foreground(&self, theme: impl FnOnce(&str) -> Option<[f32; 4]>) -> Option<[f32; 4]> {
        let color = self.color.as_deref()?;
        match color.strip_prefix("theme:") {
            Some(token) => theme(token),
            None => crate::components::plugin_modal::hex_to_hsla(color),
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) fn render(
        &self,
        g: &super::Gpui,
        height: f32,
        id: Option<&'static str>,
        toggle: fn(&str),
        menu: fn(&str, Option<[f32; 2]>) -> bool,
    ) -> crate::components::gpui::Div {
        let root = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<1>(style.layout.size + 8, height);
            style.put(style.layout.align_items, 4u8);
            style.put(style.layout.overflow, [2u8; 2]);
        });
        let root = if let Some(arg) = &self.menu {
            g.attach_context_menu_owned(root, arg, menu)
        } else {
            root
        };
        let foreground = self.foreground(|token| g.theme_color(token));
        if let Some(click) = &self.toggle
            && let Some(id) = id
        {
            let icon = if self.collapsed {
                "icons/ChevronSmallRight.svg"
            } else {
                "icons/ChevronSmallDown.svg"
            };
            let appearance = crate::components::gpui::ButtonAppearance { variant: 1, foreground };
            g.button_for_icon_owned(root, id, click, &self.label, appearance, 1, Some(icon), toggle)
        } else {
            let color = foreground
                .or_else(|| g.theme_color("text-muted"))
                .unwrap_or(super::MUTED);
            g.child(root, g.text(&self.label, 14.0, 600.0, color))
        }
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn current(list: List, click: &str) -> Option<Value> {
    let account = crate::api::state::account_generation();
    match list {
        List::Dm => super::dm_order::section_event(click, account),
        List::Channel => super::channel_order::section_event(click, account),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn dispatch(list: List, click: &str, position: Option<[f32; 2]>) -> bool {
    let Some(payload) = current(list, click) else {
        return false;
    };
    deliver(list, payload, position, |event, _| {
        crate::bridge::try_dispatch_event(event, json!([click, position]))
    })
}

// A click can wait behind a replacement, unload or account switch on the
// worker. Resolve the exact private token again before publishing its data.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn delivery(event: &str, data: String) -> Option<String> {
    let list = match event {
        "equicord:dm-section-toggle" | "equicord:dm-section-context" => List::Dm,
        "equicord:channel-section-toggle" | "equicord:channel-section-context" => List::Channel,
        _ => return Some(data),
    };
    let (click, position): (String, Option<[f32; 2]>) = serde_json::from_str(&data).ok()?;
    let mut output = None;
    deliver(list, current(list, &click)?, position, |name, payload| {
        output = (name == event).then(|| payload.to_string());
        output.is_some()
    });
    output
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn deliver(list: List, mut payload: Value, position: Option<[f32; 2]>, send: impl FnOnce(&str, Value) -> bool) -> bool {
    let contextual = payload["contextual"] == true;
    if contextual {
        // Only a still-mounted heading reaches this probe. The matching
        // release carries its own coordinates and rechecks the same token.
        let Some([x, y]) = position else { return true };
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        payload.as_object_mut().unwrap().remove("contextual");
        payload["clientX"] = json!(x);
        payload["clientY"] = json!(y);
    } else if position.is_some() {
        return false;
    }
    let event = match (list, contextual) {
        (List::Dm, false) => "equicord:dm-section-toggle",
        (List::Dm, true) => "equicord:dm-section-context",
        (List::Channel, false) => "equicord:channel-section-toggle",
        (List::Channel, true) => "equicord:channel-section-context",
    };
    send(event, payload)
}

#[test]
fn section_colors_follow_the_rendered_theme_and_preserve_unstyled_controls() {
    for list in [List::Dm, List::Channel] {
        let mut input = json!([{"id":"shared","label":"Section","channels":[],"collapsible":true}]);
        let parse_heading = |value: &Value| {
            let sections = parse(list, value, &mut HashSet::new())?;
            Ok::<_, String>(Heading::new(&sections[0], "Test", 1, 0))
        };
        let unstyled = parse_heading(&input).unwrap();
        assert!(unstyled.foreground(|_| unreachable!()).is_none());
        input[0]["color"] = json!("theme:text-positive");
        let themed = parse_heading(&input).unwrap();
        assert_eq!(themed.toggle, unstyled.toggle);
        for tone in [0.1, 0.9] {
            let color = [0.2, 0.3, tone, 1.0];
            assert_eq!(
                themed.foreground(|key| (key == "text-positive").then_some(color)),
                Some(color)
            );
        }
        assert!(themed.foreground(|_| None).is_none());
        input[0]["collapsible"] = json!(false);
        input[0]["color"] = json!("#ff0000");
        let custom = parse_heading(&input).unwrap();
        assert_eq!(custom.foreground(|_| unreachable!()), Some([0.0, 1.0, 0.5, 1.0]));
        for invalid in [json!("#xz0000"), json!("theme:"), json!("theme:bad token"), json!(123)] {
            input[0]["color"] = invalid;
            assert!(parse_heading(&input).is_err());
        }
    }
}

#[test]
fn section_delivery_rechecks_the_registration_account_and_action_kind() {
    use super::{channel_order, dm_order};
    use crate::api::{settings_model, state};

    let _home = settings_model::tests::Home::new("section-worker");
    let id = 123456789012345671_u64;
    let input = json!({"sections":[{
        "id":"a", "label":"Section", "channels":[id.to_string()],
        "collapsible":true, "contextual":true
    }]});
    for (list, toggle, menu) in [
        (List::Dm, "equicord:dm-section-toggle", "equicord:dm-section-context"),
        (
            List::Channel,
            "equicord:channel-section-toggle",
            "equicord:channel-section-context",
        ),
    ] {
        let set = || match list {
            List::Dm => {
                dm_order::set("First", &input).unwrap();
                assert_eq!(dm_order::project(&[id]), [id]);
            }
            List::Channel => channel_order::set("First", &input).unwrap(),
        };
        let sections = parse(list, &input["sections"], &mut HashSet::new()).unwrap();
        let queued = |revision| {
            let heading = Heading::new(&sections[0], "First", revision, 0);
            (
                json!([heading.toggle, null]).to_string(),
                json!([heading.menu, [12.5, 13.25]]).to_string(),
            )
        };
        // Reset an active registry so each account starts at revision one.
        set();
        state::reset();
        set();
        let (left, right) = queued(1);
        let public = |event, data| serde_json::from_str::<Value>(&delivery(event, data).unwrap()).unwrap();
        assert_eq!(
            public(toggle, left.clone()),
            json!({"owner":"First","id":"a","collapsed":true})
        );
        assert_eq!(
            public(menu, right.clone()),
            json!({"owner":"First","id":"a","clientX":12.5,"clientY":13.25})
        );
        assert!(delivery(menu, left.clone()).is_none());
        assert!(delivery(toggle, right.clone()).is_none());
        // Same visible content can carry different JS callbacks.
        set();
        assert!(delivery(toggle, left.clone()).is_none());
        assert!(delivery(menu, right.clone()).is_none());
        let (replacement, _) = queued(2);
        assert!(delivery(toggle, replacement.clone()).is_some());
        match list {
            List::Dm => dm_order::clear_owner("First"),
            List::Channel => channel_order::clear_owner("First"),
        }
        assert!(delivery(toggle, replacement).is_none());
        set();
        state::reset();
        set();
        assert!(delivery(toggle, left).is_none());
        assert!(delivery(menu, right).is_none());
        assert!(delivery(toggle, queued(1).0).is_some());
    }
    state::reset();
}

#[test]
fn section_context_menu_probes_without_toggling_and_delivers_only_the_release() {
    for (list, name) in [
        (List::Dm, "equicord:dm-section-context"),
        (List::Channel, "equicord:channel-section-context"),
    ] {
        let position = Some([113.0, 439.0]);
        let menu = json!({ "owner": "test", "id": "qa", "contextual": true });
        assert!(deliver(list, menu.clone(), None, |_, _| unreachable!()));
        assert!(!deliver(list, menu.clone(), position, |_, _| false));
        assert!(!deliver(
            list,
            json!({ "collapsed": true }),
            position,
            |_, _| unreachable!()
        ));
        assert!(deliver(list, menu, position, |event, payload| {
            assert_eq!(event, name);
            assert_eq!(
                payload,
                json!({ "owner": "test", "id": "qa", "clientX": 113.0, "clientY": 439.0 })
            );
            true
        }));
    }
}
