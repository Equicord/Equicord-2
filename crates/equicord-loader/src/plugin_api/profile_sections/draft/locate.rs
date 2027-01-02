//! Tie the Bio control and its Weak editor reference to the field constructor.
//! That constructor and the live preview share a three-string draft reader.

use std::ops::ControlFlow;

use crate::plugin_api::profile_sections::{function_using, functions_referencing, leyline};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Reg, Target};

// RcBox strong and weak counts, then the RefCell borrow flag.
const HEADER: usize = size_of::<[usize; 3]>();

pub(super) struct Targets {
    pub panel: usize,
    pub resolve: usize,
    pub weak: usize,
    pub target: usize,
    pub client: usize,
    pub original: usize,
}

fn load(from: Holder, offset: usize) -> Value {
    Value::Loaded {
        from,
        offset: offset as i64,
        size: 8,
    }
}

fn field(from: Holder, offset: usize) -> Value {
    Value::Offset {
        from,
        offset: offset as i64,
    }
}

// The Bio label chooses main or server from this upgraded Weak<RefCell<_>>.
fn reads_target(image: &Image, function: usize) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(function)?;
    let mut strong = None;
    flow::walk(image, start, end, |insn, state| {
        if let Op::Load { dst, mem, size: 8, .. } = insn.op
            && let Value::Loaded {
                from:
                    base @ Holder::Loaded {
                        from: Root::Argument(0),
                        offset: weak,
                    },
                offset,
                ..
            } = state.load(mem, 0, 8)
        {
            if offset == 0 {
                strong = Some(base);
            } else if strong == Some(base)
                && dst == Reg(2)
                && offset >= (HEADER + 8) as i64
                && weak >= 0
                && weak % 8 == 0
                && offset % 8 == 0
                && state.value(Reg(0)) == load(base, offset as usize - 8)
            {
                return ControlFlow::Break((weak as usize, offset as usize - 8));
            }
        }
        ControlFlow::Continue(())
    })
}

// The editor constructor starts at the Rc allocation. The preview gets
// &Draft itself. Require both callers to address the same fields.
fn preview_reader(image: &Image, preview: usize, target: usize) -> Option<(usize, usize, usize)> {
    let (start, end) = image.function_bounds(preview)?;
    let draft = Holder::Argument(1);
    flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(read)) = insn.op
            && matches!(state.argument(0), Value::Stack(_))
            && let Value::Offset {
                from: Holder::Argument(1),
                offset: client,
            } = state.argument(1)
            && state.argument(2) == load(draft, target - HEADER)
            && state.argument(3) == load(draft, target + 8 - HEADER)
            && let Value::Offset {
                from: Holder::Argument(1),
                offset: original,
            } = state.argument(4)
            && original >= 0
            && original % 8 == 0
            && client >= 0
            && client % 8 == 0
            && three_strings(image, read)
        {
            return ControlFlow::Break((read, client as usize + HEADER, original as usize + HEADER));
        }
        ControlFlow::Continue(())
    })
}

// Each field clones a pending value or the matching original. The three
// originals are borrowed and the three fresh String lengths go to the caller.
fn three_strings(image: &Image, read: usize) -> bool {
    let Some((start, end)) = image.function_bounds(read) else {
        return false;
    };
    let calls = image.branches(start, end, Callees::CODE_CALLS);
    let [get, copies @ .., release] = calls.as_slice() else {
        return false;
    };
    if copies.len() != 6 || !copies.iter().all(|c| c.1 == copies[0].1) || get.1 == release.1 {
        return false;
    }
    let mut inputs = Vec::new();
    let mut lengths = Vec::new();
    let mut client = false;
    flow::walk(image, start, end, |insn, state| {
        if insn.at == get.0 {
            client = (0..3).all(|i| state.argument(i) == Value::Argument(i as u8 + 1));
        }
        if insn.op == Op::Call(Target::Direct(copies[0].1)) {
            inputs.push(state.argument(1));
        }
        if let Op::Store { mem, size: 8, .. } = insn.op
            && let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.address(mem, 0)
        {
            lengths.push(offset);
        }
        if insn.op == Op::Return {
            return ControlFlow::Break(state.value(Reg(0)) == Value::Argument(0));
        }
        ControlFlow::Continue(())
    }) == Some(true)
        && client
        && lengths == [16, 40, 64]
        && inputs.len() == 6
        && inputs[1] == Value::Argument(4)
        && inputs[3] == field(Holder::Argument(4), 24)
        && inputs[5] == field(Holder::Argument(4), 48)
}

pub(super) fn locate(image: &Image) -> Result<Targets, String> {
    let panel = function_using(image, b"profile-edit-bio-section")?;
    if function_using(image, b"pe-bio-field")? != panel {
        return Err("missing profile editor Bio input".into());
    }
    let fields = image.functions_in_file(b"discord-desktop-profile-view/src/editor/fields.rs");
    if fields.is_empty() {
        return Err("missing profile editor field locations".into());
    }
    let calls = image.branches_of(panel, Callees::CODE_CALLS);
    let mut accessors = calls.iter().filter_map(|&(site, call)| {
        fields.iter().find(|&&(at, _)| at == call)?;
        Some((site, reads_target(image, call)?))
    });
    let (accessor, (weak, target)) = accessors.next().ok_or("missing editor target accessor")?;
    if accessors.next().is_some() {
        return Err("ambiguous editor target".into());
    }
    let (start, end) = image.function_bounds(panel).ok_or("missing Bio renderer")?;
    let mut view = false;
    let append = flow::walk(image, start, end, |insn, state| {
        if insn.at == accessor {
            view = state.argument(0) == Value::Argument(0);
        }
        if view
            && insn.op == Op::Return
            && let Value::Returned(Some(function)) = state.value(Reg(0))
        {
            return ControlFlow::Break(function);
        }
        ControlFlow::Continue(())
    })
    .ok_or("Bio does not return a child tree")?;
    leyline::box_builder(image, append)?;

    let mut previews = functions_referencing(image, b"USER_PROFILE_EDITING_SERVER_BIO")
        .into_iter()
        .filter_map(|preview| preview_reader(image, preview, target));
    let (resolve, client, original) = previews.next().ok_or("missing three-field profile preview reader")?;
    if previews.next().is_some() {
        return Err("ambiguous profile preview reader".into());
    }
    let draft = Holder::Loaded {
        from: Root::Argument(1),
        offset: 0,
    };
    let mut readers = fields.into_iter().filter_map(|(start, end)| {
        flow::walk(image, start, end, |insn, state| {
            if insn.op == Op::Call(Target::Direct(resolve))
                && matches!(state.argument(0), Value::Stack(_))
                && state.argument(1) == field(draft, client)
                && state.argument(2) == load(draft, target)
                && state.argument(3) == load(draft, target + 8)
                && state.argument(4) == field(draft, original)
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
    });
    readers
        .next()
        .ok_or("draft field constructor does not agree with the preview")?;
    if readers.next().is_some() {
        return Err("ambiguous profile text reader".into());
    }
    arguments::forwards(image, panel, 2).map_err(|e| e.describe("profile Bio"))?;
    arguments::forwards(image, resolve, 5).map_err(|e| e.describe("profile text reader"))?;
    Ok(Targets {
        panel,
        resolve,
        weak,
        target,
        client,
        original,
    })
}
