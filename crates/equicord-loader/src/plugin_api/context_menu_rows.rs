//! Identify a native menu by the callback vtables of its action rows. Each
//! row closure is its own Rust type, so its vtable names the builder that
//! created it in every language. Labels are translated and most row ids are
//! positional or absent, so neither decides the target here.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::*;

/// Translation keys of rows that one menu kind builds, with the subject field a Copy ID row carries. The key
/// locates the row constructor through its builder's `lea`, and the constructor's action vtable is what a live
/// menu is matched by. A vtable found under keys of two targets is shared and dropped. Only keys whose row
/// constructor was found on Stable 2.0.102170 are listed: the server rail, folder, expression picker and registered
/// game overflow menus build Leyline rows, and sliders, switches and buttons are not action rows.
const ROWS: &[(&str, &str, Option<&str>)] = &[
    ("WATCH_STREAM", "stream-context", None),
    ("STOP_WATCHING", "stream-context", None),
    ("HIDE_MUTED_CHANNELS", "guild-context", None),
    ("COPY_ID_GUILD", "guild-context", None),
    ("EDIT_CATEGORY", "channel-category-context", None),
    ("DELETE_CATEGORY", "channel-category-context", None),
    ("COLLAPSE_CATEGORY", "channel-category-context", None),
    ("COLLAPSE_ALL_CATEGORIES", "channel-category-context", None),
    ("JOIN_THREAD", "thread-context", None),
    ("LEAVE_THREAD", "thread-context", None),
    ("EDIT_THREAD", "thread-context", None),
    ("COPY_ID_THREAD", "thread-context", None),
    ("EDIT_CHANNEL", "channel-context", None),
    ("DELETE_CHANNEL", "channel-context", None),
    ("LEAVE_GROUP_DM", "gdm-context", None),
    ("EDIT_GDM", "gdm-context", None),
    ("COPY_ID_USER", "user-context", None),
    ("CHANGE_NICKNAME", "user-context", None),
    ("COPY_IMAGE_MENU_ITEM", "image-context", None),
    ("SAVE_IMAGE_MENU_ITEM", "image-context", None),
    ("COPY_IMAGE_LINK", "image-context", None),
    ("COPY_ID_GAME", "activity-context", Some("gameId")),
    ("EMBEDDED_ACTIVITIES_JOIN_ACTIVITY", "activity-context", None),
    ("COPY_ID_SOUND", "sound-button-context", Some("soundId")),
    ("QUESTS_HIDE_THIS", "quests-entry", None),
    ("QUESTS_VIEW_MORE_QUESTS", "quests-entry", None),
    ("QUESTS_PREVIEW_COPY_QUEST_ID", "quests-entry", None),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) target: &'static str,
    pub(super) field: Option<&'static str>,
}

static TABLES: OnceLock<HashMap<usize, Row>> = OnceLock::new();

// The key's `lea` is followed by its length before the translation call. A key that is a prefix of a longer one
// shares its address, only the length tells them apart. Without a length immediate, refuse a key that the bytes
// after it continue.
fn loads_length(image: &Image, site: usize, at: usize, key: &str) -> bool {
    let Some(code) = image.read(site, 0x30) else {
        return false;
    };
    let lengths: Vec<usize> = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE)
        .into_iter()
        .skip(1)
        .take(4)
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Register
                && matches!(ins.op1_kind(), OpKind::Immediate32 | OpKind::Immediate32to64)
        })
        .map(|ins| ins.immediate(1) as usize)
        .filter(|len| (1..=128).contains(len))
        .collect();
    if !lengths.is_empty() {
        return lengths.contains(&key.len());
    }
    let Some(next) = image.read(at + key.len(), 2) else {
        return false;
    };
    let keyish = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    !(next[0] == b'_' || next[0].is_ascii_digit() || (keyish(next[0]) && keyish(next[1])))
}

