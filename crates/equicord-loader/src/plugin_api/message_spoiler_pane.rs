//! Identify the chat state that owns both a native row and a spoiler reveal.
//! A channel ID alone cannot distinguish separate displays of the same chat.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};

use super::{Actions, direct_call, markup_code};
use crate::api::state;
use crate::components::gpui::Gpui;
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Value};
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{Op, Target};

const W: usize = size_of::<usize>();

#[derive(Debug, PartialEq)]
struct Layout {
    context: usize,
    methods: usize,
    weak: usize,
    borrow: usize,
    view: usize,
    set: usize,
    notify: usize,
}

fn field(i: &Instruction, base: Register) -> Option<usize> {
    (i.memory_base() == base && i.memory_index() == Register::None).then(|| i.memory_displacement64() as usize)
}

fn thunk(image: &Image, entry: usize) -> Option<Vec<Instruction>> {
    Some(
        Decoder::with_ip(64, image.read(entry, 64)?, entry as u64, DecoderOptions::NONE)
            .into_iter()
            .take_while(|i| i.mnemonic() != Mnemonic::Ret)
            .collect(),
    )
}

// MessageRow::render clones argument five through the first method in the
// descriptor. Check the forwarded argument before the render entry is hooked.
pub(in crate::plugin_api::message_decorations) fn context_argument(image: &Image, row: usize) -> Option<()> {
    let (start, end) = image.function_bounds(row)?;
    flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(target)) = insn.op
            && state.argument(1) == Value::Argument(4)
            && matches!(state.argument(0), Value::Stack(_))
            && let Some(code) = thunk(image, target)
            && let [table, method, jump, ..] = code.as_slice()
            && table.code() == Code::Mov_r64_rm64
            && field(table, Register::RDX) == Some(3 * W)
            && method.code() == Code::Mov_r64_rm64
            && field(method, table.op0_register()) == Some(0)
            && method.op0_register() == Register::RAX
            && jump.mnemonic() == Mnemonic::Jmp
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
}

fn type_id<'a>(image: &'a Image, code: &[Instruction]) -> Option<&'a [u8]> {
    let check = code
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Pcmpeqb && i.is_ip_rel_memory_operand())?;
    image.read(check.ip_rel_memory_address() as usize, 16)
}

// The Weak clone skips the empty sentinel, then increments the weak count.
// Require the action constructor to store that same pointer into the field
// the native callback upgrades immediately before borrowing the spoiler set.
fn cloned_weak(code: &[Instruction], field_in_action: Option<usize>) -> Option<usize> {
    code.windows(4).find_map(|p| {
        let [load, empty, skip, inc] = p else { return None };
        let reg = load.op0_register();
        if load.code() != Code::Mov_r64_rm64
            || empty.code() != Code::Cmp_rm64_imm8
            || empty.op0_register() != reg
            || empty.immediate8() != u8::MAX
            || skip.mnemonic() != Mnemonic::Je
            || inc.mnemonic() != Mnemonic::Inc
            || inc.has_lock_prefix()
            || field(inc, reg) != Some(W)
        {
            return None;
        }
        if let Some(at) = field_in_action {
            if !code.iter().any(|i| {
                i.ip() > inc.ip()
                    && i.code() == Code::Mov_rm64_r64
                    && i.op1_register() == reg
                    && field(i, Register::RCX) == Some(at)
            }) {
                return None;
            }
            return field(load, Register::RCX);
        }
        Some(load.memory_displacement64() as usize)
    })
}

