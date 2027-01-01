use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::{Mutex, OnceLock};

use serde_json::json;

use super::locate::functions_referencing;
use crate::components::gpui::{self, Gpui};
use crate::utils::arguments::{self, Abi};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{Op, Operand, Reg, Target};

const EVENT: &str = "equicord:voice-playback";
const TRANSCRIBE: &str = "equicord:transcribe-voice";

struct Layout {
    site: usize,
    render: usize,
    message: usize,
    playing: usize,
    position: usize,
    rate: Option<(usize, usize)>,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
static LAST: Mutex<Option<(u64, f64)>> = Mutex::new(None);

fn locate(image: &Image) -> Option<Layout> {
    let abi = arguments::abi(image).ok()?;
    let first = usize::from(abi != Abi::Arm64);
    let output = flow::output_register(abi);
    let callee = |op| match op {
        Op::Call(Target::Direct(target)) => Some(target),
        Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InCode),
        _ => None,
    };
    let players = image.functions_in_file(b"discord-desktop-chat/src/voice_messages/player.rs");
    let mut matches = Vec::new();
    for view in functions_referencing(image, b"voice-message-rate") {
        for call in image.callers(view) {
            let Some((render, end)) = image.function_bounds(call) else {
                continue;
            };
            if !players.contains(&(render, end)) {
                continue;
            }
            let mut pauses = BTreeSet::new();
            let mut fields = BTreeSet::new();
            flow::walk_with_output::<()>(image, render, end, |ins, state| {
                if let Some(target) = callee(ins.op)
                    && state.argument(0) == Value::Argument(0)
                    && state.argument(1) == Value::Argument(2)
                {
                    pauses.insert(target);
                }
                if let Op::Load { mem, size, pair, .. } = ins.op
                    && let Value::Offset {
                        from: Holder::Argument(0),
                        offset,
                    } = state.address(mem, 0)
                {
                    fields.insert((offset, size));
                    if pair.is_some() {
                        fields.insert((offset + i64::from(size), size));
                    }
                }
                ControlFlow::Continue(())
            });
            for pause in pauses {
                let Some((_, limit)) = image.function_bounds(pause) else {
                    continue;
                };
                let mut playing = None;
                flow::walk::<()>(image, pause, limit, |ins, state| {
                    if let Op::Store { src, mem, size: 1, .. } = ins.op
                        && state.operand(src) == Value::Constant(0)
                        && let Value::Offset {
                            from: Holder::Argument(0),
                            offset,
                        } = state.address(mem, 0)
                        && fields.contains(&(offset, 1))
                    {
                        playing = Some(offset);
                    }
                    if let Some(report) = callee(ins.op)
                        && let Some(playing) = playing
                        && let Value::Loaded {
                            from: Holder::Argument(0),
                            offset: message,
                            size: 8,
                        } = state.argument(1)
                        && let Value::Loaded {
                            from: Holder::Argument(0),
                            offset: position,
                            size: 8,
                        } = (if abi == Abi::Win64 {
                            state.argument(5)
                        } else {
                            state.value(Reg(33))
                        })
                        && [playing, message, position].into_iter().all(|n| n >= 0)
                        && fields.contains(&(position, 8))
                        && let Some((_, stop)) = image.function_bounds(report)
                    {
                        let found = flow::addresses(image, report, stop).into_iter().any(|(_, target)| {
                            let Some(serialize) = image.slot(target + 24, Slots::InImage) else {
                                return false;
                            };
                            let Some((start, finish)) =
                                image.function_bounds(serialize).filter(|&(s, _)| s == serialize)
                            else {
                                return false;
                            };
                            let names = flow::addresses(image, start, finish);
                            let [(_, message), (_, total), (_, end), ..] = names[..] else {
                                return false;
                            };
                            image.read(message, 10) == Some(b"message_id")
                                && image.read(total, 19) == Some(b"total_duration_secs")
                                && image.read(end, 17) == Some(b"end_duration_secs")
                        });
                        if found {
                            matches.push((render, message, playing, position));
                        }
                    }
                    ControlFlow::Continue(())
                });
            }
        }
    }
    let [(render, message, playing, position)] = <[_; 1]>::try_from(matches).ok()?;
    let [site] = <[_; 1]>::try_from(image.callers(render)).ok()?;
    arguments::forwards(image, render, first + 3).ok()?;
    let (_, end) = image.function_bounds(render)?;
    let key = b"libdiscord.voice_message_playback_rate";
    let mut readers = functions_referencing(image, key);
    readers.extend(
        image
            .literal_slice_refs(key)
            .into_iter()
            .flat_map(|slot| image.lea_refs(slot))
            .filter_map(|site| image.function_start(site)),
    );
    let mut rates = Vec::new();
    let mut accessor = None;
    let copy = flow::walk_with_output(image, render, end, |ins, state| {
        let Some(target) = callee(ins.op) else {
            return ControlFlow::Continue(());
        };
        let arg = state.argument(0);
        if readers.contains(&target) {
            let source = match arg {
                Value::Returned(Some(field)) if accessor == Some(field) => {
                    flow::walk(image, field, field + 16, |ins, state| match ins.op {
                        Op::Add { .. } => ControlFlow::Continue(()),
                        Op::Return => ControlFlow::Break(state.value(Reg(0))),
                        _ => ControlFlow::Break(Value::Unknown),
                    })
                    .unwrap_or(Value::Unknown)
                }
                value => value,
            };
            if let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = source
                && let Ok(offset) = usize::try_from(offset)
            {
                rates.push((target, offset));
            }
        }
        accessor = (arg == Value::Argument(0)).then_some(target);
        if state.value(output) == Value::Output && matches!(state.argument(first), Value::Stack(_)) {
            return ControlFlow::Break(target);
        }
        ControlFlow::Continue(())
    });
    let copy = copy?;
    let mut stored = [false; 2];
    let copied = flow::walk_with_output(image, copy, copy + 64, |ins, state| {
        match ins.op {
            Op::Store {
                src: Operand::Reg(reg),
                pair,
                mem,
                size: 16,
            } => {
                for (index, reg) in [Some(reg), pair].into_iter().flatten().enumerate() {
                    let offset = match state.address(mem, index as i64 * 16) {
                        Value::Output => 0,
                        Value::Offset {
                            from: Holder::Output,
                            offset: 16,
                        } => 16,
                        _ => return ControlFlow::Break(false),
                    };
                    stored[offset as usize / 16] = state.value(reg)
                        == Value::Loaded {
                            from: Holder::Argument(0),
                            offset,
                            size: 16,
                        };
                }
            }
            Op::Load { size: 16, .. } | Op::Move { .. } => {}
            Op::Return => return ControlFlow::Break(stored == [true, true]),
            _ => return ControlFlow::Break(false),
        }
        ControlFlow::Continue(())
    });
    if !copied? {
        return None;
    }
    let (start, end) = image.function_bounds(site)?;
    let mut slot = None;
    let consumes_copy = flow::walk(image, start, end, |ins, state| {
        if ins.at == site && matches!(state.value(output), Value::Stack(_)) {
            slot = Some(state.value(output));
        } else if let Some(slot) = slot
            && matches!(ins.op, Op::Call(_))
        {
            return ControlFlow::Break(callee(ins.op) == Some(copy) && state.argument(first) == slot);
        }
        ControlFlow::Continue(())
    })?;
    consumes_copy.then_some(Layout {
        site,
        render,
        message: message as usize,
        playing: playing as usize,
        position: position as usize,
        rate: match rates[..] {
            [a, b] if a == b && arguments::forwards(image, a.0, 1).is_ok() => Some(a),
            _ => None,
        },
    })
}

