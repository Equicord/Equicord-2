// Phoenix's reply button supplies a message id and two booleans to the pane.
// Its Cancel and Mention buttons use the pane's current pending reply.
use std::ffi::c_void;
use std::mem::{MaybeUninit, offset_of};
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use super::{Found, GETTER, Get, LAYOUT, Reply};
use crate::patches::locate::{x86_code, x86_entry};
use crate::patches::open_channel::Vtable;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Image, Slots, Survivors};
use crate::utils::ops::{self, Op, Reg, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Clear,
    Jump,
    Mention(bool),
}

impl Action {
    pub(crate) fn available(self, message: u64, reply: Reply) -> bool {
        reply.message == message && (!matches!(self, Self::Mention(_)) || reply.can_mention == Some(true))
    }

    fn applies(self, expected: Reply, reply: Reply) -> bool {
        expected == reply
            && self.available(expected.message, reply)
            && match self {
                Self::Clear | Self::Jump => true,
                Self::Mention(wanted) => reply.mention != wanted,
            }
    }
}

#[derive(Debug)]
pub(crate) struct Controls {
    begin: usize,
    clear: usize,
    jump: usize,
    pane_jump: Option<PaneJump>,
    toggle: usize,
    focus: usize,
    focus_handle: Option<usize>,
    pub(super) can_mention: usize,
}

static CONTROLS: OnceLock<Controls> = OnceLock::new();

pub(crate) fn controls() -> Option<&'static Controls> {
    CONTROLS.get()
}

type Begin = extern "C-unwind" fn(*mut c_void, u64, u8, u8, *mut c_void, *mut c_void);
type Button = extern "C-unwind" fn(*mut c_void, *mut c_void);

type JumpLookup = extern "C-unwind" fn(*mut c_void, *mut c_void) -> *mut c_void;
type JumpTarget = extern "C-unwind" fn(*mut c_void, u64, u64, *mut c_void);
type JumpStorage = [u128; 32];

#[derive(Debug)]
struct PaneJump {
    lookup: usize,
    channel: usize,
    target: usize,
    size: usize,
    code: std::ops::Range<usize>,
}

impl PaneJump {
    unsafe fn run(&self, pane: *mut c_void, channel: u64, message: u64, cx: *mut c_void) -> bool {
        let pane_bytes = pane.cast::<u8>();
        // SAFETY: the native callback checks this variant and channel before dispatch.
        let (tag, live_channel, app) = unsafe {
            (
                pane_bytes.cast::<u32>().read_unaligned(),
                pane_bytes.add(self.channel).cast::<u64>().read_unaligned(),
                cx.cast::<*mut c_void>().read(),
            )
        };
        if tag != 1 || live_channel != channel || app.is_null() || self.size > size_of::<JumpStorage>() {
            return false;
        }
        let mut storage: JumpStorage = [0; 32];
        let out = storage.as_mut_ptr().cast();
        // SAFETY: the stock callback looks up the same inline descriptor by App.
        let lookup: JumpLookup = unsafe { std::mem::transmute(self.lookup) };
        if lookup(out, app) != out || storage[0] as u64 == 0 {
            return false;
        }
        // SAFETY: the locator bounds this slot in the verified native copy.
        let entry = unsafe {
            storage
                .as_ptr()
                .cast::<u8>()
                .add(self.target)
                .cast::<usize>()
                .read_unaligned()
        };
        if !self.code.contains(&entry) {
            return false;
        }
        // SAFETY: the stock callback calls this slot with pane, channel, message, and Context.
        let target: JumpTarget = unsafe { std::mem::transmute(entry) };
        target(pane, channel, message, cx);
        true
    }
}