// The action factory and the descriptor clone both downcast the same erased
// RowCx. The descriptor constructor writes the data and method tables together.
fn tables(image: &Image, factory: usize, weak: usize) -> Option<(usize, usize)> {
    let factory_code = markup_code(image, factory)?;
    let id = type_id(image, &factory_code)?;
    let slots = image.pointer_refs(factory);
    let &[mut table] = slots.as_slice() else { return None };
    let code = image.code()?;
    while let Some(previous) = table.checked_sub(W)
        && let Some(method) = image.read_uint(previous, W)
        && code.read(method, 1).is_some()
    {
        table = previous;
    }
    let clone = markup_code(image, image.read_uint(table, W)?)?;
    if type_id(image, &clone)? != id {
        return None;
    }
    let getter = thunk(image, clone.iter().find_map(direct_call)?)?;
    let [data, vtable, align, ..] = getter.as_slice() else {
        return None;
    };
    if field(data, Register::RCX) != Some(W)
        || field(vtable, Register::RCX) != Some(2 * W)
        || field(align, vtable.op0_register()) != Some(2 * W)
    {
        return None;
    }
    let refs = image.lea_refs(table);
    let &[site] = refs.as_slice() else { return None };
    let constructor = image.function_start(site)?;
    let build = markup_code(image, constructor)?;
    let [data, first, methods, second] = build.windows(4).find(|p| p[2].ip() as usize == site)? else {
        return None;
    };
    if data.mnemonic() != Mnemonic::Lea
        || !data.is_ip_rel_memory_operand()
        || methods.mnemonic() != Mnemonic::Lea
        || first.code() != Code::Mov_rm64_r64
        || second.code() != Code::Mov_rm64_r64
        || first.op1_register() != data.op0_register()
        || second.op1_register() != methods.op0_register()
        || field(first, second.memory_base()) != Some(2 * W)
        || second.memory_displacement64() as usize != 3 * W
    {
        return None;
    }
    let context = data.ip_rel_memory_address() as usize;
    let copy = build.iter().find_map(direct_call)?;
    if image.read_uint(context + 2 * W, W)? != W
        || image.read_uint(context + W, W)? < weak.checked_add(W)?
        || !clone.iter().any(|i| direct_call(i) == Some(constructor))
        || !clone.iter().any(|i| direct_call(i) == Some(copy))
        || !markup_code(image, copy)?
            .windows(4)
            .any(|part| cloned_weak(part, None) == Some(weak))
    {
        return None;
    }
    Some((context, table))
}

// Fn::call_mut and Fn::call are the two direct entries for this handler.
fn owner(image: &Image, action: usize, captured: usize) -> Option<(usize, usize, usize)> {
    let first = image.pointer_refs(action).into_iter().min()?;
    if image.read_uint(first + W, W)? != action {
        return None;
    }
    let table = first.checked_sub(4 * W)?;
    let constructors: Vec<_> = image
        .lea_refs(table)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let (constructor, weak) = constructors
        .iter()
        .find_map(|&entry| cloned_weak(&markup_code(image, entry)?, Some(captured)).map(|weak| (entry, weak)))?;
    let (context, methods) = constructors.into_iter().find_map(|entry| {
        image
            .callees(entry, crate::utils::image::Callees::DIRECT)
            .contains(&constructor)
            .then(|| tables(image, entry, weak))?
    })?;
    Some((context, methods, weak))
}

// In the typed RowCx callback, the live ChatState is returned by the Weak
// upgrade. The borrow counter is released before App::notify receives the
// two adjacent halves of the owning GPUI entity ID.
fn action_layout(image: &Image, site: usize) -> Option<Layout> {
    let action = image.function_start(site)?;
    let code = markup_code(image, action)?;
    let insert = code.iter().position(|i| i.ip() as usize == site)?;
    let before = &code[..insert];
    let upgrade = before.iter().rposition(|i| direct_call(i).is_some())?;
    let capture = before.get(upgrade.checked_sub(1)?)?;
    if capture.mnemonic() != Mnemonic::Lea || capture.op0_register() != Register::RCX {
        return None;
    }
    let zone = &before[upgrade + 1..];
    let borrow = zone.iter().find_map(|i| {
        (i.code() == Code::Mov_rm64_imm32 && i.immediate32() == u32::MAX).then(|| field(i, Register::RAX))?
    })?;
    let set = zone
        .iter()
        .find_map(|i| (i.mnemonic() == Mnemonic::Lea).then(|| field(i, Register::RAX))?)?;
    let [release, app, low, high, notify] = code[insert..].windows(5).find(|p| {
        p[0].mnemonic() == Mnemonic::Inc
            && field(&p[0], Register::RAX) == Some(borrow)
            && p[1].op0_register() == Register::RCX
            && p[2].op0_register() == Register::EDX
            && p[3].op0_register() == Register::R8D
            && direct_call(&p[4]).is_some()
    })?
    else {
        return None;
    };
    if release.memory_size().size() != W || app.mnemonic() != Mnemonic::Mov {
        return None;
    }
    let half = |pass: &Instruction| {
        zone.iter().find_map(|i| {
            (i.code() == Code::Mov_r32_rm32 && i.op0_register() == pass.op1_register())
                .then(|| field(i, Register::RAX))?
        })
    };
    let view = half(low)?;
    if half(high)? != view + size_of::<u32>() || borrow != 2 * W || view < borrow + W || set < borrow + W {
        return None;
    }
    let (context, methods, weak) = owner(image, action, capture.memory_displacement64() as usize)?;
    Some(Layout {
        context,
        methods,
        weak,
        borrow,
        view,
        set,
        notify: direct_call(notify)?,
    })
}

