//! Exact GPUI shortcuts. Matching on the dispatch thread never waits for JavaScript.
//! Queued actions borrow the registration weakly so removal also revokes pending work.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::state;
use crate::components::gpui::Gpui;
pub(super) use crate::patches::middle_click_tweaks::shortcuts_available as available;
use crate::plugin_api::notifications;
use crate::plugins::{self, Plugin};

const MAX_SHORTCUTS: usize = 256;
const MAX_PENDING: usize = 32;
const MAX_DELAY: Duration = Duration::from_millis(500);
static BINDINGS: Mutex<Vec<Arc<Binding>>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static NAVIGATION: AtomicU64 = AtomicU64::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn navigated() {
    NAVIGATION.fetch_add(1, Ordering::Release);
}

struct Binding {
    owner: &'static Plugin,
    id: String,
    key: String,
    modifiers: [bool; 4],
    text_input: Option<bool>,
    repeat: bool,
}

impl Binding {
    fn parse(owner: &'static Plugin, params: &Value) -> Result<Self, &'static str> {
        let Some(fields) = params.as_object() else {
            return Err("expected shortcut options");
        };
        if fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "id" | "key" | "ctrl" | "alt" | "shift" | "meta" | "textInput" | "repeat"
            )
        }) {
            return Err("unknown shortcut option");
        }
        let Some(id) = params["id"]
            .as_str()
            .filter(|id| !id.trim().is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
        else {
            return Err("invalid shortcut id");
        };
        let Some(key) = params["key"].as_str() else {
            return Err("missing shortcut key");
        };
        let key = key.to_ascii_lowercase();
        let function_key = key.strip_prefix('f').is_some_and(|n| {
            n.bytes().all(|digit| digit.is_ascii_digit())
                && !n.starts_with('0')
                && n.parse::<u8>().is_ok_and(|v| (1..=24).contains(&v))
        });
        if !function_key
            && !matches!(
                key.as_str(),
                "backspace"
                    | "tab"
                    | "enter"
                    | "escape"
                    | "space"
                    | "left"
                    | "right"
                    | "up"
                    | "down"
                    | "home"
                    | "end"
                    | "pageup"
                    | "pagedown"
                    | "insert"
                    | "delete"
            )
            && !(key.len() == 1 && key.as_bytes()[0].is_ascii_graphic())
        {
            return Err("expected a GPUI key name");
        }
        let flag = |name: &str| match fields.get(name) {
            None => Ok(false),
            Some(value) => value.as_bool().ok_or("shortcut flags must be booleans"),
        };
        let modifiers = [flag("ctrl")?, flag("alt")?, flag("shift")?, flag("meta")?];
        let text_input = match fields.get("textInput").map(Value::as_str) {
            None | Some(Some("exclude")) => Some(false),
            Some(Some("only")) => Some(true),
            Some(Some("allow")) => None,
            _ => return Err("unknown shortcut text input policy"),
        };
        if text_input != Some(false) && !function_key && !modifiers[0] && !modifiers[1] && !modifiers[3] {
            return Err("a text input shortcut requires Ctrl, Alt, Meta or a function key");
        }
        Ok(Self {
            owner,
            id: id.into(),
            key,
            modifiers,
            text_input,
            repeat: flag("repeat")?,
        })
    }

    fn conflicts(&self, other: &Self) -> bool {
        (self.owner.name == other.owner.name && self.id == other.id)
            || (self.key == other.key
                && self.modifiers == other.modifiers
                && (self.text_input.is_none() || other.text_input.is_none() || self.text_input == other.text_input))
    }

    fn matches(&self, key: &str, data: &Value) -> bool {
        !alt_graph_text(key, data)
            && self.key.eq_ignore_ascii_case(key)
            && (self.repeat || data["repeat"] == false)
            && self.text_input.is_none_or(|focus| data["textInputFocused"] == focus)
            && ["ctrl", "alt", "shift", "meta"]
                .iter()
                .zip(self.modifiers)
                .all(|(&name, flag)| data[name] == flag)
    }
}

