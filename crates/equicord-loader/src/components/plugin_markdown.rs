//! Discord Markdown for plugin UI. Parses chat text into blocks and styled
//! words so a plugin never prints raw delimiters. The modal draws the result.

use std::sync::Arc;

const MOST_DEPTH: usize = 4;
const MOST_BLOCKS: usize = 256;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    pub spoiler: Option<usize>,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Span {
    pub text: String,
    pub style: Style,
    pub target: Option<Arc<str>>,
}

#[derive(PartialEq, Debug)]
pub(super) enum Block {
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    Subtext(Vec<Span>),
    Quote(Vec<Block>),
    /// Nesting level (two spaces each), marker and text.
    Item(u8, String, Vec<Span>),
    Code(String),
}

struct InlineParser<'a> {
    next_spoiler: usize,
    timestamp: &'a dyn Fn(&str) -> Option<String>,
}

pub(super) fn parse(source: &str, timestamp: &dyn Fn(&str) -> Option<String>) -> Vec<Block> {
    blocks(
        source,
        0,
        &mut InlineParser {
            next_spoiler: 0,
            timestamp,
        },
    )
}

fn blocks(source: &str, depth: usize, parser: &mut InlineParser<'_>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if out.len() >= MOST_BLOCKS {
            break;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if let Some((inner, _)) = rest.split_once("```") {
                out.push(Block::Code(inner.to_owned()));
                continue;
            }
            // The rest of the opening line is the language. An open fence runs to the end.
            let code: Vec<&str> = lines
                .by_ref()
                .take_while(|next| !next.trim_start().starts_with("```"))
                .collect();
            out.push(Block::Code(code.join("\n")));
            continue;
        }
        if depth < MOST_DEPTH
            && let Some(rest) = line.strip_prefix(">>> ")
        {
            let mut tail = vec![rest];
            tail.extend(lines.by_ref());
            out.push(Block::Quote(blocks(&tail.join("\n"), depth + 1, parser)));
            continue;
        }
        if depth < MOST_DEPTH && (line.starts_with("> ") || line == ">") {
            let mut quoted = vec![line.get(2..).unwrap_or_default()];
            while let Some(next) = lines.next_if(|next| next.starts_with("> ") || *next == ">") {
                quoted.push(next.get(2..).unwrap_or_default());
            }
            out.push(Block::Quote(blocks(&quoted.join("\n"), depth + 1, parser)));
            continue;
        }
        if let Some(rest) = line.strip_prefix("-# ") {
            out.push(Block::Subtext(parse_inline(rest, parser)));
        } else if let Some((level, rest)) = heading(line) {
            out.push(Block::Heading(level, parse_inline(rest, parser)));
        } else if let Some((marker, rest)) = item(trimmed) {
            let indent = line.len() - trimmed.len();
            out.push(Block::Item(
                (indent / 2).min(MOST_DEPTH) as u8,
                marker,
                parse_inline(rest, parser),
            ));
        } else {
            out.push(Block::Paragraph(parse_inline(line, parser)));
        }
    }
    out
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let rest = line.get(hashes..)?.strip_prefix(' ')?;
    (1..=3).contains(&hashes).then_some((hashes as u8, rest))
}

fn item(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some(("\u{2022}".to_owned(), rest));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line.get(digits..)?.strip_prefix(". ")?;
    (1..=9)
        .contains(&digits)
        .then(|| (format!("{}.", &line[..digits]), rest))
}

pub(super) fn inline(text: &str) -> Vec<Span> {
    parse_inline(
        text,
        &mut InlineParser {
            next_spoiler: 0,
            timestamp: &history_timestamp,
        },
    )
}

fn parse_inline(text: &str, parser: &mut InlineParser<'_>) -> Vec<Span> {
    let mut spans = Vec::new();
    push_inline(text, Style::default(), &mut spans, parser);
    spans
}

