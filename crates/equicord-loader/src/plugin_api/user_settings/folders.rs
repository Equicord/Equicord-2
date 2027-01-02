//! The account-scoped user settings snapshot is independent of the active
//! rail. Folder IDs are signed, guild IDs unsigned.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{STATE, UserSettingsState, b64_decode, proto};

#[derive(Default)]
pub(super) struct Folders {
    rows: Value,
    colors: BTreeMap<u64, Option<u32>>,
}

fn scalar(field: &Value) -> &Value {
    field.get("value").unwrap_or(field)
}

fn unsigned(field: &Value) -> Option<u64> {
    field.as_u64().or_else(|| field.as_str()?.parse().ok())
}

fn folder_id(field: &Value) -> Option<i64> {
    let field = scalar(field);
    field
        .as_i64()
        .or_else(|| field.as_str()?.parse().ok())
        .or_else(|| unsigned(field).map(|id| id as i64))
        .filter(|id| *id != 0)
}

impl Folders {
    fn read(state: &UserSettingsState) -> Self {
        let proto = state
            .proto
            .as_deref()
            .and_then(|data| proto::get_if_present(&b64_decode(data), "guildFolders", "folders"));
        let Some(entries) = proto
            .as_ref()
            .or_else(|| state.settings.get("guild_folders"))
            .and_then(Value::as_array)
        else {
            return Self::default();
        };
        let mut colors = BTreeMap::new();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries.iter().filter(|entry| entry.is_object()) {
            let guilds: Vec<_> = entry
                .get("guildIds")
                .or_else(|| entry.get("guild_ids"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(unsigned)
                .filter(|id| *id != 0)
                .map(|id| id.to_string())
                .collect();
            let mut row = json!({"guildIds": guilds});
            if !entry["id"].is_null() {
                let Some(id) = folder_id(&entry["id"]) else { continue };
                row["folderId"] = json!(id.to_string());
                if let Some(name) = scalar(&entry["name"]).as_str() {
                    row["name"] = json!(name);
                }
                let color = unsigned(scalar(&entry["color"]))
                    .filter(|rgb| *rgb <= 0xffffff)
                    .map(|rgb| rgb as u32);
                if let Some(color) = color {
                    row["color"] = json!(color);
                }
                colors.insert(id as u64, color);
            }
            rows.push(row);
        }
        Self {
            rows: Value::Array(rows),
            colors,
        }
    }
}

fn read<T: Default>(get: impl FnOnce(&Folders) -> T) -> T {
    let guard = STATE.read().unwrap_or_else(|err| err.into_inner());
    let Some(state) = guard.as_ref() else {
        return T::default();
    };
    get(state.folders.get_or_init(|| Folders::read(state)))
}

pub(crate) fn guild_folders() -> Value {
    read(|folders| folders.rows.clone())
}

pub(super) fn rows(state: &UserSettingsState) -> &Value {
    &state.folders.get_or_init(|| Folders::read(state)).rows
}

pub(crate) fn folder_color(id: u64) -> Option<u32> {
    read(|folders| folders.colors.get(&id).copied().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::local_net::base64_encode;

    #[test]
    fn guild_folders_keep_legacy_order_and_unsigned_guild_ids_without_losing_signed_folder_ids() {
        let mut state = UserSettingsState::default();
        assert!(Folders::read(&state).rows.is_null());
        state.settings.insert(
            "guild_folders".into(),
            json!([
                {"id":null,"guild_ids":["50"]},
                {"id":-4,"guild_ids":[u64::MAX,"13"],"name":"Team","color":0},
                {"id":"8","guild_ids":["1"],"color":0x1000000},
                {"id":"invalid","guild_ids":["7"]}
            ]),
        );
        let folders = Folders::read(&state);
        assert_eq!(
            folders.rows,
            json!([
                {"guildIds":["50"]},
                {"folderId":"-4","guildIds":["18446744073709551615","13"],"name":"Team","color":0},
                {"folderId":"8","guildIds":["1"]}
            ])
        );
        assert_eq!(folders.colors[&(-4i64 as u64)], Some(0));
        assert_eq!(folders.colors[&8], None);
    }

    #[test]
    fn guild_folders_respect_explicit_proto_clears_over_legacy_data() {
        let mut state = UserSettingsState::default();
        state.settings.insert("guild_folders".into(), json!([{"id":3}]));
        let rows = json!([{"id":{"value":"-4"},"name":{"value":"Team"},"guildIds":["8"],"color":{"value":"15"}}]);
        let (encoded, _) = proto::set(&[], "guildFolders", "folders", &rows).unwrap();
        state.proto = Some(base64_encode(&encoded));
        assert_eq!(
            Folders::read(&state).rows,
            json!([{"folderId":"-4","guildIds":["8"],"name":"Team","color":15}])
        );
        state.proto = Some(base64_encode(&[14 << 3 | 2, 0]));
        assert_eq!(Folders::read(&state).rows, json!([]));
    }
}
