// Phoenix's gateway session hands every inflated inbound frame to one function
// (`frame_handler`), and sends outbound frames through `SendQueue::push_foreground`
// (for client commands) and `encode_outbound_message` (for all frames including
// IDENTIFY/HEARTBEAT/RESUME).

use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(not(target_arch = "aarch64"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[cfg(not(target_arch = "aarch64"))]
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};

use crate::api::gateway::{self, OutboundVerdict};
use crate::log;
use crate::utils::arguments;
#[cfg(target_arch = "aarch64")]
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], *const usize, u64, *mut u8) -> *mut u8;
#[cfg(not(target_arch = "aarch64"))]
type Tick = extern "C-unwind" fn(*mut u8, *mut u8, u64) -> *mut u8;
#[cfg(not(target_arch = "aarch64"))]
type Deadline = fn(*mut u8) -> Option<u64>;
type PushFg = extern "C-unwind" fn(*mut u8, *mut [usize; 3]);
type EventsPush = extern "C-unwind" fn(*mut u8, *const [usize; 9]);
#[cfg(not(target_arch = "aarch64"))]
type EncodeOutbound = extern "C-unwind" fn(*mut u8, *const u8, *mut [usize; 3]) -> *mut u8;
type PhoenixAlloc = extern "C" fn(usize, usize) -> *mut u8;
type PhoenixDropString = extern "C-unwind" fn(*mut [usize; 3]);

const ARGUMENTS: usize = 6;
const ACTION_SEND_TAG: usize = 2;
#[cfg(not(target_arch = "aarch64"))]
const LOCAL_WAKE: u64 = 500;
#[cfg(not(target_arch = "aarch64"))]
const ERROR: u64 = 1 << 63;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static ETF_SEEN: AtomicBool = AtomicBool::new(false);
#[cfg(not(target_arch = "aarch64"))]
static TICK: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(target_arch = "aarch64"))]
static DEADLINE: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(target_arch = "aarch64"))]
static NOW: AtomicU64 = AtomicU64::new(0);
#[cfg(not(target_arch = "aarch64"))]
static LOCAL_REFUSED: AtomicBool = AtomicBool::new(false);

static OUT_PUSH_TRAMP: AtomicUsize = AtomicUsize::new(0);
static OUT_ENCODE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static EVENTS_PUSH: AtomicUsize = AtomicUsize::new(0);
static PHOENIX_ALLOC: AtomicUsize = AtomicUsize::new(0);
static PHOENIX_DROP_STRING: AtomicUsize = AtomicUsize::new(0);

// Phoenix panics may unwind through here.
extern "C-unwind" fn detour(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    wire: *const usize,
    now: u64,
    events: *mut u8,
) -> *mut u8 {
    // SAFETY: both frame forms stay valid until the original returns.
    let bytes = unsafe {
        let [ptr, len] = *frame;
        let (ptr, len) = if ptr == 0 {
            let [_, ptr, len] = *(len as *const [usize; 3]);
            (ptr, len)
        } else {
            (ptr, len)
        };
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(ptr as *const u8, len)
        }
    };
    if bytes.first() == Some(&0x83) && !ETF_SEEN.swap(true, Ordering::Relaxed) {
        log("gateway: this session uses ETF, plugins will not see its events");
    }
    let result = handle(out, session, frame, bytes, wire, now, events);
    #[cfg(not(target_arch = "aarch64"))]
    {
        NOW.store(now, Ordering::Relaxed);
        local(session, now, events);
    }
    unsafe { drain_into_events(events) };
    result
}

fn handle(
    out: *mut u8,
    session: *mut u8,
    frame: *const [usize; 2],
    bytes: &[u8],
    wire: *const usize,
    now: u64,
    events: *mut u8,
) -> *mut u8 {
    // SAFETY: installed while the process is still starting, before any session exists.
    let original: Handle = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let Some(dispatch) = catch_unwind(|| gateway::inbound(bytes)).ok().flatten() else {
        return original(out, session, frame, wire, now, events);
    };
    let result = match &dispatch.frame {
        Some(bytes) => {
            let frame = [bytes.as_ptr() as usize, bytes.len()];
            original(out, session, &frame, wire, now, events)
        }
        None => original(out, session, frame, wire, now, events),
    };
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    result
}

