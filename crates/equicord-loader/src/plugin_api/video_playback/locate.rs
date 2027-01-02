//! Both native video layouts consume the same model snapshot. The clock
//! formats seconds and the speed menu converts the selected f32 to f64.
//! Only the typed MediaViewer allocation and chat/video.rs factory qualify.

use std::collections::BTreeSet;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::{Call, Inline, Player, RATES, TYPE};
pub(super) use crate::components::gpui::entity::allocation;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

pub(super) fn one<T>(values: impl IntoIterator<Item = T>, name: &str) -> Result<T, String> {
    let mut values = values.into_iter();
    match (values.next(), values.next()) {
        (Some(value), None) => Ok(value),
        _ => Err(format!("native video {name} missing or ambiguous")),
    }
}

pub(super) fn body(image: &Image, at: usize) -> Vec<Instruction> {
    let Some((start, end)) = image.function_bounds(at).filter(|&(start, _)| start == at) else {
        return Vec::new();
    };
    decode(image, start, end - start)
}

pub(super) fn decode(image: &Image, at: usize, len: usize) -> Vec<Instruction> {
    let Some(bytes) = image.read(at, len) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

pub(super) fn refs(code: &[Instruction], op: Mnemonic) -> impl Iterator<Item = usize> + '_ {
    code.iter()
        .filter(move |i| i.mnemonic() == op && i.is_ip_rel_memory_operand())
        .map(|i| i.ip_rel_memory_address() as usize)
}

pub(super) fn calls(code: &[Instruction]) -> impl DoubleEndedIterator<Item = (usize, Call)> + '_ {
    code.iter().enumerate().filter(|(_, i)| i.is_call_near()).map(|(n, i)| {
        (
            n,
            Call {
                site: i.ip() as usize,
                method: i.near_branch_target() as usize,
            },
        )
    })
}

pub(super) fn mem(i: &Instruction, base: Register) -> Option<usize> {
    (i.memory_base() == base && i.memory_index() == Register::None).then_some(i.memory_displacement64() as usize)
}

pub(super) fn lea(code: &[Instruction], dst: Register, base: Register) -> Option<usize> {
    code.iter().rev().find_map(|i| {
        if i.mnemonic() != Mnemonic::Lea || i.op0_register() != dst {
            return None;
        }
        mem(i, base)
    })
}

fn typed(image: &Image, target: usize, id: usize) -> bool {
    references_type(&body(image, target), id)
}

fn references_type(code: &[Instruction], id: usize) -> bool {
    refs(code, Mnemonic::Pcmpeqb).any(|at| at == id)
}

fn lifecycle(image: &Image, id: usize) -> Result<(Call, usize, usize), String> {
    let named = functions_referencing(image, TYPE.as_bytes());
    let mut matches = Vec::new();
    for host in functions_referencing(image, b"media-viewer\0") {
        if !image
            .call_refs(host)
            .iter()
            .any(|&site| image.function_start(site).is_some_and(|at| named.contains(&at)))
        {
            continue;
        }
        for (_, create) in calls(&body(image, host)) {
            if let Some((drop, size)) = allocation(image, create.method, id) {
                matches.push((create, drop, size));
            }
        }
    }
    one(matches, "MediaViewer allocation")
}

// The factory used by chat/video.rs also serves unrelated promotional
// videos. Only its call in chat is eligible. Both the empty result and
// VideoView carry a GPUI AnyView with a typed renderer and static name.
fn descriptor(image: &Image, code: &[Instruction], name: &[u8]) -> Option<(usize, usize)> {
    code.windows(5).find_map(|window| {
        let [renderer, store, literal, label, length] = window else {
            return None;
        };
        let dst = store.memory_base();
        let slot = |source: &Instruction, write: &Instruction, offset| {
            source.mnemonic() == Mnemonic::Lea
                && source.is_ip_rel_memory_operand()
                && write.mnemonic() == Mnemonic::Mov
                && write.op0_kind() == OpKind::Memory
                && write.op1_register() == source.op0_register()
                && mem(write, dst) == Some(offset)
        };
        if !slot(renderer, store, 32)
            || !slot(literal, label, 40)
            || length.mnemonic() != Mnemonic::Mov
            || length.op1_kind() != OpKind::Immediate32to64
            || length.immediate32to64() as usize != name.len()
            || mem(length, dst) != Some(48)
        {
            return None;
        }
        let renderer = renderer.ip_rel_memory_address() as usize;
        let literal = literal.ip_rel_memory_address() as usize;
        (image.read(literal, name.len()) == Some(name)
            && refs(&body(image, renderer), Mnemonic::Lea).any(|at| at == literal))
        .then_some((renderer, literal))
    })
}