fn locate_pane_jump(image: &Image, found: &Found, lookup: usize) -> Option<PaneJump> {
    use crate::utils::ops::{Cond, Insn};

    let (_, end) = image.function_bounds(found.jump)?;
    let dispatch = image.pe_guard_dispatch_slot();
    let mut reply = None;
    let mut descriptor = None;
    let mut tag_guard = None;
    let mut descriptor_guard = None;
    let matches_test = |ins: &Insn, state: &flow::State, lhs, rhs, cond| {
        state
            .test(ins)
            .is_some_and(|test| test.lhs == lhs && test.rhs == rhs && test.cond == cond && !test.and)
    };
    let (channel, target) = flow::walk(image, found.jump, end, |ins, state| {
        let pane = Value::Argument(0);
        let cx = Value::Argument(1);
        let stack_load = |offset| Value::Loaded {
            from: Holder::Stack,
            offset,
            size: 8,
        };
        let load = |from, offset, size| Value::Loaded {
            from: Holder::Argument(from),
            offset,
            size,
        };
        if let Op::Branch(at) = ins.op {
            if matches_test(ins, state, load(0, 0, 4), Value::Constant(1), Cond::NotEqual) {
                tag_guard = Some((ins.at, at));
            }
            if descriptor.is_some_and(|at| matches_test(ins, state, stack_load(at), Value::Constant(0), Cond::Equal)) {
                descriptor_guard = Some((ins.at, at));
            }
        }
        if let Op::Call(Target::Direct(at)) = ins.op
            && let Value::Stack(out) = state.argument(0)
        {
            if at == found.getter && state.argument(1) == pane && state.argument(2) == cx {
                reply = Some(out);
            }
            if at == lookup && state.argument(1) == load(1, 0, 8) {
                descriptor = Some(out);
            }
        }
        if let Op::Call(Target::Slot(slot)) = ins.op
            && let (Some(reply), Some(descriptor)) = (reply, descriptor)
            && [tag_guard, descriptor_guard]
                .into_iter()
                .all(|guard| guard.is_some_and(|(branch, skip)| branch < ins.at && ins.at < skip))
            && state.argument(0) == pane
            && state.argument(2) == stack_load(reply + found.layout.message as i64)
            && state.argument(3) == cx
            && let Value::Loaded {
                from: Holder::Argument(0),
                offset: channel,
                size: 8,
            } = state.argument(1)
            && let Value::Loaded {
                from: Holder::Stack,
                offset: entry,
                size: 8,
            } = state.value(Reg(0))
            && (dispatch == Some(slot)
                || image.slot(slot, Slots::InCode).is_some_and(|thunk| {
                    ops::code(image, thunk, thunk + 2)
                        .first()
                        .is_some_and(|ins| ins.op == Op::Jump(Target::Register(Reg(0))))
                }))
            && let (Ok(channel), Ok(target)) = (usize::try_from(channel), usize::try_from(entry - descriptor))
        {
            return ControlFlow::Break((channel, target));
        }
        ControlFlow::Continue(())
    })?;
    let size = jump_descriptor_size(image, lookup)?;
    if target < size_of::<usize>() || target.checked_add(size_of::<usize>())? > size || size > size_of::<JumpStorage>()
    {
        return None;
    }
    let code = image.code()?;
    Some(PaneJump {
        lookup,
        channel,
        target,
        size,
        code: code.base..code.base + code.size,
    })
}

// Both the existing and default registry paths must use one inline descriptor copier.
fn jump_descriptor_size(image: &Image, lookup: usize) -> Option<usize> {
    let (_, end) = image.function_bounds(lookup)?;
    let mut paths = Vec::new();
    flow::walk::<()>(image, lookup, end, |ins, state| {
        if let Op::Call(Target::Direct(entry)) = ins.op
            && state.argument(0) == Value::Argument(0)
        {
            paths.push(entry);
        }
        ControlFlow::Continue(())
    });
    paths.sort_unstable();
    paths.dedup();
    let [a, b] = paths[..] else { return None };
    [(a, b), (b, a)].into_iter().find_map(|(copy, default)| {
        let (_, end) = image.function_bounds(default)?;
        flow::walk(image, default, end, |ins, state| {
            if ins.op == Op::Call(Target::Direct(copy))
                && state.argument(0) == Value::Argument(0)
                && matches!(state.argument(1), Value::Stack(_))
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })?;

        let (_, end) = image.function_bounds(copy)?;
        flow::walk(image, copy, end, |ins, state| {
            if matches!(ins.op, Op::Call(Target::Direct(_) | Target::Slot(_)))
                && state.argument(0) == Value::Argument(0)
                && matches!(state.argument(1), Value::Returned(_) | Value::Loaded { .. })
                && let Value::Constant(size) = state.argument(2)
            {
                return ControlFlow::Break(size as usize);
            }
            ControlFlow::Continue(())
        })
    })
}

type Focus = extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void);

// This is only a storage bound. The native bar's copy and the clear
// callback's stack reservation must independently agree on the actual size.
type Storage = [u128; 4];

impl Controls {
    pub(crate) fn can_jump_to_message(&self) -> bool {
        self.pane_jump.is_some()
    }