#[cfg(not(target_arch = "aarch64"))]
fn local(session: *mut u8, now: u64, events: *mut u8) {
    if ETF_SEEN.load(Ordering::Relaxed) {
        return;
    }
    for bytes in catch_unwind(gateway::local_frames).unwrap_or_default() {
        let mut scratch = [0u64; 4];
        let frame = [bytes.as_ptr() as usize, bytes.len()];
        let wire = [0, 0, 0, bytes.len(), 1];
        handle(
            scratch.as_mut_ptr().cast(),
            session,
            &frame,
            &bytes,
            wire.as_ptr(),
            now,
            events,
        );
        if scratch[0] & !0xff == ERROR && !LOCAL_REFUSED.swap(true, Ordering::Relaxed) {
            log(&format!(
                "gateway: Phoenix refused a local event (status {:#x})",
                scratch[0]
            ));
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn tick(events: *mut u8, session: *mut u8, now: u64) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Tick = unsafe { std::mem::transmute(TICK.load(Ordering::Acquire)) };
    let result = original(events, session, now);
    NOW.store(now, Ordering::Relaxed);
    local(session, now, events);
    result
}

#[cfg(not(target_arch = "aarch64"))]
fn deadline(session: *mut u8) -> Option<u64> {
    // SAFETY: set before the entry is patched.
    let original: Deadline = unsafe { std::mem::transmute(DEADLINE.load(Ordering::Acquire)) };
    let next = original(session)?;
    match NOW.load(Ordering::Relaxed) {
        0 => Some(next),
        now => Some(next.min(now.saturating_add(LOCAL_WAKE))),
    }
}

// Allocates a Phoenix-owned `String` (`[cap, ptr, len]`) using Phoenix's global allocator.
// SAFETY: `PHOENIX_ALLOC` must be initialized to Phoenix's `__rust_alloc(size, align)`.
unsafe fn alloc_phoenix_string(text: &str) -> Option<[usize; 3]> {
    let alloc_addr = PHOENIX_ALLOC.load(Ordering::Acquire);
    if alloc_addr == 0 || text.is_empty() {
        return None;
    }
    let alloc: PhoenixAlloc = std::mem::transmute(alloc_addr);
    let ptr = alloc(text.len(), 1);
    if ptr.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
    Some([text.len(), ptr as usize, text.len()])
}

// Injects any queued `equicord.gateway.send()` frames onto `frame_handler`'s `events` vec
// as `SessionAction::Send(String)` so `transport::run` transmits them immediately.
// SAFETY: `events` must be the live `&mut Vec<SessionAction>` passed to `frame_handler`.
unsafe fn drain_into_events(events: *mut u8) {
    if events.is_null() || !gateway::has_queued_sends() {
        return;
    }
    let push_addr = EVENTS_PUSH.load(Ordering::Acquire);
    if push_addr == 0 {
        return;
    }
    let push: EventsPush = std::mem::transmute(push_addr);
    for wire in gateway::drain_queued_sends() {
        if let Some([cap, ptr, len]) = alloc_phoenix_string(&wire) {
            let action = [ACTION_SEND_TAG, cap, ptr, len, 0, 0, 0, 0, 0];
            push(events, &action);
        }
    }
}

// Injects any queued `equicord.gateway.send()` frames directly into `SendQueue::push_foreground`.
// SAFETY: `queue` must be a live `&mut SendQueue` on the gateway transport task.
unsafe fn drain_into_push_fg(queue: *mut u8, original: PushFg) {
    if queue.is_null() || !gateway::has_queued_sends() {
        return;
    }
    for wire in gateway::drain_queued_sends() {
        if let Some(mut raw) = alloc_phoenix_string(&wire) {
            original(queue, &mut raw);
        }
    }
}

// SAFETY: `text` must point to a valid Phoenix Rust `String` laid out as `[cap, ptr, len]`.
unsafe fn phoenix_string_bytes<'a>(text: *const [usize; 3]) -> &'a [u8] {
    let [_, ptr, len] = *text;
    if ptr == 0 || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr as *const u8, len)
    }
}