pub(super) fn inline(image: &Image, create: Call) -> Result<Inline, String> {
    const EMPTY: &[u8] = b"gpui::view::EmptyView";
    let constructors: BTreeSet<_> = image
        .call_refs(create.method)
        .into_iter()
        .filter(|&site| site != create.site)
        .filter_map(|site| image.function_start(site))
        .collect();
    let (renderer, name) = one(
        constructors
            .into_iter()
            .flat_map(|entry| image.call_refs(entry))
            .filter_map(|site| image.function_start(site))
            .filter_map(|at| descriptor(image, &body(image, at), TYPE.as_bytes())),
        "inline VideoView type",
    )?;
    let builders = functions_referencing(image, EMPTY);
    let mut candidates = Vec::new();
    for (start, _) in image.functions_in_file(b"chat/video.rs") {
        for (_, call) in calls(&body(image, start)).filter(|(_, call)| builders.contains(&call.method)) {
            let code = body(image, call.method);
            if descriptor(image, &code, EMPTY).is_some()
                && code.iter().filter(|i| i.is_call_near_indirect()).count() == 1
            {
                candidates.push(call);
            }
        }
    }
    let create = one(candidates, "chat VideoView factory")?;
    arguments::forwards(image, create.method, 3).map_err(|e| e.describe("chat video factory"))?;
    Ok(Inline { create, renderer, name })
}

pub(super) fn model_adapter(image: &Image, at: usize, reg: Register) -> Option<(usize, usize)> {
    let code = decode(image, at, 16);
    let [add, jump, ..] = code.as_slice() else { return None };
    if add.mnemonic() != Mnemonic::Add
        || add.op0_register() != reg
        || add.op1_kind() != OpKind::Immediate8to64
        || !jump.is_jmp_near()
    {
        return None;
    }
    Some((add.immediate8to64() as usize, jump.near_branch_target() as usize))
}

// Windows resolves the guard dispatch pointer at load time. Check the two
// virtual calls against the playing getter's slot without following that
// pointer outside the image. The adapter preserves its result buffer and
// App across the first call and inserts the model's data and context.
fn backend_dispatch(code: &[Instruction], slot: u64) -> bool {
    use Register::{R8, R9, RAX, RCX, RDX, RSP};

    let Some((tail, body)) = code.split_last() else {
        return false;
    };
    let through_slot = |i: &Instruction| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() == slot;
    let Some(index) = body.iter().position(|i| i.is_call_near_indirect() && through_slot(i)) else {
        return false;
    };
    if !tail.is_jmp_near_indirect() || !through_slot(tail) {
        return false;
    }
    let before = &body[..index];
    let after = &body[index + 1..];
    let moved = |code: &[Instruction], to, from| {
        code.iter()
            .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == to && i.op1_register() == from)
    };
    let preserved = |to, from| {
        after.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == to
                && i.op1_kind() == OpKind::Register
                && moved(before, i.op1_register(), from)
        })
    };
    let Some(method) = after
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == RAX)
    else {
        return false;
    };
    let table = method.memory_base();
    let Some(data) = before
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Mov && i.memory_base() == RDX && i.op0_register() != table)
    else {
        return false;
    };
    let Some(context) = before
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Lea && i.memory_base() == RDX)
    else {
        return false;
    };
    let no_other_arguments = |i: &Instruction| match i.mnemonic() {
        Mnemonic::Push | Mnemonic::Pop => i.op0_kind() == OpKind::Register,
        Mnemonic::Add | Mnemonic::Sub => i.op0_register() == RSP && i.op1_kind() == OpKind::Immediate8to64,
        Mnemonic::Lea | Mnemonic::Mov => {
            i.op0_kind() == OpKind::Register
                && (i.op1_kind() == OpKind::Register || mem(i, RDX).is_some() || mem(i, table).is_some())
        }
        _ => false,
    };
    !matches!(table, Register::None | RSP | Register::RBP | RDX)
        && before.iter().chain(after).all(no_other_arguments)
        && before.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == table
                && mem(data, RDX).and_then(|v| v.checked_add(8)) == mem(i, RDX)
        })
        && before.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == RAX
                && mem(method, table).and_then(|v| v.checked_add(8)) == mem(i, table)
        })
        && moved(before, RCX, data.op0_register())
        && moved(before, RDX, context.op0_register())
        && preserved(RCX, RCX)
        && moved(after, RDX, data.op0_register())
        && moved(after, R8, context.op0_register())
        && preserved(R9, R8)
}

