//! Extend a user reveal inside Phoenix's own mutable borrow. Only ordinals
//! hidden by the last complete render of that message are eligible.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Callees, Image, Survivors, choose};
use crate::utils::ops::{self, Cond, Flags, Op, Operand};

use super::{RENDERED_ROWS, direct_call, markup_code, spoilers};

struct Target {
    render: usize,
    message: usize,
    query: usize,
    sites: [usize; 2],
}

// Both builders save the queried u16 immediately before the call and load
// that same slot when constructing the native RevealSpoiler action.
fn visibility(body: &[Instruction], action: u64) -> Option<(usize, usize)> {
    let index = body.windows(3).find_map(|part| {
        let [load, store, tag] = part else { return None };
        (tag.code() == Code::Mov_r64_imm64
            && tag.immediate64() == action
            && load.code() == Code::Movzx_r32_rm16
            && load.memory_base() == Register::RBP
            && store.code() == Code::Mov_rm16_r16
            && store.op1_register().full_register() == load.op0_register().full_register())
        .then_some(load.memory_displacement64())
    })?;
    body.windows(4).find_map(|part| {
        let [save, call, next, after] = part else { return None };
        let invert = if next.mnemonic() == Mnemonic::Nop { after } else { next };
        if save.code() != Code::Mov_rm16_r16
            || save.op1_register() != Register::R8W
            || save.memory_base() != Register::RBP
            || save.memory_displacement64() != index
            || invert.mnemonic() != Mnemonic::Xor
            || invert.op0_register() != Register::AL
            || invert.immediate8() != 1
        {
            return None;
        }
        Some((call.ip() as usize, direct_call(call)?))
    })
}

// The token hook runs before the native block builder. Prove that the
// builder queries the same theme, message and ordinal for the spoiler arm.
fn fence_visibility(image: &Image, block: usize, site: usize) -> bool {
    // flow tracks pointer-width copies. The builder saves the spoiler as
    // a u32 and compares its low u16, so track that narrow move explicitly.
    let Some((save, tag)) = markup_code(image, block).and_then(|body| {
        let save = body.iter().find(|i| {
            i.mnemonic() == Mnemonic::Mov && i.op1_register() == Register::R9D && i.op0_register().is_gpr32()
        })?;
        Some((save.ip() as usize, ops::x86_reg(save.op0_register())?))
    }) else {
        return false;
    };
    let mut saved = false;
    let mut compared = false;
    let mut guarded = false;
    flow::walk(image, block, site + 5, |insn, state| {
        if insn.at == site {
            return ControlFlow::Break(
                guarded && [0, 1, 2].map(|n| state.argument(n)) == [6, 5, 4].map(Value::Argument),
            );
        }
        if insn.at == save {
            saved = state.argument(3) == Value::Argument(3);
        } else if insn.writes & tag.bit() != 0 {
            saved = false;
        }
        if let Op::Branch(skip) = insn.op {
            guarded = compared && skip > site && state.test(insn).is_some_and(|test| test.cond == Cond::NotEqual);
        }
        if !matches!(insn.flags, Flags::Kept) {
            compared = saved
                && matches!(insn.flags, Flags::Compared(c)
                if !c.and && c.size == 2 && c.lhs == Operand::Reg(tag) && c.rhs == Operand::Imm(1));
        }
        ControlFlow::Continue(())
    }) == Some(true)
}

// The hosted renderer takes (owner, theme). It passes owner.message to
// either the inline builder as argument three or the block tree as argument
// two. The host constructor must write that same field from argument three.
fn hosted(image: &Image, entry: usize, inline: usize, trees: &[usize]) -> Option<(usize, usize)> {
    let body = markup_code(image, entry)?;
    let [theme, owner] = body.windows(2).find(|pair| {
        pair[0].mnemonic() == Mnemonic::Mov
            && pair[0].op0_kind() == OpKind::Register
            && pair[0].op1_register() == Register::RDX
            && pair[1].mnemonic() == Mnemonic::Mov
            && pair[1].op0_kind() == OpKind::Register
            && pair[1].op1_register() == Register::RCX
    })?
    else {
        return None;
    };
    let argument = |target: usize, id: Register, style: Register| {
        let i = body.iter().position(|ins| direct_call(ins) == Some(target))?;
        let setup = || {
            body[..i]
                .iter()
                .rev()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
        };
        let pass = setup().find(|ins| ins.op0_register() == style)?;
        if pass.mnemonic() != Mnemonic::Mov || pass.op1_register() != theme.op0_register() {
            return None;
        }
        let load = setup().find(|ins| ins.op0_register() == id)?;
        (load.code() == Code::Mov_r64_rm64
            && load.memory_base() == owner.op0_register()
            && load.memory_index() == Register::None)
            .then_some(load.memory_displacement64() as usize)
    };
    let message = argument(inline, Register::R8, Register::R9)?;
    if !trees
        .iter()
        .any(|&tree| argument(tree, Register::RDX, Register::R8) == Some(message))
    {
        return None;
    }
    let initialized = image
        .functions_in_file(b"discord-desktop-chat/src/chat/tree.rs")
        .into_iter()
        .flat_map(|(start, _)| image.callees(start, Callees::DIRECT))
        .filter_map(|target| markup_code(image, target))
        .any(|body| {
            body.iter().any(|ins| {
                ins.code() == Code::Mov_rm64_r64
                    && ins.op1_register() == Register::R8
                    && ins.memory_base() == Register::RDX
                    && ins.memory_index() == Register::None
                    && ins.memory_displacement64() as usize == message
            })
        });
    initialized.then_some((entry, message))
}