// Replaces `*text` with a fresh Phoenix-allocated `String` containing `next` and drops
// the old Phoenix `String` with Phoenix's own destructor.
// SAFETY: `text` must point to a valid Phoenix `String`; alloc/drop must be initialized.
unsafe fn replace_phoenix_string(text: *mut [usize; 3], next: &str) {
    let alloc_addr = PHOENIX_ALLOC.load(Ordering::Acquire);
    let drop_addr = PHOENIX_DROP_STRING.load(Ordering::Acquire);
    if alloc_addr == 0 || drop_addr == 0 || next.is_empty() {
        return;
    }
    let alloc: PhoenixAlloc = std::mem::transmute(alloc_addr);
    let drop_string: PhoenixDropString = std::mem::transmute(drop_addr);
    let ptr = alloc(next.len(), 1);
    if ptr.is_null() {
        return;
    }
    std::ptr::copy_nonoverlapping(next.as_ptr(), ptr, next.len());
    drop_string(text);
    *text = [next.len(), ptr as usize, next.len()];
}

extern "C-unwind" fn push_fg_detour(queue: *mut u8, text: *mut [usize; 3]) {
    // SAFETY: installed before any gateway session runs.
    let original: PushFg = unsafe { std::mem::transmute(OUT_PUSH_TRAMP.load(Ordering::Acquire)) };
    if !gateway::has_outbound_listeners() {
        original(queue, text);
        unsafe { drain_into_push_fg(queue, original) };
        return;
    }
    // SAFETY: `text` is a valid Phoenix `String` being pushed into `SendQueue`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        original(queue, text);
        unsafe { drain_into_push_fg(queue, original) };
        return;
    };
    match &dispatch.verdict {
        OutboundVerdict::Drop => {
            log("gateway: a plugin dropped an outbound command");
            let drop_addr = PHOENIX_DROP_STRING.load(Ordering::Acquire);
            if drop_addr != 0 {
                // SAFETY: caller transferred ownership of `text` to `push_foreground`.
                let drop_string: PhoenixDropString = unsafe { std::mem::transmute(drop_addr) };
                drop_string(text);
                unsafe { drain_into_push_fg(queue, original) };
                return;
            }
            original(queue, text);
        }
        OutboundVerdict::Replace(next) => {
            // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
            unsafe { replace_phoenix_string(text, next) };
            original(queue, text);
            let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
        }
        OutboundVerdict::Pass => {
            original(queue, text);
            let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
        }
    }
    unsafe { drain_into_push_fg(queue, original) };
}

