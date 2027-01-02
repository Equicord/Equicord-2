#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod cancel;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod lifecycle;
pub(crate) mod paste;

use core::ffi::c_void;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use serde_json::{Value as Json, json};

use super::locate::x86_entry;
use crate::api::local_net::base64_encode;
use crate::api::settings_model;
use crate::bridge::dispatch_account_event;
use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Image, Slots, Survivors};
use crate::utils::ops::{self, Addressing, Op, Target};

const MOST_EDITS: usize = 8;
const MOST_BYTES: usize = crate::plugin_api::audio_player::voice::FILE_LIMIT;

static BEGIN: AtomicUsize = AtomicUsize::new(0);
static RENDER: AtomicUsize = AtomicUsize::new(0);
static CHILD: AtomicUsize = AtomicUsize::new(0);
static PASTE: AtomicUsize = AtomicUsize::new(0);
static STATE_OFFSET: AtomicUsize = AtomicUsize::new(0);
static MESSAGE_OFFSET: AtomicUsize = AtomicUsize::new(0);
static EDITOR_OFFSET: AtomicUsize = AtomicUsize::new(0);
static DRAWN_EDITOR: AtomicU64 = AtomicU64::new(0);
static NEXT_EDIT: AtomicU64 = AtomicU64::new(1);
static EDITS: Mutex<Edits> = Mutex::new(Edits {
    places: [None; MOST_EDITS],
    next: 0,
});

#[derive(Clone, Copy, Debug, PartialEq)]
struct Edit {
    ticket: u64,
    account: u64,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pane: u64,
    channel: u64,
    message: u64,
    editor: u64,
}

struct Edits {
    places: [Option<Edit>; MOST_EDITS],
    next: usize,
}

impl Edits {
    fn remember(&mut self, edit: Edit) {
        let place = self
            .places
            .iter()
            .position(|place| place.is_some_and(|place| place.channel == edit.channel))
            .unwrap_or_else(|| {
                let next = self.next;
                self.next = (next + 1) % MOST_EDITS;
                next
            });
        self.places[place] = Some(edit);
    }

    fn of_editor(&self, editor: u64) -> Option<(usize, Edit)> {
        self.places
            .iter()
            .enumerate()
            .find_map(|(place, edit)| edit.filter(|edit| edit.editor == editor).map(|edit| (place, edit)))
    }

    fn find(&self, ticket: u64, account: u64) -> Option<Edit> {
        self.places
            .iter()
            .flatten()
            .find(|edit| edit.ticket == ticket && edit.account == account)
            .copied()
    }

    fn forget(&mut self, channel: u64) {
        for place in &mut self.places {
            if place.is_some_and(|edit| edit.channel == channel) {
                *place = None;
            }
        }
    }
}

type Begin = extern "C-unwind" fn(*const u8, u64, *mut c_void, *mut c_void);
type Child = unsafe extern "C-unwind" fn(*mut Div, *const [u64; 4]) -> Div;
type Paste = extern "C-unwind" fn(*mut c_void, *const [usize; 3], *const [u64; 5]);

pub(crate) fn clear_account() {
    let mut edits = EDITS.lock().unwrap_or_else(|err| err.into_inner());
    edits.places.fill(None);
    edits.next = 0;
    DRAWN_EDITOR.store(0, Ordering::Relaxed);
}

pub(crate) fn forget_channel(channel: u64) {
    EDITS.lock().unwrap_or_else(|err| err.into_inner()).forget(channel);
}

/// # Safety
/// The hook is installed and the caller borrows the live ChatPaneView.
unsafe fn active_editor(pane: *const u8, message: u64) -> Option<(u64, u64)> {
    // SAFETY: the locator reads these fields out of the pane's own save.
    unsafe {
        let state = pane
            .add(STATE_OFFSET.load(Ordering::Relaxed))
            .cast::<*const u8>()
            .read();
        if state.is_null() {
            return None;
        }
        let active = state.add(MESSAGE_OFFSET.load(Ordering::Relaxed)).cast::<u64>();
        let editor = active.add(1);
        if editor.cast::<u32>().read() == 0 || active.read() != message {
            return None;
        }
        Some((pane.add(8).cast::<u64>().read(), editor.read()))
    }
}

