use std::ops::ControlFlow;

use super::{Action, Bar};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::composer::{Fields, PANE_TYPE, loaded, owner};
use crate::utils::arguments::{self, Abi};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{self, Op, Operand, Target};

// RecordingBar is only returned when the active recording has both this
// client and this channel. A missing entity or either mismatch clears the tag.
pub(super) fn bar(image: &Image, composer: usize, fields: &Fields) -> Result<Bar, String> {
    let named = functions_referencing(image, b"discord_desktop_chat::voice_messages::recorder::RecordingBar");
    let entries: Vec<_> = image
        .branches_of(composer, Callees::CALLS)
        .into_iter()
        .filter(|&(_, at)| named.contains(&at) && image.callees(at, Callees::CALLS).contains(&fields.lookup))
        .collect();
    let [(site, getter)] = entries[..] else {
        return Err("composer recorder query missing or ambiguous".into());
    };
    let (_, end) = image.function_bounds(getter).ok_or("recorder query bounds missing")?;
    let mut channel = None;
    let mut client = false;
    let mut empty = false;
    flow::walk(image, getter, end, |ins, state| {
        if let Some(test) = state.test(ins) {
            let recording = Holder::Returned(Some(fields.lookup));
            if let Some((offset, 8)) = loaded(test.lhs, recording) {
                if test.rhs == Value::Argument(1) {
                    channel = usize::try_from(offset).ok();
                }
                client |= loaded(test.rhs, Holder::Argument(2)) == Some((offset, 8));
            }
        }
        if let Op::Store {
            src: Operand::Imm(0),
            mem,
            size: 4,
            ..
        } = ins.op
            && loaded(state.load(mem, 0, 4), Holder::Argument(0)) == Some((0, 4))
        {
            empty = true;
        }
        ControlFlow::<()>::Continue(())
    });
    let Some(channel) = channel.filter(|_| client && empty) else {
        return Err(format!(
            "recording bar query checks channel={channel:?}, client={client}, empty={empty}"
        ));
    };
    arguments::forwards(image, getter, 6).map_err(|err| err.describe("recording bar"))?;
    Ok(Bar { site, getter, channel })
}

// The action immediately following this check is the Attach menu's Record
// Voice Message row. Use the same availability predicate on the rendered pane.
fn menu(image: &Image) -> Result<(usize, usize), String> {
    let menus = functions_referencing(image, b"record-voice-message");
    let [menu] = menus.into_iter().collect::<Vec<_>>()[..] else {
        return Err("voice message menu missing or ambiguous".into());
    };
    let label = image
        .find(b"Record Voice Message")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .find(|&site| image.function_start(site) == Some(menu))
        .ok_or("missing voice message menu label")?;
    let [(context_site, context), (gate_site, gate)] = image
        .branches(menu, label, Callees::CALLS)
        .last_chunk::<2>()
        .copied()
        .ok_or("missing menu checks")?;
    let mut pane = false;
    let channel = flow::walk(image, menu, label, |ins, state| {
        if ins.at == context_site {
            pane = state.argument(0) == Value::Argument(2);
        }
        if ins.at == gate_site {
            return ControlFlow::Break(
                state.argument(1) == Value::Returned(Some(context))
                    && loaded(state.argument(0), Holder::Argument(1)).is_some_and(|(_, size)| size == 8),
            );
        }
        ControlFlow::Continue(())
    });
    if !pane || channel != Some(true) {
        return Err("recording menu does not check this channel and pane".into());
    }
    Ok((context, gate))
}