fn push_inline(text: &str, style: Style, spans: &mut Vec<Span>, parser: &mut InlineParser<'_>) {
    let mut plain = String::new();
    let mut rest = text;
    let flush = |plain: &mut String, spans: &mut Vec<Span>| {
        if !plain.is_empty() {
            spans.push(Span {
                text: std::mem::take(plain),
                style,
                target: None,
            });
        }
    };
    while let Some(c) = rest.chars().next() {
        if c == '\\'
            && let Some(escaped) = rest[1..].chars().next().filter(char::is_ascii_punctuation)
        {
            plain.push(escaped);
            rest = &rest[1 + escaped.len_utf8()..];
            continue;
        }
        let inside_word = plain.chars().next_back().is_some_and(char::is_alphanumeric);
        if let Some((consumed, found)) = token(rest, style, inside_word, parser) {
            flush(&mut plain, spans);
            spans.extend(found);
            rest = &rest[consumed..];
            continue;
        }
        plain.push(c);
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut plain, spans);
}

// A construct that starts at the head of `rest`, with the bytes it uses.
fn token(rest: &str, style: Style, inside_word: bool, parser: &mut InlineParser<'_>) -> Option<(usize, Vec<Span>)> {
    let one = |text: &str, style: Style| {
        vec![Span {
            text: text.to_owned(),
            style,
            target: None,
        }]
    };
    let autolink = |url: &str| {
        vec![Span {
            text: url.to_owned(),
            style: Style { link: true, ..style },
            target: Some(Arc::from(url)),
        }]
    };
    if rest.starts_with('`') {
        let ticks = rest.bytes().take_while(|&b| b == b'`').count();
        let fence = &rest[..ticks];
        let end = rest[ticks..].find(fence)?;
        let inner = rest[ticks..ticks + end].trim();
        return (!inner.is_empty()).then(|| (ticks * 2 + end, one(inner, Style { code: true, ..style })));
    }
    if rest.starts_with('[') {
        let close = rest.find("](")?;
        let end = close + 2 + link_end(&rest[close + 2..])?;
        let (label, url) = (&rest[1..close], &rest[close + 2..end]);
        if label.is_empty() || !is_web_link(url) {
            return None;
        }
        let mut spans = Vec::new();
        push_inline(label, Style { link: true, ..style }, &mut spans, parser);
        let target = Arc::<str>::from(url);
        for span in &mut spans {
            span.target = Some(target.clone());
        }
        return Some((end + 1, spans));
    }
    if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        let url = &inner[..end];
        if is_web_link(url) {
            return Some((end + 2, autolink(url)));
        }
        if url.starts_with("t:") {
            return Some((end + 2, one(&(parser.timestamp)(&rest[..end + 2])?, style)));
        }
        // The caller swaps ids for names, so a mention shows its name. Emoji show their name.
        let consumed = end + 2;
        if let Some(name) = url.strip_prefix(':').or_else(|| url.strip_prefix("a:")) {
            let name = name.rsplit_once(':').map_or(name, |(name, _)| name);
            return Some((consumed, one(&format!(":{name}:"), style)));
        }
        let label = ["@&", "@!", "@", "#"].into_iter().find_map(|sigil| {
            let name = url.strip_prefix(sigil)?;
            Some(format!("{}{name}", sigil.trim_end_matches(['&', '!'])))
        })?;
        return Some((consumed, one(&label, Style { link: true, ..style })));
    }
    if rest.starts_with("http://") || rest.starts_with("https://") {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let url = trim_bare_link(&rest[..end]);
        return is_web_link(url).then(|| (url.len(), autolink(url)));
    }
    let (marker, set): (&str, fn(Style) -> Style) = [
        ("**", (|s| Style { bold: true, ..s }) as fn(Style) -> Style),
        ("__", |s| Style { underline: true, ..s }),
        ("~~", |s| Style { strike: true, ..s }),
        ("||", |s| s),
        ("*", |s| Style { italic: true, ..s }),
        ("_", |s| Style { italic: true, ..s }),
    ]
    .into_iter()
    .find(|(marker, _)| rest.starts_with(marker))?;
    if inside_word && marker.starts_with('_') {
        return None;
    }
    let body = &rest[marker.len()..];
    let end = closing(body, marker)?;
    let inner = &body[..end];
    if inner.is_empty() || (marker.len() == 1 && inner.starts_with(char::is_whitespace)) {
        return None;
    }
    let mut spans = Vec::new();
    let mut inner_style = set(style);
    if marker == "||" && inner_style.spoiler.is_none() {
        inner_style.spoiler = Some(parser.next_spoiler);
        parser.next_spoiler += 1;
    }
    push_inline(inner, inner_style, &mut spans, parser);
    Some((marker.len() * 2 + end, spans))
}