// The bounded slot can be reused by another message before the old control
// is dropped or a background file read completes. Its ticket never follows it.
fn current(ticket: u64) -> Option<Edit> {
    EDITS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .find(ticket, crate::api::state::account_generation())
}

fn can_check_edit() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        crate::plugin_api::composer::entity_lookup_ready() && crate::plugin_api::notifications::app_tasks_available()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        true
    }
}

fn while_editing(edit: Edit, run: impl FnOnce() + Send + 'static) {
    let checked = move || {
        if current(edit.ticket) == Some(edit) {
            run();
        }
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::plugin_api::{composer, notifications};
        if notifications::run_on_app(move |app| {
            if current(edit.ticket) != Some(edit) {
                return;
            }
            // SAFETY: the view id was captured from the ChatPaneView Context.
            // The app thread borrows it only while comparing the native edit.
            let active = unsafe {
                composer::inspect_entity(app, edit.pane, |pane| {
                    active_editor(pane, edit.message) == Some((edit.channel, edit.editor))
                })
            };
            if active {
                checked();
            }
        }) {
            notifications::wake();
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    checked();
}

/// # Safety
/// The hook must be installed and the live pane, window and pane Context leased on the app thread.
pub(crate) unsafe extern "C-unwind" fn begin_edit(pane: *const u8, message: u64, window: *mut c_void, cx: *mut c_void) {
    let account = crate::api::state::account_generation();
    // SAFETY: set before the entry is patched.
    let original: Begin = unsafe { std::mem::transmute(BEGIN.load(Ordering::Acquire)) };
    original(pane, message, window, cx);
    // SAFETY: the pane outlives the call.
    let Some((channel, editor)) = (unsafe { active_editor(pane, message) }) else {
        return;
    };
    let mut edits = EDITS.lock().unwrap_or_else(|err| err.into_inner());
    if crate::api::state::account_generation() != account {
        return;
    }
    let edit = Edit {
        ticket: NEXT_EDIT.fetch_add(1, Ordering::Relaxed),
        account,
        #[cfg(all(windows, target_arch = "x86_64"))]
        // SAFETY: the edit action's Context begins with App followed by the pane's entity id.
        pane: unsafe { cx.cast::<u64>().add(1).read_unaligned() },
        channel,
        message,
        editor,
    };
    edits.remember(edit);
    drop(edits);
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::plugin_api::composer::entered_edit(channel, edit.pane);
    dispatch_account_event(
        "equicord:message-edit",
        json!({ "channelId": channel.to_string(), "messageId": message.to_string() }),
        edit.account,
    );
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn render_entry(out: usize, field: *const u8, window: usize, cx: usize) -> usize {
    // SAFETY: Phoenix lends the field it renders, and the locator reads the editor's place out of the render.
    let editor = unsafe { field.add(EDITOR_OFFSET.load(Ordering::Relaxed)).cast::<u64>().read() };
    DRAWN_EDITOR.store(editor, Ordering::Relaxed);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, *const u8, usize, usize) -> usize =
        unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    original(out, field, window, cx)
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    #[link_name = "eq_edit_field_entry"]
    fn render_entry();
}

#[cfg(all(target_arch = "aarch64", not(target_os = "macos")))]
core::arch::global_asm!(
    ".globl eq_edit_field_entry",
    ".p2align 2",
    "eq_edit_field_entry:",
    "    adrp x16, {offset}",
    "    ldr x16, [x16, :lo12:{offset}]",
    "    ldr x16, [x0, x16]",
    "    adrp x17, {editor}",
    "    str x16, [x17, :lo12:{editor}]",
    "    adrp x16, {tramp}",
    "    ldr x16, [x16, :lo12:{tramp}]",
    "    br x16",
    offset = sym EDITOR_OFFSET,
    editor = sym DRAWN_EDITOR,
    tramp = sym RENDER,
);

#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
core::arch::global_asm!(
    ".globl _eq_edit_field_entry",
    ".p2align 2",
    "_eq_edit_field_entry:",
    "    adrp x16, {offset}@PAGE",
    "    ldr x16, [x16, {offset}@PAGEOFF]",
    "    ldr x16, [x0, x16]",
    "    adrp x17, {editor}@PAGE",
    "    str x16, [x17, {editor}@PAGEOFF]",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    br x16",
    offset = sym EDITOR_OFFSET,
    editor = sym DRAWN_EDITOR,
    tramp = sym RENDER,
);

fn clicked(arg: &str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(ticket), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let Some(edit) = ticket.parse().ok().and_then(current) else {
        return;
    };
    let mut payload = json!({
        "slot": "chat_button",
        "owner": owner,
        "id": id,
        "channelId": edit.channel.to_string(),
        "messageId": edit.message.to_string(),
    });
    extensions::add_click_modifiers(&mut payload);
    while_editing(edit, move || {
        if extensions::visible_for_slot("chat_button").iter().any(|entry| {
            payload["owner"] == entry.owner && payload["id"] == entry.id && shown_for(&entry.meta, edit.message)
        }) {
            dispatch_account_event("equicord:extension-click", payload, edit.account);
        }
    });
}

fn shown_for(meta: &Json, message: u64) -> bool {
    meta["chat"] == "edit"
        && meta["messageIds"].as_array().is_none_or(|ids| {
            ids.iter()
                .any(|id| id.as_str().and_then(|id| id.parse().ok()) == Some(message))
        })
}

unsafe extern "C-unwind" fn child_detour(parent: *mut Div, emoji: *const [u64; 4]) -> Div {
    // SAFETY: set before the call is replaced.
    let original: Child = unsafe { std::mem::transmute(CHILD.load(Ordering::Acquire)) };
    let edit = EDITS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .of_editor(DRAWN_EDITOR.load(Ordering::Relaxed));
    if let Some((place, edit)) = edit
        && gpui::is_ready()
        && can_check_edit()
    {
        let g = Gpui;
        for entry in extensions::visible_for_slot("chat_button") {
            if !shown_for(&entry.meta, edit.message) {
                continue;
            }
            let Some(icon) = g.valid_icon(&entry.meta) else {
                continue;
            };
            let Ok(id) = gpui::interned(&format!("{place}\x1f{}\x1f{}", entry.owner, entry.id)) else {
                continue;
            };
            let arg = format!("{}\x1f{}\x1f{}", edit.ticket, entry.owner, entry.id);
            let tooltip = entry.meta["tooltip"].as_str().unwrap_or(&entry.id);
            let (color, hover, bg) = Gpui::bar_icon_colors(&entry.meta, false);
            let glyph = g.hover_icon(icon, 18.0, color, hover);
            let button = g.slot_glyph_button_owned(id, &arg, tooltip, glyph, 32.0, 4.0, bg, clicked);
            // SAFETY: the call still owns its initialized parent.
            unsafe { parent.write(g.child(parent.read(), button)) };
        }
    }
    // SAFETY: the arguments are the replaced call's own.
    unsafe { original(parent, emoji) }
}

#[derive(Debug, PartialEq)]
enum Pasted {
    Image(Vec<u8>),
    File(PathBuf),
}

const ENTRY_WORDS: usize = if cfg!(windows) { 10 } else { 9 };
const PATH_WORDS: usize = if cfg!(windows) { 4 } else { 3 };

/// # Safety
/// `item` is a live GPUI `ClipboardItem` with the entry layout `locate` checks.
unsafe fn pasted(item: *const [usize; 3], mut remaining: usize) -> std::io::Result<Vec<Pasted>> {
    let mut files = Vec::new();
    // SAFETY: see above.
    let [_, entries, count] = unsafe { *item };
    for index in 0..count {
        // SAFETY: the vector holds `count` entries of `ENTRY_WORDS` words.
        let entry = unsafe { &*(entries as *const [usize; ENTRY_WORDS]).add(index) };
        let (image, paths) = if cfg!(windows) {
            (entry[0] == 1, entry[0] > 1)
        } else {
            (entry[0] == 1 << 63, entry[0] == 1 << 63 | 1)
        };
        if image {
            remaining = remaining.checked_sub(entry[3]).ok_or_else(too_large)?;
            // SAFETY: an image entry starts with its bytes as a Vec<u8>.
            files.push(Pasted::Image(
                unsafe { std::slice::from_raw_parts(entry[2] as *const u8, entry[3]) }.to_vec(),
            ));
        } else if paths {
            let inline = entry[1 + 2 * PATH_WORDS];
            let (list, len) = if inline <= 2 {
                (entry[1..].as_ptr(), inline)
            } else {
                (entry[1] as *const usize, entry[2])
            };
            for path in 0..len {
                // SAFETY: a SmallVec<[PathBuf; 2]> keeps up to two paths in place and more behind a pointer.
                let bytes = unsafe {
                    let path = list.add(path * PATH_WORDS);
                    std::slice::from_raw_parts(*path.add(1) as *const u8, *path.add(2))
                };
                if let Ok(path) = std::str::from_utf8(bytes) {
                    files.push(Pasted::File(path.into()));
                }
            }
        }
    }
    Ok(files)
}

fn too_large() -> std::io::Error {
    std::io::Error::other("The files are too large to add.")
}

fn image_name(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xff, 0xd8, 0xff, ..] => "image.jpg",
        [b'G', b'I', b'F', b'8', ..] => "image.gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image.webp",
        [b'I', b'I', 0x2a, 0, ..] | [b'M', b'M', 0, 0x2a, ..] => "image.tiff",
        _ => "image.png",
    }
}

