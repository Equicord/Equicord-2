//! The native audio toggle uses a borrowed Window and App. Its state
//! includes a pending play as well as the backend's playing flag.

use std::collections::BTreeSet;

use iced_x86::Register::{AL, R8, R9, R9D, R14, R15, RAX, RBP, RBX, RCX, RDI, RDX, RSI, RSP};
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::Player;
use super::audio::{Audio, TYPE};
use super::locate::{body, calls, lea, mem, one, refs};
use crate::patches::locate::functions_referencing;
use crate::utils::{arguments, image::Image};

pub(super) struct Toggle {
    pub(super) method: usize,
    pub(super) indicator: usize,
}

fn copies(code: &[Instruction], to: Register, from: Register) -> bool {
    code.iter()
        .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == to && i.op1_register() == from)
}

#[derive(PartialEq, Eq)]
struct Dispatch {
    context: usize,
    data: usize,
    guard: usize,
}

// The shared controller forwards App in R8, a borrowed field in RDX,
// and the data pointer in RCX. Verify the complete leaf up to the guarded
// virtual dispatch, including all argument registers and both pointer loads.
fn dispatch(code: &[Instruction]) -> Option<(Dispatch, usize)> {
    let [app, receiver, table, field, method, this, jump] = code else {
        return None;
    };
    let load = |i: &Instruction, dst, base| {
        (i.mnemonic() == Mnemonic::Mov && i.op0_register() == dst && i.op1_kind() == OpKind::Memory)
            .then(|| mem(i, base))?
    };
    let data = load(receiver, R9, RCX)?;
    let context = mem(field, RCX)?;
    let slot = load(method, RAX, RAX)?;
    if !copies(&[*app], R8, RDX)
        || load(table, RAX, RCX)? != data.checked_add(8)?
        || data.checked_add(16)? > 80
        || context >= data
        || ![context, data, slot].iter().all(|n| n.is_multiple_of(8))
        || field.mnemonic() != Mnemonic::Lea
        || field.op0_register() != RDX
        || !copies(&[*this], RCX, R9)
        || !jump.is_jmp_near_indirect()
        || !jump.is_ip_rel_memory_operand()
        || code.iter().any(Instruction::has_segment_prefix)
    {
        return None;
    }
    let guard = jump.ip_rel_memory_address() as usize;
    Some((Dispatch { context, data, guard }, slot))
}

fn leaf(image: &Image, method: usize) -> Option<[Instruction; 7]> {
    let mut decoder = Decoder::with_ip(64, image.read(method, 64)?, method as u64, DecoderOptions::NONE);
    let code = std::array::from_fn(|_| decoder.decode());
    code.iter()
        .all(|i| image.function_bounds(i.ip() as usize).is_none())
        .then_some(code)
}

// The position getter saves App and the same three controller fields
// across the first virtual call, then tail-dispatches with the same
// arguments after restoring its stack. The guard address is loader-owned.
pub(super) fn position_dispatch(image: &Image, playing: usize, code: &[Instruction]) -> Option<()> {
    let (layout, indicator) = dispatch(&leaf(image, playing)?)?;
    if !super::locate::balanced_dispatch(code) {
        return None;
    }
    let [
        saves @ ..,
        reserve,
        app,
        data,
        table,
        context,
        first,
        rcx,
        rdx,
        r8,
        call,
        second,
        again_rcx,
        again_rdx,
        again_r8,
        release,
        _,
        _,
        _,
        _,
        tail,
    ] = code
    else {
        return None;
    };
    let guard = |i: &Instruction| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() as usize == layout.guard;
    let saved = |i: &Instruction| saves.iter().any(|save| save.op0_register() == i.op0_register());
    let forwards = |i: &Instruction, to, source: &Instruction| {
        i.mnemonic() == Mnemonic::Mov && i.op0_register() == to && i.op1_register() == source.op0_register()
    };
    let method = |i: &Instruction| {
        (i.mnemonic() == Mnemonic::Mov && i.op0_register() == RAX).then(|| mem(i, table.op0_register()))?
    };
    let slots = BTreeSet::from([method(first)?, method(second)?, indicator]);
    let registers = [app, data, table, context].map(|i| i.op0_register() as u32);
    (saves.len() == 4
        && reserve.mnemonic() == Mnemonic::Sub
        && release.mnemonic() == Mnemonic::Add
        && [app, data, table, context].iter().all(|i| saved(i))
        && BTreeSet::from(registers).len() == 4
        && app.mnemonic() == Mnemonic::Mov
        && app.op1_register() == RDX
        && data.mnemonic() == Mnemonic::Mov
        && mem(data, RCX) == Some(layout.data)
        && table.mnemonic() == Mnemonic::Mov
        && mem(table, RCX) == layout.data.checked_add(8)
        && context.mnemonic() == Mnemonic::Lea
        && mem(context, RCX) == Some(layout.context)
        && slots.len() == 3
        && slots.iter().all(|slot| slot.is_multiple_of(8))
        && [rcx, again_rcx].iter().all(|i| forwards(i, RCX, data))
        && [rdx, again_rdx].iter().all(|i| forwards(i, RDX, context))
        && [r8, again_r8].iter().all(|i| forwards(i, R8, app))
        && call.is_call_near_indirect()
        && guard(call)
        && tail.is_jmp_near_indirect()
        && guard(tail))
    .then_some(())
}

