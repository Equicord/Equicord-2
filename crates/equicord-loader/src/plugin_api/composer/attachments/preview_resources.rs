//! Offline ownership proof only. No file, native image or renderer is opened.
use std::collections::BTreeSet;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};

use super::{Preview, locate};
use crate::components::gpui;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Operand, Target};
use std::ops::ControlFlow;

// Both the borrowed-preview clone and its drop visit the same three Arcs.
// The two nullable members have a test and a skip before touching the count.
fn counted_fields(image: &Image, at: usize, change: Mnemonic) -> BTreeSet<usize> {
    let code: Vec<_> = Decoder::with_ip(64, image.read(at, 128).unwrap(), at as u64, DecoderOptions::NONE)
        .into_iter()
        .take_while(|i| i.mnemonic() != Mnemonic::Ret)
        .collect();
    code.iter()
        .enumerate()
        .filter_map(|(index, i)| {
            if !i.has_lock_prefix() || i.mnemonic() != change || i.memory_displacement64() != 0 {
                return None;
            }
            let load = code[..index].iter().rev().take(3).find(|load| {
                load.code() == Code::Mov_r64_rm64
                    && load.op0_register() == i.memory_base()
                    && load.memory_base() != Register::None
            })?;
            Some(load.memory_displacement64() as usize)
        })
        .collect()
}

// A missing preview uses the outer option's third tag. On a hit, every
// byte of the native record is moved to the stack argument passed to tile.
fn clone_and_drop(image: &Image, preview: &Preview) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(preview.site)?;
    let mut candidate = None;
    let mut clone = None;
    let mut input = None;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Compare {
            lhs: Operand::Mem(mem),
            rhs: Operand::Imm(2),
        } = ins.op
            && let Some((copy, out)) = candidate
            && state.address(mem, 0) == Value::Stack(out + preview.fields.dimensions as i64)
        {
            clone = Some(copy);
        }
        if let Op::Call(Target::Direct(target)) = ins.op {
            if ins.at == preview.site {
                input = Some(state.argument(2));
            } else if let Some(Value::Stack(stack)) = input
                && let Some(copy) = clone
                && state.argument(0) == Value::Stack(stack)
            {
                return ControlFlow::Break((copy, target));
            }
            candidate = match state.argument(0) {
                Value::Stack(out) => Some((target, out)),
                _ => None,
            };
        }
        ControlFlow::Continue(())
    })
}

// On a static preview, the image is borrowed through the first capture.
// The returned image source becomes the third argument of tile-live, with
// its optional live player absent. The constructor then owns the source.
fn static_source(image: &Image, draw: usize, live: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(draw)?;
    let mut converted = None;
    flow::walk(image, start, end, |ins, state| {
        let Op::Call(Target::Direct(target)) = ins.op else {
            return ControlFlow::Continue(());
        };
        if target == live
            && state.argument(3) == Value::Constant(0)
            && let Some((convert, source)) = converted
            && state.argument(2) == source
        {
            return ControlFlow::Break(convert);
        }
        converted = match (state.argument(0), state.argument(1)) {
            (
                source @ Value::Stack(_),
                Value::Loaded {
                    from:
                        Holder::Loaded {
                            from: Root::Argument(2),
                            offset: 0,
                        },
                    offset: 0,
                    size: 8,
                },
            ) => Some((target, source)),
            _ => None,
        };
        ControlFlow::Continue(())
    })
}

#[test]
fn staged_preview_resource_uses_the_native_clone_drop_and_static_image_source() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
    let tray = super::super::locate::tray(&image, composer).unwrap();
    let removal = super::super::locate::removal(&image, composer, &tray).unwrap();
    let preview = locate(&image, &tray).unwrap();
    let calls = |at| image.callees(at, Callees::CALLS);
    let (copy, drop_record) = clone_and_drop(&image, &preview).expect("tile preview clone and drop");
    arguments::forwards_leaf(&image, copy, 2).unwrap();
    arguments::forwards(&image, drop_record, 1).unwrap();
    assert!(calls(removal.method).contains(&drop_record));
    let refs = BTreeSet::from([0, preview.fields.image, preview.fields.image + size_of::<usize>()]);
    assert_eq!(counted_fields(&image, copy, Mnemonic::Inc), refs);
    assert_eq!(counted_fields(&image, drop_record, Mnemonic::Dec), refs);

    let live = functions_referencing(&image, b"tile-live");
    let [live] = live.into_iter().collect::<Vec<_>>()[..] else {
        panic!("missing unique tile-live")
    };
    let sites = image.call_refs(live);
    let mut renderers = calls(preview.tile).into_iter().filter(|&draw| {
        sites
            .iter()
            .filter(|&&at| image.function_start(at) == Some(draw))
            .count()
            == 2
    });
    let draw = renderers.next().expect("both live and static upload previews");
    assert_eq!(renderers.next(), None);
    let convert = static_source(&image, draw, live).expect("static image source from the preview capture");
    arguments::forwards(&image, convert, 2).unwrap();

    // Confirm the image constructor initializes the same Interactivity and
    // the resulting Img is moved into the same AnyElement as GPUI raster.add.
    let raster = gpui::locate::tested_raster(&image).unwrap();
    let add = calls(raster.add);
    let create = calls(raster.construct);
    let [copy_bytes, into_any, ..] = add[..] else {
        panic!("native Img conversion")
    };
    let images: Vec<_> = calls(live).into_iter().filter(|&at| {
        matches!(calls(at).as_slice(), [initialize, copy] if create.contains(initialize) && *copy == copy_bytes)
    }).collect();
    let [new] = images[..] else {
        panic!("missing unique native Img constructor")
    };
    arguments::forwards(&image, new, 3).unwrap();
    assert!(calls(live).into_iter().any(|at| calls(at) == [copy_bytes, into_any]));
}
