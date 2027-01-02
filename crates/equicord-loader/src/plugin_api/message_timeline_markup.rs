//! Scope the inline and block builders to a timeline message. Phoenix also
//! uses these builders for system cards, embeds and replies within that row.
//! Only the normal body closure shared by both author layouts is eligible.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::{direct_call, markdown_tables, markup_code, mention_avatars, shortcuts};
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Survivors, choose};

#[derive(PartialEq)]
struct Target {
    site: usize,
    render: usize,
}

fn field(i: &Instruction, base: Register, offset: u64) -> bool {
    i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement64() == offset
}

// The rich builder's trailing-content branch saves the message key from
// argument two and passes that exact key to the inline builder as argument
// three. Confirm the branch uses the same theme and Inline layout.
fn passes_key(image: &Image, entry: usize, inline: usize) -> bool {
    let Some(code) = markup_code(image, entry) else {
        return false;
    };
    let Some([text, message, theme, call]) = code.windows(4).find(|w| direct_call(&w[3]) == Some(inline)) else {
        return false;
    };
    let offset = message.memory_displacement64();
    text.mnemonic() == Mnemonic::Lea
        && text.op0_register() == Register::RCX
        && message.code() == Code::Mov_r64_rm64
        && message.op0_register() == Register::R8
        && field(message, Register::RBP, offset)
        && theme.op0_register() == Register::R9
        && code.iter().take_while(|i| i.ip() < call.ip()).any(|i| {
            i.code() == Code::Mov_rm64_r64 && field(i, Register::RBP, offset) && i.op1_register() == Register::RDX
        })
}

// Verify that the rich builder passes arguments one to three to the
// trailing-content branch, and reads font size and line height from the
// style in argument four. The unadorned branch iterates the Rich blocks.
fn builder(image: &Image, entry: usize, inline: usize) -> Option<()> {
    let code = markup_code(image, entry)?;
    let [style, theme, message, rich] = code.windows(4).find(|w| {
        w.iter()
            .zip([Register::R9, Register::R8, Register::RDX, Register::RCX])
            .all(|(i, r)| i.mnemonic() == Mnemonic::Mov && i.op1_register() == r && i.op0_register() != Register::None)
    })?
    else {
        return None;
    };
    let font = code.windows(2).any(|w| {
        w[0].mnemonic() == Mnemonic::Movss
            && field(&w[0], style.op0_register(), 16)
            && w[1].mnemonic() == Mnemonic::Movss
            && field(&w[1], style.op0_register(), 20)
    });
    let forwards = code.windows(4).any(|w| {
        w[..3]
            .iter()
            .zip([rich, message, theme])
            .all(|(i, saved)| i.op0_register() == saved.op1_register() && i.op1_register() == saved.op0_register())
            && direct_call(&w[3]).is_some_and(|branch| passes_key(image, branch, inline))
    });
    let blocks = code
        .iter()
        .any(|i| i.code() == Code::Imul_r64_rm64_imm32 && i.immediate32() as usize == markdown_tables::BLOCK);
    (font && forwards && blocks).then_some(())
}

// One body call sets the last four Win64 arguments to two owned optional
// decorations, a pixel width, and a single-byte display mode. The caller
// reads the same Arc<Message> id field as MessageRow::render. The list's
// selection key and the adjacent channel snowflake are separate fields.
fn body_call(image: &Image, site: usize, message_id: usize) -> Option<()> {
    let code = markup_code(image, image.function_start(site)?)?;
    let n = code.iter().position(|i| i.ip() as usize == site)?;
    let [width, right, left, mode, rich, theme] = code.get(n.checked_sub(6)?..n)? else {
        return None;
    };
    let key = code[..n]
        .iter()
        .rev()
        .take_while(|i| i.mnemonic() != Mnemonic::Call)
        .find(|i| i.op0_register() == Register::RDX)?;
    (key.code() == Code::Mov_r64_rm64
        && !matches!(key.memory_base(), Register::None | Register::RBP | Register::RSP)
        && field(key, key.memory_base(), message_id as u64)
        && width.mnemonic() == Mnemonic::Movss
        && field(width, Register::RSP, 48)
        && right.code() == Code::Mov_rm64_r64
        && field(right, Register::RSP, 40)
        && left.code() == Code::Mov_rm64_r64
        && field(left, Register::RSP, 32)
        && mode.code() == Code::Mov_rm8_imm8
        && field(mode, Register::RSP, 56)
        && mode.immediate8() == 0
        && rich.op0_register() == Register::RCX
        && theme.op0_register() == Register::R8)
        .then_some(())
}

