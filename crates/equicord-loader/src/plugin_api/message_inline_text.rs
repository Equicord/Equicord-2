//! More cuts for Phoenix's own plain-text runs. A cut has to survive the
//! native UTF-8/math filter, then the corresponding substring must actually
//! be copied into the plain text constructor. No mutation of the parsed tree.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};
use unicode_segmentation::UnicodeSegmentation;

use crate::plugin_api::extensions::{self, InlineTextStyle};
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Survivors, choose};

use super::{direct_call, markup_code, mentions, rendered_channel, shortcuts};

const WORD: usize = size_of::<usize>();
const MAX_MATCHES: usize = 256;

#[repr(C)]
struct Vector<T> {
    capacity: usize,
    data: *mut T,
    len: usize,
}

#[repr(C)]
struct Inline {
    text: Vector<u8>,
    runs: Vector<u8>,
    actions: Vector<u8>,
}

#[derive(PartialEq)]
struct Layout {
    run: usize,
    action: usize,
    code: usize,
    link: usize,
    mention: usize,
    timestamp: usize,
    spoiler: usize,
}

#[derive(PartialEq)]
struct Call {
    site: usize,
    entry: usize,
}

impl Call {
    fn at(i: &Instruction) -> Option<Self> {
        Some(Self {
            site: i.ip() as usize,
            entry: direct_call(i)?,
        })
    }
}

struct Target {
    retain: Call,
    grow: usize,
    copy: Call,
    span: Call,
    layout: Layout,
    style: mentions::TextStyle,
}

fn field(i: &Instruction, base: Register, offset: usize) -> bool {
    i.memory_base() == base && i.memory_displacement64() as usize == offset && i.memory_index() == Register::None
}

// The native builder tests these flags on the Span copied from a run.
// Validate its code, mention and spoiler offsets against reads in the tree.
fn layout(builder: &[Instruction], tree: &[Instruction], run: usize, action: usize) -> Option<Layout> {
    let flag = |code: Code, value: Option<u8>| {
        let mut found = builder.iter().filter(|i| {
            i.code() == code
                && i.memory_base() == Register::RDI
                && i.memory_index() == Register::None
                && value.is_none_or(|v| i.immediate8() == v)
        });
        let offset = WORD.checked_add(found.next()?.memory_displacement64() as usize)?;
        (offset + WORD <= run && found.next().is_none()).then_some(offset)
    };
    let layout = Layout {
        run,
        action,
        code: flag(Code::Movzx_r32_rm8, None)?,
        link: flag(Code::Cmp_rm8_imm8, Some(1))?,
        mention: flag(Code::Cmp_rm32_imm8, Some(u8::MAX))?,
        timestamp: flag(Code::Test_rm8_imm8, Some(1))?,
        spoiler: flag(Code::Cmp_rm16_imm8, Some(1))?,
    };
    let compare = |code, offset: usize, imm| {
        tree.iter()
            .any(|i| i.code() == code && i.memory_displacement64() as usize == offset && i.immediate8() == imm)
    };
    (builder.iter().any(|i| {
        i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::RDI && i.op1_register() == Register::RDX
    }) && layout.link == layout.code + 1
        && layout.timestamp == layout.link + 1
        && compare(Code::Cmp_rm8_imm8, layout.code, 0)
        && compare(Code::Cmp_rm16_imm8, layout.spoiler, 1)
        && compare(Code::Cmp_rm32_imm8, layout.mention, u8::MAX))
    .then_some(layout)
}

