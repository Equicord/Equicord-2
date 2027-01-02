//! Alt+Up/Down dispatches to one workspace entry with separate DM and
//! guild collectors. Neither is used by the unread or mention shortcuts.

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Register};

use crate::patches::locate::functions_referencing;
use crate::utils::image::Image;

pub(super) fn code(image: &Image, target: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(target)?;
    let bytes = image.read(start, end - start)?;
    Some(
        Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn direction(image: &Image, site: usize) -> Option<i32> {
    let body = code(image, site)?;
    let end = body.iter().position(|op| op.ip() as usize == site)?;
    let load = body[..end]
        .iter()
        .rev()
        .take_while(|op| !op.is_call_near())
        .find(|op| op.op0_register() == Register::EDX)?;
    (load.code() == Code::Mov_r32_imm32).then(|| load.immediate32() as i32)
}

pub(super) struct Keybinds {
    pub guild: usize,
    pub dm: usize,
}

pub(super) fn keybinds(image: &Image) -> Option<Keybinds> {
    let file = image.functions_in_file(b"discord-desktop-workspace/src/nav/keybind_nav.rs");
    let mut handlers = functions_referencing(image, b"navigateToChannel");
    let dm = handlers.pop_first()?;
    let guild = image.function_start(image.only_caller(dm)?)?;
    if !handlers.is_empty()
        || ![dm, guild]
            .iter()
            .all(|target| file.iter().any(|(start, _)| start == target))
    {
        return None;
    }
    let [a, b] = image.callers(guild)[..] else { return None };
    let mut steps = [direction(image, a)?, direction(image, b)?];
    steps.sort_unstable();
    (steps == [-1, 1]).then_some(Keybinds { guild, dm })
}
