//! Both the sharing account's menu and the stream panel use the same item
//! builder. Follow its OS-picker branch, excluding the separate app picker.
#[cfg(test)]
#[path = "completion_tests.rs"]
mod completion_tests;

use iced_x86::{Mnemonic, OpKind, Register};

use super::super::devices::addresses;
use super::{Picker, streams};
use crate::patches::locate::{
    caller_functions, functions_referencing, x86_body, x86_code, x86_entry, x86_has_immediate,
};
use crate::utils::image::{Callees, Image};

fn label(image: &Image, function: usize) -> bool {
    let Some(((start, end), code)) = x86_body(image, function) else {
        return false;
    };
    // For the single-window picker Phoenix uses label variant two.
    let Some(table) = addresses(&code).next() else {
        return false;
    };
    let Some(delta) = image.read_uint(table + 2 * 4, 4) else {
        return false;
    };
    let Some(case) = table.checked_add_signed(delta as i32 as isize) else {
        return false;
    };
    if !(start..end).contains(&case) {
        return false;
    }
    let mut literals = addresses(&code[code.partition_point(|i| (i.ip() as usize) < case)..]);
    [b"SCREENSHARE_CHANGE_STREAM".as_slice(), b"Change Stream"]
        .into_iter()
        .all(|label| literals.next().and_then(|at| image.read(at, label.len())) == Some(label))
}

fn branch(image: &Image, entry: usize, gate: usize, factory: usize) -> bool {
    let Some((_, code)) = x86_body(image, entry) else {
        return false;
    };
    // The first result byte selects the handler. Two omits this item, one
    // builds another handler, zero branches to this precise callback.
    let visible = code.windows(5).any(|w| {
        w[0].op0_register() == Register::DL
            && x86_has_immediate(&w[0], 1)
            && w[1].near_branch_target() as usize == gate
            && w[2].mnemonic() == Mnemonic::Cmp
            && w[2].op0_register() == Register::AL
            && x86_has_immediate(&w[2], 2)
            && w[3].mnemonic() == Mnemonic::Jne
            && x86_has_immediate(&w[4], u64::MAX)
    });
    visible
        && code.windows(5).any(|w| {
            w[0].mnemonic() == Mnemonic::Cmp
                && w[0].op0_register() == Register::BL
                && x86_has_immediate(&w[0], 1)
                && w[1].mnemonic() == Mnemonic::Jne
                && w[1].near_branch_target() == w[4].ip()
                && w[2].mnemonic() == Mnemonic::Call
                && w[3].mnemonic() == Mnemonic::Jmp
                && w[4].mnemonic() == Mnemonic::Call
                && w[4].op0_kind() == OpKind::NearBranch64
                && w[4].near_branch_target() as usize == factory
        })
}

fn listener(image: &Image, factory: usize, handler: usize) -> bool {
    let Some((_, code)) = x86_body(image, factory) else {
        return false;
    };
    addresses(&code).any(|at| {
        // A zero-sized closure, with matching Fn and FnMut entries.
        [0, 0, 1]
            .iter()
            .enumerate()
            .all(|(i, &v)| image.read_uint(at + 8 * i, 8) == Some(v))
            && image.read_uint(at + 32, 8) == Some(handler)
            && image.read_uint(at + 40, 8) == Some(handler)
    })
}

pub(super) fn locate(image: &Image) -> Result<Picker, String> {
    let handlers = functions_referencing(image, b"change source: the OS picker didn't come up");
    let menus = functions_referencing(image, b"SCREENSHARE_STREAM_QUALITY");
    let [handler] = handlers.into_iter().collect::<Vec<_>>()[..] else {
        return Err("OS picker callback not unique".into());
    };
    let [context, store, change, ..] = image.callees(handler, Callees::CALLS)[..] else {
        return Err("OS picker callback body missing".into());
    };
    let [source, check, _, _] = image.callees(change, Callees::CALLS)[..] else {
        return Err("OS picker source check missing".into());
    };
    let (_, callback) = x86_body(image, handler).ok_or("OS picker app missing")?;
    if !callback.windows(2).any(|w| {
        w[0].mnemonic() == Mnemonic::Mov
            && w[0].op0_register() == Register::RCX
            && w[0].op1_register() == Register::R8
            && w[1].near_branch_target() as usize == context
    }) || !functions_referencing(image, b"prepicked:").contains(&check)
    {
        return Err("OS picker app or source check changed".into());
    }
    let [menu, panel] = menus.into_iter().collect::<Vec<_>>()[..] else {
        return Err("expected the two native stream menus".into());
    };
    let shared = image.callees(panel, Callees::CALLS);
    let mut found = Vec::new();
    for entry in image.callees(menu, Callees::CALLS) {
        if !shared.contains(&entry) {
            continue;
        }
        let [gate, text, _, _, factory, _] = image.callees(entry, Callees::CALLS)[..] else {
            continue;
        };
        if !branch(image, entry, gate, factory)
            || !label(image, text)
            || !listener(image, factory, handler)
            || !image.callees(gate, Callees::CALLS).starts_with(&[source, check])
        {
            continue;
        }
        found.push(Picker {
            controller: streams::Controller::locate(image, context, store)?,
            gate: x86_entry(image, gate, 2)?,
            handler: x86_entry(image, handler, 3)?,
        });
    }
    let [picker]: [Picker; 1] = found
        .try_into()
        .map_err(|_: Vec<Picker>| "change stream action not unique")?;
    Ok(picker)
}

