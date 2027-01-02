//! Shared, append-only support for native Leyline menus. Existing actions,
//! separators and submenu values keep their original owner.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum Menu {
    Folder,
    Expression,
    Role(u64),
}

impl Menu {
    pub(super) const fn target(self) -> &'static str {
        match self {
            Self::Folder => "folder-context",
            Self::Expression => "expression-picker",
            Self::Role(_) => "guild-settings-role-context",
        }
    }

    fn owns(self, id: &str) -> bool {
        match self {
            Self::Folder => matches!(
                id,
                "mark-folder-read" | "folder-settings" | "folder-collapse" | "move-to" | "delete-folder"
            ),
            Self::Expression => matches!(
                id,
                "favorite" | "unfavorite" | "copy" | "copy-image-link" | "devmode-copy-id"
            ),
            Self::Role(_) => matches!(id, "duplicate-role" | "view-as-role" | "copy-role-id" | "delete-role"),
        }
    }
}

pub(super) unsafe fn append(leyline: &Leyline, out: usize, menu: Menu, details: MenuDetails) {
    let account = crate::api::state::account_generation();
    let mut ctx = extensions::LiveUiContext::default();
    if let Menu::Role(guild) = menu {
        ctx.guild_id = guild;
    }
    let target = menu.target();
    let items = select_menu_entries(extensions::all_entries(), target, MAX_INJECTED_ITEMS)
        .into_iter()
        .filter(|ext| entry_matches_context(&ext.meta, &ctx, None))
        .collect();
    let mut items = rendered_entries(target, &ctx, items, &details);
    let registered = items.len();
    // SAFETY: the caller verified the same row stride, builder and grow helper.
    unsafe { additions(leyline, out, menu, &details, &mut items) };
    if matches!(menu, Menu::Expression | Menu::Role(_)) {
        // Neither native menu supplies a submenu builder.
        items.retain(|ext| ext.meta["disabled"] != true && ext.meta["children"].as_array().is_none_or(Vec::is_empty));
    }
    if account != crate::api::state::account_generation() {
        return;
    }
    if matches!(menu, Menu::Folder) {
        remember_folder_submenus(&details, &items[registered..]);
    }
    *LAST_MENU_CONTEXT.lock().unwrap_or_else(|err| err.into_inner()) = Some((ctx, details));
    append_leyline_items(leyline, out, target, items);
}

// Phoenix asks for a folder's submenu later, after the patch handler
// returned. Keep only admitted patch rows with children, replacing the
// previous folder even when this opening has no rows. Registered rows
// already have their own render answers in OPENINGS.
fn remember_folder_submenus(details: &MenuDetails, added: &[extensions::ExtensionEntry]) {
    let target = Menu::Folder.target();
    let mut patches = PATCH_OPENINGS.lock().unwrap_or_else(|err| err.into_inner());
    let rows: Vec<_> = added
        .iter()
        .filter(|item| {
            item.meta["children"]
                .as_array()
                .is_some_and(|children| !children.is_empty())
        })
        .map(|item| &item.meta)
        .collect();
    if rows.is_empty() {
        if let Some(openings) = patches.as_mut() {
            openings.remove(target);
        }
        return;
    }
    patches.get_or_insert_with(HashMap::new).insert(
        target.into(),
        Opening {
            ctx: [0; 4],
            details: details.clone(),
            seen: Instant::now(),
            answers: json!({"children":[rows]}),
        },
    );
}

#[test]
fn folder_menu_submenus_follow_the_open_folder_and_each_patch_owner() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    clear_account();
    let details = |id| MenuDetails {
        subject: Some(("folderId", id)),
        ..MenuDetails::default()
    };
    let select = |id| {
        *LAST_MENU_CONTEXT.lock().unwrap() = Some((extensions::LiveUiContext::default(), details(id)));
    };
    let target = Menu::Folder.target();
    let groups = json!([[
        {"owner":"Settings","id":"notifications","label":"Settings","children":[
            {"id":"levels","label":"Levels","children":[{"id":"all","label":"All","radio":true,"checked":true}]},
            {"type":"separator"},
            {"id":"suppress","label":"Suppress","checked":false}
        ]},
        {"owner":"Other","id":"notifications","label":"Settings","children":[{"id":"sound","label":"Sound"}]}
    ]]);
    let mut items = Vec::new();
    collect_additions(target, &groups, &mut items);
    let children = |owner: &str, path: &str| {
        let act = SubmenuAction {
            #[cfg(all(windows, target_arch = "x86_64"))]
            attachment: None,
            target: target.into(),
            owner: owner.into(),
            id: "notifications".into(),
            path: path.into(),
            depth: u8::from(!path.is_empty()),
        };
        let mut children = Vec::new();
        submenu_rows(&act, |row| {
            children.push(row.map(|row| row.id.to_owned()).unwrap_or_default())
        });
        children
    };
    let folder = (-7_i64) as u64;
    remember_folder_submenus(&details(folder), &items);
    select(folder);
    assert_eq!(children("Settings", ""), ["levels", "", "suppress"]);
    assert_eq!(children("Settings", "levels"), ["all"]);
    select(8);
    assert!(children("Settings", "").is_empty());
    select(folder);
    clear_owner("Settings");
    assert!(children("Settings", "levels").is_empty());
    assert_eq!(children("Other", ""), ["sound"]);
    remember_folder_submenus(&details(folder), &[]);
    assert!(children("Other", "").is_empty());
    remember_folder_submenus(&details(folder), &items);
    clear_account();
    select(folder);
    assert!(children("Settings", "").is_empty());
    clear_account();
}

