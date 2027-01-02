// Observe the tray's own channel query. Only display metadata and staging
// keys leave this module. Native vectors stay on the UI thread.
pub(super) mod claims;
mod locate;
mod previews;
mod stickers;

pub(super) use stickers::Sticker;

use serde_json::{Value, json};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::OnceLock;

use super::{PANE_TYPE, PANES, owner, queue_window_edit, window_target};
use crate::patches::open_channel;
use crate::plugins::natives;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Attachment {
    id: u64,
    filename: String,
    spoiler: Option<bool>,
    dimensions: Option<[u32; 2]>,
}

impl Attachment {
    // Preview dimensions may arrive after staging. They are not part of
    // the upload query used to revalidate a removal or a deferred submit.
    pub(super) fn same_file(&self, other: &Self) -> bool {
        self.id == other.id && self.filename == other.filename && self.spoiler == other.spoiler
    }
}

#[cfg(test)]
pub(super) fn staged_file(id: u64, filename: &str, spoiler: bool) -> Attachment {
    Attachment {
        id,
        filename: filename.into(),
        spoiler: Some(spoiler),
        dimensions: None,
    }
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    stride: usize,
    id: usize,
    name: usize,
    spoiler: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Tray {
    site: usize,
    getter: usize,
    tile: usize,
    layout: Layout,
}

#[derive(Debug)]
pub(super) struct Removal {
    tray: Tray,
    method: usize,
    context: usize,
    client: usize,
    release: usize,
    tag: usize,
    channel: usize,
}

type Rows = [usize; 3];
type Get = extern "C-unwind" fn(*mut Rows, *mut c_void, u64) -> *mut Rows;
type Access = extern "C-unwind" fn(*mut c_void) -> *mut c_void;
type Release = extern "C-unwind" fn(*mut Rows);
type Remove = extern "C-unwind" fn(*mut c_void, u64, *mut c_void);

static TRAY: OnceLock<Tray> = OnceLock::new();
static REMOVE: OnceLock<Removal> = OnceLock::new();

struct Frame {
    channel: u64,
    files: Option<Vec<Attachment>>,
    sticker: Sticker,
}

thread_local! {
    static DRAW: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

pub(in crate::plugin_api) struct Draw(Option<Frame>);

pub(in crate::plugin_api) fn begin_draw(channel: u64) -> Draw {
    Draw(DRAW.replace(Some(Frame {
        channel,
        files: None,
        sticker: Sticker::Unknown,
    })))
}

impl Drop for Draw {
    fn drop(&mut self) {
        DRAW.replace(self.0.take());
    }
}

pub(super) fn observed(channel: u64) -> Option<Vec<Attachment>> {
    DRAW.with_borrow_mut(|frame| frame.as_mut().filter(|frame| frame.channel == channel)?.files.take())
}

pub(super) fn observed_sticker(channel: u64) -> Sticker {
    DRAW.with_borrow(|frame| {
        frame
            .as_ref()
            .filter(|frame| frame.channel == channel)
            .map_or(Sticker::Unknown, |frame| frame.sticker)
    })
}

fn filename(bytes: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(bytes).ok()?;
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':']) || name.chars().any(char::is_control) {
        return None;
    }
    Some(name.to_owned())
}

impl Layout {
    /// # Safety
    /// The native upload query owns the rows and their strings throughout this read.
    unsafe fn read(&self, [capacity, pointer, count]: Rows) -> Option<Vec<Attachment>> {
        if count > capacity || count > 100 || pointer == 0 {
            return None;
        }
        let mut files = Vec::with_capacity(count);
        for index in 0..count {
            // SAFETY: the filter walks this same vector with the verified stride.
            // The tile reads both fields before rendering its label and media.
            let (id, [ptr, len], spoiler) = unsafe {
                let row = (pointer as *const u8).add(index * self.stride);
                (
                    row.add(self.id).cast::<u64>().read_unaligned(),
                    row.add(self.name).cast::<[usize; 2]>().read_unaligned(),
                    self.spoiler.map(|offset| row.add(offset).read()),
                )
            };
            if spoiler.is_some_and(|flag| flag > 1) {
                return None;
            }
            if ptr == 0 || len == 0 || len > 4096 || files.iter().any(|file: &Attachment| file.id == id) {
                return None;
            }
            // SAFETY: ptr and len are the live tile name's borrowed string view.
            let name = filename(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) })?;
            files.push(Attachment {
                id,
                filename: name,
                spoiler: spoiler.map(|flag| flag != 0),
                dimensions: None,
            });
        }
        Some(files)
    }
}

