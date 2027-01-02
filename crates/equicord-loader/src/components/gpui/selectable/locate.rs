//! TextRegion owns the selection state, focus and copy actions. The content is
//! one SelectableText, with the byte ranges Conjure uses for syntax colors.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use super::{Highlight, Region, Text};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{self, Op, Target};

#[derive(Debug)]
pub(super) struct Builders {
    pub new: usize,
    pub highlights: usize,
    pub into_any: usize,
    pub region: usize,
}

fn references(image: &Image, name: &[u8]) -> BTreeSet<usize> {
    image
        .find(name)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

// RenderOnce takes an Option<TextRegion>, moves the nonempty tag and the
// rest of the object, then passes Window and App through to render. The Div
// conversion after that must be the same one we use for ordinary children.
fn render_once(image: &Image, callback: usize, div: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(callback)?;
    let mut moved = false;
    let mut render = None;
    flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(target)) = insn.op {
            if state.argument(2) == Value::Constant((size_of::<Region>() - 1) as u64) {
                moved = true;
            } else if moved && state.argument(2) == Value::Argument(2) && state.argument(3) == Value::Argument(3) {
                render = Some((target, state.argument(0)));
            } else if let Some((render, output @ Value::Stack(_))) = render
                && state.argument(0) == Value::Argument(0)
                && state.argument(1) == output
                && (target == div
                    || matches!(ops::code(image, target, target + 8).first().map(|i| i.op),
                        Some(Op::Jump(Target::Direct(to))) if to == div))
            {
                return ControlFlow::Break(render);
            }
        }
        ControlFlow::Continue(())
    })
}

fn region(image: &Image, div: usize) -> Result<usize, &'static str> {
    let held = references(image, b"discord_desktop_app_api::ui::text_region::Held");
    let wrappers = image.functions_in_file(b"src/ui/text_region.rs");
    let mut regions = BTreeSet::new();
    for method in references(image, b"discord_desktop_app_api::ui::text_region::TextRegion") {
        let Some((start, end)) = image.function_bounds(method) else {
            continue;
        };
        for (_, table) in flow::addresses(image, start, end) {
            let Some(callback) = image.slot(table + 3 * size_of::<usize>(), Slots::InCode) else {
                continue;
            };
            let Some(render) = render_once(image, callback, div) else {
                continue;
            };
            // Window::use_state obtains Held under the supplied ElementId.
            // The child moves into DocScope and SelectionScope, the wrapper
            // attaches the native focus/actions, and the temporary Held drops.
            let calls = image.callees(render, Callees::CODE_CALLS);
            let [resolve, _, _, wrap, _] = calls[..] else {
                continue;
            };
            if !held.contains(&resolve) || !wrappers.iter().any(|&(at, _)| at == wrap) {
                continue;
            }
            let Some((start, end)) = image.function_bounds(render) else {
                continue;
            };
            let mut halves = Vec::new();
            flow::walk::<()>(image, start, end, |insn, state| {
                if let Op::Load { mem, size: 16, .. } = insn.op
                    && let Value::Offset {
                        from: Holder::Argument(1),
                        offset,
                    } = state.address(mem, 0)
                {
                    halves.push(offset as usize);
                }
                ControlFlow::Continue(())
            });
            let at = std::mem::offset_of!(Region, child);
            if halves == [at, at + 16] {
                regions.insert(render);
            }
        }
    }
    let mut regions = regions.into_iter();
    match (regions.next(), regions.next()) {
        (Some(render), None) => Ok(render),
        _ => Err("missing or ambiguous TextRegion render"),
    }
}