/// Windows reports AltGr as Ctrl+Alt. When that chord types a character other than the key itself, such as `@`
/// from AltGr+Q on a German layout, the user is entering text and no Ctrl+Alt shortcut may take the key.
fn alt_graph_text(key: &str, data: &Value) -> bool {
    data["ctrl"] == true
        && data["alt"] == true
        && data["keyChar"]
            .as_str()
            .is_some_and(|typed| !typed.is_empty() && !typed.eq_ignore_ascii_case(key))
}

pub(super) fn register(owner: &str, options: &Value) -> Result<(), &'static str> {
    if !cfg!(test) && !available() {
        return Err("native shortcuts unavailable");
    }
    let owner = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == owner && plugin.enabled())
        .ok_or("inactive shortcut owner")?;
    let binding = Binding::parse(owner, options)?;
    let mut bindings = BINDINGS.lock().unwrap_or_else(|e| e.into_inner());
    if bindings.len() >= MAX_SHORTCUTS || bindings.iter().any(|other| binding.conflicts(other)) {
        return Err("shortcut already taken or registration limit reached");
    }
    bindings.push(Arc::new(binding));
    ACTIVE.store(true, Ordering::Release);
    Ok(())
}

pub(super) fn remove(owner: &str, id: Option<&str>) {
    let mut bindings = BINDINGS.lock().unwrap_or_else(|e| e.into_inner());
    bindings.retain(|binding| binding.owner.name != owner || id.is_some_and(|id| id != binding.id));
    ACTIVE.store(!bindings.is_empty(), Ordering::Release);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    account: u64,
    navigation: u64,
}

impl Scope {
    fn current() -> Self {
        Self {
            account: state::account_generation(),
            navigation: NAVIGATION.load(Ordering::Acquire),
        }
    }
}

pub struct Action {
    binding: Weak<Binding>,
    scope: Scope,
    deadline: Instant,
}

impl Action {
    pub(super) fn target(&self) -> Option<(&'static Plugin, String)> {
        if self.scope != Scope::current()
            || self.deadline <= Instant::now()
            || (!cfg!(test) && !notifications::card::focused())
        {
            return None;
        }
        let binding = self.binding.upgrade()?;
        binding.owner.enabled().then(|| (binding.owner, binding.id.clone()))
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) fn dispatch(window: usize, key: &str, data: &Value) -> bool {
    if !ACTIVE.load(Ordering::Acquire) || window == 0 || window != Gpui::main_window() {
        return false;
    }
    queue(key, data)
}

pub(super) fn queue(key: &str, data: &Value) -> bool {
    let scope = Scope::current();
    let Ok(bindings) = BINDINGS.try_lock() else {
        return false;
    };
    let Some(binding) = bindings.iter().find(|item| item.matches(key, data)) else {
        return false;
    };
    let owner = binding.owner;
    let binding = Arc::downgrade(binding);
    drop(bindings);
    if !owner.enabled()
        || (!cfg!(test) && !notifications::card::focused())
        || super::STALLED.load(Ordering::Acquire)
        || scope != Scope::current()
        || binding.strong_count() == 0
        || PENDING
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_PENDING).then_some(count + 1)
            })
            .is_err()
    {
        return false;
    }
    super::send_priority(super::Task::Shortcut(Action {
        binding,
        scope,
        deadline: Instant::now() + MAX_DELAY,
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::alt_graph_text;

    #[test]
    fn alt_graph_text_is_never_a_ctrl_alt_shortcut() {
        let chord =
            |key_char: Value| json!({"ctrl": true, "alt": true, "shift": false, "meta": false, "keyChar": key_char});
        // German AltGr+Q types @, Polish AltGr+A types a with ogonek.
        assert!(alt_graph_text("q", &chord(json!("@"))));
        assert!(alt_graph_text("a", &chord(json!("\u{105}"))));
        // A Ctrl+Alt chord that types nothing, or only its own key, is still a shortcut.
        assert!(!alt_graph_text("q", &chord(Value::Null)));
        assert!(!alt_graph_text("q", &chord(json!("Q"))));
        assert!(!alt_graph_text("q", &chord(json!(""))));
        let mut ctrl_only = chord(json!("@"));
        ctrl_only["alt"] = json!(false);
        assert!(!alt_graph_text("q", &ctrl_only));
    }
}
