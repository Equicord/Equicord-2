use std::ops::ControlFlow;

use super::{Layout, Removal, Tray};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::composer::loaded;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{self, Cond, Op, Operand, Reg, Target};

// The native tray can omit one upload. Its retain predicate reads a u64 from
// each row, advances by the row size, and moves whole rows to close the gap.
fn rows(image: &Image, filter: usize) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(filter)?;
    let code = ops::code(image, start, end);
    let mut matches = code.windows(2).filter_map(|pair| {
        let Op::Load {
            dst: key, mem, size: 8, ..
        } = pair[0].op
        else {
            return None;
        };
        let Op::Compare {
            lhs: Operand::Reg(lhs),
            rhs: Operand::Mem(_),
        } = pair[1].op
        else {
            return None;
        };
        let base = mem.base?;
        if lhs != key || mem.offset <= 0 {
            return None;
        }
        let stride = code.iter().find_map(|ins| {
            if let Op::Add { dst, src, imm } = ins.op
                && src == base
                && dst == base
                && imm >= mem.offset + 8
            {
                return Some(imm);
            }
            None
        })?;
        let scales = code
            .iter()
            .any(|ins| matches!(ins.op,Op::Multiply {by: Operand::Imm(bytes),..} if bytes==stride));
        let copies = code.windows(2).any(|pair| {
            matches!(pair[0].op,Op::Immediate {dst:Reg(8),value} if value == stride as u64)
                && matches!(pair[1].op, Op::Call(_))
        });
        (scales && copies).then_some((mem.offset as usize, stride as usize))
    });
    matches.next().filter(|_| matches.next().is_none())
}

// The media tile reads the staging key then classifies the file using its
// name and optional MIME type. The tile also clones the same name for display.
fn filename(image: &Image, tile: usize, id: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(tile)?;
    let field = |value| {
        loaded(value, Holder::Argument(1))
            .filter(|&(_, size)| size == 8)
            .map(|(offset, _)| offset)
    };
    let mut row = None;
    let (name, reg) = flow::walk(image, start, end, |ins, state| {
        if let Op::Load { mem, size: 8, .. } = ins.op
            && field(state.load(mem, 0, 8)) == Some(id as i64)
        {
            row = mem.base;
        }
        if let Op::Call(_) = ins.op
            && let Some(reg) = row
            && let Some(ptr) = field(state.argument(0))
            && ptr >= 8
            && field(state.argument(1)) == Some(ptr + 8)
            && field(state.argument(3)) == Some(ptr + 32)
        {
            return ControlFlow::Break((ptr, reg));
        }
        ControlFlow::Continue(())
    })?;
    ops::code(image, start, end)
        .iter()
        .any(|ins| matches!(ins.op, Op::Add {src, imm, ..} if src == reg && imm == name - 8))
        .then_some(name as usize)
}

// The tile conditionally builds a localized spoiler badge, then passes
// the same flag alongside the staging key to its action buttons.
fn spoiler(image: &Image, tile: usize, id: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(tile)?;
    let row = Holder::Argument(1);
    let mut guard = None;
    let mut badge = None;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Branch(skip) = ins.op
            && skip > ins.at
            && let Some(test) = state.test(ins)
            && test.cond == Cond::NotEqual
            && !test.and
            && test.size == 1
            && test.rhs == Value::Constant(1)
            && let Some((offset, 1)) = loaded(test.lhs, row)
        {
            guard = Some((skip, offset));
        }
        if let Op::Call(_) = ins.op {
            if let Some((skip, offset)) = guard
                && ins.at < skip
                && let Value::Address(key) = state.argument(1)
                && state.argument(2) == Value::Constant(7)
                && image.read(key, 7) == Some(b"SPOILER")
            {
                badge = Some(offset);
            }
            if let Some(offset) = badge
                && loaded(state.argument(1), row) == Some((id as i64, 8))
                && loaded(state.argument(2), row) == Some((offset, 1))
            {
                return ControlFlow::Break(offset as usize);
            }
        }
        ControlFlow::Continue(())
    })
}

pub(super) fn tray(image: &Image, composer: usize) -> Result<Tray, String> {
    let areas = functions_referencing(image, b"attachment-area");
    let [area] = areas.into_iter().collect::<Vec<_>>()[..] else {
        return Err("attachment area missing or ambiguous".into());
    };
    let renderers = image
        .call_refs(area)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect::<Vec<_>>();
    let mut render = image
        .callees(composer, Callees::CALLS)
        .into_iter()
        .filter(|at| renderers.contains(at));
    let Some(start) = render.next().filter(|_| render.next().is_none()) else {
        return Err("composer attachment tray missing or ambiguous".into());
    };
    let (_, end) = image.function_bounds(start).ok_or("tray has no bounds")?;
    let mut query = None;
    let (site, getter, filter) = flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op {
            if let Some((site, getter, out)) = query
                && state.argument(0) == Value::Stack(out)
                && matches!(state.argument(1), Value::Stack(_))
            {
                return ControlFlow::Break((site, getter, at));
            }
            if let Value::Stack(out) = state.argument(0)
                && matches!(state.argument(1), Value::Returned(Some(_)))
                && state.argument(2) == Value::Argument(2)
            {
                query = Some((ins.at, at, out));
            }
        }
        ControlFlow::Continue(())
    })
    .ok_or("channel upload query and filter missing")?;
    arguments::forwards(image, getter, 3).map_err(|err| err.describe("channel uploads"))?;
    let (id, stride) = rows(image, filter)
        .ok_or_else(|| format!("upload row size and key not found in {:#x}", filter - image.base))?;
    let tiles = functions_referencing(image, b"tile-media");
    let [tile] = tiles.into_iter().collect::<Vec<_>>()[..] else {
        return Err("upload tile missing or ambiguous".into());
    };
    let name = filename(image, tile, id)
        .filter(|&name| name + 16 <= stride)
        .ok_or("upload filename missing")?;
    let spoiler = spoiler(image, tile, id)
        .filter(|&offset| offset < stride && !(id..id + 8).contains(&offset) && !(name..name + 16).contains(&offset));
    Ok(Tray {
        site,
        getter,
        tile,
        layout: Layout {
            id,
            name,
            stride,
            spoiler,
        },
    })
}

