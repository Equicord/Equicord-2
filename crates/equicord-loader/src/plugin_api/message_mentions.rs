//! Color the native rich span when Phoenix attaches a user mention action.
//! The markup tree already owns the text, selection, hit testing and action.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use crate::components::{gpui::Gpui, plugin_modal::hex_to_hsla, theme_engine};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Survivors, choose};

use super::{direct_call as direct, markup_code as code};

const WORD: usize = size_of::<usize>();
const USER: &[u8] = b"user mention";

#[repr(C)]
#[derive(Clone, Copy)]
struct Foreground {
    present: u32,
    hsla: [f32; 4],
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) struct TextStyle {
    pub wrapper: usize,
    pub builder: usize,
    pub foreground: usize,
    pub background: usize,
    span_color: usize,
}

#[derive(Debug, PartialEq)]
struct Mention {
    site: usize,
    setter: usize,
    span: usize,
    kind: usize,
    style: TextStyle,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UserAction {
    kind: usize,
    user: u64,
}

fn stack(ins: &Instruction) -> Option<usize> {
    (ins.memory_base() == Register::RBP && ins.memory_index() == Register::None)
        .then_some(ins.memory_displacement64() as usize)
}

fn argument(ins: &Instruction, reg: Register) -> Option<usize> {
    (ins.code() == Code::Lea_r64_m && ins.op0_register() == reg)
        .then(|| stack(ins))
        .flatten()
}

// The text constructor moves the two Option<Hsla> fields (foreground and
// background) separately. Follow the first 16 + 4 byte copy into its result.
fn copied_color(code: &[Instruction], source: usize) -> Option<usize> {
    code.windows(4).find_map(|part| {
        let [load, put, tail, last] = part else { return None };
        let destination = put.memory_displacement64() as usize;
        (load.mnemonic() == Mnemonic::Movups
            && load.op1_kind() == OpKind::Memory
            && load.memory_displacement64() as usize == source
            && put.mnemonic() == Mnemonic::Movups
            && put.op0_kind() == OpKind::Memory
            && put.op1_register() == load.op0_register()
            && tail.code() == Code::Mov_r32_rm32
            && tail.memory_base() == load.memory_base()
            && tail.memory_displacement64() == load.memory_displacement64().wrapping_add(16)
            && last.code() == Code::Mov_rm32_r32
            && last.op1_register() == tail.op0_register()
            && last.memory_base() == put.memory_base()
            && last.memory_displacement64() == put.memory_displacement64().wrapping_add(16))
        .then_some(destination)
    })
}

fn span_foreground(image: &Image, wrapper: usize, color: usize) -> Option<usize> {
    let wrap = code(image, wrapper)?;
    // Phoenix appends the style to the string, then moves the pair into a rich span.
    let copy = wrap
        .iter()
        .position(|i| i.has_rep_prefix() && i.mnemonic() == Mnemonic::Movsd)?;
    let style = wrap[..copy].iter().rev().find_map(|i| argument(i, Register::RDI))?;
    let pair = argument(wrap.get(copy + 1)?, Register::RDX)?;
    let constructor = direct(wrap.get(copy + 3)?)?;
    let source = style.checked_sub(pair)?.checked_add(color)?;
    let init = code(image, constructor)?;
    let foreground = copied_color(&init, source)?;
    let background = copied_color(&init, source.checked_add(size_of::<Foreground>())?)?;
    (foreground.checked_add(size_of::<Foreground>())? == background).then_some(foreground)
}

// The inline style builder calls the native mention foreground resolver. On
// return the tree may promote an inherited color to an explicit Option<Hsla>.
pub(super) fn locate_style(image: &Image, tree: &[Instruction]) -> Result<TextStyle, String> {
    let (_, _, layout) = theme_engine::locate_palette_mix(image)?;
    let names = theme_engine::locate_token_names(image, layout.color_count())?;
    let token = names
        .iter()
        .position(|s| s == "mention-foreground")
        .ok_or("mention foreground token")?;
    let reads_token = |callee| {
        code(image, callee).is_some_and(|body| {
            body.iter().any(|i| {
                i.code() == Code::Mov_r32_rm32
                    && i.op0_register() == Register::EDX
                    && i.memory_index() == Register::None
                    && i.memory_displacement64() as usize == token * size_of::<u32>()
            })
        })
    };
    let mut candidates = Vec::new();
    for (index, call) in tree.iter().enumerate() {
        let Some(builder) = direct(call) else { continue };
        let [_, _, _, test, _, set, ..] = &tree[index + 1..] else {
            continue;
        };
        if test.code() != Code::Cmp_rm32_imm8
            || test.immediate8() != 0
            || set.code() != Code::Mov_rm32_imm32
            || set.immediate32() != 1
            || stack(test) != stack(set)
        {
            continue;
        }
        let Some(style) = tree[..index]
            .iter()
            .rev()
            .take(6)
            .find_map(|i| argument(i, Register::RCX))
        else {
            continue;
        };
        let Some(color) = stack(test).and_then(|slot| slot.checked_sub(style)) else {
            continue;
        };
        if !image.callees(builder, Callees::DIRECT).into_iter().any(reads_token) {
            continue;
        }
        let wrappers = tree.windows(2).filter_map(|p| {
            (argument(&p[0], Register::R8) == Some(style))
                .then(|| direct(&p[1]))
                .flatten()
        });
        for wrapper in wrappers.collect::<std::collections::BTreeSet<_>>() {
            if let Some(span_color) = span_foreground(image, wrapper, color) {
                candidates.push(TextStyle {
                    wrapper,
                    builder,
                    foreground: color,
                    background: color + size_of::<Foreground>(),
                    span_color,
                });
            }
        }
    }
    choose(candidates, Survivors::Agree, Ok).named("native rich span foreground")
}

fn user_label(image: &Image, i: &Instruction) -> bool {
    if i.code() != Code::Lea_r64_m || !i.is_ip_rel_memory_operand() {
        return false;
    }
    let label = i.ip_rel_memory_address() as usize;
    image.read_uint(label + WORD, WORD) == Some(USER.len())
        && image.read_uint(label, WORD).and_then(|ptr| image.read(ptr, USER.len())) == Some(USER)
}

fn user_action(ops: &[Instruction], source: &Instruction) -> Option<(usize, usize)> {
    let [load, save, tag, ..] = ops else { return None };
    let slot = stack(tag)?;
    (load.code() == Code::Mov_r64_rm64
        && load.memory_base() == source.memory_base()
        && load.memory_index() == Register::None
        && load.memory_displacement64() == source.memory_displacement64()
        && save.code() == Code::Mov_rm64_r64
        && save.op1_register() == load.op0_register()
        && stack(save) == slot.checked_add(std::mem::offset_of!(UserAction, user))
        && tag.code() == Code::Mov_rm64_imm32)
        .then(|| (slot, tag.immediate32to64() as usize))
}

fn copies_span_twice(image: &Image, setter: usize, span: usize) -> bool {
    let Some(body) = code(image, setter) else { return false };
    body.iter()
        .filter(|i| {
            i.code() == Code::Mov_r32_imm32 && i.op0_register() == Register::R8D && i.immediate32() as usize == span
        })
        .count()
        == 2
}

// The labeled action is only one of the final click handlers. A second
// variant shares that setter with a shorter payload, while keyed contexts
// bypass it entirely. Follow the absent-context branch back to the common
// binder and verify its typed user action against the keyed construction.
fn common_binder(tree: &[Instruction], source: &Instruction) -> Option<(usize, usize, usize)> {
    let mut guards = tree.windows(3).enumerate().filter(|(_, p)| {
        p[0].code() == Code::Mov_r64_rm64
            && p[1].code() == Code::Cmp_rm8_imm8
            && p[1].memory_base() == p[0].op0_register()
            && p[1].immediate8() == u8::MAX
            && p[2].mnemonic() == Mnemonic::Je
            && p[2].near_branch_target() == source.ip()
    });
    let (guard, test) = guards.next()?;
    if guards.next().is_some() {
        return None;
    }
    let (_, kind) = tree[guard + 3..]
        .windows(3)
        .take(24)
        .find_map(|p| user_action(p, source))?;
    let mut candidates = tree[..guard].windows(9).enumerate().filter_map(|(index, p)| {
        let (slot, action) = user_action(p, source)?;
        let setter = direct(&p[8])?;
        if action != kind || argument(&p[7], Register::R9) != Some(slot) {
            return None;
        }
        let next = tree[index + p.len()..]
            .iter()
            .take(16)
            .find(|i| i.mnemonic() == Mnemonic::Je)?;
        (next.near_branch_target() == test[0].ip()).then_some((p[8].ip() as usize, setter, kind))
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

fn locate(image: &Image) -> Result<Mention, String> {
    let pills = functions_referencing(image, b"mention-pill");
    let roles = functions_referencing(image, b"role-mention-dot");
    let builder = choose(
        image
            .functions_in_file(b"discord-desktop-markup/src/chat/tree.rs")
            .into_iter()
            .map(|(start, _)| start)
            .filter(|start| pills.contains(start) && roles.contains(start)),
        Survivors::Agree,
        Ok,
    )
    .named("native mention tree")?;
    let tree = code(image, builder).ok_or("mention tree bounds")?;
    let style = locate_style(image, &tree)?;
    let anchor = choose(
        (2..tree.len()).filter(|&index| user_label(image, &tree[index])),
        Survivors::One,
        Ok,
    )
    .named("native user mention label")?;
    // Match the source slice, its length and the user copied into the action.
    // Verify the same user field is read for the self-mention check after the call.
    let [load, user, label, source, one, _, len, kind, width, ..] = &tree[anchor - 2..] else {
        return Err("truncated user mention action".into());
    };
    let action = stack(kind).ok_or("user mention action slot")?;
    let span = width.immediate32() as usize;
    if load.code() != Code::Mov_r64_rm64
        || user.code() != Code::Mov_rm64_r64
        || user.op1_register() != load.op0_register()
        || source.code() != Code::Mov_rm64_r64
        || source.op1_register() != label.op0_register()
        || one.code() != Code::Mov_r32_imm32
        || one.immediate32() != 1
        || len.code() != Code::Mov_rm64_r64
        || len.op1_register() != one.op0_register().full_register()
        || kind.code() != Code::Mov_rm64_r64
        || stack(source) != action.checked_add(WORD)
        || stack(len) != action.checked_add(2 * WORD)
        || stack(user) != action.checked_add(3 * WORD)
        || width.code() != Code::Mov_r32_imm32
        || width.op0_register() != Register::R8D
        || style
            .span_color
            .checked_add(size_of::<Foreground>())
            .is_none_or(|end| end > span)
    {
        return Err("unexpected user mention payload".into());
    }
    let mut sites = Vec::new();
    for part in tree[anchor..].windows(10).take(32) {
        let Some(setter) = direct(&part[1]) else { continue };
        if argument(&part[0], Register::R8) != Some(action)
            || !part[2..].iter().any(|i| {
                i.mnemonic() == Mnemonic::Cmp
                    && i.memory_base() == load.memory_base()
                    && i.memory_displacement64() == load.memory_displacement64()
            })
        {
            continue;
        }
        if copies_span_twice(image, setter, span) {
            sites.push((part[1].ip() as usize, setter));
        }
    }
    let (_, labeled) = choose(sites, Survivors::One, Ok).named("user mention action setter")?;
    let (site, setter, kind) = common_binder(&tree, load).ok_or("common typed user mention binder")?;
    // The optional callback case moves the span to another native setter.
    // Without it Phoenix forwards the same span directly to the result.
    if setter == labeled || !copies_span_twice(image, setter, span) {
        return Err("user mention binder span layout".into());
    }
    arguments::forwards(image, setter, 4).map_err(|error| error.describe("user mention binder"))?;
    Ok(Mention {
        site,
        setter,
        span,
        kind,
        style,
    })
}

static MENTION: OnceLock<Mention> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

fn color(user: u64, guild: Option<u64>) -> Option<[f32; 4]> {
    if !extensions::is_snowflake(user) {
        return None;
    }
    resolve_color(&extensions::user_mention_color(user, guild)?)
}

pub(super) fn resolve_color(value: &str) -> Option<[f32; 4]> {
    if let Some(token) = value.strip_prefix("theme:") {
        return Gpui.theme_color(token);
    }
    hex_to_hsla(value)
}

pub(super) unsafe fn apply(span: *mut u8, offset: usize, hsla: [f32; 4]) {
    // SAFETY: the verified constructor and setter agree on this owned span's
    // Option<Hsla>. Only the tag is initialized when it inherits the text color.
    let field = unsafe { span.add(offset) };
    if unsafe { field.cast::<u32>().read_unaligned() } <= 1 {
        unsafe {
            field
                .cast::<Foreground>()
                .write_unaligned(Foreground { present: 1, hsla })
        };
    }
}

type Bind = extern "C-unwind" fn(*mut u8, *mut u8, *const u8, *const UserAction) -> *mut u8;

extern "C-unwind" fn attach(out: *mut u8, span: *mut u8, context: *const u8, action: *const UserAction) -> *mut u8 {
    let target = MENTION.get().unwrap();
    // SAFETY: only the direct user action binder takes these four arguments.
    let original: Bind = unsafe { std::mem::transmute(target.setter) };
    let avatars = extensions::has_visible_slot("user_mention_avatar");
    if avatars || extensions::has_visible_slot("user_mention") {
        // SAFETY: both words were initialized by the matched constructor.
        // Forward the complete native action storage, including its tail.
        let UserAction { kind, user } = unsafe { action.read_unaligned() };
        if kind != target.kind {
            return original(out, span, context, action);
        }
        let guild = std::panic::catch_unwind(super::mention_avatars::guild).ok().flatten();
        if let Ok(Some(hsla)) = std::panic::catch_unwind(|| color(user, guild)) {
            // SAFETY: Phoenix is about to move this exclusive span into the setter.
            unsafe { apply(span, target.style.span_color, hsla) };
        }
        // Hold the aligned storage until Phoenix moves the annotated span
        // into its regular user action. Leave the original text intact.
        let mut storage = Vec::new();
        if avatars && let Some(decorated) = unsafe { super::mention_avatars::decorate(&mut storage, span, user, guild) }
        {
            return original(out, decorated, context, action);
        }
    }
    original(out, span, context, action)
}

pub(super) fn matches_span(width: usize) -> bool {
    MENTION.get().is_some_and(|target| target.span == width)
}

pub(super) fn text_style() -> Option<TextStyle> {
    MENTION.get().map(|target| target.style)
}

pub(super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let target = locate(image)?;
    replace_direct_call(image, target.site, target.setter, attach as *const () as usize, || {
        MENTION.set(target).map_err(|_| "mention hook already initialized")
    })?;
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_user_mention_action_and_foreground_agree() {
        use crate::utils::pins::{Index, Offset, Pins, Size};

        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let target = locate(&image).expect("native user mention action and rich span");
        assert_ne!(target.site, target.setter);
        assert_ne!(target.style.span_color, 0);
        let mut tree = code(&image, image.function_start(target.site).unwrap()).unwrap();
        let anchor = tree.iter().position(|inst| user_label(&image, inst)).unwrap();
        let source = tree[anchor - 2];
        let call = tree.iter().position(|inst| inst.ip() as usize == target.site).unwrap();
        // A different action layout cannot be read as a user snowflake.
        tree[call - 7].set_memory_displacement64(0);
        assert_eq!(common_binder(&tree, &source), None);
        let mut pins = Pins::open(&image, "user_mention");
        pins.address("binder", target.setter);
        pins.address("call", target.site);
        pins.pin("kind", Index(target.kind));
        pins.pin("span_size", Size(target.span));
        pins.pin("foreground_offset", Offset(target.style.span_color));
    }

    #[test]
    fn mention_foreground_preserves_neighboring_fields_and_invalid_tags() {
        let hsla = [0.42, 0.5, 0.7, 1.0];
        for tag in [0u32, 1, 2] {
            let mut bytes = [0xabu8; 2 + size_of::<Foreground>()];
            bytes[1..5].copy_from_slice(&tag.to_ne_bytes());
            let before = bytes;
            // SAFETY: the buffer includes both guard bytes and the entire color.
            unsafe { apply(bytes.as_mut_ptr(), 1, hsla) };
            if tag == 2 {
                assert_eq!(bytes, before);
                continue;
            }
            assert_eq!(bytes[0], before[0]);
            assert_eq!(bytes.last(), before.last());
            assert_eq!(bytes[1..5], 1u32.to_ne_bytes());
            for (i, value) in hsla.iter().enumerate() {
                assert_eq!(bytes[5 + i * 4..9 + i * 4], value.to_ne_bytes());
            }
        }
    }
}