fn locate(image: &Image, actions: &Actions) -> Result<Layout, String> {
    choose(
        actions.sites.iter().filter_map(|&site| action_layout(image, site)),
        Survivors::One,
        Ok,
    )
    .named("native spoiler chat owner")
}

#[cfg(test)]
pub(in crate::plugin_api::message_decorations) fn test_row_context(image: &Image) -> Option<(usize, usize, usize)> {
    let layout = locate(image, &super::locate(image).ok()?).ok()?;
    Some((layout.context, layout.weak, layout.borrow))
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(super) fn prepare(image: &Image, actions: &Actions) {
    match locate(image, actions) {
        Ok(layout) => {
            let _ = LAYOUT.set(layout);
        }
        Err(error) => crate::log(&format!("chat spoiler shortcuts unavailable: {error}")),
    }
}

pub(in crate::plugin_api::message_decorations) fn invalidate() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

pub(in crate::plugin_api::message_decorations) fn available() -> bool {
    LAYOUT
        .get()
        .is_some_and(|layout| Gpui::can_observe_spoilers(layout.notify))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plugin_api::message_decorations) struct Owner {
    set: usize,
    view: usize,
    account: u64,
    generation: u64,
}

pub(crate) type Row = [usize; 6];

impl Owner {
    pub(in crate::plugin_api::message_decorations) fn capture(self, channel: u64, message: u64) -> Row {
        [
            self.set,
            self.view,
            self.account as usize,
            self.generation as usize,
            channel as usize,
            message as usize,
        ]
    }
}

impl Layout {
    unsafe fn identity(&self, context: *const usize) -> Option<(usize, usize)> {
        // SAFETY: the caller owns the live descriptor. Check both typed
        // tables before reading RowCx behind its two-word Rc header.
        if context.is_null()
            || !context.is_aligned()
            || unsafe { context.add(3).read() } != self.methods
            || unsafe { context.add(2).read() } != self.context
        {
            return None;
        }
        let data = unsafe { context.add(1).read() } as *const u8;
        if data.is_null() {
            return None;
        }
        let state = unsafe { data.add(2 * W + self.weak).cast::<usize>().read_unaligned() };
        if state == 0 || state == usize::MAX {
            return None;
        }
        // SAFETY: the native Weak keeps the allocation header alive. The
        // single-threaded Rc cannot expire between these loads. No calls
        // into Phoenix occur while checking the RefCell's borrow state.
        let word = |at| unsafe { (state as *const u8).add(at).cast::<usize>().read_unaligned() };
        if word(0) == 0 || word(self.borrow) >= isize::MAX as usize {
            return None;
        }
        let view = word(self.view);
        // The set address is an opaque comparison key. Never dereference it
        // after render. A recycled allocation must also match the entity ID.
        (view as u32 != 0).then_some((state.checked_add(self.set)?, view))
    }
}

/// Offsets of the typed RowCx and its mounted ChatState, for previews that
/// own a copy of the row context.
#[derive(Clone, Copy)]
pub(in crate::plugin_api::message_decorations) struct RowLayout {
    pub vtable: usize,
    pub methods: usize,
    pub weak: usize,
    pub borrow: usize,
    pub view: usize,
}

pub(in crate::plugin_api::message_decorations) fn row_layout() -> Option<RowLayout> {
    let layout = LAYOUT.get()?;
    Some(RowLayout {
        vtable: layout.context,
        methods: layout.methods,
        weak: layout.weak,
        borrow: layout.borrow,
        view: layout.view,
    })
}

impl RowLayout {
    /// The mounted ChatState behind a typed descriptor and its entity ID, or
    /// the first check that failed. A row can render while its ChatState is
    /// exclusively borrowed, so the borrow flag is checked when a copy is
    /// used, not here.
    pub(in crate::plugin_api::message_decorations) unsafe fn mounted(
        &self,
        context: *const usize,
    ) -> Result<(usize, usize), &'static str> {
        if context.is_null() || !context.is_aligned() {
            return Err("descriptor is null or unaligned");
        }
        // SAFETY: the caller owns the live four word descriptor.
        let [_, data, vtable, methods] = unsafe { context.cast::<[usize; 4]>().read() };
        if vtable != self.vtable {
            return Err("row context type differs");
        }
        if methods != self.methods {
            return Err("row method table differs");
        }
        if data == 0 {
            return Err("row context is empty");
        }
        // SAFETY: the type witnesses matched, so the Rc holds a RowCx.
        let state = unsafe {
            (data as *const u8)
                .add(2 * W + self.weak)
                .cast::<usize>()
                .read_unaligned()
        };
        if state == 0 || state == usize::MAX {
            return Err("ChatState weak is empty");
        }
        let word = |at| unsafe { (state as *const u8).add(at).cast::<usize>().read_unaligned() };
        if word(0) == 0 {
            return Err("ChatState has no strong owner");
        }
        // The entity word only distinguishes panes that share an allocation.
        // It may still be empty for a row that renders before the pane is
        // notified, so it is never a reason to refuse.
        Ok((state, word(self.view)))
    }

    /// Read the Weak ChatState inside an owned RowCx value. Requires a live
    /// strong owner, a free RefCell and the same entity as when captured.
    pub(in crate::plugin_api::message_decorations) unsafe fn idle(
        &self,
        value: *const u8,
        state: usize,
        view: usize,
    ) -> bool {
        // SAFETY: the caller owns the RowCx value, so its Weak keeps the
        // allocation header readable. Nothing calls into Phoenix here.
        let held = unsafe { value.add(self.weak).cast::<usize>().read_unaligned() };
        if held != state || state == 0 || state == usize::MAX {
            return false;
        }
        let word = |at| unsafe { (state as *const u8).add(at).cast::<usize>().read_unaligned() };
        word(0) != 0 && word(self.borrow) == 0 && word(self.view) == view
    }
}