fn locate(image: &Image, inline: usize, message_id: usize) -> Result<Target, String> {
    let rows = functions_referencing(image, b"compact-avatar");
    let system = functions_referencing(image, b"system-glyph");
    let row = choose(rows.intersection(&system).copied(), Survivors::One, Ok).named("timeline body layouts")?;
    let row = markup_code(image, row).ok_or("timeline body instructions")?;
    let shared = |body| {
        image.callers(body).into_iter().any(|site| {
            image
                .function_start(site)
                .is_some_and(|shared| row.iter().filter(|i| direct_call(i) == Some(shared)).count() == 2)
        })
    };
    let target = choose(
        image
            .functions_in_file(b"discord-desktop-markup/src/chat/tree.rs")
            .into_iter()
            .filter(|&(entry, _)| builder(image, entry, inline).is_some())
            .flat_map(|(render, _)| {
                image
                    .callers(render)
                    .into_iter()
                    .map(move |site| Target { site, render })
            })
            .filter(|t| {
                body_call(image, t.site, message_id).is_some() && image.function_start(t.site).is_some_and(shared)
            }),
        Survivors::One,
        Ok,
    )
    .named("normal timeline rich text call")?;
    arguments::forwards(image, target.render, 8).map_err(|err| err.describe("timeline rich text"))?;
    Ok(target)
}

static RENDER: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

pub(super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

type Render = extern "C-unwind" fn(*const u8, u64, *const u8, *const u8, usize, usize, f32, u8) -> usize;

extern "C-unwind" fn render(
    rich: *const u8,
    message: u64,
    theme: *const u8,
    style: *const u8,
    left: usize,
    right: usize,
    width: f32,
    mode: u8,
) -> usize {
    // SAFETY: this one caller forwards the two optional decoration owners
    // unchanged exactly once. All other pointer arguments are borrowed.
    let original: Render = unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    let draw = |tree| original(tree, message, theme, style, left, right, width, mode);
    // The header consumes RENDERING_ROW before deferred body layout. Like
    // hosted markup, each enabled feature resolves the full message id
    // against the retained rows and only uses that row's channel.
    super::remember_row_view(super::Gpui::drawing_view_id());
    if !shortcuts::available() {
        return draw(rich);
    }
    shortcuts::during_message(
        message,
        // SAFETY: the verified builder reads this style's font size after
        // its four f32 color components, followed by the line height.
        || unsafe { mention_avatars::enter_font(message, Some(style.add(16).cast::<f32>().read_unaligned())) },
        // SAFETY: the native row borrows this Rich and theme for the call.
        || unsafe { markdown_tables::during_timeline(rich, message, theme, draw) },
    )
}

pub(super) fn install(image: &Image, inline: usize) -> Result<(), String> {
    let target = locate(image, inline, super::MSG_ID_OFFSET.load(Ordering::Relaxed))?;
    replace_direct_call(image, target.site, target.render, render as *const () as usize, || {
        RENDER.store(target.render, Ordering::Release);
        Ok(())
    })?;
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_body_forwards_the_message_key_to_the_native_inline_builder() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (host, inline) = shortcuts::test_message_host(&image);
        let row = super::super::locate_message_row_render(&image).unwrap();
        let fields = super::super::locate_row_fields(&image, row).unwrap();
        let target = locate(&image, inline, fields.id).expect("normal topic and message text");
        assert!(body_call(&image, target.site, fields.id + size_of::<u64>()).is_none());
        assert_ne!(host, target.render);
        assert!(builder(&image, host, inline).is_none());
        assert!(builder(&image, target.render, host).is_none());
    }
}