/// Every row constructor that the builder calls right after translating `key`, with the action vtable it stores.
/// The first call is the translation, one of the next two builds the row.
fn key_tables(image: &Image, key: &str, item_new: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for at in image.find(key.as_bytes()) {
        for site in image.lea_refs(at) {
            if !loads_length(image, site, at, key) {
                continue;
            }
            let Some((_, end)) = image.function_bounds(site) else {
                continue;
            };
            let calls = image.branches(site, end, Callees::CALLS);
            let mut tables = calls.iter().skip(1).take(2).filter_map(|&(_, row)| {
                let (table, _) = targets::action_of(image, row, item_new)?;
                Some((table, row))
            });
            if let Some(pair) = tables.next()
                && tables.next().is_none()
            {
                found.push(pair);
            }
        }
    }
    found
}

fn locate(image: &Image, item_new: usize) -> HashMap<usize, Row> {
    let mut tables: HashMap<usize, (Option<Row>, HashSet<usize>)> = HashMap::new();
    for &(key, target, field) in ROWS {
        for (table, constructor) in key_tables(image, key, item_new) {
            let row = Row { target, field };
            let (known, constructors) = tables.entry(table).or_insert((Some(row), HashSet::new()));
            if *known != Some(row) {
                *known = None;
            }
            constructors.insert(constructor);
        }
    }
    // A vtable that any other function also stores is a shared adapter, not this row's own closure.
    tables
        .into_iter()
        .filter_map(|(table, (row, constructors))| {
            let owners: HashSet<usize> = image
                .lea_refs(table)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect();
            (!owners.is_empty() && owners.is_subset(&constructors)).then_some((table, row?))
        })
        .collect()
}

/// Returns how many row vtables were identified.
pub(super) fn install(image: &Image, item_new: usize) -> Result<usize, String> {
    let found = locate(image, item_new);
    if found.is_empty() {
        return Err("no native row identities".into());
    }
    let count = found.len();
    TABLES
        .set(found)
        .map_err(|_| "row identities already installed".to_owned())?;
    Ok(count)
}

fn action_table(entry: &MenuEntry) -> Option<usize> {
    (entry.0[..8] == 2usize.to_ne_bytes()).then(|| usize::from_ne_bytes(entry.0[24..32].try_into().unwrap_or_default()))
}

/// Menus that embed another menu's rows: the member menu builds its own `row-watch-stream` row beside user rows.
const EMBEDS: &[(&str, &str)] = &[("user-context", "stream-context")];

/// The one target every identified row agrees on. Rows of two unrelated targets, or none at all, identify nothing.
fn agree(tables: &HashMap<usize, Row>, actions: impl Iterator<Item = usize>) -> Option<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for table in actions {
        let Some(row) = tables.get(&table) else {
            continue;
        };
        if !found.contains(&row.target) {
            found.push(row.target);
        }
    }
    match found[..] {
        [one] => Some(one),
        [a, b] => EMBEDS
            .iter()
            .find(|&&(outer, inner)| (a, b) == (outer, inner) || (b, a) == (outer, inner))
            .map(|&(outer, _)| outer),
        _ => None,
    }
}

/// # Safety
/// `entries` is a live `[MenuEntry]` of `len` rows, `stride` bytes apart.
pub(super) unsafe fn target(entries: *const u8, len: usize, stride: usize) -> Option<&'static str> {
    let tables = TABLES.get()?;
    agree(
        tables,
        (0..len).filter_map(|i| {
            // SAFETY: an action row keeps its discriminant at word 0 and its callback vtable at word 3.
            let row = unsafe { entries.add(i * stride).cast::<[usize; 4]>().read_unaligned() };
            (row[0] == 2).then_some(row[3])
        }),
    )
}

