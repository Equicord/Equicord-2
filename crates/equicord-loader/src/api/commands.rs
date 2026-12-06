// Cross-plugin slash command registry (mirrors original Equicord's src/api/Commands).
// Each plugin executes its own command handler in its isolated QuickJS sandbox while
// sharing metadata here so `/eqhelp` and `equicord.commands.list()` see all active commands.

use std::sync::RwLock;

use serde_json::{json, Value};

#[derive(Clone)]
struct CommandEntry {
    owner: String,
    name: String,
    description: String,
    usage: String,
}

static COMMANDS: RwLock<Vec<CommandEntry>> = RwLock::new(Vec::new());

pub fn register(owner: &str, name: &str, description: &str, usage: &str) {
    let key = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    if let Ok(mut list) = COMMANDS.write() {
        list.retain(|e| !(e.owner == owner && e.name == key));
        list.push(CommandEntry {
            owner: owner.to_owned(),
            name: key,
            description: description.to_owned(),
            usage: usage.to_owned(),
        });
    }
}

pub fn unregister(owner: &str, name: &str) {
    let key = name.trim().trim_start_matches('/').to_ascii_lowercase();
    if let Ok(mut list) = COMMANDS.write() {
        list.retain(|e| !(e.owner == owner && e.name == key));
    }
}

pub fn clear_owner(owner: &str) {
    if let Ok(mut list) = COMMANDS.write() {
        list.retain(|e| e.owner != owner);
    }
}

pub fn list() -> Value {
    let Ok(list) = COMMANDS.read() else {
        return json!([]);
    };
    let mut sorted = list.clone();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    Value::Array(
        sorted
            .into_iter()
            .map(|e| {
                json!({
                    "plugin": e.owner,
                    "name": e.name,
                    "description": e.description,
                    "usage": e.usage,
                })
            })
            .collect(),
    )
}
