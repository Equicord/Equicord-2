//! AudioView uses the same seek dispatch as VideoView but a different
//! controller address and separate reads for elapsed time and duration.

use super::audio::Audio;
use super::locate::{body, calls, lea, mem, model_adapter, one};
use super::{Call, Player};
use crate::utils::image::Image;
use iced_x86::Register::{R8, RAX, RBP, RBX, RCX, RDX, XMM0, XMM1};
use iced_x86::{Instruction, Mnemonic};

pub(super) struct Transport {
    pub(super) position: Call,
    pub(super) duration: usize,
    pub(super) seek: usize,
}

// The video snapshot copies the clock's Option<f64> into the same fields
// consumed by both native layouts. Verify the tag's spill and reload too.
fn duration_offset(code: &[Instruction], audio: &Audio, video: &Player) -> Result<usize, String> {
    let offsets = calls(code).filter_map(|(index, call)| {
        if call.method != audio.clock.method {
            return None;
        }
        let mut rest = code[index + 1..].iter().filter(|i| i.mnemonic() != Mnemonic::Nop);
        let tag = rest.next()?;
        let spill = rest.next()?;
        let value = rest.next()?;
        let offset = mem(value, RAX)?;
        let slot = mem(spill, RBP)?;
        if tag.mnemonic() != Mnemonic::Mov
            || tag.op0_register().size() != 8
            || mem(tag, RAX)?.checked_add(8)? != offset
            || offset.checked_add(8)? > audio.rate
            || spill.mnemonic() != Mnemonic::Mov
            || spill.op1_register() != tag.op0_register()
            || value.mnemonic() != Mnemonic::Movq
        {
            return None;
        }
        code[index + 1..]
            .windows(3)
            .any(|triple| {
                let [read, flag, payload] = triple else { return false };
                read.mnemonic() == Mnemonic::Mov
                    && mem(read, RBP) == Some(slot)
                    && flag.mnemonic() == Mnemonic::Mov
                    && flag.op1_register() == read.op0_register()
                    && mem(flag, RBX) == Some(0)
                    && payload.mnemonic() == Mnemonic::Movq
                    && payload.op1_register() == value.op0_register()
                    && mem(payload, RBX) == Some(video.duration)
            })
            .then_some(offset)
    });
    one(offsets, "audio duration")
}

// In the fallback branch, VideoView reads position through its controller.
// AudioView makes this exact read on the same copy as its playing getter.
fn position_read(
    renderer: &[Instruction],
    snapshot: &[Instruction],
    audio: &Audio,
    video: &Player,
) -> Result<Call, String> {
    let playing = renderer
        .iter()
        .position(|i| i.ip() as usize == audio.playing.site)
        .ok_or("missing play site")?;
    let local = lea(&renderer[playing.saturating_sub(4)..playing], RCX, RBP).ok_or("missing controller copy")?;
    let position = calls(renderer).filter_map(|(index, call)| {
        if call.site <= audio.backend.site
            || call.site >= audio.playing.site
            || lea(&renderer[index.saturating_sub(4)..index], RCX, RBP) != Some(local)
        {
            return None;
        }
        let save = |i: &Instruction| i.mnemonic() == Mnemonic::Movdqa && i.op1_register() == XMM0;
        let next = |i: &Instruction| i.mnemonic() != Mnemonic::Nop;
        if !renderer[index + 1..]
            .iter()
            .copied()
            .find(next)
            .is_some_and(|i| save(&i))
        {
            return None;
        }
        let (at, _) = calls(snapshot).find(|(_, read)| read.method == call.method)?;
        let result = snapshot[at + 1..].iter().copied().find(next)?;
        (save(&result)
            && snapshot[at + 1..].iter().any(|i| {
                i.mnemonic() == Mnemonic::Movq
                    && mem(i, RBX) == Some(video.position)
                    && i.op1_register() == result.op0_register()
            }))
        .then_some(call)
    });
    one(position, "audio elapsed time")
}

pub(super) fn locate(image: &Image, video: &Player, audio: &Audio) -> Result<Transport, String> {
    let snapshot = body(image, video.snapshot);
    let renderer = body(image, audio.render[0].method);
    let duration = duration_offset(&snapshot, audio, video)?;
    let position = position_read(&renderer, &snapshot, audio, video)?;
    super::audio_toggle::position_dispatch(image, audio.playing.method, &body(image, position.method))
        .ok_or("unverified audio position dispatch")?;
    let (model, seek) = model_adapter(image, video.seek, RCX).ok_or("missing audio seek adapter")?;
    if model_adapter(image, video.playing.method, RCX) != Some((model, audio.playing.method)) {
        return Err("seek and playback use different audio controllers".into());
    }
    // Verify the common controller against the native AudioView action on
    // its own entity. The action seeks in seconds then checks play state.
    let action = image
        .call_refs(seek)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .any(|host| {
            let code = body(image, host);
            let Some((at, _)) = calls(&code).find(|(_, call)| call.method == seek) else {
                return false;
            };
            let Some([model, time, app]) = code.get(at.saturating_sub(3)..at) else {
                return false;
            };
            model.mnemonic() == Mnemonic::Mov
                && model.op0_register() == RCX
                && lea(&code[..at], model.op1_register(), RDX) == Some(audio.model)
                && calls(&code[..at]).any(|(_, call)| call.method == position.method)
                && time.mnemonic() == Mnemonic::Movaps
                && time.op0_register() == XMM1
                && time.op1_register() == XMM0
                && app.mnemonic() == Mnemonic::Mov
                && app.op0_register() == R8
                && calls(&code[at + 1..])
                    .next()
                    .is_some_and(|(_, next)| next.method == audio.playing.method)
        });
    if !action {
        return Err("audio seek did not match the native action".into());
    }
    Ok(Transport {
        position,
        duration,
        seek,
    })
}

#[test]
fn locates_the_native_audio_timeline_and_seek_controller() {
    use crate::utils::pins::{Offset, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let video = super::locate::player(&image).unwrap();
    let mut audio = super::audio::locate(&image, &video).unwrap();
    let transport = locate(&image, &video, &audio).unwrap();
    let mut code = body(&image, transport.position.method);
    let check = |code: &[Instruction]| super::audio_toggle::position_dispatch(&image, audio.playing.method, code);
    assert!(check(&code).is_some());
    let last = code.last_mut().unwrap();
    last.set_memory_displacement64(last.ip_rel_memory_address() + 8);
    assert!(check(&code).is_none());
    let mut code = body(&image, transport.position.method);
    code.iter_mut()
        .rev()
        .find(|i| i.op0_register() == R8)
        .unwrap()
        .set_op1_register(RCX);
    assert!(check(&code).is_none());
    let mut pins = Pins::open(&image, "audio_transport");
    pins.address("position", transport.position.method);
    pins.address("position_site", transport.position.site);
    pins.pin("duration_offset", Offset(transport.duration));
    pins.address("seek", transport.seek);
    audio.model += 8;
    assert!(locate(&image, &video, &audio).is_err());
}