fn shared_controller(image: &Image, methods: [usize; 4]) -> Option<()> {
    let [playing, play, pause, pending] = methods.map(|at| dispatch(&leaf(image, at)?));
    let (layout, playing) = playing?;
    let (start, play) = play?;
    let (stop, pause) = pause?;
    let (wait, pending) = pending?;
    (layout == start
        && layout == stop
        && layout == wait
        && play.checked_add(8)? == pause
        && BTreeSet::from([playing, play, pause, pending]).len() == 4
        && image.read(layout.guard, 8).is_some())
    .then_some(())
}

// The video controller's toggle asks the shared play-state getter, then
// invokes the two dispatches on opposite branches on the same controller.
fn controls(image: &Image, video: &Player, audio: &Audio) -> Result<(usize, usize), String> {
    let parents = body(image, video.toggle);
    let choices = calls(&parents).filter_map(|(_, parent)| {
        let code = body(image, parent.method);
        let mut commands = calls(&code);
        let (check_at, check) = commands.next()?;
        let (pause_at, pause) = commands.next()?;
        let (_, play) = commands.next()?;
        let branch = code.get(pause_at - 1)?;
        let args = &code[check_at + 1..pause_at];
        (check.method == audio.playing.method
            && commands.next().is_none()
            && copies(args, RCX, RBX)
            && copies(args, RDX, RSI)
            && args
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Test && i.op0_register() == AL)
            && branch.mnemonic() == Mnemonic::Je
            && branch.near_branch_target() as usize == play.site)
            .then_some((pause.method, play.method))
    });
    one(choices.collect::<BTreeSet<_>>(), "audio play and pause")
}

// The pause and pending branches restore the same two controller arguments.
// The other branch of the toggle keeps Window between the view and App.
fn controller_tail(code: &[Instruction]) -> Option<usize> {
    let [model, app, release, a, b, c, jump] = code else {
        return None;
    };
    (copies(&[*model], RCX, RDI)
        && copies(&[*app], RDX, RSI)
        && release.mnemonic() == Mnemonic::Add
        && release.op0_register() == Register::RSP
        && [a, b, c].iter().all(|i| i.mnemonic() == Mnemonic::Pop)
        && jump.is_jmp_near())
    .then_some(jump.near_branch_target() as usize)
}