// The generic argument walker cannot follow the loaded guard dispatch
// pointer. Audio calls VideoView's controller target directly. Require the
// same forwarding proof and a balanced save/restore around the guard call.
pub(super) fn audio_backend(image: &Image, backend: usize, playing: usize) -> bool {
    let Some(slot) = guard_slot(image, playing) else {
        return false;
    };
    let code = body(image, backend);
    backend_dispatch(&code, slot) && balanced_dispatch(&code)
}

pub(super) fn guard_slot(image: &Image, playing: usize) -> Option<u64> {
    decode(image, playing, 32)
        .iter()
        .take(7)
        .find(|i| i.is_jmp_near_indirect() && i.is_ip_rel_memory_operand())
        .map(Instruction::ip_rel_memory_address)
}

pub(super) fn balanced_dispatch(code: &[Instruction]) -> bool {
    use Register::{RBP, RSP};

    let Some((_, body)) = code.split_last() else {
        return false;
    };
    let saves = body.iter().take_while(|i| i.mnemonic() == Mnemonic::Push).count();
    let Some(end) = body.len().checked_sub(saves + 1).filter(|&n| n > saves) else {
        return false;
    };
    let reserve = &body[saves];
    let release = &body[end];
    reserve.mnemonic() == Mnemonic::Sub
        && release.mnemonic() == Mnemonic::Add
        && [reserve, release]
            .iter()
            .all(|i| i.op0_register() == RSP && i.op1_kind() == OpKind::Immediate8to64 && i.immediate8to64() >= 32)
        && reserve.immediate8to64() == release.immediate8to64()
        && body[..saves]
            .iter()
            .zip(body[end + 1..].iter().rev())
            .all(|(save, restore)| {
                restore.mnemonic() == Mnemonic::Pop
                    && restore.op0_kind() == OpKind::Register
                    && save.op0_kind() == OpKind::Register
                    && restore.op0_register() == save.op0_register()
                    && save.op0_register() != RSP
            })
        && body[saves + 1..end].iter().all(|i| {
            matches!(i.mnemonic(), Mnemonic::Mov | Mnemonic::Lea | Mnemonic::Call)
                && !matches!(i.op0_register(), RSP | RBP)
                && !matches!(i.op1_register(), RSP | RBP)
        })
}

#[cfg(test)]
pub(super) fn check_backend(image: &Image, player: &Player) {
    let (_, dispatch) = model_adapter(image, player.backend.method, Register::RDX).unwrap();
    let mut code = body(image, dispatch);
    let slot = code.last().unwrap().ip_rel_memory_address();
    assert!(backend_dispatch(&code, slot));
    assert!(balanced_dispatch(&code));
    let mut unbalanced = code.clone();
    unbalanced
        .iter_mut()
        .find(|i| i.mnemonic() == Mnemonic::Add)
        .unwrap()
        .set_immediate8(16);
    assert!(!balanced_dispatch(&unbalanced));
    let mut mismatched = code.clone();
    mismatched
        .iter_mut()
        .find(|i| i.mnemonic() == Mnemonic::Pop)
        .unwrap()
        .set_op0_register(Register::RSP);
    assert!(!balanced_dispatch(&mismatched));
    assert!(!backend_dispatch(&code, slot + 8));
    // Only decoded instructions change. Both calls can use an unresolved
    // slot, but they must agree on it and forward the original App.
    code.last_mut().unwrap().set_memory_displacement64(8);
    assert!(!backend_dispatch(&code, 8));
    code.iter_mut()
        .find(|i| i.is_call_near_indirect())
        .unwrap()
        .set_memory_displacement64(8);
    assert!(backend_dispatch(&code, 8));
    code.iter_mut()
        .find(|i| i.op0_register() == Register::R9)
        .unwrap()
        .set_op1_register(Register::RDX);
    assert!(!backend_dispatch(&code, 8));
}