// Recheck consent while reading an individual file. A filesystem read
// already in progress may complete, but no next chunk is read after expiry.
fn read_file(mut file: impl Read, limit: usize, active: impl Fn() -> bool) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while active() {
        let next = (limit + 1 - bytes.len()).min(256 << 10);
        let read = file.by_ref().take(next as u64).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(too_large());
        }
        if read < next {
            return Ok(bytes);
        }
    }
    Err(std::io::Error::other("Edit expired."))
}

fn read(files: Vec<Pasted>, active: impl Fn() -> bool) -> std::io::Result<Vec<Json>> {
    use std::io::{Cursor, Error};

    let mut remaining = MOST_BYTES;
    let mut result = Vec::new();
    for file in files {
        if !active() {
            return Err(Error::other("Edit expired."));
        }
        let (name, bytes) = match file {
            Pasted::Image(bytes) if bytes.starts_with(b"BM") => {
                let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Bmp);
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(8192);
                limits.max_image_height = Some(8192);
                limits.max_alloc = Some(MOST_BYTES as u64);
                reader.limits(limits);
                let mut png = Vec::new();
                reader
                    .decode()
                    .and_then(|image| image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png))
                    .map_err(|_| Error::other("The image could not be read."))?;
                ("image.png".to_owned(), png)
            }
            Pasted::Image(bytes) => (image_name(&bytes).to_owned(), bytes),
            Pasted::File(path) => {
                let file = std::fs::File::open(&path)?;
                if file.metadata()?.len() > remaining as u64 {
                    return Err(too_large());
                }
                // The selected file can grow between metadata and read.
                let bytes = read_file(file, remaining, &active)?;
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
                (name.unwrap_or_default(), bytes)
            }
        };
        remaining = remaining.checked_sub(bytes.len()).ok_or_else(too_large)?;
        result.push(json!({ "name": name, "bytesBase64": base64_encode(&bytes) }));
    }
    Ok(result)
}