pub(super) fn is_web_link(url: &str) -> bool {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .is_some_and(|target| !target.is_empty() && !target.starts_with(['/', '\\', '?', '#']))
        && !url.contains(|c: char| c.is_whitespace() || c.is_control())
}

fn trim_bare_link(url: &str) -> &str {
    let mut end = url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']).len();
    if url[end..].contains(')') {
        let mut depth = 0usize;
        for (index, byte) in url.bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' if depth > 0 => {
                    depth -= 1;
                    end = end.max(index + 1);
                }
                _ => {}
            }
        }
    }
    &url[..end]
}

fn link_end(url: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in url.bytes().enumerate() {
        match byte {
            b')' if depth == 0 => return Some(index),
            b')' => depth -= 1,
            b'(' => depth += 1,
            _ => {}
        }
    }
    None
}

/// A Discord timestamp tag as locale-neutral numeric local time. Relative styles show the date too,
/// since a history line must not change as it ages.
fn history_timestamp(tag: &str) -> Option<String> {
    let stamp = tag.strip_prefix("<t:")?.strip_suffix('>')?;
    let (seconds, style) = stamp.split_once(':').unwrap_or((stamp, "f"));
    let seconds = seconds.parse::<u64>().ok()?;
    let [year, month, day, hour, minute] = super::settings::tabs::equicord::local_time(seconds);
    let date = format!("{year}-{month:02}-{day:02}");
    let time = format!("{hour:02}:{minute:02}");
    Some(match style {
        "t" | "T" => time,
        "d" | "D" => date,
        _ => format!("{date} {time}"),
    })
}

// The closing marker. In a longer run of the same character, a double marker closes at the
// end of the run and a single one skips the run.
fn closing(body: &str, marker: &str) -> Option<usize> {
    let c = marker.as_bytes()[0];
    let mut from = 0;
    while let Some(found) = body[from..].find(marker) {
        let at = from + found;
        let run = body[at..].bytes().take_while(|&b| b == c).count();
        from = at + run;
        if marker.len() == 1 && run > 1 {
            continue;
        }
        let at = at + run - marker.len();
        let word_after = marker == "_" && body[at + 1..].starts_with(char::is_alphanumeric);
        if at > 0 && !body[..at].ends_with('\\') && !word_after {
            return Some(at);
        }
    }
    None
}

// Runs for wrapping. Inline code stays in one span with its own whitespace.
pub(super) fn words(spans: &[Span]) -> Vec<Vec<Span>> {
    let mut words: Vec<Vec<Span>> = Vec::new();
    let mut open = false;
    for span in spans {
        for (index, piece) in span
            .text
            .split(|c: char| !span.style.code && c.is_whitespace())
            .enumerate()
        {
            if index > 0 {
                open = false;
            }
            if piece.is_empty() {
                continue;
            }
            let piece = Span {
                text: piece.to_owned(),
                style: span.style,
                target: span.target.clone(),
            };
            match words.last_mut().filter(|_| open) {
                Some(word) => word.push(piece),
                None => words.push(vec![piece]),
            }
            open = true;
        }
        open &= span.style.code || !span.text.ends_with(char::is_whitespace);
    }
    words
}