/// The subject field of a native Copy ID row, by its vtable instead of its label.
pub(super) fn copy_field(entry: &MenuEntry) -> Option<&'static str> {
    TABLES.get()?.get(&action_table(entry)?)?.field
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::plugin_api) struct Synthetic {
        pub(in crate::plugin_api) emoji: usize,
        pub(in crate::plugin_api) sticker: usize,
        pub(in crate::plugin_api) sound: usize,
    }

    /// Row identities for unit tests, at vtable values no image maps.
    pub(in crate::plugin_api) fn install_synthetic() -> Synthetic {
        let found = Synthetic {
            emoji: 0x51,
            sticker: 0x52,
            sound: 0x53,
        };
        let copy = |target, field| Row {
            target,
            field: Some(field),
        };
        let tables = TABLES.get_or_init(|| {
            HashMap::from([
                (found.emoji, copy("expression-picker", "emojiId")),
                (found.sticker, copy("expression-picker", "stickerId")),
                (found.sound, copy("sound-button-context", "soundId")),
            ])
        });
        assert_eq!(tables.get(&found.sound), Some(&copy("sound-button-context", "soundId")));
        found
    }

    fn row(table: usize) -> MenuEntry {
        let mut entry = MenuEntry([0; ENTRY_LIMIT]);
        entry.0[..8].copy_from_slice(&2usize.to_ne_bytes());
        entry.0[24..32].copy_from_slice(&table.to_ne_bytes());
        entry
    }

    fn agree(tables: &HashMap<usize, Row>, rows: &[MenuEntry]) -> Option<&'static str> {
        super::agree(tables, rows.iter().filter_map(action_table))
    }

    #[test]
    fn native_menu_rows_agree_on_one_target_by_vtable() {
        let stream = Row {
            target: "stream-context",
            field: None,
        };
        let guild = Row {
            target: "guild-context",
            field: None,
        };
        let tables = HashMap::from([(10, stream), (11, stream), (20, guild)]);
        assert_eq!(agree(&tables, &[row(99), row(10), row(11)]), Some("stream-context"));
        assert_eq!(agree(&tables, &[row(10), row(20)]), None);
        let user = Row {
            target: "user-context",
            field: None,
        };
        let tables = HashMap::from([(10, stream), (20, guild), (30, user)]);
        assert_eq!(agree(&tables, &[row(10), row(30)]), Some("user-context"));
        assert_eq!(agree(&tables, &[row(30), row(10)]), Some("user-context"));
        assert_eq!(agree(&tables, &[row(10), row(20), row(30)]), None);
        assert_eq!(agree(&tables, &[row(99)]), None);
        let mut submenu = row(10);
        submenu.0[0] = 1;
        assert_eq!(agree(&tables, &[submenu]), None);
    }

    #[test]
    fn native_menu_rows_locate_translated_menus_by_their_own_row_closures() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let [message, _, channel, group, _] = locate_builders(&image);
        let (_, item_new, _) = locate_rows_x86(&image, message.1.unwrap()).unwrap();
        let found = locate(&image, item_new);
        let count = |target: &str| found.values().filter(|row| row.target == target).count();
        for target in [
            "stream-context",
            "channel-category-context",
            "thread-context",
            "channel-context",
            "gdm-context",
            "user-context",
            "image-context",
            "quests-entry",
        ] {
            eprintln!("rows {target}: {}", count(target));
            assert!(count(target) > 0, "no native row identifies {target}");
        }
        for target in ["activity-context", "guild-context", "sound-button-context"] {
            eprintln!("rows {target}: {}", count(target));
        }
        // The group menu's Edit row is the one the verified channel locator reads.
        let targets::ChannelTables { edit_group, .. } =
            targets::channel_tables(&image, item_new, channel.1.unwrap(), group.1.unwrap()).expect("channel callbacks");
        assert_eq!(found.get(&edit_group).map(|row| row.target), Some("gdm-context"));
        // Every identified vtable is stored only by the constructors its keys led to.
        for table in found.keys() {
            assert!(!image.lea_refs(*table).is_empty());
        }
    }
}
