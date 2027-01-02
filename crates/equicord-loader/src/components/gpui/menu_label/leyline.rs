//! Modern context menus build a Leyline label node. Give that node its
//! own foreground, leaving the row's hover, icon and disabled styles alone.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{foreground, proof};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

pub(super) static LABEL: OnceLock<proof::Label> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn install(image: &Image, div: usize, color: usize) -> Result<(), String> {
    let label = proof::resolve(image, div, color)?;
    let helper = label.helper;
    LABEL.set(label).map_err(|_| "menu label already initialized")?;
    // SAFETY: both native calls pass an owned node, a borrowed row and
    // a one-byte formatting flag. The hook publishes its original first.
    let hook = unsafe { Hook::install(helper, render as *const () as usize, &ORIGINAL) }?;
    std::mem::forget(hook);
    if let Err(err) = super::fast::install(image) {
        crate::log(&format!("Plain Leyline menu label colors unavailable: {err}"));
    }
    Ok(())
}

type Render = extern "C-unwind" fn(usize, *const u8, u8) -> usize;
pub(super) type Color = extern "C-unwind" fn(usize, &[f32; 4]) -> usize;

extern "C-unwind" fn render(node: usize, row: *const u8, flag: u8) -> usize {
    // SAFETY: the installer verifies the helper ABI before installing.
    let original: Render = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let Some(label) = LABEL.get() else {
        return original(node, row, flag);
    };
    // SAFETY: the helper receives the live row. The constructor and both
    // render arms agree on its label field. The native setter consumes the
    // node and returns its unique replacement, which we pass on once.
    let color = unsafe { foreground(row.add(label.offset)) };
    let set: Color = unsafe { std::mem::transmute(label.foreground) };
    draw(node, row, flag, color, set, original)
}

fn draw(node: usize, row: *const u8, flag: u8, color: Option<[f32; 4]>, set: Color, original: Render) -> usize {
    let node = color.map_or(node, |color| set(node, &color));
    original(node, row, flag)
}

#[test]
fn leyline_colors_only_the_owned_static_label_and_forwards_the_replacement_once() {
    use crate::api::SharedString;
    use crate::components::plugin_modal::parse_color;

    extern "C-unwind" fn set(node: usize, color: &[f32; 4]) -> usize {
        assert_eq!(node, 10);
        if *color == parse_color(Some("#aa6746"), [0.0; 4]) {
            return 20;
        }
        assert_eq!(*color, parse_color(Some("#239fa1"), [0.0; 4]));
        30
    }
    extern "C-unwind" fn original(node: usize, row: *const u8, flag: u8) -> usize {
        assert!(!row.is_null());
        node + usize::from(flag)
    }
    for (text, expected) in [
        (super::label("Open", &serde_json::json!({"color":"#aa6746"})), 20),
        (super::label("Open", &serde_json::json!({"color":"#239fa1"})), 30),
        (SharedString::new("Open"), 10),
        (SharedString::owned("Open"), 10),
        (super::label("Open", &serde_json::json!({"color":"danger"})), 10),
    ] {
        let row = (&raw const text).cast();
        // SAFETY: the fixture consists solely of a live SharedString.
        let color = unsafe { foreground(row) };
        for flag in [0, 1] {
            assert_eq!(draw(10, row, flag, color, set, original), expected + usize::from(flag));
        }
    }
}
