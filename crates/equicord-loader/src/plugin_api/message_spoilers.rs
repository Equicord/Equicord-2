//! Report native reveals at the chat interaction sites. The same set insert
//! also runs during cache construction, so its entry point must stay untouched.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};
use serde_json::{Value, json};

use crate::api::gateway;
use crate::patches::locate::functions_referencing;
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Survivors, choose};

use super::{direct_call, markup_code, rendered_channel};

#[path = "message_spoiler_pane.rs"]
pub(crate) mod pane;

const EVENT: &str = "equicord:spoiler-reveal";
const WORD: u64 = size_of::<usize>() as u64;

#[derive(Debug, PartialEq)]
struct Timeline {
    site: usize,
    insert: usize,
    field: u64,
    action: u64,
}

fn timeline(body: &[Instruction]) -> Option<Timeline> {
    // The timeline callback accepts only RevealSpoiler. Its action carries
    // the message ID and a u16 index. It returns !already_present.
    body.windows(14).find_map(|part| {
        let [tag, compare, skip, _, _, _, index, message, _, _, set, call, _, invert] = part else {
            return None;
        };
        let field = |ins: &Instruction, offset| {
            ins.memory_base() == Register::RDX
                && ins.memory_index() == Register::None
                && ins.memory_displacement64() == offset
        };
        if tag.code() != Code::Mov_r64_imm64
            || compare.code() != Code::Cmp_rm64_r64
            || compare.op1_register() != tag.op0_register()
            || !field(compare, 0)
            || skip.mnemonic() != Mnemonic::Jne
            || index.code() != Code::Movzx_r32_rm16
            || index.op0_register() != Register::R8D
            || !field(index, 2 * WORD)
            || message.code() != Code::Mov_r64_rm64
            || message.op0_register() != Register::RDX
            || !field(message, WORD)
            || set.code() != Code::Lea_r64_m
            || set.op0_register() != Register::RCX
            || invert.mnemonic() != Mnemonic::Xor
            || invert.op0_register() != Register::AL
            || invert.immediate8() != 1
        {
            return None;
        }
        Some(Timeline {
            site: call.ip() as usize,
            insert: direct_call(call)?,
            field: set.memory_displacement64(),
            action: tag.immediate64(),
        })
    })
}

// Both text and code blocks produce this same action with the ordinal
// immediately after its message ID. Derive the discriminant on each build.
fn produces(body: &[Instruction], action: u64) -> bool {
    body.windows(3).any(|part| {
        let [index, tag, write] = part else { return false };
        tag.code() == Code::Mov_r64_imm64
            && tag.immediate64() == action
            && write.code() == Code::Mov_rm64_r64
            && write.op1_register() == tag.op0_register()
            && index.code() == Code::Mov_rm16_r16
            && index.memory_base() == write.memory_base()
            && index.memory_displacement64() == write.memory_displacement64().wrapping_add(2 * WORD)
    })
}

fn markup_actions(image: &Image, action: u64) -> Result<[usize; 2], String> {
    let copy = functions_referencing(image, b"code-copy-{}-{}");
    let blocks = functions_referencing(image, b"codeblock");
    let inline = functions_referencing(image, b"mention-pill");
    let emits = |start| markup_code(image, start).is_some_and(|body| produces(&body, action));
    let text =
        choose(inline.into_iter().filter(|&start| emits(start)), Survivors::One, Ok).named("inline spoiler builder")?;
    let code = choose(
        blocks.into_iter().filter(|&builder| {
            image
                .callees(builder, Callees::DIRECT)
                .iter()
                .any(|target| copy.contains(target))
                && emits(builder)
        }),
        Survivors::One,
        Ok,
    )
    .named("code block spoiler builder")?;
    Ok([text, code])
}

fn toggles(image: &Image, source: &[u8], target: &Timeline) -> Vec<(usize, usize)> {
    let mut sites = Vec::new();
    for (function, _) in image.functions_in_file(source) {
        if !image.callees(function, Callees::DIRECT).contains(&target.insert) {
            continue;
        }
        let Some(body) = markup_code(image, function) else {
            continue;
        };
        for (i, call) in body.iter().enumerate() {
            if direct_call(call) != Some(target.insert) {
                continue;
            }
            // These three native callbacks toggle visibility. Only an existing
            // key reaches the removal branch, using the same (u64, u16) pair.
            let [_, test, skip, key, message, span, ..] = &body[i + 1..] else {
                continue;
            };
            if test.mnemonic() != Mnemonic::Test
                || test.op0_register() != Register::AL
                || test.op1_register() != Register::AL
                || skip.mnemonic() != Mnemonic::Je
                || key.code() != Code::Lea_r64_m
                || key.op0_register() != Register::RDX
                || message.code() != Code::Mov_rm64_r64
                || message.memory_base() != Register::RDX
                || message.memory_displacement64() != 0
                || span.code() != Code::Mov_rm16_r16
                || span.memory_base() != Register::RDX
                || span.memory_displacement64() != WORD
                || !body[..i]
                    .iter()
                    .rev()
                    .take(6)
                    .any(|load| load.code() == Code::Lea_r64_m && load.memory_displacement64() == target.field)
            {
                continue;
            }
            let mut branch = body[i + 1..]
                .iter()
                .take_while(|ins| ins.ip() < skip.near_branch_target())
                .filter_map(direct_call);
            if let (Some(_), Some(remove), None) = (branch.next(), branch.next(), branch.next()) {
                sites.push((call.ip() as usize, remove));
            }
        }
    }
    sites
}