extern "C-unwind" fn paste_detour(state: *mut c_void, item: *const [usize; 3], cx: *const [u64; 5]) {
    if super::middle_click_tweaks::should_block_paste() {
        return;
    }
    let edit = EDITS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        // SAFETY: the second word of a GPUI Context is the id of the entity it updates.
        .of_editor(unsafe { (*cx)[1] });
    if settings_model::get_or("plugins.NoMaskedUrlPaste.enabled", false)
        // SAFETY: the original paste handler lends these arguments for this call.
        && unsafe { crate::plugin_api::composer::paste_link(state.cast(), item, cx, edit.is_some()) }
    {
        return;
    }
    if let Some((_, edit)) = edit
        && can_check_edit()
        && let Some(request) = paste::Request::capture(edit)
        // SAFETY: Phoenix lends the clipboard item for the call.
        && request.queue(unsafe { pasted(item, MOST_BYTES) })
    {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Paste = unsafe { std::mem::transmute(PASTE.load(Ordering::Acquire)) };
    original(state, item, cx);
}

#[derive(Debug, PartialEq)]
struct State {
    pane: usize,
    message: usize,
}

#[derive(Debug, PartialEq)]
struct Field {
    render: usize,
    editor: usize,
    site: usize,
    child: usize,
}

#[derive(Debug)]
struct Found {
    begin: usize,
    state: State,
    field: Field,
    paste: usize,
}

fn call_target(image: &Image, op: Op) -> Option<usize> {
    match op {
        Op::Call(Target::Direct(target)) => Some(target),
        Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InImage),
        _ => None,
    }
}