fn should_intercept_at_encode(bytes: &[u8]) -> bool {
    // Foreground commands already ran through `push_fg_detour`; intercept protocol frames
    // (HEARTBEAT=1, IDENTIFY=2, PRESENCE_UPDATE=3, RESUME=6) and background queue commands (30, 38) here.
    matches!(gateway::outbound_op(bytes), Some(1 | 2 | 3 | 6 | 30 | 38))
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_gateway_encode_entry",
    "_eq_gateway_encode_entry:",
    "mov x2, x8",
    "b _eq_gateway_encode_detour",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_gateway_encode_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_gateway_encode_detour(
    session: *const u8,
    text: *mut [usize; 3],
    out: *mut u8,
) -> arm64::Pair {
    let tramp = OUT_ENCODE_TRAMP.load(Ordering::Acquire);
    let call = || unsafe { arm64::call_sret(tramp, out, [session as usize, text as usize, 0, 0, 0, 0, 0, 0]) };
    if !gateway::has_outbound_listeners() {
        return call();
    }
    // SAFETY: `text` is a valid Phoenix `String`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    if !should_intercept_at_encode(bytes) {
        return call();
    }
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        return call();
    };
    if let OutboundVerdict::Replace(next) = &dispatch.verdict {
        // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
        unsafe { replace_phoenix_string(text, next) };
    }
    let res = call();
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    res
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn encode_detour(out: *mut u8, session: *const u8, text: *mut [usize; 3]) -> *mut u8 {
    // SAFETY: installed before any gateway session runs.
    let original: EncodeOutbound = unsafe { std::mem::transmute(OUT_ENCODE_TRAMP.load(Ordering::Acquire)) };
    if !gateway::has_outbound_listeners() {
        return original(out, session, text);
    }
    // SAFETY: `text` is a valid Phoenix `String`.
    let bytes = unsafe { phoenix_string_bytes(text) };
    if !should_intercept_at_encode(bytes) {
        return original(out, session, text);
    }
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes)).ok().flatten() else {
        return original(out, session, text);
    };
    if let OutboundVerdict::Replace(next) = &dispatch.verdict {
        // SAFETY: replaces `*text` using Phoenix's allocator and destructor.
        unsafe { replace_phoenix_string(text, next) };
    }
    let res = original(out, session, text);
    let _ = catch_unwind(AssertUnwindSafe(|| dispatch.finish()));
    res
}

fn frame(image: &Image) -> Result<usize, String> {
    let mut inflate: Vec<(usize, usize)> = image
        .find(b"gateway: zstd-stream failed; reconnecting with zlib-stream")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    inflate.dedup();
    let [(start, end)] = inflate[..] else {
        return Err(format!("gateway: inflate fn not unique ({} matches)", inflate.len()));
    };
    // Of the inflate fn's callees only the frame handler inlines serde_json's serializer.
    let serializers = image.column_refs(b"ser.rs", 42);
    let mut found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
        .filter(|&(from, to)| serializers.iter().any(|site| (from..to).contains(site)))
        .map(|(from, _)| from)
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found[..] else {
        return Err(format!("gateway: frame handler not unique ({} matches)", found.len()));
    };
    arguments::forwards(image, target, ARGUMENTS).map_err(|refusal| refusal.describe("gateway: frame handler"))?;
    Ok(target)
}

#[cfg(not(target_arch = "aarch64"))]
fn only(mut found: Vec<usize>, name: &str) -> Result<usize, String> {
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("{name} not unique ({} matches)", found.len())),
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn function_at(image: &Image, start: usize) -> Option<(usize, usize)> {
    image.function_bounds(start).filter(|&(from, _)| from == start)
}