pub(super) struct Actions {
    pub builders: [usize; 2],
    pub action: u64,
    pub insert: usize,
    sites: BTreeSet<usize>,
}

pub(super) fn locate(image: &Image) -> Result<Actions, String> {
    let target = choose(
        image
            .functions_in_file(b"discord-desktop-chat/src/chat/timeline_rows.rs")
            .into_iter()
            .filter_map(|(start, _)| timeline(&markup_code(image, start)?)),
        Survivors::One,
        Ok,
    )
    .named("timeline spoiler action")?;
    let builders = markup_actions(image, target.action)?;
    let rows = toggles(image, b"discord-desktop-chat/src/chat/message/row_cx.rs", &target);
    let history = toggles(image, b"discord-desktop-chat/src/chat/history_pane.rs", &target);
    if rows.is_empty() || history.is_empty() {
        return Err("missing chat or history spoiler callback".to_owned());
    }
    let mut sites = BTreeSet::from([target.site]);
    let mut removals = BTreeSet::new();
    for (site, remove) in rows.into_iter().chain(history) {
        sites.insert(site);
        removals.insert(remove);
    }
    let removal = choose(removals, Survivors::One, Ok).named("spoiler set removal")?;
    let insert_calls = image.callees(target.insert, Callees::DIRECT);
    if !image
        .callees(removal, Callees::DIRECT)
        .iter()
        .any(|target| insert_calls.contains(target))
    {
        return Err("spoiler insertion and removal do not share key equality".to_owned());
    }
    arguments::forwards(image, target.insert, 3).map_err(|e| e.describe("native spoiler set insertion"))?;
    Ok(Actions {
        builders,
        action: target.action,
        insert: target.insert,
        sites,
    })
}

static INSERT: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

fn payload(message: u64, span: u16, channel: Option<u64>) -> Option<Value> {
    let channel = channel.filter(|&id| extensions::is_snowflake(id))?;
    if !extensions::is_snowflake(message) {
        return None;
    }
    let mut data = json!({
        "messageId": message.to_string(),
        "channelId": channel.to_string(),
        "spanIndex": span,
    });
    extensions::add_click_modifiers(&mut data);
    Some(data)
}

extern "C-unwind" fn reveal(set: *mut u8, message: u64, span: u16) -> u8 {
    let account = crate::api::state::account_generation();
    // SAFETY: the validated action handlers pass a live native set, message
    // snowflake and span index. Phoenix owns all mutation and invalidation.
    let insert: extern "C-unwind" fn(*mut u8, u64, u16) -> u8 =
        unsafe { std::mem::transmute(INSERT.load(Ordering::Acquire)) };
    let present = insert(set, message, span);
    if present != 0 || !INSTALLED.load(Ordering::Acquire) || account != crate::api::state::account_generation() {
        return present;
    }
    if let Ok(Some(hidden)) = std::panic::catch_unwind(|| super::shortcuts::additional(set as usize, message, span)) {
        // Phoenix still owns the mutable borrow and will invalidate this
        // message after our return. Insert only, never toggle a visible key.
        for (id, ordinals) in hidden {
            for other in ordinals {
                insert(set, id, other);
            }
        }
    }
    if gateway::has_after(EVENT) {
        let _ = std::panic::catch_unwind(|| {
            if let Some(data) = payload(message, span, rendered_channel(message)) {
                crate::bridge::dispatch_account_event(EVENT, data, account);
            }
        });
    }
    present
}

pub(super) fn install(image: &Image, context: bool) -> Result<Actions, String> {
    let actions = locate(image)?;
    if context {
        pane::prepare(image, &actions);
    }
    for &site in &actions.sites {
        replace_direct_call(image, site, actions.insert, reveal as *const () as usize, || {
            INSERT.store(actions.insert, Ordering::Release);
            Ok(())
        })?;
    }
    INSTALLED.store(true, Ordering::Release);
    Ok(actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_and_history_toggle_the_same_spoilers_as_inline_and_code_markup() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let actions = locate(&image).expect("native spoiler actions");
        assert!(actions.sites.len() >= 3);
    }

    #[test]
    fn spoiler_event_requires_the_rendered_channel_and_preserves_full_ids() {
        let channel = 1_444_444_111_222_333_444u64;
        let message = 1_555_555_111_222_333_444u64;
        assert!(payload(message, 0, None).is_none());
        assert!(payload(message, 0, Some(0)).is_none());
        assert!(payload(0, 0, Some(channel)).is_none());
        let event = payload(message, u16::MAX, Some(channel)).unwrap();
        assert_eq!(event["channelId"], channel.to_string());
        assert_eq!(event["messageId"], message.to_string());
        assert_eq!(event["spanIndex"], u16::MAX);
        for key in ["ctrlKey", "shiftKey", "altKey"] {
            assert!(event[key].is_boolean());
        }
    }
}