// Each adapter selects the same controller and transfers directly to a leaf
// virtual call. The menu passes a double and forwards the app as its third
// argument. The renderer checks the boolean getter on that very same model.
fn controller(image: &Image, render: usize, size: usize) -> Result<(usize, Call, Call, usize), String> {
    let code = body(image, render);
    let (model, controller, playing, slot) = one(
        calls(&code).filter_map(|(index, call)| {
            let offset = lea(code.get(index.checked_sub(2)?..index)?, Register::RCX, Register::RDI)?;
            let (controller, dispatch) = model_adapter(image, call.method, Register::RCX)?;
            let slot = guard_slot(image, dispatch)?;
            if !code[index + 1..]
                .iter()
                .take(3)
                .any(|i| i.mnemonic() == Mnemonic::Test && i.op0_register() == Register::AL)
            {
                return None;
            }
            Some((offset, controller, call, slot))
        }),
        "playing check",
    )?;
    if model.checked_add(controller).is_none_or(|offset| offset > size - 80) {
        return Err("video controller exceeds its entity".into());
    }
    let (index, backend) = one(
        calls(&code).filter(|&(index, call)| {
            lea(&code[index.saturating_sub(5)..index], Register::RDX, Register::RDI) == Some(model)
                && model_adapter(image, call.method, Register::RDX).is_some_and(|(offset, dispatch)| {
                    offset == controller && backend_dispatch(&body(image, dispatch), slot)
                })
        }),
        "backend handle",
    )?;
    let after = &code[index + 1..];
    let slot = after
        .iter()
        .take(5)
        .find(|i| i.mnemonic() == Mnemonic::Movdqu && i.op1_kind() == OpKind::Memory)
        .ok_or("video backend handle is not read")?;
    let local = after
        .iter()
        .take(9)
        .find_map(|i| {
            (i.mnemonic() == Mnemonic::Movdqa
                && i.op0_kind() == OpKind::Memory
                && i.op1_register() == slot.op0_register())
            .then_some(i.memory_displacement64())
        })
        .ok_or("video backend handle copy missing")?;
    let release = calls(after)
        .find_map(|(index, call)| {
            let prev = after.get(index.checked_sub(1)?)?;
            (prev.mnemonic() == Mnemonic::Lea
                && prev.op0_register() == Register::RCX
                && prev.memory_displacement64() == local)
                .then_some(call.method)
        })
        .ok_or("missing VideoPlayer handle release")?;
    Ok((model, backend, playing, release))
}

fn toggle(image: &Image, id: usize, model: usize, playing: usize, size: usize) -> Result<(usize, usize), String> {
    let mut candidates = BTreeSet::new();
    for host in functions_referencing(image, TYPE.as_bytes()) {
        for table in refs(&body(image, host), Mnemonic::Lea) {
            let Some(callback) = image.read_uint(table + 24, 8) else {
                continue;
            };
            if !typed(image, callback, id) {
                continue;
            }
            for method in image.callees(callback, Callees::DIRECT) {
                let code = body(image, method);
                if !calls(&code).any(|(index, call)| {
                    call.method == playing
                        && lea(&code[index.saturating_sub(4)..index], Register::R14, Register::RDI) == Some(model)
                }) {
                    continue;
                }
                if let Some(ready) = code.iter().take(10).find_map(|i| {
                    if i.mnemonic() != Mnemonic::Cmp || i.op1_kind() != OpKind::Immediate8 || i.immediate8() != 1 {
                        return None;
                    }
                    mem(i, Register::RCX).filter(|&offset| offset < size)
                }) {
                    candidates.insert((method, ready));
                }
            }
        }
    }
    one(candidates, "typed playback shortcut")
}

fn formats_seconds(image: &Image, at: usize) -> bool {
    let code = body(image, at);
    let unit = |value| {
        code.iter().any(|i| {
            i.mnemonic() == Mnemonic::Imul
                && matches!(
                    i.op2_kind(),
                    OpKind::Immediate32 | OpKind::Immediate8to64 | OpKind::Immediate8to32 | OpKind::Immediate32to64
                )
                && i.immediate(2) == value
        })
    };
    unit(60) && unit(3600)
}

fn clock(image: &Image, at: usize) -> bool {
    let code = body(image, at);
    code.iter().any(|i| {
        i.mnemonic() == Mnemonic::Subsd && i.op0_register() == Register::XMM3 && i.op1_register() == Register::XMM1
    }) && calls(&code).any(|(_, call)| formats_seconds(image, call.method))
}

struct Layout {
    read: Call,
    position: usize,
    duration: usize,
    rate: Option<usize>,
}

