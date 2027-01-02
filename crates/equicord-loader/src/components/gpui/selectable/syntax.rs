//! Phoenix's synchronous text preview highlighter and syntax class resolver.

use std::collections::{BTreeSet, HashMap};
use std::mem::{MaybeUninit, transmute};
use std::ops::{ControlFlow, Range};
use std::sync::{Arc, Mutex, OnceLock};

use crate::components::theme_engine;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

const WORD: usize = size_of::<usize>();

#[repr(C)]
struct Token {
    start: usize,
    end: usize,
    kind: u8,
    // The payload after kind differs between a syntax class and ANSI.
    class: [MaybeUninit<usize>; 2],
}

#[repr(C)]
struct Highlighted {
    text: [usize; 3],
    tokens: [usize; 3],
}

#[repr(C)]
struct Style {
    tag: u32,
    background: MaybeUninit<[f32; 4]>,
    foreground: MaybeUninit<[f32; 4]>,
    flags: MaybeUninit<[u8; 4]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Syntax {
    highlight: usize,
    resolve: usize,
    release: usize,
}

static SYNTAX: OnceLock<Syntax> = OnceLock::new();

pub(super) fn prepare(image: &Image) {
    match locate(image) {
        Ok(syntax) => {
            let _ = SYNTAX.set(syntax);
        }
        Err(reason) => crate::log(&format!("modals: native syntax unavailable: {reason}")),
    }
}

type Span = (Range<usize>, [f32; 4]);
type Release = unsafe extern "C-unwind" fn(*mut Highlighted);
type Highlight =
    unsafe extern "C-unwind" fn(*mut Highlighted, *const u8, usize, *const u8, usize, u8) -> *mut Highlighted;
type Resolve = unsafe extern "C-unwind" fn(*mut Style, *const u8, *const u32) -> *mut Style;

struct Owned {
    data: MaybeUninit<Highlighted>,
    release: Release,
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the verified Option drop handles the empty sentinel and
        // releases both Phoenix allocations for a successful result.
        unsafe { (self.release)(self.data.as_mut_ptr()) }
    }
}

// SAFETY: the caller must own the native vector and know its element type.
unsafe fn elements<T>(parts: &[usize; 3]) -> Option<&[T]> {
    let &[capacity, data, len] = parts;
    let bytes = capacity.checked_mul(size_of::<T>())?;
    if len > capacity || bytes > isize::MAX as usize || data == 0 || !data.is_multiple_of(align_of::<T>()) {
        return None;
    }
    data.checked_add(bytes)?;
    // SAFETY: the vector remains owned throughout the borrow.
    Some(unsafe { std::slice::from_raw_parts(data as *const T, len) })
}

impl Owned {
    fn colors(&self, text: &str, limit: usize, mut resolve: impl FnMut(&Token) -> Style) -> Option<Vec<Span>> {
        // SAFETY: on a miss only the first word of the Option is initialized.
        let data = unsafe {
            if self.data.as_ptr().cast::<usize>().read() == usize::MAX {
                return None;
            }
            self.data.assume_init_ref()
        };
        // SAFETY: the native text and tokens live until Owned is dropped.
        let source = unsafe { elements::<u8>(&data.text) }?;
        if source != text.as_bytes() || data.tokens[2] > limit {
            return None;
        }
        let tokens = unsafe { elements::<Token>(&data.tokens) }?;
        let mut out = Vec::new();
        let mut end = 0;
        for token in tokens {
            let range = token.start..token.end;
            if token.kind != 0 || range.start < end || range.is_empty() || text.get(range.clone()).is_none() {
                return None;
            }
            end = range.end;
            let style = resolve(token);
            if style.tag == 2 {
                continue;
            }
            if style.tag > 1 {
                return None;
            }
            // SAFETY: both present styles write the full foreground.
            let color = unsafe { style.foreground.assume_init() };
            if !color.into_iter().all(f32::is_finite) {
                return None;
            }
            out.push((range, color));
        }
        Some(out)
    }
}