pub(in crate::plugin_api::message_decorations) unsafe fn owner_for_row(context: usize) -> Option<Owner> {
    if !extensions::observes_chat_spoilers() || !available() {
        return None;
    }
    // SAFETY: MessageRow::render passes this descriptor to its native clone.
    let (set, view) = unsafe { LAYOUT.get()?.identity(context as *const usize) }?;
    Some(Owner {
        set,
        view,
        account: state::account_generation(),
        generation: GENERATION.load(Ordering::Acquire),
    })
}

#[derive(Default)]
struct Dispatch {
    window: usize,
    rows: Vec<(Row, bool)>,
    redraw: bool,
}

thread_local! {
    static CURRENT: RefCell<Dispatch> = RefCell::default();
}

pub(crate) fn dispatch(window: usize, run: impl FnOnce()) {
    if !extensions::observes_chat_spoilers() {
        return run();
    }
    if in_window(window, run) {
        // Phoenix has released its exclusive ChatState borrow by this point.
        super::super::request_redraw();
    }
}

fn in_window(window: usize, run: impl FnOnce()) -> bool {
    struct Restore(Option<Dispatch>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.replace(self.0.take().unwrap_or_default());
        }
    }
    let _restore = Restore(Some(CURRENT.replace(Dispatch {
        window,
        ..Dispatch::default()
    })));
    run();
    CURRENT.with_borrow(|d| d.redraw)
}

