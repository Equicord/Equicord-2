//! The virtual rail indexes one ordered row vector. Its folder records
//! include all guilds even while collapsed or outside the visible viewport.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};
use serde_json::{Value, json};

use super::{Image, RAIL_ITEM, Rail};
use crate::api::state;
use crate::plugin_api::extensions::{self, ExtensionEntry};
use crate::utils::image::Callees;

#[derive(Clone, Copy)]
struct Model {
    items: usize,
    kind: u32,
    records: usize,
    stride: usize,
    id: usize,
    guild: usize,
}

static MODEL: OnceLock<Model> = OnceLock::new();
static CURRENT: RwLock<Option<Snapshot>> = RwLock::new(None);

#[derive(Default)]
struct Snapshot {
    account: u64,
    folders: Vec<Folder>,
    colors: HashMap<u64, Option<u32>>,
    seen: Vec<bool>,
}

#[derive(Default)]
struct Folder {
    index: usize,
    id: Option<i64>,
    guilds: Vec<u64>,
    name: Option<String>,
    color: Option<u32>,
}

impl Folder {
    fn value(&self) -> Value {
        let mut row = json!({"guildIds": self.guilds.iter().map(u64::to_string).collect::<Vec<_>>()});
        if let Some(id) = self.id {
            row["folderId"] = json!(id.to_string());
        }
        if let Some(name) = &self.name {
            row["name"] = json!(name);
        }
        if let Some(color) = self.color {
            row["color"] = json!(color);
        }
        row
    }
}

fn read<T: Default>(get: impl FnOnce(&Snapshot) -> T) -> T {
    let guard = CURRENT.read().unwrap_or_else(|e| e.into_inner());
    guard
        .as_ref()
        .filter(|snapshot| snapshot.account == state::account_generation())
        .map(get)
        .unwrap_or_default()
}