    /// # Safety
    /// The exact mounted pane and its Context are leased on the app thread.
    pub(crate) unsafe fn jump_to_message(
        &self,
        pane: *mut c_void,
        channel: u64,
        message: u64,
        cx: *mut c_void,
    ) -> bool {
        self.pane_jump
            .as_ref()
            .is_some_and(|jump| unsafe { jump.run(pane, channel, message, cx) })
    }

    /// # Safety
    /// The caller borrows a live RichTextState on the UI thread.
    pub(crate) unsafe fn editor_focus_key(&self, state: *const u8) -> Option<[u32; 2]> {
        // SAFETY: focus_handle verifies Window::focus reads this pair.
        Some(unsafe { state.add(self.focus_handle?).cast::<[u32; 2]>().read_unaligned() })
    }

    /// # Safety
    /// The live pane and its Context are leased on the app thread with the main window.
    pub(crate) unsafe fn begin(
        &self,
        pane: *mut c_void,
        message: u64,
        mention: bool,
        can_mention: bool,
        window: *mut c_void,
        cx: *mut c_void,
    ) {
        // SAFETY: locate verifies the six-argument pane action and both flag positions.
        let begin: Begin = unsafe { std::mem::transmute(self.begin) };
        begin(pane, message, mention.into(), can_mention.into(), window, cx);
    }

    /// # Safety
    /// The current RichTextState is leased on the app thread with its Window and App.
    pub(crate) unsafe fn focus(&self, state: *mut c_void, window: *mut c_void, app: *mut c_void) {
        // SAFETY: focus_method checks how the editor closure passes its state, window and app.
        let focus: Focus = unsafe { std::mem::transmute(self.focus) };
        focus(state, window, app);
    }

    /// # Safety
    /// The live pane and its Context are leased on the app thread.
    pub(crate) unsafe fn current(&self, pane: *mut c_void, cx: *mut c_void) -> Option<Option<Reply>> {
        let layout = LAYOUT.get()?;
        let mut scratch = MaybeUninit::<Storage>::uninit();
        let out = scratch.as_mut_ptr().cast();
        // SAFETY: the jump and mention handlers borrow this same pane and Context,
        // read the inline result and return without any destructor. locate checks the bound.
        let get: Get = unsafe { std::mem::transmute(GETTER.load(Ordering::Acquire)) };
        if get(out, pane as usize, cx as usize) != out {
            return None;
        }
        // SAFETY: the getter initializes the tag and all fields of a present reply.
        unsafe { layout.read(out, Some(self.can_mention)) }
    }

    /// # Safety
    /// The live pane and its Context are leased on the app thread.
    pub(crate) unsafe fn change(&self, pane: *mut c_void, cx: *mut c_void, expected: Reply, action: Action) {
        // SAFETY: this update leases the same pane and Context through the button call.
        let Some(Some(reply)) = (unsafe { self.current(pane, cx) }) else {
            return;
        };
        if !action.applies(expected, reply) {
            return;
        }
        let callback = match action {
            Action::Clear => self.clear,
            Action::Jump => self.jump,
            Action::Mention(_) => self.toggle,
        };
        // SAFETY: each button callback takes only the leased pane and Context.
        let run: Button = unsafe { std::mem::transmute(callback) };
        run(pane, cx);
    }
}

// Flow keeps full pointer-sized moves. The reply action also saves both boolean
// arguments in 32-bit registers before storing their low bytes. Follow only the
// fallthrough to the setter, allowing branches which skip the setter entirely.
fn stores_flags(image: &Image, start: usize, call: usize, mention: i64) -> bool {
    let mut state = flow::State::entry(arguments::Abi::Win64);
    let mut written = [false; 2];
    for mut ins in ops::code(image, start, call) {
        match ins.op {
            Op::Branch(at) if at <= call => return false,
            Op::Jump(_) | Op::Return | Op::Trap => return false,
            Op::Other => {
                if let [mov] = x86_code(image, ins.at, ins.next()).as_slice()
                    && mov.mnemonic() == iced_x86::Mnemonic::Mov
                    && mov.op0_register().is_gpr32()
                    && mov.op1_register().is_gpr32()
                    && let (Some(dst), Some(src)) = (ops::x86_reg(mov.op0_register()), ops::x86_reg(mov.op1_register()))
                    && matches!(state.value(src), Value::Argument(2 | 3))
                {
                    ins.op = Op::Move { dst, src };
                }
            }
            Op::Store { mem, size: 1, .. } => {
                for (index, flag) in written.iter_mut().enumerate() {
                    if state.address(mem, 0) == Value::Stack(mention + index as i64) {
                        *flag = true;
                    }
                }
            }
            _ => {}
        }
        state.step(image, &ins);
    }
    written == [true, true]
        && state.pointee(Value::Stack(mention)) == Value::Argument(2)
        && state.pointee(Value::Stack(mention + 1)) == Value::Argument(3)
}

