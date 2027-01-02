//! Rich previews for message link tooltips, on unless `EQUICORD_LINK_PREVIEW=0`. A text tooltip leaves the
//! content builder pair of its trigger record null. A plan captured while the source row rendered
//! is turned into an owned `Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>`
//! that renders Phoenix's own preview row for the linked message. Every call
//! rechecks the pane, the account session and the cached target. Anything
//! unavailable leaves the text tooltip alone or draws its plain label.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::preview_cache::{self, Cache};
use super::preview_renderer::{self, Native};
use super::{Link, TOOLTIP, WORD, direct_call, functions_referencing, markup_code, stack};
use crate::api::{SharedString, state};
use crate::components::gpui::{self, Gpui};
use crate::patches::gateway;
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

use super::super::spoiler_pane::{self, RowLayout};

/// Display mode and flag of the options record. The mode is a seven-variant
/// enum (the renderer's cache compares it through a bounded jump table);
/// variants 1 and 4 carry no flag. The body builder keeps the flag only for
/// mode 0 and treats every other mode as set. Mode 0 without the flag drew
/// live as a continuation row (no avatar, name or time), so the flag is set.
pub(super) const MODE: u8 = 0;
pub(super) const FLAG: u8 = 1;
/// The preview never grows past this, so a long message stays on screen.
const MAX_SIZE: [f32; 2] = [440.0, 360.0];
/// The tooltip lays its content out at min-content, so a minimum width only
/// stretched the box while the row inside still wrapped after a few words.
/// A definite width is what the row's text wraps against.
const WIDTH: f32 = 420.0;
/// Mana's tooltip chrome caps its own box at 190 or 200 px (0xa7021c0 on
/// 2.0.102170) whatever the content asks for, and the wider preview spills
/// past it over the chat. The frame paints its own floating surface so the
/// spill reads as one popup instead of text over the row below.
const SURFACE: &str = "background-surface-highest";
const SURFACE_LIGHT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const SURFACE_DARK: [f32; 4] = [0.67, 0.07, 0.13, 1.0];
const EDGE: &str = "border-subtle";
const EDGE_FALLBACK: [f32; 4] = [0.65, 0.05, 0.65, 0.18];
const RADIUS: f32 = 8.0;
const INSET: f32 = 4.0;
/// Space kept free between the frame and the window edge, and the smallest frame drawn.
const EDGE_MARGIN: f32 = 12.0;
const MIN_WIDTH: f32 = 160.0;
const MIN_HEIGHT: f32 = 80.0;
/// How far the chrome pads its content slot, per side in top, right, bottom, left order. Measured on
/// 2.0.102170 at 100% zoom; the right side is already covered by the frame spilling past the chrome.
const CHROME_PULL: [f32; 4] = [8.0, 0.0, 8.0, 11.0];
const ENABLE: &str = "EQUICORD_LINK_PREVIEW";
const MESSAGE_BYTES: usize = 4096;
const MAX_PLANS: usize = 64;
const MAX_ROWS: usize = 256;
const FENCE: char = '\u{2063}';

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var_os(ENABLE).is_some_and(|value| value == "0"))
}

struct Runtime {
    native: Native,
    cache: Cache,
    layout: RowLayout,
    id: usize,
    size: usize,
    slot: Slot,
}

/// Where the content builder pair sits: `input` in the constructor's
/// options, `trigger` in the record it builds, whose label is at `text`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub(super) input: usize,
    pub(super) trigger: usize,
    pub(super) text: usize,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static MAKE: AtomicUsize = AtomicUsize::new(0);
static ATTACH: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicU32 = AtomicU32::new(1);
static REFUSALS: AtomicU32 = AtomicU32::new(0);

// Draws repeat every frame. Log each distinct situation once.
fn trace_once(key: String, detail: impl FnOnce() -> String) {
    thread_local! {
        static SEEN: RefCell<std::collections::HashSet<String>> = RefCell::default();
    }
    let fresh = SEEN.with_borrow_mut(|seen| {
        if seen.len() >= 256 {
            seen.clear();
        }
        seen.insert(key)
    });
    if fresh {
        crate::log(&format!("link preview {}", detail()));
    }
}

// A refused tooltip is asked again every frame. Log each reason once per
// target, and at most a few overall.
fn refuse(plan: &Plan, reason: &str) -> bool {
    let key = format!("refused {reason} {}/{}", plan.channel, plan.message);
    if REFUSALS.load(Ordering::Relaxed) < 16 {
        trace_once(key, || {
            REFUSALS.fetch_add(1, Ordering::Relaxed);
            format!("refused: {reason}")
        });
    }
    false
}

type CloneRow = unsafe extern "C-unwind" fn(*mut u8, *const u8) -> usize;
type DropRow = unsafe extern "C-unwind" fn(*mut u8);

// The mounted descriptor points into the row's Rc<RowCx>, which only lives
// while the row renders; a later pass, such as a header accessory, can run
// after Phoenix freed it. So the row is cloned while it renders, into a value
// we own, and every plan clones that owned value. Each owned value is
// released through the RowCx drop glue exactly once: when it is replaced,
// when the table is cleared, or never at thread exit (it leaks then, so no
// Phoenix code runs during teardown).
struct RowEntry {
    value: Vec<u64>,
    state: usize,
    view: usize,
    account: u64,
}

/// The owned rows by message, and the account generation they belong to.
#[derive(Default)]
struct Rows(HashMap<u64, RowEntry>, u64);

impl Rows {
    /// Keep an owned clone of the row `message` that renders now. An entry
    /// for the same ChatState, entity and account is kept as it is. The
    /// first row of another account releases every row of the previous one,
    /// so its clones stop holding that account's panes.
    fn remember(
        &mut self,
        message: u64,
        (state, view, account): (usize, usize, u64),
        size: usize,
        clone: impl FnOnce(*mut u8),
        release: impl Fn(*mut u8),
    ) {
        if self.1 != account {
            self.clear(&release);
            self.1 = account;
        }
        if self
            .0
            .get(&message)
            .is_some_and(|row| (row.state, row.view, row.account) == (state, view, account))
        {
            return;
        }
        if self.0.len() >= MAX_ROWS {
            self.clear(&release);
        }
        let mut value = vec![0u64; size.div_ceil(WORD)];
        clone(value.as_mut_ptr().cast());
        let row = RowEntry {
            value,
            state,
            view,
            account,
        };
        if let Some(mut old) = self.0.insert(message, row) {
            release(old.value.as_mut_ptr().cast());
        }
    }

    fn clear(&mut self, release: impl Fn(*mut u8)) {
        for (_, mut row) in self.0.drain() {
            release(row.value.as_mut_ptr().cast());
        }
    }
}

thread_local! {
    static ROWS: RefCell<Rows> = RefCell::default();
}

static PLANS: Mutex<Vec<(u32, Plan)>> = Mutex::new(Vec::new());

struct Plan {
    account: u64,
    channel: u64,
    message: u64,
    guild: Option<u64>,
    state: usize,
    view: usize,
    value: Vec<u64>,
    /// Built for a `message_link_tooltip` rule rather than a plugin icon, so
    /// it also needs that rule to stay visible.
    rule: bool,
    /// The tooltip text without its key, drawn when the preview cannot be.
    label: String,
}

