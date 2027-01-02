//! Validate the four unread and mention shortcuts before selecting
//! either native destination provider. The same walk covers scope changes.

use iced_x86::{Code, Mnemonic, Register};

use super::navigation::code;
use crate::utils::image::{Callees, Image};

fn shortcut(image: &Image, site: usize) -> Option<(bool, i32)> {
    let body = code(image, site)?;
    let end = body.iter().position(|op| op.ip() as usize == site)?;
    let mut setup = body[..end].iter().rev().take_while(|op| !op.is_call_near());
    let step = setup.find(|op| op.op0_register() == Register::R8D)?;
    if step.code() != Code::Mov_r32_imm32 {
        return None;
    }
    let mode = setup.find(|op| matches!(op.op0_register(), Register::DL | Register::EDX))?;
    let mentions = if mode.mnemonic() == Mnemonic::Xor && mode.op1_register() == Register::EDX {
        false
    } else if mode.code() == Code::Mov_r8_imm8 && mode.immediate8() == 1 {
        true
    } else {
        return None;
    };
    Some((mentions, step.immediate32() as i32))
}

fn channel_jump(image: &Image) -> Option<usize> {
    let [(lookahead, _)] = image.functions_in_file(b"discord-desktop-shared/src/keybind_lookahead.rs")[..] else {
        return None;
    };
    let keybind = image.function_start(image.only_caller(lookahead)?)?;
    let [action] = image
        .functions_in_file(b"discord-desktop-workspace/src/nav/keybind_nav.rs")
        .into_iter()
        .map(|(start, _)| start)
        .filter(|&start| image.callees(start, Callees::OUTSIDE_DIRECT).contains(&keybind))
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let mut modes = image
        .callers(action)
        .into_iter()
        .map(|site| shortcut(image, site))
        .collect::<Option<Vec<_>>>()?;
    modes.sort_unstable();
    if modes != [(false, -1), (false, 1), (true, -1), (true, 1)] {
        return None;
    }
    let file = image.functions_in_file(b"libdiscord/crates/views/src/views/channel_jump.rs");
    let [walk] = image
        .callees(lookahead, Callees::CALLS)
        .into_iter()
        .filter(|target| file.iter().any(|(start, _)| start == target))
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    (image.function_start(image.only_caller(walk)?)? == lookahead).then_some(walk)
}

pub(super) fn scope(image: &Image) -> Option<(usize, usize)> {
    let walk = channel_jump(image)?;
    let calls = image.callees(walk, Callees::CALLS);
    let mut matches = calls.iter().filter_map(|&candidate| {
        // One call visits the active scope. The second belongs to the same
        // walk's forward/backward search through the other scopes.
        let [a, b] = image.callers(candidate)[..] else {
            return None;
        };
        let parents = [image.function_start(a)?, image.function_start(b)?];
        let &other = parents.iter().find(|&&parent| parent != walk)?;
        if !parents.contains(&walk)
            || !calls.contains(&other)
            || !image
                .callers(other)
                .iter()
                .all(|&site| image.function_start(site) == Some(walk))
        {
            return None;
        }
        Some((walk, candidate))
    });
    matches.next().filter(|_| matches.next().is_none())
}