extern "C-unwind" fn observe(out: *mut Rows, client: *mut c_void, channel: u64) -> *mut Rows {
    let tray = TRAY
        .get()
        .expect("the tray is initialized before its call is redirected");
    // SAFETY: tray() checked the channel query's three arguments.
    let get: Get = unsafe { std::mem::transmute(tray.getter) };
    let result = get(out, client, channel);
    let _ = std::panic::catch_unwind(|| {
        DRAW.with_borrow_mut(|frame| {
            if result == out
                && let Some(frame) = frame.as_mut().filter(|frame| frame.channel == channel)
            {
                // SAFETY: the native caller retains ownership until its filter consumes these rows.
                frame.files = unsafe { tray.layout.read(out.read_unaligned()) };
            }
        });
    });
    result
}

pub(super) fn removal() -> Option<&'static Removal> {
    REMOVE.get()
}

impl Removal {
    /// # Safety
    /// The live pane is borrowed on the GPUI thread.
    pub(super) unsafe fn channel(&self, pane: *const u8) -> Option<u64> {
        // SAFETY: the single-file action tests the channel variant before reading the id.
        unsafe {
            (pane.add(self.tag).cast::<u32>().read_unaligned() == 1)
                .then(|| pane.add(self.channel).cast::<u64>().read_unaligned())
        }
    }

    /// # Safety
    /// The GPUI update leases this pane and its Context on the app thread.
    pub(super) unsafe fn current(&self, pane: *mut c_void, cx: *mut c_void, channel: u64) -> Option<Vec<Attachment>> {
        let tray = &self.tray;
        // SAFETY: this GPUI update leases the pane until the query completes.
        if unsafe { self.channel(pane.cast()) } != Some(channel) {
            return None;
        }
        // SAFETY: removal() verifies these same accessor calls in the action and
        // the vector's destructor in the keyboard handler and composer.
        let context: Access = unsafe { std::mem::transmute(self.context) };
        let client: Access = unsafe { std::mem::transmute(self.client) };
        let get: Get = unsafe { std::mem::transmute(tray.getter) };
        let release: Release = unsafe { std::mem::transmute(self.release) };
        let mut rows = [0; 3];
        let result = get(&mut rows, client(context(cx)), channel);
        if result != &raw mut rows {
            return None;
        }
        // SAFETY: we own this initialized result until we pass it back to Phoenix.
        let current = unsafe { tray.layout.read(rows) };
        release(&mut rows);
        current
    }

    /// # Safety
    /// The GPUI update leases this pane and its Context on the app thread.
    unsafe fn run(&self, pane: *mut c_void, cx: *mut c_void, channel: u64, file: &Attachment, ticket: &claims::Ticket) {
        // SAFETY: keep the pane leased from query through removal.
        if unsafe { self.current(pane, cx, channel) }.is_some_and(|files| files.iter().any(|row| row.same_file(file)))
            && ticket.claim()
        {
            // SAFETY: the pane's action takes the staging key, not a position.
            let remove: Remove = unsafe { std::mem::transmute(self.method) };
            remove(pane, file.id, cx);
        }
    }
}

fn staging_id(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    text.parse::<u64>().ok().filter(|id| id.to_string() == text)
}

// The drawn tray row for one staging key or, for unload cleanup, one generated filename.
fn drawn_file(composer: super::Composer, pick: impl Fn(&Attachment) -> bool) -> Option<Attachment> {
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    panes
        .get(&composer.handle[0])
        .filter(|pane| pane.composer == composer)
        .and_then(|pane| pane.attachments.as_ref())
        .and_then(|files| files.iter().find(|file| pick(file)))
        .cloned()
}

fn queue_removal(
    composer: super::Composer,
    file: Attachment,
    owner: &str,
    scope: crate::api::RequestScope,
) -> Result<bool, String> {
    let Some(action) = REMOVE.get() else { return Ok(false) };
    let Some(ticket) = claims::Ticket::reserve(owner, composer, file.id, scope.clone()) else {
        return Ok(false);
    };
    super::staging::ledger::forget_file(composer.channel, &file.filename);
    queue_window_edit(composer, scope, move |app, _| {
        open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
            // SAFETY: update leases this pane and its own Context on the app thread.
            unsafe { action.run(pane, cx, composer.channel, &file, &ticket) };
        });
    })?;
    Ok(true)
}