impl Plan {
    // What both the injection and every draw require. The guild is the one
    // the plan step read from the cached target, through the same lookup.
    fn available(&self) -> Result<(), &'static str> {
        if self.account != state::account_generation() {
            return Err("the account changed");
        }
        if self.rule && !extensions::has_visible_slot("message_link_tooltip") {
            return Err("the link tooltip rule is gone");
        }
        if !state::message_link_target_available(self.channel, self.message, self.guild) {
            return Err("target is not cached, hidden or moved");
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static PLANS_DROPPED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl Drop for Plan {
    fn drop(&mut self) {
        #[cfg(test)]
        PLANS_DROPPED.set(PLANS_DROPPED.get() + 1);
        let Some(rt) = RUNTIME.get() else { return };
        // SAFETY: the value was produced by the native clone of this very
        // RowCx type, and its drop glue releases the copied Weak.
        release_row(rt, self.value.as_mut_ptr().cast());
    }
}

fn release_row(rt: &Runtime, value: *mut u8) {
    // SAFETY: only values the native RowCx clone produced reach here, once.
    let glue: DropRow = unsafe { std::mem::transmute(rt.native.drop_row) };
    unsafe { glue(value) };
}

pub(in crate::plugin_api::message_decorations) fn remember_row(row: *const u8, descriptor: usize) {
    let Some(rt) = RUNTIME.get() else { return };
    // Plugin accessories describe their links through their own icons, so
    // no slot is required. The enable flag already gates the whole runtime.
    if descriptor == 0 {
        return;
    }
    let (message, _) = super::super::extract_row_ids(row);
    if message == 0 {
        return;
    }
    // SAFETY: MessageRow::render passes a live four word descriptor.
    let (state, view) = match unsafe { rt.layout.mounted(descriptor as *const usize) } {
        Ok(mounted) => mounted,
        Err(reason) => {
            static ROWS_REFUSED: AtomicU32 = AtomicU32::new(0);
            if ROWS_REFUSED.fetch_add(1, Ordering::Relaxed) < 16 {
                // Ids and descriptor words stay out of the log. The reason names the failed check.
                crate::log(&format!("link preview row not remembered, {reason}"));
            }
            return;
        }
    };
    if rt.size > 1 << 12 || rt.id < 2 * WORD {
        return;
    }
    // SAFETY: the same check read these words.
    let [_, data, ..] = unsafe { (descriptor as *const [usize; 4]).read_unaligned() };
    let identity = (state, view, state::account_generation());
    // SAFETY: the clone takes the destination and the borrowed RowCx value,
    // which the Rc at `data` holds alive while this row renders.
    // SAFETY: clone_row was located and validated for this build's row-clone signature.
    let clone: CloneRow = unsafe { std::mem::transmute(rt.native.clone_row) };
    let fresh = |into: *mut u8| {
        // SAFETY: `into` is sized for rt.size and the source row lives in the held native data.
        unsafe { clone(into, (data + 2 * WORD) as *const u8) };
    };
    let _ = ROWS.try_with(|rows| {
        let Ok(mut rows) = rows.try_borrow_mut() else { return };
        rows.remember(message, identity, rt.size, fresh, |value| release_row(rt, value));
    });
}

fn token(id: u32) -> String {
    let bits = (0..32)
        .rev()
        .map(|n| if id >> n & 1 == 1 { '\u{200c}' } else { '\u{200b}' });
    std::iter::once(FENCE)
        .chain(bits)
        .chain(std::iter::once(FENCE))
        .collect()
}

fn token_of(text: &str) -> Option<u32> {
    let inner = text.strip_suffix(FENCE)?;
    let mut chars = inner.chars().rev();
    let mut id = 0u32;
    for n in 0..32 {
        id |= match chars.next()? {
            '\u{200b}' => 0,
            '\u{200c}' => 1,
            _ => return None,
        } << n;
    }
    (chars.next()? == FENCE).then_some(id)
}

/// Append an invisible key for the preview plan to the tooltip text. The
/// trigger constructor swaps the plain text for the preview when it finds it.
pub(super) fn decorate(link: &Link, text: String) -> String {
    decorate_for(link, text, true)
}

fn decorate_for(link: &Link, text: String, rule: bool) -> String {
    let Some(rt) = RUNTIME.get() else { return text };
    match std::panic::catch_unwind(AssertUnwindSafe(|| plan(rt, link, rule))) {
        Ok(Some(key)) => text + &token(key),
        _ => {
            trace_once(format!("no plan {}", link.source), || {
                "no plan: the source has no remembered RowCx or it is not mounted".to_owned()
            });
            text
        }
    }
}

/// Tooltip text for a plugin icon that describes another message. `source`
/// is the row that draws the icon. Only a cached target is previewed.
pub(crate) fn decorate_ids(source: u64, channel: u64, message: u64, text: &str) -> String {
    let skip = |why: &str| {
        trace_once(format!("{why} {source} {channel}/{message}"), || {
            format!("icon skipped, {why}")
        });
        text.to_string()
    };
    if ![source, channel, message].into_iter().all(extensions::is_snowflake) {
        return skip("invalid ids");
    }
    if source == message {
        return skip("target is the source");
    }
    // The guild comes from the cached message's own channel, never a guess.
    let Some(guild) = state::visible_message_owner(channel, message) else {
        return skip("target not cached or hidden");
    };
    decorate_for(
        &Link {
            source,
            channel,
            message,
            guild,
        },
        text.to_string(),
        false,
    )
}

fn plan(rt: &Runtime, link: &Link, rule: bool) -> Option<u32> {
    let why = |reason: &str| {
        trace_once(format!("{reason} {}", link.source), || format!("no plan: {reason}"));
    };
    // Clone our own copy of the row while the table holds it. Nothing here
    // reads Phoenix memory the owned copy does not keep alive.
    let cloned = ROWS.try_with(|rows| {
        let rows = rows.try_borrow().ok()?;
        let Some(row) = rows.0.get(&link.source) else {
            return Some(Err("no RowCx was remembered for this row"));
        };
        if row.account != state::account_generation() {
            return Some(Err("the account changed since the row rendered"));
        }
        // SAFETY: the owned value's Weak keeps the ChatState allocation, so
        // its strong count is readable.
        let held = unsafe {
            (row.value.as_ptr() as *const u8)
                .add(rt.layout.weak)
                .cast::<usize>()
                .read_unaligned()
        };
        // SAFETY: held equals the live row state, so it points at the native Rc strong count.
        let strong = (held == row.state && held != 0 && held != usize::MAX)
            .then(|| unsafe { (held as *const usize).read_unaligned() });
        if strong.is_none_or(|count| count == 0) {
            return Some(Err("the ChatState is gone"));
        }
        // SAFETY: the clone takes the destination and our owned RowCx value.
        let clone: CloneRow = unsafe { std::mem::transmute(rt.native.clone_row) };
        let mut value = vec![0u64; rt.size.div_ceil(WORD)];
        // SAFETY: value is rt.size bytes and row.value holds an initialized native row.
        unsafe { clone(value.as_mut_ptr().cast(), row.value.as_ptr().cast()) };
        Some(Ok((value, row.state, row.view)))
    });
    let (value, state, view) = match cloned.ok().flatten() {
        Some(Ok(found)) => found,
        Some(Err(reason)) => {
            why(reason);
            return None;
        }
        None => {
            why("the row table is busy");
            return None;
        }
    };
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut plans = PLANS.lock().ok()?;
    forget_other_accounts(&mut plans, state::account_generation());
    if plans.len() >= MAX_PLANS {
        plans.remove(0);
    }
    plans.push((
        key,
        Plan {
            account: state::account_generation(),
            channel: link.channel,
            message: link.message,
            guild: link.guild,
            state,
            view,
            value,
            rule,
            label: String::new(),
        },
    ));
    Some(key)
}

/// Drop plans no tooltip took before the account changed. Each releases its
/// RowCx clone here, on the render thread that made it.
fn forget_other_accounts(plans: &mut Vec<(u32, Plan)>, account: u64) {
    plans.retain(|(_, plan)| plan.account == account);
}

// The constructor moves `text`, a SharedString, into the record it builds.
type Make = extern "C-unwind" fn(*mut u8, *const u8, *mut u8) -> *mut u8;
type Attach = extern "C-unwind" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;

#[path = "message_reply_tooltip.rs"]
pub(crate) mod reply;

extern "C-unwind" fn make(out: *mut u8, text: *const u8, options: *mut u8) -> *mut u8 {
    // SAFETY: set before the call sites are patched.
    let original: Make = unsafe { std::mem::transmute(MAKE.load(Ordering::Acquire)) };
    if let Some(rt) = RUNTIME.get()
        && !text.is_null()
        && !options.is_null()
    {
        // SAFETY: the constructor copies the options pair at this offset.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let pair = unsafe { options.add(rt.slot.input) };
            inject(text, pair)
        }));
    }
    original(out, text, options)
}