// Follow the workspace's pane selector table. The default arm passes the
// workspace root straight to the ChatPaneView accessor. The sidebar arm
// tests the native thread panel and feeds it into that same accessor.
fn routes(image: &Image, selector: usize, access: &owner::Access) -> bool {
    let Some((start, end)) = image.function_bounds(selector) else {
        return false;
    };
    let code = ops::code(image, start, end);
    let Some(table) = code.iter().find_map(|ins| match ins.op {
        Op::Address { target, .. } => Some(target),
        _ => None,
    }) else {
        return false;
    };
    let route = |index| {
        image
            .read_uint(table + index * 4, 4)
            .and_then(|word| table.checked_add_signed(word as i32 as isize))
            .filter(|at| (start..end).contains(at))
    };
    let (Some(main), Some(side)) = (route(0usize), route(1usize)) else {
        return false;
    };
    let checked = flow::walk(image, main, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op {
            return ControlFlow::Break(at == access.handle && state.argument(0) == Value::Argument(1));
        }
        ControlFlow::Continue(())
    });
    if checked != Some(true) {
        return false;
    }
    let mut state = flow::State::entry(Abi::Win64);
    let mut tag = false;
    for ins in ops::code(image, side, end) {
        if let Some(test) = state.test(&ins) {
            tag |=
                loaded(test.lhs, Holder::Argument(1)) == Some((access.tag as i64, 1)) && test.rhs == Value::Constant(2);
        }
        if let Op::Jump(Target::Direct(dest)) = ins.op {
            return tag
                && dest == main
                && state.argument(1)
                    == Value::Offset {
                        from: Holder::Argument(1),
                        offset: access.panel as i64,
                    };
        }
        state.step(image, &ins);
    }
    false
}

// The Workspace command and the menu's recording action converge on the
// recorder constructor. Only the Workspace route checks focus, resolves
// ChatPaneView and rechecks the menu's permissions itself before starting.
pub(super) fn action(image: &Image, fields: &Fields, access: &owner::Access) -> Result<Action, String> {
    let (context, gate) = menu(image)?;
    let checks = image.callees(gate, Callees::CALLS);
    if checks.len() < 2 {
        return Err("no shared native voice permission checks".into());
    }
    let candidates = image.functions_at_column(b"voice_messages/recorder.rs", 47);
    let mut matches = Vec::new();
    for (constructor, _) in candidates {
        for adapter in image
            .call_refs(constructor)
            .into_iter()
            .filter_map(|site| image.function_start(site))
        {
            for command in image
                .call_refs(adapter)
                .into_iter()
                .filter_map(|site| image.function_start(site))
            {
                let Some((start, end)) = image.function_bounds(command) else {
                    continue;
                };
                let calls = image.callees(command, Callees::CALLS);
                let [_, focused, root, selector, lookup, ..] = calls[..] else {
                    continue;
                };
                if root != access.root || lookup != fields.lookup || !routes(image, selector, access) {
                    continue;
                }
                if !calls.iter().take_while(|&&at| at != adapter).any(|&at| {
                    let targets = image.callees(at, Callees::CALLS);
                    checks.iter().all(|check| targets.contains(check))
                }) {
                    continue;
                }
                let mut pane = false;
                let mut focus = false;
                flow::walk(image, start, end, |ins, state| {
                    match ins.op {
                        Op::Address { target, .. } => {
                            pane |= image.read(target, PANE_TYPE.len()) == Some(PANE_TYPE.as_bytes())
                        }
                        Op::Call(Target::Direct(at)) if at == focused => {
                            focus = state.argument(0) == Value::Argument(0)
                                && state.argument(1) == Value::Argument(1)
                                && loaded(state.argument(2), Holder::Argument(2)) == Some((0, 8));
                        }
                        _ => {}
                    }
                    ControlFlow::<()>::Continue(())
                });
                if pane && focus {
                    matches.push(Action {
                        context,
                        gate,
                        focused,
                        command,
                    });
                }
            }
        }
    }
    let [action] = matches[..] else {
        return Err(format!("workspace recording action has {} candidates", matches.len()));
    };
    for (method, count) in [(context, 1), (gate, 2), (action.focused, 3), (action.command, 3)] {
        arguments::forwards(image, method, count).map_err(|err| err.describe("voice recording action"))?;
    }
    Ok(action)
}