/// Resolve the app chooser sibling of the validated OS Change Stream item.
/// The stock menu admits this branch only when that same gate returns one.
pub(super) fn app_change(image: &Image, picker: &Picker) -> Result<usize, String> {
    let actions = functions_referencing(image, b"voice::OpenGoLive");
    let mut found = Vec::new();
    for entry in caller_functions(image, picker.gate) {
        let Some((_, code)) = x86_body(image, entry) else {
            continue;
        };
        for w in code.windows(5) {
            if w[0].mnemonic() != Mnemonic::Cmp
                || w[0].op0_register() != Register::BL
                || !x86_has_immediate(&w[0], 1)
                || w[1].mnemonic() != Mnemonic::Jne
                || w[1].near_branch_target() != w[4].ip()
                || !w[2].is_call_near()
                || w[3].mnemonic() != Mnemonic::Jmp
                || w[3].near_branch_target() != w[4].next_ip()
                || !w[4].is_call_near()
            {
                continue;
            }
            let os = w[4].near_branch_target() as usize;
            if !branch(image, entry, picker.gate, os) || !listener(image, os, picker.handler) {
                continue;
            }
            let app = w[2].near_branch_target() as usize;
            let Some((_, factory)) = x86_body(image, app) else {
                continue;
            };
            for table in addresses(&factory) {
                if image.read_uint(table, 8) != Some(0)
                    || image.read_uint(table + 8, 8) != Some(0)
                    || image.read_uint(table + 16, 8) != Some(1)
                {
                    continue;
                }
                let Some(handler) = image.read_uint(table + 24, 8) else {
                    continue;
                };
                if image.read_uint(table + 32, 8) != Some(handler) || image.read_uint(table + 40, 8) != Some(handler) {
                    continue;
                }
                let body = x86_code(image, handler, handler + 16);
                let [mode, action, ..] = body.as_slice() else {
                    continue;
                };
                // Self is zero-sized. RDX and R8 are the borrowed Window
                // and App; setting ECX is the only operation before the jump.
                if mode.mnemonic() == Mnemonic::Mov
                    && mode.op0_register() == Register::ECX
                    && x86_has_immediate(mode, 1)
                    && action.is_jmp_short_or_near()
                    && actions.contains(&(action.near_branch_target() as usize))
                {
                    found.push(handler);
                }
            }
        }
    }
    let [handler] = found.as_slice() else {
        return Err("stock app Change Stream callback not unique".into());
    };
    Ok(*handler)
}

#[test]
fn vc_panel_settings_locates_the_stock_app_change_stream_callback() {
    use crate::utils::pins::Pins;

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = locate(&image).unwrap();
    let handler = app_change(&image, &picker).unwrap();
    let submit = super::submit::locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_source_app");
    pins.address("handler", handler);
    pins.address("submit", submit.target);
    pins.address("submit_borrowed_site", submit.sites[0]);
    pins.address("submit_owned_site", submit.sites[1]);
    pins.address("picker", submit.picker);
    pins.address("picker_release", submit.release);
}

#[test]
fn vc_panel_settings_locates_the_active_stream_source_picker() {
    use crate::utils::pins::Pins;
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_source");
    pins.address("context", picker.controller.context);
    pins.address("store", picker.controller.store);
    pins.address("gate", picker.gate);
    pins.address("handler", picker.handler);
}