// A Mana Button fills its tooltip record inline and hands it to this call,
// so its label never reaches the constructor.
extern "C-unwind" fn attach(out: *mut u8, element: *mut u8, record: *mut u8) -> *mut u8 {
    // SAFETY: set before the call site is patched.
    let original: Attach = unsafe { std::mem::transmute(ATTACH.load(Ordering::Acquire)) };
    if let Some(rt) = RUNTIME.get()
        && !record.is_null()
    {
        // SAFETY: the builder owns the whole record for this call, the label
        // and the content pair are fields of it.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let (text, pair) = unsafe { (record.add(rt.slot.text), record.add(rt.slot.trigger)) };
            inject(text, pair)
        }));
    }
    original(out, element, record)
}

// `text` is the tooltip's SharedString and `pair` the content builder pair
// that travels with it. A pair that is already set is left alone.
fn inject(text: *const u8, pair: *mut u8) {
    // Every Mana button tooltip passes through here, nearly all without a key.
    // SAFETY: the caller passes the record's own label.
    let Some((key, label)) = (unsafe { keyed_label(text) }) else {
        return;
    };
    // The fallback label and the preview both need the GPUI builders.
    if !crate::components::gpui::is_ready() {
        return;
    }
    let Ok(mut plans) = PLANS.lock() else { return };
    let Some(at) = plans.iter().position(|(id, _)| *id == key) else {
        return;
    };
    let provider = pair.cast::<usize>();
    // SAFETY: the pair is two words inside the record or its options.
    if unsafe { provider.read_unaligned() } != 0 {
        return;
    }
    let (_, mut plan) = plans.remove(at);
    drop(plans);
    // Leave the text tooltip as it is when the preview could not draw now.
    if plan.available().is_err() {
        return;
    }
    plan.label = label;
    let alloc_at = gateway::allocator();
    if alloc_at == 0 {
        return;
    }
    // SAFETY: Phoenix's global allocator, which also frees its own Rc boxes.
    let alloc: Alloc = unsafe { std::mem::transmute(alloc_at) };
    // SAFETY: `provider` is the null pair `keyed_label` was read beside.
    unsafe { owned_provider(plan, alloc, provider) };
}

type Alloc = unsafe extern "C-unwind" fn(usize, usize) -> *mut u8;

/// Write `Some(Rc<dyn Fn>)` owning `plan` into the null `pair`.
///
/// Ownership: the RcBox (strong 1, weak 1, then the boxed plan pointer) comes
/// from `alloc`, Phoenix's `__rust_alloc`, with the layout Phoenix's Rc drop
/// recomputes from VTABLE (16 + size 8, align 8), so Phoenix's
/// `__rust_dealloc` frees it. The plan itself is a Box from this DLL's
/// allocator, freed only by `drop_plan`, which Phoenix calls exactly once when
/// the strong count reaches zero. Clones of the record only bump the count.
///
/// # Safety
/// `pair` is two writable words that hold None, and `alloc` allocates.
unsafe fn owned_provider(plan: Plan, alloc: Alloc, pair: *mut usize) -> Option<usize> {
    let rc = unsafe { alloc(3 * WORD, WORD) }.cast::<usize>();
    if rc.is_null() {
        return None;
    }
    let raw = Box::into_raw(Box::new(plan)) as usize;
    // SAFETY: a fresh Rc allocation: strong, weak, then the closure.
    unsafe {
        rc.write(1);
        rc.add(1).write(1);
        rc.add(2).write(raw);
        pair.write_unaligned(rc as usize);
        pair.add(1).write_unaligned(std::ptr::addr_of!(VTABLE) as usize);
    }
    Some(rc as usize)
}

/// The key at the end of the SharedString at `text` and the label before it.
/// Labels without a key, of an unknown tag, too long or not UTF-8 return None
/// after reading at most the string's own bytes.
///
/// # Safety
/// `text` points at a live SharedString.
unsafe fn keyed_label(text: *const u8) -> Option<(u32, String)> {
    if text.is_null() {
        return None;
        // SAFETY: text is the native message SharedString borrowed for this call.
    }
    let bytes = unsafe { SharedString::bytes_at(text, MESSAGE_BYTES) }.ok()?;
    let fence = FENCE.encode_utf8(&mut [0; 4]).len();
    let width = 2 * fence + 32 * '\u{200b}'.len_utf8();
    let split = bytes.len().checked_sub(width)?;
    let tail = std::str::from_utf8(&bytes[split..]).ok()?;
    let key = token_of(tail)?;
    Some((key, String::from_utf8_lossy(&bytes[..split]).into_owned()))
}

#[repr(transparent)]
struct Table([*const (); 6]);
// SAFETY: the table only holds function addresses.
unsafe impl Sync for Table {}

static VTABLE: Table = Table([
    drop_plan as *const (),
    WORD as *const (),
    WORD as *const (),
    call as *const (),
    call as *const (),
    call as *const (),
]);

// Nothing may unwind into Phoenix from these two.
extern "C-unwind" fn drop_plan(this: *mut usize) {
    let _ = catch_unwind(|| {
        // SAFETY: the Rc releases its value exactly once.
        let raw = unsafe { this.read() } as *mut Plan;
        // SAFETY: raw came from Box::into_raw in this module and is reclaimed exactly once.
        if !raw.is_null() {
            drop(unsafe { Box::from_raw(raw) });
        }
    });
}

extern "C-unwind" fn call(out: *mut [u64; 4], this: *const usize, window: usize, app: usize) -> *mut [u64; 4] {
    // SAFETY: the Rc keeps the closure alive during the call.
    let plan = unsafe { (this.read() as *const Plan).as_ref() };
    let drawn = catch_unwind(AssertUnwindSafe(|| {
        plan.is_some_and(|plan| draw(plan, out, window, app))
    }))
    .unwrap_or(false);
    if !drawn {
        // The injection checked that GPUI is ready, so the label can draw.
        let label = plan.map_or("", |plan| plan.label.as_str());
        if catch_unwind(AssertUnwindSafe(|| fallback(label, out))).is_err() {
            crate::log("link preview: the fallback label panicked");
            std::process::abort();
        }
    }
    out
}

// The plain label the text tooltip would have drawn.
fn fallback(label: &str, out: *mut [u64; 4]) {
    let g = Gpui;
    let element = if label.is_empty() {
        g.div()
    } else {
        let ink = if crate::api::styles::host_light_mode() {
            [0.0, 0.0, 0.18, 1.0]
        } else {
            [0.0, 0.0, 0.96, 1.0]
        };
        g.text(label, 14.0, 500.0, ink)
    };
    g.into_any(element, out.cast());
}

type Entry =
    unsafe extern "C-unwind" fn(*mut [u64; 4], *const u8, usize, *const [u64; 8], usize, usize, usize) -> *mut [u64; 4];
