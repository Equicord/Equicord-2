//! Observe the recorder's own renders, including transitions that only
//! invalidate the child element. No samples or recording buffers are read.
//! Stopping uses the recorder's own finish transition, the same one its stop
//! button and time limit call, so Phoenix still owns the preview and Send.

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::{Bar, Recording};
use crate::patches::locate::functions_referencing;
use crate::patches::open_channel;
use crate::plugin_api::composer::{self, ACCOUNT, PANES, observe};
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};

const BAR_TYPE: &str = "discord_desktop_chat::voice_messages::recorder::RecordingBar";

struct Layout {
    render: usize,
    site: usize,
    channel: usize,
    phase: usize,
    /// RecordingBar::finish(&mut self, send: bool, &mut Context<Self>).
    finish: usize,
    /// The RecordingBar TypeId the composer's query downcasts to.
    kind: [u64; 2],
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
// Recent bars' own entity handles, taken from their Context while rendering.
static HANDLES: Mutex<Vec<[u64; 4]>> = Mutex::new(Vec::new());
const MOST_HANDLES: usize = 4;

fn body(image: &Image, at: usize) -> Vec<Instruction> {
    let Some((start, end)) = image.function_bounds(at) else {
        return Vec::new();
    };
    let Some(bytes) = image.read(start, end - start) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

fn type_id(code: &[Instruction]) -> Option<u64> {
    code.iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Pcmpeqb && ins.is_ip_rel_memory_operand())
        .map(Instruction::ip_rel_memory_address)
}

fn field(ins: &Instruction, op: Mnemonic, value: u64) -> bool {
    ins.mnemonic() == op
        && ins.op0_kind() == OpKind::Memory
        && matches!(
            ins.op1_kind(),
            OpKind::Immediate8to32 | OpKind::Immediate8to64 | OpKind::Immediate32to64
        )
        && ins.immediate(1) == value
}

// Rendering checks the running timer and the preview player. Its time-limit
// path calls the same 1 -> 2 transition as the send button. The other arm
// consumes the preview VoiceMessageView in state 3 and starts sending in 4.
fn transition(
    image: &Image,
    stop: usize,
    render: &[Instruction],
    senders: &std::collections::BTreeSet<usize>,
) -> Option<usize> {
    let code = body(image, stop);
    let offset = code
        .iter()
        .find(|i| field(i, Mnemonic::Cmp, 1) && i.memory_base() == Register::RCX)?
        .memory_displacement64();
    let stored = code
        .iter()
        .find(|i| field(i, Mnemonic::Mov, 2) && i.memory_displacement64() == offset)?;
    if !code.iter().any(|i| {
        i.mnemonic() == Mnemonic::Mov && i.op0_register() == stored.memory_base() && i.op1_register() == Register::RCX
    }) {
        return None;
    }
    let check = render
        .iter()
        .find(|i| field(i, Mnemonic::Cmp, 1) && i.memory_displacement64() == offset)?;
    let base = check.memory_base();
    if !render
        .iter()
        .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == base && i.op1_register() == Register::RDX)
        || !render
            .iter()
            .any(|i| field(i, Mnemonic::Cmp, 3) && i.memory_base() == base && i.memory_displacement64() == offset)
    {
        return None;
    }
    for caller in image
        .callers(stop)
        .into_iter()
        .filter_map(|site| image.function_start(site))
    {
        for send in image
            .callees(caller, Callees::CALLS)
            .into_iter()
            .filter(|at| senders.contains(at))
        {
            let send = body(image, send);
            if send
                .iter()
                .any(|i| field(i, Mnemonic::Cmp, 3) && i.memory_displacement64() == offset)
                && send.windows(2).any(|pair| {
                    pair[0].mnemonic() == Mnemonic::Lea
                        && pair[0].memory_displacement64() == offset
                        && field(&pair[1], Mnemonic::Mov, 4)
                        && pair[1].memory_base() == pair[0].op0_register()
                        && pair[1].memory_displacement64() == 0
                })
            {
                return Some(offset as usize);
            }
        }
    }
    None
}

