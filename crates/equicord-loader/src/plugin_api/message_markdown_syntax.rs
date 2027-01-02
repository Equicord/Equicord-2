//! Plugin delimiters parsed by Phoenix as styled spans or custom emoji.
//! Emoji rules hand the exact validated spelling to the native emoji rule,
//! which owns image loading, alt text and the animation flag.
//!
//! The markup parser walks a static table of rules. The native styled span
//! rules (bold, italic, underline, strikethrough, spoiler) share one shape:
//! they write the span tag, the inner text as a slice of the input, a style
//! byte and the consumed length into the rule's result. The styled rule
//! without trigger characters is asked at every position where no rule of a
//! lower order matched. Its detour runs the original first and only then tries
//! the plugin delimiters, writing the same fields the native rules write, so
//! the parser parses the inner slice and renders the node as a native span.
//! Plugin delimiters therefore never outrank a native rule of a lower order.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

/// Native styles by name, in the order of the style bytes the locator reads.
pub(crate) const STYLES: [&str; 5] = ["bold", "italic", "underline", "strikethrough", "spoiler"];
/// Native styled rule delimiters by style. Italic is the untriggered rule.
#[cfg(all(windows, target_arch = "x86_64"))]
const DELIMITERS: [&[u8]; 5] = [b"**", b"", b"__", b"~~", b"||"];
/// Characters that start native inline syntax parsed at the same or a later
/// order than the plugin rules. A plugin delimiter never starts with one.
const NATIVE_STARTS: &[u8] = b"*_~|`:\\[";
/// Characters after `<` that start native mention, channel, emoji, command and timestamp syntax.
const NATIVE_ANGLE: &[u8] = b"@#:/&!";
pub(crate) const PER_PLUGIN: usize = 16;

/// A delimited span or one exact marker, in registration order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Rule {
    Span {
        open: Box<[u8]>,
        close: Box<[u8]>,
        style: usize,
    },
    Emoji {
        marker: Box<[u8]>,
        markup: Arc<str>,
    },
}

pub(crate) fn parse_rule(meta: &serde_json::Value) -> Option<Rule> {
    let open = meta["open"].as_str()?;
    let close = meta["close"].as_str()?;
    if !valid_delimiters(open, close) {
        return None;
    }
    if let Some(emoji) = meta.get("emoji") {
        let name = emoji["name"].as_str()?;
        let id = emoji["id"].as_str()?;
        if !meta["style"].is_null()
            || !(2..=32).contains(&name.len())
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || id.starts_with(['+', '0'])
            || !id.parse().is_ok_and(crate::plugin_api::extensions::is_snowflake)
        {
            return None;
        }
        let flag = if emoji["animated"].as_bool()? { "a" } else { "" };
        return Some(Rule::Emoji {
            marker: format!("{open}{name}{close}").into_bytes().into(),
            markup: format!("<{flag}:{name}:{id}>").into(),
        });
    }
    Some(Rule::Span {
        open: open.as_bytes().into(),
        close: close.as_bytes().into(),
        style: style_index(meta["style"].as_str()?)?,
    })
}

#[derive(Debug, PartialEq)]
enum Matched {
    Span(usize, usize, usize, usize),
    Emoji(usize, Arc<str>),
}

// A native call must never hold the registry lock. Keep the short, validated
// emoji spelling alive across that call even when a plugin unloads.
fn matches(rules: &[Rule], input: &[u8]) -> Option<Matched> {
    rules.iter().find_map(|rule| {
        let (open, close, style) = match rule {
            Rule::Span { open, close, style } => (open, close, *style),
            Rule::Emoji { marker, markup } => {
                return input
                    .starts_with(marker)
                    .then(|| Matched::Emoji(marker.len(), markup.clone()));
            }
        };
        let rest = input.strip_prefix(&**open)?;
        let end = memchr::memmem::find(rest, close)?;
        let inner = &rest[..end];
        let trimmed = inner.first().is_some_and(|b| !b.is_ascii_whitespace())
            && inner.last().is_some_and(|b| !b.is_ascii_whitespace());
        trimmed.then_some(Matched::Span(open.len(), end, open.len() + end + close.len(), style))
    })
}

/// Both delimiters are 2 to 8 ASCII punctuation characters. The opening one
/// cannot start native inline syntax, so it never claims native markup.
pub(crate) fn valid_delimiters(open: &str, close: &str) -> bool {
    let punctuation = |s: &str| (2..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_punctuation());
    let [first, second, ..] = open.as_bytes() else {
        return false;
    };
    punctuation(open)
        && punctuation(close)
        && !NATIVE_STARTS.contains(first)
        && !(*first == b'<' && NATIVE_ANGLE.contains(second))
}