fn layouts(image: &Image, at: usize) -> Vec<Layout> {
    let code = body(image, at);
    calls(&code)
        .filter_map(|(index, read)| {
            let fields = code
                .get(index + 1..index + 21)?
                .split(|i| i.mnemonic() == Mnemonic::Call)
                .next()?;
            let load = |dst| {
                fields.iter().find_map(|i| {
                    if i.mnemonic() != Mnemonic::Movsd || i.op0_register() != dst {
                        return None;
                    }
                    mem(i, Register::RDX)
                })
            };
            let position = load(Register::XMM7).or_else(|| load(Register::XMM8))?;
            let duration = load(Register::XMM6)?;
            if duration != 8
                || position >= 256
                || !fields
                    .iter()
                    .any(|i| i.mnemonic() == Mnemonic::Mov && mem(i, Register::RDX) == Some(0))
            {
                return None;
            }
            Some(Layout {
                read,
                position,
                duration,
                rate: load(Register::XMM10),
            })
        })
        .collect()
}

fn menu_rates(image: &Image, at: usize) -> bool {
    let code = body(image, at);
    let keys: Vec<_> = refs(&code, Mnemonic::Lea).collect();
    keys.windows(2).any(|pair| {
        pair[1].checked_sub(pair[0]) == Some(RATES.len() * 4)
            && RATES
                .iter()
                .enumerate()
                .all(|(i, &rate)| image.read_uint(pair[0] + 4 * i, 4) == Some((rate as f32).to_bits() as usize))
    })
}

fn rate_method(image: &Image, controls: usize, model: usize, playing: usize) -> Result<usize, String> {
    let code = body(image, controls);
    let menu = refs(&code, Mnemonic::Lea)
        .find(|&at| image.read(at, 10) == Some(b"speed-menu"))
        .ok_or("missing speed menu")?;
    let end = code
        .iter()
        .find(|i| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() as usize == menu)
        .ok_or("missing speed menu build")?
        .ip() as usize;
    let factory = calls(&code)
        .filter(|(_, c)| c.site < end)
        .map(|(_, c)| c)
        .rev()
        .find(|c| menu_rates(image, c.method))
        .ok_or("missing native video rate choices")?;
    let (controller, _) = model_adapter(image, playing, Register::RCX).ok_or("missing controller")?;
    let mut setters = BTreeSet::new();
    for (_, list) in calls(&code).filter(|(_, call)| call.site > factory.site && call.site < end) {
        for build in image.callees(list.method, Callees::DIRECT) {
            let rows = body(image, build);
            if !rows.iter().any(|i| i.mnemonic() == Mnemonic::Cvtss2sd)
                || !rows.iter().any(|i| {
                    i.mnemonic() == Mnemonic::Mov
                        && i.op1_kind() == OpKind::Immediate32
                        && i.immediate32() as usize == model
                })
            {
                continue;
            }
            for (_, row) in calls(&rows) {
                for table in refs(&body(image, row.method), Mnemonic::Lea) {
                    let Some(callback) = image.read_uint(table + 32, 8) else {
                        continue;
                    };
                    let action = body(image, callback);
                    let Some((index, set)) = calls(&action).next() else {
                        continue;
                    };
                    if !action[..index].iter().any(|i| {
                        i.mnemonic() == Mnemonic::Movsd
                            && i.op0_register() == Register::XMM1
                            && i.memory_base() == Register::RCX
                    }) {
                        continue;
                    }
                    let Some((offset, dispatch)) = model_adapter(image, set.method, Register::RCX) else {
                        continue;
                    };
                    let leaf = decode(image, dispatch, 120);
                    if offset == controller
                        && leaf.iter().any(|i| {
                            i.mnemonic() == Mnemonic::Movdqa
                                && i.op0_register() == Register::XMM2
                                && i.op1_register() == Register::XMM1
                        })
                        && leaf.iter().any(|i| {
                            i.mnemonic() == Mnemonic::Mov
                                && i.op0_register() == Register::R9
                                && i.op1_register() == Register::R8
                        })
                    {
                        setters.insert(set.method);
                    }
                }
            }
        }
    }
    one(setters, "speed menu action")
}