pub(crate) fn guild_folders() -> Value {
    read(|snapshot| Value::Array(snapshot.folders.iter().map(Folder::value).collect()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuildLocation {
    Ungrouped,
    Folder(u64),
}

fn location(rows: &[Folder], guild: u64) -> Option<GuildLocation> {
    let mut matches = rows.iter().filter(|row| row.guilds.contains(&guild));
    let row = matches.next().filter(|_| matches.next().is_none())?;
    Some(
        row.id
            .map_or(GuildLocation::Ungrouped, |id| GuildLocation::Folder(id as u64)),
    )
}

pub(crate) fn guild_location(guild: u64) -> Option<GuildLocation> {
    read(|snapshot| location(&snapshot.folders, guild))
}

pub(super) struct SidebarRow {
    pub(super) id: u64,
    pub(super) members: Vec<usize>,
}

pub(super) unsafe fn sidebar_rows(rail: usize, expanded: impl Fn(u64) -> bool) -> Vec<SidebarRow> {
    let Some(model) = MODEL.get() else { return Vec::new() };
    // SAFETY: the rail render still holds all guild Arcs. The result may
    // only be used to build native children before the render returns.
    unsafe { model.sidebar_rows(rail as *const u8, expanded) }
}

#[derive(Default)]
struct Hidden {
    guilds: HashSet<u64>,
    folders: HashSet<u64>,
}

// Both columns use the same requests, independently of which plugin
// contributed each one. Rebuild at most once after a burst of updates.
static HIDDEN: Mutex<Option<Arc<Hidden>>> = Mutex::new(None);

pub(super) fn invalidate_visibility() {
    *HIDDEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn hidden() -> Arc<Hidden> {
    let mut rules = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
    rules
        .get_or_insert_with(|| {
            let [entries] = extensions::visible_matching([super::SLOT], |entry| {
                entry.meta["position"] == "guild" && entry.meta["hideGuild"] == true
                    || entry.meta["position"] == "folder" && entry.meta["hideFolder"] == true
            });
            let mut hidden = Hidden::default();
            for entry in entries {
                if entry.meta["position"] == "folder" {
                    if let Ok(id) = entry.target.parse::<i64>() {
                        hidden.folders.insert(id as u64);
                    }
                } else if let Ok(id) = entry.target.parse() {
                    hidden.guilds.insert(id);
                }
            }
            Arc::new(hidden)
        })
        .clone()
}

impl Hidden {
    fn hides(&self, folder: &Folder) -> bool {
        folder.id.is_some_and(|id| self.folders.contains(&(id as u64)))
            || !folder.guilds.is_empty() && folder.guilds.iter().all(|id| self.guilds.contains(id))
    }
}

pub(crate) unsafe fn hide_folder(id: u64, item: *const u8) -> bool {
    if !extensions::has_visible_slot(super::SLOT) {
        return false;
    }
    let hidden = hidden();
    if hidden.folders.contains(&id) {
        return true;
    }
    let Some(model) = MODEL.get().filter(|_| !hidden.guilds.is_empty()) else {
        return false;
    };
    // SAFETY: the renderer still owns its cloned folder record. The last
    // rail snapshot alone could miss members that arrived since its draw.
    unsafe { model.all_hidden(id, item, &hidden) }
}

pub(crate) fn has_folder(id: u64) -> bool {
    read(|snapshot| snapshot.colors.contains_key(&id))
}

pub(crate) fn folder_color(id: u64) -> Option<u32> {
    read(|snapshot| snapshot.colors.get(&id).copied().flatten())
}

pub(crate) fn folder_entries(id: u64) -> Vec<ExtensionEntry> {
    if !extensions::has_visible_slot(super::SLOT) || !has_folder(id) {
        return Vec::new();
    }
    let key = (id as i64).to_string();
    let [mut entries] = extensions::visible_matching([super::SLOT], |entry| {
        entry.meta["position"] == "folder" && entry.target == key
    });
    entries.sort_by(super::by_priority);
    entries
}

pub(super) fn clickable_entries(target: &str) -> Option<Vec<ExtensionEntry>> {
    let folder_id = target.parse::<i64>().ok()?;
    let hidden = hidden();
    if read(|snapshot| {
        snapshot
            .folders
            .iter()
            .any(|folder| folder.id == Some(folder_id) && hidden.hides(folder))
    }) {
        return None;
    }
    Some(folder_entries(folder_id as u64))
}

pub(crate) fn clear_folders() {
    let previous = CURRENT.write().unwrap_or_else(|e| e.into_inner()).take();
    if previous.is_some() {
        notify_changed();
    }
}

fn notify_changed() {
    const EVENT: &str = "equicord:guild-folders-changed";
    // Read the current account's records at delivery. A queued event must
    // never carry a previous account's folder names or membership.
    if crate::api::gateway::has_after(EVENT) {
        crate::bridge::dispatch_event(EVENT, json!({}));
    }
}

pub(super) fn code(image: &Image, function: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(function)?;
    Some(
        Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

const WORD: usize = size_of::<usize>();
const NAME: usize = 3 * WORD;
const COLOR: usize = NAME + 3 * WORD;

fn verifies_record(image: &Image, clone: usize, render: usize, id: usize, guild: usize) -> Option<()> {
    let copy = code(image, clone)?;
    // The standalone variant keeps a single Arc in the second word. The
    // other variant clones a Vec<Arc<_>> and an optional owned string.
    let single = copy.windows(2).any(|pair| {
        let [load, retain] = pair else { return false };
        load.code() == Code::Mov_r64_rm64
            && load.memory_displacement64() == WORD as u64
            && retain.mnemonic() == Mnemonic::Inc
            && retain.has_lock_prefix()
            && retain.memory_base() == load.op0_register()
    });
    let name = copy.windows(4).any(|part| {
        let [cmp, absent, pass, _] = part else { return false };
        cmp.code() == Code::Cmp_rm64_imm8
            && cmp.immediate8to64() == -1
            && cmp.memory_displacement64() == NAME as u64
            && absent.mnemonic() == Mnemonic::Je
            && pass.mnemonic() == Mnemonic::Lea
            && pass.memory_base() == cmp.memory_base()
            && pass.memory_displacement64() == NAME as u64
    });
    if !single || !name || id != COLOR + WORD {
        return None;
    }
    let body = code(image, render)?;
    let fields = body.windows(2).any(|ops| {
        ops.iter().zip([COLOR, COLOR + 4]).all(|(op, offset)| {
            op.code() == Code::Mov_r32_rm32
                && op.memory_base() == Register::RDX
                && op.memory_displacement64() == offset as u64
        })
    });
    // The renderer searches the vector of guild Arcs for the selected
    // guild. Its offset must match the guild tile's field plus the Arc header.
    let selected = body.windows(2).any(|ops| {
        let [arc, cmp] = ops else { return false };
        arc.code() == Code::Mov_r64_rm64
            && arc.memory_index() != Register::None
            && cmp.mnemonic() == Mnemonic::Cmp
            && cmp.memory_base() == arc.op0_register()
            && cmp.memory_displacement64() == guild as u64
    });
    (fields && selected).then_some(())
}

fn locate(image: &Image, rail: Rail, cases: &[usize], guild: usize) -> Result<Model, String> {
    let (render, id) = crate::patches::custom_folder_icons::folder_layout(image)?;
    let renderer = super::only_loader(image, b"rail-home")?;
    if !image.callees(renderer, Callees::CALLS).contains(&render) || guild == 0 {
        return Err("folder item renderer missing".into());
    }
    let guild = guild + 2 * WORD;
    let body = code(image, renderer).ok_or("rail switch missing")?;
    let mut matches = cases.iter().enumerate().filter_map(|(kind, case)| {
        let target = body.iter().position(|i| i.ip() as usize == *case)?;
        let [slot, index, scale, base, _, count, check, ..] = body.get(target..)? else {
            return None;
        };
        if slot.code() != Code::Mov_r64_rm64
            || index.mnemonic() != Mnemonic::Lea
            || index.memory_base() != slot.op0_register()
            || index.memory_index() != slot.op0_register()
            || scale.code() != Code::Shl_rm64_imm8
            || scale.op0_register() != index.op0_register()
            || base.mnemonic() != Mnemonic::Add
            || base.op0_register() != index.op0_register()
            || count.mnemonic() != Mnemonic::Cmp
            || count.op0_register() != slot.op0_register()
            || count.memory_base() != base.memory_base()
            || count.memory_displacement64() != base.memory_displacement64() + WORD as u64
            || check.mnemonic() != Mnemonic::Cmovb
            || check.op0_register() != Register::RDX
            || check.op1_register() != index.op0_register()
        {
            return None;
        }
        let stride = (1 + index.memory_index_scale() as usize).checked_shl(scale.immediate8().into())?;
        let records = base.memory_displacement64() as usize;
        if records != rail.items + 3 * WORD || stride != id + 2 * WORD {
            return None;
        }
        let clone = body
            .iter()
            .find(|op| op.ip() > check.ip() && op.is_call_near())?
            .near_branch_target() as usize;
        verifies_record(image, clone, render, id, guild)?;
        Some(Model {
            items: rail.items,
            kind: kind as u32,
            records,
            stride,
            id,
            guild,
        })
    });
    matches
        .next()
        .filter(|_| matches.next().is_none())
        .ok_or_else(|| "rail folder record not unique".to_owned())
}

pub(super) fn prepare(image: &Image, rail: Rail, cases: &[usize], guild: usize) -> Result<(), String> {
    let layout = locate(image, rail, cases, guild)?;
    MODEL
        .set(layout)
        .map_err(|_| "rail folder reader already installed".into())
}

const LIMIT: usize = u16::MAX as usize;

unsafe fn pair(data: *const u8, offset: usize) -> Option<(*const u8, usize)> {
    // SAFETY: each checked vector has adjacent data and length words.
    let [ptr, len] = unsafe { data.add(offset).cast::<[usize; 2]>().read_unaligned() };
    (ptr != 0 && len <= LIMIT).then_some((ptr as *const u8, len))
}

impl Model {
    unsafe fn sidebar_rows(&self, rail: *const u8, expanded: impl Fn(u64) -> bool) -> Vec<SidebarRow> {
        let hidden = hidden();
        read(|snapshot| {
            let mut rows = Vec::new();
            for folder in &snapshot.folders {
                let Some(id) = folder.id.map(|id| id as u64) else {
                    continue;
                };
                if folder.guilds.is_empty() || hidden.hides(folder) || !expanded(id) {
                    continue;
                }
                // SAFETY: resolve the current slot again. Reordering Home
                // or a notification tile can move an otherwise unchanged
                // folder, and a different rail may have published a snapshot.
                let Some(members) = (unsafe { self.members(rail, folder, &hidden.guilds) }) else {
                    return Vec::new();
                };
                if !members.is_empty() {
                    rows.push(SidebarRow { id, members });
                }
            }
            rows
        })
    }

    unsafe fn members(&self, rail: *const u8, folder: &Folder, hidden: &HashSet<u64>) -> Option<Vec<usize>> {
        // SAFETY: same checked vectors and discriminant as snapshot().
        let (items, len) = unsafe { pair(rail, self.items)? };
        if folder.index >= len {
            return None;
        }
        let slot = unsafe { items.add(folder.index * RAIL_ITEM) };
        if unsafe { slot.cast::<u32>().read_unaligned() } != self.kind {
            return None;
        }
        let index = unsafe { slot.add(WORD).cast::<usize>().read_unaligned() };
        let (records, count) = unsafe { pair(rail, self.records)? };
        if index >= count {
            return None;
        }
        let record = unsafe { records.add(index * self.stride) };
        // SAFETY: the checked slot points at a live folder record.
        unsafe { self.visible_members(record, folder, hidden) }
    }

    unsafe fn all_hidden(&self, id: u64, record: *const u8, hidden: &Hidden) -> bool {
        read(|snapshot| {
            let Some(folder) = snapshot.folders.iter().find(|row| row.id == Some(id as i64)) else {
                return false;
            };
            // SAFETY: check every member against the current native record.
            hidden.hides(folder)
                && unsafe { self.visible_members(record, folder, &hidden.guilds) }
                    .is_some_and(|members| members.is_empty())
        })
    }

    unsafe fn visible_members(&self, record: *const u8, folder: &Folder, hidden: &HashSet<u64>) -> Option<Vec<usize>> {
        // SAFETY: both the retained record and its clone own a Vec of guild Arcs.
        let capacity = unsafe { record.cast::<usize>().read_unaligned() };
        if capacity == usize::MAX || unsafe { record.add(self.id).cast::<i64>().read_unaligned() } != folder.id? {
            return None;
        }
        let (members, count) = unsafe { pair(record, WORD)? };
        if count > capacity || count != folder.guilds.len() {
            return None;
        }
        let mut visible = Vec::with_capacity(if hidden.is_empty() { count } else { 0 });
        for (i, &guild) in folder.guilds.iter().enumerate() {
            let member = unsafe { members.add(i * WORD) };
            if unsafe { self.guild_id(member)? } != guild {
                return None;
            }
            if !hidden.contains(&guild) {
                visible.push(unsafe { member.cast::<usize>().read_unaligned() });
            }
        }
        Some(visible)
    }

    unsafe fn guild_id(&self, slot: *const u8) -> Option<u64> {
        // SAFETY: both the single guild variant and each folder member
        // own a live Arc for the duration of the rail render.
        let guild = unsafe { slot.cast::<*const u8>().read_unaligned() };
        if guild.is_null() {
            return None;
        }
        let id = unsafe { guild.add(self.guild).cast::<u64>().read_unaligned() };
        crate::plugin_api::extensions::is_snowflake(id).then_some(id)
    }

    unsafe fn copy_row(&self, record: *const u8, row: &mut Folder, budget: &mut usize) -> Option<bool> {
        // SAFETY: the item clone checks this discriminant before reading
        // either the single guild Arc or the owned folder fields.
        let capacity = unsafe { record.cast::<usize>().read_unaligned() };
        if capacity == usize::MAX {
            *budget = budget.checked_sub(1)?;
            let guild = unsafe { self.guild_id(record.add(WORD))? };
            if row.id.is_none() && row.guilds == [guild] {
                return Some(false);
            }
            row.guilds.clear();
            row.guilds.push(guild);
            row.id = None;
            row.name = None;
            row.color = None;
            return Some(true);
        }
        let id = unsafe { record.add(self.id).cast::<i64>().read_unaligned() };
        let (members, count) = unsafe { pair(record, WORD)? };
        if id == 0 || count > capacity {
            return None;
        }
        *budget = budget.checked_sub(count)?;
        let mut changed = row.id != Some(id) || row.guilds.len() != count;
        row.id = Some(id);
        row.guilds.resize(count, 0);
        for (i, slot) in row.guilds.iter_mut().enumerate() {
            let guild = unsafe { self.guild_id(members.add(i * WORD))? };
            changed |= *slot != guild;
            *slot = guild;
        }
        // The clone branches around an absent name before touching its
        // pointer or length. Copy only valid UTF-8 while the record is live.
        let capacity = unsafe { record.add(NAME).cast::<usize>().read_unaligned() };
        if capacity == usize::MAX {
            changed |= row.name.take().is_some();
        } else {
            let (text, len) = unsafe { pair(record, NAME + WORD)? };
            if len > capacity {
                return None;
            }
            let bytes = unsafe { std::slice::from_raw_parts(text, len) };
            let label = std::str::from_utf8(bytes).ok()?;
            if row.name.as_deref() != Some(label) {
                changed = true;
                let name = row.name.get_or_insert_default();
                name.clear();
                name.push_str(label);
            }
        }
        let color = match unsafe { record.add(COLOR).cast::<u32>().read_unaligned() } {
            0 => None,
            1 => Some(unsafe { record.add(COLOR + 4).cast::<u32>().read_unaligned() }).filter(|c| *c <= 0xffffff),
            _ => return None,
        };
        changed |= row.color != color;
        row.color = color;
        Some(changed)
    }

    unsafe fn snapshot(&self, rail: *const u8, out: &mut Snapshot) -> Option<bool> {
        if rail.is_null() {
            return None;
        }
        // SAFETY: rail() located the ordered slot vector. Each verified
        // folder case bounds-checks the slot's index into the record vector.
        let (items, len) = unsafe { pair(rail, self.items)? };
        let (records, count) = unsafe { pair(rail, self.records)? };
        if len == 0 || count > len {
            return None;
        }
        // A title or grouping can change in place. Reuse the last frame's
        // allocations, while reading the live values even for unchanged pointers.
        out.seen.clear();
        out.seen.resize(count, false);
        out.colors.clear();
        let mut changed = out.folders.len() != count;
        out.folders.resize_with(count, Folder::default);
        let mut rows = out.folders.iter_mut();
        let mut budget = LIMIT;
        for i in 0..len {
            let slot = unsafe { items.add(i * RAIL_ITEM) };
            if unsafe { slot.cast::<u32>().read_unaligned() } != self.kind {
                continue;
            }
            let index = unsafe { slot.add(WORD).cast::<usize>().read_unaligned() };
            if std::mem::replace(out.seen.get_mut(index)?, true) {
                return None;
            }
            let row = rows.next()?;
            row.index = i;
            changed |= unsafe { self.copy_row(records.add(index * self.stride), row, &mut budget)? };
            if let Some(id) = row.id
                && out.colors.insert(id as u64, row.color).is_some()
            {
                return None;
            }
        }
        rows.next().is_none().then_some(changed)
    }

    unsafe fn update(&self, rail: *const u8, account: u64, current: &mut Option<Snapshot>) -> bool {
        let ready = current.as_ref().is_some_and(|snapshot| snapshot.account == account);
        let snapshot = current.get_or_insert_default();
        snapshot.account = account;
        // SAFETY: the render still holds the model. No partially copied
        // records escape the write lock, including on an invalid frame.
        let Some(changed) = (unsafe { self.snapshot(rail, snapshot) }) else {
            *current = None;
            return ready;
        };
        !ready || changed
    }
}

pub(super) unsafe fn capture(rail: usize, account: u64) {
    let Some(model) = MODEL.get() else { return };
    let mut current = CURRENT.write().unwrap_or_else(|e| e.into_inner());
    if state::account_generation() != account {
        return;
    }
    // SAFETY: only owned IDs, colors and labels escape this render borrow.
    let changed = unsafe { model.update(rail as *const u8, account, &mut current) };
    drop(current);
    if changed {
        notify_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Index, Offset, Pins, Size};

    #[test]
    fn folder_rail_locates_ordered_folder_records() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let (rail, cases) = super::super::rail(&image).unwrap();
        let (_, guild) = super::super::guild_tile(&image).unwrap();
        let layout = locate(&image, rail, &cases, guild).unwrap();
        let mut pins = Pins::open(&image, "folder_rail");
        pins.pin("kind", Index(layout.kind as usize));
        pins.pin("records_offset", Offset(layout.records));
        pins.pin("record_size", Size(layout.stride));
        pins.pin("guild_arc_offset", Offset(layout.guild));
    }

    fn model() -> Model {
        Model {
            items: 0,
            records: 3 * WORD,
            kind: 9,
            stride: 9 * WORD,
            id: 7 * WORD,
            guild: 2 * WORD,
        }
    }

    fn update(items: &[[usize; 2]], records: &[[usize; 9]], account: u64, current: &mut Option<Snapshot>) -> bool {
        let rail = [
            items.as_ptr() as usize,
            items.len(),
            0,
            records.as_ptr() as usize,
            records.len(),
        ];
        // SAFETY: model() matches these live buffers. Guilds and names
        // are owned by each test for the duration of the call.
        unsafe { model().update(rail.as_ptr().cast(), account, current) }
    }

    fn project(items: &[[usize; 2]], records: &[[usize; 9]]) -> Option<Vec<Folder>> {
        let mut current = None;
        update(items, records, 1, &mut current);
        Some(current?.folders)
    }

    #[test]
    fn folder_rail_changes_follow_live_records_without_republishing_unchanged_draws() {
        let guilds = [[0usize, 0, 1 << 52], [0, 0, 1 << 55], [0, 0, 1 << 63]];
        let [a, b, c] = guilds.each_ref().map(|g| g.as_ptr() as usize);
        let mut members = [a, b];
        let mut title = *b"one";
        let mut records = [
            [
                members.len(),
                members.as_ptr() as usize,
                members.len(),
                title.len(),
                title.as_ptr() as usize,
                title.len(),
                0,
                (-5i64) as usize,
                0,
            ],
            [usize::MAX, c, 0, 0, 0, 0, 0, 0, 0],
        ];
        let mut current = None;
        let mut items = [[9, 0], [9, 1]];
        assert!(update(&items, &records, 1, &mut current));
        let storage = |snapshot: &Snapshot| {
            let row = &snapshot.folders[0];
            (
                snapshot.folders.as_ptr(),
                row.guilds.as_ptr(),
                row.name.as_ref().unwrap().as_ptr(),
            )
        };
        let before = storage(current.as_ref().unwrap());
        assert!(!update(&items, &records, 1, &mut current));
        assert_eq!(storage(current.as_ref().unwrap()), before);
        title.copy_from_slice(b"two");
        records[0][4] = title.as_ptr() as usize;
        assert!(update(&items, &records, 1, &mut current));
        assert!(!update(&items, &records, 1, &mut current));
        members.swap(0, 1);
        records[0][1] = members.as_ptr() as usize;
        assert!(update(&items, &records, 1, &mut current));
        assert_eq!(storage(current.as_ref().unwrap()), before);
        records[0][6] = 1; // Explicit black, previously no override.
        assert!(update(&items, &records, 1, &mut current));
        records[0][3] = usize::MAX;
        assert!(update(&items, &records, 1, &mut current));
        records[0][7] = 6;
        assert!(update(&items, &records, 1, &mut current));
        items.swap(0, 1);
        assert!(update(&items, &records, 1, &mut current));
        assert!(!update(&items, &records, 1, &mut current));
        assert!(update(&items, &records, 2, &mut current));
        assert!(update(&items[1..], &records[..1], 2, &mut current));
        assert!(update(&[], &records, 2, &mut current));
        assert!(current.is_none());
        assert!(!update(&[], &records, 2, &mut current));
        assert!(update(&[[1, 0]], &[], 2, &mut current));
        assert!(current.unwrap().folders.is_empty());
    }

    #[test]
    fn folder_rail_preserves_order_and_hidden_members_outside_the_viewport() {
        let guilds = [[0usize, 0, 1 << 52], [0, 0, 1 << 55], [0, 0, 1 << 63]];
        let [a, b, c] = guilds.each_ref().map(|g| g.as_ptr() as usize);
        let members = [b, c];
        let label = "テスト";
        let folder = [
            2,
            members.as_ptr() as usize,
            2,
            label.len(),
            label.as_ptr() as usize,
            label.len(),
            (0xff00 << 32) | 1,
            (-5i64) as usize,
            0,
        ];
        let single = [usize::MAX, a, 0, 0, 0, 0, 0, 0, 0];
        let empty = [0, members.as_ptr() as usize, 0, usize::MAX, 0, 0, 0, 6, 0];
        let rows = project(&[[1, 99], [9, 1], [9, 0], [3, 0], [9, 2]], &[single, folder, empty]).unwrap();
        assert_eq!(location(&rows, guilds[0][2] as u64), Some(GuildLocation::Ungrouped));
        for guild in &guilds[1..] {
            assert_eq!(
                location(&rows, guild[2] as u64),
                Some(GuildLocation::Folder((-5i64) as u64))
            );
        }
        assert_eq!(location(&rows, 123), None);
        let overlap = project(&[[9, 0], [9, 1]], &[single, single]).unwrap();
        assert_eq!(location(&overlap, guilds[0][2] as u64), None);
        assert_eq!(
            rows.iter().map(Folder::value).collect::<Vec<_>>(),
            vec![
                json!({"guildIds": [guilds[1][2].to_string(), guilds[2][2].to_string()], "folderId": "-5", "name": label, "color": 0xff00}),
                json!({"guildIds": [guilds[0][2].to_string()]}),
                json!({"guildIds": [], "folderId": "6"})
            ]
        );
    }

    #[test]
    fn folder_sidebar_uses_live_rail_indices_and_omits_hidden_empty_and_ungrouped_rows() {
        let _home = crate::api::settings_model::tests::Home::new("folder-sidebar-projection");
        let guilds = [[0usize, 0, 1 << 52], [0, 0, 1 << 55], [0, 0, 1 << 63]];
        let [a, b, c] = guilds.each_ref().map(|g| g.as_ptr() as usize);
        let members = [a, b];
        let folder = [
            2,
            members.as_ptr() as usize,
            2,
            usize::MAX,
            0,
            0,
            0,
            (-5i64) as usize,
            0,
        ];
        let empty = [0, members.as_ptr() as usize, 0, usize::MAX, 0, 0, 0, 6, 0];
        let single = [usize::MAX, c, 0, 0, 0, 0, 0, 0, 0];
        let records = [single, empty, folder];
        let publish = |items: &[[usize; 2]]| {
            let mut current = CURRENT.write().unwrap();
            update(items, &records, state::account_generation(), &mut current)
        };
        let id = (-5i64) as u64;
        let rows = |items: &[[usize; 2]], open| {
            let rail = [
                items.as_ptr() as usize,
                items.len(),
                0,
                records.as_ptr() as usize,
                records.len(),
            ];
            // SAFETY: all synthetic records and guilds are still borrowed here.
            unsafe { model().sidebar_rows(rail.as_ptr().cast(), |_| open) }
                .into_iter()
                .map(|row| (row.id, row.members))
                .collect::<Vec<_>>()
        };
        let before = [[1, 0], [9, 1], [9, 2], [9, 0]];
        let after = [[1, 0], [9, 1], [3, 0], [9, 2], [9, 0]];
        assert!(publish(&before));
        assert_eq!(rows(&before, true), [(id, vec![a, b])]);
        assert!(rows(&before, false).is_empty());
        assert!(rows(&after, true).is_empty());
        // An unrelated tile moving in front of the folder changes only the
        // native row index. It must not fire a membership notification.
        assert!(!publish(&after));
        assert!(rows(&before, true).is_empty());
        assert_eq!(rows(&after, true), [(id, vec![a, b])]);
        let hidden_row = |id, record: &[usize; 9]| {
            // SAFETY: the checked records below reference the live fixture Arcs.
            unsafe { model().all_hidden(id, record.as_ptr().cast(), &hidden()) }
        };
        for (index, guild) in guilds[..2].iter().enumerate() {
            extensions::register(
                "Hidden",
                super::super::SLOT,
                &guild[2].to_string(),
                "hide",
                json!({"position":"guild","hideGuild":true}),
            )
            .unwrap();
            if index == 0 {
                assert!(!hidden_row(id, &folder));
                assert_eq!(rows(&after, true), [(id, vec![b])]);
            } else {
                assert!(hidden_row(id, &folder));
                assert!(!hidden_row(6, &empty));
                let mut partial = folder;
                partial[2] = 1;
                assert!(!hidden_row(id, &partial));
                let changed = [a, c];
                partial[2] = 2;
                partial[1] = changed.as_ptr() as usize;
                assert!(!hidden_row(id, &partial));
                assert!(rows(&after, true).is_empty());
            }
        }
        extensions::clear_owner("Hidden");
        assert!(!hidden_row(id, &folder));
        assert_eq!(rows(&after, true), [(id, vec![a, b])]);
        let meta = json!({"position":"folder","hideFolder":true});
        extensions::register("Other", super::super::SLOT, "-5", "hide", meta).unwrap();
        assert!(rows(&after, true).is_empty());
        assert_eq!(guild_folders()[1]["folderId"], "-5");
        assert_eq!(guild_folders()[1]["guildIds"].as_array().unwrap().len(), 2);
        extensions::clear_owner("Other");
        assert_eq!(rows(&after, true), [(id, vec![a, b])]);
        clear_folders();
        assert!(rows(&after, true).is_empty());
    }

    #[test]
    fn folder_rail_visibility_requires_signed_targets_and_follows_each_owner() {
        let _home = crate::api::settings_model::tests::Home::new("folder-visibility");
        let slot = super::super::SLOT;
        let meta = json!({"position":"folder","hideFolder":true});
        for invalid in ["", "0", "-0", "-05", "+5", "18446744073709551611"] {
            assert!(extensions::register("A", slot, invalid, "hide", meta.clone()).is_err());
        }
        assert!(extensions::register("A", slot, "-5", "hide", json!({"position":"guild","hideFolder":true})).is_err());
        for owner in ["A", "B"] {
            extensions::register(owner, slot, "-5", "hide", meta.clone()).unwrap();
        }
        let id = (-5i64) as u64;
        let folder = Folder {
            id: Some(-5),
            ..Folder::default()
        };
        assert!(hidden().hides(&folder));
        assert!(!hidden().folders.contains(&5));
        assert!(!extensions::update(
            "A",
            slot,
            "-5",
            "hide",
            json!({"position":"guild"})
        ));
        assert!(extensions::update("A", slot, "-5", "hide", json!({"hideFolder":false})));
        assert!(hidden().folders.contains(&id));
        extensions::set_hidden(slot, "B", "hide", true);
        assert!(!hidden().hides(&folder));
        extensions::set_hidden(slot, "B", "hide", false);
        assert!(hidden().hides(&folder));
        extensions::clear_owner("B");
        assert!(!hidden().hides(&folder));
        extensions::clear_owner("A");
    }

    #[test]
    fn folder_rail_rejects_duplicate_incomplete_or_stale_data() {
        let _home = crate::api::settings_model::tests::Home::new("folder-snapshot");
        let items = [[9, 0]];
        let empty = [0, items.as_ptr() as usize, 0, usize::MAX, 0, 0, 0, 6, 0];
        assert!(project(&[[9, 0], [9, 0]], &[empty, empty]).is_none());
        assert!(project(&items, &[empty, empty]).is_none());
        assert!(project(&[[9, 0], [9, 1]], &[empty, empty]).is_none());
        let mut invalid = empty;
        invalid[2] = 1;
        assert!(project(&items, &[invalid]).is_none());
        assert!(project(&[[9, 1]], &[empty]).is_none());
        assert!(project(&[], &[]).is_none());
        assert_eq!(project(&[[1, 0]], &[]).unwrap().len(), 0);
        clear_folders();
        assert!(guild_folders().is_null());
        *CURRENT.write().unwrap() = Some(Snapshot {
            account: state::account_generation().wrapping_add(1),
            folders: project(&items, &[empty]).unwrap(),
            colors: HashMap::from([(6, None)]),
            ..Snapshot::default()
        });
        assert!(guild_folders().is_null());
        assert!(!has_folder(6));
        clear_folders();
    }

    #[test]
    fn folder_rail_badges_require_current_signed_targets_and_live_owners() {
        use super::super::{badge_arg, badge_click};

        let _home = crate::api::settings_model::tests::Home::new("folder-badge-click");
        let account = state::account_generation();
        let slot = super::super::SLOT;
        let id = (-5i64) as u64;
        *CURRENT.write().unwrap() = Some(Snapshot {
            account,
            folders: vec![Folder {
                id: Some(-5),
                color: Some(0x123456),
                ..Folder::default()
            }],
            colors: HashMap::from([(id, Some(0x123456))]),
            ..Snapshot::default()
        });
        assert_eq!(folder_color(id), Some(0x123456));
        for (owner, target, priority) in [("One", "-5", 1), ("Two", "-5", 2), ("Unused", "-05", 3)] {
            extensions::register(
                owner,
                slot,
                target,
                "mark",
                json!({
                    "position": "folder", "badge": owner, "priority": priority, "clickable": true
                }),
            )
            .unwrap();
        }
        assert!(folder_entries(5).is_empty());
        assert_eq!(folder_entries(id).len(), 2);
        let entries = folder_entries(id);
        let two = badge_arg(&entries[0], account);
        let one = badge_arg(&entries[1], account);
        assert!(badge_click(&one).is_none());
        assert!(badge_click(&badge_arg(&entries[0], account.wrapping_add(1))).is_none());
        assert_eq!(
            badge_click(&two),
            Some(json!({
                    "slot": slot, "target": "-5", "folderId": "-5", "id": "mark", "owner": "Two"
            }))
        );
        extensions::register(
            "Hide",
            slot,
            "-5",
            "hide",
            json!({"position":"folder","hideFolder":true}),
        )
        .unwrap();
        assert!(badge_click(&two).is_none());
        extensions::clear_owner("Hide");
        assert!(badge_click(&two).is_some());
        extensions::clear_owner("Two");
        assert!(badge_click(&two).is_none());
        assert!(badge_click(&one).is_some());
        extensions::register(
            "Two",
            slot,
            "-5",
            "mark",
            json!({
                "position":"folder","badge":"Two","priority":2,"clickable":true
            }),
        )
        .unwrap();
        assert!(badge_click(&two).is_none());
        assert!(badge_click(&badge_arg(&folder_entries(id)[0], account)).is_some());
        extensions::clear_owner("Two");
        assert!(badge_click(&one).is_some());
        assert!(extensions::update("One", slot, "-5", "mark", json!({"disabled": true})));
        assert!(badge_click(&one).is_none());
        assert!(extensions::update(
            "One",
            slot,
            "-5",
            "mark",
            json!({"disabled": false})
        ));
        clear_folders();
        assert!(badge_click(&one).is_none());
        extensions::clear_owner("One");
        extensions::clear_owner("Unused");
    }
}