// Vec<usize>::retain receives (&Inline, &inline_math). Confirm it reads
// the three initialized Vec fields and removes non-boundary UTF-8 indices.
fn retainer(image: &Image, p: &[Instruction]) -> Option<(Call, u64)> {
    let [args, inline, math, store, cuts, pass, call, len, cmp] = p else {
        return None;
    };
    if args.mnemonic() != Mnemonic::Lea
        || args.op0_register() != Register::RDX
        || inline.code() != Code::Mov_rm64_r64
        || !field(inline, Register::RDX, 0)
        || math.mnemonic() != Mnemonic::Lea
        || !field(store, Register::RDX, WORD)
        || store.op1_register() != math.op0_register()
        || cuts.mnemonic() != Mnemonic::Lea
        || cuts.memory_base() != Register::RBP
        || pass.op0_register() != Register::RCX
        || pass.op1_register() != cuts.op0_register()
        || !field(len, cuts.op0_register(), 2 * WORD)
        || cmp.code() != Code::Cmp_rm64_imm8
        || cmp.immediate8() != 2
    {
        return None;
    }
    let call = Call::at(call)?;
    let body = markup_code(image, call.entry)?;
    let reads = |base, offset| {
        body.iter()
            .any(|i| i.code() == Code::Mov_r64_rm64 && field(i, base, offset))
    };
    (reads(Register::RCX, WORD)
        && reads(Register::RCX, 2 * WORD)
        && reads(Register::RDX, 0)
        && reads(Register::RDX, WORD)
        && reads(Register::R9, WORD)
        && reads(Register::R9, 2 * WORD)
        && body
            .iter()
            .any(|i| i.code() == Code::Cmp_rm8_imm8 && i.immediate8() == 0xc0)
        && body
            .iter()
            .any(|i| i.code() == Code::Mov_rm64_r64 && field(i, Register::RCX, 2 * WORD)))
    .then_some((call, cuts.memory_displacement64()))
}

// Both loops append to this same Vec. The first accumulates byte lengths
// from runs, the next passes each action range to the native range checker.
fn pushes(image: &Image, p: &[Instruction], cuts: u64) -> Option<(usize, usize, usize)> {
    let [
        data,
        count,
        _,
        _,
        _,
        _,
        add,
        full,
        _,
        _,
        call,
        _,
        step,
        load,
        push,
        _,
        len,
        _,
        actions,
        n,
        ..,
    ] = p
    else {
        return None;
    };
    let base = data.memory_base();
    let vec = size_of::<Vector<u8>>();
    if data.code() != Code::Mov_r64_rm64
        || !field(data, base, vec + WORD)
        || count.mnemonic() != Mnemonic::Imul
        || count.op_count() != 3
        || !field(count, base, vec + 2 * WORD)
        || add.code() != Code::Add_r64_rm64
        || !field(add, data.op0_register(), 0)
        || full.code() != Code::Cmp_r64_rm64
        || !field(full, Register::RBP, cuts as usize)
        || step.code() != Code::Add_rm64_imm8
        || step.op0_register() != data.op0_register()
        || count.immediate(2) != u64::from(step.immediate8())
        || !field(load, Register::RBP, cuts as usize + WORD)
        || push.memory_base() != load.op0_register()
        || push.memory_index_scale() as usize != WORD
        || !field(len, Register::RBP, cuts as usize + 2 * WORD)
        || !field(actions, base, 2 * vec + WORD)
        || !field(n, base, 2 * vec + 2 * WORD)
    {
        return None;
    }
    let grow = direct_call(call)?;
    let slow = markup_code(image, grow)?;
    if !slow.windows(3).any(|s| {
        s[0].code() == Code::Mov_r32_imm32
            && s[0].op0_register() == Register::R8D
            && s[0].immediate32() == 1
            && s[1].code() == Code::Mov_r32_imm32
            && s[1].op0_register() == Register::R9D
            && s[1].immediate32() as usize == WORD
            && direct_call(&s[2]).is_some()
    }) {
        return None;
    }
    let action = p.windows(8).find_map(|w| {
        let [ptr, len, start, end, call, _, _, next] = w else {
            return None;
        };
        (field(ptr, base, WORD)
            && field(len, base, 2 * WORD)
            && field(start, actions.op0_register(), 0)
            && field(end, actions.op0_register(), WORD)
            && direct_call(call).is_some()
            && next.code() == Code::Add_rm64_imm8
            && next.op0_register() == actions.op0_register()
            && next.immediate8() as usize >= 2 * WORD)
            .then_some(next.immediate8() as usize)
    })?;
    Some((grow, step.immediate8() as usize, action))
}