pub(crate) fn mounted(window: usize, row: Row, hit: bool) {
    CURRENT.with_borrow_mut(|d| {
        if window != 0
            && d.window == window
            && row[2] as u64 == state::account_generation()
            && row[3] as u64 == GENERATION.load(Ordering::Acquire)
        {
            d.rows.push((row, hit));
        }
    });
}

impl Dispatch {
    fn members(&self, set: usize, channel: u64, message: u64, account: u64, generation: u64) -> Option<BTreeSet<u64>> {
        let mut matches = self.rows.iter().filter(|(row, hit)| {
            *hit && row[0] == set
                && row[2] as u64 == account
                && row[3] as u64 == generation
                && row[4] as u64 == channel
                && row[5] as u64 == message
        });
        let (clicked, _) = matches.next()?;
        if matches.any(|(row, _)| row != clicked) {
            return None;
        }
        Some(
            self.rows
                .iter()
                .filter(|(row, _)| row[..5] == clicked[..5])
                .map(|(row, _)| row[5] as u64)
                .collect(),
        )
    }
}

pub(in crate::plugin_api::message_decorations) fn members(
    set: usize,
    channel: u64,
    message: u64,
) -> Option<BTreeSet<u64>> {
    CURRENT.with_borrow(|d| {
        d.members(
            set,
            channel,
            message,
            state::account_generation(),
            GENERATION.load(Ordering::Acquire),
        )
    })
}

pub(in crate::plugin_api::message_decorations) fn redraw() {
    CURRENT.with_borrow_mut(|d| d.redraw = true);
}

#[test]
fn spoiler_pane_requires_two_type_witnesses_and_a_live_readable_owner() {
    let layout = Layout {
        context: 1,
        methods: 2,
        weak: W,
        borrow: 2 * W,
        view: 3 * W,
        set: 4 * W,
        notify: 3,
    };
    let mut state = [1usize, 2, 0, (7 << 32) | 8, 0];
    let address = state.as_ptr() as usize;
    let read = |state: &[usize; 5], weak: usize, context, methods| {
        let data = [1usize, 1, 0, weak];
        let descriptor = [0, data.as_ptr() as usize, context, methods];
        assert!(weak == usize::MAX || weak == state.as_ptr() as usize);
        // SAFETY: all fixture storage stays live until the call returns.
        unsafe { layout.identity(descriptor.as_ptr()) }
    };
    assert_eq!(read(&state, address, 1, 2), Some((address + 4 * W, state[3])));
    assert_eq!(read(&state, address, 0, 2), None);
    assert_eq!(read(&state, address, 1, 0), None);
    assert_eq!(read(&state, usize::MAX, 1, 2), None);
    state[2] = usize::MAX;
    assert_eq!(read(&state, address, 1, 2), None);
    state[2] = 0;
    state[3] = 0;
    assert_eq!(read(&state, address, 1, 2), None);
    state[3] = 8;
    state[0] = 0;
    assert_eq!(read(&state, address, 1, 2), None);
}

#[test]
fn spoiler_pane_needs_the_clicked_hit_and_rejects_other_views_accounts_and_registrations() {
    let owner = Owner {
        set: 5,
        view: 7,
        account: 10,
        generation: 13,
    };
    let mut dispatch = Dispatch::default();
    let hit = owner.capture(23, 17);
    dispatch.rows.extend([
        (hit, false),
        (owner.capture(23, 18), false),
        (owner.capture(23, 18), false),
        (owner.capture(24, 19), false),
        (Owner { set: 6, ..owner }.capture(23, 20), false),
        (Owner { view: 8, ..owner }.capture(23, 21), false),
        (Owner { account: 11, ..owner }.capture(23, 22), false),
        (
            Owner {
                generation: 14,
                ..owner
            }
            .capture(23, 23),
            false,
        ),
    ]);
    assert_eq!(dispatch.members(5, 23, 17, 10, 13), None);
    dispatch.rows.push((hit, true));
    assert_eq!(dispatch.members(5, 23, 17, 10, 13), Some(BTreeSet::from([17, 18])));
    assert_eq!(dispatch.members(5, 23, 17, 11, 13), None);
    assert_eq!(dispatch.members(5, 23, 17, 10, 14), None);
    assert_eq!(dispatch.members(6, 23, 17, 10, 13), None);
    dispatch.rows.push((Owner { view: 8, ..owner }.capture(23, 17), true));
    assert_eq!(dispatch.members(5, 23, 17, 10, 13), None);
}