fn locate(image: &Image, actions: &spoilers::Actions) -> Result<Target, String> {
    let [inline, block] = actions.builders;
    let query = |entry| markup_code(image, entry).and_then(|body| visibility(&body, actions.action));
    let (text_site, text_query) = query(inline).ok_or("inline spoiler visibility")?;
    let (code_site, code_query) = query(block).ok_or("code block spoiler visibility")?;
    let hash = image.callees(actions.insert, Callees::DIRECT);
    if text_query != code_query
        || !image
            .callees(text_query, Callees::DIRECT)
            .into_iter()
            .flat_map(|get| image.callees(get, Callees::DIRECT))
            .any(|target| hash.contains(&target))
    {
        return Err("visibility and insertion disagree on the native spoiler key".into());
    }
    let trees: Vec<_> = image
        .functions_in_file(b"discord-desktop-markup/src/chat/tree.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let (render, message) = choose(
        image
            .callers(inline)
            .into_iter()
            .filter_map(|site| image.function_bounds(site))
            .filter_map(|(entry, _)| hosted(image, entry, inline, &trees)),
        Survivors::One,
        Ok,
    )
    .named("hosted inline and block message renderer")?;
    arguments::forwards(image, render, 2).map_err(|e| e.describe("hosted renderer"))?;
    arguments::forwards(image, text_query, 3).map_err(|e| e.describe("spoiler visibility"))?;
    Ok(Target {
        render,
        message,
        query: text_query,
        sites: [text_site, code_site],
    })
}

static RENDER: AtomicUsize = AtomicUsize::new(0);
static MESSAGE: AtomicUsize = AtomicUsize::new(0);
static QUERY: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static FENCE_VISIBILITY: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(super) struct Cache {
    rows: HashMap<u64, (u64, Vec<u16>)>,
}

struct Capture {
    message: u64,
    generation: u64,
    hidden: Vec<u16>,
}

impl Cache {
    fn begin(&mut self, message: u64) -> Capture {
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        self.rows.insert(message, (generation, Vec::new()));
        Capture {
            message,
            generation,
            hidden: Vec::new(),
        }
    }

    fn finish(&mut self, mut capture: Capture, include_single: bool) {
        let Some((generation, hidden)) = self.rows.get_mut(&capture.message) else {
            return;
        };
        if *generation != capture.generation {
            return;
        }
        capture.hidden.sort_unstable();
        capture.hidden.dedup();
        if capture.hidden.is_empty() || (capture.hidden.len() == 1 && !include_single) {
            self.forget(capture.message);
            return;
        }
        *hidden = capture.hidden;
    }

    pub(super) fn forget(&mut self, message: u64) {
        self.rows.remove(&message);
    }

