//! Plain attachment audio has its own AudioView. The two GPUI wrappers
//! render the same type and the same VideoPlayer backend as VideoView.
//! Only attach when the controller, live clock and entity lifetime agree.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use Register::{AL, R12, RAX, RCX, RDX};
use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::locate::{allocation, body, calls, decode, guard_slot, lea, mem, model_adapter, one, refs};
use super::{Call, Player};
use crate::patches::locate::functions_referencing;
use crate::utils::{arguments, image::Image};

pub(super) const TYPE: &str = "discord_desktop_media_viewer_view::audio::AudioView";
pub(super) static AUDIO: OnceLock<Audio> = OnceLock::new();

pub(super) struct Audio {
    pub create: [Call; 2],
    pub render: [Call; 2],
    pub drop: usize,
    pub backend: Call,
    pub playing: Call,
    pub clock: Call,
    pub model: usize,
    pub rate: usize,
    pub set_rate: usize,
}

fn two(mut calls: Vec<Call>, name: &str) -> Result<[Call; 2], String> {
    calls.sort_by_key(|call| call.site);
    calls.dedup_by_key(|call| call.site);
    let [a, b]: [Call; 2] = calls.try_into().map_err(|_| format!("expected two audio {name}"))?;
    if a.method != b.method {
        return Err(format!("audio {name} disagree"));
    }
    Ok([a, b])
}

// Derive the backend state accessor and its f64 rate from the branch of
// VideoView's snapshot that actually has a VideoPlayer. The fallback uses
// a different dispatch when the backend is absent.
fn rate_field(code: &[Instruction], field: usize) -> Result<(usize, usize), String> {
    one(
        calls(code).filter_map(|(index, call)| {
            let mut rest = code[index + 1..].iter().filter(|i| i.mnemonic() != Mnemonic::Nop);
            let load = rest.next()?;
            if load.mnemonic() != Mnemonic::Movsd || load.op1_kind() != OpKind::Memory {
                return None;
            }
            let offset = mem(load, RAX)?;
            let source = load.op0_register();
            let use_rate = rest.find(|i| i.op0_register() == source || i.op1_register() == source)?;
            (use_rate.mnemonic() == Mnemonic::Movsd
                && use_rate.op1_register() == source
                && mem(use_rate, Register::RBX) == Some(field))
            .then_some((call.method, offset))
        }),
        "backend audio rate",
    )
}

#[derive(Clone, Copy)]
pub(super) struct RateClock {
    pub getter: usize,
    pub rate: usize,
}

// A video's live rate must remain independently verifiable when AudioView
// is absent. The typed snapshot checks VideoPlayer's TypeId before the
// first call to the same getter that supplies the speed menu's f64.
pub(super) fn video_clock(image: &Image, video: &Player) -> Option<RateClock> {
    let snapshot = body(image, video.snapshot);
    let (getter, rate) = rate_field(&snapshot, video.rate).ok()?;
    let (first, _) = calls(&snapshot).find(|(_, call)| call.method == getter)?;
    let [compare, mask, test, skip, receiver] = &snapshot[first.checked_sub(5)?..first] else {
        return None;
    };
    if compare.mnemonic() != Mnemonic::Pcmpeqb
        || !compare.is_ip_rel_memory_operand()
        || mask.mnemonic() != Mnemonic::Pmovmskb
        || mask.op1_register() != compare.op0_register()
        || test.mnemonic() != Mnemonic::Cmp
        || test.op0_register() != mask.op0_register()
        || test.immediate32() != 0xffff
        || skip.mnemonic() != Mnemonic::Jne
        || receiver.mnemonic() != Mnemonic::Mov
        || receiver.op0_register() != RCX
        || receiver.op1_kind() != OpKind::Register
    {
        return None;
    }
    let (_, playing) = model_adapter(image, video.playing.method, RCX)?;
    let guard = guard_slot(image, playing)?;
    let leaf = decode(image, getter, 32);
    let [data, table, method, argument, tail, ..] = leaf.as_slice() else {
        return None;
    };
    ([data, table, method, argument]
        .iter()
        .all(|i| i.mnemonic() == Mnemonic::Mov)
        && data.op0_register() == RDX
        && mem(data, RCX) == Some(0)
        && table.op0_register() == RAX
        && mem(table, RCX) == Some(8)
        && method.op0_register() == RAX
        && mem(method, RAX).is_some()
        && argument.op0_register() == RCX
        && argument.op1_register() == RDX
        && tail.is_jmp_near_indirect()
        && tail.is_ip_rel_memory_operand()
        && tail.ip_rel_memory_address() == guard)
        .then_some(RateClock { getter, rate })
}

