//! Offline proof that the editor measures its returned element and asks
//! GPUI to lay out the view again when the token's width changes.

use super::*;
use crate::utils::pins::Pins;

// The callback receives Window and App after its four register arguments.
// Require the same output storage and both contexts for token measurement.
fn measure(code: &[Instruction]) -> Option<(usize, usize, u64)> {
    let mut matches = code.windows(5).enumerate().filter_map(|(index, p)| {
        let [output, _, window, app, call] = p else { return None };
        let entry = direct_call(call)?;
        if output.mnemonic() != Mnemonic::Lea
            || output.op0_register() != Register::RCX
            || output.memory_base() != Register::RBP
            || window.op0_register() != Register::R8
            || window.memory_base() != Register::RBP
            || app.op0_register() != Register::R9
            || app.memory_base() != Register::RBP
        {
            return None;
        }
        let before = &code[..index];
        let callback = before.windows(8).rposition(|w| {
            let [cx, last, frame, fifth, out, _, _, invoke] = w else {
                return false;
            };
            invoke.mnemonic() == Mnemonic::Call
                && invoke.is_ip_rel_memory_operand()
                && out.mnemonic() == Mnemonic::Lea
                && out.op0_register() == Register::RCX
                && out.memory_base() == Register::RBP
                && out.memory_displacement64() == output.memory_displacement64()
                && cx.memory_base() == Register::RBP
                && cx.memory_displacement64() == app.memory_displacement64()
                && frame.memory_base() == Register::RBP
                && frame.memory_displacement64() == window.memory_displacement64()
                && last.memory_base() == Register::RSP
                && last.memory_displacement64() as usize == 5 * WORD
                && fifth.memory_base() == Register::RSP
                && fifth.memory_displacement64() as usize == 4 * WORD
                && last.op1_register() == cx.op0_register()
                && fifth.op1_register() == frame.op0_register()
        })?;
        let dispatch = before[..callback]
            .iter()
            .rev()
            .take_while(|i| i.mnemonic() != Mnemonic::Call)
            .any(|i| {
                i.code() == Code::Mov_r64_rm64
                    && i.op0_register() == Register::RAX
                    && i.memory_displacement64() as usize == 5 * WORD
            });
        dispatch.then_some((index + p.len(), entry, window.memory_displacement64()))
    });
    matches.next().filter(|_| matches.next().is_none())
}

// Phoenix updates the cache for either direction of a width change.
// Equality skips the update. The same dirty bit controls the queued redraw.
fn dirty(code: &[Instruction], end: usize) -> Option<usize> {
    let [test, skip] = code[..end].windows(2).rfind(|p| {
        p[0].mnemonic() == Mnemonic::Test
            && p[0].memory_base() == Register::RBP
            && p[0].immediate8() == 1
            && p[1].mnemonic() == Mnemonic::Je
            && p[1].near_branch_target() > code[end].ip()
    })?
    else {
        return None;
    };
    let update = code[..end].windows(4).position(|p| {
        p[0].mnemonic() == Mnemonic::Movaps
            && p[0].op0_register() == Register::XMM2
            && direct_call(&p[1]).is_some()
            && p[2].code() == Code::Mov_r8_imm8
            && p[2].immediate8() == 1
            && p[3].memory_base() == Register::RBP
            && p[3].memory_displacement64() == test.memory_displacement64()
    })?;
    let [cmp, changed, equal] = code[..update].windows(3).rfind(|p| {
        p[0].mnemonic() == Mnemonic::Ucomiss && p[1].mnemonic() == Mnemonic::Jne && p[2].mnemonic() == Mnemonic::Jnp
    })?
    else {
        return None;
    };
    (cmp.op1_register() == code[update].op1_register()
        && changed.near_branch_target() <= code[update].ip()
        && equal.near_branch_target() > code[update + 3].ip()
        && code[update + 3].ip() < skip.ip())
    .then(|| direct_call(&code[update + 1]))?
}

fn queues_notify(image: &Image, queue: usize, notify: usize) -> bool {
    markup_code(image, queue).is_some_and(|code| {
        code.iter().any(|i| {
            if i.mnemonic() != Mnemonic::Lea || !i.is_ip_rel_memory_operand() {
                return false;
            }
            let table = i.ip_rel_memory_address() as usize;
            image.read_uint(table + WORD, WORD) == Some(3 * size_of::<u32>())
                && image
                    .read_uint(table + 3 * WORD, WORD)
                    .is_some_and(|run| image.callees(run, Callees::DIRECT).contains(&notify))
        })
    })
}

#[test]
fn input_mention_avatar_remeasures_the_returned_element_and_notifies_the_drawing_view() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let token = locate(&image).expect("editor user token");
    let callback = editor_callback(&image, &token).expect("chat editor token callback");
    let (reader, field) = editor_field(&image, callback).expect("callback reads the captured RichTextState");
    assert_eq!(editor_field(&image, token.render), None);
    let (views, notify) = crate::components::gpui::test_view_notifications(&image).expect("native GPUI views");
    let elements = image.functions_in_file(b"mana-gpui/src/components/rich_text/element.rs");
    let mut proofs = elements.into_iter().filter_map(|(entry, _)| {
        let mut code = markup_code(&image, entry)?;
        // The width-cache call can be followed by an alignment NOP before
        // Phoenix sets the dirty bit. Keep every data and control operation.
        code.retain(|i| i.mnemonic() != Mnemonic::Nop);
        let (after, measured, window) = measure(&code)?;
        let calls: Vec<_> = code[after..]
            .iter()
            .enumerate()
            .filter_map(|(n, i)| Some((n, direct_call(i)?)))
            .collect();
        for p in calls.windows(2) {
            let [(read, current), (end, queue)] = *p else { continue };
            if read == 0
                || code[after + read - 1].memory_displacement64() != window
                || !queues_notify(&image, queue, notify)
            {
                continue;
            }
            let body = markup_code(&image, current)?;
            if !views.iter().all(|&offset| {
                body.iter()
                    .any(|i| i.memory_base() == Register::RCX && i.memory_displacement64() as usize == offset)
            }) {
                continue;
            }
            let update = dirty(&code[after..], end)?;
            return Some((entry, measured, update, current, queue));
        }
        None
    });
    let (layout, measure, update, current, redraw) = proofs.next().expect("token dimension invalidation");
    assert!(proofs.next().is_none());
    let mut pins = Pins::open(&image, "input_mention_geometry");
    pins.address("callback", callback);
    pins.address("reader", reader);
    pins.pin("editor_offset", crate::utils::pins::Offset(field));
    pins.address("layout", layout);
    pins.address("measure", measure);
    pins.address("update", update);
    pins.address("current_view", current);
    pins.address("redraw", redraw);
}
