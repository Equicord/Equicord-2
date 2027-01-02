//! Recover the source of the native quality radio group and its handler.
//! Never infer what a subscription or an individual call permits.

use iced_x86::{Mnemonic, OpKind, Register};

use super::super::devices::addresses;
use super::{Model, streams};
use crate::patches::locate::{functions_referencing, x86_body, x86_code, x86_entry, x86_has_immediate};
use crate::utils::image::{Callees, Image};

fn handler(image: &Image, menu: usize) -> Option<usize> {
    // The option listener invokes this zero-capture Fn with kind, value,
    // Window and App. Its thunk drops the Window and forwards the App.
    let (_, code) = x86_body(image, menu)?;
    let handlers = functions_referencing(image, b"stream quality");
    let mut found = addresses(&code).filter_map(|table| {
        if image.read_uint(table + 8, 8)? != 0 || image.read_uint(table + 16, 8)? != 1 {
            return None;
        }
        let thunk = image.read_uint(table + 40, 8)?;
        let code = x86_code(image, thunk, thunk.checked_add(24)?);
        let [value, kind, app, restore, jump, ..] = &code[..] else {
            return None;
        };
        if value.op1_register() != Register::R8D
            || kind.op0_register() != Register::ECX
            || kind.op1_register() != Register::EDX
            || app.op0_register() != Register::R8
            || app.memory_base() != Register::RSP
            || app.memory_displacement64() != 40
            || restore.op0_register() != Register::EDX
            || restore.op1_register() != value.op0_register()
            || jump.mnemonic() != Mnemonic::Jmp
            || jump.op0_kind() != OpKind::NearBranch64
        {
            return None;
        }
        let target = jump.near_branch_target() as usize;
        handlers.contains(&target).then_some(target)
    });
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

// Phoenix's mapper converts its availability and upsell flags to a menu
// action for each row. The renderer uses the mapped tag, payload and check
// mark separately. Do not interpret a raw availability flag as permission.
fn mapped_rows(image: &Image, mapper: usize, menu: usize) -> bool {
    let [_, write, _] = image.callees(mapper, Callees::CALLS)[..] else {
        return false;
    };
    let Some((_, rows)) = x86_body(image, write) else {
        return false;
    };
    let Some((_, items)) = x86_body(image, menu) else {
        return false;
    };
    let Some(base) = items
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Add && x86_has_immediate(i, 20) && i.op0_kind() == OpKind::Register)
        .map(|i| i.op0_register())
    else {
        return false;
    };
    rows.iter()
        .any(|i| i.mnemonic() == Mnemonic::Add && x86_has_immediate(i, 20))
        && [17, 18].into_iter().all(|field| {
            rows.iter()
                .any(|i| i.mnemonic() == Mnemonic::Cmp && i.memory_displacement64() == field && x86_has_immediate(i, 0))
        })
        && rows.iter().filter(|i| i.mnemonic() == Mnemonic::Cmovne).count() >= 2
        && [4, 8, 12, 16].into_iter().all(|field| {
            items.iter().any(|i| {
                i.mnemonic() == Mnemonic::Mov
                    && i.op1_kind() == OpKind::Memory
                    && i.memory_base() == base
                    && i.memory_displacement64() == field
                    && (field != 16 || i.op0_register().full_register() == Register::R9)
            })
        })
}

fn cleanup(image: &Image, menu: usize, release: usize, drop: usize) -> bool {
    // The source vector's destructor and the mapped menu rows both use the
    // same RawVec release with a four-byte alignment and a twenty-byte stride.
    let Some((_, code)) = x86_body(image, drop) else {
        return false;
    };
    let Some(tail) = code
        .last()
        .filter(|i| i.mnemonic() == Mnemonic::Jmp && i.op0_kind() == OpKind::NearBranch64)
    else {
        return false;
    };
    let target = tail.near_branch_target() as usize;
    let Some((_, menu)) = x86_body(image, menu) else {
        return false;
    };
    let layout = |code: &[iced_x86::Instruction]| {
        code.windows(3).any(|row| {
            row[0].op0_register() == Register::EDX
                && x86_has_immediate(&row[0], 4)
                && row[1].op0_register() == Register::R8D
                && x86_has_immediate(&row[1], 20)
                && row[2].op0_kind() == OpKind::NearBranch64
                && row[2].near_branch_target() as usize == release
        })
    };
    layout(&menu) && layout(&x86_code(image, target, target + 20))
}

pub(super) fn locate(image: &Image) -> Result<Model, String> {
    let fps = functions_referencing(image, b"SCREENSHARE_FRAME_RATE");
    let resolution = functions_referencing(image, b"STREAM_RESOLUTION");
    let mut matches = Vec::new();
    for &menu in fps.intersection(&resolution) {
        let calls = image.callees(menu, Callees::CALLS);
        let [context, store, choices, map, .., release, drop, _] = calls[..] else {
            continue;
        };
        let Some(choose) = handler(image, menu) else { continue };
        if !mapped_rows(image, map, menu) || !cleanup(image, menu, release, drop) {
            continue;
        }
        matches.push(Model {
            controller: streams::Controller::locate(image, context, store)?,
            choices: x86_entry(image, choices, 2)?,
            map: x86_entry(image, map, 3)?,
            release: x86_entry(image, release, 3)?,
            choose: x86_entry(image, choose, 3)?,
        });
    }
    let [model]: [Model; 1] = matches
        .try_into()
        .map_err(|_: Vec<Model>| "stream quality menu model or handler not unique")?;
    Ok(model)
}

#[test]
fn vc_panel_settings_locates_native_stream_quality_choices_and_handler() {
    use crate::utils::pins::Pins;
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let model = locate(&image).unwrap();
    let mut pins = Pins::open(&image, "voice_quality");
    pins.address("context", model.controller.context);
    pins.address("store", model.controller.store);
    pins.address("choices", model.choices);
    pins.address("map", model.map);
    pins.address("release", model.release);
    pins.address("choose", model.choose);
}
