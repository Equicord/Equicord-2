//! Opt in complete plain tables to Phoenix's Markdown renderer.
//! Native parsing decides what is a table. The source check only rejects
//! transformations that would consume other text or remove interactions.

const MAX_SOURCE: usize = 16 * 1024;
const MAX_ROWS: usize = 128;
const MAX_COLUMNS: usize = 32;
const MAX_BLOCKS: usize = u16::BITS as usize;
const MAX_BODY_BLOCKS: usize = 256;

/// A replacement body is plain text for the native parser. Reject sources the
/// registry should never hand to it: empty, oversized or with control codes.
pub(in crate::plugin_api) fn body_source(source: &str) -> bool {
    !source.trim().is_empty()
        && source.len() <= MAX_SOURCE
        && !source
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) struct Rule {
    pub source: String,
    pub selected: u16,
}

// Resolve line numbers once against the exact bytes registered by the owner.
// Every bit refers to a native block, counting surrounding paragraphs too.
pub(in crate::plugin_api) fn selection(source: &str, lines: Option<&serde_json::Value>) -> Option<u16> {
    if !candidate(source) {
        return None;
    }
    let Some(lines) = lines else { return Some(u16::MAX) };
    let lines = lines.as_array()?;
    if lines.is_empty() || lines.len() > MAX_BLOCKS {
        return None;
    }
    let mut selected = 0u16;
    let mut start = 0u64;
    for (index, part) in source.split("\n\n").enumerate() {
        if part.contains('|') && lines.iter().any(|line| line.as_u64() == Some(start)) {
            selected |= 1 << index;
        }
        start += part.bytes().filter(|&b| b == b'\n').count() as u64 + 2;
    }
    (selected.count_ones() as usize == lines.len()).then_some(selected)
}

fn delimiter_cell(cell: &str) -> bool {
    let cell = cell.strip_prefix(':').unwrap_or(cell);
    let line = cell.strip_suffix(':').unwrap_or(cell);
    line.len() >= 3 && line.bytes().all(|b| b == b'-')
}

fn candidate(source: &str) -> bool {
    if source.len() > MAX_SOURCE
        || source.contains("||")
        || source.contains(['`', '<', '>'])
        || source
            .match_indices('\\')
            .any(|(at, _)| !source[at + 1..].starts_with('|'))
        || source.chars().any(|c| c.is_control() && c != '\n')
    {
        return false;
    }
    let mut total_rows = 0;
    for (index, part) in source.split("\n\n").enumerate() {
        if index >= MAX_BLOCKS || part.starts_with('\n') || part.trim().is_empty() {
            return false;
        }
        if !part.contains('|') {
            continue;
        }
        let mut lines = part.lines();
        let Some(header) = lines.next() else { return false };
        let Some(delimiter) = lines.next() else { return false };
        let columns = fields(header).count();
        let rows = lines.clone().count();
        total_rows += rows;
        if !(2..=MAX_COLUMNS).contains(&columns)
            || rows == 0
            || total_rows > MAX_ROWS
            || fields(delimiter).count() != columns
            || !fields(delimiter).all(delimiter_cell)
            || part
                .lines()
                .any(|line| line.starts_with("    ") || line.trim_start().starts_with("~~~"))
            || lines.any(|line| fields(line).count() != columns)
        {
            return false;
        }
    }
    total_rows != 0
}

// Use the same source boundaries for the original paragraphs, the preview
// parser's nodes and the lowered blocks. A merge or split rejects the edit.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn sections(source: &str, count: usize, mut matches: impl FnMut(usize, &str, bool) -> bool) -> bool {
    let mut parts = source.split("\n\n");
    (1..=MAX_BLOCKS).contains(&count)
        && (0..count).all(|index| {
            parts
                .next()
                .is_some_and(|part| matches(index, part, part.contains('|')))
        })
        && parts.next().is_none()
}

// The native parser accepts optional border pipes. Require the visible
// contents of every cell to match the literal text between those pipes.
fn fields(line: &str) -> impl Iterator<Item = &str> {
    let line = line.trim_matches(' ');
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').filter(|s| !s.ends_with('\\')).unwrap_or(line);
    let mut start = 0;
    line.match_indices('|')
        .filter_map(move |(end, _)| (!line[..end].ends_with('\\')).then_some(end))
        .chain(std::iter::once(line.len()))
        .map(move |end| {
            let field = line[start..end].trim_matches(' ');
            start = end + 1;
            field
        })
}

// Only a single escaped pipe is allowed. Never remove a general Markdown
// escape, trim another character, or treat the decoded pipe as a delimiter.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn literal(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains("\\|") {
        text.replace("\\|", "|").into()
    } else {
        text.into()
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn complete(source: &str, columns: usize, rows: usize, mut matches: impl FnMut(usize, usize, &str) -> bool) -> bool {
    let mut lines = source.lines();
    let Some(header) = lines.next() else { return false };
    if lines.next().is_none() || lines.clone().count() != rows || fields(header).count() != columns {
        return false;
    }
    std::iter::once(header).chain(lines).enumerate().all(|(row, line)| {
        fields(line).count() == columns
            && fields(line)
                .enumerate()
                .all(|(column, text)| matches(row, column, &literal(text)))
    })
}

#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(in crate::plugin_api) fn body_available() -> bool {
    native::installed()
}

#[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
pub(in crate::plugin_api) fn body_available() -> bool {
    false
}

