use std::collections::BTreeSet;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::{Fields, Player, TYPE, rates};
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

fn only<T: Copy>(values: impl IntoIterator<Item = T>, label: &str) -> Result<T, String> {
    let mut values = values.into_iter();
    match (values.next(), values.next()) {
        (Some(value), None) => Ok(value),
        _ => Err(format!("voice message {label} missing or ambiguous")),
    }
}

fn body(image: &Image, at: usize) -> Vec<Instruction> {
    let Some((start, end)) = image.function_bounds(at).filter(|&(start, _)| start == at) else {
        return Vec::new();
    };
    let Some(bytes) = image.read(start, end - start) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

fn references(code: &[Instruction], op: Mnemonic) -> impl Iterator<Item = usize> + '_ {
    code.iter()
        .filter(move |i| i.mnemonic() == op && i.is_ip_rel_memory_operand())
        .map(|i| i.ip_rel_memory_address() as usize)
}

fn displacement(i: &Instruction, base: Register) -> Option<usize> {
    (i.memory_base() == base && i.memory_index() == Register::None).then_some(i.memory_displacement64() as usize)
}

// The wrapper downcasts the erased entity by comparing a full TypeId. Follow
// the allocation of the same named type to its Any vtable. Only that table's
// destructor can retire our observation when GPUI releases the entity.
fn lifecycle(image: &Image, wrapper: usize, dispatch: usize) -> Result<(usize, usize), String> {
    let code = body(image, wrapper);
    let id = only(references(&code, Mnemonic::Pcmpeqb), "render TypeId")?;
    if !references(&body(image, dispatch), Mnemonic::Pcmpeqb).any(|at| at == id) {
        return Err("voice message actions target a different entity".into());
    }
    let Some(type_id) = image.read(id, 16) else {
        return Err("missing voice message TypeId".into());
    };
    let mut targets = BTreeSet::new();
    for host in functions_referencing(image, TYPE.as_bytes()) {
        if !references(&body(image, host), Mnemonic::Pcmpeqb).any(|at| at == id) {
            continue;
        }
        for builder in image.callees(host, Callees::DIRECT) {
            for init in image.callees(builder, Callees::DIRECT) {
                let Some((_, end)) = image
                    .function_bounds(init)
                    .filter(|&(start, end)| start == init && end - start < 4096)
                else {
                    continue;
                };
                let code = body(image, init);
                for table in references(&code, Mnemonic::Lea) {
                    let (Some(drop), Some(size), Some(8), Some(getter)) = (
                        image.read_uint(table, 8),
                        image.read_uint(table + 8, 8),
                        image.read_uint(table + 16, 8),
                        image.read_uint(table + 24, 8),
                    ) else {
                        continue;
                    };
                    if !(64..=4096).contains(&size)
                        || image.function_start(drop) != Some(drop)
                        || !code.iter().any(|i| {
                            i.ip() < end as u64
                                && i.mnemonic() == Mnemonic::Mov
                                && i.op1_kind() == OpKind::Immediate32
                                && i.immediate32() as usize == size
                        })
                    {
                        continue;
                    }
                    let Some(bytes) = image.read(getter, 32) else { continue };
                    let getter: Vec<_> = Decoder::with_ip(64, bytes, getter as u64, DecoderOptions::NONE)
                        .into_iter()
                        .take_while(|i| i.mnemonic() != Mnemonic::Ret)
                        .collect();
                    if references(&getter, Mnemonic::Movups).any(|at| image.read(at, 16) == Some(type_id)) {
                        targets.insert((drop, size));
                    }
                }
            }
        }
    }
    only(targets, "entity destructor")
}

// The two playback events describe their arguments, including units. Check
// both directions so a duration, sender, or opaque player key cannot be
// mistaken for the message or the current position.
fn event(image: &Image, emitter: usize, time: &[u8]) -> bool {
    if !image
        .function_bounds(emitter)
        .is_some_and(|(start, end)| start == emitter && end - start < 1024)
    {
        return false;
    }
    let code = body(image, emitter);
    code.iter()
        .filter(|i| i.mnemonic() == Mnemonic::Lea && i.op0_register() == Register::R8 && i.is_ip_rel_memory_operand())
        .any(|i| {
            let Some(descriptor) = image.read_uint(i.ip_rel_memory_address() as usize + 24, 8) else {
                return false;
            };
            let code = body(image, descriptor);
            [
                b"message_id".as_slice(),
                b"total_duration_secs",
                time,
                b"sender_user_id",
            ]
            .into_iter()
            .all(|key| references(&code, Mnemonic::Lea).any(|at| image.read(at, key.len()) == Some(key)))
        })
}

