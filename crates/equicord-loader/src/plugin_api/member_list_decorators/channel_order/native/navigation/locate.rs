use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use super::super::{Image, Layout};
use super::Destination;
use crate::plugin_api::member_list_decorators::navigation::{code, keybinds};
use crate::utils::arguments;
use crate::utils::image::Callees;

// Both the first accepted destination and every subsequent one advance
// the source cursor by one SidebarRow, then load the ID relative to that
// advanced pointer. Check the stride and ID against the visual appender.
fn copies_channel(body: &[Instruction], layout: &Layout, indexed: bool) -> bool {
    body.windows(3).any(|ops| {
        let [advance, load, kind] = ops else { return false };
        let cursor = advance.op1_register();
        if advance.code() != Code::Mov_rm64_r64
            || advance.memory_base() == Register::None
            || advance.memory_displacement64() != 16
            || load.code() != Code::Mov_r64_rm64
            || load.memory_base() != cursor
            || load.memory_index() != Register::None
            || load.memory_displacement64().wrapping_add(layout.stride as u64) != layout.id as u64
            || kind.code() != Code::Mov_r32_imm32
            || kind.immediate32() != 1
            || !body.iter().take_while(|op| op.ip() < advance.ip()).any(|op| {
                op.mnemonic() == Mnemonic::Add
                    && op.op0_register() == cursor
                    && op.op1_kind() == OpKind::Immediate32to64
                    && op.immediate32to64() == layout.stride as i64
            })
        {
            return false;
        }
        body.windows(3).any(|ops| {
            let [scale, tag, id] = ops else { return false };
            tag.ip() > kind.ip()
                && tag.code() == Code::Mov_rm64_r64
                && tag.op1_register() == kind.op0_register().full_register()
                && tag.memory_base() != Register::None
                && tag.memory_displacement64() == 0
                && id.code() == Code::Mov_rm64_r64
                && id.op1_register() == load.op0_register()
                && id.memory_base() == tag.memory_base()
                && id.memory_index() == tag.memory_index()
                && id.memory_displacement64() == std::mem::offset_of!(Destination, value) as u64
                && if indexed {
                    scale.mnemonic() == Mnemonic::Shl
                        && scale.op0_register() == tag.memory_index()
                        && scale.op1_kind() == OpKind::Immediate8
                        && scale.immediate8() as u32 == size_of::<Destination>().ilog2()
                } else {
                    tag.memory_index() == Register::None
                }
        })
    })
}

pub(super) fn collector(image: &Image, layout: &Layout) -> Option<(usize, [usize; 2])> {
    let guild = keybinds(image)?.guild;
    let mut candidates = image
        .branches_of(guild, Callees::CALLS)
        .into_iter()
        .filter_map(|(site, target)| {
            let [a, b] = image.callers(target)[..] else { return None };
            if site != a || image.function_start(b)? != guild || !copies_channel(&code(image, target)?, layout, false) {
                return None;
            }
            arguments::forwards(image, target, 2).ok()?;
            let fill = image
                .callees(target, Callees::CALLS)
                .into_iter()
                .any(|next| code(image, next).is_some_and(|ops| copies_channel(&ops, layout, true)));
            fill.then_some((target, [a, b]))
        });
    candidates.next().filter(|_| candidates.next().is_none())
}

#[test]
fn guild_keyboard_navigation_locates_only_both_native_sidebar_row_collectors() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let (_, mut layout) = super::super::locate::appender(&image).expect("native guild channel rows");
    let (target, [first, second]) = collector(&image, &layout).expect("guild keybind collector");
    assert_ne!(first, second);
    layout.id += 1;
    assert!(collector(&image, &layout).is_none());
    let mut pins = crate::utils::pins::Pins::open(&image, "guild_keyboard");
    pins.address("collector", target);
    pins.address("first_call", first);
    pins.address("second_call", second);
}