impl Syntax {
    // SAFETY: the palette must be the complete active native color table.
    unsafe fn colors(&self, language: &str, text: &str, palette: &[u32], limit: usize) -> Option<Vec<Span>> {
        // SAFETY: locate checks the preview's synchronous model, resolver
        // and destructor together. Mode zero uses the native size limits.
        unsafe {
            let highlight: Highlight = transmute(self.highlight);
            let resolve: Resolve = transmute(self.resolve);
            let mut data = MaybeUninit::uninit();
            highlight(
                data.as_mut_ptr(),
                language.as_ptr(),
                language.len(),
                text.as_ptr(),
                text.len(),
                0,
            );
            let value = Owned {
                data,
                release: transmute::<usize, Release>(self.release),
            };
            value.colors(text, limit, |token| {
                let mut style = MaybeUninit::uninit();
                let variant = std::ptr::from_ref(token)
                    .cast::<u8>()
                    .add(std::mem::offset_of!(Token, kind));
                resolve(style.as_mut_ptr(), variant, palette.as_ptr());
                style.assume_init()
            })
        }
    }
}

#[derive(Default)]
struct Cached {
    palette: Box<[u32]>,
    blocks: HashMap<usize, Arc<[Span]>>,
    used: usize,
}

/// Owned by an immutable modal body. Drawing a snapshot of that body keeps
/// the same string allocations alive even when the active modal changes.
#[derive(Default)]
pub(in crate::components) struct CodeColors(Mutex<Cached>);

impl CodeColors {
    pub(in crate::components) fn colors(&self, language: &str, text: &str, limit: usize) -> Option<Arc<[Span]>> {
        if language.is_empty() || language.eq_ignore_ascii_case("ansi") || text.is_empty() {
            return None;
        }
        let syntax = SYNTAX.get()?;
        let app = super::super::IMAGE_APP.get() as *const _;
        // SAFETY: IMAGE_APP is scoped to the native render. The cache
        // retains only owned colors. No Phoenix pointers survive the call.
        unsafe {
            theme_engine::with_active_colors(app, |palette| {
                self.cached(text.as_ptr() as usize, palette, limit, |left| {
                    syntax.colors(language, text, palette, left)
                })
            })
        }?
    }

    fn cached(
        &self,
        key: usize,
        palette: &[u32],
        limit: usize,
        build: impl FnOnce(usize) -> Option<Vec<Span>>,
    ) -> Option<Arc<[Span]>> {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if cache.palette.as_ref() != palette {
            *cache = Cached {
                palette: palette.into(),
                ..Cached::default()
            };
        }
        if let Some(hit) = cache.blocks.get(&key) {
            return Some(hit.clone());
        }
        let left = limit.checked_sub(cache.used).filter(|n| *n != 0)?;
        drop(cache);
        let colors: Arc<[Span]> = build(left).unwrap_or_default().into();
        // Empty results are cached too, and consume one slot in the same
        // budget so a large collection of unknown languages stays bounded.
        let cost = colors.len().max(1);
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if cache.palette.as_ref() != palette || cache.used.checked_add(cost)? > limit {
            return None;
        }
        if let Some(hit) = cache.blocks.get(&key) {
            return Some(hit.clone());
        }
        cache.used += cost;
        cache.blocks.insert(key, colors.clone());
        Some(colors)
    }
}

fn sites(image: &Image, file: &[u8]) -> BTreeSet<(usize, usize)> {
    image
        .functions_in_file(file)
        .into_iter()
        .flat_map(|(entry, _)| {
            let calls = image.callees(entry, Callees::CODE_CALLS);
            calls.windows(2).map(|p| (p[0], p[1])).collect::<Vec<_>>()
        })
        .collect()
}