#[cfg(not(target_arch = "aarch64"))]
fn instructions(image: &Image, function: usize) -> Vec<Instruction> {
    let Some((start, end)) = function_at(image, function) else {
        return Vec::new();
    };
    let bytes = image.read(start, end - start).unwrap_or_default();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

#[cfg(not(target_arch = "aarch64"))]
fn starts(image: &Image, sites: Vec<usize>) -> Vec<usize> {
    let mut found: Vec<usize> = sites
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[cfg(not(target_arch = "aarch64"))]
fn session_loop(image: &Image, frame: usize) -> Result<usize, String> {
    let wrappers = starts(image, image.callers(frame));
    let callers = wrappers
        .into_iter()
        .flat_map(|wrapper| image.callers(wrapper))
        .collect();
    only(starts(image, callers), "gateway: session loop")
}

#[cfg(not(target_arch = "aarch64"))]
fn calls(image: &Image, function: usize) -> Vec<usize> {
    instructions(image, function)
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|ins| match ins.op0_kind() {
            OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
            OpKind::Memory if ins.is_ip_rel_memory_operand() => image
                .read(ins.ip_rel_memory_address() as usize, 8)
                .map(|slot| usize::from_le_bytes(slot.try_into().unwrap())),
            _ => None,
        })
        .collect()
}

#[cfg(not(target_arch = "aarch64"))]
fn tick_of(image: &Image, frame: usize, session_loop: usize) -> Result<usize, String> {
    let (start, end) = function_at(image, frame).ok_or("gateway: no frame handler bounds")?;
    let mut pushes: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .map(|(_, target)| target)
        .collect();
    pushes.sort_unstable();
    pushes.dedup();
    let found = pushes
        .into_iter()
        .filter_map(|push| match starts(image, image.call_refs(push))[..] {
            [one, other] if one == frame => Some(other),
            [one, other] if other == frame => Some(one),
            _ => None,
        })
        .filter(|&other| starts(image, image.callers(other)) == [session_loop])
        .collect();
    only(found, "gateway: session tick")
}

#[cfg(not(target_arch = "aarch64"))]
fn deadline_of(image: &Image, session_loop: usize, tick: usize) -> Result<usize, String> {
    let stack = [Register::RSP, Register::RBP];
    let mut compared: Vec<u64> = instructions(image, tick)
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Cmp
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Memory
                && !stack.contains(&ins.memory_base())
        })
        .map(|ins| ins.memory_displacement64())
        .collect();
    compared.sort_unstable();
    compared.dedup();
    if compared.is_empty() {
        return Err("gateway: the tick compares no deadline".to_owned());
    }
    let mut leaves = calls(image, session_loop);
    leaves.sort_unstable();
    leaves.dedup();
    let found = leaves
        .into_iter()
        .filter(|&leaf| leaf != tick && function_at(image, leaf).is_some() && calls(image, leaf).is_empty())
        .filter(|&leaf| {
            let body = instructions(image, leaf);
            compared.iter().all(|&offset| {
                body.iter().any(|ins| {
                    (ins.op_kinds().any(|kind| kind == OpKind::Memory) && ins.memory_displacement64() == offset)
                        || ins.op_kinds().any(|kind| kind == OpKind::Immediate32)
                            && u64::from(ins.immediate32()) == offset
                })
            })
        })
        .collect();
    only(found, "gateway: session deadline")
}

#[cfg(not(target_arch = "aarch64"))]
const WIRE_REFUSAL: &str = "gateway: the frame handler does not read a wire size through its fourth argument";