type Session = unsafe extern "C-unwind" fn(usize, usize, usize) -> usize;
type Client = unsafe extern "C-unwind" fn(usize) -> usize;
type Lookup = unsafe extern "C-unwind" fn(*mut u8, usize, u64, u64) -> *mut u8;
type Release = unsafe extern "C-unwind" fn(*mut u8);

/// The client's own copy of a cached Message, dropped natively.
struct Owned {
    words: Vec<u128>,
    release: usize,
}

impl Owned {
    /// The copy of `channel`/`message`, or None when the cache misses or the
    /// copy is not that message. `id` is the ID field offset inside its Arc.
    fn fetch(cache: &Cache, id: usize, client: usize, channel: u64, message: u64) -> Option<Self> {
        let at = id.checked_sub(2 * WORD)?;
        if at + 2 * WORD > cache.size {
            return None;
        }
        let mut words = vec![0u128; cache.size.div_ceil(16)];
        let out = words.as_mut_ptr().cast::<u8>();
        // SAFETY: the lookup fills an Option<Message> of `size` bytes from
        // the client it is given and borrows nothing past the call.
        let lookup: Lookup = unsafe { std::mem::transmute(cache.lookup) };
        unsafe { lookup(out, client, channel, message) };
        // SAFETY: inside the buffer; the tag is its first word.
        let tag = unsafe { out.cast::<u64>().read() };
        if tag == preview_cache::NONE {
            return None;
        }
        let owned = Self {
            words,
            release: cache.release,
        };
        // SAFETY: the ID and channel pair sits at `at` in the owned Message.
        let ids = unsafe { owned.as_ptr().add(at).cast::<[u64; 2]>().read_unaligned() };
        (ids == [message, channel]).then_some(owned)
    }

    fn as_ptr(&self) -> *const u8 {
        self.words.as_ptr().cast()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a present Message the lookup wrote, dropped exactly once.
        let release: Release = unsafe { std::mem::transmute(self.release) };
        unsafe { release(self.words.as_mut_ptr().cast()) };
    }
}

fn draw(plan: &Plan, out: *mut [u64; 4], window: usize, app: usize) -> bool {
    let Some(rt) = RUNTIME.get() else { return false };
    if window == 0 || app == 0 {
        return refuse(plan, "no window or app");
    }
    if let Err(reason) = plan.available() {
        return refuse(plan, reason);
    }
    let value = plan.value.as_ptr().cast::<u8>();
    // SAFETY: the plan owns this RowCx copy; its Weak keeps the header readable.
    if !unsafe { rt.layout.idle(value, plan.state, plan.view) } {
        return refuse(plan, "ChatState is replaced, gone or borrowed");
    }
    let native = &rt.native;
    // SAFETY: owner and key are the offsets the renderer reads the account from.
    let owner = unsafe { value.add(native.owner).cast::<usize>().read_unaligned() } as *const u8;
    if owner.is_null() {
        return refuse(plan, "missing account owner");
        // SAFETY: owner is the live native owner and native.key was located inside it for this build.
    }
    let key = unsafe { owner.add(native.key).cast::<[usize; 2]>().read_unaligned() };
    // SAFETY: the exact lookup takes both identity words and the App.
    let session: Session = unsafe { std::mem::transmute(native.strict) };
    let session = unsafe { session(key[0], key[1], app) };
    if session == 0 {
        return refuse(plan, "no exact session");
    }
    // SAFETY: the session's client, as the native accessory reads it.
    let client: Client = unsafe { std::mem::transmute(native.client) };
    let client = unsafe { client(session) };
    if client == 0 {
        return refuse(plan, "no session client");
    }
    // The renderer reads every field of the Message it is given.
    let Some(message) = Owned::fetch(&rt.cache, rt.id, client, plan.channel, plan.message) else {
        return refuse(plan, "target is not in the client cache");
    };
    let mut options = [0u64; 8];
    options[0] = message.as_ptr() as u64;
    // SAFETY: the two bytes follow the first seven words.
    unsafe {
        let bytes = options.as_mut_ptr().cast::<u8>();
        bytes.add(0x38).write(MODE);
        bytes.add(0x39).write(FLAG);
    }
    let mut row = [0u64; 4];
    // SAFETY: the entry borrows every argument for this call only.
    let entry: Entry = unsafe { std::mem::transmute(native.entry) };
    unsafe { entry(&mut row, value, rt.layout.vtable, &options, 0, window, app) };
    // The element owns what it drew; the borrowed Message goes back now.
    drop(message);
    // Long messages, embeds and attachments wrap inside a bounded box.
    let g = Gpui;
    let (surface, edge) = gpui::render_with_app(app as *mut _, || {
        let fallback = if crate::api::styles::host_light_mode() {
            SURFACE_LIGHT
        } else {
            SURFACE_DARK
        };
        (
            g.theme_color(SURFACE).unwrap_or(fallback),
            g.theme_color(EDGE).unwrap_or(EDGE_FALLBACK),
        )
    });
    // A column stretches the row across the frame's definite width.
    // SAFETY: the window is the one borrowed by this render callback.
    let viewport = unsafe { Gpui::layout_viewport(window as *mut std::ffi::c_void) };
    let [width, max_width, max_height] = fit(viewport);
    let frame = g.style(g.stack(0.0), |style| {
        style.px::<1>(style.layout.size, width);
        style.px::<1>(style.layout.max_size, max_width);
        style.px::<1>(style.layout.max_size + 8, max_height);
        style.put(style.layout.overflow, [2u8; 2]); // Hidden in both axes.
        style.px::<4>(style.layout.padding, INSET);
        style.px::<4>(style.layout.corner_radii, RADIUS);
        // Mana's tooltip chrome pads its content slot and stays painted behind the frame, which left a
        // lip of the original tooltip around the top, left and bottom edges. Pull the frame over it.
        if let Some(margin) = style.layout.margin {
            for (side, pull) in CHROME_PULL.into_iter().enumerate() {
                style.px::<1>(margin + side * 8, -pull);
            }
        }
        style.background(surface);
        style.border_with_color(edge);
    });
    g.into_any(g.push_any(frame, row), out.cast());
    true
}

/// The frame's width and caps, kept inside the window so a narrow window clips nothing.
fn fit(viewport: Option<[f32; 2]>) -> [f32; 3] {
    let Some([width, height]) = viewport else {
        return [WIDTH, MAX_SIZE[0], MAX_SIZE[1]];
    };
    let room = (width - 2.0 * EDGE_MARGIN).max(MIN_WIDTH);
    [
        WIDTH.min(room),
        MAX_SIZE[0].min(room),
        MAX_SIZE[1].min((height - 2.0 * EDGE_MARGIN).max(MIN_HEIGHT)),
    ]
}

pub(super) fn address(i: &Instruction, reg: Register) -> Option<usize> {
    (i.mnemonic() == Mnemonic::Lea && i.op0_register() == reg).then(|| stack(i))?
}

pub(super) fn at(i: &Instruction, base: Register, offset: usize) -> bool {
    i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement64() as usize == offset
}

// Both paths test the span's optional label. One compares the tag in
// place, the other loads it before cloning the SharedString.
pub(super) fn guarded(code: &[Instruction], site: usize, label: usize) -> bool {
    code.windows(3).any(|p| {
        let [load, test, skip] = p else { return false };
        if skip.mnemonic() != Mnemonic::Je
            || skip.near_branch_target() as usize <= site
            || test.mnemonic() != Mnemonic::Cmp
            || test.code() != Code::Cmp_rm8_imm8
            || test.immediate8() != u8::MAX
        {
            return false;
        }
        let tag = if test.memory_base() == Register::None {
            if load.mnemonic() != Mnemonic::Movzx
                || load.op0_register().full_register() != test.op0_register().full_register()
            {
                return false;
            }
            load
        } else {
            test
        };
        !matches!(tag.memory_base(), Register::RBP | Register::RSP | Register::None)
            && tag.memory_displacement64() as usize == label
    })
}

