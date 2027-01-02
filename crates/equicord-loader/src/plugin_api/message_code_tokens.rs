//! Highlight one exact fenced source in Phoenix's own markdown tree. The
//! block keeps its original text, copy action, language and spoiler handling.

use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

const MAX_SOURCE: usize = 16 * 1024;
const MAX_TOKENS: usize = 1024;

// Phoenix distinguishes an ANSI palette entry, RGB and an absent color.
// The block locator checks the RGB and absent tags against its resolver.
const RGB: u8 = 1;
const ABSENT: u8 = 2;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
const ANSI: u8 = 1;

fn rgb(value: &Value) -> Option<u32> {
    let hex = value.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some(u32::from_le_bytes([RGB, r, g, b]))
}

// Resolve UTF-16 offsets once on registration. Store only the five numbers
// used by layout, with no plugin-owned objects or callbacks in the renderer.
pub(crate) fn prepare(meta: &Value) -> Option<Value> {
    let code = meta["code"].as_str()?;
    let tokens = meta["tokens"].as_array()?;
    if code.is_empty()
        || code.len() > MAX_SOURCE
        || code.contains('\0')
        || tokens.is_empty()
        || tokens.len() > MAX_TOKENS
    {
        return None;
    }
    let mut offsets = vec![None; code.len() + 1];
    let mut units = 0;
    for (byte, grapheme) in code.grapheme_indices(true) {
        offsets[units] = Some(byte);
        units += grapheme.encode_utf16().count();
    }
    offsets[units] = Some(code.len());
    let byte = |value: &Value| offsets.get(usize::try_from(value.as_u64()?).ok()?).copied().flatten();
    let mut last = 0;
    let mut compiled = Vec::with_capacity(tokens.len());
    for token in tokens {
        let start = byte(&token["start"])?;
        let end = byte(&token["end"])?;
        if start < last || start >= end {
            return None;
        }
        last = end;
        let mut flags = [0u8; 4];
        for (flag, key) in flags.iter_mut().zip(["bold", "italic", "underline", "strikethrough"]) {
            if let Some(value) = token.get(key) {
                *flag = u8::from(value.as_bool()?);
            }
        }
        let foreground = rgb(&token["color"])?;
        let background = token.get("background").map_or(Some(u32::from(ABSENT)), rgb)?;
        compiled.push(json!([start, end, u32::from_le_bytes(flags), foreground, background]));
    }
    let mut rule = json!({"channelId":meta["channelId"], "code":code});
    if let Some(language) = meta.get("language") {
        let language = language.as_str()?;
        if language.len() > MAX_SOURCE || language.contains(['\0', '\n', '\r']) {
            return None;
        }
        rule["language"] = Value::String(language.to_owned());
    }
    rule["tokens"] = Value::Array(compiled);
    Some(rule)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[repr(C)]
pub(crate) struct CodeToken {
    pub start: usize,
    pub end: usize,
    kind: u8,
    flags: [u8; 4],
    foreground: [u8; 4],
    background: [u8; 4],
    // The other variant holds a native syntax class String.
    unused: [u8; size_of::<String>() - 13],
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
impl CodeToken {
    pub(crate) fn read(token: &Value) -> Option<Self> {
        let [start, end, flags, foreground, background] = token.as_array()?.as_slice() else {
            return None;
        };
        let bytes = |v: &Value| Some(u32::try_from(v.as_u64()?).ok()?.to_le_bytes());
        Some(Self {
            start: usize::try_from(start.as_u64()?).ok()?,
            end: usize::try_from(end.as_u64()?).ok()?,
            kind: ANSI,
            flags: bytes(flags)?,
            foreground: bytes(foreground)?,
            background: bytes(background)?,
            unused: [0; size_of::<String>() - 13],
        })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use super::super::{direct_call, markup_code, rendered_channel, shortcuts};
    use super::{ABSENT, ANSI, CodeToken, MAX_SOURCE, RGB};
    use crate::patches::locate::functions_referencing;
    use crate::plugin_api::extensions;
    use crate::utils::arguments;
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::{Image, Survivors, choose};
    use iced_x86::{Code, Instruction, Mnemonic, Register};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const WORD: usize = size_of::<usize>();

    #[repr(C)]
    struct Buffer<T> {
        capacity: usize,
        data: *const T,
        len: usize,
    }

    impl<T> Buffer<T> {
        fn borrowed(slice: &[T]) -> Self {
            Self {
                capacity: slice.len(),
                data: slice.as_ptr(),
                len: slice.len(),
            }
        }
    }

    #[repr(C)]
    struct Highlight {
        text: Buffer<u8>,
        tokens: Buffer<CodeToken>,
    }

    fn field(i: &Instruction, base: Register, offset: usize) -> bool {
        i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement64() as usize == offset
    }

    // The named ANSI style metadata establishes the field order independently
    // from the renderer. Validate it alongside the branch for RGB truecolor.
    fn ansi_style(image: &Image, resolver: usize) -> Option<()> {
        let debug = functions_referencing(
            image,
            b"AnsiStyle foreground background bold italic underline strikethrough",
        );
        let order = debug
            .into_iter()
            .filter_map(|entry| markup_code(image, entry))
            .any(|body| {
                let offsets = body
                    .iter()
                    .filter(|i| i.mnemonic() == Mnemonic::Lea && i.memory_base() == Register::RCX)
                    .map(Instruction::memory_displacement64);
                offsets.eq([4, 8, 1, 2, 3])
            });
        if !order {
            return None;
        }
        let body = markup_code(image, resolver)?;
        let loads = |code, offset| body.iter().any(|i| i.code() == code && field(i, Register::RDI, offset));
        let variant = body
            .iter()
            .any(|i| i.code() == Code::Cmp_rm8_imm8 && field(i, Register::RDX, 0) && i.immediate8() == ANSI);
        let absent = body
            .iter()
            .any(|i| i.code() == Code::Cmp_rm8_imm8 && i.immediate8() == ABSENT);
        if !variant
            || !absent
            || !loads(Code::Mov_r32_rm32, 1)
            || !loads(Code::Mov_r32_rm32, 5)
            || !loads(Code::Movzx_r32_rm8, 9)
            || !loads(Code::Movzx_r32_rm16, 10)
            || !loads(Code::Movzx_r32_rm8, 12)
        {
            return None;
        }
        let calls: Vec<_> = body.iter().filter_map(direct_call).collect();
        let [.., foreground, background] = calls.as_slice() else {
            return None;
        };
        if foreground != background {
            return None;
        }
        let convert = markup_code(image, *foreground)?;
        let rgb = convert
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Test && i.op0_register() == Register::DL && i.immediate8() == RGB);
        (rgb && [8, 16, 24].into_iter().all(|shift| {
            convert
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Shr && i.immediate8() == shift)
        }))
        .then_some(())
    }

    fn block_layout(image: &Image, entry: usize) -> Option<()> {
        let body = markup_code(image, entry)?;
        // The third argument borrows a String followed by the token Vec.
        let reads = body.windows(4).find(|p| {
            [WORD, 2 * WORD, 4 * WORD, 5 * WORD]
                .iter()
                .enumerate()
                .all(|(n, &offset)| p[n].code() == Code::Mov_r64_rm64 && field(&p[n], Register::R8, offset))
        })?;
        let tokens = reads[2].op0_register();
        let [next, ..] = body.windows(3).find(|p| {
            p[0].mnemonic() == Mnemonic::Lea
                && field(&p[0], tokens, size_of::<CodeToken>())
                && field(&p[1], tokens, 0)
                && field(&p[2], tokens, WORD)
        })?
        else {
            return None;
        };
        let (append, resolver) = body.windows(6).find_map(|p| {
            let [append, _, payload, _, _, resolver] = p else {
                return None;
            };
            // The payload starts after the two offsets, addressed from the next token.
            if payload.mnemonic() != Mnemonic::Lea
                || payload.op0_register() != Register::RDX
                || payload.memory_base() != next.op0_register()
                || payload
                    .memory_displacement64()
                    .wrapping_add(size_of::<CodeToken>() as u64)
                    != (2 * WORD) as u64
            {
                return None;
            }
            Some((direct_call(append)?, direct_call(resolver)?))
        })?;
        // Before each token, the token itself, and the trailing plain range
        // are appended by the same function. It copies each slice to owned text.
        if body.iter().filter(|i| direct_call(i) == Some(append)).count() != 3 {
            return None;
        }
        let copy = markup_code(image, append)?;
        if !copy.windows(3).any(|p| {
            p[0].op0_register() == Register::RDX && p[1].op0_register() == Register::R8 && direct_call(&p[2]).is_some()
        }) || !copy
            .iter()
            .any(|i| i.code() == Code::Cmp_rm8_imm8 && i.immediate8() == 0xbf)
        {
            return None;
        }
        ansi_style(image, resolver)
    }

    // The second call from the same match is a plain preformatted block.
    // Only the fenced arm passes an Option<&HighlightedCode> and a spoiler.
    // The same node supplies the spoiler key before the builder and the
    // optional language for the fenced Markdown copy action immediately after.
    #[repr(C)]
    struct Fence {
        tag: u16,
        spoiler: u16,
        ordinal: u16,
        language: Buffer<u8>,
    }

    fn language_path(body: &[Instruction], call: usize, base: Register) -> bool {
        let Some([nop, len, test, absent, data, join]) = body.get(call + 1..call + 7) else {
            return false;
        };
        let Some(i) = body.iter().position(|i| i.ip() == absent.near_branch_target()) else {
            return false;
        };
        let Some([zero, target, ptr, size, kind]) = body.get(i..i + 5) else {
            return false;
        };
        let language = std::mem::offset_of!(Fence, language);
        nop.mnemonic() == Mnemonic::Nop
            && len.code() == Code::Mov_r64_rm64
            && len.op0_register() == Register::RCX
            && field(len, base, language + 2 * WORD)
            && test.code() == Code::Cmp_rm64_imm8
            && test.immediate8() == u8::MAX
            && field(test, base, language)
            && absent.mnemonic() == Mnemonic::Je
            && data.code() == Code::Mov_r64_rm64
            && data.op0_register() == Register::RDX
            && field(data, base, language + WORD)
            && join.mnemonic() == Mnemonic::Jmp
            && join.near_branch_target() == target.ip()
            && zero.mnemonic() == Mnemonic::Xor
            && zero.op0_register() == Register::EDX
            && zero.op1_register() == Register::EDX
            && target.mnemonic() == Mnemonic::Lea
            && target.op0_register() == Register::R8
            && ptr.code() == Code::Mov_rm64_r64
            && ptr.op1_register() == Register::RDX
            && field(ptr, Register::R8, WORD)
            && size.code() == Code::Mov_rm64_r64
            && size.op1_register() == Register::RCX
            && field(size, Register::R8, 2 * WORD)
            && kind.code() == Code::Mov_rm8_imm8
            && field(kind, Register::R8, 0)
            && kind.immediate8() == 3
    }

    fn fenced(p: &[Instruction]) -> bool {
        let [
            source,
            highlight,
            zero,
            test,
            select,
            len,
            tag,
            ordinal,
            _,
            _,
            compact,
            _,
            theme,
            message,
            index,
        ] = p
        else {
            return false;
        };
        let base = source.memory_base();
        let addr = highlight.memory_displacement64() as usize;
        source.code() == Code::Mov_r64_rm64
            && source.op0_register() == Register::RCX
            && highlight.mnemonic() == Mnemonic::Lea
            && field(highlight, base, addr)
            && zero.mnemonic() == Mnemonic::Xor
            && zero.op0_register() == Register::R8D
            && zero.op1_register() == Register::R8D
            && test.code() == Code::Cmp_rm64_imm8
            && test.immediate8() == u8::MAX
            && field(test, base, addr)
            && select.mnemonic() == Mnemonic::Cmovne
            && select.op0_register() == Register::R8
            && select.op1_register() == highlight.op0_register()
            && len.code() == Code::Mov_r64_rm64
            && len.op0_register() == Register::RDX
            && field(source, base, addr + size_of::<Highlight>() + WORD)
            && field(len, base, addr + size_of::<Highlight>() + 2 * WORD)
            && tag.code() == Code::Movzx_r32_rm16
            && tag.op0_register() == Register::R9D
            && field(tag, base, std::mem::offset_of!(Fence, spoiler))
            && ordinal.code() == Code::Movzx_r32_rm16
            && field(ordinal, base, std::mem::offset_of!(Fence, ordinal))
            && addr == size_of::<Fence>()
            && index.op1_register().full_register() == ordinal.op0_register().full_register()
            && [index, message, theme, compact]
                .iter()
                .enumerate()
                .all(|(i, ins)| field(ins, Register::RSP, (4 + i) * WORD))
            && message.code() == Code::Mov_rm64_r64
            && theme.code() == Code::Mov_rm64_r64
            && compact.code() == Code::Mov_rm8_r8
            && index.code() == Code::Mov_rm16_r16
    }

    fn locate(image: &Image, block: usize) -> Result<(usize, usize), String> {
        block_layout(image, block).ok_or("native code block token layout")?;
        arguments::forwards(image, block, 8).map_err(|err| err.describe("fenced code block"))?;
        choose(
            image.callers(block).into_iter().filter_map(|site| {
                let (entry, _) = image.function_bounds(site)?;
                let body = markup_code(image, entry)?;
                let index = body
                    .iter()
                    .position(|i| i.ip() as usize == site && direct_call(i) == Some(block))?;
                let args = body.get(index.checked_sub(15)?..index)?;
                let base = args.first()?.memory_base();
                if !fenced(args) || !language_path(&body, index, base) {
                    return None;
                }
                Some((site, shim(base)?))
            }),
            Survivors::One,
            Ok,
        )
        .named("fenced code block arm")
    }

    type Block = extern "C-unwind" fn(*const u8, usize, *const Highlight, u32, u16, u64, *const u8, u8) -> usize;
    static BLOCK: AtomicUsize = AtomicUsize::new(0);

    // Preserve the eight-argument ABI. Pass the node in place of the
    // spoiler word, which render reads from the validated field itself.
    fn shim(base: Register) -> Option<usize> {
        macro_rules! forward {
            ($($reg:ident),+) => {
                match base {
                    $(Register::$reg => {
                        #[unsafe(naked)]
                        unsafe extern "C-unwind" fn entry() {
                            core::arch::naked_asm!(concat!("mov r9, ", stringify!($reg)), "jmp {}", sym render);
                        }
                        Some(entry as *const () as usize)
                    },)+
                    _ => None,
                }
            };
        }
        forward!(RBX, RSI, RDI, RBP, R12, R13, R14, R15)
    }

    unsafe fn tokens(
        node: *const Fence,
        source: *const u8,
        len: usize,
        existing: *const Highlight,
        message: u64,
    ) -> Option<Vec<CodeToken>> {
        if len == 0 || len > MAX_SOURCE {
            return None;
        }
        let channel = rendered_channel(message)?;
        // SAFETY: these are the source slice and optional prepared text read
        // at the fenced call. Existing syntax can strip ANSI sequences. Never
        // replace it if the displayed string differs from the raw copy text.
        let bytes = unsafe { std::slice::from_raw_parts(source, len) };
        if let Some(existing) = unsafe { existing.as_ref() }
            && (existing.text.len != len || unsafe { std::slice::from_raw_parts(existing.text.data, len) } != bytes)
        {
            return None;
        }
        // SAFETY: language_path checks the optional string discriminator.
        // Its pointer and length can be uninitialized when absent.
        let language = unsafe {
            if (*node).language.capacity == usize::MAX {
                ""
            } else {
                let language = &(*node).language;
                if language.data.is_null() || language.len > MAX_SOURCE || language.len > language.capacity {
                    return None;
                }
                std::str::from_utf8(std::slice::from_raw_parts(language.data, language.len)).ok()?
            }
        };
        extensions::code_block_tokens(channel, message, std::str::from_utf8(bytes).ok()?, language)
    }

    fn visible(spoiler: u32, revealed: impl FnOnce() -> bool) -> bool {
        spoiler == 0 || (spoiler == 1 && revealed())
    }

    extern "C-unwind" fn render(
        source: *const u8,
        len: usize,
        existing: *const Highlight,
        node: *const Fence,
        ordinal: u16,
        message: u64,
        theme: *const u8,
        compact: u8,
    ) -> usize {
        // SAFETY: the validated fenced arm passes all eight arguments. Only
        // replace the borrowed syntax for the synchronous call. The original
        // source, spoiler key, theme and all native actions remain unchanged.
        let original: Block = unsafe { std::mem::transmute(BLOCK.load(Ordering::Acquire)) };
        let spoiler = u32::from(unsafe { (*node).spoiler });
        if extensions::has_visible_slot(extensions::CODE_BLOCK_TOKENS)
            && visible(spoiler, || unsafe {
                shortcuts::fence_revealed(theme, message, ordinal)
            })
            && let Some(tokens) = unsafe { tokens(node, source, len, existing, message) }
        {
            let highlight = Highlight {
                text: Buffer::borrowed(unsafe { std::slice::from_raw_parts(source, len) }),
                tokens: Buffer::borrowed(&tokens),
            };
            return original(source, len, &highlight, spoiler, ordinal, message, theme, compact);
        }
        original(source, len, existing, spoiler, ordinal, message, theme, compact)
    }

    pub(crate) fn install(image: &Image, block: usize) -> Result<(), String> {
        let (site, entry) = locate(image, block)?;
        replace_direct_call(image, site, block, entry, || {
            BLOCK.store(block, Ordering::Release);
            Ok(())
        })?;
        super::INSTALLED.store(true, Ordering::Release);
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn code_block_tokens_require_a_visible_fence_in_the_current_pane() {
        assert!(visible(0, || unreachable!()));
        assert!(visible(1, || true));
        assert!(!visible(1, || false));
        for unknown in [2, 3, u16::MAX.into()] {
            assert!(!visible(unknown, || unreachable!()));
        }
        // No native query was installed for this test process.
        assert!(!visible(1, || unsafe {
            shortcuts::fence_revealed(std::ptr::null(), 123, 4)
        }));
    }

    #[cfg(test)]
    #[test]
    fn code_block_tokens_target_only_the_fenced_borrowed_syntax_branch() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let actions = super::super::spoilers::locate(&image).expect("code block builder");
        let entry = actions.builders[1];
        let (site, _) = locate(&image, entry).expect("fenced code block");
        let (caller, _) = image.function_bounds(site).unwrap();
        let body = markup_code(&image, caller).unwrap();
        assert_eq!(body.iter().filter(|i| direct_call(i) == Some(entry)).count(), 2);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use native::install;

static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn available() -> bool {
    INSTALLED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(start: usize, end: usize) -> Value {
        json!({"start":start,"end":end,"color":"#aBcD01"})
    }

    #[test]
    fn code_block_tokens_keep_native_rgb_flags_and_utf16_grapheme_boundaries() {
        assert!(!available());
        let code = "😀e\u{301}\r\nz";
        let mut first = token(0, 2);
        first["bold"] = json!(true);
        first["underline"] = json!(true);
        first["background"] = json!("#00eeff");
        let prepared = prepare(&json!({"code":code,"tokens":[first,token(2,4),token(6,7)]})).unwrap();
        let emoji = CodeToken::read(&prepared["tokens"][0]).unwrap();
        assert_eq!((emoji.start, emoji.end), (0, 4));
        assert_eq!(emoji.flags, [1, 0, 1, 0]);
        assert_eq!(emoji.foreground, [RGB, 0xab, 0xcd, 1]);
        assert_eq!(emoji.background, [RGB, 0, 0xee, 0xff]);
        let accent = CodeToken::read(&prepared["tokens"][1]).unwrap();
        assert_eq!((accent.start, accent.end), (4, 7));
        assert_eq!(accent.background, [ABSENT, 0, 0, 0]);
        for bad in [token(0, 1), token(2, 3), token(4, 5), token(6, 8), token(7, 7)] {
            assert!(prepare(&json!({"code":code,"tokens":[bad]})).is_none());
        }
    }

    #[test]
    fn code_block_tokens_distinguish_bare_fences_from_unrestricted_rules() {
        let mut rule = json!({"code":"x","tokens":[token(0,1)]});
        assert!(prepare(&rule).unwrap().get("language").is_none());
        for name in ["", "c++", "Rust"] {
            rule["language"] = json!(name);
            assert_eq!(prepare(&rule).unwrap()["language"], name);
        }
        for invalid in [Value::Null, json!(1), json!("a\nb"), json!("a\rb"), json!("a\0b")] {
            rule["language"] = invalid;
            assert!(prepare(&rule).is_none());
        }
    }

    #[test]
    fn code_block_tokens_reject_overlap_invalid_styles_and_oversized_input() {
        let input = |code: &str, tokens: Vec<Value>| prepare(&json!({"code":code,"tokens":tokens}));
        assert!(input("abc", vec![token(1, 3), token(2, 3)]).is_none());
        assert!(input("abc", vec![token(2, 3), token(0, 1)]).is_none());
        assert!(input("abc", vec![]).is_none());
        for (field, value) in [
            ("start", json!(-1)),
            ("color", json!("#123")),
            ("background", json!("#00ff00ff")),
            ("bold", json!(1)),
        ] {
            let mut bad = token(0, 1);
            bad[field] = value;
            assert!(input("abc", vec![bad]).is_none());
        }
        let code = "x".repeat(MAX_SOURCE);
        let many = |count| (0..count).map(|i| token(i, i + 1)).collect();
        assert!(input(&code, many(MAX_TOKENS)).is_some());
        assert!(input(&code, many(MAX_TOKENS + 1)).is_none());
        assert!(input(&(code + "a"), many(1)).is_none());
        assert!(input("a\0b", many(1)).is_none());
    }
}