fn remove(args: &Value, scope: crate::api::RequestScope) -> Result<Value, String> {
    let (Some(composer), Some(id)) = (window_target(args), staging_id(&args[1])) else {
        return Ok(json!(false));
    };
    let (Some(file), Some(owner)) = (drawn_file(composer, |file| file.id == id), args[2].as_str()) else {
        return Ok(json!(false));
    };
    Ok(json!(queue_removal(composer, file, owner, scope)?))
}

/// Remove a file a plugin generated when that plugin unloads. The request belongs to the
/// host, not the unloading plugin, so the plugin's own lease ending does not cancel it.
pub(super) fn remove_named(channel: u64, filename: &str) {
    let Some(composer) = owner::target(channel) else { return };
    let Some(file) = drawn_file(composer, |file| file.filename == filename) else {
        return;
    };
    if let Err(error) = queue_removal(composer, file, "equicord:unload", crate::api::RequestScope::account()) {
        crate::log(&format!("composer: could not remove a staged file on unload, {error}"));
    }
}

pub(super) fn describe(files: &[Attachment]) -> Value {
    files
        .iter()
        .map(|file| {
            let mut item = json!({ "id": file.id.to_string(), "filename": file.filename, "spoiler": file.spoiler });
            if let Some([width, height]) = file.dimensions {
                item["width"] = width.into();
                item["height"] = height.into();
            }
            item
        })
        .collect()
}

/// Tray rows with the staging ledger's view: `owned` for the calling plugin and any voice metadata.
pub(super) fn describe_for(owner: Option<&str>, channel: u64, files: &[Attachment]) -> Value {
    use super::staging::ledger;

    let names: Vec<_> = files.iter().map(|file| file.filename.as_str()).collect();
    ledger::settle(channel, &names);
    let mut described = describe(files);
    for (row, file) in described.as_array_mut().into_iter().flatten().zip(files) {
        let (owned, voice) = ledger::describe(owner.unwrap_or_default(), channel, &file.filename);
        row["owned"] = json!(owner.is_some() && owned);
        if let Some(voice) = voice {
            row["voice"] = voice;
        }
    }
    described
}