#[cfg(not(test))]
pub(in crate::plugin_api) fn available() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return native::installed();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use native::{BLOCK, during_timeline, install};

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;

    use iced_x86::{Code, Instruction, Mnemonic, Register};

    use super::super::{direct_call, inline_text, markup_code, rendered_channel};
    use crate::api::state;
    use crate::patches::locate::functions_referencing;
    use crate::plugin_api::extensions;
    use crate::utils::arguments;
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::{Callees, Image, Survivors, choose};

    // The file Markdown parser and chat block iterator use different enums.
    const NODE: usize = 0x58;
    pub(in crate::plugin_api::message_decorations) const BLOCK: usize = 0x118;
    const CELL: usize = BLOCK - size_of::<usize>();
    const TABLE_NODE: u8 = 17;
    const TABLE_BLOCK: u8 = 6;
    // Message parse options: block mode at +0x40, the Markdown kind at +0x49.
    const MESSAGE_MODE: usize = 0x40;
    const MESSAGE_KIND: usize = 0x49;

    #[repr(C)]
    struct Vector<T> {
        capacity: usize,
        data: *const T,
        len: usize,
    }

    impl<T> Vector<T> {
        fn valid(&self, limit: usize) -> bool {
            self.len != 0
                && self.len <= limit
                && self.len <= self.capacity
                && !self.data.is_null()
                && self.data.is_aligned()
        }
    }

    type Nodes = Vector<[MaybeUninit<u64>; NODE / 8]>;
    type Cell = [MaybeUninit<u64>; CELL / 8];
    type Row = Vector<Cell>;

    #[repr(C)]
    struct Rich {
        blocks: Vector<[MaybeUninit<u64>; BLOCK / 8]>,
        flags: MaybeUninit<usize>,
    }

    #[repr(C)]
    struct Table {
        alignments: Vector<u8>,
        header: Row,
        body: Vector<Row>,
    }

    #[derive(PartialEq)]
    struct Parser {
        parse: usize,
        lower: usize,
        drop_nodes: usize,
        drop_rich: usize,
        locale: usize,
    }

    struct Target {
        site: usize,
        render: usize,
        parser: Parser,
        // Phoenix's own message-content parser: spoilers, mentions and links.
        message: usize,
    }

    static TARGET: OnceLock<Target> = OnceLock::new();
    static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn calls(image: &Image, entry: usize) -> Vec<usize> {
        image.callees(entry, Callees::DIRECT)
    }

    fn field(i: &Instruction, base: Register, offset: usize) -> bool {
        i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement64() as usize == offset
    }

    fn users(image: &Image, callee: usize) -> impl Iterator<Item = usize> + '_ {
        image
            .callers(callee)
            .into_iter()
            .filter_map(|site| image.function_bounds(site).map(|p| p.0))
    }

    // The preview card passes two adjacent 16-byte locale fields from
    // its markup context. Chat clones these same fields when changing theme.
    fn locale(image: &Image, wrapper: usize) -> Option<usize> {
        let cards = image.functions_in_file(b"discord-desktop-chat-timeline-view/src/text_preview_card.rs");
        let (card, _) = cards
            .into_iter()
            .find(|&(start, _)| calls(image, start).contains(&wrapper))?;
        let body = markup_code(image, card)?;
        let index = body.iter().position(|i| direct_call(i) == Some(wrapper))?;
        let setup = &body[index.checked_sub(9)?..index];
        let [first, _, second, arg, high, low, ..] = setup else {
            return None;
        };
        let offset = first.memory_displacement64() as usize;
        // The card copies a locale value, it does not borrow an owned
        // string or retain a handle before calling the native lowerer.
        (first.mnemonic() == Mnemonic::Movdqu
            && first.memory_base() != Register::None
            && second.mnemonic() == Mnemonic::Movdqu
            && field(second, first.memory_base(), offset.checked_add(16)?)
            && offset.is_multiple_of(8)
            && offset > 0
            && arg.mnemonic() == Mnemonic::Lea
            && arg.op0_register() == Register::R9
            && high.mnemonic() == Mnemonic::Movdqa
            && field(high, Register::R9, 16)
            && high.op1_register() == second.op0_register()
            && low.mnemonic() == Mnemonic::Movdqa
            && field(low, Register::R9, 0)
            && low.op1_register() == first.op0_register()
            && !setup
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Call || i.has_lock_prefix()))
        .then_some(offset)
    }

    // Trace the table discriminant through Phoenix's AST-to-block lowering.
    // Its enum dispatch indexes a relative jump table by (node - first).
    fn lowers_table(image: &Image, entry: usize) -> Option<()> {
        let code = markup_code(image, entry)?;
        let arm = code.windows(8).find_map(|p| {
            let [tag, sub, bound, _, table, read, add, jump] = p else {
                return None;
            };
            if tag.code() != Code::Movzx_r32_rm8
                || !field(tag, Register::RSI, 0)
                || sub.mnemonic() != Mnemonic::Lea
                || sub.memory_base() != tag.op0_register().full_register()
                || bound.code() != Code::Cmp_rm32_imm8
                || bound.op0_register() != sub.op0_register()
                || table.mnemonic() != Mnemonic::Lea
                || !table.is_ip_rel_memory_operand()
                || read.mnemonic() != Mnemonic::Movsxd
                || read.memory_index_scale() != 4
                || read.memory_index() != sub.op0_register().full_register()
                || add.mnemonic() != Mnemonic::Add
                || jump.mnemonic() != Mnemonic::Jmp
            {
                return None;
            }
            let index = (TABLE_NODE as usize).checked_add_signed(sub.memory_displacement64() as isize)?;
            if index > bound.immediate8() as usize {
                return None;
            }
            let base = table.ip_rel_memory_address() as usize;
            base.checked_add_signed(image.read_i32(base + index * 4) as isize)
        })?;
        let at = code.iter().position(|i| i.ip() as usize == arm)?;
        let end = code[at..].iter().position(|i| {
            i.code() == Code::Mov_r8_imm8 && i.op0_register() == Register::BL && i.immediate8() == TABLE_BLOCK
        })?;
        let body = &code[at..at + end];
        [40, 48, 64, 72]
            .into_iter()
            .all(|off| body.iter().any(|i| field(i, Register::RSI, off)))
            .then_some(())
    }

    // Follow the file preview cache to its parse / lower / drop sequence.
    // The second caller of the common lowerer returns just Rich and frees
    // dependencies itself. It needs no client, resolver or network access.
    fn parser(image: &Image, cache: usize, wrapper: usize) -> Option<Parser> {
        let code = markup_code(image, wrapper)?;
        let entries: Vec<_> = code.iter().filter_map(direct_call).collect();
        let &[parse, with_client, drop_nodes] = entries.as_slice() else {
            return None;
        };
        let index = code.iter().position(|i| direct_call(i) == Some(parse))?;
        let ptr = code.get(index + 1)?;
        let len = code.get(index + 2)?;
        if ptr.op0_register() != Register::RDX
            || len.op0_register() != Register::R8
            || !field(ptr, ptr.memory_base(), 8)
            || !field(len, ptr.memory_base(), 16)
        {
            return None;
        }
        let normalizer = calls(image, parse).into_iter().find(|&entry| {
            markup_code(image, entry).is_some_and(|body| {
                body.iter()
                    .any(|i| i.code() == Code::Imul_r64_rm64_imm8 && i.immediate8() as usize == NODE)
            })
        })?;
        if !calls(image, normalizer).contains(&normalizer) {
            return None;
        }
        let &[common] = calls(image, with_client).as_slice() else {
            return None;
        };
        let fold = calls(image, common).into_iter().find(|&entry| {
            markup_code(image, entry).is_some_and(|body| {
                body.iter()
                    .any(|i| i.code() == Code::Imul_r64_rm64_imm8 && i.immediate8() as usize == NODE)
            })
        })?;
        calls(image, fold)
            .into_iter()
            .flat_map(|entry| calls(image, entry))
            .find_map(|entry| lowers_table(image, entry))?;
        let lower = users(image, common).find(|&other| {
            other != with_client
                && calls(image, other).len() == 2
                && users(image, other).any(|caller| calls(image, caller).contains(&drop_nodes))
        })?;
        let drop_rich = calls(image, cache)
            .into_iter()
            .flat_map(|entry| calls(image, entry))
            .find(|&entry| {
                markup_code(image, entry).is_some_and(|body| {
                    body.windows(2).any(|pair| {
                        pair[0].code() == Code::Mov_r32_imm32
                            && pair[0].op0_register() == Register::EDX
                            && pair[0].immediate32() == 8
                            && pair[1].code() == Code::Mov_r32_imm32
                            && pair[1].op0_register() == Register::R8D
                            && pair[1].immediate32() as usize == BLOCK
                    }) && body.last().is_some_and(|i| i.mnemonic() == Mnemonic::Jmp)
                })
            })?;
        Some(Parser {
            parse,
            lower,
            drop_nodes,
            drop_rich,
            locale: locale(image, wrapper)?,
        })
    }

    // The hosted rich-text builder checks every block's tag and passes
    // (rich, markup context, has_blocks, trailing content) at just one site.
    fn hosted(image: &Image, tree: usize, locale: usize) -> Option<(usize, usize)> {
        let code = markup_code(image, tree)?;
        if !code
            .iter()
            .any(|i| i.code() == Code::Imul_r64_rm64_imm32 && i.immediate32() as usize == BLOCK)
            || !calls(image, tree).into_iter().any(|entry| {
                markup_code(image, entry).is_some_and(|body| {
                    body.windows(2).any(|pair| {
                        pair[0].mnemonic() == Mnemonic::Movups
                            && pair[1].mnemonic() == Mnemonic::Movups
                            && field(&pair[0], Register::RDI, locale)
                            && field(&pair[1], Register::RDI, locale + 16)
                    })
                })
            })
        {
            return None;
        }
        let site = code.windows(5).find_map(|p| {
            let [tail, empty, context, rich, call] = p else {
                return None;
            };
            (tail.mnemonic() == Mnemonic::Lea
                && tail.op0_register() == Register::R9
                && empty.code() == Code::Mov_rm64_imm32
                && field(empty, Register::R9, 0)
                && empty.immediate32() == 0
                && context.mnemonic() == Mnemonic::Lea
                && context.op0_register() == Register::RDX
                && rich.op0_register() == Register::RCX
                && rich.op1_register() == Register::RDI
                && direct_call(call).is_some())
            .then_some(call)
        })?;
        let renderer = direct_call(site)?;
        let render = markup_code(image, renderer)?;
        (render
            .iter()
            .any(|i| field(i, Register::RDX, 16) && i.code() == Code::Mov_r64_rm64)
            && render
                .windows(2)
                .any(|pair| field(&pair[0], Register::RBX, 8) && field(&pair[1], Register::RBX, 16)))
        .then_some((site.ip() as usize, renderer))
    }

    // Confirm the seventh dispatch arm reads all three vectors and its
    // cell iterator sends the same Inline layout to the normal span builder.
    fn table_arm(image: &Image, entry: usize, inline: usize) -> Option<()> {
        let code = markup_code(image, entry)?;
        let base = code.windows(4).find_map(|p| {
            let [table, read, add, jump] = p else { return None };
            (table.mnemonic() == Mnemonic::Lea
                && table.is_ip_rel_memory_operand()
                && read.mnemonic() == Mnemonic::Movsxd
                && read.memory_index_scale() == 4
                && add.mnemonic() == Mnemonic::Add
                && jump.mnemonic() == Mnemonic::Jmp)
                .then_some(table.ip_rel_memory_address() as usize)
        })?;
        let arm = base.checked_add_signed(image.read_i32(base + TABLE_BLOCK as usize * 4) as isize)?;
        let at = code.iter().position(|i| i.ip() as usize == arm)?;
        let setup = code.get(at..at + 6)?;
        if ![16, 24, 40, 64, 72]
            .into_iter()
            .all(|off| setup.iter().any(|i| field(i, Register::R14, off)))
        {
            return None;
        }
        let rows = code[at..].iter().find_map(direct_call)?;
        calls(image, rows).into_iter().find(|&cell| {
            calls(image, cell).contains(&inline)
                && markup_code(image, cell).is_some_and(|body| {
                    body.iter()
                        .any(|i| i.mnemonic() == Mnemonic::Lea && field(i, Register::RDI, CELL))
                })
        })?;
        Some(())
    }

    fn locate(image: &Image, host: usize, inline: usize) -> Result<Target, String> {
        let preview = functions_referencing(image, b"text-whole-markdown");
        let parser = choose(
            preview
                .into_iter()
                .flat_map(|entry| calls(image, entry))
                .flat_map(|cache| {
                    calls(image, cache)
                        .into_iter()
                        .filter_map(move |wrapper| parser(image, cache, wrapper))
                }),
            Survivors::Agree,
            Ok,
        )
        .named("native file Markdown parser and chat lowerer")?;
        // Chat bodies go through the one function that logs this refusal.
        let message = choose(
            functions_referencing(image, b"discord-markdown refused message content"),
            Survivors::One,
            Ok,
        )
        .named("native message Markdown parser")?;
        let trees = image.functions_in_file(b"discord-desktop-markup/src/chat/tree.rs");
        let (site, render) = choose(
            calls(image, host)
                .into_iter()
                .filter(|tree| trees.iter().any(|(entry, _)| entry == tree))
                .filter_map(|tree| hosted(image, tree, parser.locale)),
            Survivors::One,
            Ok,
        )
        .named("hosted rich block builder")?;
        if !users(image, inline).any(|entry| table_arm(image, entry, inline).is_some()) {
            return Err("native chat table dispatch and cell layout".into());
        }
        for (entry, count) in [
            (parser.parse, 3),
            (parser.lower, 4),
            (parser.drop_nodes, 1),
            (parser.drop_rich, 1),
            (render, 4),
            (message, 4),
        ] {
            arguments::forwards(image, entry, count).map_err(|err| err.describe("native Markdown table"))?;
        }
        Ok(Target {
            site,
            render,
            parser,
            message,
        })
    }

    // Both native owners use Phoenix's allocator. Their drop glue runs on
    // every return path, including when the table fails validation.
    struct Owned<T> {
        data: MaybeUninit<T>,
        release: usize,
    }

    impl<T> Drop for Owned<T> {
        fn drop(&mut self) {
            // SAFETY: owners are only constructed after the native sret
            // call completes, paired with the drop glue for that type.
            unsafe {
                let release: extern "C-unwind" fn(*mut T) = std::mem::transmute(self.release);
                release(self.data.as_mut_ptr());
            }
        }
    }

    unsafe fn table_matches(block: *const u8, source: &str, check: unsafe fn(*const u8, &str) -> bool) -> bool {
        // SAFETY: tag 6 is the validated table arm, followed by the three
        // vectors of alignment bytes, header cells and body rows.
        if unsafe { *block } != TABLE_BLOCK {
            return false;
        }
        let table = unsafe { &*block.add(8).cast::<Table>() };
        let columns = table.header.len;
        if !table.header.valid(super::MAX_COLUMNS)
            || !table.alignments.valid(super::MAX_COLUMNS)
            || table.alignments.len != columns
            || !table.body.valid(super::MAX_ROWS)
        {
            return false;
        }
        super::complete(source, columns, table.body.len, |row, col, text| {
            // SAFETY: complete verified the row count and column bound.
            let cells = if row == 0 {
                &table.header
            } else {
                unsafe { &*table.body.data.add(row - 1) }
            };
            if !cells.valid(columns) || cells.len != columns {
                return false;
            }
            unsafe { check(cells.data.add(col).cast(), text) }
        })
    }

    unsafe fn matches_blocks(rich: &Rich, rule: &super::Rule, lowered: bool) -> bool {
        if !rich.blocks.valid(super::MAX_BLOCKS) {
            return false;
        }
        super::sections(&rule.source, rich.blocks.len, |index, part, table| {
            // SAFETY: sections bounds the index by the initialized length.
            // Only the paragraph arm passes its payload to the inline builder.
            let block = unsafe { rich.blocks.data.add(index).cast::<u8>() };
            // Only selected tables draw from the preview. Other paragraphs
            // keep their own runs, action targets and selection metadata.
            let check = if table && rule.selected & (1 << index) != 0 {
                inline_text::matches_plain
            } else {
                inline_text::matches_borrowed
            };
            if table && lowered {
                return unsafe { table_matches(block, part, check) };
            }
            unsafe {
                *block == 0
                    && (check(block.add(8), part)
                        || table && part.contains("\\|") && check(block.add(8), &super::literal(part)))
            }
        })
    }

    impl Parser {
        // Parse the borrowed source and lower it with the live context's locale.
        // `accept` sees the parsed nodes before they are lowered.
        unsafe fn lowered(
            &self,
            source: &str,
            theme: *const u8,
            accept: impl FnOnce(&Nodes) -> bool,
        ) -> Option<Owned<Rich>> {
            // SAFETY: the preview wrapper passes its borrowed UTF-8 and a
            // fresh output vector. Keep the source alive through lowering.
            let mut data = MaybeUninit::<Nodes>::uninit();
            unsafe {
                let parse: extern "C-unwind" fn(*mut Nodes, *const u8, usize) -> *mut Nodes =
                    std::mem::transmute(self.parse);
                parse(data.as_mut_ptr(), source.as_ptr(), source.len());
            }
            let parsed = Owned {
                data,
                release: self.drop_nodes,
            };
            let nodes = unsafe { parsed.data.assume_init_ref() };
            if !accept(nodes) {
                return None;
            }
            type Locale = [MaybeUninit<u64>; 4];
            let mut locale = MaybeUninit::<Locale>::uninit();
            let mut data = MaybeUninit::<Rich>::uninit();
            // SAFETY: copy exactly the two locale fields passed by the
            // preview card. The contextual lowerer takes a private copy.
            unsafe {
                locale
                    .as_mut_ptr()
                    .copy_from_nonoverlapping(theme.add(self.locale).cast(), 1);
                let lower: extern "C-unwind" fn(*mut Rich, *const u8, usize, *mut Locale) -> *mut Rich =
                    std::mem::transmute(self.lower);
                lower(data.as_mut_ptr(), nodes.data.cast(), nodes.len, locale.as_mut_ptr());
            }
            Some(Owned {
                data,
                release: self.drop_rich,
            })
        }

        unsafe fn table(&self, rule: &super::Rule, theme: *const u8) -> Option<Owned<Rich>> {
            // SAFETY: the callers pass the borrowed source and live context.
            let rich = unsafe {
                self.lowered(&rule.source, theme, |nodes| {
                    nodes.valid(super::MAX_BLOCKS)
                        && super::sections(&rule.source, nodes.len, |index, _, table| {
                            // SAFETY: only read the discriminant of a live node.
                            (*nodes.data.add(index).cast::<u8>() == TABLE_NODE) == table
                        })
                })
            }?;
            unsafe { matches_blocks(rich.data.assume_init_ref(), rule, true) }.then_some(rich)
        }
    }

    // Result of the message parser: the lowered blocks, then a second vector
    // that stays empty in block mode and a trailing tag byte.
    #[repr(C)]
    struct Parsed {
        blocks: Vector<[MaybeUninit<u64>; BLOCK / 8]>,
        extra: [usize; 3],
        tag: u8,
    }

    impl Target {
        // Parse as a chat message would: block Markdown with the same default
        // rules as every other row, so spoilers stay covered and links and
        // mentions keep their runs. The options are read only, never retained.
        unsafe fn markdown(&self, source: &str, original: &Rich) -> Option<Owned<Rich>> {
            // Mode 2 selects block parsing, no flag bits restrict the rules.
            let mut options = [0u64; 10];
            let bytes = options.as_mut_ptr().cast::<u8>();
            // SAFETY: the options struct is 0x50 bytes, these are inside it.
            unsafe {
                bytes.add(MESSAGE_MODE).write(2);
                bytes.add(MESSAGE_KIND).write(2);
            }
            let mut parsed = MaybeUninit::<Parsed>::zeroed();
            // SAFETY: the sret slot is the 0x31-byte result; the source is
            // borrowed UTF-8 that outlives the lowered tree.
            let parsed = unsafe {
                let parse: extern "C-unwind" fn(*mut Parsed, *const u8, usize, *const u8) -> *mut Parsed =
                    std::mem::transmute(self.message);
                parse(parsed.as_mut_ptr(), source.as_ptr(), source.len(), bytes);
                parsed.assume_init()
            };
            let complete = parsed.extra[1] == 0
                && parsed.extra[2] == 0
                && parsed.blocks.len > 0
                && parsed.blocks.valid(super::MAX_BODY_BLOCKS);
            // Hand the blocks to the drop glue for a Rich so every path frees them.
            let rich = Owned {
                data: MaybeUninit::new(Rich {
                    blocks: parsed.blocks,
                    flags: original.flags,
                }),
                release: self.parser.drop_rich,
            };
            complete.then_some(rich)
        }
    }

    #[repr(C)]
    struct Context {
        message: u64,
        ordinal: MaybeUninit<usize>,
        theme: *const u8,
    }

    // Keep the registered bytes alive until after the temporary tree is
    // dropped, even if a native parser borrows part of its input.
    struct Replacement {
        rich: Owned<Rich>,
        rule: super::Rule,
    }

    impl Replacement {
        unsafe fn draw(&self, original: &Rich, draw: impl FnOnce(*const Rich) -> usize) -> usize {
            // SAFETY: both trees passed matches_blocks for the exact same
            // source. The single-table case can borrow the lowerer output.
            let lowered = unsafe { self.rich.data.assume_init_ref() };
            if lowered.blocks.len == 1 {
                return draw(lowered);
            }
            // Keep the original paragraphs and unselected tables, including
            // their runs and selection metadata. Neither native owner nor the
            // borrowed tree transfers any allocations.
            let blocks = unsafe { std::slice::from_raw_parts(lowered.blocks.data, lowered.blocks.len) };
            let mut borrowed = blocks.to_vec();
            for (index, block) in borrowed.iter_mut().enumerate() {
                // SAFETY: validation allowed only tables and paragraphs.
                // Both vectors remain alive until the renderer returns.
                if self.rule.selected & (1 << index) == 0 || unsafe { block.as_ptr().cast::<u8>().read() } == 0 {
                    *block = unsafe { *original.blocks.data.add(index) };
                }
            }
            draw(&Rich {
                blocks: Vector {
                    data: borrowed.as_ptr(),
                    len: borrowed.len(),
                    capacity: borrowed.capacity(),
                },
                flags: lowered.flags,
            })
        }
    }

    unsafe fn replacement(parser: &Parser, rich: &Rich, message: u64, theme: *const u8) -> Option<Replacement> {
        if theme.is_null() || !theme.cast::<u64>().is_aligned() {
            return None;
        }
        let channel = rendered_channel(message)?;
        let rule = extensions::markdown_table(channel, message)?;
        // SAFETY: the original tree is borrowed for the entire draw.
        if !state::matches_message_body(channel, message, |body| body == rule.source)
            || !unsafe { matches_blocks(rich, &rule, false) }
        {
            return None;
        }
        let rich = unsafe { parser.table(&rule, theme) }?;
        Some(Replacement { rich, rule })
    }

    // A plugin's registered source wins over a row's replacement text.
    fn body_rule(message: u64) -> Option<String> {
        if message == 0 {
            return None;
        }
        extensions::has_visible_slot(extensions::MARKDOWN_BODY)
            .then(|| rendered_channel(message).and_then(|channel| extensions::markdown_body(channel, message)))
            .flatten()
            .or_else(|| state::message_content_override(message).filter(|text| super::body_source(text)))
    }

    pub(in crate::plugin_api::message_decorations) unsafe fn during_timeline(
        rich: *const u8,
        message: u64,
        theme: *const u8,
        draw: impl FnOnce(*const u8) -> usize,
    ) -> usize {
        if let Some(source) = body_rule(message)
            && INSTALLED.load(std::sync::atomic::Ordering::Acquire)
            && let Some(target) = TARGET.get()
            && !theme.is_null()
            && theme.cast::<u64>().is_aligned()
            && let Some(rich) = unsafe { target.markdown(&source, &*rich.cast::<Rich>()) }
        {
            // The source stays alive until the renderer has returned.
            return draw(unsafe { rich.data.assume_init_ref() } as *const Rich as *const u8);
        }
        // The timeline chooses the appropriate native block builder itself
        // depending on leading and trailing content. Preserve both branches.
        if extensions::has_visible_slot(extensions::MARKDOWN_TABLE)
            && INSTALLED.load(std::sync::atomic::Ordering::Acquire)
            && let Some(target) = TARGET.get()
            && let Some(table) = unsafe { replacement(&target.parser, &*rich.cast::<Rich>(), message, theme) }
        {
            return unsafe { table.draw(&*rich.cast::<Rich>(), |mixed| draw(mixed.cast())) };
        }
        draw(rich)
    }

    extern "C-unwind" fn render(rich: *const Rich, context: *const Context, blocks: u8, tail: *mut usize) -> usize {
        let target = TARGET.get().expect("table renderer installed");
        // SAFETY: the located call borrows the rich blocks and context only
        // for tree construction. No cached message or user action is changed.
        unsafe {
            let original: extern "C-unwind" fn(*const Rich, *const Context, u8, *mut usize) -> usize =
                std::mem::transmute(target.render);
            if blocks == 0
                && extensions::has_visible_slot(extensions::MARKDOWN_TABLE)
                && let Some(table) = replacement(&target.parser, &*rich, (*context).message, (*context).theme)
            {
                return table.draw(&*rich, |mixed| original(mixed, context, 1, tail));
            }
            original(rich, context, blocks, tail)
        }
    }

    #[cfg(not(test))]
    pub(super) fn installed() -> bool {
        INSTALLED.load(std::sync::atomic::Ordering::Acquire) && inline_text::available()
    }

    pub(in crate::plugin_api::message_decorations) fn install(
        image: &Image,
        host: usize,
        inline: usize,
    ) -> Result<(), String> {
        let target = locate(image, host, inline)?;
        replace_direct_call(image, target.site, target.render, render as *const () as usize, || {
            TARGET.set(target).map_err(|_| "Markdown tables already initialized")
        })?;
        INSTALLED.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    #[test]
    fn native_markdown_table_uses_chat_dispatch_and_preview_parser() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (host, inline) = super::super::shortcuts::test_message_host(&image);
        let target = locate(&image, host, inline).expect("native Markdown table parser, layout and drop glue");
        assert_ne!(target.parser.drop_nodes, target.parser.drop_rich);
        assert_ne!(target.render, target.parser.lower);
        // Chat bodies use their own parser, not the file Markdown one.
        assert!(![target.parser.parse, target.parser.lower, target.render].contains(&target.message));
    }

    #[test]
    fn native_table_keeps_adjacent_links_bound_to_the_original_actions() {
        type Block = [MaybeUninit<u64>; BLOCK / 8];
        const TEXT: &str = "https://example.invalid/source";

        fn paragraph(text: &str, link: Option<&[u64; 3]>) -> Block {
            let mut block = [MaybeUninit::uninit(); BLOCK / 8];
            // Paragraph tag followed by Inline's text, runs and actions.
            let count = usize::from(link.is_some());
            let words = [
                0,
                text.len(),
                text.as_ptr() as usize,
                text.len(),
                0,
                0,
                0,
                count,
                link.map_or(0, |data| data.as_ptr() as usize),
                count,
            ];
            for (word, value) in block.iter_mut().zip(words) {
                word.write(value as u64);
            }
            block
        }
        fn vector<T>(data: &[T]) -> Vector<T> {
            Vector {
                capacity: data.len(),
                data: data.as_ptr(),
                len: data.len(),
            }
        }
        fn tree(data: &[Block]) -> Rich {
            Rich {
                blocks: vector(data),
                flags: MaybeUninit::uninit(),
            }
        }
        extern "C-unwind" fn borrowed(_: *mut Rich) {}
        let original = [0, TEXT.len() as u64, 123_456_789_012_345_678];
        let preview = [0, TEXT.len() as u64, 987_654_321_098_765_432];
        let raw = format!("A|B\n---|---\n1|{TEXT}");
        let mut blocks = [
            paragraph(TEXT, Some(&original)),
            paragraph(&raw, Some(&original)),
            [MaybeUninit::new(0); BLOCK / 8],
        ];
        let mut parsed = [
            paragraph(TEXT, Some(&preview)),
            [MaybeUninit::new(0); BLOCK / 8],
            [MaybeUninit::new(0); BLOCK / 8],
        ];
        let cell = |text: &str, link| -> Cell { paragraph(text, link)[1..].try_into().unwrap() };
        let header = [cell("A", None), cell("B", None)];
        let row = [cell("1", None), cell(TEXT, Some(&preview))];
        let rows = [vector(&row)];
        let mut rule = super::Rule {
            source: format!("{TEXT}\n\n{raw}"),
            selected: 1 << 2,
        };
        // SAFETY: both fixtures have complete Inline vectors and live
        // actions. The preview has a two-column table in its second slot.
        unsafe {
            parsed[1][0].write(TABLE_BLOCK.into());
            let table = parsed[1].as_mut_ptr().add(1).cast::<Table>();
            table.write(Table {
                alignments: vector(&[0, 0]),
                header: vector(&header),
                body: vector(&rows),
            });
            assert!(matches_blocks(&tree(&blocks[..2]), &rule, false));
            assert!(matches_blocks(&tree(&parsed[..2]), &rule, true));
            rule.selected = u16::MAX;
            assert!(!matches_blocks(&tree(&blocks[..2]), &rule, false));
            assert!(!matches_blocks(&tree(&parsed[..2]), &rule, true));
            rule.selected = 1 << 2;
            blocks[1][3].write(raw.len() as u64 - 1);
            assert!(!matches_blocks(&tree(&blocks[..2]), &rule, false));
            blocks[1][3].write(raw.len() as u64);
            (*table).header.len = 1;
            assert!(!matches_blocks(&tree(&parsed[..2]), &rule, true));
            (*table).header.len = 2;
            rule.source = format!("https://example.invalid/edited\n\n{raw}");
            assert!(!matches_blocks(&tree(&blocks[..2]), &rule, false));
            assert!(!matches_blocks(&tree(&parsed[..2]), &rule, true));
            rule.source = format!("{TEXT}\n\n{raw}x");
            assert!(!matches_blocks(&tree(&parsed[..2]), &rule, true));
            rule.source = format!("{TEXT}\n\n{raw}");
            blocks[0][8].write(0);
            assert!(!matches_blocks(&tree(&blocks[..2]), &rule, false));
            blocks[0] = paragraph(TEXT, Some(&original));
        }
        parsed[2][0].write(TABLE_BLOCK.into());
        rule.source.push_str("\n\nA|B\n---|---\n1|2");
        let replacement = Replacement {
            rich: Owned {
                data: MaybeUninit::new(tree(&parsed)),
                release: borrowed as *const () as usize,
            },
            rule,
        };
        // SAFETY: draw copies only block headers. The test consumes the
        // paragraph's action while the native owner is still alive.
        unsafe {
            replacement.draw(&tree(&blocks), |mixed| {
                let data = (*mixed).blocks.data;
                let link = (*data)[8].assume_init() as *const [u64; 3];
                assert!(std::ptr::eq(link, &original));
                assert_eq!((*link)[2], original[2]);
                assert_eq!((*data.add(1))[8].assume_init() as usize, original.as_ptr() as usize);
                assert_eq!((*data.add(2))[0].assume_init(), u64::from(TABLE_BLOCK));
                0
            });
            assert_eq!(parsed[0][8].assume_init() as usize, preview.as_ptr() as usize);
        }
    }

    #[test]
    fn native_table_borrows_original_paragraphs_and_releases_only_the_lowered_tree() {
        type Block = [MaybeUninit<u64>; BLOCK / 8];
        fn block(tag: u8, marker: u64) -> Block {
            let mut data = [MaybeUninit::uninit(); BLOCK / 8];
            data[0].write(tag.into());
            data[1].write(marker);
            data
        }
        fn tree(data: &[Block]) -> Rich {
            Rich {
                blocks: Vector {
                    capacity: data.len(),
                    data: data.as_ptr(),
                    len: data.len(),
                },
                flags: MaybeUninit::uninit(),
            }
        }
        fn markers(rich: &Rich) -> [u64; 3] {
            assert_eq!(rich.blocks.len, 3);
            // SAFETY: every block in this fixture initializes its marker.
            std::array::from_fn(|index| unsafe { (*rich.blocks.data.add(index))[1].assume_init() })
        }
        static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        extern "C-unwind" fn release(data: *mut Rich) {
            // SAFETY: Owned passes the initialized test tree back unchanged.
            assert_eq!(markers(unsafe { &*data }), [4, 5, 6]);
            RELEASED.store(true, std::sync::atomic::Ordering::Release);
        }

        let original = [block(0, 1), block(0, 2), block(0, 3)];
        let parsed = [block(0, 4), block(TABLE_BLOCK, 5), block(TABLE_BLOCK, 6)];
        let mut replacement = Replacement {
            rich: Owned {
                data: MaybeUninit::new(tree(&parsed)),
                release: release as *const () as usize,
            },
            rule: super::Rule {
                source: String::new(),
                selected: 1 << 1,
            },
        };
        // SAFETY: the original and parsed fixture have identical section boundaries.
        let result = unsafe {
            replacement.draw(&tree(&original), |rich| {
                assert_eq!(markers(&*rich), [1, 5, 3]);
                42
            })
        };
        assert_eq!(result, 42);
        replacement.rule.selected = 1 << 2;
        // SAFETY: both trees are still borrowed, with unchanged native owners.
        unsafe {
            replacement.draw(&tree(&original), |rich| {
                assert_eq!(markers(&*rich), [1, 2, 6]);
                0
            });
        }
        replacement.rule.selected = u16::MAX;
        unsafe {
            replacement.draw(&tree(&original), |rich| {
                assert_eq!(markers(&*rich), [1, 5, 6]);
                0
            });
        }
        assert_eq!(markers(&tree(&original)), [1, 2, 3]);
        assert!(!RELEASED.load(std::sync::atomic::Ordering::Acquire));
        drop(replacement);
        assert!(RELEASED.load(std::sync::atomic::Ordering::Acquire));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "| Name | Value |\n| :--- | ---: |\n| 🦊 | مرحبا |";

    #[test]
    fn native_table_must_account_for_each_cell_and_all_source_lines() {
        assert!(candidate(SOURCE));
        let cells = [["Name", "Value"], ["🦊", "مرحبا"]];
        assert!(complete(SOURCE, 2, 1, |r, c, text| cells[r][c] == text));
        assert!(!complete(SOURCE, 2, 1, |r, c, text| r == 0 || c == 0 || text == "مرحب"));
        assert!(!complete(SOURCE, 1, 1, |_, _, _| true));
        assert!(!complete(SOURCE, 2, 0, |_, _, _| true));
        assert!(!complete(SOURCE, 2, 2, |_, _, _| true));
    }

    #[test]
    fn native_table_escapes_preserve_exact_cell_text_and_never_join_spoilers() {
        let rows = "| 🦊\\|A | B |\n| :---: | ---: |\n| x\\|y | مرحبا\\| |";
        let cells = [["🦊|A", "B"], ["x|y", "مرحبا|"]];
        assert!(candidate(rows));
        assert!(complete(rows, 2, 1, |r, c, text| cells[r][c] == text));
        assert!(!complete(rows, 2, 1, |_, _, text| !text.contains('|')));
        assert_eq!(literal(rows), "| 🦊|A | B |\n| :---: | ---: |\n| x|y | مرحبا| |");
        assert_eq!(fields("x|end\\|").collect::<Vec<_>>(), ["x", "end\\|"]);
        for change in ["x||y", "x\\||hidden||y", "x\\\\|y", "x\\_y", "x\\", "x|y"] {
            assert!(!candidate(&rows.replace("x\\|y", change)));
        }
        for cell in ["--", ":--:", "---::", ":---:x", ":-:-:", "- - -", "", ":::"] {
            assert!(!candidate(&rows.replace(":---:", cell)));
        }
    }

    #[test]
    fn native_table_start_lines_must_name_distinct_complete_headers() {
        use serde_json::json;

        let source = format!("First\n🦊\n\n{SOURCE}\n\nMiddle\n\n{SOURCE}");
        let selected = |lines| selection(&source, Some(&lines));
        assert_eq!(selection(&source, None), Some(u16::MAX));
        assert_eq!(selected(json!([3])), Some(1 << 1));
        assert_eq!(selected(json!([9])), Some(1 << 3));
        assert_eq!(selected(json!([9, 3])), Some(1 << 1 | 1 << 3));
        for bad in [
            json!(null),
            json!([]),
            json!("3"),
            json!([3.5]),
            json!([3, 3]),
            json!([0]),
            json!([4]),
            json!([5]),
            json!([7]),
            json!([-1]),
            json!([3, 100000]),
        ] {
            assert_eq!(selected(bad), None);
        }
        let boundary = format!("{}{SOURCE}", "Before\n\n".repeat(MAX_BLOCKS - 1));
        assert_eq!(selection(&boundary, Some(&json!([30]))), Some(1 << 15));
    }

    #[test]
    fn native_table_requires_the_same_plain_paragraphs_in_order() {
        let source = format!("Before\n\n{SOURCE}\n\nAfter\n\n{SOURCE}");
        assert!(candidate(&source));
        let parts = [("Before", false), (SOURCE, true), ("After", false), (SOURCE, true)];
        let exact = |i: usize, text: &str, table: bool| parts[i] == (text, table);
        assert!(sections(&source, 4, exact));
        assert!(!sections(&source, 3, exact));
        assert!(!sections(&source, 5, exact));
        assert!(!sections(&source.replace("After", "Edited"), 4, exact));
        assert!(!sections(&source, 4, |i, text, table| exact(3 - i, text, table)));
        assert!(candidate(&format!("{SOURCE}\n\n{SOURCE}")));
        assert!(!candidate(&format!("{}{SOURCE}", "Before\n\n".repeat(MAX_BLOCKS))));
        let empty = "| Left | Right |\n| --- | --- |\n| x | |";
        assert!(candidate(empty));
        assert!(complete(empty, 2, 1, |r, c, cell| cell.is_empty() == (r == 1 && c == 1)));
        assert!(!complete(&empty.replace("| x | |", "| x |"), 2, 1, |_, _, _| true));
    }

    #[test]
    fn merged_hidden_and_oversized_sources_stay_in_the_original_message() {
        for source in [
            format!("before\n{SOURCE}"),
            format!("{SOURCE}\nafter"),
            format!("{SOURCE}\n\n\n{SOURCE}"),
            format!("{SOURCE}\n\n"),
            format!("Before\n\n{SOURCE}\n\n||hidden||"),
            "Before\n\nAfter".to_owned(),
            format!("{SOURCE}\n\n{SOURCE}{}", "\nx|y".repeat(MAX_ROWS - 1)),
            format!("```\n{SOURCE}\n```"),
            SOURCE.replace("Name", "<@123456789012345670>"),
            SOURCE.replace("Value", "||spoiler||"),
            SOURCE.replace("🦊", &"a".repeat(MAX_SOURCE)),
            format!("{SOURCE}{}", "\nx|y".repeat(MAX_ROWS)),
        ] {
            assert!(!candidate(&source));
        }
    }
}
