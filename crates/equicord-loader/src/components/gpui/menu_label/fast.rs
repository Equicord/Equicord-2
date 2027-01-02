//! Icon-free actions build the label directly and bypass the usual helper.
//! Substitute only their label foreground, after native hover selection.

use super::foreground;
use super::leyline::{Color, LABEL};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

pub(super) fn install(image: &Image) -> Result<(), String> {
    let label = LABEL.get().ok_or("menu label unavailable")?;
    let site = label.plain.ok_or("missing or ambiguous plain label foreground")?;
    replace_direct_call(image, site, label.foreground, entry as *const () as usize, || Ok(()))
}

// The formatter following this exact call takes its row from preserved
// RSI. Pass it as a third argument without disturbing the node or HSLA.
#[unsafe(naked)]
unsafe extern "C-unwind" fn entry() {
    core::arch::naked_asm!("mov r8, rsi", "jmp {}", sym render);
}

unsafe extern "C-unwind" fn render(node: usize, native: &[f32; 4], row: *const u8) -> usize {
    let label = LABEL.get().unwrap();
    // SAFETY: install requires the typed setter and the uninterrupted
    // setter → formatter path with the verified row and label offset.
    let set: Color = unsafe { std::mem::transmute(label.foreground) };
    let color = unsafe { foreground(row.add(label.offset)) };
    paint(node, native, color, set)
}

fn paint(node: usize, native: &[f32; 4], color: Option<[f32; 4]>, set: Color) -> usize {
    set(node, color.as_ref().unwrap_or(native))
}

#[test]
fn plain_menu_labels_keep_their_foreground_through_both_native_hover_states() {
    use crate::api::SharedString;
    use crate::components::plugin_modal::parse_color;

    const NORMAL: [f32; 4] = [0.0, 0.0, 0.8, 1.0];
    const HOVER: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    extern "C-unwind" fn set(node: usize, color: &[f32; 4]) -> usize {
        assert_eq!(node, 10);
        if *color == NORMAL {
            return 11;
        }
        if *color == HOVER {
            return 12;
        }
        if *color == parse_color(Some("#aa6746"), [0.0; 4]) {
            return 13;
        }
        assert_eq!(*color, parse_color(Some("#239fa1"), [0.0; 4]));
        14
    }
    for (text, normal, hover) in [
        (super::label("Open", &serde_json::json!({"color":"#aa6746"})), 13, 13),
        (super::label("Open", &serde_json::json!({"color":"#239fa1"})), 14, 14),
        (SharedString::new("Open"), 11, 12),
        (SharedString::owned("Open"), 11, 12),
        (
            super::label("Open", &serde_json::json!({"danger":true,"color":"#aa6746"})),
            11,
            12,
        ),
    ] {
        // SAFETY: the fixture borrows its own live SharedString.
        let color = unsafe { foreground((&raw const text).cast()) };
        assert_eq!(paint(10, &NORMAL, color, set), normal);
        assert_eq!(paint(10, &HOVER, color, set), hover);
    }
}
