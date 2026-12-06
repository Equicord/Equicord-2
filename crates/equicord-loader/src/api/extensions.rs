// Unified generic UI extension points registry matching original Equicord's
// @api/ContextMenu, @api/MessageDecorations, @api/MessageAccessories,
// @api/MessagePopover, @api/ChatButtons, @api/UserArea, @api/HeaderBar,
// @api/MemberListDecorators, @api/ServerList, @api/NicknameIcons, and
// @api/ProfileSections. Zero plugin-specific code in Rust: every slot stores
// generic declarative metadata / UiNode descriptors owned by a plugin and
// automatically cleaned up on stop/reload.

use std::collections::BTreeMap;
use std::sync::RwLock;

use serde_json::{json, Value};

pub const VALID_SLOTS: &[&str] = &[
    "context_menu",
    "message_decoration",
    "message_accessory",
    "message_popover",
    "chat_button",
    "user_area",
    "header_bar",
    "member_list",
    "server_list",
    "nickname_icon",
    "profile_section",
];

#[derive(Clone, Debug)]
pub struct ExtensionEntry {
    pub slot: String,
    pub target: String, // e.g. context menu navId ("message", "user-context"), or "" for global slots
    pub id: String,
    pub owner: String,
    pub meta: Value,
}

static REGISTRY: RwLock<Vec<ExtensionEntry>> = RwLock::new(Vec::new());

pub fn register(owner: &str, slot: &str, target: &str, id: &str, meta: Value) -> Result<(), String> {
    if !VALID_SLOTS.contains(&slot) {
        return Err(format!("unknown UI extension slot: {slot}"));
    }
    let id = id.trim();
    if id.is_empty() {
        return Err("extension id is required".to_owned());
    }
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    reg.retain(|e| !(e.owner == owner && e.slot == slot && e.target == target && e.id == id));
    reg.push(ExtensionEntry {
        slot: slot.to_owned(),
        target: target.to_owned(),
        id: id.to_owned(),
        owner: owner.to_owned(),
        meta,
    });
    Ok(())
}

pub fn unregister(owner: &str, slot: &str, target: &str, id: &str) -> bool {
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let before = reg.len();
    reg.retain(|e| !(e.owner == owner && e.slot == slot && (target.is_empty() || e.target == target) && e.id == id));
    reg.len() != before
}

pub fn clear_owner(owner: &str) {
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    reg.retain(|e| e.owner != owner);
}

pub fn hidden_key(slot: &str, owner: &str, id: &str) -> String {
    format!("uiElements.hidden.{slot}.{owner}.{id}")
}

pub fn is_hidden(slot: &str, owner: &str, id: &str) -> bool {
    crate::api::settings_model::get_or(&hidden_key(slot, owner, id), false)
}

pub fn set_hidden(slot: &str, owner: &str, id: &str, hidden: bool) {
    crate::api::settings_model::set(&hidden_key(slot, owner, id), hidden);
}

pub fn all_entries() -> Vec<ExtensionEntry> {
    REGISTRY
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn visible_for_slot(slot: &str) -> Vec<ExtensionEntry> {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    reg.iter()
        .filter(|e| e.slot == slot && !is_hidden(&e.slot, &e.owner, &e.id))
        .cloned()
        .collect()
}

pub fn total_count() -> usize {
    REGISTRY.read().unwrap_or_else(|e| e.into_inner()).len()
}

pub fn list(slot: Option<&str>, target: Option<&str>) -> Value {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let items: Vec<Value> = reg
        .iter()
        .filter(|e| slot.is_none_or(|s| e.slot == s))
        .filter(|e| target.filter(|t| !t.is_empty()).is_none_or(|t| e.target == t))
        .map(|e| {
            json!({
                "slot": e.slot,
                "target": e.target,
                "id": e.id,
                "owner": e.owner,
                "meta": e.meta,
                "hidden": is_hidden(&e.slot, &e.owner, &e.id),
            })
        })
        .collect();
    Value::Array(items)
}

pub fn counts() -> Value {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let mut map = BTreeMap::<String, usize>::new();
    for e in reg.iter() {
        *map.entry(e.slot.clone()).or_insert(0) += 1;
    }
    json!(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_queries_and_cleans_up_ui_extensions() {
        register(
            "ExtTestPlugin",
            "context_menu",
            "message",
            "copy-raw",
            json!({ "label": "Copy Raw JSON" }),
        )
        .unwrap();
        register(
            "ExtTestPlugin",
            "chat_button",
            "",
            "silent-btn",
            json!({ "label": "Silent", "icon": "icons/BellOff.svg" }),
        )
        .unwrap();
        assert!(register("ExtTestPlugin", "invalid_slot", "", "x", json!({})).is_err());

        let menus = list(Some("context_menu"), Some("message"));
        assert!(menus
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "copy-raw" && v["owner"] == "ExtTestPlugin"));
        let buttons = list(Some("chat_button"), None);
        assert!(buttons
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "silent-btn" && v["hidden"] == false));

        set_hidden("chat_button", "ExtTestPlugin", "silent-btn", true);
        assert!(is_hidden("chat_button", "ExtTestPlugin", "silent-btn"));
        let buttons_hidden = list(Some("chat_button"), None);
        assert!(buttons_hidden
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "silent-btn" && v["hidden"] == true));
        set_hidden("chat_button", "ExtTestPlugin", "silent-btn", false);

        clear_owner("ExtTestPlugin");
        assert!(list(None, None)
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["owner"] != "ExtTestPlugin"));
    }
}
