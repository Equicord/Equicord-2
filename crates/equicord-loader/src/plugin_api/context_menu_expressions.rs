//! The Mana emoji and sticker pickers have distinct actions but construct
//! the same Leyline rows. Their Favorite action keeps the selection even
//! with Developer Mode off. Never infer the selection from translated text.

use super::*;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    Emoji,
    Sticker,
}

#[derive(Clone, Copy)]
struct Route {
    open: usize,
    click: usize,
    key: usize,
    captured: usize,
    copy_offset: Option<usize>,
}

struct Routes {
    emoji: Route,
    sticker: Route,
}

fn code(image: &Image, entry: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(entry)?;
    Some(
        Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn local(ins: &Instruction) -> Option<usize> {
    (ins.memory_base() == Register::RBP && ins.memory_index() == Register::None)
        .then_some(ins.memory_displacement64() as usize)
}

// A Vec or String moves as one word plus one 16-byte copy. The word
// following the two pointers may be loaded before or after the LEA.
fn moves_three(ins: &[Instruction], base: Register, source: usize) -> bool {
    let [last, dst, write, pair, save] = ins else {
        return false;
    };
    last.mnemonic() == Mnemonic::Mov
        && local(last) == source.checked_add(16)
        && dst.mnemonic() == Mnemonic::Lea
        && dst.op0_register() == base
        && local(dst).is_some()
        && write.mnemonic() == Mnemonic::Mov
        && write.memory_base() == base
        && write.memory_displacement64() == 16
        && write.op1_register() == last.op0_register()
        && pair.mnemonic() == Mnemonic::Movups
        && local(pair) == Some(source)
        && save.mnemonic() == Mnemonic::Movaps
        && save.memory_base() == base
        && save.memory_displacement64() == 0
        && save.op1_register() == pair.op0_register()
}

// Verify that the native rows are the first field of the action menu's
// third argument. Both pickers move the result straight into that bundle.
fn packs_rows(image: &Image, opener: usize, rows: usize) -> Option<()> {
    let site = image.only_caller(opener)?;
    let body = code(image, site)?;
    let end = body.iter().position(|i| i.ip() as usize == site)?;
    let start = body[..end]
        .iter()
        .rposition(|i| gpui::call_target(image, i) == Some(rows))?;
    let out = body[..start]
        .iter()
        .rev()
        .take(3)
        .find(|op| op.mnemonic() == Mnemonic::Lea && op.op0_register() == Register::RCX)?;
    let src = local(out)?;
    body[start..end]
        .windows(5)
        .any(|part| moves_three(part, Register::R8, src))
        .then_some(())
}

fn handler(image: &Image, table: usize) -> Option<(usize, usize)> {
    let size = image.read_uint(table + 8, 8)?;
    let click = image.slot(table + 32, Slots::InCode)?;
    if image.read_uint(table + 16, 8)? != 8 || image.slot(table + 40, Slots::InCode)? != click {
        return None;
    }
    let body = code(image, click)?;
    // The action borrows the clicked SharedString (argument 1), matches
    // the stable IDs and reads it again in the favorite/unfavorite branch.
    let first = body.iter().position(|i| i.is_call_near())?;
    let accessor = body[first].near_branch_target();
    let arg = body.get(first.checked_sub(1)?)?;
    if arg.mnemonic() != Mnemonic::Mov
        || arg.op0_register() != Register::RCX
        || arg.op1_register() != Register::RDX
        || !body[first + 1..]
            .iter()
            .any(|i| i.is_call_near() && i.near_branch_target() == accessor)
        || !body
            .iter()
            .any(|i| i.op1_kind() == OpKind::Immediate64 && i.immediate64() == u64::from_le_bytes(*b"favorite"))
    {
        return None;
    }
    Some((click, size))
}

// The developer Copy ID action clones the custom ID and its optional
// markdown together. The separate plain Copy action holds Unicode text.
// Require both custom fields to move from the same distance relative to
// Favorite in the opener and callback.
fn copy_offset(image: &Image, click: usize, body: &[Instruction], key: usize, available: usize) -> Option<usize> {
    let handler = code(image, click)?;
    let marker = handler.windows(3).position(|part| {
        part[0].op1_kind() == OpKind::Immediate64
            && part[0].immediate64() == u64::from_le_bytes(*b"devmode-")
            && part[2].op1_kind() == OpKind::Immediate64
            && part[2].immediate64() == u64::from_le_bytes(*b"-copy-id")
    })?;
    let branch = handler[marker + 3..]
        .iter()
        .take(4)
        .find(|i| i.mnemonic() == Mnemonic::Je)?
        .near_branch_target();
    let mut clones = handler.iter().filter(|i| i.ip() >= branch && i.is_call_near());
    let first = clones.next()?;
    let second = clones.next()?;
    if first.near_branch_target() != second.near_branch_target() {
        return None;
    }
    let mut id = None;
    let (_, end) = image.function_bounds(click)?;
    let offset = flow::walk(image, click, end, |op, state| {
        if (op.at == first.ip() as usize || op.at == second.ip() as usize)
            && matches!(state.argument(0), Value::Stack(_))
            && let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.argument(1)
        {
            if op.at == first.ip() as usize {
                id = Some(offset);
            } else if let Some(start) = id
                && offset == start + size_of::<String>() as i64
            {
                return ControlFlow::Break(start);
            }
        }
        ControlFlow::Continue(())
    })?;
    let offset = usize::try_from(offset).ok()?;
    if offset < size_of::<String>()
        || !offset.is_multiple_of(align_of::<String>())
        || offset.checked_add(size_of::<[String; 2]>())? > available
    {
        return None;
    }
    body.windows(6)
        .any(|part| {
            part.as_chunks::<2>().0.iter().enumerate().all(|(index, pair)| {
                let at = offset + index * 16;
                pair[0].mnemonic() == Mnemonic::Movups
                    && local(&pair[0]) == Some(key + at)
                    && pair[1].mnemonic() == Mnemonic::Movaps
                    && pair[1].memory_base() == Register::RCX
                    && pair[1].memory_displacement64() == at as u64
                    && pair[1].op1_register() == pair[0].op0_register()
            })
        })
        .then_some(offset)
}

fn selection(image: &Image, body: &[Instruction], open: usize, click: usize, size: usize) -> Option<(Subject, Route)> {
    // The opener copies its by-value argument to the stack for ownership
    // transfer into the action closure. Follow that copy, not a GUI label.
    let r = body
        .iter()
        .take(20)
        .find(|op| op.mnemonic() == Mnemonic::Mov && op.op1_register() == Register::R8)?
        .op0_register();
    let mut copies = body.windows(4).filter_map(|part| {
        let [out, bytes, from, call] = part else { return None };
        if out.mnemonic() != Mnemonic::Lea
            || out.op0_register() != Register::RCX
            || bytes.mnemonic() != Mnemonic::Mov
            || bytes.op0_register() != Register::R8D
            || bytes.op1_kind() != OpKind::Immediate32
            || from.mnemonic() != Mnemonic::Mov
            || from.op0_register() != Register::RDX
            || from.op1_register() != r
            || !call.is_call_near()
        {
            return None;
        }
        Some((call.near_branch_target(), local(out)?, bytes.immediate32() as usize))
    });
    let (copy, _, len) = copies.next()?;
    let (second, packed, bytes) = copies.next()?;
    if copy != second || bytes != len {
        return None;
    }
    let key = size_of::<RawVecMenuEntry>();
    if size >= size_of::<String>()
        && key + size_of::<String>() <= len
        && body
            .windows(5)
            .any(|part| moves_three(part, Register::RCX, packed + key))
    {
        return Some((
            Subject::Emoji,
            Route {
                open,
                click,
                key,
                captured: 0,
                copy_offset: copy_offset(image, click, body, packed + key, size.min(len - key)),
            },
        ));
    }
    // The sticker opener borrows the selected snowflake, dereferences it
    // and stores it as the last word of the Favorite action closure.
    let mut matches = body.windows(8).filter_map(|part| {
        let [ptr, _, dest, _, _, _, load, write] = part else {
            return None;
        };
        let key = local(ptr)?.checked_sub(packed)?;
        let captured = size.checked_sub(size_of::<u64>())?;
        if key < size_of::<RawVecMenuEntry>()
            || key.checked_add(size_of::<usize>())? > len
            || ptr.mnemonic() != Mnemonic::Mov
            || dest.mnemonic() != Mnemonic::Lea
            || dest.op0_register() != Register::RCX
            || load.mnemonic() != Mnemonic::Mov
            || load.memory_base() != ptr.op0_register()
            || load.memory_displacement64() != 0
            || write.mnemonic() != Mnemonic::Mov
            || write.memory_base() != Register::RCX
            || write.memory_displacement64() != captured as u64
            || write.op1_register() != load.op0_register()
        {
            return None;
        }
        Some((
            Subject::Sticker,
            Route {
                open,
                click,
                key,
                captured,
                copy_offset: None,
            },
        ))
    });
    matches.next().filter(|_| matches.next().is_none())
}

fn route(image: &Image, open: usize, rows: usize) -> Option<(Subject, Route)> {
    packs_rows(image, open, rows)?;
    let body = code(image, open)?;
    let mut routes = body.iter().enumerate().filter_map(|(index, op)| {
        if op.mnemonic() != Mnemonic::Lea || !op.is_ip_rel_memory_operand() {
            return None;
        }
        let (click, size) = handler(image, op.ip_rel_memory_address() as usize)?;
        selection(image, &body[..index], open, click, size)
    });
    routes.next().filter(|_| routes.next().is_none())
}

fn locate(image: &Image, leyline: &Leyline, header: &Header) -> Result<Routes, String> {
    let emoji = functions_referencing(image, b"COPY_EMOJI_IMAGE_LINK");
    let sticker = functions_referencing(image, b"COPY_STICKER_IMAGE_LINK");
    let mut builders = emoji.intersection(&sticker).copied().filter(|&entry| {
        let calls = image.branches_of(entry, Callees::CALLS);
        calls.iter().any(|&(_, target)| target == header.row_new)
            && header.size == leyline.size
            && grow_one_x86(image, calls.into_iter()) == Some((leyline.grow, leyline.size))
    });
    let rows = builders
        .next()
        .filter(|_| builders.next().is_none())
        .ok_or("picker rows not unique")?;
    let mut emoji = None;
    let mut sticker = None;
    for open in functions_referencing(image, b"EXPRESSION_PICKER_ACTIONS_MENU_LABEL") {
        let Some((kind, route)) = route(image, open, rows) else {
            continue;
        };
        arguments::forwards(image, route.open, 3).map_err(|e| e.describe("picker menu opener"))?;
        arguments::forwards(image, route.click, 3).map_err(|e| e.describe("picker menu action"))?;
        let destination = match kind {
            Subject::Emoji => &mut emoji,
            Subject::Sticker => &mut sticker,
        };
        if destination.replace(route).is_some() {
            return Err(format!("{kind:?} menu ambiguous"));
        }
    }
    Ok(Routes {
        emoji: emoji.ok_or("emoji picker action or target missing")?,
        sticker: sticker.ok_or("sticker picker action or target missing")?,
    })
}

static ROUTES: std::sync::OnceLock<Routes> = std::sync::OnceLock::new();
static EMOJI_OPEN: AtomicUsize = AtomicUsize::new(0);
static EMOJI_CLICK: AtomicUsize = AtomicUsize::new(0);
static STICKER_OPEN: AtomicUsize = AtomicUsize::new(0);
static STICKER_CLICK: AtomicUsize = AtomicUsize::new(0);

fn emoji_metadata(markup: &str, id: &str) -> Option<(String, bool)> {
    let text = markup.strip_prefix('<')?.strip_suffix('>')?;
    let (flag, rest) = text.split_once(':')?;
    let (name, raw) = rest.split_once(':')?;
    if raw != id
        || !matches!(flag, "" | "a")
        || !(1..=32).contains(&name.len())
        || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    Some((name.to_owned(), flag == "a"))
}

impl Subject {
    fn route(self) -> Option<Route> {
        let routes = ROUTES.get()?;
        Some(match self {
            Self::Emoji => routes.emoji,
            Self::Sticker => routes.sticker,
        })
    }

    unsafe fn details(self, key: *const u8, captured: bool, copy_offset: Option<usize>) -> Option<MenuDetails> {
        if key.is_null() {
            return None;
        }
        let mut emoji = None;
        let subject = match self {
            Self::Emoji => {
                // SAFETY: the opener and the click closure own the same
                // Favorite key String. Unicode names are not snowflakes.
                let raw = unsafe { read_string(key.cast::<usize>().add(1), 20)? };
                let id = raw.parse::<u64>().ok()?;
                if id.to_string() != raw {
                    return None;
                }
                if let Some(offset) = copy_offset {
                    // SAFETY: Copy ID owns a pair with this same relative
                    // layout in the opener and click capture. Its optional
                    // markup is initialized only when an ID is present.
                    let copied = unsafe { key.add(offset).cast::<usize>().add(1) };
                    if unsafe { read_string(copied, 20) }.as_deref() == Some(raw.as_str()) {
                        emoji = unsafe { read_string(copied.byte_add(size_of::<String>()), 64) }
                            .and_then(|markup| emoji_metadata(&markup, &raw));
                    }
                }
                ("emojiId", id)
            }
            Self::Sticker => {
                // SAFETY: the click closure holds a copy of the opener's
                // borrowed snowflake. Neither address escapes this call.
                let id = if captured {
                    unsafe { key.cast::<u64>().read_unaligned() }
                } else {
                    let value = unsafe { key.cast::<*const u64>().read_unaligned() };
                    if !crate::utils::sys::is_plausible_ptr(value as usize) {
                        return None;
                    }
                    unsafe { value.read_unaligned() }
                };
                ("stickerId", id)
            }
        };
        extensions::is_snowflake(subject.1).then_some(MenuDetails {
            subject: Some(subject),
            emoji,
            ..MenuDetails::default()
        })
    }
}

extern "C-unwind" fn open<const STICKER: bool>(out: usize, app: usize, bundle: *mut u8) -> usize {
    let (kind, trampoline) = if STICKER {
        (Subject::Sticker, &STICKER_OPEN)
    } else {
        (Subject::Emoji, &EMOJI_OPEN)
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (Some(layout), Some(leyline)) = (kind.route(), LEYLINE.get()) else {
            return;
        };
        if bundle.is_null() {
            return;
        }
        // SAFETY: packs_rows verified the owned Vec at the beginning of
        // this argument. The opener has not moved it to the menu yet.
        let rows = unsafe { &*bundle.cast::<RawVecMenuEntry>() };
        if rows.ptr.is_null() || rows.len > rows.cap || rows.len > 128 {
            return;
        }
        // SAFETY: selection verified the field copied into the matching
        // action closure, independently of the developer-only Copy ID row.
        let Some(details) = (unsafe { kind.details(bundle.add(layout.key), false, layout.copy_offset) }) else {
            return;
        };
        // SAFETY: the picker uses the verified Leyline row type and grow_one.
        unsafe { leyline_menu::append(leyline, bundle as usize, leyline_menu::Menu::Expression, details) };
    }));
    // SAFETY: both openers consume these three arguments, forwarding
    // ownership of all rows to the original picker.
    let original: extern "C-unwind" fn(usize, usize, *mut u8) -> usize =
        unsafe { std::mem::transmute(trampoline.load(Ordering::Acquire)) };
    original(out, app, bundle)
}