#[cfg(not(target_arch = "aarch64"))]
fn takes_wire(image: &Image, frame: usize) -> Result<(), String> {
    let wire = match arguments::abi(image).map_err(|refusal| refusal.describe("gateway: frame handler"))? {
        arguments::Abi::Win64 => Register::R9,
        arguments::Abi::SysV => Register::RCX,
        arguments::Abi::Arm64 => return Err("gateway: local events are not ported to arm64".to_owned()),
    };
    let mut holders = vec![wire];
    let (mut size, mut flag) = (false, false);
    for ins in instructions(image, frame) {
        if matches!(
            ins.flow_control(),
            FlowControl::Call
                | FlowControl::IndirectCall
                | FlowControl::UnconditionalBranch
                | FlowControl::IndirectBranch
                | FlowControl::ConditionalBranch
                | FlowControl::Return
        ) {
            break;
        }
        let reads = (0..ins.op_count()).skip(1).any(|op| ins.op_kind(op) == OpKind::Memory)
            && holders.contains(&ins.memory_base())
            && ins.memory_index() == Register::None;
        if reads {
            match (ins.memory_displacement64(), ins.memory_size().size()) {
                (0x18, 8) => size = true,
                (0x20, 1) => flag = true,
                _ => {}
            }
        }
        if ins.op_count() > 0
            && ins.op0_kind() == OpKind::Register
            && !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push)
        {
            let written = ins.op0_register().full_register();
            let copies = ins.mnemonic() == Mnemonic::Mov
                && ins.op1_kind() == OpKind::Register
                && holders.contains(&ins.op1_register());
            holders.retain(|&held| held != written);
            if copies {
                holders.push(written);
            }
        }
    }
    if size && flag {
        Ok(())
    } else {
        Err(WIRE_REFUSAL.to_owned())
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[derive(Debug)]
struct Wake {
    tick: usize,
    deadline: usize,
}

#[cfg(not(target_arch = "aarch64"))]
fn wake(image: &Image, frame: usize) -> Result<Wake, String> {
    let session_loop = session_loop(image, frame)?;
    let tick = tick_of(image, frame, session_loop)?;
    let deadline = deadline_of(image, session_loop, tick)?;
    arguments::forwards(image, tick, 3).map_err(|refusal| refusal.describe("gateway: tick"))?;
    Ok(Wake { tick, deadline })
}

#[cfg(not(target_arch = "aarch64"))]
fn install_wake(found: Result<Result<Wake, String>, String>) -> String {
    let found = match found {
        Ok(found) => found,
        Err(err) => return format!("local events are off: {err}"),
    };
    gateway::enable_local();
    let installed = found.and_then(|Wake { tick, deadline }| {
        // SAFETY: tick starts the session's timer tick, which takes the event list, the session and the time.
        unsafe { Hook::install(tick, self::tick as *const () as usize, &TICK) }
            .map_err(|err| format!("tick hook failed: {err}"))?;
        // SAFETY: deadline starts the session's next deadline, a Rust fn of the session returning Option<u64>.
        unsafe { Hook::install(deadline, self::deadline as *const () as usize, &DEADLINE) }
            .map_err(|err| format!("deadline hook failed: {err}"))?;
        Ok(tick)
    });
    match installed {
        Ok(tick) => format!("local events land within {LOCAL_WAKE} ms (tick at {tick:#x})"),
        Err(err) => format!("local events wait for the next frame: {err}"),
    }
}

#[derive(Debug, PartialEq)]
struct Outbound {
    encode: usize,
    push_fg: usize,
    events_push: usize,
    alloc: usize,
    drop_string: usize,
}

fn locate_alloc_in_encode_wire(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    let bytes = image.read(start, end - start).ok_or("gateway: encode_wire unreadable")?;
    #[cfg(target_arch = "aarch64")]
    if image.arm64 {
        let insns: Vec<(usize, Ins)> = bytes
            .chunks_exact(4)
            .enumerate()
            .map(|(i, chunk)| {
                let at = start + i * 4;
                (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
            })
            .collect();
        let mut found = Vec::new();
        for (i, &(_, ins)) in insns.iter().enumerate() {
            let Ins::Bl(target) = ins else { continue };
            if (start..end).contains(&target) {
                continue;
            }
            let before = &insns[i.saturating_sub(4)..i];
            let after = &insns[i + 1..insns.len().min(i + 8)];
            let sets_one_one = before.iter().any(|&(_, w)| matches!(w, Ins::Mov { rd: 0, imm: 1 }))
                && before.iter().any(|&(_, w)| matches!(w, Ins::Mov { rd: 1, imm: 1 }));
            let writes_etf = after.iter().any(|&(_, w)| matches!(w, Ins::Mov { imm: 0x83, .. }));
            if sets_one_one && writes_etf {
                found.push(target);
            }
        }
        found.sort_unstable();
        found.dedup();
        let [alloc] = found[..] else {
            return Err(format!("gateway: alloc not unique ({} matches)", found.len()));
        };
        return Ok(alloc);
    }
    #[cfg(not(target_arch = "aarch64"))]
    if !image.arm64 {
        let code: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let mut found = Vec::new();
        for (i, ins) in code.iter().enumerate() {
            if ins.mnemonic() != Mnemonic::Call || ins.op0_kind() != OpKind::NearBranch64 {
                continue;
            }
            let target = ins.near_branch_target() as usize;
            if (start..end).contains(&target) {
                continue;
            }
            let after = &code[i + 1..code.len().min(i + 10)];
            let writes_etf = after.iter().any(|w| {
                w.mnemonic() == Mnemonic::Mov
                    && matches!(w.op1_kind(), OpKind::Immediate8 | OpKind::Immediate32)
                    && (w.immediate8() == 0x83 || w.immediate32() == 0x83)
            });
            if writes_etf {
                found.push(target);
            }
        }
        found.sort_unstable();
        found.dedup();
        let [alloc] = found[..] else {
            return Err(format!("gateway: alloc not unique ({} matches)", found.len()));
        };
        return Ok(alloc);
    }
    Err("gateway: alloc locator unsupported for image arch".to_owned())
}

fn locate_outbound(image: &Image, fh_start: usize) -> Result<Outbound, String> {
    // 1. "<token>" -> log_outbound_frame -> unique caller encode_outbound_message.
    let mut loggers: Vec<(usize, usize)> = image
        .find(b"<token>")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    loggers.sort_unstable();
    loggers.dedup();
    let [(log_start, _)] = loggers[..] else {
        return Err(format!(
            "gateway: outbound logger not unique ({} matches)",
            loggers.len()
        ));
    };
    let mut encoders: Vec<(usize, usize)> = image
        .call_refs(log_start)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    encoders.sort_unstable();
    encoders.dedup();
    let [(enc_start, enc_end)] = encoders[..] else {
        return Err(format!(
            "gateway: outbound encoder not unique ({} matches)",
            encoders.len()
        ));
    };
    let enc_calls: Vec<usize> = image
        .calls_in(enc_start, enc_end)
        .into_iter()
        .map(|(_, target)| target)
        .filter(|target| !(enc_start..enc_end).contains(target))
        .collect();
    let log_pos = enc_calls
        .iter()
        .position(|&t| t == log_start)
        .ok_or("gateway: logger call missing in encoder")?;
    let encode_wire = *enc_calls
        .get(log_pos + 1)
        .ok_or("gateway: encode_wire callee missing")?;
    let drop_string = *enc_calls
        .get(log_pos + 2)
        .ok_or("gateway: drop_string callee missing")?;
    let wire_bounds = image
        .function_bounds(encode_wire)
        .filter(|&(from, _)| from == encode_wire)
        .ok_or("gateway: encode_wire bounds missing")?;
    let alloc = locate_alloc_in_encode_wire(image, wire_bounds)?;

    // 2. "gateway: background request dropped" -> push_command -> push_foreground.
    let mut cmd_fns: Vec<(usize, usize)> = image
        .find(b"gateway: background request dropped")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    cmd_fns.sort_unstable();
    cmd_fns.dedup();
    let [(cmd_start, cmd_end)] = cmd_fns[..] else {
        return Err(format!(
            "gateway: push_command not unique ({} matches)",
            cmd_fns.len()
        ));
    };
    let cmd_calls: Vec<usize> = image
        .calls_in(cmd_start, cmd_end)
        .into_iter()
        .map(|(_, target)| target)
        .filter(|target| !(cmd_start..cmd_end).contains(target))
        .collect();
    if cmd_calls.len() < 3 || cmd_calls[0] != cmd_calls[2] {
        return Err("gateway: push_command call shape changed".to_owned());
    }
    let push_fg = cmd_calls[1];

    // 3. Inside frame_handler, `build_identify` (unique callee loading `{"op":`) is
    // immediately followed by `Vec<SessionAction>::push(events, &action)`.
    let (_, fh_end) = image
        .function_bounds(fh_start)
        .ok_or("gateway: frame handler bounds missing")?;
    let mut identify_fns: Vec<usize> = image
        .find(b"{\"op\":")
        .into_iter()
        .flat_map(|at| {
            // Rust fmt::Arguments compressed template may start 1 byte earlier (`\x06{"op":`).
            let mut refs = image.lea_refs(at);
            if at > 0 {
                refs.extend(image.lea_refs(at - 1));
            }
            refs
        })
        .filter_map(|lea| image.function_start(lea))
        .collect();
    identify_fns.sort_unstable();
    identify_fns.dedup();
    let fh_calls: Vec<usize> = image
        .calls_in(fh_start, fh_end)
        .into_iter()
        .map(|(_, target)| target)
        .filter(|target| !(fh_start..fh_end).contains(target))
        .collect();
    let id_pos = fh_calls
        .iter()
        .position(|t| identify_fns.contains(t))
        .ok_or("gateway: build_identify call missing in frame_handler")?;
    let events_push = *fh_calls
        .get(id_pos + 1)
        .ok_or("gateway: events_push callee missing after build_identify")?;

    Ok(Outbound {
        encode: enc_start,
        push_fg,
        events_push,
        alloc,
        drop_string,
    })
}

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // Locate outbound targets before patching `target`, while all code bytes are untouched.
    let outbound = locate_outbound(image, target);
    #[cfg(not(target_arch = "aarch64"))]
    let wake = takes_wire(image, target).map(|()| wake(image, target));
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    if let Err(err) = unsafe { Hook::install(target, detour as *const () as usize, &TRAMPOLINE) } {
        return format!("gateway: hook failed: {err}");
    }
    #[cfg(not(target_arch = "aarch64"))]
    let local_status = install_wake(wake);
    #[cfg(target_arch = "aarch64")]
    let local_status = "local events are not ported to arm64";
    let inbound_status = format!("gateway: hooked at {target:#x}, {local_status}");
    match outbound {
        Ok(out) => {
            PHOENIX_ALLOC.store(out.alloc, Ordering::Release);
            PHOENIX_DROP_STRING.store(out.drop_string, Ordering::Release);
            EVENTS_PUSH.store(out.events_push, Ordering::Release);
            #[cfg(target_arch = "aarch64")]
            let enc_detour = eq_gateway_encode_entry as *const () as usize;
            #[cfg(not(target_arch = "aarch64"))]
            let enc_detour = encode_detour as *const () as usize;
            // SAFETY: both targets start their respective Phoenix functions and detours match their ABIs.
            let push_ok = unsafe { Hook::install(out.push_fg, push_fg_detour as *const () as usize, &OUT_PUSH_TRAMP) };
            let enc_ok = unsafe { Hook::install(out.encode, enc_detour, &OUT_ENCODE_TRAMP) };
            match (push_ok, enc_ok) {
                (Ok(_), Ok(_)) => format!(
                    "{inbound_status}, outbound hooked at {:#x} and {:#x}",
                    out.push_fg, out.encode
                ),
                (Err(e), _) | (_, Err(e)) => format!("{inbound_status} (outbound hook failed: {e})"),
            }
        }
        Err(err) => format!("{inbound_status} (outbound unavailable: {err})"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    #[cfg(not(target_arch = "aarch64"))]
    use crate::utils::pins::Count;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_frame_handler() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "gateway").address("frame_handler", frame);
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn locates_the_session_tick_and_deadline() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            let mut pins = Pins::open(&image, "gateway_wake");
            let wire = super::takes_wire(&image, frame);
            pins.pin("wire_count", Count(usize::from(wire.is_ok())));
            if let Err(refusal) = wire {
                assert_eq!(refusal, super::WIRE_REFUSAL, "{variable}");
                continue;
            }
            let wake = super::wake(&image, frame).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            pins.address("tick", wake.tick);
            pins.address("deadline", wake.deadline);
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn refuses_local_events_on_arm64() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let frame = super::frame(&image).unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(
            super::takes_wire(&image, frame).unwrap_err(),
            "gateway: local events are not ported to arm64"
        );
    }

    #[test]
    fn locates_the_outbound_gateway_hooks() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let fh = super::frame(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let out = super::locate_outbound(&image, fh).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "gateway_outbound");
            pins.address("encode", out.encode);
            pins.address("push_fg", out.push_fg);
            pins.address("events_push", out.events_push);
            pins.address("alloc", out.alloc);
            pins.address("drop_string", out.drop_string);
        }
    }
}