pub(super) fn install(image: &Image, composer: usize) -> Result<(), String> {
    let tray = locate::tray(image, composer)?;
    let removal = locate::removal(image, composer, &tray);
    let preview = previews::locate(image, &tray);
    replace_direct_call(image, tray.site, tray.getter, observe as *const () as usize, || {
        TRAY.set(tray).map_err(|_| "attachment tray already registered")
    })?;
    if let Err(error) = preview.and_then(|layout| layout.install(image)) {
        crate::log(&format!("composer: staged image dimensions unavailable, {error}"));
    }
    natives::register("getComposerAttachments", |args| {
        let Some(composer) = super::id(&args[0]).and_then(owner::target) else {
            return Ok(Value::Null);
        };
        let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(files) = panes
            .get(&composer.handle[0])
            .filter(|pane| pane.composer == composer)
            .and_then(|pane| pane.attachments.as_deref())
        else {
            return Ok(Value::Null);
        };
        // The bridge appends the calling plugin, so `owned` means that plugin staged the row.
        Ok(describe_for(args[1].as_str(), composer.channel, files))
    });
    match removal {
        Ok(action) if open_channel::update_entity().is_some() => {
            if let Err(error) = stickers::install(image, composer, &action) {
                crate::log(&format!("composer: pending sticker observation unavailable, {error}"));
            }
            REMOVE
                .set(action)
                .map_err(|_| "attachment removal already registered")?;
            natives::register_scoped("removeComposerAttachment", remove);
        }
        Err(error) => crate::log(&format!("composer: attachment removal unavailable, {error}")),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_files_accept_native_keys_and_hide_paths() {
        for id in [0, 1, 42, u64::MAX] {
            assert_eq!(staging_id(&json!(id.to_string())), Some(id));
        }
        for bad in [json!(1), json!("+1"), json!("01"), json!("18446744073709551616")] {
            assert_eq!(staging_id(&bad), None);
        }
        assert_eq!(filename("café.png".as_bytes()).as_deref(), Some("café.png"));
        for invalid in ["", "..", "/home/test.txt", r"C:\a.png", r"relative\a.png", "test\0.txt"] {
            assert_eq!(filename(invalid.as_bytes()), None);
        }
        assert_eq!(filename(&[0xff]), None);
    }

    #[test]
    fn sticker_selection_isolated_by_pane_and_draw() {
        let main = begin_draw(7);
        DRAW.with_borrow_mut(|frame| frame.as_mut().unwrap().sticker = Sticker::Selected(123));
        assert_eq!(observed_sticker(7), Sticker::Selected(123));
        {
            let _side = begin_draw(8);
            assert_eq!(observed_sticker(7), Sticker::Unknown);
            assert_eq!(observed_sticker(8), Sticker::Unknown);
            DRAW.with_borrow_mut(|frame| frame.as_mut().unwrap().sticker = Sticker::Empty);
            assert_eq!(observed_sticker(8), Sticker::Empty);
        }
        assert_eq!(observed_sticker(8), Sticker::Unknown);
        assert_eq!(observed_sticker(7), Sticker::Selected(123));
        drop(main);
        assert_eq!(observed_sticker(7), Sticker::Unknown);
    }

    #[test]
    fn staged_rows_are_unique_and_limited_to_their_own_draw() {
        let name = "file.png";
        let rows = [[4usize, name.as_ptr() as usize, name.len()]; 2];
        let layout = Layout {
            stride: size_of::<[usize; 3]>(),
            id: 0,
            name: 8,
            spoiler: None,
        };
        // SAFETY: both synthetic rows and the test filename outlive this closure.
        let read = |len| unsafe { layout.read([2, rows.as_ptr() as usize, len]) };
        assert_eq!(read(2), None);
        assert_eq!(read(3), None);
        assert_eq!(read(0), Some(vec![]));
        let outer = begin_draw(7);
        DRAW.with_borrow_mut(|frame| frame.as_mut().unwrap().files = read(1));
        {
            let _inner = begin_draw(8);
            assert_eq!(observed(7), None);
            assert_eq!(observed(8), None);
        }
        assert_eq!(observed(8), None);
        assert_eq!(
            observed(7),
            Some(vec![Attachment {
                id: 4,
                filename: name.into(),
                spoiler: None,
                dimensions: None,
            }])
        );
        drop(outer);
        assert_eq!(observed(7), None);
    }

    #[test]
    fn staged_spoiler_uses_the_native_flag_even_when_the_filename_does_not_change() {
        let name = "file.png";
        let read = |flag, spoiler| {
            let row = [4usize, name.as_ptr() as usize, name.len(), flag];
            let layout = Layout {
                stride: std::mem::size_of_val(&row),
                id: 0,
                name: 8,
                spoiler,
            };
            // SAFETY: the row contains a live name and an optional flag at the fourth word.
            unsafe { layout.read([1, row.as_ptr() as usize, 1]) }
        };
        let plain = read(0, Some(24)).unwrap();
        let hidden = read(1, Some(24)).unwrap();
        assert_ne!(plain, hidden);
        assert_eq!(describe(&plain)[0]["spoiler"], false);
        assert_eq!(describe(&hidden)[0], json!({"id":"4", "filename":name, "spoiler":true}));
        assert!(describe(&read(1, None).unwrap())[0]["spoiler"].is_null());
        assert!(read(2, Some(24)).is_none());
    }

    #[test]
    fn locates_staged_files_and_single_file_removal() {
        use crate::utils::pins::{Offset, Pins, Size};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let tray = locate::tray(&image, composer).unwrap();
        let action = locate::removal(&image, composer, &tray).unwrap();
        let mut pins = Pins::open(&image, "composer_attachments");
        pins.address("site", tray.site);
        pins.address("getter", tray.getter);
        pins.pin("row_size", Size(tray.layout.stride));
        pins.pin("id_offset", Offset(tray.layout.id));
        pins.pin("name_offset", Offset(tray.layout.name));
        pins.pin(
            "spoiler_offset",
            Offset(tray.layout.spoiler.expect("native spoiler badge")),
        );
        pins.address("remove", action.method);
        pins.address("context", action.context);
        pins.address("client", action.client);
        pins.address("release", action.release);
        pins.pin("pane_tag_offset", Offset(action.tag));
        pins.pin("pane_channel_offset", Offset(action.channel));
    }
}