fn lifetime(image: &Image, file: &[(usize, usize)], render: [Call; 2]) -> Result<([Call; 2], usize, usize), String> {
    let type_id = |site| {
        let start = image.function_start(site).ok_or("missing audio render wrapper")?;
        one(refs(&body(image, start), Mnemonic::Pcmpeqb), "audio renderer TypeId")
    };
    let id = type_id(render[0].site)?;
    let value = image.read(id, 16).ok_or("missing audio TypeId")?;
    if image.read(type_id(render[1].site)?, 16) != Some(value)
        || !image
            .find(TYPE.as_bytes())
            .into_iter()
            .any(|name| name.checked_sub(16).and_then(|at| image.read(at, 16)) == Some(value))
    {
        return Err("audio renderers do not identify AudioView".into());
    }
    // Both attachment constructors are reached from native audio.rs.
    // GPUI's insertion copies a sized value into the matching Any vtable.
    let mut constructors = BTreeSet::new();
    for &(start, _) in file {
        for (_, call) in calls(&body(image, start)) {
            constructors.insert(call.method);
        }
    }
    let mut sites = Vec::new();
    let mut layouts = BTreeSet::new();
    let named = functions_referencing(image, TYPE.as_bytes());
    for start in constructors {
        let code = body(image, start);
        if !calls(&code).any(|(_, call)| named.contains(&call.method)) {
            continue;
        }
        for (_, call) in calls(&code) {
            if let Some(layout) = allocation(image, call.method, id) {
                sites.push(call);
                layouts.insert(layout);
            }
        }
    }
    let (drop, size) = one(layouts, "audio entity layout")?;
    Ok((two(sites, "constructors")?, drop, size))
}

pub(super) fn locate(image: &Image, video: &Player) -> Result<Audio, String> {
    let (offset, backend) = model_adapter(image, video.backend.method, RDX).ok_or("missing shared player handle")?;
    let (playing_offset, playing) =
        model_adapter(image, video.playing.method, RCX).ok_or("missing shared play state")?;
    let (rate_offset, set_rate) = model_adapter(image, video.set_rate, RCX).ok_or("missing shared rate action")?;
    if offset != playing_offset || offset != rate_offset {
        return Err("playback controller offsets disagree".into());
    }
    let file = image.functions_in_file(b"discord-desktop-media-viewer-view/src/audio.rs");
    let (renderer, code) = one(
        file.iter().filter_map(|&(start, _)| {
            let code = body(image, start);
            let renders = calls(&code).any(|(_, call)| call.method == playing)
                && calls(&code).filter(|(_, call)| call.method == backend).count() == 2;
            renders.then_some((start, code))
        }),
        "audio renderer",
    )?;
    let render = two(
        image
            .call_refs(renderer)
            .into_iter()
            .map(|site| Call { site, method: renderer })
            .collect(),
        "renderers",
    )?;
    let (create, drop, size) = lifetime(image, &file, render)?;

    // The renderer first copies the controller, then acquires the backend
    // directly from the same field that the destructor releases.
    let mut handles = calls(&code).filter(|(_, call)| call.method == backend);
    let (first, backend) = handles.next().ok_or("missing audio backend")?;
    let (second, _) = handles.next().ok_or("missing audio controller")?;
    let model = lea(&code[second.saturating_sub(4)..second], RDX, R12).ok_or("missing audio model")?;
    if model.checked_add(80).is_none_or(|end| end > size)
        || !body(image, drop).iter().take_while(|i| !i.is_call_near()).any(|i| {
            i.mnemonic() == Mnemonic::Add
                && i.op0_register() == RCX
                && i.op1_kind() == OpKind::Immediate32to64
                && i.immediate32to64() as usize == model
        })
        || !calls(&code[second..]).any(|(_, call)| call.method == video.release)
    {
        return Err("audio controller lifetime is unverified".into());
    }
    let (index, playing) = one(
        calls(&code).filter(|&(index, call)| {
            index > first
                && index < second
                && call.method == playing
                && code
                    .get(index + 1)
                    .is_some_and(|i| i.mnemonic() == Mnemonic::Mov && i.op1_register() == AL)
        }),
        "audio play state",
    )?;
    let snapshot = body(image, video.snapshot);
    let (getter, rate) = rate_field(&snapshot, video.rate)?;
    let (at, clock) = one(
        calls(&code).filter(|&(at, call)| at > index && at < second && call.method == getter),
        "typed audio clock",
    )?;
    let player_id = one(refs(&code[index..at], Mnemonic::Pcmpeqb), "audio backend TypeId")?;
    if !refs(&snapshot, Mnemonic::Pcmpeqb).any(|value| value == player_id) {
        return Err("audio and video clock types disagree".into());
    }
    if !super::locate::audio_backend(image, backend.method, playing.method) {
        return Err("unverified audio backend dispatch".into());
    }
    for (target, args) in [(renderer, 4), (create[0].method, 4), (drop, 1)] {
        arguments::forwards(image, target, args).map_err(|e| e.describe("audio playback"))?;
    }
    Ok(Audio {
        create,
        render,
        drop,
        backend,
        playing,
        clock,
        model,
        rate,
        set_rate,
    })
}