extern "C-unwind" fn click<const STICKER: bool>(closure: *const u8, row: *const u8, cx: usize) {
    let (kind, trampoline) = if STICKER {
        (Subject::Sticker, &STICKER_CLICK)
    } else {
        (Subject::Emoji, &EMOJI_CLICK)
    };
    let handled = catch_unwind(AssertUnwindSafe(|| {
        if row.is_null() || closure.is_null() {
            return false;
        }
        // SAFETY: both action vtables receive the clicked SharedString by reference.
        let Some(id) = (unsafe { read_shared_string(row) }) else {
            return false;
        };
        if !id.starts_with(LEYLINE_ID_PREFIX) {
            return false;
        }
        if let Some(route) = kind.route()
            // SAFETY: the action owns the field until the callback returns.
            && let Some(details) = unsafe { kind.details(closure.add(route.captured), true, route.copy_offset) }
            && snapshotted_menu_context().1 == details
        {
            click_leyline(&id, || {});
        }
        true
    }));
    if matches!(handled, Ok(true)) {
        return;
    }
    // SAFETY: stock actions retain the native callback and its three arguments.
    let original: extern "C-unwind" fn(*const u8, *const u8, usize) =
        unsafe { std::mem::transmute(trampoline.load(Ordering::Acquire)) };
    original(closure, row, cx);
}