// The tray's keyboard handler collects the ordered keys, drops the native
// vector and uses those keys to choose a neighbor after deleting a file.
fn key_query(image: &Image, handler: usize, end: usize, tray: &Tray) -> Option<(usize, usize, i64)> {
    let mut result = None;
    let mut sized = false;
    flow::walk(image, handler, end, |ins, state| {
        match ins.op {
            Op::Call(Target::Direct(at))
                if at == tray.getter
                    && let Value::Stack(out) = state.argument(0)
                    && let Value::Returned(Some(client)) = state.argument(1)
                    && let Some((channel, 8)) = loaded(state.argument(2), Holder::Argument(0)) =>
            {
                result = Some((out, client, channel));
            }
            Op::Multiply {
                src,
                by: Operand::Imm(size),
                ..
            } if size == tray.layout.stride as i64
                && let Some((length, 8)) = loaded(state.operand(src), Holder::Stack)
                && result.is_some_and(|(out, _, _)| length == out + 16) =>
            {
                sized = true;
            }
            Op::Call(Target::Direct(at))
                if sized
                    && let Some((out, client, channel)) = result
                    && state.argument(0) == Value::Stack(out) =>
            {
                return ControlFlow::Break((client, at, channel));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
}

// The pane action removes exactly one key through uploads.rs, evicts that
// key's local tile state and notifies the pane. The clear-all and spoiler
// actions have different signatures or use a different client operation.
pub(super) fn removal(image: &Image, composer: usize, tray: &Tray) -> Result<Removal, String> {
    let handlers = image.functions_at_column(b"src/chat/pane_tray.rs", 60);
    let [(handler, end)] = handlers[..] else {
        return Err("tray keyboard handler missing or ambiguous".into());
    };
    let (client, release, channel) = key_query(image, handler, end, tray)
        .filter(|&(_, release, channel)| channel >= 0 && image.callees(composer, Callees::CALLS).contains(&release))
        .ok_or("tray key vector lifetime unknown")?;
    let operations = image.functions_at_column(b"src/ops/uploads.rs", 17);
    let mut methods = Vec::new();
    for method in image.callees(handler, Callees::CALLS) {
        let Some((start, end)) = image.function_bounds(method) else {
            continue;
        };
        let mut tag = None;
        let mut context = None;
        let mut client_call = false;
        let found = flow::walk(image, start, end, |ins, state| {
            match ins.op {
                Op::Compare {
                    lhs: Operand::Mem(mem),
                    rhs: Operand::Imm(1),
                } if let Some((offset, 4)) = loaded(state.load(mem, 0, 4), Holder::Argument(0))
                    && offset >= 0 =>
                {
                    tag = Some(offset as usize);
                }
                Op::Call(Target::Direct(at)) if state.argument(0) == Value::Argument(2) => context = Some(at),
                Op::Call(Target::Direct(at))
                    if at == client && context.is_some() && state.argument(0) == Value::Returned(context) =>
                {
                    client_call = true
                }
                Op::Call(Target::Direct(at))
                    if client_call
                        && state.argument(0) == Value::Returned(Some(client))
                        && loaded(state.argument(1), Holder::Argument(0)) == Some((channel, 8))
                        && state.argument(2) == Value::Argument(1)
                        && operations.iter().any(|&(entry, _)| entry == at)
                        && let (Some(tag), Some(context)) = (tag, context) =>
                {
                    return ControlFlow::Break((method, tag, context));
                }
                _ => {}
            }
            ControlFlow::Continue(())
        });
        methods.extend(found);
    }
    let [(method, tag, context)] = methods[..] else {
        return Err("single-file pane action missing or ambiguous".into());
    };
    for (at, count) in [(method, 3), (context, 1), (release, 1)] {
        arguments::forwards(image, at, count).map_err(|err| err.describe("tray action"))?;
    }
    arguments::forwards_leaf(image, client, 1).map_err(|err| err.describe("upload client"))?;
    Ok(Removal {
        tray: *tray,
        method,
        context,
        client,
        release,
        tag,
        channel: channel as usize,
    })
}