#[repr(C)]
struct Element([u64; 4]);

extern "C-unwind" fn render(player: *const u8, window: usize, cx: usize) -> Element {
    let layout = LAYOUT.get().unwrap();
    type Render = extern "C-unwind" fn(*const u8, usize, usize) -> Element;
    // SAFETY: the renderer and caller both move a four-word AnyElement through the hidden output pointer.
    let original: Render = unsafe { std::mem::transmute(layout.render) };
    let mut result = original(player, window, cx);
    let track = crate::api::gateway::has_after(EVENT);
    let button = crate::api::gateway::has_after(TRANSCRIBE) && gpui::is_ready();
    if !track && !button {
        return result;
    }
    // SAFETY: the view and its pause handler read these fields on the same borrowed player.
    let (id, playing, position) = unsafe {
        (
            player.add(layout.message).cast::<u64>().read_unaligned(),
            player.add(layout.playing).read() == 1,
            player.add(layout.position).cast::<f64>().read_unaligned(),
        )
    };
    if id == 0 {
        return result;
    }
    let channel = crate::plugin_api::extensions::live_context().channel_id;
    if button && channel != 0 {
        let g = Gpui;
        let (color, hover, _) = Gpui::slot_icon_colors(&serde_json::Value::Null);
        let glyph = g.hover_icon("icons/ChannelList.svg", 16.0, color, hover);
        let action = g.slot_glyph_button_owned(
            "voice-transcribe",
            &format!("{channel}:{id}"),
            "Transcribe Voice Message",
            glyph,
            24.0,
            6.0,
            None,
            |key| {
                if let Some((channel, message)) = key.split_once(':') {
                    crate::bridge::dispatch_event(TRANSCRIBE, json!({"channelId":channel,"messageId":message}));
                }
            },
        );
        let row = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.px::<2>(style.layout.gap, 4.0);
        });
        let row = g.push_any(row, result.0);
        g.into_any(g.child(row, action), result.0.as_mut_ptr().cast());
    }
    if !track || !position.is_finite() || position < 0.0 {
        return result;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if playing {
        if last.is_some_and(|(message, time)| message == id && (time - position).abs() < 0.1) {
            return result;
        }
        *last = Some((id, position));
    } else if last.is_some_and(|(message, _)| message == id) {
        *last = None;
    } else {
        return result;
    }
    drop(last);
    let rate = layout.rate.map(|(read, offset)| {
        // SAFETY: both rate reads borrow the same settings handle from the player and return an f32.
        unsafe {
            let read: extern "C-unwind" fn(*const u8) -> f32 = std::mem::transmute(read);
            read(player.add(offset))
        }
    });
    crate::bridge::dispatch_event(
        EVENT,
        json!({"messageId":id.to_string(),"channelId":channel.to_string(),"playing":playing,"position":position,"rate":rate}),
    );
    result
}