#[test]
fn spoiler_pane_mounts_live_only_inside_their_own_dispatch_even_on_reentry() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let owner = Owner {
        set: 5,
        view: 7,
        account: state::account_generation(),
        generation: GENERATION.load(Ordering::Acquire),
    };
    let row = owner.capture(1, 2);
    let ids = || members(5, 1, 2);
    mounted(3, row, true);
    assert_eq!(ids(), None);
    assert!(in_window(3, || {
        mounted(4, row, true);
        assert_eq!(ids(), None);
        mounted(3, row, true);
        assert!(!in_window(4, || {
            assert_eq!(ids(), None);
            mounted(4, row, true);
            mounted(4, owner.capture(1, 9), false);
            assert_eq!(ids(), Some(BTreeSet::from([2, 9])));
        }));
        assert_eq!(ids(), Some(BTreeSet::from([2])));
        redraw();
    }));
    assert_eq!(ids(), None);
}

#[test]
fn spoiler_pane_locates_row_context_and_chat_state() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let row = super::super::locate_message_row_render(&image).unwrap();
    context_argument(&image, row).expect("MessageRow context argument");
    let actions = super::locate(&image).unwrap();
    let layout = locate(&image, &actions).unwrap();
    let mut pins = crate::utils::pins::Pins::open(&image, "spoiler_pane");
    pins.address("context", layout.context);
    pins.address("methods", layout.methods);
    pins.address("notify", layout.notify);
    for (key, at) in [
        ("weak_offset", layout.weak),
        ("borrow_offset", layout.borrow),
        ("view_offset", layout.view),
        ("set_offset", layout.set),
    ] {
        pins.pin(key, crate::utils::pins::Offset(at));
    }
}

// Private attachment previews must distinguish two copies of the same
// conversation. Check whether a row's weak pointer really comes from the
// state owned by the composer's ChatPaneView, independent of channel ID.
#[cfg(test)]
mod preview_identity {
    use super::*;
    use crate::utils::flow::Holder;
    use crate::utils::image::Callees;
    use crate::utils::ops::{Addressing, Mem, Reg};

