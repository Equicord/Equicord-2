//! Snapshot provider names separately from the selected gallery's items.
//! A tab render never needs to duplicate another provider's media list.

use super::{ExtensionEntry, OPEN, SELECTED, extensions};

pub(super) fn source_key(entry: &ExtensionEntry) -> String {
    let (owner, target, id) = (&entry.owner, &entry.target, &entry.id);
    format!("source:{}:{owner}{}:{target}{id}", owner.len(), target.len())
}

pub(super) struct Source {
    pub(super) key: String,
    pub(super) label: String,
}

impl Source {
    pub(super) fn new(entry: &ExtensionEntry) -> Self {
        Self {
            key: source_key(entry),
            label: entry.meta["label"].as_str().unwrap_or(&entry.owner).to_owned(),
        }
    }
}

pub(super) struct Gallery {
    pub(super) sources: Vec<Source>,
    pub(super) title: Option<String>,
    pub(super) collection: bool,
    pub(super) entry: Option<ExtensionEntry>,
    pub(super) revision: u64,
}

pub(super) fn channel() -> Option<u64> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return super::PANEL_TARGET
        .get()
        .and_then(super::Target::destination)
        .map(|(_, channel)| channel);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    None
}

impl Gallery {
    pub(super) fn current(include_items: bool) -> Self {
        let selection = SELECTED.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Self::read(channel(), &selection, include_items)
    }

    fn read(channel: Option<u64>, selection: &str, include_items: bool) -> Self {
        extensions::with_expression_entries(channel, |revision, entries| {
            let mut sources = Vec::new();
            let mut current = None;
            let mut first = None;
            let mut collection = false;
            for &entry in entries {
                // GIF collections have their own page under native GIFs.
                if entry.owner == "GifCollections" {
                    if entry.id == "gif-collections" && selection == source_key(entry) {
                        current = Some(entry);
                        collection = true;
                    }
                    continue;
                }
                let source = Source::new(entry);
                first.get_or_insert(entry);
                if source.key == selection {
                    current = Some(entry);
                }
                sources.push(source);
            }
            let title = first.map(|entry| {
                if sources.len() == 1 && entry.owner != "FavoriteAnything" {
                    entry.meta["label"].as_str().unwrap_or("Saved").to_owned()
                } else {
                    "Saved".to_owned()
                }
            });
            Self {
                sources,
                title,
                collection,
                entry: if include_items {
                    current.or(first).cloned()
                } else {
                    None
                },
                revision,
            }
        })
    }
}

pub(super) fn select_source(entries: &[Source], selection: &mut String, action: &str) -> Option<bool> {
    let first = entries.first()?;
    let next = if action == OPEN {
        first
    } else {
        entries.iter().find(|entry| entry.key == action)?
    };
    let changed = if selection.is_empty() {
        first.key != next.key
    } else {
        *selection != next.key
    };
    selection.clone_from(&next.key);
    Some(changed)
}

#[test]
fn expression_picker_snapshot_filters_by_the_open_pane_and_loads_only_the_selected_gallery() {
    use super::SLOT;
    use serde_json::json;

    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let owner = "SnapshotTest";
    let main = 123456789012345678u64;
    let sidebar = main + 1;
    let add = |target: &str, name| {
        extensions::register(
            owner,
            SLOT,
            target,
            "shared",
            json!({
                "label": name, "items": [{"id":name, "kind":"emoji"}]
            }),
        )
        .unwrap()
    };
    add("", "Global");
    add(&main.to_string(), "Main");
    add(&sidebar.to_string(), "Sidebar");
    let labels = Gallery::read(Some(main), "", false);
    assert!(labels.entry.is_none());
    assert_eq!(labels.title.as_deref(), Some("Saved"));
    assert_eq!(labels.sources.len(), 2);
    assert_eq!(labels.sources[1].label, "Main");
    let selected = &labels.sources[1].key;
    let other = Gallery::read(Some(sidebar), selected, true);
    assert_ne!(other.sources[1].key, *selected);
    assert_eq!(other.sources[1].label, "Sidebar");
    assert_eq!(other.entry.unwrap().meta["items"][0]["id"], "Global");
    let visible = Gallery::read(Some(sidebar), &other.sources[1].key, true);
    let previous = visible.entry.unwrap();
    assert_eq!(previous.meta["items"][0]["id"], "Sidebar");
    assert_eq!(previous.target, sidebar.to_string());
    add(&sidebar.to_string(), "Replacement");
    let replacement = Gallery::read(Some(sidebar), &other.sources[1].key, true);
    assert_ne!(replacement.revision, visible.revision);
    assert_eq!(replacement.entry.unwrap().meta["items"][0]["id"], "Replacement");
    assert_eq!(Gallery::read(None, "", false).sources.len(), 1);
    extensions::clear_owner(owner);
    assert!(Gallery::read(Some(sidebar), "", true).entry.is_none());
}

#[test]
fn expression_picker_source_keys_keep_colons_and_targets_distinct() {
    let mut entry = ExtensionEntry {
        slot: super::SLOT.into(),
        id: "b:c".into(),
        owner: "a".into(),
        target: String::new(),
        hidden: false,
        meta: serde_json::Value::Null,
    };
    let key = source_key(&entry);
    entry.owner = "a:b".into();
    entry.id = "c".into();
    assert_ne!(source_key(&entry), key);
    let key = source_key(&entry);
    entry.target = "10".into();
    assert_ne!(source_key(&entry), key);
}