fn routes(toggle: &[Instruction], indicator: &[Instruction], audio: &Audio, pause: usize) -> Option<(usize, usize)> {
    let (at, _) = calls(toggle).next()?;
    let test = toggle.get(at + 1)?;
    let branch = toggle.get(at + 2)?;
    let clear = toggle.get(at + 3)?;
    let model = toggle.get(at + 4)?;
    let split = toggle.iter().position(|i| i.ip() == branch.near_branch_target())?;
    let initial = &toggle[..at];
    if !copies(initial, RSI, R8)
        || !copies(initial, RBX, RDX)
        || !copies(initial, RDI, RCX)
        || !copies(initial, RDX, R8)
        || test.mnemonic() != Mnemonic::Test
        || test.op0_register() != AL
        || branch.mnemonic() != Mnemonic::Je
        || clear.mnemonic() != Mnemonic::Mov
        || clear.op1_kind() != OpKind::Immediate8
        || clear.immediate8() != 0
        || model.mnemonic() != Mnemonic::Add
        || model.op0_register() != RDI
        || model.op1_kind() != OpKind::Immediate32to64
        || model.immediate32to64() as usize != audio.model
        || controller_tail(toggle.get(at + 5..split)?)? != pause
    {
        return None;
    }
    let resume = &toggle[split..];
    let begin = resume.last()?;
    if !copies(resume, RCX, RDI) || !copies(resume, RDX, RBX) || !copies(resume, R8, RSI) || !begin.is_jmp_near() {
        return None;
    }
    let (read, playing) = calls(indicator).next()?;
    let initial = &indicator[..read];
    let pending = indicator.iter().position(Instruction::is_jmp_near)?;
    let flag = indicator.get(pending.checked_sub(8)?)?;
    if playing.method != audio.playing.method
        || !copies(initial, RSI, RDX)
        || !copies(initial, RBX, RCX)
        || !copies(initial, RCX, RDI)
        || lea(initial, RDI, RCX) != Some(audio.model)
        || flag.mnemonic() != Mnemonic::Cmp
        || mem(flag, RBX)? != mem(clear, RDI)?
        || flag.op1_kind() != OpKind::Immediate8
        || flag.immediate8() != 1
        || indicator[pending - 7].mnemonic() != Mnemonic::Jne
    {
        return None;
    }
    Some((
        begin.near_branch_target() as usize,
        controller_tail(&indicator[pending - 6..=pending])?,
    ))
}

// App::update_entity takes a closure and vtable as its fifth and sixth
// arguments. Its first capture points to Window, saved from the click's
// R8. Follow both stack slots to the closure's first load, not just a
// reference to a table elsewhere in the event.
fn click_update(image: &Image, event: &[Instruction], update: usize) -> Option<usize> {
    let mut updates = calls(event).filter(|(_, call)| call.method == update);
    let (at, _) = updates.next()?;
    let args = event.get(at.checked_sub(6)?..at)?;
    let [table, vtable, closure, name, len, app] = args else {
        return None;
    };
    let initial = event.get(..calls(event).next()?.0)?;
    let captured = lea(&event[..at], R15, RBP)?;
    let data = lea(initial, RDI, RBP)?;
    let store = |i: &Instruction, base, offset, src| {
        i.mnemonic() == Mnemonic::Mov && mem(i, base) == Some(offset) && i.op1_register() == src
    };
    if updates.next().is_some()
        || !copies(initial, RBX, R8)
        || !copies(initial, RSI, R9)
        || !event[..at].iter().any(|i| store(i, RBP, captured, RBX))
        || !event[..at].iter().any(|i| store(i, RBP, data, R15))
        || table.mnemonic() != Mnemonic::Lea
        || table.op0_register() != RAX
        || !table.is_ip_rel_memory_operand()
        || !store(vtable, RSP, 5 * 8, RAX)
        || !store(closure, RSP, 4 * 8, RDI)
        || name.mnemonic() != Mnemonic::Lea
        || name.op0_register() != R8
        || !name.is_ip_rel_memory_operand()
        || image.read(name.ip_rel_memory_address() as usize, TYPE.len())? != TYPE.as_bytes()
        || len.mnemonic() != Mnemonic::Mov
        || len.op0_register() != R9D
        || len.op1_kind() != OpKind::Immediate32
        || len.immediate32() as usize != TYPE.len()
        || !copies(&[*app], RCX, RSI)
    {
        return None;
    }
    image.read_uint((table.ip_rel_memory_address() as usize).checked_add(24)?, 8)
}

fn load_window(update: &[Instruction]) -> bool {
    update.windows(2).any(|pair| {
        let [capture, window] = pair else { return false };
        capture.mnemonic() == Mnemonic::Mov
            && capture.op0_register() == RAX
            && mem(capture, RCX) == Some(0)
            && window.mnemonic() == Mnemonic::Mov
            && window.op0_register() == R14
            && mem(window, RAX) == Some(0)
    })
}

