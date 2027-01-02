// The chat input keeps its text in a RichTextState entity the chat pane owns. The chat bar's hook on the
// composer builder hands each pane here after it is drawn, and the text is read out of its editor. Phoenix's
// typing call reads the same editor, which is where its offsets come from. Edits go through the replace call
// Phoenix's Paste as Plain Text makes, inside an update of the editor on the main thread.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::api::{RequestScope, state};
use crate::components::gpui::entity;
use crate::patches::locate::functions_referencing;
use crate::patches::open_channel;
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::flow::{self, Holder};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{self, Mem, Op, Operand, Target};
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use entity::{available as entity_available, inspect as inspect_entity, ready as entity_lookup_ready};

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod attachments;
#[cfg(all(windows, target_arch = "x86_64"))]
mod cold_jump;
#[cfg(all(windows, target_arch = "x86_64"))]
mod escape_reply;
pub(crate) mod events;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod keyboard;
#[cfg(all(windows, target_arch = "x86_64"))]
mod observe;
#[cfg(all(windows, target_arch = "x86_64"))]
mod owner;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod picker;
#[cfg(all(windows, target_arch = "x86_64"))]
mod select;
mod staging;
#[cfg(all(windows, target_arch = "x86_64"))]
mod submit;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod target;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) mod voice;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use observe::{entered_edit, frame_drawn};
#[cfg(not(feature = "quickjs"))]
pub(crate) use staging::ATTACHMENT_LIMIT;
pub(crate) use staging::attach_file;
pub(crate) use staging::delivery::attachment_target;
use staging::delivery::{self, AttachmentTarget};
pub(crate) use staging::ledger;

const EDITOR_TYPE: &str = "mana_gpui::components::rich_text::state::RichTextState";
pub(super) const PANE_TYPE: &str = "discord_desktop_chat::chat::pane::ChatPaneView";
const PASTE_PLAIN_ID: &[u8] = b"paste-as-plain-text";
const TEXT_LIMIT: usize = 32 << 10;
const MOST_CHANNELS: usize = 512;
const MOST_PANES: usize = 8;
const MOST_EDITS: usize = 16;

#[derive(Debug)]
pub(super) struct Fields {
    editor: usize,
    lookup: usize,
    entities: usize,
    text: usize,
}

#[derive(Debug)]
struct Edits {
    replace: usize,
    paste_plain: bool,
    marked_tag: usize,
    marked: usize,
    selection: usize,
}

#[derive(Clone, Default)]
struct Draft {
    text: String,
    timestamp: u64,
}

#[derive(Default)]
struct DraftCache {
    // These entries move with the live panes, independently of the
    // bounded mirror of recently closed channels.
    mounted: HashMap<u64, Draft>,
    closed: HashMap<u64, Draft>,
}

impl DraftCache {
    fn mount(&mut self, channel: u64, active: impl Fn(u64) -> bool) {
        // An editor handle can be reused, or an old pane evicted, without
        // a separate header teardown. Only reconcile on a mount change.
        self.mounted
            .entry(channel)
            .or_insert_with(|| self.closed.remove(&channel).unwrap_or_default());
        while let Some(stale) = self.mounted.keys().copied().find(|id| !active(*id)) {
            self.close(stale);
        }
    }