/// What a hidden spoiler shows in place of its text.
pub(super) fn hidden(text: &str) -> String {
    "\u{2588}".repeat(text.chars().count().clamp(1, 24))
}

/// The text a span draws: a hidden spoiler shows blocks of the same length, anything else its own text.
pub(super) fn shown(span: &Span, reveal: bool) -> std::borrow::Cow<'_, str> {
    if span.style.spoiler.is_some() && !reveal {
        std::borrow::Cow::Owned(hidden(&span.text))
    } else {
        std::borrow::Cow::Borrowed(&span.text)
    }
}

/// What a line of inline history draws as plain text: no delimiters and every spoiler hidden.
#[cfg(test)]
pub(crate) fn drawn_text(text: &str) -> String {
    words(&inline(text))
        .iter()
        .map(|word| word.iter().map(|span| shown(span, false)).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> Vec<Block> {
        super::parse(source, &history_timestamp)
    }

    fn plain(spans: &[Span]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn emphasis_never_leaves_delimiters_in_the_text() {
        let spans = inline("**bold** and *it* and __under__ and ~~gone~~ and `code`");
        assert_eq!(plain(&spans), "bold and it and under and gone and code");
        assert!(spans[0].style.bold);
        assert!(spans.iter().any(|s| s.text == "it" && s.style.italic));
        assert!(spans.iter().any(|s| s.text == "under" && s.style.underline));
        assert!(spans.iter().any(|s| s.text == "gone" && s.style.strike));
        assert!(spans.iter().any(|s| s.text == "code" && s.style.code));
    }

    #[test]
    fn nested_emphasis_combines_styles() {
        let spans = inline("**bold *both***");
        assert_eq!(plain(&spans), "bold both");
        assert!(spans.iter().any(|s| s.text == "both" && s.style.bold && s.style.italic));
    }

    #[test]
    fn masked_links_preserve_the_destination_on_each_word() {
        let target = "https://example.com/a(b)";
        let spans = inline(&format!("see [the **docs**]({target}) now"));
        assert_eq!(plain(&spans), "see the docs now");
        let words = words(&spans);
        assert_eq!(words[1][0].target.as_deref(), Some(target));
        assert_eq!(words[2][0].target.as_deref(), Some(target));
        assert!(words[2][0].style.bold);
        assert!(inline("[bad](javascript:alert(1))").iter().all(|s| s.target.is_none()));
    }

    #[test]
    fn autolinks_keep_the_url_without_trailing_punctuation() {
        let spans = inline("go to https://example.com/x. then <https://example.org>");
        assert_eq!(plain(&spans), "go to https://example.com/x. then https://example.org");
        assert_eq!(
            spans.iter().filter_map(|s| s.target.as_deref()).collect::<Vec<_>>(),
            ["https://example.com/x", "https://example.org"]
        );
    }

    #[test]
    fn bare_links_keep_matched_parentheses_and_leave_prose_outside() {
        let url = "https://example.org/café_(a(b))";
        for tail in ["", ".", "),", "!))?"] {
            let text = format!("({url}{tail}");
            let spans = inline(&text);
            assert_eq!(plain(&spans), text);
            assert_eq!(spans[1].target.as_deref(), Some(url));
            assert_eq!(spans[1].text, url);
            assert!(spans[2..].iter().all(|span| span.target.is_none()));
        }
    }

    #[test]
    fn spoilers_are_marked_and_hidden_text_has_the_same_length() {
        let spans = inline("a ||secret|| b");
        assert!(spans.iter().any(|s| s.text == "secret" && s.style.spoiler.is_some()));
        assert_eq!(hidden("secret"), "\u{2588}".repeat(6));
        assert_eq!(hidden(""), "\u{2588}");
    }

    #[test]
    fn drawn_history_text_has_no_delimiters_and_no_spoiler_content() {
        let text = drawn_text("**bold** ||hidden|| and `code`");
        assert_eq!(text, format!("bold {} and code", "\u{2588}".repeat(6)));
        assert!(!text.contains("hidden") && !text.contains('|') && !text.contains('*'));
    }

    #[test]
    fn unmatched_markers_and_escapes_stay_literal() {
        assert_eq!(plain(&inline("2 * 3 and a_b and **open")), "2 * 3 and a_b and **open");
        assert_eq!(plain(&inline(r"\*not italic\*")), "*not italic*");
        assert_eq!(plain(&inline("snake_case_name")), "snake_case_name");
    }

    #[test]
    fn blocks_cover_quotes_lists_headings_and_fences() {
        let blocks = parse("# Title\n> quoted *line*\n> more\n- one\n2. two\n-# small\n```rs\nlet x = 1;\n```\ntail");
        assert_eq!(blocks.len(), 7);
        assert!(matches!(&blocks[0], Block::Heading(1, spans) if plain(spans) == "Title"));
        let Block::Quote(inner) = &blocks[1] else {
            panic!("quote")
        };
        assert_eq!(inner.len(), 2);
        assert!(matches!(&blocks[2], Block::Item(0, m, s) if m == "\u{2022}" && plain(s) == "one"));
        assert!(matches!(&blocks[3], Block::Item(0, m, s) if m == "2." && plain(s) == "two"));
        assert!(matches!(&blocks[4], Block::Subtext(s) if plain(s) == "small"));
        assert_eq!(blocks[5], Block::Code("let x = 1;".to_owned()));
        assert!(matches!(&blocks[6], Block::Paragraph(s) if plain(s) == "tail"));
    }

    #[test]
    fn an_unclosed_fence_runs_to_the_end_and_a_long_quote_takes_the_rest() {
        assert_eq!(parse("```\na\nb"), vec![Block::Code("a\nb".to_owned())]);
        let blocks = parse(">>> one\ntwo\n- three");
        assert!(matches!(&blocks[..], [Block::Quote(inner)] if inner.len() == 3));
    }

    #[test]
    fn mentions_and_emoji_show_names_and_never_raw_tags() {
        let spans = inline("<@nobody> in <#general> <:wave:123> <a:spin:456> <@&role>");
        assert_eq!(plain(&spans), "@nobody in #general :wave: :spin: @role");
        assert!(spans.iter().filter(|s| s.style.link).count() == 3);
    }

    #[test]
    fn words_join_spans_that_touch() {
        let words = words(&inline("a**b**c d"));
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].len(), 3);
        assert_eq!(plain(&words[1]), "d");
    }

    #[test]
    fn wrapping_keeps_inline_code_spacing_in_one_styled_span() {
        let text = "before `one  two\tthree`, after";
        let words = words(&inline(text));
        assert_eq!(words.len(), 3);
        assert_eq!(words[1].len(), 2);
        assert_eq!(words[1][0].text, "one  two\tthree");
        assert!(words[1][0].style.code);
        assert_eq!(words[1][1].text, ",");
        assert!(!words[1][1].style.code);
        assert_eq!(drawn_text(text), "before one  two\tthree, after");
    }

    #[test]
    fn bold_italics_and_mixed_underscores_combine() {
        let spans = inline("***both*** and __*under italic*__ and _it_ and ___all___");
        assert_eq!(plain(&spans), "both and under italic and it and all");
        assert!(spans.iter().any(|s| s.text == "both" && s.style.bold && s.style.italic));
        assert!(
            spans
                .iter()
                .any(|s| s.text == "under italic" && s.style.underline && s.style.italic)
        );
        assert!(
            spans
                .iter()
                .any(|s| s.text == "all" && s.style.underline && s.style.italic)
        );
    }

    #[test]
    fn spoilers_hide_their_content_in_every_nesting() {
        let text = drawn_text("a ||**bold secret**|| b ||`code secret`|| c");
        assert!(!text.contains("secret") && !text.contains("bold") && !text.contains("code"));
        // Ordinary words hide separately, and inline code hides as one span.
        assert_eq!(
            text.matches('\u{2588}').count(),
            "boldsecret".len() + "code secret".len()
        );
        let spans = inline("||**x**||");
        assert!(spans.iter().all(|s| s.style.spoiler.is_some()));
        assert!(drawn_text("||a|| ||b||").chars().filter(|c| *c == '\u{2588}').count() == 2);
    }

    #[test]
    fn spoilers_keep_their_identity_across_words_and_inside_quote_blocks() {
        let blocks = parse("||[a link](https://example.org)||\n> ||next||");
        let [Block::Paragraph(link), Block::Quote(quote)] = &blocks[..] else {
            panic!("paragraph and quote");
        };
        let [Block::Paragraph(next)] = &quote[..] else {
            panic!("one quoted paragraph");
        };
        let words = words(link);
        assert_eq!(words[0][0].style.spoiler, words[1][0].style.spoiler);
        assert_ne!(words[0][0].style.spoiler, next[0].style.spoiler);
        assert_eq!(words[1][0].target.as_deref(), Some("https://example.org"));
        assert_eq!(shown(&words[1][0], false), hidden("link"));
        assert_eq!(shown(&words[1][0], true), "link");
    }

    #[test]
    fn multiline_quotes_keep_every_line_and_nested_lists_keep_depth() {
        let blocks = parse("> one\n> two *x*\n> three");
        let [Block::Quote(inner)] = &blocks[..] else {
            panic!("one quote")
        };
        assert_eq!(inner.len(), 3);
        let blocks = parse("- top\n  - nested\n    1. deep");
        assert_eq!(blocks.len(), 3);
        let depths: Vec<usize> = blocks
            .iter()
            .map(|b| match b {
                Block::Item(level, ..) => usize::from(*level),
                _ => 99,
            })
            .collect();
        assert!(depths[0] < depths[1] && depths[1] < depths[2], "{depths:?}");
    }

    #[test]
    fn timestamps_show_their_time_and_not_the_tag() {
        let spans = inline("at <t:1700000000:R> and <t:1700000000>");
        let text = plain(&spans);
        assert!(!text.contains("<t:") && !text.contains(">"), "{text}");
        assert!(text.contains("2023"), "{text}");
    }

    #[test]
    fn message_links_unicode_and_long_words_survive_words() {
        let url = "https://discord.com/channels/1/2/3";
        let spans = inline(&format!("see {url} \u{1F600} caf\u{e9} \u{65e5}\u{672c}"));
        assert!(spans.iter().any(|s| s.text == url && s.style.link));
        assert_eq!(plain(&spans), format!("see {url} \u{1F600} caf\u{e9} \u{65e5}\u{672c}"));
        let long = "a".repeat(500);
        let words = words(&inline(&format!("**{long}**")));
        assert_eq!(words.len(), 1);
        assert_eq!(plain(&words[0]).len(), 500);
    }

    #[test]
    fn code_spans_and_fences_never_format_their_contents() {
        let spans = inline("`**not bold** ||x||`");
        assert_eq!(plain(&spans), "**not bold** ||x||");
        assert!(
            spans
                .iter()
                .all(|s| s.style.code && !s.style.bold && s.style.spoiler.is_none())
        );
        assert_eq!(
            parse("```\n**raw** ||x||\n```"),
            vec![Block::Code("**raw** ||x||".to_owned())]
        );
        let blocks = super::parse("`<t:1700000000>` <t:1700000000>\n```\n<t:1700000000>\n```", &|_| {
            Some("now".to_owned())
        });
        assert!(matches!(&blocks[0], Block::Paragraph(s) if plain(s) == "<t:1700000000> now"));
        assert_eq!(blocks[1], Block::Code("<t:1700000000>".to_owned()));
    }
}