pub(super) fn install(image: &Image) -> Result<usize, String> {
    let rows = LEYLINE.get().ok_or("Leyline picker rows unavailable")?;
    let header = HEADER.get().ok_or("picker row constructor unavailable")?;
    let routes = locate(image, rows, header)?;
    let Routes { emoji, sticker } = routes;
    ROUTES.set(routes).map_err(|_| "picker menus already installed")?;
    // SAFETY: all four call signatures and closure keys were checked. The
    // click handlers must be ready before either menu can add a row.
    unsafe {
        Hook::install_all(&[
            (emoji.click, click::<false> as *const () as usize, &EMOJI_CLICK),
            (sticker.click, click::<true> as *const () as usize, &STICKER_CLICK),
            (emoji.open, open::<false> as *const () as usize, &EMOJI_OPEN),
            (sticker.open, open::<true> as *const () as usize, &STICKER_OPEN),
        ])
    }
    .map_err(|(_, error)| error)?;
    Ok(emoji.open)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expression_picker_menu_selects_real_favorite_keys_even_without_copy_id() {
        let target = 1_200_000_000_000_000_001u64;
        let emoji = |key: &str| {
            let key = String::from(key);
            let raw = [key.capacity(), key.as_ptr() as usize, key.len()];
            // SAFETY: the string's backing bytes live through both reads.
            unsafe { Subject::Emoji.details(raw.as_ptr().cast(), false, None) }
        };
        let expected = emoji(&target.to_string()).unwrap();
        assert_eq!(expected.subject, Some(("emojiId", target)));
        assert!(emoji("😀").is_none());
        assert!(emoji(":example:").is_none());
        assert!(emoji("01200000000000000001").is_none());
        assert!(emoji("42").is_none());
        let pointer = &target as *const u64;
        // SAFETY: target and its borrowed pointer remain live in this test.
        let opened = unsafe { Subject::Sticker.details((&raw const pointer).cast(), false, None) }.unwrap();
        let clicked = unsafe { Subject::Sticker.details(pointer.cast(), true, None) }.unwrap();
        assert_eq!(opened.subject, Some(("stickerId", target)));
        assert!(opened == clicked);
        assert!(expected != clicked);
        let changed = target + 1;
        // SAFETY: the callback owns its own ID value.
        let stale = unsafe { Subject::Sticker.details((&raw const changed).cast(), true, None) }.unwrap();
        assert!(opened != stale);
    }

    #[test]
    fn expression_picker_menu_only_publishes_metadata_for_the_same_custom_emoji() {
        let id = "1200000000000000001";
        let capture = |copied: &str, markup: &str| {
            // read_string accepts aligned owned String buffers. A borrowed
            // string literal can start at any byte in the test image.
            let id = String::from(id);
            let copied = String::from(copied);
            let markup = String::from(markup);
            let raw = [
                id.capacity(),
                id.as_ptr() as usize,
                id.len(),
                usize::MAX,
                0,
                0,
                copied.capacity(),
                copied.as_ptr() as usize,
                copied.len(),
                markup.capacity(),
                markup.as_ptr() as usize,
                markup.len(),
            ];
            // SAFETY: all string fields stay live for this synchronous read.
            unsafe { Subject::Emoji.details(raw.as_ptr().cast(), true, Some(size_of::<[String; 2]>())) }.unwrap()
        };
        let animated = capture(id, "<a:wave_2:1200000000000000001>");
        let mut payload = json!({});
        animated.add_to(&mut payload);
        assert_eq!(payload, json!({"emojiId":id,"emojiName":"wave_2","emojiAnimated":true}));
        let plain = capture(id, "<:wave_2:1200000000000000001>");
        assert_eq!(plain.emoji, Some(("wave_2".into(), false)));
        assert!(animated != plain);
        assert!(
            capture("1200000000000000002", "<a:wave_2:1200000000000000001>")
                .emoji
                .is_none()
        );
        assert!(capture("", "<a:wave_2:1200000000000000001>").emoji.is_none());
        for invalid in [
            "<a:wave_2:1200000000000000002>",
            "<:two words:1200000000000000001>",
            "<@1200000000000000001>",
            ":wave_2:",
        ] {
            let mut payload = json!({});
            capture(id, invalid).add_to(&mut payload);
            assert_eq!(payload, json!({"emojiId":id}));
        }
    }

    #[test]
    fn expression_picker_menu_locates_both_openers_and_their_actions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let builders = locate_builders(&image);
        let (_, _, size) = locate_rows_x86(&image, builders[0].1.clone().unwrap()).unwrap();
        let leyline = locate_leyline_x86(&image, builders[4].1.clone().unwrap(), size).unwrap();
        let header = locate_header(&image).unwrap();
        let routes = locate(&image, &leyline, &header).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "expression_context");
        pins.pin(
            "emoji.copy_offset",
            crate::utils::pins::Offset(routes.emoji.copy_offset.expect("selected custom emoji Copy field")),
        );
        assert!(routes.sticker.copy_offset.is_none());
        for (name, route) in [("emoji", routes.emoji), ("sticker", routes.sticker)] {
            pins.address(&format!("{name}.open"), route.open);
            pins.address(&format!("{name}.click"), route.click);
            pins.pin(&format!("{name}.key_offset"), crate::utils::pins::Offset(route.key));
            pins.pin(
                &format!("{name}.captured_offset"),
                crate::utils::pins::Offset(route.captured),
            );
        }
    }
}
