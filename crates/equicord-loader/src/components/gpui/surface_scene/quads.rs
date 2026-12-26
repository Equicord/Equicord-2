//! Lets a plugin move single quads while GPUI paints them. The scene only sees a quad once it is cut to its clip, so
//! this hooks `Window::paint_quad`, which still has all of it.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::{Image, clip::ViewportScope, locate, runtime, x64_function};
use crate::utils::hook::Hook;

/// Gets a quad's bounds and its clip (left, top, width, height), and returns where the quad goes instead, a quarter
/// turn to the left and out of that clip.
pub(crate) type Turn = fn([f32; 4], [f32; 4]) -> Option<[f32; 4]>;

/// The corner radii and then the border widths follow a `PaintQuad`'s bounds.
const RADII: usize = 16;
const BORDERS: usize = 32;

#[derive(Clone, Copy)]
struct PaintQuad {
    entry: usize,
    bounds: usize,
}

static SITE: OnceLock<(PaintQuad, Turn)> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

impl PaintQuad {
    /// A canvas paints whatever its caller draws, which is a quad for many.
    fn locate(image: &Image) -> Result<Self, String> {
        let entries: BTreeSet<_> = image
            .functions_in_file(b"elements/canvas.rs")
            .into_iter()
            .filter_map(|(entry, _)| x64_function(image, entry))
            .flat_map(|code| {
                code.iter()
                    .filter_map(|ins| locate::call_target(image, ins))
                    .collect::<Vec<_>>()
            })
            .collect();
        let found: Vec<_> = entries
            .into_iter()
            .filter_map(|entry| {
                let bounds = quad_bounds(image, &x64_function(image, entry)?)?;
                Some(Self { entry, bounds })
            })
            .collect();
        let [quad] = found[..] else {
            return Err(format!("{} functions paint a quad", found.len()));
        };
        crate::utils::arguments::forwards(image, quad.entry, 2).map_err(|err| err.describe("paint_quad"))?;
        Ok(quad)
    }
}

/// Where the function keeps the bounds in its second argument, when it rounds a whole `PaintQuad` to device pixels.
fn quad_bounds(image: &Image, code: &[Instruction]) -> Option<usize> {
    let ([_, argument, ..], _) = locate::abi(image);
    let quad = code.iter().take(50).find_map(|ins| {
        (ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register && ins.op1_register() == argument)
            .then(|| ins.op0_register())
    })?;
    let loads = |offset: usize, size: usize| {
        code.iter().take(320).any(|ins| {
            ins.op_count() == 2
                && ins.op1_kind() == OpKind::Memory
                && ins.op0_register().is_xmm()
                && [quad, argument].contains(&ins.memory_base())
                && ins.memory_index() == Register::None
                && ins.memory_displacement64() == offset as u64
                && ins.memory_size().size() == size
        })
    };
    let mut bounds = (0..0x100).step_by(4).filter(|&at| {
        loads(at, 8)
            && loads(at + 8, 8)
            && (loads(at + RADII, 16) || loads(at + RADII, 4) && loads(at + RADII + 12, 4))
            && [0, 4, 8, 12].into_iter().all(|side| loads(at + BORDERS + side, 4))
    });
    let at = bounds.next()?;
    bounds.next().is_none().then_some(at)
}

pub(crate) fn install(image: &Image, turn: Turn) -> Result<(), String> {
    let site = PaintQuad::locate(image)?;
    SITE.set((site, turn)).map_err(|_| "the quads are hooked already")?;
    // SAFETY: the locator checked that the function takes a Window and a PaintQuad, and nothing past them.
    let hook = unsafe { Hook::install(site.entry, paint_quad as *const () as usize, &ORIGINAL) }?;
    std::mem::forget(hook);
    Ok(())
}

unsafe extern "C-unwind" fn paint_quad(window: usize, quad: *mut u8) -> usize {
    type Native = unsafe extern "C-unwind" fn(usize, *mut u8) -> usize;
    // SAFETY: the hook published its trampoline before it sent callers here.
    let original: Native = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: the caller lends its Window and its quad for the whole call.
    let _turned = unsafe { turn(window, quad) };
    unsafe { original(window, quad) }
}

/// Puts the quad back, whose memory is the caller's.
struct Turned {
    quad: *mut [[f32; 4]; 2],
    before: [[f32; 4]; 2],
    _clip: Option<ViewportScope>,
}

impl Drop for Turned {
    fn drop(&mut self) {
        // SAFETY: this ends before the call the quad was lent to does.
        unsafe { self.quad.write_unaligned(self.before) };
    }
}

unsafe fn turn(window: usize, quad: *mut u8) -> Option<Turned> {
    let (site, turn) = SITE.get()?;
    if window == 0 || quad.is_null() {
        return None;
    }
    // SAFETY: the caller lends both, and the locator read where these are in them.
    unsafe {
        let [outer, clip] = runtime::innermost(window)?;
        let quad = quad.add(site.bounds);
        let borders = quad.add(BORDERS).cast::<[f32; 4]>().read_unaligned();
        let quad = quad.cast::<[[f32; 4]; 2]>();
        let before @ [bounds, mut radii] = quad.read_unaligned();
        if borders != [0.0; 4] {
            return None;
        }
        let bounds = turn(bounds, clip)?;
        // From the top left corner on, clockwise.
        radii.rotate_left(1);
        let clip = runtime::use_viewport(window, Some(outer));
        quad.write_unaligned([bounds, radii]);
        Some(Turned {
            quad,
            before,
            _clip: clip,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_paint_quad() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let quad = PaintQuad::locate(&image).expect("paint_quad");
        let mut pins = Pins::open(&image, "surface.paint_quad");
        pins.address("entry", quad.entry);
        pins.pin("bounds_offset", Offset(quad.bounds));
    }
}