    // The RowCx builder borrows its third argument, downgrades that Rc
    // and writes the same allocation into the field used by the row.
    fn stores_owner(image: &Image, build: usize, weak: usize) -> bool {
        let Some((start, end)) = image.function_bounds(build) else {
            return false;
        };
        let owner = Value::Loaded {
            from: Holder::Argument(2),
            offset: 0,
            size: 8,
        };
        flow::walk(image, start, end, |ins, state| {
            if let Op::Store { src, mem, size: 8, .. } = ins.op
                && mem.base.is_some_and(|reg| state.value(reg) == Value::Argument(0))
                && mem.offset == weak as i64
                && state.operand(src) == owner
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_some()
    }

    // On the typed ChatPaneView path the Rc is cloned into a stack slot.
    // The output of the call receiving &Rc is then moved directly into the
    // same Rc<RowCx> constructor used by the verified row descriptor.
    fn from_pane(image: &Image, caller: usize, allocate: usize, pane: usize) -> Option<usize> {
        let (start, end) = image.function_bounds(caller)?;
        let mut candidate = None;
        flow::walk(image, start, end, |ins, state| {
            if let Op::Call(Target::Direct(target)) = ins.op {
                if target == allocate
                    && let Some((builder, out)) = candidate
                    && state.argument(0) == out
                {
                    return ControlFlow::Break(builder);
                }
                let third = Mem {
                    base: Some(Reg(8)),
                    offset: 0,
                    mode: Addressing::Offset,
                };
                candidate = match (state.argument(0), state.argument(2), state.load(third, 0, 8)) {
                    (out @ Value::Stack(_), Value::Stack(_), Value::Loaded { offset, size: 8, .. })
                        if offset == pane as i64 =>
                    {
                        Some((target, out))
                    }
                    _ => None,
                };
            }
            ControlFlow::Continue(())
        })
    }

    #[test]
    fn private_preview_row_uses_the_mounted_composers_chat_state() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (pane, borrow) = crate::patches::edit_attachments::lifecycle::tested_chat_state(&image);
        let actions = super::super::locate(&image).unwrap();
        let row = locate(&image, &actions).unwrap();
        assert_eq!(row.borrow, borrow);
        let [site] = image.lea_refs(row.methods)[..] else {
            panic!("missing unique RowCx descriptor")
        };
        let descriptor = image.function_start(site).unwrap();
        let [_, allocate] = image.callees(descriptor, Callees::CALLS)[..] else {
            panic!("missing RowCx clone and allocation");
        };
        let typed =
            crate::patches::locate::functions_referencing(&image, crate::plugin_api::composer::PANE_TYPE.as_bytes());
        let (caller, builder) = image
            .call_refs(allocate)
            .into_iter()
            .find_map(|site| {
                let caller = image.function_start(site)?;
                if !typed.contains(&caller) {
                    return None;
                }
                let builder = from_pane(&image, caller, allocate, pane)?;
                stores_owner(&image, builder, row.weak).then_some((caller, builder))
            })
            .expect("ChatPaneView state was not downgraded into RowCx");
        assert_eq!(from_pane(&image, caller, allocate, pane + W), None);
        assert!(!stores_owner(&image, builder, row.weak + W));
    }
}

#[test]
fn row_layout_accepts_a_borrowed_chat_state_but_not_a_dead_or_foreign_one() {
    let layout = RowLayout {
        vtable: 0x1000,
        methods: 0x2000,
        weak: 8,
        borrow: 16,
        view: 24,
    };
    // Strong count, weak count, exclusive RefCell flag, entity.
    let mut state = [1usize, 1, usize::MAX, 0x1_0000_0005];
    let at = |state: &[usize; 4]| state.as_ptr() as usize;
    let cx = |state: &[usize; 4]| [1usize, 1, 0, at(state)];
    let descriptor = |cx: &[usize; 4], vtable, methods| [0usize, cx.as_ptr() as usize, vtable, methods];
    let value = cx(&state);
    let good = descriptor(&value, 0x1000, 0x2000);
    // SAFETY: the descriptors point at the arrays above.
    unsafe {
        assert_eq!(layout.mounted(good.as_ptr()), Ok((at(&state), 0x1_0000_0005)));
        assert!(layout.mounted(descriptor(&value, 0x1008, 0x2000).as_ptr()).is_err());
        assert!(layout.mounted(descriptor(&value, 0x1000, 0x2008).as_ptr()).is_err());
        assert!(layout.mounted([0usize, 0, 0x1000, 0x2000].as_ptr()).is_err());
        assert!(
            layout
                .mounted(descriptor(&[1, 1, 0, 0], 0x1000, 0x2000).as_ptr())
                .is_err()
        );
        assert!(
            layout
                .mounted(descriptor(&[1, 1, 0, usize::MAX], 0x1000, 0x2000).as_ptr())
                .is_err()
        );
    }
    // A free RefCell is idle. An exclusive borrow, a replaced state or a
    // different entity are not.
    let idle = |state: &[usize; 4], held: usize, view| {
        let value = [1usize, 1, 0, held];
        // SAFETY: the copy's Weak field is at offset eight from its value.
        unsafe { layout.idle(value.as_ptr().cast::<u8>().add(2 * 8), at(state), view) }
    };
    assert!(!idle(&state, at(&state), 0x1_0000_0005));
    state[2] = 0;
    assert!(idle(&state, at(&state), 0x1_0000_0005));
    assert!(!idle(&state, at(&state) + 8, 0x1_0000_0005));
    assert!(!idle(&state, at(&state), 0x1_0000_0006));
    state[0] = 0;
    assert!(!idle(&state, at(&state), 0x1_0000_0005));
}