fn timing(image: &Image, branch: usize, time: &[u8]) -> Option<([usize; 4], Option<usize>)> {
    let code = body(image, branch);
    let index = code
        .iter()
        .position(|i| i.is_call_near() && event(image, i.near_branch_target() as usize, time))?;
    let load = |reg| {
        code[..index].iter().rev().take(12).find_map(|i| {
            (matches!(i.mnemonic(), Mnemonic::Mov | Mnemonic::Movsd)
                && i.op0_register() == reg
                && i.op1_kind() == OpKind::Memory)
                .then(|| displacement(i, Register::RDI))
                .flatten()
        })
    };
    Some((
        [
            load(Register::RDX)?,
            load(Register::R8)?,
            load(Register::R9)?,
            load(Register::XMM0)?,
        ],
        load(Register::XMM1),
    ))
}

fn toggle_fields(image: &Image, toggle: usize, key: usize, size: usize) -> Option<Fields> {
    let code = body(image, toggle);
    let playing = code.iter().find_map(|i| {
        (i.mnemonic() == Mnemonic::Cmp
            && i.op0_kind() == OpKind::Memory
            && i.op1_kind() == OpKind::Immediate8
            && i.immediate8() == 0)
            .then(|| displacement(i, Register::RCX))
            .flatten()
    })?;
    let [pause, play] = code
        .iter()
        .filter(|i| i.is_jmp_near())
        .map(|i| i.near_branch_target() as usize)
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let (start, _) = timing(image, play, b"start_duration_secs")?;
    let (end, Some(position)) = timing(image, pause, b"end_duration_secs")? else {
        return None;
    };
    let [message, sender, present, duration] = start;
    if start != end
        || present.checked_add(8)? != duration
        || playing >= size
        || [message, sender, present, duration, position]
            .iter()
            .any(|&offset| offset > size - 8 || !offset.is_multiple_of(8))
        || !body(image, key)
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Lea && displacement(i, Register::RDX) == Some(message))
    {
        return None;
    }
    Some(Fields {
        message,
        sender,
        present,
        duration,
        position,
        playing,
    })
}

fn seek(image: &Image, target: usize, fields: Fields) -> bool {
    let code = body(image, target);
    let uses = |op, offset, operand| {
        code.iter().any(|i| {
            i.mnemonic() == op && i.op_kind(operand) == OpKind::Memory && displacement(i, Register::RCX) == Some(offset)
        })
    };
    uses(Mnemonic::Cmp, fields.present, 0)
        && uses(Mnemonic::Movsd, fields.duration, 1)
        && uses(Mnemonic::Movsd, fields.position, 0)
        && code
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Maxsd && i.op1_register() == Register::XMM1)
        && code.iter().any(|i| i.mnemonic() == Mnemonic::Minsd)
}

fn rate(image: &Image, render: usize, cycle: usize) -> Result<(usize, usize), String> {
    let calls = image.callees(cycle, Callees::DIRECT);
    let [access, getter, _, same, setter, ..] = calls[..] else {
        return Err("missing native rate controls".into());
    };
    let key = b"libdiscord.voice_message_playback_rate";
    if access != same
        || !references(&body(image, getter), Mnemonic::Lea).any(|at| {
            image
                .read_uint(at, 8)
                .is_some_and(|text| image.read(text, key.len()) == Some(key))
        })
        || !references(&body(image, setter), Mnemonic::Lea).any(|at| image.read(at, key.len()) == Some(key))
    {
        return Err("unrecognized voice message rate preference".into());
    }
    // The earlier read is conditional on an active stream. The final one
    // supplies the rate badge on both paused and playing messages.
    let site = image
        .branches_of(render, Callees::DIRECT)
        .windows(2)
        .rev()
        .find(|pair| pair[0].1 == access && pair[1].1 == getter)
        .map(|pair| pair[1].0)
        .ok_or("missing rate badge getter")?;
    Ok((getter, site))
}