pub(crate) fn style_index(name: &str) -> Option<usize> {
    STYLES.iter().position(|style| *style == name)
}

static READY: AtomicBool = AtomicBool::new(false);
static EMOJI_READY: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static RULES: RwLock<Vec<Rule>> = RwLock::new(Vec::new());

// Registration checks this outside tests only, like the other native rule slots.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn available(emoji: bool) -> bool {
    READY.load(Ordering::Acquire) && (!emoji || EMOJI_READY.load(Ordering::Acquire))
}

pub(crate) fn set_rules(rules: Vec<Rule>) {
    if !available(false) {
        return;
    }
    let active = !rules.is_empty();
    *RULES.write().unwrap_or_else(|e| e.into_inner()) = rules;
    ACTIVE.store(active, Ordering::Release);
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use native::install;

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

    use super::super::markup_code as code;
    use super::{ACTIVE, DELIMITERS, EMOJI_READY, Matched, READY, RULES, matches};
    use crate::utils::image::Image;

    const WORD: usize = 8;
    const ENTRY: usize = 4 * WORD;
    const PARSER: &[u8] = b"crates/markup/src/parser.rs";

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) struct Layout {
        /// Result tag of a styled span and of no match.
        pub tag: u8,
        pub none: u8,
        pub inner: usize,
        pub inner_len: usize,
        pub style: usize,
        pub consumed: usize,
        /// Native style byte per name in `STYLES` order.
        pub styles: [u8; 5],
        pub emoji: Option<usize>,
    }

    #[derive(Debug, PartialEq)]
    pub(crate) struct Target {
        pub table: usize,
        pub entries: usize,
        /// The styled rule without trigger characters.
        pub rule: usize,
        pub layout: Layout,
    }

    #[derive(Debug, PartialEq)]
    struct Styled {
        delimiter: Option<[u8; 2]>,
        style: u8,
        tag: u8,
        none: u8,
        fields: [usize; 4],
    }

    fn rip_lea(ins: &Instruction) -> Option<usize> {
        (ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
            .then(|| ins.ip_rel_memory_address() as usize)
    }

    fn out_store(ins: &Instruction, out: Register) -> Option<usize> {
        (ins.mnemonic() == Mnemonic::Mov
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_base() == out
            && ins.memory_index() == Register::None)
            .then(|| ins.memory_displacement64() as usize)
    }

    // A styled rule keeps the result pointer from RCX, makes one scanner call,
    // stores the scanner's three words and a style immediate into the result
    // and writes one of two tags through AL at offset 0 last.
    fn styled(image: &Image, rule: usize) -> Option<Styled> {
        let body = code(image, rule)?;
        if body.len() > 64 {
            return None;
        }
        let out = body.iter().find_map(|i| {
            (i.mnemonic() == Mnemonic::Mov
                && i.op0_kind() == OpKind::Register
                && i.op1_kind() == OpKind::Register
                && i.op1_register() == Register::RCX)
                .then(|| i.op0_register())
        })?;
        if body.iter().filter(|i| i.code() == Code::Call_rel32_64).count() != 1 {
            return None;
        }
        let delimiter = body
            .iter()
            .filter_map(rip_lea)
            .find_map(|at| image.read(at, 2)?.try_into().ok());
        let mut words = Vec::new();
        let mut style = None;
        let mut tags = Vec::new();
        for ins in &body {
            match ins.code() {
                Code::Mov_rm64_r64 => words.extend(out_store(ins, out)),
                Code::Mov_rm8_imm8 => style = out_store(ins, out).map(|at| (at, ins.immediate8())).or(style),
                Code::Mov_r8_imm8 if ins.op0_register() == Register::AL => tags.push(ins.immediate8()),
                _ => {}
            }
        }
        let (style_at, style) = style?;
        let [inner, inner_len, consumed] = words[..] else {
            return None;
        };
        let [tag, none] = tags[..] else { return None };
        let last = body.iter().rev().find(|i| out_store(i, out).is_some())?;
        let tag_last =
            last.code() == Code::Mov_rm8_r8 && last.op1_register() == Register::AL && out_store(last, out) == Some(0);
        (tag_last
            && inner > 0
            && inner_len == inner + WORD
            && style_at == inner_len + WORD
            && consumed > style_at
            && none == u8::MAX
            && tag != none)
            .then_some(Styled {
                delimiter,
                style,
                tag,
                none,
                fields: [inner, inner_len, style_at, consumed],
            })
    }

    // The rule loop loads the table with a RIP-relative LEA whose first word
    // is a function start, and stops at a whole number of 32 byte entries.
    fn table(image: &Image, parser: usize) -> Option<(usize, usize)> {
        let body = code(image, parser)?;
        let base = body.iter().find_map(|i| {
            let at = rip_lea(i)?;
            let entry = image.read_uint(at, WORD)?;
            (image.function_bounds(entry)?.0 == entry).then_some(at)
        })?;
        let end = body.iter().find_map(|i| {
            (i.mnemonic() == Mnemonic::Cmp && i.op1_kind() == OpKind::Immediate32to64)
                .then(|| i.immediate32to64() as usize)
                .filter(|&n| n % ENTRY == 0 && (8..=128).contains(&(n / ENTRY)))
        })?;
        Some((base, end / ENTRY))
    }

    // The angle-triggered custom emoji parser checks the animated "a:"
    // prefix. Its output owns a copied name, a numeric ID and a flag.
    fn emoji_rule(image: &Image, table: usize, entries: usize, consumed: usize) -> Option<usize> {
        let mut found = (0..entries).filter_map(|index| {
            let entry = table + index * ENTRY;
            let trigger = image.read_uint(entry + WORD, WORD)?;
            if image.read_uint(entry + 2 * WORD, WORD)? != 1 || image.read(trigger, 1)? != b"<" {
                return None;
            }
            let rule = image.read_uint(entry, WORD)?;
            let body = code(image, rule)?;
            if !body
                .iter()
                .filter_map(rip_lea)
                .any(|at| image.read(at, 2) == Some(b"a:"))
            {
                return None;
            }
            let out = body.iter().find_map(|i| {
                (i.mnemonic() == Mnemonic::Mov && i.op1_register() == Register::RCX && i.op0_kind() == OpKind::Register)
                    .then(|| i.op0_register())
            })?;
            let copied = body.windows(3).any(|w| {
                w[0].mnemonic() == Mnemonic::Mov
                    && w[0].op0_register() == Register::RDX
                    && w[1].mnemonic() == Mnemonic::Mov
                    && w[1].op0_register() == Register::R8
                    && w[2].code() == Code::Call_rel32_64
            });
            let owned = body.windows(8).any(|w| {
                out_store(&w[0], out) == Some(4 * WORD)
                    && w[1].mnemonic() == Mnemonic::Movups
                    && w[2].mnemonic() == Mnemonic::Movups
                    && w[2].memory_base() == out
                    && w[2].memory_displacement64() == (2 * WORD) as u64
                    && w[2].op1_register() == w[1].op0_register()
                    && out_store(&w[3], out) == Some(0)
                    && w[3].code() == Code::Mov_rm8_imm8
                    && w[3].immediate8() != u8::MAX
                    && out_store(&w[5], out) == Some(1)
                    && out_store(&w[6], out) == Some(WORD)
                    && out_store(&w[7], out) == Some(consumed)
            });
            (copied && owned && crate::utils::arguments::forwards(image, rule, 4).is_ok()).then_some(rule)
        });
        found.next().filter(|_| found.next().is_none())
    }

    pub(crate) fn locate(image: &Image) -> Result<Target, String> {
        let parsers = image.functions_in_file(PARSER);
        if parsers.is_empty() {
            return Err("markup parser source not found".into());
        }
        let mut tables = parsers.iter().filter_map(|&(start, _)| table(image, start));
        let (base, entries) = tables.next().ok_or("markup rule table not found")?;
        if tables.next().is_some() {
            return Err("ambiguous markup rule table".into());
        }
        let mut native = Vec::new();
        for index in 0..entries {
            let at = base + index * ENTRY;
            let rule = image.read_uint(at, WORD).ok_or("rule entry")?;
            if image.function_bounds(rule).map(|(start, _)| start) != Some(rule) {
                return Err(format!("markup rule {index} is not a function start"));
            }
            let triggers = image.read_uint(at + 2 * WORD, WORD).ok_or("rule triggers")?;
            if let Some(found) = styled(image, rule) {
                native.push((rule, triggers, found));
            }
        }
        let (_, _, first) = native.first().ok_or("no styled span rules")?;
        if !native
            .iter()
            .all(|(_, _, s)| s.tag == first.tag && s.none == first.none && s.fields == first.fields)
        {
            return Err("styled span rules disagree on the result layout".into());
        }
        let mut untriggered = native
            .iter()
            .filter(|(_, triggers, s)| *triggers == 0 && s.delimiter.is_none());
        let (rule, _, italic) = untriggered.next().ok_or("untriggered styled rule not found")?;
        if untriggered.next().is_some() {
            return Err("ambiguous untriggered styled rule".into());
        }
        let mut styles = [0u8; 5];
        for (slot, delimiter) in styles.iter_mut().zip(DELIMITERS) {
            if delimiter.is_empty() {
                *slot = italic.style;
                continue;
            }
            let mut found = native
                .iter()
                .filter(|(_, triggers, s)| *triggers != 0 && s.delimiter.is_some_and(|d| d == delimiter));
            let (_, _, s) = found
                .next()
                .ok_or_else(|| format!("native {} rule", String::from_utf8_lossy(delimiter)))?;
            if found.next().is_some() {
                return Err(format!("ambiguous native {} rule", String::from_utf8_lossy(delimiter)));
            }
            *slot = s.style;
        }
        let distinct: std::collections::BTreeSet<_> = styles.iter().collect();
        if distinct.len() != styles.len() {
            return Err("styled span styles are not distinct".into());
        }
        let [inner, inner_len, style, consumed] = first.fields;
        Ok(Target {
            table: base,
            entries,
            rule: *rule,
            layout: Layout {
                tag: first.tag,
                none: first.none,
                inner,
                inner_len,
                style,
                consumed,
                styles,
                emoji: emoji_rule(image, base, entries, consumed),
            },
        })
    }

    static LAYOUT: OnceLock<Layout> = OnceLock::new();
    static TRAMP: AtomicUsize = AtomicUsize::new(0);

    type RuleFn = extern "C-unwind" fn(*mut u8, *const u8, usize, *mut u8) -> *mut u8;

    // The rule reads only its four register arguments (checked at install),
    // so the caller's fifth stack argument needs no forwarding.
    extern "C-unwind" fn detour(out: *mut u8, input: *const u8, len: usize, state: *mut u8) -> *mut u8 {
        // SAFETY: the trampoline is published before the hook is live.
        let original: RuleFn = unsafe { std::mem::transmute(TRAMP.load(Ordering::Acquire)) };
        let result = original(out, input, len, state);
        if !ACTIVE.load(Ordering::Acquire) || input.is_null() || len == 0 {
            return result;
        }
        let Some(layout) = LAYOUT.get() else { return result };
        // SAFETY: the original just wrote its tag into the parser's result.
        if unsafe { out.read() } != layout.none {
            return result;
        }
        let found = std::panic::catch_unwind(|| {
            let rules = RULES.read().unwrap_or_else(|e| e.into_inner());
            // SAFETY: `input` is the parser's remaining `&str` of `len` bytes.
            matches(&rules, unsafe { std::slice::from_raw_parts(input, len) })
        });
        let Ok(Some(found)) = found else {
            return result;
        };
        let (start, inner, consumed, style) = match found {
            Matched::Span(start, inner, consumed, style) => (start, inner, consumed, layout.styles[style]),
            Matched::Emoji(consumed, markup) => {
                let Some(rule) = layout.emoji else { return result };
                // SAFETY: the table entry uses the same register arguments as
                // the styled rule. It owns the copied name and numeric ID.
                let parse: RuleFn = unsafe { std::mem::transmute(rule) };
                parse(out, markup.as_ptr(), markup.len(), state);
                // SAFETY: advance over the original marker, preserving every
                // native field and the no-match result on parser refusal.
                unsafe {
                    if out.read() != layout.none {
                        out.add(layout.consumed).cast::<usize>().write_unaligned(consumed);
                    }
                }
                return result;
            }
        };
        // SAFETY: the fields the native styled rules write, with the inner
        // text borrowed from the parser's input like theirs. The delimiters
        // are ASCII, so every cut is a UTF-8 boundary.
        unsafe {
            out.add(layout.inner)
                .cast::<*const u8>()
                .write_unaligned(input.add(start));
            out.add(layout.inner_len).cast::<usize>().write_unaligned(inner);
            out.add(layout.style).write(style);
            out.add(layout.consumed).cast::<usize>().write_unaligned(consumed);
            out.write(layout.tag);
        }
        result
    }

    pub(crate) fn install(image: &Image) -> Result<(), String> {
        let target = locate(image)?;
        crate::utils::arguments::forwards(image, target.rule, 4).map_err(|e| e.describe("styled markup rule"))?;
        let emoji = target.layout.emoji.is_some();
        LAYOUT
            .set(target.layout)
            .map_err(|_| "markup syntax is already installed")?;
        // SAFETY: the styled rule takes (out, input, len, state) in registers
        // and returns `out`. The detour forwards all four.
        let hook = unsafe { crate::utils::hook::Hook::install(target.rule, detour as *const () as usize, &TRAMP) }?;
        std::mem::forget(hook);
        EMOJI_READY.store(emoji, Ordering::Release);
        READY.store(true, Ordering::Release);
        if !emoji {
            crate::log("markup: native inline emoji unavailable");
        }
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn markup_rule_table_exposes_the_native_styled_span_layout() {
        use crate::utils::pins::{Byte, Count, Offset, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let target = locate(&image).expect("markup styled span rule");
        crate::utils::arguments::forwards(&image, target.rule, 4).expect("styled rule reads four arguments");
        let layout = &target.layout;
        assert_eq!(layout.none, 0xff);
        assert_eq!(layout.styles, [0, 1, 2, 3, 4]);
        assert!(layout.emoji.is_some(), "native custom emoji parser");
        let mut pins = Pins::open(&image, "markup_syntax");
        pins.address("table", target.table);
        pins.pin("entries", Count(target.entries));
        pins.address("rule", target.rule);
        pins.pin("tag", Byte(layout.tag));
        pins.pin("inner_offset", Offset(layout.inner));
        pins.pin("inner_len_offset", Offset(layout.inner_len));
        pins.pin("style_offset", Offset(layout.style));
        pins.pin("consumed_offset", Offset(layout.consumed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(open: &str, close: &str, style: usize) -> Rule {
        Rule::Span {
            open: open.as_bytes().into(),
            close: close.as_bytes().into(),
            style,
        }
    }

    #[test]
    fn plugin_delimiters_match_only_a_trimmed_span_at_the_start() {
        let rules = [rule("<~", "~>", 1), rule("^~", "~^", 3)];
        assert_eq!(matches(&rules, b"<~wave~> rest"), Some(Matched::Span(2, 4, 8, 1)));
        assert_eq!(matches(&rules, b"^~up~^"), Some(Matched::Span(2, 2, 6, 3)));
        assert_eq!(matches(&rules, b"x <~wave~>"), None);
        assert_eq!(matches(&rules, b"<~~>"), None);
        assert_eq!(matches(&rules, b"<~ wave~>"), None);
        assert_eq!(matches(&rules, b"<~wave"), None);
        assert_eq!(
            matches(&rules, "<~h\u{e9}~>".as_bytes()),
            Some(Matched::Span(2, 3, 7, 1))
        );
    }

    #[test]
    fn inline_emoji_uses_exact_markers_and_only_native_custom_emoji_spelling() {
        let mut meta = serde_json::json!({
            "open":"%%", "close":"%%",
            "emoji":{"name":"wave_1", "id":"123456789012345678", "animated":true}
        });
        let rules = [parse_rule(&meta).unwrap()];
        assert_eq!(
            matches(&rules, b"%%wave_1%% next"),
            Some(Matched::Emoji(10, "<a:wave_1:123456789012345678>".into()))
        );
        assert_eq!(matches(&rules, b"%%wave%%"), None);
        assert_eq!(matches(&rules, b"%%wave_1%"), None);
        meta["emoji"]["animated"] = false.into();
        assert_eq!(
            matches(&[parse_rule(&meta).unwrap()], b"%%wave_1%%"),
            Some(Matched::Emoji(10, "<:wave_1:123456789012345678>".into()))
        );
        meta["emoji"]["name"] = "bad:markup".into();
        assert!(parse_rule(&meta).is_none());
        meta["emoji"]["name"] = "wave".into();
        meta["emoji"]["id"] = "https://example.invalid".into();
        assert!(parse_rule(&meta).is_none());
    }

    #[test]
    fn delimiters_are_short_punctuation_that_never_starts_native_syntax() {
        assert!(valid_delimiters("<~", "~>"));
        assert!(valid_delimiters("^~", "~^"));
        assert!(valid_delimiters(")~", "~("));
        for (open, close) in [
            ("**", "**"),
            ("~", "~"),
            ("ab", "ba"),
            ("<@", ">"),
            ("<:", ":>"),
            ("||", "||"),
            ("<~~~~~~~~", "~>"),
            ("<~", ""),
        ] {
            assert!(!valid_delimiters(open, close), "{open} {close}");
        }
        assert_eq!(style_index("spoiler"), Some(4));
        assert_eq!(style_index("wiggle"), None);
    }
}