// The constructor's output is the trigger consumed alongside the Div
// in the very next call. Do not count unrelated tooltip builders.
pub(super) fn hit_sites(image: &Image, paint: usize, label: usize) -> Option<[(usize, usize, usize); 2]> {
    let mounts = functions_referencing(image, b"mana-tooltip-hover");
    let code = markup_code(image, paint)?;
    let mut sites = Vec::new();
    for (n, ins) in code.iter().enumerate() {
        let Some(mount) = direct_call(ins).filter(|entry| mounts.contains(entry)) else {
            continue;
        };
        let before = &code[..n];
        let make = before.iter().rposition(|i| i.mnemonic() == Mnemonic::Call)?;
        let out = before[..make].iter().rev().find_map(|i| address(i, Register::RCX))?;
        let [_, div, arg, zero] = &before[n.checked_sub(4)?..] else {
            return None;
        };
        let site = ins.ip() as usize;
        if address(arg, Register::R8) != Some(out)
            || address(div, Register::RDX)? == out
            || zero.mnemonic() != Mnemonic::Xor
            || zero.op0_register() != Register::R9D
            || zero.op1_register() != Register::R9D
            || !guarded(&before[..make], site, label)
        {
            return None;
        }
        sites.push((site, direct_call(&before[make])?, mount));
    }
    let [first, second]: [_; 2] = sites.try_into().ok()?;
    (first.1 == second.1 && first.2 == second.2).then_some([first, second])
}

#[derive(Debug, PartialEq)]
pub(super) struct Provider {
    pub(super) field: usize,
    pub(super) output: usize,
    pub(super) release: usize,
}

// The closure data follows two Rc counters, rounded up to the alignment
// in the vtable. The two context arguments come from separate owners.
pub(super) fn provider_args(args: &[Instruction]) -> Option<(usize, usize, usize)> {
    use Register::{R8, R9, RAX, RCX, RDX};
    let [
        context,
        app,
        data,
        table,
        align,
        method,
        dec,
        mask,
        saved,
        pad,
        header,
        out,
        window,
    ] = args
    else {
        return None;
    };
    let owner = context.memory_base();
    let pair = stack(data)?;
    if context.code() != Code::Mov_r64_rm64
        || !at(context, owner, 2 * WORD)
        || context.op0_register() != owner
        || app.code() != Code::Mov_r64_rm64
        || app.op0_register() != R9
        || app.memory_base() == owner
        || !at(app, app.memory_base(), 0)
        || window.mnemonic() != Mnemonic::Mov
        || window.op0_register() != R8
        || window.op1_register() != owner
        || data.op1_register() != RDX
        || table.op1_register() != RAX
        || stack(table)? != pair.checked_add(WORD)?
    {
        return None;
    }
    if align.op0_register() != RCX
        || !at(align, RAX, 2 * WORD)
        || method.op0_register() != RAX
        || !at(method, RAX, 5 * WORD)
        || dec.mnemonic() != Mnemonic::Dec
        || dec.op0_register() != RCX
        || mask.code() != Code::And_rm64_imm8
        || mask.op0_register() != RCX
        || mask.immediate8to64() != -((2 * WORD) as i64)
        || saved.op1_register() != RDX
        || pad.mnemonic() != Mnemonic::Add
        || pad.op0_register() != RDX
        || pad.op1_register() != RCX
        || header.code() != Code::Add_rm64_imm8
        || header.op0_register() != RDX
        || header.immediate8() as usize != 2 * WORD
    {
        return None;
    }
    Some((address(out, RCX)?, pair, stack(saved)?))
}

// A live provider is retained for the dynamic Fn call. The saved Rc
// gets a conditional final release after the call, independently of the
// original Tooltip's lifetime. Other tooltip callbacks return strings.
pub(super) fn provider(code: &[Instruction]) -> Option<Provider> {
    let [load, test, ready, retain, _, data, table, rest @ ..] = code else {
        return None;
    };
    let field = load.memory_displacement64() as usize;
    if load.code() != Code::Mov_r64_rm64
        || load.op0_register() != Register::RAX
        || test.mnemonic() != Mnemonic::Test
        || test.op0_register() != Register::RAX
        || ready.mnemonic() != Mnemonic::Je
        || retain.code() != Code::Inc_rm64
        || !at(retain, Register::RAX, 0)
        || !at(data, load.memory_base(), field)
        || data.op0_register() != Register::RDX
        || !at(table, load.memory_base(), field.checked_add(WORD)?)
        || table.op0_register() != Register::RAX
    {
        return None;
    }
    let call = rest.iter().position(|i| i.mnemonic() == Mnemonic::Call)?;
    let args = &rest[..call];
    let (output, saved, retained) = provider_args(args)?;
    let [_, load, dec, live, _, pair, drop, ..] = &rest[call + 1..] else {
        return None;
    };
    if rest[call].code() != Code::Call_rm64
        || load.op0_register() != Register::RAX
        || stack(load)? != retained
        || dec.code() != Code::Dec_rm64
        || !at(dec, Register::RAX, 0)
        || live.mnemonic() != Mnemonic::Jne
        || live.near_branch_target() < drop.next_ip()
        || address(pair, Register::RCX)? != saved
    {
        return None;
    }
    Some(Provider {
        field,
        output,
        release: direct_call(drop)?,
    })
}

// Where the constructor stores a 16 byte vector it loaded from `base + from`,
// into a record that is not its own frame.
fn moved_vector(code: &[Instruction], base: Register, from: usize) -> Option<usize> {
    let mut found = code.iter().enumerate().filter_map(|(n, load)| {
        if load.mnemonic() != Mnemonic::Movups || !at(load, base, from) {
            return None;
        }
        code[n + 1..].iter().take(4).find_map(|store| {
            (store.mnemonic() == Mnemonic::Movups
                && store.op1_register() == load.op0_register()
                && store.memory_index() == Register::None
                && !matches!(store.memory_base(), Register::RBP | Register::RSP | Register::None))
            .then(|| store.memory_displacement64() as usize)
        })
    });
    let to = found.next()?;
    found.next().is_none().then_some(to)
}

// A closure stored into the options record: `lea reg, [vtable]` and, before
// `reg` is written again, `mov [rbp+at], reg`. Yields (at, vtable).
fn closure_stores(code: &[Instruction]) -> Vec<(usize, usize)> {
    let mut stores = Vec::new();
    for (n, lea) in code.iter().enumerate() {
        if lea.mnemonic() != Mnemonic::Lea || !lea.is_ip_rel_memory_operand() {
            continue;
        }
        let reg = lea.op0_register();
        for next in code[n + 1..].iter().take(16) {
            if next.code() == Code::Mov_rm64_r64 && next.op1_register() == reg {
                if let Some(at) = stack(next) {
                    stores.push((at, lea.ip_rel_memory_address() as usize));
                }
                break;
            }
            if next.op0_register().full_register() == reg.full_register() {
                break;
            }
        }
    }
    stores
}