// Identify the setter by the service table shared by the native getter,
// the Cancel callback passing None and the pane action passing Some.
fn setter(image: &Image, (start, end): (usize, usize), lookup: usize, found: &Found, clear: bool) -> Option<i64> {
    let mut table = None;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op
            && at == lookup
            && let Value::Stack(base) = state.argument(0)
        {
            table = Some(base);
        }
        if let Op::Call(Target::Slot(_)) = ins.op
            && state.argument(0) == Value::Argument(0)
            && state.argument(2) == Value::Argument(if clear { 1 } else { 5 })
            && let Some(base) = table
            && let Value::Stack(reply) = state.argument(1)
            && let Value::Loaded {
                from: Holder::Stack,
                offset,
                size: 8,
            } = state.value(Reg(0))
            && offset > base
        {
            let field = |at: usize| state.pointee(Value::Stack(reply + at as i64));
            let valid = if clear {
                field(0) == Value::Constant(u64::MAX) && base - reply == found.copied as i64
            } else {
                field(found.layout.message) == Value::Argument(1)
                    && stores_flags(image, start, ins.at, reply + found.layout.mention as i64)
            };
            if valid {
                return ControlFlow::Break(offset - base);
            }
        }
        ControlFlow::Continue(())
    })
}

// The last update in the reply action leases the pane's RichTextState.
// Its closure gets a reference to the window passed as the fifth argument.
fn focus_method(image: &Image, begin: usize, editor: usize) -> Result<usize, String> {
    let (_, end) = image.function_bounds(begin).ok_or("reply action has no bounds")?;
    let table = flow::walk(image, begin, end, |ins, state| {
        if matches!(ins.op, Op::Call(_))
            && state.argument(1)
                == (Value::Offset {
                    from: Holder::Argument(0),
                    offset: editor as i64,
                })
            && state.pointee(state.pointee(state.argument(4))) == Value::Argument(4)
            && let Value::Address(table) = state.argument(5)
        {
            return ControlFlow::Break(table);
        }
        ControlFlow::Continue(())
    })
    .ok_or("focus update for the pane editor missing")?;
    let (start, end) = image
        .slot(table + offset_of!(Vtable, call), Slots::InCode)
        .and_then(|at| image.function_bounds(at))
        .ok_or("focus update closure missing")?;
    let focus = flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op
            && state.argument(0) == Value::Argument(1)
            && state.argument(2) == Value::Argument(3)
        {
            return ControlFlow::Break(at);
        }
        ControlFlow::Continue(())
    })
    .ok_or("editor focus method missing")?;
    arguments::forwards_leaf(image, focus, 3).map_err(|err| err.describe("editor focus"))?;
    let window = image.functions_at_column(b"gpui/src/window.rs", 20);
    let target = x86_code(image, focus, focus + 64)
        .into_iter()
        .find(|ins| ins.is_jmp_short_or_near() || ins.is_call_near())
        .map(|ins| ins.near_branch_target() as usize)
        .ok_or("editor focus does not call the window")?;
    window
        .iter()
        .any(|&(at, _)| at == target)
        .then_some(focus)
        .ok_or_else(|| "editor focus does not reach Window::focus".to_owned())
}

// The editor passes its own FocusHandle to Window::focus. Verify that
// this method reads both halves of that handle before borrowing the key.
fn focus_handle(image: &Image, focus: usize) -> Option<usize> {
    let (window, handle) = flow::walk(image, focus, focus + 64, |ins, state| {
        if let Op::Jump(Target::Direct(at)) | Op::Call(Target::Direct(at)) = ins.op
            && state.argument(0) == Value::Argument(1)
            && state.argument(2) == Value::Argument(2)
            && let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.argument(1)
            && offset > 0
        {
            return ControlFlow::Break((at, offset as usize));
        }
        ControlFlow::Continue(())
    })?;
    let mut generation = false;
    flow::walk(image, window, window + 128, |ins, state| {
        if let Op::Load { mem, size: 4, .. } = ins.op
            && let Value::Loaded {
                from: Holder::Argument(1),
                offset,
                ..
            } = state.load(mem, 0, 4)
        {
            if generation && offset == 4 {
                return ControlFlow::Break(handle);
            }
            generation = offset == 0;
        }
        ControlFlow::Continue(())
    })
}