// Only the untransformed substring path copies its source and immediately
// hands the resulting String (capacity, pointer, length) to the text wrapper.
fn plain_text(p: &[Instruction], wrapper: usize) -> Option<(Call, Call)> {
    let [dst, src, len, copy, cap, ptr, size, _, _, _, _, _, text, style, call] = p else {
        return None;
    };
    if direct_call(call)? != wrapper
        || dst.op0_register() != Register::RCX
        || src.op0_register() != Register::RDX
        || len.op0_register() != Register::R8
        || ptr.op1_register() != dst.op1_register()
        || size.op1_register() != len.op1_register()
        || text.mnemonic() != Mnemonic::Lea
        || text.op0_register() != Register::RDX
        || style.mnemonic() != Mnemonic::Lea
        || style.op0_register() != Register::R8
        || ![cap, ptr, size].iter().enumerate().all(|(index, i)| {
            i.code() == Code::Mov_rm64_r64
                && field(i, Register::RBP, text.memory_displacement64() as usize + index * WORD)
        })
    {
        return None;
    }
    Some((Call::at(copy)?, Call::at(call)?))
}

fn locate(image: &Image, tree: &[Instruction], style: mentions::TextStyle) -> Result<Target, String> {
    let (retain, cuts) = choose(tree.windows(9).filter_map(|p| retainer(image, p)), Survivors::One, Ok)
        .named("inline UTF-8 boundary filter")?;
    let (grow, run, action) = choose(
        tree.windows(64).filter_map(|p| pushes(image, p, cuts)),
        Survivors::One,
        Ok,
    )
    .named("inline run and action boundaries")?;
    let builder = markup_code(image, style.builder).ok_or("inline text style builder")?;
    let layout = layout(&builder, tree, run, action).ok_or("inline style flags")?;
    let (copy, span) = choose(
        tree.windows(15).filter_map(|p| plain_text(p, style.wrapper)),
        Survivors::One,
        Ok,
    )
    .named("inline plain text copy and constructor")?;
    for (entry, arity) in [(retain.entry, 2), (grow, 1), (span.entry, 3)] {
        arguments::forwards(image, entry, arity).map_err(|err| err.describe("inline text"))?;
    }
    Ok(Target {
        retain,
        grow,
        copy,
        span,
        layout,
        style,
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Paint {
    color: Option<[f32; 4]>,
    background: Option<[f32; 4]>,
}

struct Rule {
    text: String,
    paint: Paint,
}

impl Rule {
    fn resolve(rule: InlineTextStyle) -> Option<Self> {
        let color = rule.color.as_deref().and_then(mentions::resolve_color);
        let background = rule.background.as_deref().and_then(mentions::resolve_color);
        (color.is_some() || background.is_some()).then_some(Self {
            text: rule.text,
            paint: Paint { color, background },
        })
    }
}

const GRAPHEME: u8 = 1;
const CUT: u8 = 2;
const PROTECTED: u8 = 4;

fn matches(text: &str, marks: &mut [u8], rules: &[Rule]) -> Vec<(Range<usize>, Paint)> {
    for (index, _) in text.grapheme_indices(true) {
        marks[index] |= GRAPHEME;
    }
    marks[text.len()] |= GRAPHEME;
    let mut result = Vec::new();
    // Registry order wins. Mark accepted ranges immediately, so adjacent
    // literals can share a cut while overlapping ones can never split a hit.
    for rule in rules {
        if rule.text.is_empty() {
            continue;
        }
        let mut cursor = 0;
        while let Some(offset) = text[cursor..].find(&rule.text) {
            let start = cursor + offset;
            let end = start + rule.text.len();
            let boundary = (start + 1..end).rfind(|&i| marks[i] & (CUT | PROTECTED) != 0);
            if marks[start] & (GRAPHEME | PROTECTED) != GRAPHEME || marks[end] & GRAPHEME == 0 || boundary.is_some() {
                // An overlapping occurrence can still start at the last
                // native cut or the next unprotected grapheme.
                let next = boundary.unwrap_or(start + 1);
                let Some(index) = (next..text.len()).find(|&i| marks[i] & (GRAPHEME | PROTECTED) == GRAPHEME) else {
                    break;
                };
                cursor = index;
                continue;
            }
            result.push((start..end, rule.paint));
            cursor = end;
            for mark in &mut marks[start..end] {
                *mark |= PROTECTED;
            }
            if result.len() == MAX_MATCHES {
                return result;
            }
        }
    }
    result
}

impl Layout {
    unsafe fn protect(&self, inline: &Inline, mut protect: impl FnMut(Range<usize>) -> Option<()>) -> Option<()> {
        let mut start = 0usize;
        for i in 0..inline.runs.len {
            // SAFETY: the run loop and builder agree on the leading length
            // and all fields read from the following Span. No padding reads.
            let run = unsafe { inline.runs.data.add(i * self.run) };
            let len = unsafe { run.cast::<usize>().read_unaligned() };
            let end = start.checked_add(len)?;
            if end > inline.text.len {
                return None;
            }
            let special = unsafe {
                *run.add(self.code) != 0
                    || *run.add(self.link) != 0
                    || *run.add(self.timestamp) != 0
                    || run.add(self.spoiler).cast::<u16>().read_unaligned() != 0
                    || run.add(self.mention).cast::<u32>().read_unaligned() != u32::MAX
            };
            if special {
                protect(start..end)?;
            }
            start = end;
        }
        if start != inline.text.len && inline.runs.len != 0 {
            return None;
        }
        for i in 0..inline.actions.len {
            // SAFETY: the action loop passes the two leading words as byte offsets.
            let action = unsafe { inline.actions.data.add(i * self.action).cast::<usize>() };
            let range = unsafe { action.read_unaligned()..action.add(1).read_unaligned() };
            protect(range)?;
        }
        Some(())
    }
}

/// A paragraph borrowed unchanged may still have active links. Its displayed
/// bytes must match, and the original block keeps its own runs and actions.
/// SAFETY: `data` references an Inline borrowed from the current block tree.
pub(super) unsafe fn matches_borrowed(data: *const u8, text: &str) -> bool {
    let inline = unsafe { &*data.cast::<Inline>() };
    if inline.text.len != text.len()
        || inline.text.len > inline.text.capacity
        || inline.actions.len > inline.actions.capacity
        || inline.actions.len != 0 && inline.actions.data.is_null()
        || inline.runs.len > inline.runs.capacity
        || inline.runs.len > text.len()
        || inline.runs.len != 0 && inline.runs.data.is_null()
    {
        return false;
    }
    if text.is_empty() {
        return inline.actions.len == 0;
    }
    if inline.text.data.is_null() {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(inline.text.data, text.len()) };
    bytes == text.as_bytes()
}

/// A replaced block or new table cell must contain no special runs or actions.
/// SAFETY: `data` references an Inline borrowed from the current block tree.
pub(super) unsafe fn matches_plain(data: *const u8, text: &str) -> bool {
    let Some(target) = TARGET.get() else { return false };
    let inline = unsafe { &*data.cast::<Inline>() };
    inline.actions.len == 0
        && unsafe { matches_borrowed(data, text) }
        && unsafe { target.layout.protect(inline, |_| None) }.is_some()
}

#[derive(Default)]
struct Row {
    rules: Vec<Rule>,
    hits: Vec<(Range<usize>, Paint)>,
    copied: Option<(usize, usize, Paint)>,
}

impl Row {
    unsafe fn split(&mut self, inline: &Inline, cuts: &mut Vector<usize>, target: &Target) -> Option<()> {
        self.hits.clear();
        self.copied = None;
        let len = inline.text.len;
        if self.rules.is_empty()
            || len == 0
            || len > 64 * 1024
            || len > inline.text.capacity
            || inline.runs.len > inline.runs.capacity
            || inline.actions.len > inline.actions.capacity
            || cuts.len < 2
            || cuts.len > cuts.capacity
        {
            return None;
        }
        // SAFETY: the inline filter borrows this UTF-8 buffer for the render.
        let bytes = unsafe { std::slice::from_raw_parts(inline.text.data, len) };
        let text = std::str::from_utf8(bytes).ok()?;
        if !self.rules.iter().any(|rule| text.contains(&rule.text)) {
            return None;
        }
        let mut marks = vec![0; len + 1];
        unsafe {
            target.layout.protect(inline, |range| {
                marks[..len].get_mut(range)?.fill(PROTECTED);
                Some(())
            })?;
        }
        // SAFETY: borrow only the initialized indices before any Vec growth.
        for &cut in unsafe { std::slice::from_raw_parts(cuts.data, cuts.len) } {
            if let Some(mark) = marks.get_mut(cut) {
                *mark |= CUT;
            }
        }
        let base = inline.text.data as usize;
        self.hits = matches(text, &mut marks, &self.rules);
        self.hits.sort_unstable_by_key(|(range, _)| range.start);
        for (range, _) in &mut self.hits {
            for index in [range.start, range.end] {
                if marks[index] & CUT != 0 {
                    continue;
                }
                if cuts.len == cuts.capacity {
                    // SAFETY: the same native Vec<usize>::grow_one call as the
                    // preceding run loop. Phoenix retains the allocation.
                    let grow: extern "C-unwind" fn(*mut Vector<usize>) = unsafe { std::mem::transmute(target.grow) };
                    grow(cuts);
                }
                if cuts.len >= cuts.capacity {
                    return None;
                }
                unsafe { cuts.data.add(cuts.len).write(index) };
                cuts.len += 1;
                marks[index] |= CUT;
            }
            range.start += base;
            range.end += base;
        }
        Some(())
    }

    fn copy(&mut self, dst: usize, src: usize, len: usize) {
        self.copied = self
            .hits
            .binary_search_by_key(&src, |(range, _)| range.start)
            .ok()
            .map(|i| &self.hits[i])
            .filter(|(range, _)| range.len() == len)
            .map(|(_, paint)| (dst, len, *paint));
    }

    fn take(&mut self, dst: usize, len: usize) -> Option<Paint> {
        let (address, size, paint) = self.copied.take()?;
        (address == dst && size == len).then_some(paint)
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Row>> = const { RefCell::new(None) };
}

pub(super) struct Scope(Option<Row>);

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.replace(self.0.take());
    }
}

pub(super) fn enter(message: u64) -> Scope {
    let row = rendered_channel(message).and_then(|channel| {
        let rules: Vec<_> = extensions::inline_text_styles(channel, message)
            .into_iter()
            .filter_map(Rule::resolve)
            .collect();
        (!rules.is_empty()).then_some(Row {
            rules,
            ..Row::default()
        })
    });
    Scope(ACTIVE.replace(row))
}

static TARGET: OnceLock<Target> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

extern "C-unwind" fn retain(cuts: *mut Vector<usize>, args: *const *const Inline) {
    let target = TARGET.get().unwrap();
    // SAFETY: only the verified Vec::retain call with (&Inline, &math).
    let original: extern "C-unwind" fn(*mut Vector<usize>, *const *const Inline) =
        unsafe { std::mem::transmute(target.retain.entry) };
    ACTIVE.with_borrow_mut(|active| {
        if let Some(row) = active {
            unsafe { row.split(&**args, &mut *cuts, target) };
        }
    });
    original(cuts, args);
}

extern "C-unwind" fn copy(dst: *mut u8, src: *const u8, len: usize) -> *mut u8 {
    // SAFETY: only the direct copy in the untransformed text path. No other
    // copies are intercepted and the original return value is preserved.
    let original: extern "C-unwind" fn(*mut u8, *const u8, usize) -> *mut u8 =
        unsafe { std::mem::transmute(TARGET.get().unwrap().copy.entry) };
    ACTIVE.with_borrow_mut(|active| {
        if let Some(row) = active {
            row.copy(dst as usize, src as usize, len);
        }
    });
    original(dst, src, len)
}

extern "C-unwind" fn span(out: *mut u8, text: *const Vector<u8>, style: *mut u8) -> *mut u8 {
    let target = TARGET.get().unwrap();
    // SAFETY: Phoenix moves the String and its owned style into a native
    // rich span. Only set the two Option<Hsla> fields it copies separately.
    let original: extern "C-unwind" fn(*mut u8, *const Vector<u8>, *mut u8) -> *mut u8 =
        unsafe { std::mem::transmute(target.span.entry) };
    ACTIVE.with_borrow_mut(|active| {
        let Some(row) = active else { return };
        let Some(paint) = (unsafe { row.take((*text).data as usize, (*text).len) }) else {
            return;
        };
        if let Some(color) = paint.color {
            unsafe { mentions::apply(style, target.style.foreground, color) };
        }
        if let Some(color) = paint.background {
            unsafe { mentions::apply(style, target.style.background, color) };
        }
    });
    original(out, text, style)
}

pub(super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire) && shortcuts::available()
}

pub(super) fn install(image: &Image, inline: usize) -> Result<(), String> {
    let tree = markup_code(image, inline).ok_or("inline markup tree")?;
    let style = mentions::text_style().ok_or("inline text constructor")?;
    let target = locate(image, &tree, style)?;
    TARGET.set(target).map_err(|_| "inline text already initialized")?;
    let target = TARGET.get().unwrap();
    for (call, handler) in [
        (&target.span, span as *const ()),
        (&target.copy, copy as *const ()),
        (&target.retain, retain as *const ()),
    ] {
        replace_direct_call(image, call.site, call.entry, handler as usize, || Ok(()))?;
    }
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(text: &str, hue: f32) -> Rule {
        Rule {
            text: text.to_owned(),
            paint: Paint {
                color: Some([hue, 0.5, 0.5, 1.]),
                background: None,
            },
        }
    }

    #[test]
    fn timeline_body_uses_only_the_retained_message_after_header_layout() {
        use super::super::{RENDERING_ROW, clear_rendered_rows, remember_rendered};
        use extensions::INLINE_TEXT_STYLE;

        let channel = 1_555_555_111_222_333_440;
        let message = channel + 1;
        let other = message + (1 << 32);
        let target = message.to_string();
        let owner = "TimelineBody";
        let add = |id, channel: u64| {
            let meta = serde_json::json!({ "channelId": channel.to_string(), "text": "word", "background": "#24dc99" });
            extensions::register(owner, INLINE_TEXT_STYLE, &target, id, meta).unwrap();
        };
        add("matching", channel);
        add("wrong-channel", channel + 1);
        remember_rendered(channel, message);
        remember_rendered(channel, other);
        RENDERING_ROW.set((channel, message));
        assert_eq!(RENDERING_ROW.take(), (channel, message));
        let count = || ACTIVE.with_borrow(|row| row.as_ref().map_or(0, |r| r.rules.len()));
        {
            let _body = enter(message);
            assert_eq!(count(), 1);
            {
                let _other = enter(other);
                assert_eq!(count(), 0);
            }
            assert_eq!(count(), 1);
        }
        assert_eq!(count(), 0);
        clear_rendered_rows();
        let _expired = enter(message);
        assert_eq!(count(), 0);
        for id in ["matching", "wrong-channel"] {
            assert!(extensions::unregister(owner, INLINE_TEXT_STYLE, &target, id));
        }
    }

    #[test]
    fn inline_text_native_cuts_and_plain_copy_share_the_rich_constructor() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (_, inline) = shortcuts::test_message_host(&image);
        let tree = markup_code(&image, inline).expect("inline tree");
        let style = mentions::locate_style(&image, &tree).expect("rich text constructor");
        let mut target = locate(&image, &tree, style).expect("native cut and span sites");
        assert_eq!(target.span.entry, style.wrapper);
        assert!(target.layout.run > target.layout.timestamp);
        assert_ne!(target.retain.entry, target.grow);
        // Use the measured strides to exercise every protected arm. Only
        // the final two plain runs may acquire new cuts for the same text.
        let layout = &target.layout;
        let mut runs = vec![0u8; 8 * layout.run];
        for (index, run) in runs.chunks_exact_mut(layout.run).enumerate() {
            run[..WORD].copy_from_slice(&2usize.to_ne_bytes());
            run[layout.mention..layout.mention + 4].fill(u8::MAX);
            if let Some(&flag) = [
                layout.code,
                layout.link,
                layout.timestamp,
                layout.spoiler,
                layout.mention,
            ]
            .get(index)
            {
                run[flag] = 1;
            }
        }
        let mut actions = vec![0u8; layout.action];
        actions[..WORD].copy_from_slice(&10usize.to_ne_bytes());
        actions[WORD..2 * WORD].copy_from_slice(&12usize.to_ne_bytes());
        let mut text = *b"x x x x x x x x ";
        let inline = Inline {
            text: Vector {
                capacity: text.len(),
                data: text.as_mut_ptr(),
                len: text.len(),
            },
            runs: Vector {
                capacity: 8,
                data: runs.as_mut_ptr(),
                len: 8,
            },
            actions: Vector {
                capacity: 1,
                data: actions.as_mut_ptr(),
                len: 1,
            },
        };
        let mut storage = [0usize, 2, 4, 6, 8, 10, 12, 14, 16, 0, 0];
        let mut cuts = Vector {
            capacity: 9,
            data: storage.as_mut_ptr(),
            len: 9,
        };
        extern "C-unwind" fn grow(cuts: *mut Vector<usize>) {
            // SAFETY: the fixture reserves two extra words above.
            unsafe { (*cuts).capacity = 11 };
        }
        target.grow = grow as *const () as usize;
        let mut row = Row {
            rules: vec![rule("x", 0.5)],
            ..Row::default()
        };
        unsafe { row.split(&inline, &mut cuts, &target) }.expect("split two plain literals");
        assert_eq!(cuts.len, storage.len());
        assert_eq!(&storage[9..], &[13, 15]);
        assert_eq!(row.hits.len(), 2);
    }

    #[test]
    fn inline_text_repeated_and_overlapping_literals_respect_native_boundaries() {
        let rules = [rule("ab", 0.), rule("abc", 0.5), rule("bc", 1.)];
        let text = "ababc abc ab";
        let mut marks = vec![0; text.len() + 1];
        marks[7] = CUT;
        marks[8] = PROTECTED;
        assert_eq!(
            matches(text, &mut marks, &rules),
            vec![(0..2, rules[0].paint), (2..4, rules[0].paint), (10..12, rules[0].paint)]
        );
    }

    #[test]
    fn inline_text_retries_overlaps_after_an_earlier_owner_or_native_boundary() {
        let text = "xééé";
        let rules = [rule("xé", 0.), rule("éé", 0.5)];
        let mut marks = vec![0; text.len() + 1];
        assert_eq!(
            matches(text, &mut marks, &rules),
            vec![(0..3, rules[0].paint), (3..7, rules[1].paint)]
        );
        marks.fill(0);
        assert_eq!(matches(text, &mut marks, &rules[1..]), vec![(1..5, rules[1].paint)]);
        for barrier in [CUT, PROTECTED] {
            marks.fill(0);
            marks[if barrier == CUT { 3 } else { 1 }] = barrier;
            assert_eq!(matches(text, &mut marks, &rules[1..]), vec![(3..7, rules[1].paint)]);
        }
    }

    #[test]
    fn inline_text_preserves_combining_marks_emoji_and_logical_bidi_order() {
        let text = "אב e\u{301} 👨‍👩‍👧‍👦 #fff אב";
        let rules = [rule("e", 0.), rule("👨", 0.), rule("#fff", 0.5), rule("אב", 1.)];
        let mut marks = vec![0; text.len() + 1];
        let mut hits: Vec<_> = matches(text, &mut marks, &rules).into_iter().map(|(r, _)| r).collect();
        hits.sort_unstable_by_key(|r| r.start);
        assert_eq!(
            hits.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["אב", "#fff", "אב"]
        );
    }

    #[test]
    fn inline_text_requires_the_same_source_and_consumes_a_copy_once() {
        let paint = rule("abc", 0.3).paint;
        let mut row = Row {
            hits: vec![(100..103, paint)],
            ..Row::default()
        };
        row.copy(50, 99, 3);
        assert_eq!(row.take(50, 3), None);
        row.copy(50, 100, 3);
        assert_eq!(row.take(51, 3), None);
        assert_eq!(row.take(50, 3), None);
        row.copy(50, 100, 3);
        assert_eq!(row.take(50, 3), Some(paint));
        assert_eq!(row.take(50, 3), None);
    }
}