// MediaViewer restores its time in seconds. The separate seek-bar callback
// reads the same snapshot, bounds the fraction and multiplies by duration
// before dispatching to exactly the same controller method.
fn seek_method(
    image: &Image,
    create: Call,
    id: usize,
    model: usize,
    snapshot: usize,
    playing: usize,
) -> Result<usize, String> {
    let (controller, _) = model_adapter(image, playing, Register::RCX).ok_or("missing controller")?;
    let mut targets = BTreeSet::new();
    let host = image.function_start(create.site).ok_or("missing viewer factory")?;
    for wrapper in image
        .call_refs(host)
        .into_iter()
        .filter_map(|site| image.function_start(site))
    {
        for table in refs(&body(image, wrapper), Mnemonic::Lea) {
            let Some(callback) = image.read_uint(table + 32, 8) else {
                continue;
            };
            if !typed(image, callback, id) {
                continue;
            }
            let code = body(image, callback);
            for (index, call) in calls(&code) {
                let inputs = &code[index.saturating_sub(3)..index];
                if lea(inputs, Register::RCX, Register::RDI) != Some(model)
                    || !inputs
                        .iter()
                        .any(|i| i.mnemonic() == Mnemonic::Movsd && i.op0_register() == Register::XMM1)
                    || !inputs
                        .iter()
                        .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::R8)
                {
                    continue;
                }
                let Some((offset, dispatch)) = model_adapter(image, call.method, Register::RCX) else {
                    continue;
                };
                if offset == controller {
                    targets.insert((call.method, dispatch));
                }
            }
        }
    }
    let (method, dispatch) = one(targets, "viewer time restore")?;
    for host in image
        .call_refs(snapshot)
        .into_iter()
        .filter_map(|site| image.function_start(site))
    {
        if !image.callees(host, Callees::DIRECT).contains(&dispatch) {
            continue;
        }
        let code = body(image, host);
        if [Mnemonic::Maxss, Mnemonic::Minss, Mnemonic::Cvtss2sd, Mnemonic::Mulsd]
            .iter()
            .all(|&op| code.iter().any(|i| i.mnemonic() == op))
            && code.iter().any(|i| {
                i.mnemonic() == Mnemonic::Movss
                    && i.is_ip_rel_memory_operand()
                    && image.read_uint(i.ip_rel_memory_address() as usize, 4) == Some(1.0f32.to_bits() as usize)
            })
        {
            return Ok(method);
        }
    }
    Err("viewer restore and the seek bar disagree".into())
}

pub(super) fn player(image: &Image) -> Result<Player, String> {
    let render = one(functions_referencing(image, b"video-view-drawn"), "renderer")?;
    let site = one(image.call_refs(render), "render site")?;
    let wrapper = image.function_start(site).ok_or("video wrapper missing")?;
    let id = one(refs(&body(image, wrapper), Mnemonic::Pcmpeqb), "video TypeId")?;
    let (create, drop, size) = lifecycle(image, id)?;
    let (model, backend, playing, release) = controller(image, render, size)?;
    let (toggle, ready) = toggle(image, id, model, playing.method, size)?;
    let controls = one(
        functions_referencing(image, b"speed-menu")
            .into_iter()
            .filter(|at| image.callees(render, Callees::DIRECT).contains(at)),
        "speed menu",
    )?;
    let dvp = one(
        functions_referencing(image, b"discord-web-video-player-frame")
            .into_iter()
            .filter(|at| image.callees(controls, Callees::DIRECT).contains(at)),
        "DVP layout",
    )?;
    let full = one(layouts(image, controls), "full layout snapshot")?;
    let compact = one(layouts(image, dvp), "DVP snapshot")?;
    let rate = compact.rate.ok_or("missing DVP playback rate")?;
    let snapshot = full.read.method;
    if snapshot != compact.read.method
        || full.position != compact.position
        || full.duration != compact.duration
        || rate.checked_add(8) != Some(full.position)
        || !image
            .callees(dvp, Callees::DIRECT)
            .into_iter()
            .any(|at| clock(image, at))
    {
        return Err("native video clocks or snapshot fields disagree".into());
    }
    let set_rate = rate_method(image, controls, model, playing.method)?;
    let seek = seek_method(image, create, id, model, snapshot, playing.method)?;
    for (at, args) in [
        (create.method, 4),
        (render, 4),
        (drop, 1),
        (release, 1),
        (snapshot, 3),
        (toggle, 2),
    ] {
        arguments::forwards(image, at, args).map_err(|e| e.describe("native video playback"))?;
    }
    Ok(Player {
        create,
        render: Call { method: render, site },
        drop,
        backend,
        release,
        playing,
        toggle,
        set_rate,
        seek,
        model,
        ready,
        snapshot,
        sites: [full.read.site, compact.read.site],
        position: full.position,
        duration: full.duration,
        rate,
    })
}
