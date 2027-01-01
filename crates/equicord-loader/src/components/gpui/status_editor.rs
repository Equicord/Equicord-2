use std::ops::ControlFlow;

use super::EntityLookup;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{Op, Target};

#[derive(Debug, PartialEq)]
pub(super) struct Editor {
    pub render: usize,
    pub caller: usize,
    pub body: usize,
    pub save: usize,
    pub field: usize,
    pub timer: usize,
}

fn fields(image: &Image, start: usize, lookup: EntityLookup, render: bool) -> Option<(usize, usize)> {
    let (_, end) = image.function_bounds(start)?;
    let model = u8::from(render && !image.arm64);
    let context = model + if render { 2 } else { 1 };
    let mut handles = Vec::new();
    let mut reads = Vec::new();
    let mut checks = Vec::new();
    let mut timers = Vec::new();
    let load = |value| match value {
        Value::Loaded {
            from: Holder::Argument(n),
            offset,
            size,
        } if n == model => Some((offset, size)),
        _ => None,
    };
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Load { mem, size, .. } = ins.op
            && let Some(read) = load(state.load(mem, 0, size))
        {
            reads.push(read);
        }
        if let Some(test) = state.test(ins)
            && let Some((at, _)) = load(test.lhs)
        {
            checks.push((at, test.rhs));
        }
        let dest = match ins.op {
            Op::Call(Target::Direct(dest)) => Some(dest),
            Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InImage),
            _ => None,
        };
        let Some(dest) = dest else {
            return ControlFlow::Continue(());
        };
        if dest == lookup.function {
            let map = Value::Offset {
                from: Holder::Loaded {
                    from: Root::Argument(context),
                    offset: 0,
                },
                offset: lookup.entities as i64,
            };
            if state.argument(0) == map
                && let Some((field, 4)) = load(state.argument(1))
                && load(state.argument(2)) == Some((field + 4, 4))
            {
                handles.push(field);
            }
        } else if render
            && let Some((at, 1 | 4)) = load(state.argument(usize::from(!image.arm64)))
            && let Some((start, end)) = image.function_bounds(dest)
            && flow::addresses(image, start, end).iter().any(|&(_, addr)| {
                let key = b"CUSTOM_STATUS_DONT_CLEAR";
                image.read(addr, key.len()) == Some(key)
            })
        {
            timers.push(at);
        }
        ControlFlow::Continue(())
    });
    let &field = handles.first()?;
    let expected = if render { 2 } else { 1 };
    if handles.len() != expected
        || handles.iter().any(|&at| at != field)
        || !checks.contains(&(0, Value::Constant(2)))
        || !checks.contains(&(16, Value::Constant(0)))
        || !reads.contains(&(24, 8))
    {
        return None;
    }
    let timer = if render {
        let [timer] = timers[..] else { return None };
        timer
    } else {
        if !reads.contains(&(8, 8)) || !reads.contains(&(32, 1)) {
            return None;
        }
        let &(timer, _) = reads
            .iter()
            .find(|&&(at, size)| at > field && size == 1 && reads.contains(&(at + 1, 1)))?;
        timer
    };
    (field >= 40 && timer > field + 32).then_some((field as usize, timer as usize))
}

pub(super) fn locate(image: &Image, lookup: EntityLookup, child: usize) -> Result<Editor, String> {
    let renders = functions_referencing(image, b"cs-save");
    let inputs = functions_referencing(image, b"custom-status-input");
    let mut candidates = renders.intersection(&inputs);
    let (&render, None) = (candidates.next().ok_or("status editor missing")?, candidates.next()) else {
        return Err("ambiguous status editor".into());
    };
    let caller = image.only_caller(render).ok_or("status editor caller not unique")?;
    arguments::forwards(image, render, if image.arm64 { 3 } else { 4 }).map_err(|err| err.describe("status editor"))?;
    let (_, end) = image.function_bounds(render).ok_or("status editor has no bounds")?;
    let labels = flow::addresses(image, render, end);
    let at = |name: &[u8]| {
        labels
            .iter()
            .find(|(_, addr)| image.read(*addr, name.len()) == Some(name))
            .map(|&(site, _)| site)
    };
    let input = at(b"cs-input").ok_or("status input missing")?;
    let button = at(b"cs-save").ok_or("status save missing")?;
    let rows: Vec<_> = image
        .branches_of(render, Callees::DIRECT_AND_SLOT_CALLS)
        .into_iter()
        .filter(|&(site, target)| target == child && (input..button).contains(&site))
        .collect();
    let [_, (body, _)] = rows[..] else {
        return Err(format!("status body has {} rows", rows.len()));
    };
    let (field, timer) = fields(image, render, lookup, true).ok_or("status fields missing")?;
    let mut saves: Vec<_> = functions_referencing(image, b"custom-status")
        .into_iter()
        .flat_map(|close| image.callers(close))
        .filter_map(|site| image.function_start(site))
        .filter(|&start| {
            image
                .callees(start, Callees::DIRECT_AND_SLOT_CALLS)
                .contains(&lookup.function)
        })
        .filter(|&start| fields(image, start, lookup, false) == Some((field, timer)))
        .collect();
    saves.sort_unstable();
    saves.dedup();
    let [save] = saves[..] else {
        return Err(format!("{} matching status saves", saves.len()));
    };
    Ok(Editor {
        render,
        caller,
        body,
        save,
        field,
        timer,
    })
}
