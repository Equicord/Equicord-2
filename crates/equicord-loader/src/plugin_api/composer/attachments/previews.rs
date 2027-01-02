//! Borrow the tile's display size while the native tray owns its preview.
//! A fresh draw starts with no sizes. Never retain a file or image resource.

#[cfg(test)]
#[path = "preview_resources.rs"]
mod resources;
#[cfg(test)]
#[path = "preview_roundtrip.rs"]
mod roundtrip;

use std::ops::ControlFlow;
use std::sync::OnceLock;

use super::{DRAW, Tray};
use crate::plugin_api::composer::loaded;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Addressing, Cond, Mem, Op, Reg, Target};

struct Fields {
    image: usize,
    dimensions: usize,
}

pub(super) struct Preview {
    site: usize,
    tile: usize,
    id: usize,
    fields: Fields,
}

type Tile = extern "C-unwind" fn(usize, *const u8, *const u8, usize, usize, usize, usize, usize) -> usize;
static PREVIEW: OnceLock<Preview> = OnceLock::new();

impl Fields {
    /// # Safety
    /// The native tile is borrowing this preview for the duration of the call.
    unsafe fn read(&self, preview: *const u8) -> Option<[u32; 2]> {
        // SAFETY: the height helper first checks for a resource and its
        // fit routine reads the dimensions only when the tag is Some.
        unsafe {
            if preview.is_null()
                || preview.add(self.image).cast::<usize>().read_unaligned() == 0
                || preview.add(self.dimensions).cast::<u32>().read_unaligned() != 1
            {
                return None;
            }
            let size = preview.add(self.dimensions + 4).cast::<[u32; 2]>().read_unaligned();
            (!size.contains(&0)).then_some(size)
        }
    }
}

impl Preview {
    pub(super) fn install(self, image: &Image) -> Result<(), String> {
        replace_direct_call(image, self.site, self.tile, observe as *const () as usize, || {
            PREVIEW.set(self).map_err(|_| "staged preview already registered")
        })
    }

    /// # Safety
    /// Both arguments are live borrows from the same upload tile call.
    unsafe fn record(&self, row: *const u8, preview: *const u8) {
        DRAW.with_borrow_mut(|frame| {
            let Some(files) = frame.as_mut().and_then(|frame| frame.files.as_mut()) else {
                return;
            };
            // SAFETY: the same tile loads the verified staging key from this row.
            let id = unsafe { row.add(self.id).cast::<u64>().read_unaligned() };
            if let Some(file) = files.iter_mut().find(|file| file.id == id) {
                // SAFETY: the caller owns the preview until the tile returns.
                file.dimensions = unsafe { self.fields.read(preview) };
            }
        });
    }
}

extern "C-unwind" fn observe(
    out: usize,
    row: *const u8,
    preview: *const u8,
    options: usize,
    a: usize,
    b: usize,
    window: usize,
    cx: usize,
) -> usize {
    let layout = PREVIEW.get().expect("registered before the tile is redirected");
    // SAFETY: locate checks the tile's row, preview and argument count. The
    // borrow ends before native rendering can start a nested composer draw.
    unsafe { layout.record(row, preview) };
    // SAFETY: the verified tile still consumes its own arguments exactly once.
    let render: Tile = unsafe { std::mem::transmute(layout.tile) };
    render(out, row, preview, options, a, b, window, cx)
}

// The fit routine skips the same calculation for None, zero width and zero
// height. Its first three guards agree on the layout of the packed option.
fn validates_size(image: &Image, fit: usize) -> bool {
    let mut skip = None;
    let mut count = 0;
    flow::walk(image, fit, fit + 96, |ins, state| {
        if let Op::Branch(target) = ins.op {
            let Some(test) = state.test(ins) else {
                return ControlFlow::Break(false);
            };
            let (cond, rhs) = if count == 0 {
                (Cond::NotEqual, 1)
            } else {
                (Cond::Equal, 0)
            };
            if *skip.get_or_insert(target) != target
                || target <= ins.at
                || test.cond != cond
                || test.and
                || test.rhs != Value::Constant(rhs)
                || loaded(test.lhs, Holder::Argument(1)) != Some((count * 4, 4))
            {
                return ControlFlow::Break(false);
            }
            count += 1;
            if count == 3 {
                return ControlFlow::Break(true);
            }
        }
        ControlFlow::Continue(())
    }) == Some(true)
}

// The tile and its height helper both fit the same optional (width, height).
// The helper guards the image resource and copies the option into argument two.
fn fields(image: &Image, height: usize, tile_calls: &[usize]) -> Option<Fields> {
    let (start, end) = image.function_bounds(height)?;
    let mut resource = None;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Branch(skip) = ins.op
            && let Some(test) = state.test(ins)
            && !test.and
            && test.cond == Cond::Equal
            && test.rhs == Value::Constant(0)
            && let Some((offset, 8)) = loaded(test.lhs, Holder::Argument(0))
        {
            resource = Some((offset, skip));
        }
        let field = |offset, size| {
            let mem = Mem {
                base: Some(Reg(2)),
                offset,
                mode: Addressing::Offset,
            };
            loaded(state.load(mem, 0, size), Holder::Argument(0))
        };
        if let Op::Call(Target::Direct(fit)) = ins.op
            && let Some((resource, skip)) = resource
            && ins.at < skip
            && resource >= 0
            && tile_calls.contains(&fit)
            && matches!(state.argument(1), Value::Stack(_))
            && let Some((tag, 8)) = field(0, 8)
            && tag >= resource + 8
            && field(8, 4) == Some((tag + 8, 4))
            && validates_size(image, fit)
        {
            return ControlFlow::Break(Fields {
                image: resource as usize,
                dimensions: tag as usize,
            });
        }
        ControlFlow::Continue(())
    })
}