// The cycle action supplies the actual four native choices. Its persistent
// preference writer is separate from the command sent to the active player.
fn options(image: &Image, cycle: usize) -> Option<usize> {
    let next = *image.callees(cycle, Callees::DIRECT).get(2)?;
    let code: Vec<_> = Decoder::with_ip(64, image.read(next, 96)?, next as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let table = references(&code, Mnemonic::Lea).next()?;
    let mask = code.iter().any(|i| {
        i.mnemonic() == Mnemonic::And
            && i.op0_register() == Register::EAX
            && i.op1_kind() == OpKind::Immediate8to32
            && i.immediate8to32() as usize == rates::OPTIONS.len() - 1
    });
    let indexed = code.iter().any(|i| {
        i.mnemonic() == Mnemonic::Movss
            && i.op0_register() == Register::XMM0
            && i.memory_base() == Register::RCX
            && i.memory_index() == Register::RAX
            && i.memory_index_scale() == 4
    });
    (mask
        && indexed
        && rates::OPTIONS
            .iter()
            .enumerate()
            .all(|(index, rate)| image.read_uint(table + index * 4, 4) == Some(rate.to_bits() as usize)))
    .then_some(table)
}

fn checked_handle(i: &Instruction, base: Register) -> Option<usize> {
    (i.mnemonic() == Mnemonic::Cmp
        && i.op0_kind() == OpKind::Memory
        && i.memory_size().size() == 8
        && i.op1_kind() == OpKind::Immediate8to64
        && i.immediate8to64() == 0)
        .then(|| displacement(i, base))?
}

fn stream_command(code: &[Instruction], base: Register, handle: usize) -> Option<rates::Call> {
    code.windows(2).enumerate().find_map(|(index, pair)| {
        if checked_handle(&pair[0], base) != Some(handle) || pair[1].mnemonic() != Mnemonic::Je {
            return None;
        }
        let call = code[index + 2..].iter().take(2).find(|i| i.is_call_near())?;
        (call.next_ip() == pair[1].near_branch_target()).then_some(rates::Call {
            method: call.near_branch_target() as usize,
            site: call.ip() as usize,
        })
    })
}

// The handle guarded by the clock is also checked by both seek and cycle.
// The only other consumer of this preference feeds it to the native start
// command and installs that command's returned handle in the same field.
pub(super) fn speed(image: &Image, player: &Player) -> Result<rates::Sites, String> {
    let _choices = options(image, player.cycle).ok_or("missing native voice rate choices")?;
    let render = body(image, player.render);
    let clock = only(
        render.iter().enumerate().filter(|(_, i)| {
            i.is_call_near() && i.near_branch_target() as usize == player.getter && i.ip() as usize != player.rate_site
        }),
        "active clock",
    )?;
    let handle = render[..clock.0]
        .iter()
        .rev()
        .take(12)
        .find_map(|i| checked_handle(i, Register::R15))
        .filter(|&offset| offset == player.fields.position + 8 && offset + 8 <= player.size)
        .ok_or("unrecognized voice stream handle")?;
    let clock_site = clock.1.ip() as usize;
    let cycle = body(image, player.cycle);
    let set = stream_command(&cycle, Register::R14, handle).ok_or("voice speed command missing")?;
    let seek = stream_command(&body(image, player.seek), Register::RCX, handle).ok_or("voice stream seek missing")?;
    let [queue] = image.callees(set.method, Callees::DIRECT)[..] else {
        return Err("unknown voice command queue".into());
    };
    if !image.callees(seek.method, Callees::DIRECT).contains(&queue)
        || !body(image, set.method).iter().any(|i| {
            i.mnemonic() == Mnemonic::Movss && i.op1_register() == Register::XMM0 && i.op0_kind() == OpKind::Memory
        })
    {
        return Err("voice rate and seek disagree on the stream".into());
    }
    let (factory, getter) = only(
        image.call_refs(player.getter).into_iter().filter_map(|site| {
            let caller = image.function_start(site)?;
            (caller != player.render && caller != player.cycle).then_some((caller, site))
        }),
        "playback start preference",
    )?;
    let code = body(image, factory);
    let start = only(
        code.iter().enumerate().filter_map(|(n, call)| {
            if !call.is_call_near() || call.ip() as usize <= getter {
                return None;
            }
            let method = call.near_branch_target() as usize;
            let prev = code.get(n.checked_sub(1)?)?;
            let load = code.get(n + 2)?;
            if prev.mnemonic() != Mnemonic::Movaps
                || prev.op0_register() != Register::XMM2
                || load.mnemonic() != Mnemonic::Mov
                || displacement(load, Register::R13) != Some(handle)
                || !image.callees(method, Callees::DIRECT).contains(&queue)
                || !code[..n]
                    .iter()
                    .rev()
                    .take_while(|i| i.ip() as usize > getter)
                    .any(|i| {
                        i.mnemonic() == Mnemonic::Movaps
                            && i.op1_register() == Register::XMM0
                            && i.op0_register() == prev.op1_register()
                    })
            {
                return None;
            }
            Some(rates::Call {
                method,
                site: call.ip() as usize,
            })
        }),
        "stream constructor",
    )?;
    for (call, args) in [(start, 4), (set, 1)] {
        if image.call_refs(call.method) != [call.site] {
            return Err("multiple owners of the native voice stream".into());
        }
        arguments::forwards(image, call.method, args).map_err(|e| e.describe("voice stream command"))?;
    }
    Ok(rates::Sites {
        start,
        set,
        clock_site,
        handle,
        #[cfg(test)]
        choices: _choices,
    })
}

pub(super) fn player(image: &Image) -> Result<Player, String> {
    let named = |name: &[u8], label| only(functions_referencing(image, name), label);
    let key = named(b"voice-message-{}-{}-{}", "key")?;
    let builder = named(b"voice-message-rate", "rate badge")?;
    let cycle = named(b"voice message speed", "cycle action")?;
    let functions = image.functions_in_file(b"voice_messages/player.rs");
    let caller = |first, second, label| {
        only(
            functions.iter().filter_map(|&(at, _)| {
                let calls = image.callees(at, Callees::DIRECT);
                (calls.contains(&first) && calls.contains(&second)).then_some(at)
            }),
            label,
        )
    };
    let render = caller(key, builder, "player renderer")?;
    let dispatch = caller(cycle, cycle, "action handler")?;
    let site = only(image.call_refs(render), "render site")?;
    let wrapper = image
        .function_start(site)
        .ok_or("missing typed player render wrapper")?;
    let (drop, size) = lifecycle(image, wrapper, dispatch)?;
    let actions = image.callees(dispatch, Callees::DIRECT);
    let (toggle, fields) = only(
        actions
            .iter()
            .filter_map(|&at| toggle_fields(image, at, key, size).map(|fields| (at, fields))),
        "play and pause",
    )?;
    let seek = only(actions.into_iter().filter(|&at| seek(image, at, fields)), "seek action")?;
    let (getter, rate_site) = rate(image, render, cycle)?;
    for (target, count) in [(render, 4), (getter, 1), (drop, 1), (toggle, 2), (cycle, 2), (seek, 3)] {
        arguments::forwards(image, target, count).map_err(|err| err.describe("voice message playback"))?;
    }
    Ok(Player {
        fields,
        size,
        render,
        site,
        getter,
        rate_site,
        drop,
        toggle,
        seek,
        cycle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_player_actions_lifetime_and_timing_on_the_same_voice_entity() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let player = player(&image).unwrap();
        let speed = speed(&image, &player).unwrap();
        let mut pins = Pins::open(&image, "voice_message_player");
        pins.address("rate_choices", speed.choices);
        pins.address("clock_site", speed.clock_site);
        pins.address("rate_command", speed.set.method);
        pins.address("rate_command_site", speed.set.site);
        pins.address("start_command", speed.start.method);
        pins.address("start_command_site", speed.start.site);
        pins.pin("stream_offset", Offset(speed.handle));
        pins.address("render", player.render);
        pins.address("render_site", player.site);
        pins.address("rate", player.getter);
        pins.address("rate_site", player.rate_site);
        pins.address("drop", player.drop);
        pins.address("toggle", player.toggle);
        pins.address("seek", player.seek);
        pins.address("cycle", player.cycle);
        pins.pin("message_offset", Offset(player.fields.message));
        pins.pin("sender_offset", Offset(player.fields.sender));
        pins.pin("duration_tag_offset", Offset(player.fields.present));
        pins.pin("duration_offset", Offset(player.fields.duration));
        pins.pin("position_offset", Offset(player.fields.position));
        pins.pin("playing_offset", Offset(player.fields.playing));
    }
}