fn locate(image: &Image, bar: &Bar) -> Result<Layout, String> {
    let delete = functions_referencing(image, b"voice-message-delete");
    let send = functions_referencing(image, b"voice-message-send-hover");
    let players = functions_referencing(image, b"discord_desktop_chat::voice_messages::player::VoiceMessageView");
    let kind = type_id(&body(image, bar.getter)).ok_or("missing recorder type check")?;
    let mut matches = Vec::new();
    for &render in delete.intersection(&send) {
        let [site] = image.callers(render)[..] else { continue };
        let code = body(image, render);
        if type_id(&body(image, site)) != Some(kind)
            || !code
                .iter()
                .any(|i| i.mnemonic() == Mnemonic::Lea && i.memory_displacement64() as usize == bar.channel)
        {
            continue;
        }
        for stop in image.callees(render, Callees::CALLS) {
            if let Some(phase) = transition(image, stop, &code, &players) {
                matches.push(Layout {
                    render,
                    site,
                    channel: bar.channel,
                    phase,
                    finish: stop,
                    kind: [0; 2],
                });
            }
        }
    }
    let [mut layout]: [Layout; 1] = matches
        .try_into()
        .map_err(|_: Vec<Layout>| "recorder phase not unique")?;
    arguments::forwards(image, layout.render, 4).map_err(|err| err.describe("recorder render"))?;
    arguments::forwards(image, layout.finish, 3).map_err(|err| err.describe("recorder finish"))?;
    let kind = image.read(kind as usize, 16).ok_or("recorder type ID unreadable")?;
    let word = |half: &[u8]| u64::from_le_bytes(half.try_into().expect("eight bytes"));
    layout.kind = [word(&kind[..8]), word(&kind[8..])];
    Ok(layout)
}

fn name(tag: u64) -> Option<&'static str> {
    match tag {
        1 => Some("recording"),
        2 => Some("finishing"),
        3 => Some("preview"),
        4 => Some("sending"),
        _ => None,
    }
}

impl Layout {
    unsafe fn read(&self, bar: *const u8) -> (u64, Option<&'static str>) {
        // SAFETY: the typed RecordingBar borrow is current. Both fields were
        // checked against its query, renderer and native transition handlers.
        unsafe {
            let channel = bar.add(self.channel).cast::<u64>().read_unaligned();
            let tag = bar.add(self.phase).cast::<u64>().read_unaligned();
            (channel, name(tag))
        }
    }
}

pub(super) unsafe fn snapshot(app: *mut c_void, channel: u64, view: u64) -> Recording {
    let mut status = Recording { view, phase: None };
    if view != 0
        && let Some(layout) = LAYOUT.get()
    {
        // SAFETY: this exact entity has just passed the recording query's
        // client, channel and type guards. Do not retain its borrowed pointer.
        unsafe {
            composer::inspect_entity(app, view, |bar| {
                let (id, phase) = layout.read(bar);
                if id == channel {
                    status.phase = phase;
                }
                true
            });
        }
    }
    status
}

type Render = unsafe extern "C-unwind" fn(*mut c_void, *mut u8, *mut c_void, *mut u64) -> *mut c_void;

unsafe extern "C-unwind" fn render(out: *mut c_void, bar: *mut u8, window: *mut c_void, cx: *mut u64) -> *mut c_void {
    let layout = LAYOUT.get().expect("recorder render installed");
    // SAFETY: the checked listener downcasts a RecordingBar and passes its
    // own Context (app, entity id, ...). Phoenix retains the result.
    let (result, view, channel, phase) = unsafe {
        let original: Render = std::mem::transmute(layout.render);
        let result = original(out, bar, window, cx);
        let (channel, phase) = layout.read(bar);
        (result, cx.add(1).read_unaligned(), channel, phase)
    };
    // SAFETY: the bar's own Context is (app, then its WeakEntity handle).
    remember(unsafe { cx.add(1).cast::<[u64; 4]>().read_unaligned() });
    let current = Recording { view, phase };
    let mut changed = false;
    {
        let mut panes = PANES.lock().unwrap_or_else(|err| err.into_inner());
        let account = ACCOUNT.load(Ordering::Acquire);
        for pane in panes.values_mut() {
            if pane.composer.account == account
                && pane.composer.window == window as usize
                && pane.composer.channel == channel
                && let Some(previous) = pane.recorder.as_mut()
            {
                changed |= previous.update(current);
            }
        }
    }
    if changed {
        observe::notify(channel);
    }
    result
}

fn remember(handle: [u64; 4]) {
    if handle[0] == 0 {
        return;
    }
    let mut handles = HANDLES.lock().unwrap_or_else(|err| err.into_inner());
    if handles.first() == Some(&handle) {
        return;
    }
    handles.retain(|known| known[0] != handle[0]);
    handles.insert(0, handle);
    handles.truncate(MOST_HANDLES);
}