    fn take(&mut self, message: u64, span: u16) -> Option<Vec<u16>> {
        let (_, mut hidden) = self.rows.remove(&message)?;
        let clicked = hidden.binary_search(&span).ok()?;
        hidden.remove(clicked);
        Some(hidden)
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

struct RenderScope(Option<Capture>);

impl Drop for RenderScope {
    fn drop(&mut self) {
        let capture = ACTIVE.replace(self.0.take());
        if let Some(capture) = capture
            && !std::thread::panicking()
            && let Ok(mut rows) = RENDERED_ROWS.lock()
        {
            rows.spoilers.finish(capture, extensions::observes_chat_spoilers());
        }
    }
}

extern "C-unwind" fn render(owner: *const u8, theme: *const u8) -> usize {
    // SAFETY: the same field is initialized by the chat host constructor and
    // read by both branches of this two-argument hosted tree renderer.
    let original: extern "C-unwind" fn(*const u8, *const u8) -> usize =
        unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    // The hosted markup can render in its own cached view. Track it before
    // the first subscription, so adding a rule reaches already drawn rows.
    super::remember_row_view(super::Gpui::drawing_view_id());
    if !available() {
        return original(owner, theme);
    }
    let message = unsafe {
        owner
            .add(MESSAGE.load(Ordering::Acquire))
            .cast::<u64>()
            .read_unaligned()
    };
    during_message(
        message,
        // SAFETY: the icon and visibility locators use this same hosted render.
        || unsafe { super::mention_avatars::enter(owner, message) },
        || original(owner, theme),
    )
}

pub(super) fn during_message(
    message: u64,
    mentions: impl FnOnce() -> super::mention_avatars::Row,
    draw: impl FnOnce() -> usize,
) -> usize {
    let _links = extensions::has_visible_slot("message_link_tooltip").then(|| super::link_tooltips::enter(message));
    let _mentions = extensions::needs_mention_row().then(mentions);
    let styles = extensions::has_visible_slot(extensions::INLINE_TEXT_STYLE) && super::inline_text::available();
    let _styles = styles.then(|| super::inline_text::enter(message));
    if !extensions::has_visible_slot("spoiler_shortcut") {
        return draw();
    }
    let capture = RENDERED_ROWS.lock().ok().and_then(|mut rows| {
        let &(channel, _) = rows.by_message.get(&message)?;
        (extensions::is_snowflake(message) && extensions::is_snowflake(channel)).then(|| rows.spoilers.begin(message))
    });
    let _scope = RenderScope(ACTIVE.replace(capture));
    draw()
}

fn native_visibility(theme: *const u8, message: u64, span: u16) -> u8 {
    // SAFETY: both calls use the same (theme, message, ordinal) predicate.
    let original: extern "C-unwind" fn(*const u8, u64, u16) -> u8 =
        unsafe { std::mem::transmute(QUERY.load(Ordering::Acquire)) };
    original(theme, message, span)
}

/// Bypass the capture hook. The builder still records the actual query once.
///
/// # Safety
/// A non-null theme must be borrowed from the current native code block call.
pub(super) unsafe fn fence_revealed(theme: *const u8, message: u64, span: u16) -> bool {
    !theme.is_null() && FENCE_VISIBILITY.load(Ordering::Acquire) && native_visibility(theme, message, span) == 1
}

extern "C-unwind" fn query(theme: *const u8, message: u64, span: u16) -> u8 {
    let revealed = native_visibility(theme, message, span);
    if revealed == 0 {
        ACTIVE.with_borrow_mut(|active| {
            if let Some(capture) = active
                && capture.message == message
            {
                capture.hidden.push(span);
            }
        });
    }
    revealed
}

fn mounted_spans(
    rows: &mut super::RenderedRows,
    channel: u64,
    ids: impl IntoIterator<Item = u64>,
) -> impl Iterator<Item = (u64, Vec<u16>)> {
    ids.into_iter().filter_map(move |id| {
        rows.slot(channel, id)?;
        let cache = &mut rows.spoilers.rows;
        if cache.get(&id)?.1.is_empty() {
            return None;
        }
        Some((id, cache.remove(&id)?.1))
    })
}

pub(super) fn additional(set: usize, message: u64, span: u16) -> Option<Vec<(u64, Vec<u16>)>> {
    if !available() || !extensions::has_visible_slot("spoiler_shortcut") {
        return None;
    }
    let held = extensions::key_held;
    let scope = extensions::spoiler_shortcut(held(0x11), held(0x10), held(0x12));
    let mut rows = RENDERED_ROWS.lock().ok()?;
    let hidden = rows.spoilers.take(message, span)?;
    let scope = scope?;
    let mut extra = vec![(message, hidden)];
    if scope == extensions::SpoilerScope::Chat {
        let channel = rows.by_message.get(&message)?.0;
        let ids = super::spoiler_pane::members(set, channel, message)?;
        extra.extend(mounted_spans(&mut rows, channel, ids));
        if extra.len() > 1 {
            super::spoiler_pane::redraw();
        }
    }
    Some(extra)
}

pub(super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

pub(super) fn install(image: &Image, actions: &spoilers::Actions) -> Result<(), String> {
    let target = locate(image, actions)?;
    let fence = fence_visibility(image, actions.builders[1], target.sites[1]);
    if let Err(reason) = super::timeline_markup::install(image, actions.builders[0]) {
        crate::log(&format!("native timeline markup unavailable: {reason}"));
    }
    if let Err(reason) = super::mention_avatars::prepare(image, target.render, actions.builders[0]) {
        crate::log(&format!("native mention avatars unavailable: {reason}"));
    }
    if let Err(reason) = super::inline_text::install(image, actions.builders[0]) {
        crate::log(&format!("native inline text styles unavailable: {reason}"));
    }
    if let Err(reason) = super::markdown_tables::install(image, target.render, actions.builders[0]) {
        crate::log(&format!("native Markdown tables unavailable: {reason}"));
    }
    for site in target.sites {
        replace_direct_call(image, site, target.query, query as *const () as usize, || {
            QUERY.store(target.query, Ordering::Release);
            Ok(())
        })?;
    }
    MESSAGE.store(target.message, Ordering::Release);
    // SAFETY: the verified host takes its owner and theme by reference and
    // returns one pointer-sized native tree. The wrapper forwards all three.
    let hook = unsafe { Hook::install(target.render, render as *const () as usize, &RENDER) }?;
    std::mem::forget(hook);
    FENCE_VISIBILITY.store(fence, Ordering::Release);
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
pub(super) fn test_message_host(image: &Image) -> (usize, usize) {
    let actions = spoilers::locate(image).expect("native spoiler actions");
    let target = locate(image, &actions).expect("hosted markdown");
    (target.render, actions.builders[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_chat_queries_the_same_key_as_the_native_reveal_actions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let actions = spoilers::locate(&image).expect("native spoiler actions");
        let target = locate(&image, &actions).expect("hosted markdown and visibility");
        assert_ne!(target.sites[0], target.sites[1]);
        assert_ne!(target.render, target.query);
        assert!(fence_visibility(&image, actions.builders[1], target.sites[1]));
        assert!(!fence_visibility(&image, actions.builders[0], target.sites[0]));
    }

    #[test]
    fn only_the_clicked_hidden_span_can_expand_its_own_message_once() {
        let mut cache = Cache::default();
        let message = 1_555_555_111_222_333_444u64;
        let other = message + (1 << 32);
        let mut first = cache.begin(message);
        first.hidden.extend([7, 2, 7, 31, u16::MAX]);
        let mut second = cache.begin(other);
        second.hidden.extend([7, 10]);
        cache.finish(first, false);
        cache.finish(second, false);
        assert_eq!(cache.take(message, 7), Some(vec![2, 31, u16::MAX]));
        assert_eq!(cache.take(message, 7), None);
        assert_eq!(cache.take(other, 2), None);
    }

    #[test]
    fn edited_or_recycled_rows_cannot_publish_superseded_spans() {
        let mut cache = Cache::default();
        let mut old = cache.begin(9);
        old.hidden.extend([0, 1, 2, 3]);
        let mut new = cache.begin(9);
        new.hidden.extend([0, 3]);
        cache.finish(new, false);
        cache.finish(old, false);
        assert_eq!(cache.take(9, 0), Some(vec![3]));
        let mut stale = cache.begin(9);
        stale.hidden.extend([0, 1]);
        cache.forget(9);
        cache.finish(stale, false);
        assert_eq!(cache.take(9, 0), None);
    }

    #[test]
    fn slot_reuse_cannot_retain_hidden_ordinals_from_virtualized_history() {
        use super::super::{ROW_ID_SLOTS, RenderedRows};

        let mut rows = RenderedRows::default();
        for id in 1..=ROW_ID_SLOTS as u64 {
            rows.remember(8, id);
        }
        let mut first = rows.spoilers.begin(1);
        first.hidden.extend([4, 9]);
        rows.spoilers.finish(first, false);
        rows.remember(7, ROW_ID_SLOTS as u64 + 1);
        assert_eq!(rows.spoilers.take(1, 4), None);
        assert_eq!(rows.slot(7, ROW_ID_SLOTS as u64 + 1), Some(0));
    }

    #[test]
    fn incomplete_or_empty_or_single_span_renders_retire_previous_snapshot() {
        let mut cache = Cache::default();
        for hidden in [vec![], vec![5], vec![5, 5]] {
            let mut initial = cache.begin(11);
            initial.hidden.extend([5, 9]);
            cache.finish(initial, false);
            let mut rerender = cache.begin(11);
            rerender.hidden = hidden;
            assert!(cache.rows[&11].1.is_empty());
            cache.finish(rerender, false);
            assert!(!cache.rows.contains_key(&11));
        }
    }

    #[test]
    fn spoiler_pane_keeps_single_hidden_ordinals_and_excludes_history_edits_and_partial_renders() {
        let mut rows = super::super::RenderedRows::default();
        for id in 1..=5 {
            rows.remember(if id == 3 { 9 } else { 8 }, id);
            let mut capture = rows.spoilers.begin(id);
            capture.hidden.extend([1, 1]);
            rows.spoilers.finish(capture, true);
        }
        rows.spoilers.forget(4);
        let mut pending = rows.spoilers.begin(5);
        pending.hidden.push(11);
        let spans: Vec<_> = mounted_spans(&mut rows, 8, [2, 2, 3, 4, 5]).collect();
        assert_eq!(spans, [(2, vec![1])]);
        rows.spoilers.finish(pending, true);
        assert_eq!(rows.spoilers.rows[&1].1, [1]);
        assert_eq!(rows.spoilers.rows[&3].1, [1]);
        assert_eq!(rows.spoilers.rows[&5].1, [11]);
        assert!(!rows.spoilers.rows.contains_key(&4));
    }
}