// Verify the foreground initializer itself. It resolves a color into the
// stack payload just after Some, writes the default tags, then copies the
// style after the two range endpoints. Refuse any layout change.
fn foreground(image: &Image, build: usize) -> bool {
    let Some((start, end)) = image.function_bounds(build) else {
        return false;
    };
    let mut tags = BTreeSet::new();
    let mut color = None;
    flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Call(_) => {
                color = Some(state.argument(0));
                tags.clear();
            }
            Op::Store { src, mem, size, .. } => {
                if let (Value::Stack(at), Value::Constant(tag)) = (state.address(mem, 0), state.operand(src)) {
                    tags.insert((at, size, tag));
                }
            }
            Op::Copy {
                src, count, size: 8, ..
            } => {
                if let Value::Stack(base) = state.value(src)
                    && state.value(count) == Value::Constant((size_of::<Highlight>() / 8 - 2) as u64)
                    && color == Some(Value::Stack(base + 4))
                    && Highlight::TAGS
                        .iter()
                        .all(|&(at, width, tag)| tags.contains(&(base + at, width, tag)))
                {
                    return ControlFlow::Break(());
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

fn highlighted_text(image: &Image, new: usize, highlights: usize) -> bool {
    let Some((start, end)) = image.function_bounds(new) else {
        return false;
    };
    let mut caller = false;
    flow::walk_with_output::<()>(image, start, end, |insn, state| {
        if let Op::Store { mem, src, size: 8, .. } = insn.op
            && let Value::Offset {
                from: Holder::Output,
                offset,
            } = state.address(mem, 0)
            && offset == (size_of::<Text>() - 8) as i64
            && state.operand(src) == Value::Argument(1)
        {
            caller = true;
        }
        ControlFlow::Continue(())
    });
    let Some((start, end)) = image.function_bounds(highlights) else {
        return false;
    };
    let mut stride = false;
    flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::ShiftLeft { src, by, .. } if 1usize.checked_shl(by.into()) == Some(size_of::<Highlight>()) => {
                stride = state.value(src)
                    == Value::Loaded {
                        from: Holder::Argument(2),
                        offset: 16,
                        size: 8,
                    };
            }
            Op::Copy { count, size: 8, .. }
                if caller && stride && state.value(count) == Value::Constant((size_of::<Text>() / 8) as u64) =>
            {
                return ControlFlow::Break(());
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

fn text(image: &Image) -> Result<[usize; 3], &'static str> {
    let locations = image.locations_in_file(b"src/features_ui/conjure/timeline.rs");
    let mut candidates = BTreeSet::new();
    for into_any in references(image, b"mana_gpui::components::selectable::SelectableText") {
        for site in image.callers(into_any) {
            let Some((start, end)) = image.function_bounds(site) else {
                continue;
            };
            let calls = image.branches_of(start, Callees::CODE_CALLS);
            let Some([(_, new), (_, highlights), _]) = calls.windows(3).find(|calls| calls[2].0 == site) else {
                continue;
            };
            if !highlighted_text(image, *new, *highlights) {
                continue;
            }
            let mut chain = Vec::new();
            flow::walk::<()>(image, start, end, |insn, state| {
                if let Op::Call(Target::Direct(target)) = insn.op {
                    let loc = state.argument(if target == *highlights { 3 } else { 2 });
                    if matches!(loc, Value::Address(at) if locations.contains(&at)) {
                        chain.push((target, state.argument(0), state.argument(1)));
                    }
                }
                ControlFlow::Continue(())
            });
            if chain.windows(3).any(|c| {
                [c[0].0, c[1].0, c[2].0] == [*new, *highlights, into_any]
                    && matches!(c[0].1, Value::Stack(_))
                    && c[0].1 == c[1].2
                    && matches!(c[1].1, Value::Stack(_))
                    && c[1].1 == c[2].2
            }) {
                candidates.insert(([*new, *highlights, into_any], start));
            }
        }
    }
    let mut candidates = candidates.into_iter();
    let (Some((builders, timeline)), None) = (candidates.next(), candidates.next()) else {
        return Err("missing or ambiguous SelectableText builder chain");
    };
    for collect in image.callees(timeline, Callees::CODE_CALLS) {
        let calls = image.callees(collect, Callees::CODE_CALLS);
        if let [_, initialize, _] = calls[..]
            && foreground(image, initialize)
        {
            return Ok(builders);
        }
    }
    Err("unknown selectable foreground style")
}

pub(super) fn locate(image: &Image, div: usize) -> Result<Builders, &'static str> {
    let region = region(image, div)?;
    let [new, highlights, into_any] = text(image)?;
    Ok(Builders {
        new,
        highlights,
        into_any,
        region,
    })
}

#[test]
fn modal_code_locates_native_text_region_and_highlights() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let div = super::super::locate::basics(&image).unwrap().into_any;
    let builders = locate(&image, div).unwrap();
    assert!(region(&image, 0).is_err());
    let mut pins = crate::utils::pins::Pins::open(&image, "modal_code");
    pins.address("text", builders.new);
    pins.address("highlights", builders.highlights);
    pins.address("into_any", builders.into_any);
    pins.address("region", builders.region);
}