pub(super) fn locate(image: &Image, video: &Player, audio: &Audio, update_entity: usize) -> Result<Toggle, String> {
    let (pause, play) = controls(image, video, audio)?;
    let wrapper = image
        .function_start(audio.render[0].site)
        .ok_or("missing AudioView renderer")?;
    let id = one(refs(&body(image, wrapper), Mnemonic::Pcmpeqb), "audio renderer TypeId")?;
    let renderer = body(image, audio.render[0].method);
    let mut candidates = BTreeSet::new();
    for event in functions_referencing(image, TYPE.as_bytes()) {
        let Some(callback) = click_update(image, &body(image, event), update_entity) else {
            continue;
        };
        let update = body(image, callback);
        if !refs(&update, Mnemonic::Pcmpeqb).any(|value| value == id)
            || !load_window(&update)
            || !copies(&update, RBX, RDX)
            || !copies(&update, RDI, R9)
        {
            continue;
        }
        for (at, call) in calls(&update) {
            let args = &update[at.saturating_sub(3)..at];
            if !copies(args, RCX, RBX) || !copies(args, RDX, R14) || !copies(args, R8, RDI) {
                continue;
            }
            let toggle = body(image, call.method);
            let Some((_, check)) = calls(&toggle).next() else {
                continue;
            };
            if !calls(&renderer).any(|(_, test)| test.method == check.method) {
                continue;
            }
            let indicator = body(image, check.method);
            let Some((begin, pending)) = routes(&toggle, &indicator, audio, pause) else {
                continue;
            };
            let start = body(image, begin);
            if lea(&start, RBX, RCX) == Some(audio.model)
                && copies(&start, RCX, RBX)
                && copies(&start, RDX, R8)
                && calls(&start).next().is_some_and(|(_, command)| command.method == play)
            {
                candidates.insert((call.method, check.method, event, callback, begin, pending));
            }
        }
    }
    let (method, indicator, event, callback, begin, pending) = one(candidates, "audio click callback")?;
    shared_controller(image, [audio.playing.method, play, pause, pending]).ok_or("unverified audio dispatch")?;
    arguments::forwards(image, event, 4).map_err(|e| e.describe("audio click"))?;
    arguments::forwards(image, callback, 4).map_err(|e| e.describe("audio update"))?;
    arguments::forwards_with_proven_leaf(image, method, 3, pause, Some(begin))
        .map_err(|e| e.describe("audio toggle"))?;
    arguments::forwards_with_proven_leaf(image, indicator, 2, pending, None)
        .map_err(|e| e.describe("audio play indicator"))?;
    Ok(Toggle { method, indicator })
}

#[test]
fn locates_the_native_audio_toggle_and_pending_play_indicator() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let video = super::locate::player(&image).unwrap();
    let mut audio = super::audio::locate(&image, &video).unwrap();
    let update = crate::patches::open_channel::locate_update(&image).unwrap();
    let toggle = locate(&image, &video, &audio, update).unwrap();
    let mut pins = crate::utils::pins::Pins::open(&image, "audio_toggle");
    pins.address("action", toggle.method);
    pins.address("indicator", toggle.indicator);
    let (pause, play) = controls(&image, &video, &audio).unwrap();
    let method = body(&image, toggle.method);
    let indicator = body(&image, toggle.indicator);
    let (begin, pending) = routes(&method, &indicator, &audio, pause).unwrap();
    assert!(arguments::forwards(&image, toggle.method, 3).is_err());
    let check = |method, count, leaf, other| arguments::forwards_with_proven_leaf(&image, method, count, leaf, other);
    assert!(check(toggle.method, 3, play, Some(begin)).is_err());
    assert!(check(toggle.method, 3, pause, None).is_err());
    assert!(check(toggle.method, 3, pause, Some(toggle.indicator)).is_err());
    assert!(check(toggle.indicator, 2, pending + 1, None).is_err());
    assert!(check(toggle.indicator, 5, pending, None).is_err());
    assert!(shared_controller(&image, [audio.playing.method, play, pause, pause]).is_none());
    let mut leaf = leaf(&image, pending).unwrap();
    leaf[0].set_op1_register(R9);
    assert!(dispatch(&leaf).is_none());
    let mut events = functions_referencing(&image, TYPE.as_bytes())
        .into_iter()
        .filter_map(|address| {
            let event = body(&image, address);
            let callback = click_update(&image, &event, update)?;
            calls(&body(&image, callback))
                .any(|(_, call)| call.method == toggle.method)
                .then_some(event)
        });
    let mut event = events.next().unwrap();
    assert!(events.next().is_none());
    assert!(click_update(&image, &event, update + 1).is_none());
    let save_window = event
        .iter_mut()
        .find(|i| i.op0_register() == RBX && i.op1_register() == R8)
        .unwrap();
    save_window.set_op1_register(R9);
    assert!(click_update(&image, &event, update).is_none());
    audio.model += 8;
    assert!(locate(&image, &video, &audio, update).is_err());
}