// Only a handle with the located RecordingBar type can be updated.
fn handle(view: u64, kind: [u64; 2]) -> Option<[u64; 4]> {
    HANDLES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .iter()
        .find(|handle| handle[0] == view && handle[2..] == kind)
        .copied()
}

pub(super) fn can_finish() -> bool {
    LAYOUT.get().is_some() && open_channel::update_entity().is_some()
}

type Finish = unsafe extern "C-unwind" fn(*mut c_void, u8, *mut c_void);

/// Ends an active recording in this channel and opens Phoenix's own preview.
///
/// # Safety
/// Pass the live App on the GPUI thread, outside any entity update.
pub(super) unsafe fn finish(app: *mut c_void, view: u64, channel: u64) -> bool {
    let Some(layout) = LAYOUT.get() else { return false };
    let Some(handle) = handle(view, layout.kind) else {
        return false;
    };
    let mut recording = false;
    // SAFETY: a null lookup means the bar was released or is leased. The
    // render hook verified both fields on this exact type.
    unsafe {
        composer::inspect_entity(app, view, |bar| {
            recording = layout.read(bar) == (channel, Some("recording"));
            true
        });
    }
    if !recording {
        return false;
    }
    let mut finished = false;
    open_channel::update(app, handle, BAR_TYPE, |bar, cx| {
        // SAFETY: GPUI leases this RecordingBar with its own Context. finish
        // rechecks the recording phase itself and never sends (send = false).
        unsafe {
            let finish: Finish = std::mem::transmute(layout.finish);
            finish(bar, 0, cx);
        }
        finished = true;
    });
    finished
}

pub(super) fn install(image: &Image, bar: &Bar) -> Result<(), String> {
    let layout = locate(image, bar)?;
    replace_direct_call(image, layout.site, layout.render, render as *const () as usize, || {
        LAYOUT.set(layout).map_err(|_| "recorder render already installed")
    })
}

#[test]
fn recording_transitions_ignore_closed_replaced_and_unchanged_entities() {
    let mut previous = Recording { view: 4, phase: None };
    let current = |view, tag| Recording { view, phase: name(tag) };
    assert!(!previous.update(current(5, 1)));
    assert!(previous.update(current(4, 1)));
    assert_eq!(previous.phase, Some("recording"));
    assert!(!previous.update(current(4, 1)));
    assert!(previous.update(current(4, 2)));
    assert_eq!(previous.phase, Some("finishing"));
    assert!(previous.update(current(4, 3)));
    assert_eq!(previous.phase, Some("preview"));
    assert!(previous.update(current(4, 4)));
    assert_eq!(previous.phase, Some("sending"));
    assert!(previous.update(current(4, u64::MAX)));
    assert_eq!(previous.phase, None);
    assert!(!current(0, 0).update(current(0, 1)));
}

#[test]
fn locates_native_recording_transitions_and_render() {
    use crate::utils::pins::{Offset, Pins};
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let fields = composer::locate(&image).unwrap();
    let renderer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
    let bar = super::locate::bar(&image, renderer, &fields).unwrap();
    let layout = locate(&image, &bar).unwrap();
    let mut pins = Pins::open(&image, "recording_phase");
    pins.address("site", layout.site);
    pins.address("render", layout.render);
    pins.pin("channel_offset", Offset(layout.channel));
    pins.pin("phase_offset", Offset(layout.phase));
    pins.address("finish", layout.finish);
}

#[test]
fn recorder_finish_only_targets_a_rendered_bar_of_the_located_type() {
    let kind = [11, 12];
    let bar = |view| [view, 5, kind[0], kind[1]];
    HANDLES.lock().unwrap().clear();
    remember([0, 5, 11, 12]);
    assert_eq!(handle(0, kind), None, "a missing entity is never remembered");
    remember(bar(7));
    remember([8, 5, 1, 2]);
    assert_eq!(handle(7, kind), Some(bar(7)));
    assert_eq!(handle(8, kind), None, "another entity type is refused");
    assert_eq!(handle(9, kind), None);
    for view in 20..20 + MOST_HANDLES as u64 {
        remember(bar(view));
    }
    assert_eq!(handle(7, kind), None, "old bars expire");
    remember(bar(20));
    assert_eq!(HANDLES.lock().unwrap().iter().filter(|h| h[0] == 20).count(), 1);
    HANDLES.lock().unwrap().clear();
}