// Inline edits share the tile. Only redirect the tray's own iterator, whose
// private callers lead back to the channel query observed by this module.
fn in_tray(image: &Image, site: usize, tray: usize) -> Option<()> {
    let mut function = image.function_start(site)?;
    for _ in 0..4 {
        let [caller] = image.call_refs(function)[..] else {
            return None;
        };
        function = image.function_start(caller)?;
        if function == tray {
            return Some(());
        }
    }
    None
}

pub(super) fn locate(image: &Image, tray: &Tray) -> Result<Preview, String> {
    let tile = tray.tile;
    arguments::forwards(image, tile, 8).map_err(|error| error.describe("upload tile"))?;
    let render = image.function_start(tray.site).ok_or("missing upload tray")?;
    let mut sites = image
        .call_refs(tile)
        .into_iter()
        .filter(|&site| in_tray(image, site, render).is_some());
    let site = sites
        .next()
        .filter(|_| sites.next().is_none())
        .ok_or("missing or ambiguous tray tile")?;
    let (_, end) = image.function_bounds(tile).ok_or("missing tile bounds")?;
    let calls = image.callees(tile, Callees::CALLS);
    let fields = flow::walk(image, tile, end, |ins, state| {
        if let Op::Call(Target::Direct(height)) = ins.op
            && state.argument(0) == Value::Argument(2)
            && let Some(layout) = fields(image, height, &calls)
        {
            return ControlFlow::Break(layout);
        }
        ControlFlow::Continue(())
    })
    .ok_or("missing tile image and optional size")?;
    Ok(Preview {
        site,
        tile,
        id: tray.layout.id,
        fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_api::composer::attachments::{begin_draw, describe, observed, staged_file};

    #[test]
    fn locates_staged_preview_dimensions() {
        use crate::utils::pins::{Offset, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let tray = super::super::locate::tray(&image, composer).unwrap();
        let preview = locate(&image, &tray).unwrap();
        let mut pins = Pins::open(&image, "composer_previews");
        pins.address("site", preview.site);
        pins.address("tile", preview.tile);
        pins.pin("image_offset", Offset(preview.fields.image));
        pins.pin("dimensions_offset", Offset(preview.fields.dimensions));
    }

    fn sample() -> Preview {
        Preview {
            site: 0,
            tile: 0,
            id: 0,
            fields: Fields {
                image: 0,
                dimensions: 8,
            },
        }
    }

    #[test]
    fn staged_preview_dimensions_require_a_ready_resource_and_both_axes() {
        let fields = sample().fields;
        for data in [
            [0u32, 0, 1, 320, 90],
            [1, 0, 0, 320, 90],
            [1, 0, 2, 320, 90],
            [1, 0, 1, 0, 90],
            [1, 0, 1, 320, 0],
        ] {
            // SAFETY: five words cover every resource, tag and dimension read.
            assert_eq!(unsafe { fields.read(data.as_ptr().cast()) }, None);
        }
    }

    #[test]
    fn staged_preview_dimensions_follow_the_row_and_mount_without_changing_staging_identity() {
        let tile = sample();
        let record = |id: u64, width: u32, height: u32| {
            let data = [1, 0, 1, width, height];
            // SAFETY: these synthetic row and preview borrows outlive record.
            unsafe { tile.record((&raw const id).cast(), data.as_ptr().cast()) };
        };
        let stage = || {
            DRAW.with_borrow_mut(|frame| {
                frame.as_mut().unwrap().files = Some(vec![
                    staged_file(0, "same.png", true),
                    staged_file(7, "same.png", false),
                ]);
            })
        };
        let outer = begin_draw(42);
        stage();
        record(7, 320, 90);
        record(12, 1, 1);
        {
            let _side = begin_draw(24);
            stage();
            record(7, 48, 24);
            assert_eq!(observed(24).unwrap()[1].dimensions, Some([48, 24]));
        }
        let files = observed(42).unwrap();
        let metadata = describe(&files);
        assert!(metadata[0].get("width").is_none());
        assert_eq!(metadata[1]["width"], 320);
        assert_eq!(metadata[1]["height"], 90);
        assert_ne!(files[1], staged_file(7, "same.png", false));
        assert!(files[1].same_file(&staged_file(7, "same.png", false)));
        assert!(!files[1].same_file(&staged_file(7, "same.png", true)));
        drop(outer);
        let _remount = begin_draw(42);
        stage();
        assert_eq!(observed(42).unwrap()[1].dimensions, None);
    }
}
