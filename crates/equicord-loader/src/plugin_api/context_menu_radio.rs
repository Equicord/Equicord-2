//! Leyline notification presets and checkboxes share the checked payload.
//! Resolve the radio discriminant through the guild notification submenu.

use super::*;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments::Abi;

const RADIO: u8 = 2;

pub(super) fn locate(image: &Image, submenu: usize, check: usize) -> Option<usize> {
    let adapters = image.callees(submenu, Callees::CALLS);
    // The preset labels are referenced directly by the row builder.
    // Its generated action ID uses a separate (pointer, length) record.
    let mut rows = functions_referencing(image, b"NOTIFICATION_PRESET_HYBRID")
        .into_iter()
        .filter(|&function| {
            image.callers(function).into_iter().any(|site| {
                image
                    .function_start(site)
                    .is_some_and(|caller| adapters.contains(&caller))
            })
        });
    let builder = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let calls = image.branches_of(builder, OUTSIDE_CODE_CALLS);
    // Each preset translates its label, then passes a distinct comparison
    // result as the fourth argument to the same row constructor.
    let constructor = |label: &[u8]| {
        let site = image
            .find(label)
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .find(|&at| image.function_start(at) == Some(builder))?;
        let mut after = calls.iter().filter(|(call, _)| *call > site);
        let &(translate, _) = after.next()?;
        let &(call, row) = after.next()?;
        let bytes = image.read(translate, call - translate)?;
        Decoder::with_ip(64, bytes, translate as u64, DecoderOptions::NONE)
            .into_iter()
            .any(|ins| ins.mnemonic() == Mnemonic::Sete && ins.op0_register().full_register() == Register::R9)
            .then_some(row)
    };
    let row = constructor(b"FORM_LABEL_ALL_MESSAGES")?;
    if constructor(b"FORM_LABEL_NOTHING")? != row {
        return None;
    }
    let (start, end) = image.function_bounds(row)?;
    let bytes = image.read(start, end - start)?;
    let mut state = flow::State::entry(Abi::Win64);
    let mut tag = false;
    let code = ops::x86_code(bytes, start);
    for (mut ins, raw) in code.into_iter().zip(Decoder::new(64, bytes, DecoderOptions::NONE)) {
        if matches!(ins.op, Op::Branch(_) | Op::Jump(_) | Op::Return | Op::Trap) {
            return None;
        }
        // The general flow walker deliberately preserves only full pointer
        // copies. This argument is a bool, saved with a 32-bit move before
        // calling the base row constructor and later read through its low byte.
        if raw.mnemonic() == Mnemonic::Mov
            && raw.op0_register().is_gpr32()
            && raw.op1_register().is_gpr32()
            && let Some(src) = ops::x86_reg(raw.op1_register())
            && state.value(src) == Value::Argument(3)
        {
            ins.op = Op::Move {
                dst: ops::x86_reg(raw.op0_register())?,
                src,
            };
        }
        if let Op::Store {
            src,
            pair: None,
            mem,
            size: 1,
        } = ins.op
            && let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.address(mem, 0)
        {
            if offset == check as i64 {
                tag = state.operand(src) == Value::Constant(u64::from(RADIO));
            } else if tag && offset == check as i64 + 1 && state.operand(src) == Value::Argument(3) {
                return Some(row);
            }
        }
        state.step(image, &ins);
    }
    None
}

pub(super) fn kind(meta: &serde_json::Value, verified: bool) -> Option<u8> {
    if meta["radio"] == true {
        return (verified && meta["checked"].is_boolean()).then_some(RADIO);
    }
    Some(1)
}

#[test]
fn leyline_radio_rows_require_a_verified_control_and_checked_state() {
    for checked in [true, false] {
        let checkbox = json!({"checked":checked});
        let preset = json!({"radio":true,"checked":checked});
        assert_eq!(kind(&checkbox, true), Some(1));
        assert_eq!(kind(&checkbox, false), Some(1));
        assert_eq!(kind(&preset, false), None);
        assert_eq!(kind(&preset, true), Some(2));
    }
    assert_eq!(kind(&json!({"radio":true}), true), None);
}

#[test]
fn leyline_radio_rows_share_the_native_checkbox_payload() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let builders = locate_builders(&image);
    let (_, _, size) = locate_rows_x86(&image, builders[0].1.clone().unwrap()).unwrap();
    let leyline = locate_leyline_x86(&image, builders[4].1.clone().unwrap(), size).unwrap();
    let mut pins = crate::utils::pins::Pins::open(&image, "leyline_radio");
    pins.address(
        "constructor",
        leyline.radio.expect("native notification preset radio row"),
    );
}