// Both the full text viewer and the preview card call the cache and then
// request styled ranges. The editor's Markdown path bypasses that cache.
fn model(image: &Image, entry: usize, ansi: &BTreeSet<usize>) -> bool {
    let Some((start, end)) = image.function_bounds(entry) else {
        return false;
    };
    let mut language = None;
    let mut mode = false;
    let mut source = false;
    let mut tokenized = false;
    let mut none = false;
    let mut written = BTreeSet::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(target)) = insn.op {
            if state.argument(0) == Value::Argument(1) && state.argument(1) == Value::Argument(2) {
                language = Some(target);
            }
            source |= ansi.contains(&target)
                && state.argument(0) == Value::Argument(0)
                && state.argument(1) == Value::Argument(3)
                && state.argument(2) == Value::Argument(4);
            tokenized |= language.is_some()
                && state.argument(1) == Value::Returned(language)
                && state.argument(2) == Value::SecondReturned(language)
                && state.argument(3) == Value::Argument(3)
                && state.argument(4) == Value::Argument(4);
        }
        if let Some(test) = state.test(insn) {
            mode |= test.lhs == Value::Argument(5) && test.size == 1 && test.rhs == Value::Constant(0);
        }
        if let Op::Store { src, mem, size, .. } = insn.op {
            match state.address(mem, 0) {
                Value::Argument(0) => none |= size == 8 && state.operand(src) == Value::Constant(u64::MAX),
                Value::Offset {
                    from: Holder::Argument(0),
                    offset,
                } => {
                    written.insert((offset as usize, size));
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    let at = std::mem::offset_of!(Highlighted, tokens);
    mode && source
        && tokenized
        && none
        && written.contains(&(at, 16))
        && written.contains(&(at + 2 * WORD, 8))
        && arguments::forwards(image, entry, 6).is_ok()
}

// The cached value first releases its two source keys, then tail-calls
// Option<HighlightedCode>::drop. Its token drop must match the independent
// drop in the styled-range collector and use the checked token stride.
fn destructor(image: &Image, cache_drop: usize, tokens: usize) -> Option<usize> {
    let calls = image.callees(cache_drop, Callees::OUTSIDE_DIRECT);
    let [string, other, release] = calls.as_slice() else {
        return None;
    };
    if string != other || image.callees(*release, Callees::OUTSIDE_DIRECT) != [*string, tokens] {
        return None;
    }
    let (start, end) = image.function_bounds(*release)?;
    let mut optional = false;
    flow::walk(image, start, end, |insn, state| {
        if let Some(test) = state.test(insn) {
            optional |= test.lhs
                == Value::Loaded {
                    from: Holder::Argument(0),
                    offset: 0,
                    size: 8,
                }
                && test.rhs == Value::Constant(u64::MAX);
        }
        if optional
            && insn.op == Op::Jump(Target::Direct(tokens))
            && state.argument(0)
                == (Value::Offset {
                    from: Holder::Argument(0),
                    offset: std::mem::offset_of!(Highlighted, tokens) as i64,
                })
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    let tail = *image.callees(tokens, Callees::OUTSIDE_DIRECT).last()?;
    flow::walk(image, tail, tail + 32, |insn, state| {
        if let Op::Jump(Target::Direct(_)) = insn.op
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Constant(align_of::<Token>() as u64)
            && state.argument(2) == Value::Constant(size_of::<Token>() as u64)
        {
            return ControlFlow::Break(*release);
        }
        ControlFlow::Continue(())
    })
}

// Check the class branch independently. Unknown classes set only the
// absent tag. A resolved class writes through the final font flag.
fn class_style(image: &Image, entry: usize) -> bool {
    let Some((start, end)) = image.function_bounds(entry) else {
        return false;
    };
    let mut absent = false;
    let mut foreground = false;
    let mut last = false;
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Store { mem, src, size, .. } = insn.op {
            match state.address(mem, 0) {
                Value::Argument(0) => absent |= size == 4 && state.operand(src) == Value::Constant(2),
                Value::Offset {
                    from: Holder::Argument(0),
                    offset,
                } => {
                    foreground |= size == 16 && offset as usize == std::mem::offset_of!(Style, foreground);
                    last |= size == 1 && offset as usize == size_of::<Style>() - 1;
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    absent && foreground && last
}

// The preview maps each token by passing its variant after the two byte
// offsets to the same resolver used by editor Markdown. The resolver writes
// an optional background followed by a foreground and four font flags.
fn resolver(image: &Image, convert: usize, editor: &BTreeSet<usize>) -> Option<usize> {
    for mapper in image.callees(convert, Callees::CODE_CALLS) {
        let calls = image.callees(mapper, Callees::CODE_CALLS);
        let [resolve] = calls.as_slice() else { continue };
        if !editor.contains(resolve) {
            continue;
        }
        let (start, end) = image.function_bounds(mapper)?;
        flow::walk(image, start, end, |insn, state| {
            if insn.op == Op::Call(Target::Direct(*resolve))
                && matches!(state.argument(0), Value::Stack(_))
                && state.argument(1)
                    == (Value::Offset {
                        from: Holder::Argument(2),
                        offset: std::mem::offset_of!(Token, kind) as i64,
                    })
                && matches!(state.argument(2), Value::Loaded { offset: 0, size: 8, .. })
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })?;
        let (start, end) = image.function_bounds(*resolve)?;
        let mut foreground = false;
        let mut class = None;
        flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Call(Target::Direct(target)) = insn.op {
                let field = |offset| Value::Loaded {
                    from: Holder::Argument(1),
                    offset,
                    size: WORD as u8,
                };
                if state.argument(0) == Value::Argument(0)
                    && state.argument(1) == field(WORD as i64)
                    && state.argument(2) == field((2 * WORD) as i64)
                    && state.argument(3) == Value::Argument(2)
                {
                    class = Some(target);
                }
            }
            if let Op::Store { mem, size: 16, .. } = insn.op {
                foreground |= state.address(mem, 0)
                    == (Value::Offset {
                        from: Holder::Argument(0),
                        offset: std::mem::offset_of!(Style, foreground) as i64,
                    });
            }
            ControlFlow::Continue(())
        });
        return (foreground && class_style(image, class?) && arguments::forwards(image, *resolve, 3).is_ok())
            .then_some(*resolve);
    }
    None
}

fn locate(image: &Image) -> Result<Syntax, &'static str> {
    let cards = sites(image, b"discord-desktop-chat-timeline-view/src/text_preview_card.rs");
    let viewers = sites(image, b"discord-desktop-chat-timeline-view/src/text_whole.rs");
    let editor: BTreeSet<_> = image
        .functions_in_file(b"discord-desktop-chat-editor-view/src/markdown.rs")
        .into_iter()
        .flat_map(|(start, _)| image.callees(start, Callees::CODE_CALLS))
        .collect();
    let ansi = image
        .functions_in_file(b"discord-desktop-chat-model/src/highlight.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let mut candidates = BTreeSet::new();
    for &(cache, render) in cards.intersection(&viewers) {
        let render_calls = image.callees(render, Callees::CODE_CALLS);
        let [_, convert, tokens] = render_calls.as_slice() else {
            continue;
        };
        let calls = image.callees(cache, Callees::CODE_CALLS);
        let Some(highlight) = calls
            .iter()
            .copied()
            .find(|at| editor.contains(at) && model(image, *at, &ansi))
        else {
            continue;
        };
        let resolve = resolver(image, *convert, &editor).ok_or("unverified syntax class resolver")?;
        let release = calls
            .iter()
            .find_map(|&at| destructor(image, at, *tokens))
            .ok_or("unverified highlighted text destructor")?;
        candidates.insert(Syntax {
            highlight,
            resolve,
            release,
        });
    }
    let mut candidates = candidates.into_iter();
    match (candidates.next(), candidates.next()) {
        (Some(target), None) => Ok(target),
        _ => Err("missing or ambiguous preview highlighter"),
    }
}

#[test]
fn modal_code_syntax_links_preview_editor_and_token_ownership() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let target = locate(&image).expect("native attachment syntax and theme");
    assert!(!class_style(&image, target.resolve));
    assert!(destructor(&image, target.release, target.resolve).is_none());
    assert!(!model(&image, target.highlight, &BTreeSet::new()));
    let mut pins = crate::utils::pins::Pins::open(&image, "modal_syntax");
    pins.address("highlight", target.highlight);
    pins.address("resolve", target.resolve);
    pins.address("release", target.release);
}

#[test]
fn modal_code_syntax_releases_empty_rejected_and_valid_native_results_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    static TOKENS: [Token; 2] = [
        Token {
            start: 0,
            end: 3,
            kind: 0,
            class: [MaybeUninit::uninit(); 2],
        },
        Token {
            start: 4,
            end: 5,
            kind: 0,
            class: [MaybeUninit::uninit(); 2],
        },
    ];
    unsafe extern "C-unwind" fn highlight(
        result: *mut Highlighted,
        language: *const u8,
        size: usize,
        text: *const u8,
        len: usize,
        mode: u8,
    ) -> *mut Highlighted {
        assert_eq!(mode, 0);
        let language = unsafe { std::slice::from_raw_parts(language, size) };
        if language == b"none" {
            unsafe { result.cast::<usize>().write(usize::MAX) };
            return result;
        }
        let data = Highlighted {
            text: [len, text as usize, len - usize::from(language == b"trim")],
            tokens: [TOKENS.len(), TOKENS.as_ptr() as usize, TOKENS.len()],
        };
        unsafe { result.write(data) };
        result
    }
    unsafe extern "C-unwind" fn resolve(output: *mut Style, variant: *const u8, palette: *const u32) -> *mut Style {
        assert_eq!(unsafe { *palette }, 77);
        assert_eq!(unsafe { *variant }, 0);
        let first = std::ptr::eq(variant, &TOKENS[0].kind);
        unsafe {
            output.write(Style {
                tag: if first { 0 } else { 2 },
                foreground: if first {
                    MaybeUninit::new([0.25; 4])
                } else {
                    MaybeUninit::uninit()
                },
                background: MaybeUninit::uninit(),
                flags: MaybeUninit::uninit(),
            });
        }
        output
    }
    unsafe extern "C-unwind" fn release(_: *mut Highlighted) {
        RELEASED.fetch_add(1, Ordering::Relaxed);
    }
    let syntax = Syntax {
        highlight: highlight as Highlight as usize,
        resolve: resolve as Resolve as usize,
        release: release as Release as usize,
    };
    // SAFETY: the test resolver reads exactly one color. All returned
    // storage is borrowed from the test and release counts drops only.
    let colors = |language, text, limit| unsafe { syntax.colors(language, text, &[77], limit) };
    let text = "雪 x\n";
    assert_eq!(colors("rust", text, 2), Some(vec![(0..3, [0.25; 4])]));
    assert!(colors("none", text, 2).is_none());
    assert!(colors("trim", text, 2).is_none());
    assert!(colors("rust", text, 1).is_none());
    assert!(colors("rust", "a雪 x", 2).is_none());
    assert_eq!(RELEASED.load(Ordering::Relaxed), 5);
}

#[test]
fn modal_code_syntax_rejects_invalid_native_capacities_and_variants() {
    assert_eq!((size_of::<Token>(), align_of::<Token>()), (40, 8));
    assert_eq!((size_of::<Style>(), align_of::<Style>()), (40, 4));
    assert!(unsafe { elements::<Token>(&[1, 0, 1]) }.is_none());
    assert!(unsafe { elements::<Token>(&[0, 8, 1]) }.is_none());
    assert!(unsafe { elements::<Token>(&[1, 1, 1]) }.is_none());
    assert!(unsafe { elements::<Token>(&[usize::MAX, 8, 1]) }.is_none());
    assert!(unsafe { elements::<Token>(&[1, usize::MAX - 7, 1]) }.is_none());
    unsafe extern "C-unwind" fn borrowed(_: *mut Highlighted) {}
    let text = "example";
    let tokens = [Token {
        start: 1,
        end: 4,
        kind: 1,
        class: [MaybeUninit::uninit(); 2],
    }];
    let native = Owned {
        data: MaybeUninit::new(Highlighted {
            text: [text.len(), text.as_ptr() as usize, text.len()],
            tokens: [1, tokens.as_ptr() as usize, 1],
        }),
        release: borrowed,
    };
    assert!(
        native
            .colors(text, 1, |_| panic!("ANSI reached the class resolver"))
            .is_none()
    );
}

#[test]
fn modal_code_syntax_cache_is_bounded_across_blocks_and_expires_with_theme_and_owner() {
    let cache = CodeColors::default();
    let build = |left| {
        assert_eq!(left, 3);
        Some(vec![(0..1, [0.2; 4]), (1..4, [0.5; 4])])
    };
    let first = cache.cached(1, &[1, 2], 3, build).unwrap();
    let hit = cache.cached(1, &[1, 2], 3, |_| panic!("duplicate lex")).unwrap();
    assert!(Arc::ptr_eq(&first, &hit));
    let missing = cache.cached(2, &[1, 2], 3, |left| {
        assert_eq!(left, 1);
        None
    });
    assert!(missing.unwrap().is_empty());
    assert!(
        cache
            .cached(2, &[1, 2], 3, |_| panic!("duplicate miss"))
            .unwrap()
            .is_empty()
    );
    assert!(cache.cached(3, &[1, 2], 3, |_| panic!("over budget")).is_none());
    let changed = cache.cached(1, &[1, 3], 3, build).unwrap();
    assert!(!Arc::ptr_eq(&first, &changed));
    let retained = Arc::downgrade(&changed);
    drop(changed);
    drop(cache);
    assert!(retained.upgrade().is_none());
}