// The save hands the edited message's id to a call right after the pane's channel id, and its editor sits next to it.
fn edited(image: &Image, (start, end): (usize, usize)) -> Result<State, String> {
    let mut editors = Vec::new();
    flow::walk(image, start, end, |insn, state| {
        if !matches!(insn.op, Op::Call(_)) {
            return ControlFlow::Continue(());
        }
        let arguments: [Value; 4] = std::array::from_fn(|n| state.argument(n));
        for argument in arguments {
            if let Value::Offset {
                from:
                    Holder::Loaded {
                        from: Root::Argument(0),
                        offset: pane,
                    },
                offset,
            } = argument
            {
                editors.push((pane, offset));
            }
        }
        for pair in arguments.windows(2) {
            if let [
                Value::Loaded {
                    from: Holder::Argument(0),
                    offset: 8,
                    size: 8,
                },
                Value::Loaded {
                    from:
                        Holder::Loaded {
                            from: Root::Argument(0),
                            offset: pane,
                        },
                    offset: message,
                    size: 8,
                },
            ] = *pair
                && editors.contains(&(pane, message + 8))
            {
                return ControlFlow::Break(State {
                    pane: pane as usize,
                    message: message as usize,
                });
            }
        }
        ControlFlow::Continue(())
    })
    .ok_or_else(|| format!("{start:#x} does not save an edited message"))
}