// Hosted Leyline nodes are Phoenix's one trigger built with content: the
// node fills an options record, copies it and hands the copy to the
// constructor. Besides the content builder it can store a leading element
// builder and forwarders, so the content one is found by its element id.
// The constructor moves that pair into the record and the label into the
// record's text field. Other callers in the same file
// build text tooltips, so exactly one site may store a content builder.
pub(super) fn content_slot(image: &Image, make: usize) -> Option<Slot> {
    let nodes: BTreeSet<usize> = image
        .functions_in_file(b"leyline/src/gpui_backend.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let inputs: BTreeSet<usize> = image
        .callers(make)
        .into_iter()
        .filter_map(|site| {
            let node = image.function_start(site)?;
            if !is_direct_call(image, site, make) || !nodes.contains(&node) {
                return None;
            }
            content_input(image, node, site)
        })
        .collect();
    let mut inputs = inputs.into_iter();
    let input = inputs.next()?;
    if inputs.next().is_some() {
        return None;
    }
    let constructor = markup_code(image, make)?;
    let trigger = moved_vector(&constructor, Register::R8, input)?;
    let text = moved_vector(&constructor, Register::RDX, 0)?;
    let slot = Slot { input, trigger, text };
    (slot.trigger >= slot.text + size_of::<SharedString>()).then_some(slot)
}

const CONTENT_ID: &[u8] = b"tooltip-content";

// The options offset of the one content builder stored into the record the
// node copies right before its constructor call at `site`.
fn content_input(image: &Image, node: usize, site: usize) -> Option<usize> {
    let code = markup_code(image, node)?;
    let call = code.iter().position(|i| i.ip() as usize == site)?;
    // The last record copy before the call: lea rdx, [source]; mov r8d, size.
    let (copy, source, size) = code[..call].windows(2).enumerate().rev().find_map(|(n, p)| {
        let source = address(&p[0], Register::RDX)?;
        let size = (p[1].code() == Code::Mov_r32_imm32 && p[1].op0_register() == Register::R8D)
            .then(|| p[1].immediate32() as usize)?;
        (0x100..0x400).contains(&size).then_some((n, source, size))
    })?;
    // The content builder names its element "tooltip-content".
    let content = |vtable: usize| {
        image
            .read_uint(vtable + 5 * WORD, WORD)
            .and_then(|call| markup_code(image, call))
            .is_some_and(|code| {
                code.iter().any(|i| {
                    i.is_ip_rel_memory_operand()
                        && image.read(i.ip_rel_memory_address() as usize, CONTENT_ID.len()) == Some(CONTENT_ID)
                })
            })
    };
    // Branches of the node can store different builders at the same offset.
    let pairs: BTreeSet<usize> = closure_stores(&code[..copy])
        .into_iter()
        .filter(|&(at, vtable)| at >= source + WORD && at < source + size && content(vtable))
        .map(|(at, _)| at - WORD - source)
        .collect();
    let mut pairs = pairs.into_iter();
    let input = pairs.next()?;
    pairs.next().is_none().then_some(input)
}

// A Mana Button's render calls its tooltip builder twice. The builder copies
// its label argument into the record's text field, then passes the record
// to the attach call once. The attach copies the whole record, so it must be
// wide enough to hold the content pair.
pub(super) fn button_attach(image: &Image, slot: Slot) -> Option<(usize, usize)> {
    let mut found = BTreeSet::new();
    for (render, _) in image.functions_in_file(b"mana-gpui/src/components/button.rs") {
        let Some(code) = markup_code(image, render) else {
            continue;
        };
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for target in code.iter().filter_map(direct_call) {
            *counts.entry(target).or_default() += 1;
        }
        for (builder, _) in counts.into_iter().filter(|&(_, count)| count == 2) {
            found.extend(attach_site(image, builder, slot));
        }
    }
    let mut found = found.into_iter();
    let hit = found.next()?;
    found.next().is_none().then_some(hit)
}

fn attach_site(image: &Image, builder: usize, slot: Slot) -> Option<(usize, usize)> {
    let code = markup_code(image, builder)?;
    let mut hits = code.iter().enumerate().filter_map(|(n, call)| {
        let attach = direct_call(call)?;
        let record = code[n.saturating_sub(4)..n]
            .iter()
            .find_map(|i| address(i, Register::R8))?;
        let text = record.checked_add(slot.text)?;
        let labelled = code[..n].iter().any(|i| {
            i.mnemonic() == Mnemonic::Movups && i.op0_kind() == iced_x86::OpKind::Memory && stack(i) == Some(text)
        });
        let site = call.ip() as usize;
        let callers: Vec<usize> = image
            .callers(attach)
            .into_iter()
            .filter(|&at| is_direct_call(image, at, attach))
            .collect();
        let width = trigger_width(image, attach, slot);
        (labelled && callers == [site] && width.is_some()).then_some((site, attach))
    });
    let hit = hits.next()?;
    hits.next().is_none().then_some(hit)
}

fn trigger_width(image: &Image, attach: usize, slot: Slot) -> Option<usize> {
    markup_code(image, attach)?.iter().find_map(|i| {
        (i.code() == Code::Mov_r32_imm32 && i.op0_register() == Register::R8D)
            .then(|| i.immediate32() as usize)
            .filter(|&size| size >= slot.trigger + 2 * WORD && size < 0x200)
    })
}

// hit_sites reports the mount call. The constructor call is the last call
// before that mount, and is the one that must be patched.
pub(super) fn make_site(image: &Image, paint: usize, mount_site: usize, make: usize) -> Option<usize> {
    let code = markup_code(image, paint)?;
    let at = code.iter().position(|i| i.ip() as usize == mount_site)?;
    let call = code[..at].iter().rfind(|i| i.mnemonic() == Mnemonic::Call)?;
    let site = call.ip() as usize;
    is_direct_call(image, site, make).then_some(site)
}

pub(super) fn is_direct_call(image: &Image, site: usize, target: usize) -> bool {
    let Some(bytes) = image.read(site, 5) else {
        return false;
    };
    let decoded = iced_x86::Decoder::with_ip(64, bytes, site as u64, iced_x86::DecoderOptions::NONE).decode();
    decoded.code() == Code::Call_rel32_64 && decoded.near_branch_target() as usize == target
}

// The same provider is retained in the tooltip for two call sites. Return
// the field both read, once.
pub(super) fn provider_field(image: &Image) -> Option<usize> {
    let mut found = functions_referencing(image, b"mana-tooltip-shake")
        .into_iter()
        .filter_map(|entry| {
            let code = markup_code(image, entry)?;
            let mut calls = (0..code.len()).filter_map(|i| provider(&code[i..]));
            let first = calls.next()?;
            (first == calls.next()? && calls.next().is_none()).then_some(first.field)
        });
    let field = found.next()?;
    found.next().is_none().then_some(field)
}

pub(super) fn install(image: &Image, label: usize) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    let layout = spoiler_pane::row_layout().ok_or("link preview: native row layout unavailable")?;
    let id = super::super::MSG_ID_OFFSET.load(Ordering::Relaxed);
    let native = preview_renderer::locate(image, (layout.vtable, layout.weak, layout.borrow), id)?;
    let cache = preview_cache::locate(image, id)?;
    let size = image
        .read_uint(layout.vtable + WORD, WORD)
        .filter(|&size| size >= layout.weak + WORD && size <= MESSAGE_BYTES)
        .ok_or("link preview: RowCx size")?;
    let field = provider_field(image).ok_or("link preview: tooltip provider field")?;
    let labels = functions_referencing(image, TOOLTIP);
    let mut hits = image
        .functions_in_file(b"leyline/src/rich.rs")
        .into_iter()
        .filter(|(paint, _)| labels.contains(paint))
        .filter_map(|(paint, _)| Some((paint, hit_sites(image, paint, label)?)));
    let (paint, [(first, make_at, mount), (second, _, _)]) =
        hits.next().ok_or("link preview: rich trigger constructor")?;
    if hits.next().is_some() {
        return Err("link preview: ambiguous rich trigger constructor".into());
    }
    let sites = [first, second].map(|mount| make_site(image, paint, mount, make_at));
    let [Some(first), Some(second)] = sites else {
        return Err("link preview: constructor call sites".into());
    };
    let slot = content_slot(image, make_at).ok_or("link preview: content builder pair")?;
    arguments::forwards(image, make_at, 3).map_err(|e| e.describe("rich trigger constructor"))?;
    let (button, attach_at) = button_attach(image, slot).ok_or("link preview: Mana button tooltip attach")?;
    arguments::forwards(image, attach_at, 3).map_err(|e| e.describe("button tooltip attach"))?;
    let mut sites: Vec<usize> = image
        .callers(make_at)
        .into_iter()
        .filter(|&site| is_direct_call(image, site, make_at))
        .collect();
    if !sites.contains(&first) || !sites.contains(&second) {
        return Err("link preview: constructor callers".into());
    }
    sites.sort_unstable();
    sites.dedup();
    for site in sites.iter().copied() {
        replace_direct_call(image, site, make_at, make as *const () as usize, || {
            MAKE.store(make_at, Ordering::Release);
            Ok(())
        })?;
    }
    replace_direct_call(image, button, attach_at, attach as *const () as usize, || {
        ATTACH.store(attach_at, Ordering::Release);
        Ok(())
    })?;
    RUNTIME
        .set(Runtime {
            native,
            cache,
            layout,
            id,
            size,
            slot,
        })
        .map_err(|_| "link preview already installed")?;
    reply::prepare(image, paint, second, mount, attach_at, slot);
    crate::log(&format!(
        "link preview enabled: options+{:#x} record+{:#x} text+{:#x} view+{field:#x} row {size} bytes, {} constructor calls, button attach at {button:#x}",
        slot.input,
        slot.trigger,
        slot.text,
        sites.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_round_trips_and_stays_invisible() {
        for id in [1u32, 2, 0xdead_beef, u32::MAX] {
            let text = format!("Jump{}", token(id));
            assert_eq!(token_of(&text), Some(id));
            assert!(
                token(id)
                    .chars()
                    .all(|c| matches!(c, '\u{2063}' | '\u{200b}' | '\u{200c}'))
            );
        }
        assert_eq!(token_of("Jump"), None);
        assert_eq!(token_of(&format!("Jump{}x", token(5))), None);
        let truncated = token(5);
        assert_eq!(token_of(&truncated[..truncated.len() - 6]), None);
    }

    #[test]
    fn defaults_stay_off_and_options_are_zero() {
        assert_eq!((MODE, FLAG), (0, 1));
        assert!(RUNTIME.get().is_none());
        assert!(
            decorate(
                &Link {
                    source: 1,
                    channel: 2,
                    message: 3,
                    guild: None
                },
                "x".into()
            ) == "x"
        );
    }

    #[test]
    fn vtable_matches_the_dyn_fn_layout() {
        let table = &VTABLE.0;
        assert_eq!(table[1] as usize, WORD);
        assert_eq!(table[2] as usize, WORD);
        assert_eq!(table[0] as usize, drop_plan as *const () as usize);
        assert_eq!(table[5] as usize, call as *const () as usize);
    }

    #[test]
    fn icon_targets_report_their_channel_owner_and_skip_the_rest() {
        use crate::api::settings_model::tests::LOCK;
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        state::ingest("CHANNEL_CREATE", r#"{"id":"123456789012345670","type":1}"#);
        state::ingest(
            "MESSAGE_CREATE",
            r#"{"channel_id":"123456789012345670","id":"123456789012345672","author":{"id":"323456789012345678"}}"#,
        );
        let (channel, message) = (123456789012345670u64, 123456789012345672u64);
        assert_eq!(state::visible_message_owner(channel, message), Some(None));
        assert_eq!(state::visible_message_owner(channel, message + 1), None);
        assert_eq!(state::visible_message_owner(channel + 1, message), None);
        for (source, channel, message) in [(0, channel, message), (message + 9, channel, message + 9), (1, 2, 3)] {
            assert_eq!(decorate_ids(source, channel, message, "tip"), "tip");
        }
        state::reset();
    }

    // A SharedString record as Mana buttons store it: tag, then inline text
    // or a pointer and length.
    fn record(tag: u8, ptr: *const u8, len: usize) -> [u8; 0x18] {
        let mut words = [0u8; 0x18];
        words[0] = tag;
        words[8..16].copy_from_slice(&(ptr as usize).to_le_bytes());
        words[16..].copy_from_slice(&len.to_le_bytes());
        words
    }

    #[test]
    fn button_labels_without_a_key_are_left_alone() {
        let read = |words: &[u8; 0x18]| unsafe { keyed_label(words.as_ptr()) };
        let mut inline = [0u8; 0x18];
        inline[0] = 4;
        inline[1..5].copy_from_slice(b"Save");
        assert_eq!(read(&inline), None);
        let empty = [0u8; 0x18];
        assert_eq!(read(&empty), None);
        assert_eq!(unsafe { keyed_label(std::ptr::null()) }, None);
        for text in ["Jump", "Jump\u{2063}", &"\u{200b}".repeat(40)] {
            assert_eq!(read(&record(0x18, text.as_ptr(), text.len())), None);
        }
        let invalid = [0xffu8; 200];
        assert_eq!(read(&record(0x18, invalid.as_ptr(), invalid.len())), None);
        assert_eq!(read(&record(0x18, std::ptr::null(), 4)), None);
        assert_eq!(read(&record(0x19, std::ptr::null(), 4)), None);
        assert_eq!(read(&record(0x1a, invalid.as_ptr(), 4)), None);
        assert_eq!(read(&record(0x18, invalid.as_ptr(), MESSAGE_BYTES + 1)), None);
        let keyed = format!("Jump{}", token(7));
        assert_eq!(
            read(&record(0x18, keyed.as_ptr(), keyed.len())),
            Some((7, "Jump".into()))
        );
        let bare = token(9);
        assert_eq!(read(&record(0x18, bare.as_ptr(), bare.len())), Some((9, String::new())));
        let mut odd = vec![0xffu8];
        odd.extend_from_slice(&keyed.as_bytes()[4..]);
        assert_eq!(
            read(&record(0x18, odd.as_ptr(), odd.len())),
            Some((7, "\u{fffd}".into()))
        );
    }

    // Phoenix's side of an Rc<dyn Fn>: clone bumps the strong count, drop
    // runs the vtable drop on the aligned value and frees the box with the
    // layout the vtable gives.
    unsafe fn rc_clone(pair: [usize; 2]) -> [usize; 2] {
        unsafe { *(pair[0] as *mut usize) += 1 };
        pair
    }

    unsafe fn rc_drop(pair: [usize; 2]) {
        let rc = pair[0] as *mut usize;
        let table = pair[1] as *const usize;
        unsafe {
            *rc -= 1;
            if *rc != 0 {
                return;
            }
            let (size, align) = (*table.add(1), *table.add(2));
            let value = 2 * WORD.next_multiple_of(align);
            let drop: extern "C-unwind" fn(*mut usize) = std::mem::transmute(*table);
            drop((rc as *mut u8).add(value).cast());
            *rc.add(1) -= 1;
            if *rc.add(1) == 0 {
                let layout = std::alloc::Layout::from_size_align(value + size, align.max(WORD)).unwrap();
                std::alloc::dealloc(rc.cast(), layout);
            }
        }
    }

    unsafe extern "C-unwind" fn test_alloc(size: usize, align: usize) -> *mut u8 {
        unsafe { std::alloc::alloc(std::alloc::Layout::from_size_align(size, align).unwrap()) }
    }

    fn test_plan(rule: bool) -> Plan {
        Plan {
            account: 0,
            channel: 1,
            message: 2,
            guild: None,
            state: 0,
            view: 0,
            value: vec![0; 4],
            rule,
            label: "tip".into(),
        }
    }

    #[test]
    fn injected_providers_drop_their_plan_once_across_record_copies() {
        let before = PLANS_DROPPED.get();
        for round in 0..2000usize {
            let mut record = [0usize; 0x128 / WORD];
            let pair = unsafe { record.as_mut_ptr().add(0xd8 / WORD) };
            let rc = unsafe { owned_provider(test_plan(round % 2 == 0), test_alloc, pair) }.expect("allocated");
            let first = unsafe { [pair.read(), pair.add(1).read()] };
            assert_eq!(first, [rc, std::ptr::addr_of!(VTABLE) as usize]);
            // Elements copy the record and clone the pair a few times a frame.
            let copies: Vec<_> = (0..round % 5).map(|_| unsafe { rc_clone(first) }).collect();
            for copy in copies {
                unsafe { rc_drop(copy) };
            }
            assert_eq!(PLANS_DROPPED.get(), before + round as u32);
            unsafe { rc_drop(first) };
            assert_eq!(PLANS_DROPPED.get(), before + round as u32 + 1);
        }
    }

    #[test]
    fn rows_keep_one_owned_clone_and_release_each_once() {
        use std::cell::Cell;
        let live = Cell::new(0i64);
        let released = Cell::new(0u32);
        let clone = |into: *mut u8| {
            live.set(live.get() + 1);
            unsafe { into.cast::<u64>().write(0xfeed) };
        };
        let release = |value: *mut u8| {
            assert_eq!(unsafe { value.cast::<u64>().read() }, 0xfeed);
            unsafe { value.cast::<u64>().write(0) };
            live.set(live.get() - 1);
            released.set(released.get() + 1);
        };
        let mut rows = Rows::default();
        for frame in 0..400u64 {
            for message in 0..40u64 {
                // The same pane keeps its clone; a rebuilt pane replaces it.
                let state = 0x1000 + (frame / 100) as usize;
                rows.remember(message + frame % 7 * 1000, (state, 0x20, 1), 0x40, clone, release);
            }
        }
        assert!(rows.0.len() <= MAX_ROWS);
        assert_eq!(live.get(), rows.0.len() as i64);
        rows.clear(release);
        assert_eq!(live.get(), 0);
        assert!(released.get() > 0);
    }

    #[test]
    fn rows_of_a_previous_account_are_released_by_the_next_account() {
        use std::cell::Cell;
        let live = Cell::new(0i64);
        let clone = |into: *mut u8| {
            live.set(live.get() + 1);
            unsafe { into.cast::<u64>().write(0xfeed) };
        };
        let release = |value: *mut u8| {
            assert_eq!(unsafe { value.cast::<u64>().read() }, 0xfeed);
            unsafe { value.cast::<u64>().write(0) };
            live.set(live.get() - 1);
        };
        let mut rows = Rows::default();
        for message in 0..10u64 {
            rows.remember(message, (0x1000, 0x20, 1), 0x40, clone, release);
        }
        assert_eq!(live.get(), 10);
        // Another account renders one row: only that row is held afterwards.
        rows.remember(3, (0x2000, 0x30, 2), 0x40, clone, release);
        assert_eq!((rows.0.len(), live.get()), (1, 1));
        assert!(rows.0.values().all(|row| row.account == 2));
        rows.clear(release);
        assert_eq!(live.get(), 0);
    }

    #[test]
    fn plans_of_a_previous_account_are_dropped() {
        let before = PLANS_DROPPED.get();
        let mut plans: Vec<(u32, Plan)> = (0..6u32)
            .map(|key| {
                let mut plan = test_plan(false);
                plan.account = u64::from(key % 2) + 1;
                (key, plan)
            })
            .collect();
        forget_other_accounts(&mut plans, 2);
        assert_eq!(PLANS_DROPPED.get(), before + 3);
        assert!(plans.iter().all(|(key, plan)| plan.account == 2 && key % 2 == 1));
    }

    static RELEASED: AtomicU32 = AtomicU32::new(0);

    extern "C-unwind" fn missing(out: *mut u8, _: usize, _: u64, _: u64) -> *mut u8 {
        unsafe { out.cast::<u64>().write(preview_cache::NONE) };
        out
    }

    // A present Message with its ID pair at 0x40, the client's id in the tag.
    extern "C-unwind" fn present(out: *mut u8, client: usize, channel: u64, message: u64) -> *mut u8 {
        unsafe {
            out.cast::<u64>().write(client as u64);
            out.add(0x40).cast::<[u64; 2]>().write_unaligned([message, channel]);
        }
        out
    }

    extern "C-unwind" fn released(_: *mut u8) {
        RELEASED.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    fn cached_messages_are_checked_and_released_once() {
        let cache = |lookup: usize| Cache {
            lookup,
            release: released as *const () as usize,
            size: 0x2b0,
        };
        let id = 0x50;
        let before = RELEASED.load(Ordering::Relaxed);
        assert!(Owned::fetch(&cache(missing as *const () as usize), id, 1, 7, 8).is_none());
        assert_eq!(RELEASED.load(Ordering::Relaxed), before);
        let hit = Owned::fetch(&cache(present as *const () as usize), id, 1, 7, 8).expect("present copy");
        drop(hit);
        assert_eq!(RELEASED.load(Ordering::Relaxed), before + 1);
        // A copy of another message is still owned and still released.
        assert!(Owned::fetch(&cache(present as *const () as usize), id + WORD, 1, 7, 8).is_none());
        assert_eq!(RELEASED.load(Ordering::Relaxed), before + 2);
        // The ID pair must fit the copy, and the ID offset sits after the Arc header.
        assert!(Owned::fetch(&cache(present as *const () as usize), 0x2b8, 1, 7, 8).is_none());
        assert!(Owned::fetch(&cache(present as *const () as usize), WORD, 1, 7, 8).is_none());
        assert_eq!(RELEASED.load(Ordering::Relaxed), before + 2);
    }

    #[test]
    fn icon_plans_do_not_need_the_link_tooltip_rule() {
        use crate::api::settings_model::tests::LOCK;
        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        state::ingest("CHANNEL_CREATE", r#"{"id":"123456789012345670","type":1}"#);
        state::ingest(
            "MESSAGE_CREATE",
            r#"{"channel_id":"123456789012345670","id":"123456789012345672","author":{"id":"323456789012345678"}}"#,
        );
        let (channel, message) = (123456789012345670u64, 123456789012345672u64);
        // The plan step and the draw read the owner through the same lookup.
        let guild = state::visible_message_owner(channel, message).expect("cached target");
        let plan = |rule, message, guild| Plan {
            account: state::account_generation(),
            channel,
            message,
            guild,
            state: 0,
            view: 0,
            value: Vec::new(),
            rule,
            label: "tip".into(),
        };
        let missing = Err("target is not cached, hidden or moved");
        assert!(!extensions::has_visible_slot("message_link_tooltip"));
        assert_eq!(plan(false, message, guild).available(), Ok(()));
        assert_eq!(
            plan(true, message, guild).available(),
            Err("the link tooltip rule is gone")
        );
        assert_eq!(plan(false, message + 1, guild).available(), missing);
        assert_eq!(plan(false, message, Some(9)).available(), missing);
        state::reset();
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn the_frame_shrinks_to_a_narrow_window_and_keeps_its_size_in_a_wide_one() {
        assert_eq!(fit(None), [WIDTH, MAX_SIZE[0], MAX_SIZE[1]]);
        assert_eq!(fit(Some([1600.0, 1000.0])), [WIDTH, MAX_SIZE[0], MAX_SIZE[1]]);
        let [width, max_width, max_height] = fit(Some([300.0, 200.0]));
        assert_eq!([width, max_width], [276.0, 276.0]);
        assert_eq!(max_height, 176.0);
        assert_eq!(fit(Some([50.0, 20.0])), [MIN_WIDTH, MIN_WIDTH, MIN_HEIGHT]);
    }
}