pub(super) fn collect_additions(target: &str, groups: &serde_json::Value, items: &mut Vec<extensions::ExtensionEntry>) {
    for group in groups
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_array)
    {
        let mut first = true;
        for row in group {
            if items.len() >= MAX_INJECTED_ITEMS {
                return;
            }
            if row.get("native").is_some() {
                continue;
            }
            let (Some(owner), Some(id), Some(label)) =
                (row["owner"].as_str(), row["id"].as_str(), row["label"].as_str())
            else {
                continue;
            };
            if owner.is_empty()
                || id.is_empty()
                || label.trim().is_empty()
                || items.iter().any(|ext| ext.owner == owner && ext.id == id)
            {
                continue;
            }
            let mut meta = row.clone();
            if first {
                meta["separatorBefore"] = json!(true);
                first = false;
            }
            items.push(extensions::ExtensionEntry {
                slot: "context_menu".into(),
                target: target.into(),
                id: id.into(),
                owner: owner.into(),
                meta,
                hidden: false,
            });
        }
    }
}

unsafe fn additions(
    leyline: &Leyline,
    out: usize,
    menu: Menu,
    details: &MenuDetails,
    items: &mut Vec<extensions::ExtensionEntry>,
) {
    if !gateway::has_before(PATCH_EVENT) || items.len() >= MAX_INJECTED_ITEMS {
        return;
    }
    let Some([id, label]) = leyline_fields(leyline) else {
        return;
    };
    // SAFETY: the builder finished its native Vec. Read its rows before
    // appending anything, so no pointer survives a possible reallocation.
    let rows = unsafe { &*(out as *const RawVecMenuEntry) };
    if rows.ptr.is_null() || rows.len > rows.cap || rows.len > 128 {
        return;
    }
    let mut groups = vec![Vec::new()];
    for index in 0..rows.len {
        // SAFETY: locate verified the same element size and grow_one as
        // the existing Leyline guild menu. A separator has no strings.
        let row = unsafe { rows.ptr.add(index * leyline.size) };
        let tag = unsafe { row.cast::<u64>().read_unaligned() };
        if tag == 4 {
            groups.push(Vec::new());
            continue;
        }
        if tag != u64::MAX {
            continue;
        }
        // SAFETY: the short string IDs use the inline SharedString form.
        // Only read a label after verifying a stock action ID.
        let start = unsafe { row.add(id) };
        let len = unsafe { start.read() } as usize;
        if len == 0 || len >= size_of::<SharedString>() {
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(start.add(1), len) };
        let Ok(id) = std::str::from_utf8(bytes) else { continue };
        if !menu.owns(id) {
            continue;
        }
        let label = unsafe { read_shared_string(row.add(label)) };
        groups
            .last_mut()
            .unwrap()
            .push(json!({"native":index, "id":id, "label":label}));
    }
    let target = menu.target();
    let mut navs = vec![target];
    navs.extend(nav_ids(target));
    let mut payload = json!({"navId":target,"navIds":navs,"children":groups});
    if let Menu::Role(guild) = menu {
        payload["guildId"] = json!(guild.to_string());
    }
    details.add_to(&mut payload);
    if let Some(Verdict::Replace(answer)) = gateway::local(PATCH_EVENT, payload.to_string())
        && let Ok(result) = serde_json::from_str::<serde_json::Value>(&answer)
    {
        // Phoenix owns the existing actions, including the Move submenu.
        // Only append new bounded rows and leave those native owners intact.
        collect_additions(target, &result["children"], items);
    }
}