// The render focuses the field's editor by its id, and gives the emoji button, the handle after it, to `Div::child`.
fn edit_field(image: &Image, (start, end): (usize, usize)) -> Result<Field, String> {
    let (field, first) = if image.arm64 { (0, 1) } else { (1, 2) };
    let (mut editors, mut editor) = (Vec::new(), None);
    flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Load { mem, size: 0x10, .. } => {
                if mem.base.is_some_and(|base| state.value(base) == Value::Argument(field))
                    && editors.contains(&(mem.offset - 0x20))
                {
                    editor = Some(mem.offset - 0x20);
                }
            }
            Op::Call(_) => {
                if let Some(editor) = editor {
                    let child =
                        call_target(image, insn.op).filter(|_| matches!(state.argument(first), Value::Stack(_)));
                    return ControlFlow::Break(child.map(|child| Field {
                        render: start,
                        editor: editor as usize,
                        site: insn.at,
                        child,
                    }));
                }
                editors.extend((0..3).filter_map(|n| match (state.argument(n), state.argument(n + 1)) {
                    (
                        Value::Offset {
                            from: Holder::Argument(from),
                            offset,
                        },
                        _,
                    ) if from == field => Some(offset),
                    (
                        Value::Loaded {
                            from: Holder::Argument(low),
                            offset,
                            size: 4,
                        },
                        Value::Loaded {
                            from: Holder::Argument(high),
                            offset: next,
                            size: 4,
                        },
                    ) if low == field && high == field && next == offset + 4 => Some(offset),
                    _ => None,
                }));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .flatten()
    .ok_or_else(|| format!("{start:#x} does not add the emoji button"))
}

// The paste goes over the entries itself or in the first function it gives the item to.
fn pastes_entries(image: &Image, (start, end): (usize, usize), entry: i64) -> Result<usize, String> {
    let steps = |(start, end): (usize, usize)| {
        ops::code(image, start, end).iter().any(|insn| match insn.op {
            Op::Add { dst, src, imm } => dst == src && imm == entry,
            Op::Load { mem, .. } => mem.mode == Addressing::PostIndex && mem.offset == entry,
            _ => false,
        })
    };
    let given = || {
        flow::walk(image, start, end, |insn, state| {
            if !matches!(insn.op, Op::Call(_)) || !(0..3).any(|n| state.argument(n) == Value::Argument(1)) {
                return ControlFlow::Continue(());
            }
            ControlFlow::Break(call_target(image, insn.op).and_then(|target| image.function_bounds(target)))
        })
        .flatten()
    };
    if steps((start, end)) || given().is_some_and(steps) {
        Ok(start)
    } else {
        Err(format!("{start:#x} does not step over {entry:#x} byte entries"))
    }
}

pub(crate) fn paste_handler(image: &Image, entry: usize) -> Result<usize, String> {
    let paste = image
        .choose_in_file(&[b"components/rich_text/state.rs"], 55, Survivors::One, |bounds| {
            pastes_entries(image, bounds, entry as i64)
        })
        .named("editor paste")?;
    x86_entry(image, paste, 3)
}

fn locate(image: &Image, entry: usize) -> Result<Found, String> {
    let key = format!("edit_attachments::{entry}");
    image.cached_locate(
        &key,
        |f: &Found, w| {
            w.code(f.begin);
            w.usize(f.state.pane);
            w.usize(f.state.message);
            w.code(f.field.render);
            w.usize(f.field.editor);
            w.code(f.field.site);
            w.code(f.field.child);
            w.code(f.paste);
        },
        |r| {
            Some(Found {
                begin: r.code()?,
                state: State {
                    pane: r.usize()?,
                    message: r.usize()?,
                },
                field: Field {
                    render: r.code()?,
                    editor: r.usize()?,
                    site: r.code()?,
                    child: r.code()?,
                },
                paste: r.code()?,
            })
        },
        || locate_uncached(image, entry),
    )
}

fn locate_uncached(image: &Image, entry: usize) -> Result<Found, String> {
    let begin = image
        .choose_in_file(&[b"src/chat/pane_edit.rs"], 75, Survivors::One, |(start, _)| Ok(start))
        .named("edit start")?;
    let state = image
        .choose_in_file(&[b"src/chat/pane_edit.rs"], 40, Survivors::One, |bounds| {
            edited(image, bounds)
        })
        .named("edited message")?;
    let field = image
        .choose_in_file(
            &[b"discord-desktop-chat-editor-view/src/edit_field.rs"],
            31,
            Survivors::One,
            |bounds| edit_field(image, bounds),
        )
        .named("edit field")?;
    Ok(Found {
        begin: x86_entry(image, begin, 4)?,
        state,
        field: Field {
            render: x86_entry(image, field.render, 4)?,
            ..field
        },
        paste: paste_handler(image, entry)?,
    })
}

pub fn install(image: &Image) -> String {
    let found = match locate(image, ENTRY_WORDS * 8) {
        Ok(found) => found,
        Err(err) => return format!("edit_attachments: {err}"),
    };
    STATE_OFFSET.store(found.state.pane, Ordering::Relaxed);
    MESSAGE_OFFSET.store(found.state.message, Ordering::Relaxed);
    EDITOR_OFFSET.store(found.field.editor, Ordering::Relaxed);
    // SAFETY: each target starts its located function and each detour forwards every argument it takes, on arm64
    // `eq_edit_field_entry` keeps every argument register.
    let hooked = unsafe {
        Hook::install_all(&[
            (found.begin, begin_edit as *const () as usize, &BEGIN),
            (found.field.render, render_entry as *const () as usize, &RENDER),
            (found.paste, paste_detour as *const () as usize, &PASTE),
        ])
    };
    if let Err((_, err)) = hooked {
        return format!("edit_attachments: {err}");
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if lifecycle::install(image, &found) {
        crate::plugin_api::composer::register_message_edit();
    }
    let detour = child_detour as *const () as usize;
    match replace_direct_call(image, found.field.site, found.field.child, detour, || {
        CHILD.store(found.field.child, Ordering::Release);
        Ok(())
    }) {
        Ok(()) => format!(
            "edit_attachments: hooked message edits at {:#x}",
            found.begin - image.base
        ),
        Err(err) => format!("edit_attachments: no buttons while editing, {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_message_edit() {
        use crate::utils::pins::{Offset, Pins};
        for (variable, entry) in [
            ("EQUICORD_TEST_PE", 0x50),
            ("EQUICORD_TEST_ELF", 0x48),
            ("EQUICORD_TEST_MACHO", 0x48),
        ] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate(&image, entry).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "edit_attachments");
            pins.address("begin", found.begin);
            pins.pin("state_offset", Offset(found.state.pane));
            pins.pin("message_offset", Offset(found.state.message));
            pins.address("render", found.field.render);
            pins.pin("editor_offset", Offset(found.field.editor));
            pins.address("child_call", found.field.site);
            pins.address("child", found.field.child);
            pins.address("paste", found.paste);
        }
    }

    #[test]
    fn an_edit_replaces_the_one_in_its_channel_and_then_the_oldest() {
        let mut edits = Edits {
            places: [None; MOST_EDITS],
            next: 0,
        };
        let edit = |channel, editor| Edit {
            ticket: editor,
            account: 1,
            #[cfg(all(windows, target_arch = "x86_64"))]
            pane: channel,
            channel,
            message: 1,
            editor,
        };
        for channel in 0..MOST_EDITS as u64 {
            edits.remember(edit(channel, 100 + channel));
        }
        edits.remember(edit(3, 200));
        assert_eq!(edits.of_editor(103), None);
        assert_eq!(edits.find(103, 1), None);
        assert_eq!(edits.of_editor(200), Some((3, edit(3, 200))));
        edits.remember(edit(50, 300));
        assert_eq!(edits.of_editor(100), None);
        assert_eq!(edits.find(100, 1), None);
        assert_eq!(edits.of_editor(300), Some((0, edit(50, 300))));
        edits.forget(3);
        assert_eq!(edits.find(200, 1), None);
        assert_eq!(edits.find(300, 1), Some(edit(50, 300)));
        assert_eq!(edits.find(300, 2), None);
    }

    #[test]
    fn reopening_the_same_editor_cannot_revive_an_old_click_or_paste() {
        let mut edits = Edits {
            places: [None; MOST_EDITS],
            next: 0,
        };
        let first = Edit {
            ticket: 1,
            account: 7,
            #[cfg(all(windows, target_arch = "x86_64"))]
            pane: 31,
            channel: 10,
            message: 20,
            editor: 30,
        };
        let reopened = Edit { ticket: 2, ..first };
        edits.remember(first);
        edits.remember(reopened);
        assert_eq!(edits.find(first.ticket, first.account), None);
        assert_eq!(edits.find(reopened.ticket, first.account), Some(reopened));
        assert_eq!(edits.find(reopened.ticket, 8), None);
        edits.forget(reopened.channel);
        assert_eq!(edits.find(reopened.ticket, first.account), None);
    }

    #[test]
    fn a_button_shows_only_while_its_messages_are_edited() {
        assert!(shown_for(&json!({ "chat": "edit" }), 1));
        assert!(shown_for(&json!({ "chat": "edit", "messageIds": ["1"] }), 1));
        assert!(!shown_for(&json!({ "chat": "edit", "messageIds": [] }), 1));
        assert!(!shown_for(&json!({ "chat": "main" }), 1));
        assert!(!shown_for(&json!({}), 1));
    }

    #[test]
    fn edit_paste_stops_a_delayed_read_on_revocation_and_rejects_growing_files() {
        let mut input = std::io::Cursor::new(vec![1; 1 << 20]);
        let valid = std::cell::Cell::new(true);
        assert!(read_file(&mut input, MOST_BYTES, || valid.replace(false)).is_err());
        assert_eq!(input.position(), 256 << 10);
        assert!(read_file(&mut input, 10, || true).is_err());
        assert_eq!(input.position(), (256 << 10) + 11);
        assert_eq!(read_file(b"abc".as_slice(), 3, || true).unwrap(), b"abc");
        let closed = read(vec![Pasted::File("not-opened".into())], || false).unwrap_err();
        assert_eq!(closed.to_string(), "Edit expired.");
    }

    #[test]
    fn pasted_images_and_paths_are_read_and_text_is_not() {
        let (text, image, paths) = if cfg!(windows) {
            (0, 1, 2)
        } else {
            (5, 1 << 63, 1 << 63 | 1)
        };
        let bytes = b"GIF89a";
        let names = ["a.txt", "b.txt", "c.txt"];
        let path = |name: &'static str| {
            let mut words = [0; PATH_WORDS];
            words[..3].copy_from_slice(&[name.len(), name.as_ptr() as usize, name.len()]);
            words
        };
        let spilled = names.map(path);
        let mut entries = [[0usize; ENTRY_WORDS]; 4];
        entries[0][0] = text;
        entries[1][0] = image;
        entries[1][1..4].copy_from_slice(&[bytes.len(), bytes.as_ptr() as usize, bytes.len()]);
        entries[2][0] = paths;
        entries[2][1..1 + PATH_WORDS].copy_from_slice(&path("one.txt"));
        entries[2][1 + 2 * PATH_WORDS] = 1;
        entries[3][0] = paths;
        entries[3][1..3].copy_from_slice(&[spilled.as_ptr() as usize, spilled.len()]);
        entries[3][1 + 2 * PATH_WORDS] = 3;
        let item = [entries.len(), entries.as_ptr() as usize, entries.len()];
        // SAFETY: the item is laid out as GPUI's.
        let files = unsafe { pasted(&item, bytes.len()) }.unwrap();
        // SAFETY: the same live entry, with a budget smaller than its image.
        assert!(unsafe { pasted(&item, bytes.len() - 1) }.is_err());
        let mut expected = vec![Pasted::Image(bytes.to_vec()), Pasted::File("one.txt".into())];
        expected.extend(names.map(|name| Pasted::File(name.into())));
        assert_eq!(files, expected);
        assert_eq!(image_name(bytes), "image.gif");
        let mut bitmap = Vec::new();
        image::RgbaImage::new(2, 2)
            .write_to(&mut std::io::Cursor::new(&mut bitmap), image::ImageFormat::Bmp)
            .unwrap();
        let sent = read(vec![Pasted::Image(bitmap)], || true).unwrap();
        assert_eq!(sent[0]["name"], "image.png");
        assert!(sent[0]["bytesBase64"].as_str().unwrap().starts_with("iVBORw0KGgo"));
        // SAFETY: as above, the first entry alone is text.
        assert!(
            unsafe { pasted(&[1, entries.as_ptr() as usize, 1], 0) }
                .unwrap()
                .is_empty()
        );
    }
}