    fn close(&mut self, channel: u64) {
        let Some(draft) = self.mounted.remove(&channel) else {
            return;
        };
        if draft.timestamp == 0 && draft.text.is_empty() {
            return;
        }
        if self.closed.len() >= MOST_CHANNELS {
            // An empty mirror can be the only record of an intentional
            // clear while drafts.json still contains the old text. If
            // every slot protects a clear, newly closed editors rely on
            // Phoenix persistence until a saved snapshot frees a slot.
            let Some((&oldest, _)) = self
                .closed
                .iter()
                .filter(|(_, draft)| !draft.text.is_empty())
                .min_by_key(|(id, draft)| (draft.timestamp, **id))
            else {
                return;
            };
            self.closed.remove(&oldest);
        }
        self.closed.insert(channel, draft);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Composer {
    account: usize,
    mount: usize,
    view: [u64; 4],
    #[cfg(all(windows, target_arch = "x86_64"))]
    window: usize,
    #[cfg(all(windows, target_arch = "x86_64"))]
    owner: Option<owner::Owner>,
    channel: u64,
    handle: [u64; 4],
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Composer {
    // Before the first rail draw, remember a candidate but do not target
    // it until main_window confirms it. A known second window must never
    // replace the active window's channel draft, even on a failed read.
    fn observe_window(window: usize, rail: usize) -> bool {
        window != 0 && (rail == 0 || window == rail)
    }

    // The rail and the pane have separate render hooks. Neither a later rail
    // render nor a second window drawing this channel may redirect an action.
    fn in_window(self, rail: usize) -> bool {
        rail != 0 && self.window == rail
    }

    fn main_window(self) -> Option<*mut c_void> {
        let rail = crate::components::gpui::Gpui::main_window();
        self.in_window(rail).then_some(rail as *mut c_void)
    }
}

struct Pane {
    composer: Composer,
    selection: Option<[usize; 2]>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    marked: bool,
    #[cfg(all(windows, target_arch = "x86_64"))]
    attachments: Option<Vec<attachments::Attachment>>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    sticker: attachments::Sticker,
    #[cfg(all(windows, target_arch = "x86_64"))]
    recorder: Option<voice::Recording>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    reply: Option<crate::patches::composer_reply::Reply>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    edit: Option<crate::patches::edit_attachments::lifecycle::InlineEdit>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    revisions: observe::Revisions,
    #[cfg(all(windows, target_arch = "x86_64"))]
    pending_change: Option<events::Listener<'static>>,
    seen: Instant,
}

fn next_mount() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

// A cached chat can reopen with identical GPUI handles. Only consecutive
// observations of the same mounted editor may share queued operations.
fn same_mount(mut composer: Composer, previous: Composer) -> bool {
    composer.mount = previous.mount;
    composer == previous
}

fn identify_mount(composer: Composer, panes: &mut HashMap<u64, Pane>) -> Composer {
    if let Some(previous) = panes.get(&composer.handle[0])
        && same_mount(composer, previous.composer)
    {
        return previous.composer;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        // A new RichTextState can replace the channel's editor without
        // unmounting its header. Retaining the old handle would let a
        // later cached draw revive that editor's actions and selection.
        // Inline message edits are separate state on the existing pane.
        let previous = panes.len();
        panes.retain(|_, pane| pane.composer.channel != composer.channel);
        if panes.len() != previous {
            retire_requests(composer.channel);
        }
        if let Some(fresh) = voice::reserved_mount(composer) {
            return fresh;
        }
    }
    Composer {
        mount: next_mount(),
        ..composer
    }
}

fn latest(panes: &HashMap<u64, Pane>, channel: u64) -> Option<&Pane> {
    panes
        .values()
        .filter(|pane| pane.composer.channel == channel)
        .max_by_key(|pane| pane.seen)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn mounted_view(
    panes: &HashMap<u64, Pane>,
    account: usize,
    view: u64,
    input_window: Option<usize>,
) -> Option<Composer> {
    use crate::patches::edit_attachments::lifecycle::InlineEdit;

    if view == 0 {
        return None;
    }
    let mut matching = panes
        .values()
        .filter(|pane| pane.composer.view[0] == view || input_window.is_some() && pane.composer.handle[0] == view);
    let pane = matching.next()?;
    let composer = pane.composer;
    if matching.next().is_some() || composer.account != account || latest(panes, composer.channel)?.composer != composer
    {
        return None;
    }
    if let Some(window) = input_window {
        // Several editors can render under a single pane. Require the
        // generation-tagged RichTextState of the normal composer itself.
        if !composer.in_window(window)
            || composer.view[0] == composer.handle[0]
            || view != composer.handle[0]
            || matches!(pane.edit, Some(InlineEdit::Active { editor, .. }) if editor == view)
        {
            return None;
        }
    }
    Some(composer)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn input_mention_channel(window: usize, view: u64) -> Option<u64> {
    let composer = {
        let panes = PANES.try_lock().ok()?;
        mounted_view(&panes, ACCOUNT.load(Ordering::Acquire), view, Some(window))?
    };
    composer.main_window()?;
    let current = owner::resolve(
        extensions::selected_channel_id(),
        super::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed),
        crate::patches::sidebar_chat::active(),
        composer.channel,
    )?;
    (composer.owner == Some(current)).then_some(composer.channel)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn refresh_input_mentions() {
    use crate::components::gpui::Gpui;
    use std::sync::atomic::AtomicBool;

    static QUEUED: AtomicBool = AtomicBool::new(false);

    fn redraw(app: *mut c_void) {
        QUEUED.store(false, Ordering::Release);
        // GPUI caches the pane and editor separately. Notify only their
        // existing generation-tagged IDs, outside the mounted-panes lock.
        let views: Vec<_> = {
            let panes = PANES.lock().unwrap_or_else(|err| err.into_inner());
            let account = ACCOUNT.load(Ordering::Acquire);
            panes
                .values()
                .map(|pane| pane.composer)
                .filter(|pane| pane.account == account && pane.main_window().is_some())
                .flat_map(|pane| [pane.view[0], pane.handle[0]])
                .collect()
        };
        for view in views {
            Gpui::notify_view(app, view);
        }
    }

    if !QUEUED.swap(true, Ordering::AcqRel) && notifications::on_app(redraw).is_err() {
        QUEUED.store(false, Ordering::Release);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn attachment_menu(view: u64) -> Option<(u64, usize)> {
    let composer = {
        let panes = PANES.lock().ok()?;
        mounted_view(&panes, ACCOUNT.load(Ordering::Acquire), view, None)?
    };
    (owner::target(composer.channel)? == composer).then_some((composer.channel, composer.mount))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn attachment_menu_current(channel: u64, mount: usize) -> bool {
    owner::target(channel).is_some_and(|composer| composer.mount == mount)
}

fn active_composer() -> Option<Composer> {
    mounted_composer(
        extensions::live_context().channel_id,
        super::chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed),
    )
}

/// # Safety
/// The caller has verified that this live workspace displays its own
/// side pane. A read-only channel may not render a text editor at all.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) unsafe fn sidebar_view(workspace: *const c_void) -> Option<u64> {
    // SAFETY: the original workspace borrow covers both accessors.
    unsafe { owner::access()?.view(workspace.cast(), true) }.filter(|&view| view != 0)
}

// The inline editor is distinct from the ordinary draft editor. Match
// both native identities and the current pane before claiming a paste.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn edit_mount(channel: u64, view: u64, message: u64, editor: u64) -> Option<usize> {
    let owner = owner::current(channel)?;
    let panes = PANES.lock().ok()?;
    let pane = latest(&panes, channel)?;
    let composer = pane.composer;
    if composer.owner != Some(owner) || composer.account != ACCOUNT.load(Ordering::Acquire) {
        return None;
    }
    composer.main_window()?;
    matching_edit(pane, view, message, editor)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn matching_edit(pane: &Pane, view: u64, message: u64, editor: u64) -> Option<usize> {
    use crate::patches::edit_attachments::lifecycle::InlineEdit;

    let active = InlineEdit::Active { message, editor };
    (pane.composer.view[0] == view && pane.edit == Some(active)).then_some(pane.composer.mount)
}

fn mounted_composer(channel: u64, main: u64) -> Option<Composer> {
    // Selection can lead the header when switching to the channel still drawn in the side pane.
    if channel == 0 || channel != main {
        return None;
    }
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    let composer = latest(&panes, channel)?.composer;
    #[cfg(all(windows, target_arch = "x86_64"))]
    if composer.owner != Some(owner::Owner::Main) || channel == crate::patches::sidebar_chat::active() {
        return None;
    }
    Some(composer)
}

enum Edit {
    Insert(String),
    Set(String),
    Replace {
        draft: String,
        start: usize,
        end: usize,
        text: String,
    },
}

pub(super) static FIELDS: OnceLock<Fields> = OnceLock::new();
static EDITS: OnceLock<Edits> = OnceLock::new();
static ACCOUNT: AtomicUsize = AtomicUsize::new(0);
static DRAFTS: LazyLock<Mutex<DraftCache>> = LazyLock::new(Mutex::default);
static PANES: LazyLock<Mutex<HashMap<u64, Pane>>> = LazyLock::new(Mutex::default);
static WAITING: AtomicUsize = AtomicUsize::new(0);

fn loaded(value: flow::Value, holder: Holder) -> Option<(i64, u8)> {
    match value {
        flow::Value::Loaded { from, offset, size } if from == holder => Some((offset, size)),
        _ => None,
    }
}

fn locate(image: &Image) -> Result<Fields, String> {
    let mut entries: Vec<usize> = image
        .functions_at_column(b"ops/typing.rs", 14)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    entries.dedup();
    let [entry] = entries[..] else {
        return Err(format!("typing entry not unique ({} matches)", entries.len()));
    };
    let named = functions_referencing(image, EDITOR_TYPE.as_bytes());
    let mut found: Vec<Fields> = image
        .callers(entry)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|caller| named.contains(caller))
        .filter_map(|caller| {
            // `lookup(app + entities, [pane + editor], [pane + editor + 4])` finds the RichTextState, and the text's
            // pointer and length are the first two words loaded out of it.
            let (start, end) = image.function_bounds(caller)?;
            let mut entities = None;
            let mut call: Option<(usize, usize, usize)> = None;
            let mut text = None;
            flow::walk(image, start, end, |insn, state| {
                match (insn.op, call) {
                    (Op::Add { src, imm, .. }, None)
                        if loaded(state.value(src), Holder::Argument(1)) == Some((0, 8)) =>
                    {
                        entities = Some(imm as usize);
                    }
                    (Op::Call(target), None) => {
                        let target = match target {
                            Target::Direct(at) => Some(at),
                            Target::Slot(slot) => image.slot(slot, Slots::InImage),
                            Target::Register(_) | Target::Memory(_) => None,
                        };
                        if let (Some(target), Some((editor, 4)), Some((high, 4)), Some(entities)) = (
                            target,
                            loaded(state.argument(1), Holder::Argument(0)),
                            loaded(state.argument(2), Holder::Argument(0)),
                            entities,
                        ) && high == editor + 4
                        {
                            call = Some((target, editor as usize, entities));
                        }
                    }
                    (Op::Load { mem, size: 8, .. }, Some((lookup, ..))) => {
                        let Some((offset, 8)) = loaded(state.load(mem, 0, 8), Holder::Returned(Some(lookup))) else {
                            return ControlFlow::Continue(());
                        };
                        match text {
                            Some(pointer) if offset == pointer + 8 => return ControlFlow::Break(()),
                            _ => text = Some(offset),
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            })?;
            let (lookup, editor, entities) = call?;
            Some(Fields {
                editor,
                lookup,
                entities,
                text: text? as usize,
            })
        })
        .collect();
    if found.len() != 1 {
        return Err(format!("the chat pane's typing call is in {} functions", found.len()));
    }
    Ok(found.remove(0))
}

fn locate_edits(image: &Image, text: usize) -> Result<Edits, String> {
    let sites: Vec<usize> = image
        .find(PASTE_PLAIN_ID)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("paste-as-plain-text id not unique ({} matches)", sites.len()));
    };
    let menu = image
        .function_start(site)
        .ok_or("the paste-as-plain-text id is in no function")?;
    // The menu takes the handler's address just before the row's id, the ELF out of its GOT.
    let handler = ops::code(image, menu, site)
        .into_iter()
        .filter_map(|insn| match insn.op {
            Op::Address { target, .. } => Some(target),
            Op::Load {
                mem: Mem { base: None, offset, .. },
                size: 8,
                ..
            } => image.read_uint(offset as usize, 8),
            _ => None,
        })
        .rfind(|&target| image.function_start(target) == Some(target))
        .ok_or("no handler before the paste-as-plain-text id")?;
    // It replaces the marked range when the tag is set and the selection otherwise, `(state, start, end, ...)`.
    let (start, end) = image
        .function_bounds(handler)
        .ok_or("the paste handler has no bounds")?;
    let mut fields = Vec::new();
    let mut tag = None;
    let edits = flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Add { src, imm, .. } if state.value(src) == flow::Value::Argument(0) => fields.push(imm as usize),
            Op::Compare {
                lhs: Operand::Mem(mem),
                rhs: Operand::Imm(0),
            } => {
                if let Some((offset, _)) = loaded(state.load(mem, 0, 1), Holder::Argument(0)) {
                    tag = Some(offset as usize);
                }
            }
            Op::Call(Target::Direct(replace)) => {
                fields.sort_unstable();
                if state.argument(0) == flow::Value::Argument(0)
                    && let Some(marked_tag) = tag
                    && let [marked, marked_end, selection, selection_end] = fields[..]
                    && marked == marked_tag + 8
                    && marked_end == marked + 8
                    && selection_end == selection + 8
                {
                    return ControlFlow::Break(Edits {
                        replace,
                        paste_plain: false,
                        marked_tag,
                        marked,
                        selection,
                    });
                }
                fields.clear();
                tag = None;
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .ok_or("Paste as Plain Text does not pick a range and replace it")?;
    let (start, end) = image
        .function_bounds(edits.replace)
        .ok_or("the replace call has no bounds")?;
    let mut loads = Vec::new();
    flow::walk(image, start, end, |insn, state| {
        if let Op::Load { mem, size: 8, .. } = insn.op
            && let Some((offset, 8)) = loaded(state.load(mem, 0, 8), Holder::Argument(0))
        {
            loads.push(offset as usize);
        }
        match loads.len() {
            2 => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        }
    });
    if loads != [text, text + 8] {
        return Err(format!(
            "replace at {:#x} loads {loads:#x?} first, not the text at {text:#x}",
            edits.replace - image.base
        ));
    }
    let entry = if image.read(image.base, 2) == Some(b"MZ") {
        80
    } else {
        72
    };
    let paste_plain = crate::patches::edit_attachments::paste_handler(image, entry).is_ok_and(|paste| {
        image
            .callees(paste, crate::utils::image::Callees::CALLS)
            .contains(&edits.replace)
    });
    Ok(Edits { paste_plain, ..edits })
}

type EditorSnapshot<'a> = ([u64; 4], &'a [u8], Option<[usize; 2]>, bool);

// The returned text is borrowed only for the current composer draw.
unsafe fn editor_snapshot<'a>(pane: usize, cx: usize) -> Option<EditorSnapshot<'a>> {
    let fields = FIELDS.get()?;
    // SAFETY: both callers run inside the builder with its live pane and context.
    unsafe {
        let app = (cx as *const usize).read();
        let handle = ((pane + fields.editor) as *const [u64; 4]).read_unaligned();
        let state = entity_state(fields, app, handle[0]);
        if state.is_null() {
            return None;
        }
        let [pointer, len] = (state.add(fields.text) as *const [usize; 2]).read_unaligned();
        if len > TEXT_LIMIT || pointer == 0 {
            return None;
        }
        let selection = EDITS
            .get()
            .map(|edits| (state.add(edits.selection) as *const [usize; 2]).read_unaligned())
            .filter(|[start, end]| start <= end && *end <= len);
        let marked = EDITS.get().is_some_and(|edits| state.add(edits.marked_tag).read() != 0);
        Some((
            handle,
            std::slice::from_raw_parts(pointer as *const u8, len),
            selection,
            marked,
        ))
    }
}

pub(crate) unsafe fn counts(pane: usize, cx: usize) -> Option<(usize, usize)> {
    // SAFETY: the character counter runs during this pane's composer draw.
    let (_, bytes, selection, _) = unsafe { editor_snapshot(pane, cx) }?;
    let text = std::str::from_utf8(bytes).ok()?;
    Some((
        text.encode_utf16().count(),
        selection_length(text, selected_range(selection)),
    ))
}

pub(crate) fn update_pane(app: *mut c_void, channel: u64, run: impl FnMut(*mut c_void, *mut c_void)) {
    if channel != extensions::live_context().channel_id {
        return;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    let current = owner::target(channel);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let current = active_composer();
    let Some(composer) = current.filter(|c| c.channel == channel) else {
        return;
    };
    // SAFETY: the pending reply callback runs on the owning app thread.
    if unsafe { still_open(app, composer) } {
        open_channel::update(app, composer.view, PANE_TYPE, run);
    }
}

/// # Safety
///
/// `pane` is the ChatPaneView and `cx` its Context the composer builder was called with, on the main thread.
pub(crate) unsafe fn remember(pane: usize, channel: u64, _window: usize, cx: usize) {
    let account = ACCOUNT.load(Ordering::Acquire);
    if channel == 0 {
        return;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if !Composer::observe_window(_window, crate::components::gpui::Gpui::main_window()) {
        return;
    }
    // SAFETY: the caller's promise. The lookup takes the App's entity map and the two halves of the editor's id,
    // and returns null for a released or leased entity. The text is a String at the located offset, checked before
    // it is read, and the editor is not changed while it is drawn.
    let Some((handle, bytes, selection, _marked)) = (unsafe { editor_snapshot(pane, cx) }) else {
        return forget_composer(channel);
    };
    // SAFETY: the live pane Context begins with App followed by the entity handle.
    let [_app, view @ ..] = unsafe { (cx as *const [u64; 5]).read_unaligned() };
    let composer = Composer {
        account,
        mount: 0,
        view,
        #[cfg(all(windows,target_arch="x86_64"))]
        window: _window,
        #[cfg(all(windows,target_arch="x86_64"))]
        // SAFETY: remember runs on the app thread while the pane is being drawn.
        owner: unsafe { owner::drawn(_app as usize, channel, view[0]) },
        channel,
        handle,
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    // SAFETY: the draw leases this pane on the app thread.
    let edit = unsafe { observe::editing(pane as *const u8, channel) };
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::patches::edit_attachments::paste::observed(channel, view[0], edit);
    let mut panes = PANES.lock().unwrap_or_else(|error| error.into_inner());
    if account != ACCOUNT.load(Ordering::Relaxed) {
        return;
    }
    let composer = identify_mount(composer, &mut panes);
    if panes.len() >= MOST_PANES
        && !panes.contains_key(&handle[0])
        && let Some((&oldest, _)) = panes.iter().min_by_key(|(_, pane)| pane.seen)
    {
        panes.remove(&oldest);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    let reply = crate::patches::composer_reply::observed(pane, cx);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let revisions = observe::Revisions::next(panes.get(&handle[0]), reply.flatten(), edit);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let pending_change = observe::redrawn(panes.get(&handle[0]), composer);
    let previous = panes.insert(
        handle[0],
        Pane {
            composer,
            selection,
            #[cfg(all(windows, target_arch = "x86_64"))]
            marked: _marked,
            #[cfg(all(windows, target_arch = "x86_64"))]
            attachments: attachments::observed(channel),
            #[cfg(all(windows, target_arch = "x86_64"))]
            sticker: attachments::observed_sticker(channel),
            #[cfg(all(windows, target_arch = "x86_64"))]
            recorder: voice::observed(channel),
            #[cfg(all(windows, target_arch = "x86_64"))]
            reply: reply.flatten(),
            #[cfg(all(windows, target_arch = "x86_64"))]
            edit,
            #[cfg(all(windows, target_arch = "x86_64"))]
            revisions,
            #[cfg(all(windows, target_arch = "x86_64"))]
            pending_change,
            seen: Instant::now(),
        },
    );
    let switched = previous.as_ref().is_none_or(|pane| pane.composer != composer);
    #[cfg(all(windows, target_arch = "x86_64"))]
    submit::observed(&panes[&handle[0]], bytes, reply.is_some());
    #[cfg(all(windows, target_arch = "x86_64"))]
    let properties = previous
        .as_ref()
        .is_some_and(|old| observe::changed(old, &panes[&handle[0]]));
    let mut drafts = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
    if switched {
        drafts.mount(channel, |id| latest(&panes, id).is_some());
    }
    drop(panes);
    let draft = drafts.mounted.entry(channel).or_default();
    let changed = draft.text.as_bytes() != bytes;
    if !changed && !switched {
        let range_changed = previous.is_some_and(|pane| selected_range(pane.selection) != selected_range(selection));
        let data = if range_changed && let Some(listener) = events::Listener::capture(events::SELECTION) {
            let selected = selection_length(&draft.text, selected_range(selection));
            let length = draft.text.encode_utf16().count();
            Some((
                listener,
                json!({ "channelId": channel.to_string(), "selected": selected, "length": length }),
            ))
        } else {
            None
        };
        drop(drafts);
        if let Some((listener, data)) = data {
            listener.emit(account, &data);
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if properties {
            observe::notify(channel);
        }
        return;
    }
    let listener = events::Listener::capture(events::TEXT);
    let text = String::from_utf8_lossy(bytes);
    let data = listener.map(|listener| {
        let selected = selection_length(&text, selected_range(selection));
        (
            listener,
            json!({ "channelId": channel.to_string(), "draft": text, "selected": selected }),
        )
    });
    if changed {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        *draft = Draft {
            text: text.into_owned(),
            timestamp,
        };
    }
    drop(drafts);
    if let Some((listener, data)) = data {
        listener.emit(account, &data);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    observe::notify(channel);
}

fn selected_range(selection: Option<[usize; 2]>) -> [usize; 2] {
    selection.filter(|[start, end]| start < end).unwrap_or_default()
}

fn selection_offsets(text: &str, [start, end]: [usize; 2]) -> Option<[usize; 2]> {
    let before = text.get(..start)?.encode_utf16().count();
    let selected = text.get(start..end)?.encode_utf16().count();
    Some([before, before + selected])
}

#[cfg(target_arch = "x86_64")]
fn selection(composer: Composer) -> Option<[usize; 2]> {
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    // A cached conversation can move to a different pane or remount
    // between target lookup and this read. Never use its new selection.
    let pane = latest(&panes, composer.channel)?;
    if pane.composer != composer {
        return None;
    }
    let range = pane.selection?;
    let drafts = DRAFTS.lock().unwrap_or_else(|e| e.into_inner());
    let text = drafts
        .mounted
        .get(&composer.channel)
        .map_or("", |draft| draft.text.as_str());
    selection_offsets(text, range)
}

fn selection_length(text: &str, [start, end]: [usize; 2]) -> usize {
    text.get(start..end).map_or(0, |part| part.encode_utf16().count())
}

/// # Safety
///
/// `app` is the App, on the main thread.
unsafe fn entity_state(fields: &Fields, app: usize, id: u64) -> *mut u8 {
    // SAFETY: the caller supplies the live App on the UI thread.
    unsafe { entity::state_in(fields.lookup, app + fields.entities, id) }
}

pub(crate) fn release_owner(name: &str) {
    delivery::release_owner(name);
    // Files a plugin generated and nobody sent yet go with it. The user's own files stay.
    #[cfg(all(windows, target_arch = "x86_64"))]
    for (channel, filename) in ledger::take_owned(name) {
        attachments::remove_named(channel, &filename);
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    ledger::take_owned(name);
    #[cfg(all(windows, target_arch = "x86_64"))]
    attachments::claims::release_owner(name);
}

pub(crate) fn forget_channel(channel: u64) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::plugin_api::member_list_decorators::unread_bar::forget(channel);
    // The channel has left both panes. Only pending plugin jobs belong to
    // the old pane. Phoenix retains the draft and any files already staged.
    crate::patches::edit_attachments::forget_channel(channel);
    forget_composer(channel);
}

fn retire_requests(channel: u64) {
    delivery::forget_channel(channel);
    #[cfg(all(windows, target_arch = "x86_64"))]
    submit::forget_channel(channel);
    #[cfg(all(windows, target_arch = "x86_64"))]
    attachments::claims::forget_channel(channel);
}

fn forget_composer(channel: u64) {
    retire_requests(channel);
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(all(windows, target_arch = "x86_64"))]
    let previous = panes.len();
    panes.retain(|_, pane| pane.composer.channel != channel);
    DRAFTS.lock().unwrap_or_else(|e| e.into_inner()).close(channel);
    #[cfg(all(windows, target_arch = "x86_64"))]
    if panes.len() != previous {
        drop(panes);
        observe::closed(channel);
    }
}

#[cfg(test)]
pub(crate) fn current_account() -> usize {
    ACCOUNT.load(Ordering::Acquire)
}

pub(crate) fn clear_account() {
    let mut panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    ACCOUNT.fetch_add(1, Ordering::Release);
    delivery::clear_account();
    ledger::clear_account();
    #[cfg(all(windows, target_arch = "x86_64"))]
    attachments::claims::clear_account();
    #[cfg(all(windows, target_arch = "x86_64"))]
    let channels: std::collections::BTreeSet<_> = panes.values().map(|pane| pane.composer.channel).collect();
    panes.clear();
    *DRAFTS.lock().unwrap_or_else(|e| e.into_inner()) = DraftCache::default();
    drop(panes);
    #[cfg(all(windows, target_arch = "x86_64"))]
    for channel in channels {
        observe::closed(channel);
    }
    crate::patches::edit_attachments::clear_account();
}

fn draft_owner() -> Option<(usize, u64)> {
    let account = ACCOUNT.load(Ordering::Acquire);
    let user = state::query("me", "", "")["id"].as_str()?.parse().ok()?;
    (account == ACCOUNT.load(Ordering::Acquire)).then_some((account, user))
}

fn read_draft(channel: u64, load: impl FnOnce(u64) -> HashMap<u64, Draft>) -> Option<String> {
    let (account, user) = draft_owner()?;
    {
        let live = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
        if account != ACCOUNT.load(Ordering::Acquire) {
            return None;
        }
        // Even an empty mounted editor overrides Phoenix's saved text.
        if let Some(draft) = live.mounted.get(&channel) {
            return Some(draft.text.clone());
        }
    }
    current_drafts(account, load(user))
        .remove(&channel)
        .map(|draft| draft.text)
}

fn saved_drafts(user: u64) -> HashMap<u64, Draft> {
    let folder = |variable| {
        std::env::var_os(variable)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    };
    let roots = if let Some(root) = folder("LIBDISCORD_ROAMING_DIR") {
        vec![Some(root)]
    } else {
        vec![
            #[cfg(windows)]
            folder("APPDATA").map(|appdata| appdata.join("DiscordPhoenix")),
            #[cfg(target_os = "linux")]
            folder("XDG_DATA_HOME")
                .or_else(|| Some(folder("HOME")?.join(".local/share")))
                .map(|data| data.join("discord-phoenix")),
            #[cfg(target_os = "macos")]
            folder("HOME").map(|home| home.join("Library/Application Support/discord-phoenix")),
            crate::phoenix_home(),
        ]
    };
    let saved = roots.into_iter().flatten().find_map(|root| {
        std::fs::read_to_string(root.join("accounts").join(user.to_string()).join("drafts.json")).ok()
    });
    parse_drafts(saved.as_deref().unwrap_or_default())
}

fn parse_drafts(saved: &str) -> HashMap<u64, Draft> {
    let Ok(Value::Object(saved)) = serde_json::from_str(saved) else {
        return HashMap::new();
    };
    saved
        .into_iter()
        .filter_map(|(key, draft)| {
            let channel = key.strip_suffix(":0")?.parse().ok()?;
            let text = draft["draft"].as_str()?.to_owned();
            Some((
                channel,
                Draft {
                    text,
                    timestamp: draft["timestamp_ms"].as_u64()?,
                },
            ))
        })
        .collect()
}

// Reading and decoding the snapshot can take longer than a frame. Only
// reacquire the live cache to validate the account and merge current text.
fn current_drafts(account: usize, saved: HashMap<u64, Draft>) -> HashMap<u64, Draft> {
    let mut live = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
    if account != ACCOUNT.load(Ordering::Acquire) {
        return HashMap::new();
    }
    merge_drafts(saved, &mut live)
}

fn merge_drafts(mut drafts: HashMap<u64, Draft>, live: &mut DraftCache) -> HashMap<u64, Draft> {
    // Missing rows and malformed snapshots cannot acknowledge a clear.
    live.closed.retain(|channel, draft| {
        !draft.text.is_empty()
            || drafts.get(channel).is_none_or(|saved| {
                saved.timestamp < draft.timestamp || (saved.timestamp == draft.timestamp && !saved.text.is_empty())
            })
    });
    for (channel, draft) in &live.closed {
        if drafts
            .get(channel)
            .is_none_or(|saved| saved.text != draft.text && saved.timestamp <= draft.timestamp)
        {
            drafts.insert(*channel, draft.clone());
        }
    }
    // A saved timestamp can lead the clock of this process. The text in
    // the mounted RichTextState remains authoritative for a live editor.
    for (channel, draft) in &live.mounted {
        if drafts.get(channel).is_none_or(|saved| saved.text != draft.text) {
            drafts.insert(*channel, draft.clone());
        }
    }
    drafts
}

/// # Safety
/// Phoenix leases the RichTextState and its Context to this update on the main thread.
unsafe fn in_editor(edit: &Edit, state: *mut u8, cx: *mut c_void) {
    let Some(edits) = EDITS.get() else { return };
    // SAFETY: the leased state's range fields hold byte offsets that replace clamps.
    unsafe {
        let (text, start, end) = match edit {
            Edit::Set(text) => (text, 0, usize::MAX),
            Edit::Replace {
                draft,
                start,
                end,
                text,
            } => {
                let Some(fields) = FIELDS.get() else { return };
                let [ptr, len] = (state.add(fields.text) as *const [usize; 2]).read_unaligned();
                if ptr == 0
                    || len != draft.len()
                    || std::slice::from_raw_parts(ptr as *const u8, len) != draft.as_bytes()
                {
                    return;
                }
                (text, *start, *end)
            }
            Edit::Insert(text) => {
                let range = match state.add(edits.marked_tag).read() {
                    0 => edits.selection,
                    _ => edits.marked,
                };
                let [start, end] = (state.add(range) as *const [usize; 2]).read_unaligned();
                (text, start, end)
            }
        };
        let replace: Replace = std::mem::transmute(edits.replace);
        // The two flags Paste as Plain Text passes: no newline handling, and keep the protected ranges.
        replace(state, start, end, text.as_ptr(), text.len(), 0, 1, cx.cast());
    }
}

type Replace = extern "C-unwind" fn(*mut u8, usize, usize, *const u8, usize, u8, u8, *mut [u64; 5]);

fn is_link(text: &str) -> bool {
    text.len() <= TEXT_LIMIT
        && !text.chars().any(char::is_whitespace)
        && text.parse::<ureq::http::Uri>().is_ok_and(|url| {
            matches!(url.scheme_str(), Some("http" | "https")) && url.host().is_some_and(|host| !host.is_empty())
        })
}

pub(crate) unsafe fn paste_link(state: *mut u8, item: *const [usize; 3], cx: *const [u64; 5], editing: bool) -> bool {
    let Some(edits) = EDITS.get().filter(|edits| edits.paste_plain) else {
        return false;
    };
    // SAFETY: the paste handler borrows the editor, clipboard item and context used by the located replace call.
    unsafe {
        if (*item)[2] != 1 || state.add(edits.marked_tag).read() != 0 {
            return false;
        }
        if !editing && !PANES.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&(*cx)[1]) {
            return false;
        }
        let [start, end] = state.add(edits.selection).cast::<[usize; 2]>().read_unaligned();
        if start >= end {
            return false;
        }
        let Some(text) = crate::components::gpui::Gpui::clipboard_item_text(&*item).filter(|text| is_link(text)) else {
            return false;
        };
        let replace: Replace = std::mem::transmute(edits.replace);
        replace(state, start, end, text.as_ptr(), text.len(), 0, 1, cx.cast_mut());
    }
    true
}

/// # Safety
/// The caller has exclusive access to the App on its main thread.
unsafe fn still_open(app: *mut c_void, composer: Composer) -> bool {
    let Some(fields) = FIELDS.get() else { return false };
    #[cfg(all(windows, target_arch = "x86_64"))]
    let current = owner::target(composer.channel);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let current = active_composer();
    if current != Some(composer) || open_channel::update_entity().is_none() {
        return false;
    }
    // SAFETY: both handles came from the same composer draw. Lookup rejects leased or released entities.
    unsafe {
        let pane = entity_state(fields, app as usize, composer.view[0]);
        if pane.is_null() || entity_state(fields, app as usize, composer.handle[0]).is_null() {
            return false;
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if owner::drawn(app as usize, composer.channel, composer.view[0]) != composer.owner
            || pane.add(fields.editor).cast::<u64>().read_unaligned() != composer.handle[0]
            || attachments::removal().is_some_and(|tray| tray.channel(pane) != Some(composer.channel))
        {
            return false;
        }
        true
    }
}

fn target_for_attachment(channel: u64) -> Result<Composer, String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        owner::target(channel).ok_or_else(|| "Open the original chat before adding a file.".into())
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = channel;
        Err("File staging requires Windows x64.".into())
    }
}

pub(crate) fn attach_image(target: AttachmentTarget, owner: &str, bytes: Vec<u8>) -> Result<(), String> {
    let extension = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Gif) => "gif",
        _ => return Err("Expected a PNG or GIF.".into()),
    };
    let nonce = getrandom::u64().map_err(|e| e.to_string())?;
    attach_file(target, owner, &format!("image-{nonce:016x}.{extension}"), bytes, None)
}

fn queue_attachment(composer: Composer, ticket: u64, filename: String) -> bool {
    let queued = notifications::run_on_app(move |app| {
        if !delivery::pending(ticket) {
            return;
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        if composer.main_window().is_none() {
            return delivery::cancel(ticket);
        }
        // SAFETY: run_on_app hands us the App at the start of the main thread's flush.
        if !unsafe { still_open(app, composer) } {
            return delivery::cancel(ticket);
        }
        open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
            let Some(done) = delivery::claim(ticket, composer.account) else {
                return;
            };
            // SAFETY: update leases the current pane and its Context for the call.
            let added = unsafe { crate::patches::auto_zipper::add_generated(pane, cx, &filename) };
            let _ = done.send(added);
        });
        // A skipped update never claims the file.
        delivery::cancel(ticket);
    });
    if queued {
        notifications::wake();
    }
    queued
}

// Existing one-argument calls edit the active main chat. A malformed or
// unmounted explicit target must never redirect the text to that chat.
fn draft_channel(args: &Value) -> Result<Option<u64>, String> {
    let args = args.as_array().ok_or("missing text")?;
    let Some(channel) = args.get(1) else { return Ok(None) };
    id(channel)
        .map(Some)
        .ok_or_else(|| "invalid chat input channel".to_owned())
}

fn draft_target(args: &Value) -> Result<Composer, String> {
    let Some(channel) = draft_channel(args)? else {
        return active_composer().ok_or_else(|| "no active chat input".to_owned());
    };
    requested_target(channel).ok_or_else(|| "the requested chat input is not mounted".to_owned())
}

fn requested_target(channel: u64) -> Option<Composer> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        owner::target(channel)
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        active_composer().filter(|composer| composer.channel == channel)
    }
}

fn edit(
    args: &Value,
    scope: RequestScope,
    composer: Composer,
    edit: impl FnOnce(String) -> Edit,
) -> Result<Value, String> {
    let text = args[0]
        .as_str()
        .filter(|text| text.len() <= TEXT_LIMIT)
        .ok_or("the text is not a string of at most 32 KiB")?;
    let edit = edit(text.to_owned());
    queue_edit(composer, scope, move |app| {
        open_channel::update(app, composer.handle, EDITOR_TYPE, |state, cx| {
            // SAFETY: update leases this editor and its Context for the call.
            unsafe { in_editor(&edit, state.cast(), cx) };
        });
    })?;
    Ok(Value::Null)
}

fn queue_edit(
    composer: Composer,
    scope: RequestScope,
    run: impl FnOnce(*mut c_void) + Send + 'static,
) -> Result<(), String> {
    if WAITING.fetch_add(1, Ordering::AcqRel) >= MOST_EDITS {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        return Err("too many chat input edits are waiting".to_owned());
    }
    let queued = notifications::run_on_app(move |app| {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        if !scope.active() {
            return;
        }
        // SAFETY: run_on_app hands us the App at the start of the main thread's flush.
        if !unsafe { still_open(app, composer) } {
            return crate::log("composer: the chat input changed before an edit ran");
        }
        run(app);
    });
    if !queued {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        return Err("nothing runs on the main thread yet".to_owned());
    }
    notifications::wake();
    Ok(())
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn editable(message: &Value, author: &str) -> bool {
    const EPHEMERAL: u64 = 1 << 6;
    const VOICE_MESSAGE: u64 = 1 << 13;
    message["author"]["id"].as_str() == Some(author)
        && message["deleted"] != true
        && message["webhook_id"].is_null()
        && matches!(message["type"].as_u64(), Some(0 | 19))
        && message["flags"].as_u64().unwrap_or_default() & (EPHEMERAL | VOICE_MESSAGE) == 0
        && message["content"].as_str().is_some_and(|text| !text.is_empty())
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
pub(crate) fn editor_offset(image: &Image) -> Result<usize, String> {
    Ok(locate(image)?.editor)
}

fn snowflake(text: &str) -> Option<u64> {
    let id = text.parse().ok()?;
    (extensions::is_snowflake(id) && id.to_string() == text).then_some(id)
}

fn id(value: &Value) -> Option<u64> {
    snowflake(value.as_str()?)
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn reply_flags(author: &str, viewer: &str, kind: u64, requested: bool) -> (bool, bool) {
    // The message action suppresses pings on our own messages. It omits the
    // mention switch in private channels (and kind 18).
    let other = author != viewer;
    (requested && other, other && !matches!(kind, 1 | 3 | 18))
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn window_target(args: &Value) -> Option<Composer> {
    owner::target(id(&args[0])?)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn queue_window_edit(
    composer: Composer,
    scope: RequestScope,
    run: impl FnOnce(*mut c_void, *mut c_void) + Send + 'static,
) -> Result<(), String> {
    queue_edit(composer, scope, move |app| {
        if let Some(window) = composer.main_window() {
            run(app, window);
        }
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn drawn<T>(composer: Composer, read: impl FnOnce(&Pane) -> T) -> Option<T> {
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    panes
        .get(&composer.handle[0])
        .filter(|pane| pane.composer == composer)
        .map(read)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn register_controls() {
    use crate::patches::composer_reply::{Action, controls};

    if controls().is_none() || open_channel::update_entity().is_none() {
        return;
    }
    natives::register_scoped("focusComposer", |args, scope| {
        let (Some(composer), Some(controls)) = (window_target(args), controls()) else {
            return Ok(json!(false));
        };
        queue_window_edit(composer, scope, move |app, window| {
            open_channel::update(app, composer.handle, EDITOR_TYPE, |state, _| {
                // SAFETY: this RichTextState belongs to the current pane in the main window.
                unsafe { controls.focus(state, window, app) };
            });
        })?;
        Ok(json!(true))
    });
    natives::register_scoped("beginMessageReply", |args, scope| {
        let (Some(composer), Some(controls), Some(message), Some(requested)) =
            (window_target(args), controls(), id(&args[1]), args[2].as_bool())
        else {
            return Ok(json!(false));
        };
        let (Some(target), Some((revision, previous))) = (
            target::reply(composer.channel, message, requested),
            drawn(composer, |pane| (pane.revisions.reply, pane.reply)),
        ) else {
            return Ok(json!(false));
        };
        queue_window_edit(composer, scope, move |app, window| {
            if drawn(composer, |pane| pane.revisions.reply) != Some(revision)
                || target::reply(composer.channel, message, requested) != Some(target)
            {
                return;
            }
            open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
                // SAFETY: the pane is leased by update. Never overwrite a
                // reply chosen after the original request was queued.
                unsafe {
                    if controls.current(pane, cx) == Some(previous) {
                        controls.begin(pane, message, target.mention, target.can_mention, window, cx);
                    }
                }
            });
        })?;
        Ok(json!(true))
    });
    fn change(args: &Value, scope: RequestScope, action: Action) -> Result<Value, String> {
        let (Some(composer), Some(controls), Some(message)) = (window_target(args), controls(), id(&args[1])) else {
            return Ok(json!(false));
        };
        let Some((revision, Some(reply))) = drawn(composer, |pane| (pane.revisions.reply, pane.reply)) else {
            return Ok(json!(false));
        };
        if !action.available(message, reply) {
            return Ok(json!(false));
        }
        queue_window_edit(composer, scope, move |app, _| {
            if drawn(composer, |pane| pane.revisions.reply) != Some(revision) {
                return;
            }
            open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
                // SAFETY: update leases the current pane. The action reads its live reply before changing it.
                unsafe { controls.change(pane, cx, reply, action) };
            });
        })?;
        Ok(json!(true))
    }
    natives::register_scoped("clearComposerReply", |args, scope| change(args, scope, Action::Clear));
    natives::register_scoped("jumpToComposerReply", |args, scope| change(args, scope, Action::Jump));
    if controls().is_some_and(|controls| controls.can_jump_to_message()) {
        natives::register_scoped("jumpToComposerMessage", jump_to_message);
    }
    natives::register_scoped("setComposerReplyMention", |args, scope| {
        let Some(wanted) = args[2].as_bool() else {
            return Ok(json!(false));
        };
        change(args, scope, Action::Mention(wanted))
    });
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn jump_to_message(args: &Value, scope: RequestScope) -> Result<Value, String> {
    use crate::api::state;
    use crate::patches::{composer_reply::controls, sidebar_chat};

    let (Some(composer), Some(controls), Some(message)) = (window_target(args), controls(), id(&args[1])) else {
        return Ok(json!(false));
    };
    let sidebar = if composer.owner == Some(owner::Owner::Sidebar) {
        let Some(token) = sidebar_chat::current_view_token(composer.channel, composer.view[0]) else {
            return Ok(json!(false));
        };
        Some(token)
    } else {
        None
    };
    if let Some(expected) = args[2].as_str()
        && !sidebar.is_some_and(|token| expected.parse::<usize>().ok() == Some(token))
    {
        return Ok(json!(false));
    }
    let channel = composer.channel;
    let Some(guild) = state::visible_message_owner(channel, message) else {
        return Ok(json!(false));
    };
    queue_window_edit(composer, scope, move |app, _| {
        // SAFETY: this runs on the app thread after queue_edit revalidates the drawn view.
        if sidebar.is_some_and(|token| !unsafe { sidebar_chat::still_mounted(app, channel, token) })
            || state::visible_message_owner(channel, message) != Some(guild)
        {
            return;
        }
        open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
            // SAFETY: update leases the captured chat pane and its Context.
            unsafe { controls.jump_to_message(pane, channel, message, cx) };
        });
    })?;
    Ok(json!(true))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn request_message_jump(
    channel: &str,
    message: &str,
    mount: &str,
    scope: RequestScope,
    done: impl FnOnce(bool) + Send + 'static,
) {
    cold_jump::request(channel, message, mount, scope, done);
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn register_reply() {
    register_controls();
    natives::register("getComposerReply", |args| {
        let channel = id(&args[0]).ok_or("getComposerReply expects a channel id")?;
        let Some(composer) = owner::target(channel) else {
            return Ok(Value::Null);
        };
        let reply = drawn(composer, |pane| pane.reply).flatten();
        Ok(reply.map_or(Value::Null, crate::patches::composer_reply::Reply::describe))
    });
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn register_message_edit() {
    use crate::patches::edit_attachments::{
        cancel,
        lifecycle::{self, InlineEdit},
    };
    if FIELDS.get().is_none() || open_channel::update_entity().is_none() || attachments::removal().is_none() {
        return;
    }
    if cancel::available() {
        natives::register_scoped("cancelMessageEdit", |args, scope| {
            let (Some(composer), Some(message)) = (window_target(args), id(&args[1])) else {
                return Ok(json!(false));
            };
            let Some((revision, Some(edit))) = drawn(composer, |pane| (pane.revisions.edit, pane.edit)) else {
                return Ok(json!(false));
            };
            let Some(request) = cancel::Request::capture(composer.channel, composer.view[0], message, edit) else {
                return Ok(json!(false));
            };
            queue_window_edit(composer, scope, move |app, _| {
                if drawn(composer, |pane| pane.revisions.edit) != Some(revision) {
                    return;
                }
                open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
                    // SAFETY: queue_window_edit validated the active channel and
                    // update leases that exact native pane and Context.
                    unsafe { request.run(pane, cx) };
                });
            })?;
            Ok(json!(true))
        });
    }
    natives::register_scoped("beginMessageEdit", |args, scope| {
        let message = id(&args[1]).ok_or("invalid message id")?;
        let Some(composer) = window_target(args) else {
            return Ok(json!(false));
        };

        let Some(author) = target::edit(composer.channel, message) else {
            return Ok(json!(false));
        };
        let Some((revision, Some(InlineEdit::Idle))) = drawn(composer, |pane| (pane.revisions.edit, pane.edit)) else {
            return Ok(json!(false));
        };
        queue_window_edit(composer, scope, move |app, window| {
            if drawn(composer, |pane| pane.revisions.edit) != Some(revision)
                || target::edit(composer.channel, message) != Some(author)
            {
                return;
            }
            open_channel::update(app, composer.view, PANE_TYPE, |pane, cx| {
                // SAFETY: update leases this pane and its Context. The native
                // begin action drops any existing inline draft, so recheck.
                unsafe {
                    if lifecycle::writable(pane.cast()) == Some(InlineEdit::Idle) {
                        crate::patches::edit_attachments::begin_edit(pane.cast(), message, window, cx);
                    }
                }
            });
        })?;
        Ok(json!(true))
    });
}

pub fn install(image: &Image) -> String {
    natives::register("getDraft", |args| {
        let channel: u64 = args[0]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("getDraft expects a channel id")?;
        Ok(Value::String(read_draft(channel, saved_drafts).unwrap_or_default()))
    });
    natives::register("getDrafts", |_| {
        let Some((account, user)) = draft_owner() else {
            return Ok(Value::Array(Vec::new()));
        };
        Ok(current_drafts(account, saved_drafts(user))
            .iter()
            .filter(|(_, draft)| !draft.text.is_empty())
            .map(|(channel, draft)| {
                json!({ "channelId": channel.to_string(), "draft": draft.text, "timestamp": draft.timestamp })
            })
            .collect())
    });
    if !cfg!(target_arch = "x86_64") {
        return if FIELDS.get().is_some() {
            "composer: live drafts"
        } else {
            "composer: saved drafts only"
        }
        .to_owned();
    }
    let fields = match locate(image) {
        Ok(fields) => FIELDS.get_or_init(|| fields),
        Err(error) => return format!("composer: drafts only from drafts.json, {error}"),
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    entity::install(fields.lookup, fields.entities);
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(&render) = super::chat_buttons::COMPOSER_RENDER.get() {
        if let Err(error) = owner::install(image) {
            crate::log(&format!("composer: sidebar targeting unavailable, {error}"));
        }
        observe::install();
        if let Err(error) = attachments::install(image, render) {
            crate::log(&format!("composer: attachment observation unavailable, {error}"));
        }
        if let Err(error) = voice::install(image, render, fields) {
            crate::log(&format!("composer: voice recorder control unavailable, {error}"));
        }
        match crate::patches::composer_reply::install(image, render, fields.editor) {
            Ok(()) => register_reply(),
            Err(error) => crate::log(&format!("composer: reply observation unavailable, {error}")),
        }
        if let Err(error) = escape_reply::install(image) {
            crate::log(&format!("composer: sidebar Escape routing unavailable, {error}"));
        }
    }
    let edits = match (locate_edits(image, fields.text), open_channel::update_entity()) {
        (Ok(edits), Some(_)) => {
            let edits = EDITS.get_or_init(|| edits);
            #[cfg(all(windows, target_arch = "x86_64"))]
            if let Err(error) = select::install(image, fields.text, edits) {
                crate::log(&format!("composer: selection changes unavailable, {error}"));
            }
            #[cfg(all(windows, target_arch = "x86_64"))]
            if let Err(error) = submit::install(image, fields) {
                crate::log(&format!("composer: submit interception unavailable, {error}"));
            }
            #[cfg(target_arch = "x86_64")]
            natives::register("getComposerSelection", |args| {
                let channel = id(&args[0]).ok_or("getComposerSelection expects a channel id")?;
                #[cfg(windows)]
                let target = owner::target(channel);
                #[cfg(not(windows))]
                let target =
                    latest(&PANES.lock().unwrap_or_else(|e| e.into_inner()), channel).map(|pane| pane.composer);
                Ok(target
                    .and_then(selection)
                    .map_or(Value::Null, |[start, end]| json!({ "start": start, "end": end })))
            });
            natives::register_scoped("insertText", |args, scope| {
                edit(args, scope, draft_target(args)?, Edit::Insert)
            });
            natives::register_scoped("setDraft", |args, scope| {
                edit(args, scope, draft_target(args)?, Edit::Set)
            });
            natives::register_scoped("replaceLastInDraft", |args, scope| {
                let channel = draft_channel(args)?.ok_or("missing channel")?;
                let Some(composer) = requested_target(channel) else {
                    return Ok(Value::Null);
                };
                let draft = args[2]
                    .as_str()
                    .filter(|s| s.len() <= TEXT_LIMIT)
                    .ok_or("invalid draft")?;
                let needle = args[3]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing text to replace")?;
                let Some(start) = draft.rfind(needle) else {
                    return Ok(Value::Null);
                };
                edit(args, scope, composer, |text| Edit::Replace {
                    draft: draft.to_owned(),
                    start,
                    end: start + needle.len(),
                    text,
                })
            });
            format!("edits through {:#x}", edits.replace - image.base)
        }
        (Ok(_), None) => "no edits, update_entity was not found".to_owned(),
        (Err(error), _) => format!("no edits, {error}"),
    };
    format!(
        "composer: reads the editor at pane+{:#x}, text at +{:#x}, {edits}",
        fields.editor, fields.text
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn live_drafts_survive_reconnects_but_not_account_changes() {
        use crate::api::state;

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        super::DRAFTS.lock().unwrap().mounted.insert(
            1,
            super::Draft {
                text: "private".into(),
                timestamp: 1,
            },
        );
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        assert_eq!(super::DRAFTS.lock().unwrap().mounted[&1].text, "private");
        super::DRAFTS.lock().unwrap().closed.insert(2, super::Draft::default());
        state::ingest("READY", r#"{"user":{"id":"200"}}"#);
        let empty = {
            let cache = super::DRAFTS.lock().unwrap();
            cache.mounted.is_empty() && cache.closed.is_empty()
        };
        state::reset();
        assert!(empty);
    }

    #[test]
    fn mounted_draft_reads_skip_storage_and_recheck_the_account_after_a_miss() {
        use super::{DRAFTS, Draft, parse_drafts, read_draft};
        use crate::api::state;

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let unexpected = |_| -> std::collections::HashMap<u64, Draft> {
            panic!("a mounted or signed-out lookup must not request saved drafts")
        };
        state::reset();
        assert_eq!(read_draft(1, unexpected), None);
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        {
            let mut live = DRAFTS.lock().unwrap();
            live.mounted.insert(
                1,
                Draft {
                    text: "active".into(),
                    timestamp: 10,
                },
            );
            live.mounted.insert(2, Draft::default());
        }
        assert_eq!(read_draft(1, unexpected).as_deref(), Some("active"));
        assert_eq!(read_draft(2, unexpected).as_deref(), Some(""));

        let saved = r#"{"3:0":{"draft":"saved","timestamp_ms":11}}"#;
        let text = read_draft(3, |user| {
            assert_eq!(user, 100);
            assert!(DRAFTS.try_lock().is_ok());
            parse_drafts(saved)
        });
        assert_eq!(text.as_deref(), Some("saved"));
        let stale = read_draft(3, |_| {
            let previous = parse_drafts(saved);
            state::ingest("READY", r#"{"user":{"id":"200"}}"#);
            previous
        });
        state::reset();
        assert!(stale.is_none());
    }

    #[test]
    fn a_cleared_input_overrides_its_saved_draft_and_keeps_unopened_channels() {
        let saved = r#"{
            "1:0":{"draft":"old","timestamp_ms":10},
            "2:0":{"draft":"unopened","timestamp_ms":20},
            "3:1":{"draft":"edit","timestamp_ms":30}
        }"#;
        let mut live = super::DraftCache::default();
        live.closed.insert(
            1,
            super::Draft {
                text: String::new(),
                timestamp: 11,
            },
        );
        let drafts = super::merge_drafts(super::parse_drafts(saved), &mut live);
        assert!(drafts[&1].text.is_empty());
        assert_eq!(drafts[&2].text, "unopened");
        assert!(!drafts.contains_key(&3));
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn full_draft_mirror_keeps_every_mounted_editor_and_moves_reused_panes() {
        use super::{Draft, DraftCache, MOST_CHANNELS, MOST_PANES, merge_drafts};

        let mut cache = DraftCache::default();
        for id in 1..=MOST_CHANNELS as u64 {
            cache.closed.insert(
                id,
                Draft {
                    text: format!("saved {id}"),
                    timestamp: id,
                },
            );
        }
        let first = MOST_CHANNELS as u64 + 1;
        for id in first..first + MOST_PANES as u64 {
            cache.mount(id, |channel| channel >= first);
            cache.mounted.get_mut(&id).unwrap().text = format!("live {id}");
        }
        assert_eq!(cache.closed.len(), MOST_CHANNELS);
        assert_eq!(cache.mounted.len(), MOST_PANES);
        let saved = format!(r#"{{"{first}:0":{{"draft":"stale","timestamp_ms":900}}}}"#);
        let all = merge_drafts(super::parse_drafts(&saved), &mut cache);
        for id in first..first + MOST_PANES as u64 {
            assert_eq!(all[&id].text, format!("live {id}"));
        }
        let next = first + MOST_PANES as u64;
        cache.mount(next, |channel| channel != first);
        assert_eq!(cache.mounted.len(), MOST_PANES);
        assert_eq!(cache.closed.len(), MOST_CHANNELS);
        assert_eq!(cache.closed[&first].text, format!("live {first}"));
        assert!(!cache.closed.contains_key(&1));
        assert!(cache.mounted[&next].text.is_empty());
        cache.mount(first, |channel| channel != next);
        assert_eq!(cache.mounted[&first].text, format!("live {first}"));
        assert!(!cache.closed.contains_key(&first));
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn pending_clears_survive_cache_pressure_and_stale_disk_snapshots() {
        use super::{Draft, DraftCache, MOST_CHANNELS, merge_drafts};

        let mut cache = DraftCache::default();
        for id in 1..=MOST_CHANNELS as u64 {
            cache.closed.insert(
                id,
                Draft {
                    text: String::new(),
                    timestamp: 11,
                },
            );
        }
        let overflow = MOST_CHANNELS as u64 + 1;
        cache.mount(overflow, |_| true);
        cache.mounted.get_mut(&overflow).unwrap().text = "active".into();
        let saved = r#"{
            "1:0":{"draft":"stale","timestamp_ms":10},
            "2:0":{"draft":"same tick","timestamp_ms":11},
            "9999:0":{"draft":"unopened","timestamp_ms":1}
        }"#;
        let drafts = merge_drafts(super::parse_drafts(saved), &mut cache);
        assert!(drafts[&1].text.is_empty());
        assert!(drafts[&2].text.is_empty());
        assert_eq!(drafts[&9999].text, "unopened");
        assert_eq!(drafts[&overflow].text, "active");
        cache.close(overflow);
        assert_eq!(cache.closed.len(), MOST_CHANNELS);
        assert!(!cache.closed.contains_key(&overflow));
        assert!(
            merge_drafts(super::parse_drafts("invalid"), &mut cache)[&1]
                .text
                .is_empty()
        );
        assert!(merge_drafts(super::parse_drafts("{}"), &mut cache)[&2].text.is_empty());
        let acknowledged = r#"{
            "1:0":{"draft":"","timestamp_ms":11},
            "2:0":{"draft":"typed later","timestamp_ms":12}
        }"#;
        let current = merge_drafts(super::parse_drafts(acknowledged), &mut cache);
        assert!(current[&1].text.is_empty());
        assert_eq!(current[&2].text, "typed later");
        assert_eq!(cache.closed.len(), MOST_CHANNELS - 2);
    }

    #[test]
    fn explicit_draft_channels_never_fall_back_to_the_main_editor() {
        use serde_json::json;
        assert_eq!(super::draft_channel(&json!(["text"])), Ok(None));
        let channel = 123_456_789_012_345_678u64;
        assert_eq!(
            super::draft_channel(&json!(["text", channel.to_string()])),
            Ok(Some(channel))
        );
        for invalid in [
            json!(null),
            json!(""),
            json!(channel),
            json!("0"),
            json!("oops"),
            json!(format!("+{channel}")),
            json!(format!("0{channel}")),
        ] {
            assert!(super::draft_channel(&json!(["text", invalid])).is_err());
        }
    }

    #[test]
    fn plain_paste_accepts_only_standalone_web_links() {
        for text in ["https://example.org/a(b)?x=1#part", "http://localhost:8080/path"] {
            assert!(super::is_link(text), "{text}");
        }
        for text in [
            "https://",
            "look https://example.org",
            "https://a.org\nhttps://b.org",
            "[link](https://example.org)",
            "file:///local",
        ] {
            assert!(!super::is_link(text), "{text}");
        }
    }

    #[test]
    fn mentions_follow_native_channel_scope_and_never_ping_the_viewer() {
        for kind in [0, 5, 11, 12] {
            assert_eq!(super::reply_flags("1", "2", kind, true), (true, true));
            assert_eq!(super::reply_flags("1", "2", kind, false), (false, true));
        }
        for kind in [1, 3, 18] {
            assert_eq!(super::reply_flags("1", "2", kind, true), (true, false));
        }
        assert_eq!(super::reply_flags("1", "1", 0, true), (false, false));
    }

    #[test]
    fn only_owned_editable_messages_can_open_the_native_editor() {
        use serde_json::json;

        let author = "848339671629299742";
        let mut message = json!({ "author": { "id": author }, "type": 0, "content": "draft" });
        assert!(super::editable(&message, author));
        assert!(!super::editable(&message, "1"));
        message["type"] = json!(19);
        assert!(super::editable(&message, author));
        for (field, value) in [
            ("type", json!(2)),
            ("deleted", json!(true)),
            ("flags", json!(64)),
            ("flags", json!(8192)),
            ("webhook_id", json!("1")),
            ("content", json!("")),
        ] {
            let mut invalid = message.clone();
            invalid[field] = value;
            assert!(!super::editable(&invalid, author), "{field}");
        }
    }

    #[test]
    fn a_caret_moves_without_changing_the_selected_range() {
        assert_eq!(super::selected_range(Some([1, 1])), super::selected_range(Some([5, 5])));
        assert_eq!(super::selected_range(Some([1, 5])), [1, 5]);
        assert_eq!(super::selected_range(None), [0, 0]);
    }

    #[test]
    fn selection_offsets_use_utf16_and_reject_partial_characters() {
        let text = "a🦀é";
        assert_eq!(super::selection_offsets(text, [0, 0]), Some([0, 0]));
        assert_eq!(super::selection_offsets(text, [1, 5]), Some([1, 3]));
        assert_eq!(super::selection_offsets(text, [5, 5]), Some([3, 3]));
        assert_eq!(super::selection_offsets(text, [5, 7]), Some([3, 4]));
        for invalid in [[1, 2], [2, 5], [7, 5], [7, 8]] {
            assert_eq!(super::selection_offsets(text, invalid), None);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn selections_and_queued_targets_stay_with_the_original_account_and_channel() {
        use super::{ACCOUNT, Composer, DRAFTS, Draft, Instant, Ordering, PANES, Pane, latest, selection};
        use crate::api::state;

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        let main = 100_000_000_000_000_001;
        let side = main + 1;
        let remember = |channel, editor, range| {
            let composer = Composer {
                account: ACCOUNT.load(Ordering::Acquire),
                mount: 0,
                channel,
                #[cfg(windows)]
                window: 42,
                #[cfg(windows)]
                owner: Some(super::owner::Owner::Main),
                view: [editor + 1, 0, 0, 0],
                handle: [editor, 0, 0, 0],
            };
            let mut panes = PANES.lock().unwrap();
            let composer = super::identify_mount(composer, &mut panes);
            panes.insert(
                editor,
                Pane {
                    composer,
                    selection: Some(range),
                    #[cfg(windows)]
                    marked: false,
                    #[cfg(windows)]
                    attachments: None,
                    #[cfg(windows)]
                    sticker: super::attachments::Sticker::Unknown,
                    #[cfg(windows)]
                    recorder: None,
                    #[cfg(windows)]
                    reply: None,
                    #[cfg(windows)]
                    edit: None,
                    #[cfg(windows)]
                    revisions: Default::default(),
                    #[cfg(windows)]
                    pending_change: None,
                    seen: Instant::now(),
                },
            );
            composer
        };
        let original = remember(main, 1, [1, 5]);
        let second = remember(side, 3, [0, 0]);
        assert_eq!(super::mounted_composer(0, 0), None);
        assert_eq!(super::mounted_composer(main, 0), None);
        assert_eq!(super::mounted_composer(main, main), Some(original));
        #[cfg(windows)]
        {
            use crate::patches::edit_attachments::lifecycle::InlineEdit;

            assert!(original.in_window(42));
            assert!(!original.in_window(0));
            assert!(!original.in_window(43));
            assert_ne!(original, Composer { window: 43, ..original });

            let mut panes = PANES.lock().unwrap();
            let main = panes.get_mut(&original.handle[0]).unwrap();
            let view = original.view[0];
            assert_eq!(super::matching_edit(main, view, 30, 40), None);
            main.edit = Some(InlineEdit::Active {
                message: 30,
                editor: 40,
            });
            assert_eq!(super::matching_edit(main, view, 30, 40), Some(original.mount));
            assert_eq!(super::matching_edit(main, second.view[0], 30, 40), None);
            assert_eq!(super::matching_edit(main, view, 31, 40), None);
            assert_eq!(super::matching_edit(main, view, 30, 41), None);
            // The inline editor borrows its own handle on this same pane.
            assert_eq!(super::identify_mount(original, &mut panes), original);
            assert_eq!(
                super::matching_edit(&panes[&original.handle[0]], view, 30, 40),
                Some(original.mount)
            );
            panes.get_mut(&original.handle[0]).unwrap().edit = None;
        }
        assert_eq!(super::mounted_composer(side, main), None);
        assert_eq!(super::mounted_composer(main, side), None);
        assert_eq!(super::mounted_composer(side, side), Some(second));
        DRAFTS.lock().unwrap().mounted.insert(
            main,
            Draft {
                text: "a🦀".into(),
                timestamp: 1,
            },
        );
        let target = |channel| latest(&PANES.lock().unwrap(), channel).map(|pane| pane.composer);
        assert_eq!(target(main), Some(original));
        assert_eq!(target(side + 1), None);
        assert_eq!(selection(original), Some([1, 3]));
        assert_eq!(selection(second), Some([0, 0]));
        assert_eq!(target(side + 1).and_then(selection), None);
        #[cfg(windows)]
        for previous in [
            Composer {
                owner: Some(super::owner::Owner::Sidebar),
                ..original
            },
            Composer { window: 43, ..original },
        ] {
            assert_eq!(selection(previous), None);
        }
        assert_eq!(remember(side, 3, [0, 0]), second);
        super::forget_channel(side);
        assert_eq!(selection(second), None);
        let reopened = remember(side, 3, [0, 0]);
        assert_eq!(selection(second), None);
        assert_eq!(selection(reopened), Some([0, 0]));
        assert_ne!(reopened.mount, second.mount);
        assert_eq!(
            reopened,
            Composer {
                mount: reopened.mount,
                ..second
            }
        );
        assert_ne!(target(side), Some(second));
        assert_eq!(target(side), Some(reopened));
        assert_eq!(target(main), Some(original));
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        assert_eq!(target(main), Some(original));
        #[cfg(windows)]
        {
            // The channel header stays put while its cached editor changes
            // twice. The old A must not become the current A again.
            let replacement = remember(main, 7, [0, 0]);
            assert_eq!(target(main), Some(replacement));
            assert_eq!(super::drawn(original, |_| ()), None);
            assert_eq!(selection(original), None);
            let returned = remember(main, 1, [1, 5]);
            assert_ne!(returned.mount, original.mount);
            assert_eq!(target(main), Some(returned));
            assert_eq!(super::drawn(replacement, |_| ()), None);
            assert_eq!(super::drawn(original, |_| ()), None);
            assert_eq!(selection(returned), Some([1, 3]));
            assert_eq!(selection(original), None);
            assert_eq!(target(side), Some(reopened));
            assert_eq!(selection(reopened), Some([0, 0]));
        }
        state::ingest("USER_UPDATE", r#"{"id":"200"}"#);
        assert_eq!(target(main), None);
        assert_eq!(selection(original), None);
        assert_ne!(remember(main, 1, [0, 0]), original);
        assert_eq!(selection(original), None);
        state::reset();
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn composer_observation_skips_secondary_windows_before_touching_drafts() {
        use super::Composer;
        assert!(Composer::observe_window(42, 0));
        assert!(Composer::observe_window(42, 42));
        assert!(!Composer::observe_window(0, 0));
        assert!(!Composer::observe_window(0, 42));
        assert!(!Composer::observe_window(43, 42));
    }

    #[test]
    fn selection_uses_javascript_string_lengths() {
        let text = "a🦀é";
        assert_eq!(super::selection_length(text, [1, 5]), 2);
        assert_eq!(super::selection_length(text, [1, 7]), 3);
        assert_eq!(super::selection_length(text, [2, 5]), 0);
        assert_eq!(super::selection_length(text, [5, 5]), 0);
        assert_eq!(super::selection_length(text, [0, 8]), 0);
    }

    #[test]
    fn locates_the_chat_input() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let fields = super::locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
            let mut pins = Pins::open(&image, "composer");
            pins.pin("pane_editor_offset", Offset(fields.editor));
            pins.address("entity_lookup", fields.lookup);
            pins.pin("app_entities_offset", Offset(fields.entities));
            pins.pin("editor_text_offset", Offset(fields.text));
            let edits = super::locate_edits(&image, fields.text).unwrap_or_else(|error| panic!("{variable}: {error}"));
            assert!(edits.paste_plain, "{variable}: paste does not call replace");
            pins.address("editor_replace", edits.replace);
            pins.pin("editor_marked_tag_offset", Offset(edits.marked_tag));
            pins.pin("editor_marked_offset", Offset(edits.marked));
            pins.pin("editor_selection_offset", Offset(edits.selection));
        }
    }
}

#[cfg(any(test, target_arch = "aarch64"))]
pub(super) fn arm64_fields(image: &Image, caller: usize, render: usize) -> Result<Fields, String> {
    use crate::utils::flow::{Root, Value};

    crate::utils::arguments::forwards(image, caller, 8).map_err(|err| err.describe("composer render caller"))?;
    let (_, end) = image.function_bounds(caller).ok_or("composer caller bounds missing")?;
    flow::walk_with_output(image, caller, end, |insn, state| {
        if matches!(insn.op, Op::Call(Target::Direct(target)) if target == render)
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Argument(1)
            && state.argument(4) == Value::Argument(4)
            && state.value(ops::Reg(8)) == Value::Output
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("composer caller does not forward the pane, channel, context and output")?;

    let fields = locate(image)?;
    let (_, end) = image.function_bounds(render).ok_or("composer render bounds missing")?;
    let entities = Value::Offset {
        from: Holder::Loaded {
            from: Root::Argument(4),
            offset: 0,
        },
        offset: fields.entities as i64,
    };
    flow::walk_with_output(image, render, end, |insn, state| {
        if matches!(insn.op, Op::Call(Target::Direct(target)) if target == fields.lookup)
            && state.argument(0) == entities
            && loaded(state.argument(1), Holder::Argument(0)) == Some((fields.editor as i64, 4))
            && loaded(state.argument(2), Holder::Argument(0)) == Some((fields.editor as i64 + 4, 4))
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("composer render does not look up the typing editor")?;
    Ok(fields)
}