fn locate(image: &Image, found: &Found, editor: usize) -> Result<Controls, String> {
    if found.copied > size_of::<Storage>() || found.layout.mention + 1 >= found.copied {
        return Err("unknown pending reply size".into());
    }
    let (_, end) = image
        .function_bounds(found.getter)
        .ok_or("reply getter has no bounds")?;
    let lookup = flow::walk(image, found.getter, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op
            && matches!(state.argument(0), Value::Stack(_))
            && state.argument(1)
                == (Value::Loaded {
                    from: Holder::Argument(2),
                    offset: 0,
                    size: 8,
                })
        {
            return ControlFlow::Break(at);
        }
        ControlFlow::Continue(())
    })
    .ok_or("pending reply service missing")?;
    let clears = found
        .callbacks
        .iter()
        .filter_map(|&at| {
            let bounds = image.function_bounds(at)?;
            Some((at, setter(image, bounds, lookup, found, true)?))
        })
        .collect::<Vec<_>>();
    let [(clear, slot)] = clears[..] else {
        return Err("reply clear callback missing or ambiguous".into());
    };
    let begin = image
        .choose_in_file(&[b"src/chat/pane_edit.rs"], 30, Survivors::One, |bounds| {
            (setter(image, bounds, lookup, found, false) == Some(slot))
                .then_some(bounds.0)
                .ok_or_else(|| "reply setter or its message and mention flags missing".to_owned())
        })
        .named("begin reply")?;
    let focus = focus_method(image, begin, editor)?;
    Ok(Controls {
        begin: x86_entry(image, begin, 6)?,
        clear: x86_entry(image, clear, 2)?,
        jump: x86_entry(image, found.jump, 2)?,
        pane_jump: locate_pane_jump(image, found, lookup),
        toggle: x86_entry(image, found.toggle, 2)?,
        focus,
        focus_handle: focus_handle(image, focus),
        can_mention: found.layout.mention + 1,
    })
}

pub(super) fn install(image: &Image, found: &Found, editor: usize) -> Result<(), String> {
    let controls = locate(image, found, editor)?;
    CONTROLS
        .set(controls)
        .map_err(|_| "reply controls already installed".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_reply_actions_cannot_change_a_new_target_or_toggle_twice() {
        let reply = Reply {
            message: 123,
            mention: false,
            can_mention: Some(true),
        };
        for action in [Action::Clear, Action::Jump, Action::Mention(true)] {
            assert!(!action.available(456, reply));
            assert!(!action.applies(reply, Reply { message: 456, ..reply }));
            assert!(!action.applies(reply, Reply { mention: true, ..reply }));
            assert!(action.applies(reply, reply));
        }
        assert!(!Action::Mention(false).applies(reply, reply));
        assert!(!Action::Mention(false).applies(reply, Reply { mention: true, ..reply }));
        for can_mention in [None, Some(false)] {
            let locked = Reply { can_mention, ..reply };
            assert!(Action::Clear.available(123, locked));
            assert!(Action::Jump.available(123, locked));
            assert!(Action::Clear.applies(locked, locked));
            assert!(!Action::Clear.applies(reply, locked));
            assert!(!Action::Mention(true).available(123, locked));
            assert!(!Action::Mention(true).applies(locked, locked));
        }
    }

    #[test]
    fn locates_native_reply_actions_and_editor_focus() {
        use crate::utils::pins::{Offset, Pins, Size};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let found = super::super::locate(&image, composer).unwrap();
        let editor = crate::plugin_api::composer::editor_offset(&image).unwrap();
        let controls = locate(&image, &found, editor).unwrap();
        let mut pins = Pins::open(&image, "composer_actions");
        pins.address("begin", controls.begin);
        pins.address("clear", controls.clear);
        pins.address("jump", controls.jump);
        pins.address("toggle", controls.toggle);
        pins.address("focus", controls.focus);
        pins.pin(
            "focus_handle_offset",
            Offset(controls.focus_handle.expect("editor focus handle")),
        );
        pins.pin("can_mention_offset", Offset(controls.can_mention));
        pins.pin("reply_size", Size(found.copied));
        let jump = controls.pane_jump.expect("pane-local message jump ABI");
        pins.address("pane_jump_lookup", jump.lookup);
        pins.pin("pane_jump_channel_offset", Offset(jump.channel));
        pins.pin("pane_jump_descriptor_size", Size(jump.size));
        pins.pin("pane_jump_slot_offset", Offset(jump.target));
    }
}