pub fn install(image: &Image) -> String {
    let Some(layout) = locate(image) else {
        return "voice playback: player not found".into();
    };
    let site = layout.site;
    match crate::utils::hook::replace_direct_call(image, site, layout.render, render as *const () as usize, || {
        LAYOUT.set(layout).map_err(|_| "voice player already installed")
    }) {
        Ok(()) => {
            crate::plugins::natives::register("hasVoicePlayerButton", |_| {
                Ok(serde_json::Value::Bool(gpui::is_ready()))
            });
            format!("voice playback at {site:#x}")
        }
        Err(e) => format!("voice playback: {e}"),
    }
}

#[test]
fn locates_background_voice_player() {
    use crate::utils::pins::{Offset, Pins};
    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            continue;
        };
        let layout = locate(&image).unwrap_or_else(|| panic!("{variable}: missing voice player"));
        let mut pins = Pins::open(&image, "voice_playback");
        pins.address("site", layout.site);
        pins.address("render", layout.render);
        pins.pin("message_offset", Some(Offset(layout.message)));
        pins.pin("playing_offset", Some(Offset(layout.playing)));
        pins.pin("position_offset", Some(Offset(layout.position)));
        let (rate, settings) = layout.rate.unwrap_or_else(|| panic!("{variable}: missing voice rate"));
        pins.address("rate", rate);
        pins.pin("settings_offset", Some(Offset(settings)));
    }
}
