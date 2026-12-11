// Phoenix's gateway session hands every inflated inbound frame to one function
// (`frame_handler`), and sends outbound frames through `SendQueue::push_foreground`
// (for client commands) and `encode_outbound_message` (for all frames including
// IDENTIFY/HEARTBEAT/RESUME).

#[cfg(not(target_arch = "aarch64"))]
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(not(target_arch = "aarch64"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, OpKind, Register};
#[cfg(not(target_arch = "aarch64"))]
use iced_x86::{FlowControl, InstructionInfoFactory, Mnemonic, OpAccess};

use crate::api::gateway::{self, Drops, OutboundVerdict};
use crate::log;
use crate::utils::arguments::{self, Abi};
use crate::utils::arm64::{self, Addressing, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

type Handle = extern "C-unwind" fn(*mut u8, *mut u8, *const [usize; 2], *const usize, u64, *mut u8) -> *mut u8;
#[cfg(not(target_arch = "aarch64"))]
type Tick = extern "C-unwind" fn(*mut u8, *mut u8, u64) -> *mut u8;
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
static QUEUE_HOOKED: AtomicBool = AtomicBool::new(false);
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
        gateway::refuse_local_for_etf();
        log("gateway: this session uses ETF, plugins will not see its events and local events are refused");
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
    // SAFETY: the tick returns its actions in the list it was given, the one the frame handler's push takes.
    unsafe { drain_into_events(events) };
    result
}

#[cfg(all(not(target_arch = "aarch64"), windows))]
core::arch::global_asm!(
    ".globl eq_gateway_deadline_entry",
    ".p2align 4",
    "eq_gateway_deadline_entry:",
    "    sub rsp, 0x38",
    "    call qword ptr [rip + {original}]",
    "    mov rcx, rax",
    "    lea r8, [rsp + 0x20]",
    "    call eq_gateway_deadline_detour",
    "    mov rax, [rsp + 0x20]",
    "    mov rdx, [rsp + 0x28]",
    "    add rsp, 0x38",
    "    ret",
    original = sym DEADLINE,
);

#[cfg(all(not(target_arch = "aarch64"), not(windows)))]
core::arch::global_asm!(
    ".globl eq_gateway_deadline_entry",
    ".p2align 4",
    "eq_gateway_deadline_entry:",
    "    sub rsp, 0x18",
    "    call qword ptr [rip + {original}]",
    "    mov rdi, rax",
    "    mov rsi, rdx",
    "    mov rdx, rsp",
    "    call eq_gateway_deadline_detour",
    "    mov rax, [rsp]",
    "    mov rdx, [rsp + 8]",
    "    add rsp, 0x18",
    "    ret",
    original = sym DEADLINE,
);

#[cfg(not(target_arch = "aarch64"))]
extern "C" {
    fn eq_gateway_deadline_entry();
}

#[cfg(not(target_arch = "aarch64"))]
#[no_mangle]
extern "C" fn eq_gateway_deadline_detour(some: u64, at: u64, next: *mut [u64; 2]) {
    let at = match (some, NOW.load(Ordering::Relaxed)) {
        (0, _) | (_, 0) => at,
        (_, now) if gateway::local_used() => at.min(now.saturating_add(LOCAL_WAKE)),
        _ => at,
    };
    // SAFETY: next is the pair of stack slots the entry reserved.
    unsafe { *next = [some, at] };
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
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes, Drops::Honored)).ok().flatten() else {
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
    !QUEUE_HOOKED.load(Ordering::Acquire) || matches!(gateway::outbound_op(bytes), Some(1 | 2 | 3 | 6 | 30 | 38))
}

// SAFETY: `text` must point to a valid Phoenix `String`; alloc/drop must be initialized.
unsafe fn rewrite_at_encode(text: *mut [usize; 3], verdict: &OutboundVerdict) {
    match verdict {
        OutboundVerdict::Replace(next) => replace_phoenix_string(text, next),
        OutboundVerdict::Drop | OutboundVerdict::Pass => {}
    }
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
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes, Drops::Unavailable))
        .ok()
        .flatten()
    else {
        return call();
    };
    // SAFETY: `text` is the String the encoder is about to send, and install set the allocator and the drop.
    unsafe { rewrite_at_encode(text, &dispatch.verdict) };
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
    let Some(dispatch) = catch_unwind(|| gateway::outbound(bytes, Drops::Unavailable))
        .ok()
        .flatten()
    else {
        return original(out, session, text);
    };
    // SAFETY: `text` is the String the encoder is about to send, and install set the allocator and the drop.
    unsafe { rewrite_at_encode(text, &dispatch.verdict) };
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
    let pushes: BTreeSet<usize> = image
        .calls_in(start, end)
        .into_iter()
        .map(|(_, target)| target)
        .collect();
    let mut candidates = calls(image, session_loop);
    candidates.sort_unstable();
    candidates.dedup();
    let mut users: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for candidate in candidates {
        let Some((start, end)) = function_at(image, candidate).filter(|_| candidate != frame) else {
            continue;
        };
        let shared: BTreeSet<usize> = image
            .calls_in(start, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| pushes.contains(target))
            .collect();
        for push in shared {
            users.entry(push).or_default().push(candidate);
        }
    }
    let found = users
        .into_iter()
        .filter_map(|(push, sharing)| match sharing[..] {
            [tick] => Some((push, tick)),
            _ => None,
        })
        .filter(|&(push, tick)| {
            let mut both = [frame, tick];
            both.sort_unstable();
            starts(image, image.call_refs(push)) == both
        })
        .filter(|&(_, tick)| starts(image, image.callers(tick)) == [session_loop])
        .map(|(_, tick)| tick)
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
#[derive(Debug, PartialEq)]
enum Unproven {
    Undecodable(usize),
    Calls(usize),
    Leaves(usize),
    ReadsCallerStack(usize),
    UnknownDepth(usize),
}

#[cfg(not(target_arch = "aarch64"))]
impl Unproven {
    fn describe(&self) -> String {
        match self {
            Unproven::Undecodable(at) => format!("gateway: the deadline does not decode at {at:#x}"),
            Unproven::Calls(at) => format!("gateway: the deadline calls out at {at:#x}"),
            Unproven::Leaves(at) => format!("gateway: the deadline leaves its body at {at:#x}"),
            Unproven::ReadsCallerStack(at) => format!("gateway: the deadline reads its caller's stack at {at:#x}"),
            Unproven::UnknownDepth(at) => format!("gateway: the deadline's stack depth is not known at {at:#x}"),
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn keeps_to_its_own_stack(code: &[u8], start: usize) -> Result<(), Unproven> {
    use Register::RSP;
    let body = start..start + code.len();
    let decoded: BTreeMap<usize, Instruction> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .map(|ins| (ins.ip() as usize, ins))
        .collect();
    let mut info = InstructionInfoFactory::new();
    let mut reached: BTreeMap<usize, i64> = BTreeMap::new();
    let mut pending = vec![(start, 0i64)];
    while let Some((at, depth)) = pending.pop() {
        match reached.insert(at, depth) {
            Some(known) if known != depth => return Err(Unproven::UnknownDepth(at)),
            Some(_) => continue,
            None => {}
        }
        let ins = decoded
            .get(&at)
            .filter(|ins| !ins.is_invalid())
            .ok_or(Unproven::Undecodable(at))?;
        let flow = ins.flow_control();
        match flow {
            FlowControl::Call | FlowControl::IndirectCall => return Err(Unproven::Calls(at)),
            FlowControl::IndirectBranch => return Err(Unproven::Leaves(at)),
            FlowControl::XbeginXabortXend => return Err(Unproven::Undecodable(at)),
            FlowControl::Return if depth != 0 => return Err(Unproven::UnknownDepth(at)),
            FlowControl::Return | FlowControl::Interrupt | FlowControl::Exception => continue,
            FlowControl::Next | FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch => {}
        }
        let used = info.info(ins);
        for memory in used.used_memory() {
            let reads = matches!(
                memory.access(),
                OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            );
            let inside = i64::try_from(memory.memory_size().size())
                .ok()
                .and_then(|size| (memory.displacement() as i64).checked_add(size))
                .is_some_and(|end| end <= depth);
            if memory.base() == RSP && reads && !inside {
                return Err(Unproven::ReadsCallerStack(at));
            }
        }
        if ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == RSP && ins.memory_displacement64() as i64 >= depth {
            return Err(Unproven::ReadsCallerStack(at));
        }
        let moves_stack = used.used_registers().iter().any(|register| {
            register.register().full_register() == RSP
                && !matches!(register.access(), OpAccess::Read | OpAccess::CondRead)
        });
        let named = (0..ins.op_count()).any(|op| ins.op_kind(op) == OpKind::Register && ins.op_register(op) == RSP);
        let resized = ins.op0_kind() == OpKind::Register
            && ins.op0_register() == RSP
            && matches!(ins.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64);
        let pushed = match ins.mnemonic() {
            Mnemonic::Sub if resized => ins.immediate(1) as i64,
            Mnemonic::Add if resized => (ins.immediate(1) as i64).wrapping_neg(),
            _ => -i64::from(ins.stack_pointer_increment()),
        };
        let unknown =
            matches!(ins.mnemonic(), Mnemonic::Leave | Mnemonic::Enter) || (pushed == 0 && (moves_stack || named));
        let depth = depth.wrapping_add(pushed);
        if unknown || depth < 0 {
            return Err(Unproven::UnknownDepth(at));
        }
        let next = ins.next_ip() as usize;
        let target = ins.near_branch_target() as usize;
        let after: &[usize] = match flow {
            FlowControl::ConditionalBranch => &[target, next],
            FlowControl::UnconditionalBranch => &[target],
            _ => &[next],
        };
        for &to in after {
            if !body.contains(&to) {
                return Err(Unproven::Leaves(at));
            }
            pending.push((to, depth));
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "aarch64"))]
fn reads_no_stack_argument(image: &Image, deadline: usize) -> Result<(), String> {
    let code = function_at(image, deadline)
        .and_then(|(start, end)| image.read(start, end - start))
        .ok_or("gateway: no deadline bounds")?;
    keeps_to_its_own_stack(code, deadline - image.base).map_err(|unproven| unproven.describe())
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
    deadline: Result<usize, String>,
}

#[cfg(not(target_arch = "aarch64"))]
fn wake(image: &Image, frame: usize) -> Result<Wake, String> {
    let session_loop = session_loop(image, frame)?;
    let tick = tick_of(image, frame, session_loop)?;
    arguments::forwards(image, tick, 3).map_err(|refusal| refusal.describe("gateway: tick"))?;
    let deadline = deadline_of(image, session_loop, tick)
        .and_then(|deadline| reads_no_stack_argument(image, deadline).map(|()| deadline));
    Ok(Wake { tick, deadline })
}

#[cfg(not(target_arch = "aarch64"))]
#[derive(Debug, PartialEq)]
enum Woken {
    Frames(String),
    Tick { tick: usize, refusal: String },
    Deadline { tick: usize, deadline: usize },
}

#[cfg(not(target_arch = "aarch64"))]
impl Woken {
    fn describe(&self) -> String {
        match self {
            Woken::Frames(refusal) => format!("local events wait for the next frame: {refusal}"),
            Woken::Tick { tick, refusal } => format!(
                "local events wait for the session tick or the next frame (tick at {tick:#x}, deadline not hooked: {refusal})"
            ),
            Woken::Deadline { tick, deadline } => format!(
                "local events wait for the session tick or the next frame, from the first one on the session wakes every {LOCAL_WAKE} ms (tick at {tick:#x}, deadline at {deadline:#x})"
            ),
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn install_wake(found: Result<Result<Wake, String>, String>) -> String {
    let found = match found {
        Ok(found) => found,
        Err(err) => return format!("local events are off: {err}"),
    };
    gateway::enable_local();
    let Wake { tick, deadline } = match found {
        Ok(wake) => wake,
        Err(refusal) => return Woken::Frames(refusal).describe(),
    };
    // SAFETY: tick starts the session's timer tick, which takes the event list, the session and the time.
    if let Err(err) = unsafe { Hook::install(tick, self::tick as *const () as usize, &TICK) } {
        return Woken::Frames(format!("tick hook failed: {err}")).describe();
    }
    let hooked = deadline.and_then(|deadline| {
        // SAFETY: the entry hands deadline every register argument untouched, and it reads no stack argument.
        unsafe { Hook::install(deadline, eq_gateway_deadline_entry as *const () as usize, &DEADLINE) }
            .map(|_| deadline)
            .map_err(|err| format!("deadline hook failed: {err}"))
    });
    match hooked {
        Ok(deadline) => Woken::Deadline { tick, deadline },
        Err(refusal) => Woken::Tick { tick, refusal },
    }
    .describe()
}

#[derive(Debug, PartialEq)]
struct Outbound {
    encode: usize,
    alloc: usize,
    drop_string: usize,
    push_fg: Result<usize, String>,
    events_push: Result<usize, String>,
}

fn branches(image: &Image, start: usize, end: usize) -> Vec<usize> {
    if image.arm64 {
        return image
            .calls_in(start, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(start..end).contains(target))
            .collect();
    }
    let bytes = image.read(start, end - start).unwrap_or_default();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .filter_map(|ins| match ins.code() {
            Code::Call_rel32_64 | Code::Jmp_rel32_64 => Some(ins.near_branch_target() as usize),
            Code::Call_rm64 if ins.is_ip_rel_memory_operand() => image
                .read(ins.ip_rel_memory_address() as usize, 8)
                .map(|slot| usize::from_le_bytes(slot.try_into().unwrap())),
            _ => None,
        })
        .filter(|target| !(start..end).contains(target))
        .collect()
}

fn words(image: &Image, start: usize, end: usize) -> Vec<Ins> {
    let (chunks, _) = image.read(start, end - start).unwrap_or_default().as_chunks::<4>();
    chunks
        .iter()
        .enumerate()
        .map(|(i, chunk)| arm64::decode(u32::from_le_bytes(*chunk), start + i * 4))
        .collect()
}

fn decoded(image: &Image, start: usize, end: usize) -> Vec<Instruction> {
    let bytes = image.read(start, end - start).unwrap_or_default();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

fn locate_alloc_in_encode_wire(image: &Image, abi: Abi, (start, end): (usize, usize)) -> Result<usize, String> {
    let mut found = Vec::new();
    if abi == Abi::Arm64 {
        let insns = words(image, start, end);
        for (i, &ins) in insns.iter().enumerate() {
            let Ins::Bl(target) = ins else { continue };
            if (start..end).contains(&target) {
                continue;
            }
            let before = &insns[i.saturating_sub(4)..i];
            let after = &insns[i + 1..insns.len().min(i + 8)];
            let sets_one_one = before.iter().any(|&w| matches!(w, Ins::Mov { rd: 0, imm: 1 }))
                && before.iter().any(|&w| matches!(w, Ins::Mov { rd: 1, imm: 1 }));
            let writes_etf = after.iter().any(|&w| matches!(w, Ins::Mov { imm: 0x83, .. }));
            if sets_one_one && writes_etf {
                found.push(target);
            }
        }
    } else {
        let (size, align) = match abi {
            Abi::Win64 => (Register::ECX, Register::EDX),
            Abi::SysV | Abi::Arm64 => (Register::EDI, Register::ESI),
        };
        let code = decoded(image, start, end);
        let sets_one = |ins: &Instruction, register: Register| {
            ins.code() == Code::Mov_r32_imm32 && ins.op0_register() == register && ins.immediate32() == 1
        };
        for (i, ins) in code.iter().enumerate() {
            if ins.code() != Code::Call_rel32_64 {
                continue;
            }
            let before = &code[i.saturating_sub(2)..i];
            let after = &code[i + 1..code.len().min(i + 4)];
            let sets_one_one = before.iter().any(|w| sets_one(w, size)) && before.iter().any(|w| sets_one(w, align));
            let writes_etf = after
                .iter()
                .any(|w| w.code() == Code::Mov_rm8_imm8 && w.op0_kind() == OpKind::Memory && w.immediate8() == 0x83);
            if sets_one_one && writes_etf {
                found.push(ins.near_branch_target() as usize);
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let [alloc] = found[..] else {
        return Err(format!("gateway: alloc not unique ({} matches)", found.len()));
    };
    Ok(alloc)
}

// ASM: mov edx, 1 / mov r8d, 1 / jmp rel32, the thunk that frees a Vec<u8> buffer by its align and element size.
const WIN64_DROP_BYTES: [u8; 12] = [0xBA, 1, 0, 0, 0, 0x41, 0xB8, 1, 0, 0, 0, 0xE9];

fn locate_drop_string(
    image: &Image,
    abi: Abi,
    (enc_start, enc_end): (usize, usize),
    (wire_start, wire_end): (usize, usize),
) -> Result<usize, String> {
    let mut found: Vec<usize> = match abi {
        Abi::Win64 => decoded(image, wire_start, wire_end)
            .iter()
            .filter(|ins| ins.code() == Code::Call_rel32_64)
            .map(|ins| ins.near_branch_target() as usize)
            .filter(|&target| image.read(target, WIN64_DROP_BYTES.len()) == Some(&WIN64_DROP_BYTES[..]))
            .collect(),
        Abi::Arm64 => {
            let insns = words(image, enc_start, enc_end);
            let first_call = insns.iter().position(|ins| matches!(ins, Ins::Bl(_)));
            let text = insns[..first_call.unwrap_or(0)].iter().find_map(|ins| match *ins {
                Ins::MovReg { rd, rm: 1 } => Some(rd),
                _ => None,
            });
            let pad = insns
                .iter()
                .position(|ins| matches!(ins, Ins::Ret))
                .unwrap_or(insns.len());
            let cleanup = insns[pad..]
                .windows(2)
                .find(|pair| matches!(pair[1], Ins::Bl(_)))
                .and_then(|pair| match (pair[0], pair[1]) {
                    (Ins::MovReg { rd: 0, rm }, Ins::Bl(target)) if Some(rm) == text => Some(target),
                    _ => None,
                });
            cleanup.into_iter().collect()
        }
        Abi::SysV => return Err("gateway: the String drop is not located on System V builds".to_owned()),
    };
    found.sort_unstable();
    found.dedup();
    let [drop_string] = found[..] else {
        return Err(format!("gateway: drop_string not unique ({} matches)", found.len()));
    };
    Ok(drop_string)
}

fn sends_as_action_two(image: &Image, abi: Abi, events_push: usize, frame: usize) -> Result<(), String> {
    let mut others: Vec<(usize, usize)> = image
        .call_refs(events_push)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(start, _)| start != frame)
        .collect();
    others.sort_unstable();
    others.dedup();
    let [(start, end)] = others[..] else {
        return Err(format!("gateway: heartbeat push not unique ({} matches)", others.len()));
    };
    let pushes_two = if abi == Abi::Arm64 {
        let insns = words(image, start, end);
        insns.iter().enumerate().any(|(i, ins)| {
            let before = &insns[i.saturating_sub(8)..i];
            *ins == Ins::Bl(events_push)
                && before.iter().any(|tag| {
                    let Ins::Store {
                        rt,
                        rn,
                        offset,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                    } = *tag
                    else {
                        return false;
                    };
                    let passed =
                        |w: &Ins| matches!(*w, Ins::Add { rd: 1, rn: base, imm, .. } if base == rn && imm == offset);
                    let payload = |w: &Ins| match *w {
                        Ins::Store {
                            rn: base,
                            offset: at,
                            size: 16,
                            simd: true,
                            ..
                        } => base == rn && at == offset + 8,
                        _ => false,
                    };
                    before.contains(&Ins::Mov {
                        rd: rt,
                        imm: ACTION_SEND_TAG as u64,
                    }) && before.iter().any(passed)
                        && before.iter().any(payload)
                })
        })
    } else {
        let action = match abi {
            Abi::Win64 => Register::RDX,
            Abi::SysV | Abi::Arm64 => Register::RSI,
        };
        let code = decoded(image, start, end);
        code.iter().enumerate().any(|(i, ins)| {
            let before = &code[i.saturating_sub(8)..i];
            ins.code() == Code::Call_rel32_64
                && ins.near_branch_target() as usize == events_push
                && before.iter().any(|tag| {
                    let at = |w: &Instruction, offset: u64| {
                        w.memory_base() == tag.memory_base()
                            && w.memory_index() == Register::None
                            && w.memory_displacement64() == tag.memory_displacement64().wrapping_add(offset)
                    };
                    tag.code() == Code::Mov_rm64_imm32
                        && tag.op0_kind() == OpKind::Memory
                        && tag.immediate32() == ACTION_SEND_TAG as u32
                        && before
                            .iter()
                            .any(|w| w.code() == Code::Lea_r64_m && w.op0_register() == action && at(w, 0))
                        && before
                            .iter()
                            .any(|w| w.op0_kind() == OpKind::Memory && w.memory_size().size() == 16 && at(w, 8))
                })
        })
    };
    if pushes_two {
        Ok(())
    } else {
        Err(format!(
            "gateway: the heartbeat is not pushed as action {ACTION_SEND_TAG} with a String"
        ))
    }
}

fn locate_events_push(image: &Image, abi: Abi, fh_start: usize) -> Result<usize, String> {
    let (_, fh_end) = image
        .function_bounds(fh_start)
        .ok_or("gateway: frame handler bounds missing")?;
    let mut identify_fns: Vec<usize> = image
        .find(b"{\"op\":")
        .into_iter()
        .flat_map(|at| {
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
    sends_as_action_two(image, abi, events_push, fh_start)?;
    Ok(events_push)
}

fn locate_push_fg(image: &Image, abi: Abi) -> Result<usize, String> {
    if abi != Abi::Arm64 {
        return Err("gateway: the send queue is hooked on arm64 only".to_owned());
    }
    let mut cmd_fns: Vec<(usize, usize)> = image
        .find(b"gateway: background request dropped")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    cmd_fns.sort_unstable();
    cmd_fns.dedup();
    let [(cmd_start, cmd_end)] = cmd_fns[..] else {
        return Err(format!("gateway: push_command not unique ({} matches)", cmd_fns.len()));
    };
    let cmd_calls = branches(image, cmd_start, cmd_end);
    if cmd_calls.len() < 3 || cmd_calls[0] != cmd_calls[2] {
        return Err("gateway: push_command call shape changed".to_owned());
    }
    let push_fg = cmd_calls[1];
    let (start, end) = image
        .function_bounds(push_fg)
        .filter(|&(from, _)| from == push_fg)
        .ok_or("gateway: push_foreground bounds missing")?;
    let strides: Vec<u64> = words(image, start, end)
        .iter()
        .filter_map(|ins| match *ins {
            Ins::Mov { imm, .. } if imm >= 0x10 => Some(imm),
            _ => None,
        })
        .collect();
    if strides != [0x18] {
        return Err("gateway: the send queue does not hold Strings".to_owned());
    }
    Ok(push_fg)
}

fn locate_outbound(image: &Image, fh_start: usize) -> Result<Outbound, String> {
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("gateway: outbound"))?;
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
        .callers(log_start)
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
    let enc_calls = branches(image, enc_start, enc_end);
    let logged = enc_calls.iter().filter(|&&target| target == log_start).count();
    if logged != 1 {
        return Err(format!(
            "gateway: outbound encoder is inlined ({logged} logger calls in one function)"
        ));
    }
    let log_pos = enc_calls
        .iter()
        .position(|&t| t == log_start)
        .ok_or("gateway: logger call missing in encoder")?;
    let encode_wire = *enc_calls
        .get(log_pos + 1)
        .ok_or("gateway: encode_wire callee missing")?;
    let wire_bounds = image
        .function_bounds(encode_wire)
        .filter(|&(from, _)| from == encode_wire)
        .ok_or("gateway: encode_wire bounds missing")?;
    arguments::forwards(image, enc_start, 3).map_err(|refusal| refusal.describe("gateway: outbound encoder"))?;
    let alloc = locate_alloc_in_encode_wire(image, abi, wire_bounds)?;
    let drop_string = locate_drop_string(image, abi, (enc_start, enc_end), wire_bounds)?;
    Ok(Outbound {
        encode: enc_start,
        alloc,
        drop_string,
        push_fg: locate_push_fg(image, abi),
        events_push: locate_events_push(image, abi, fh_start),
    })
}

fn install_outbound(outbound: Result<Outbound, String>) -> String {
    let out = match outbound {
        Ok(out) => out,
        Err(err) => {
            gateway::refuse_sends(&err);
            return format!("outbound unavailable: {err}");
        }
    };
    #[cfg(target_arch = "aarch64")]
    let enc_detour = eq_gateway_encode_entry as *const () as usize;
    #[cfg(not(target_arch = "aarch64"))]
    let enc_detour = encode_detour as *const () as usize;
    PHOENIX_ALLOC.store(out.alloc, Ordering::Release);
    PHOENIX_DROP_STRING.store(out.drop_string, Ordering::Release);
    // SAFETY: encode starts the outbound encoder, which takes the result slot, the session and the String it sends.
    if let Err(err) = unsafe { Hook::install(out.encode, enc_detour, &OUT_ENCODE_TRAMP) } {
        gateway::refuse_sends(&err);
        return format!("outbound hook failed: {err}");
    }
    let mut status = format!("outbound hooked at {:#x}", out.encode);
    let queue = out.push_fg.and_then(|push_fg| {
        // SAFETY: push_fg starts the send queue's push, whose second argument is the String it queues.
        unsafe { Hook::install(push_fg, push_fg_detour as *const () as usize, &OUT_PUSH_TRAMP) }.map(|_| push_fg)
    });
    match &queue {
        Ok(push_fg) => {
            QUEUE_HOOKED.store(true, Ordering::Release);
            status.push_str(&format!(" and {push_fg:#x}"));
        }
        Err(err) => status.push_str(&format!(", commands are seen at the encoder ({err})")),
    }
    match out.events_push {
        Ok(events_push) => {
            EVENTS_PUSH.store(events_push, Ordering::Release);
            gateway::allow_sends();
        }
        Err(err) if queue.is_err() => {
            gateway::refuse_sends(&err);
            status.push_str(&format!(", send unavailable ({err})"));
        }
        Err(_) => gateway::allow_sends(),
    }
    status
}

pub fn install(image: &Image) -> String {
    let target = match frame(image) {
        Ok(target) => target,
        Err(error) => {
            gateway::refuse_sends(&error);
            return error;
        }
    };
    let outbound = locate_outbound(image, target);
    #[cfg(not(target_arch = "aarch64"))]
    let wake = takes_wire(image, target).map(|()| wake(image, target));
    // SAFETY: target starts the frame handler and the detour matches its ABI.
    if let Err(err) = unsafe { Hook::install(target, detour as *const () as usize, &TRAMPOLINE) } {
        gateway::refuse_sends(&err);
        return format!("gateway: hook failed: {err}");
    }
    #[cfg(not(target_arch = "aarch64"))]
    let local_status = install_wake(wake);
    #[cfg(target_arch = "aarch64")]
    let local_status = "local events are not ported to arm64";
    format!(
        "gateway: hooked at {target:#x}, {local_status}, {}",
        install_outbound(outbound)
    )
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_arch = "aarch64"))]
    use crate::api::gateway;
    #[cfg(not(target_arch = "aarch64"))]
    use crate::api::settings_model::tests::LOCK;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Count, Pins};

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
            let session_loop =
                super::session_loop(&image, frame).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            let deadline = super::deadline_of(&image, session_loop, wake.tick)
                .unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            pins.address("deadline", deadline);
            if let Err(refusal) = &wake.deadline {
                println!("{variable}: {refusal}");
            }
            pins.pin("deadline_proven_count", Count(usize::from(wake.deadline.is_ok())));
        }
    }

    #[cfg(all(not(target_arch = "aarch64"), windows))]
    core::arch::global_asm!(
        ".globl eq_test_deadline_some",
        "eq_test_deadline_some:",
        "    mov rdx, [rcx]",
        "    mov eax, 1",
        "    ret",
    );

    #[cfg(all(not(target_arch = "aarch64"), not(windows)))]
    core::arch::global_asm!(
        ".globl eq_test_deadline_some",
        "eq_test_deadline_some:",
        "    mov rdx, [rdi]",
        "    mov eax, 1",
        "    ret",
    );

    #[cfg(not(target_arch = "aarch64"))]
    core::arch::global_asm!(
        ".globl eq_test_deadline_none",
        "eq_test_deadline_none:",
        "    xor eax, eax",
        "    mov edx, 77",
        "    ret",
    );

    #[cfg(all(not(target_arch = "aarch64"), windows))]
    core::arch::global_asm!(
        ".globl eq_test_deadline_second",
        "eq_test_deadline_second:",
        "    mov eax, 1",
        "    ret",
    );

    #[cfg(all(not(target_arch = "aarch64"), not(windows)))]
    core::arch::global_asm!(
        ".globl eq_test_deadline_second",
        "eq_test_deadline_second:",
        "    mov rdx, rsi",
        "    mov eax, 1",
        "    ret",
    );

    #[cfg(not(target_arch = "aarch64"))]
    extern "C" {
        fn eq_test_deadline_some();
        fn eq_test_deadline_none();
        fn eq_test_deadline_second();
        fn eq_call_pair(arg: *const [u64; 2], target: usize, out: *mut [u64; 2]);
    }

    #[cfg(not(target_arch = "aarch64"))]
    fn next_deadline(original: unsafe extern "C" fn(), session: &u64, now: u64) -> [u64; 2] {
        use std::sync::atomic::Ordering;
        super::DEADLINE.store(original as usize, Ordering::Release);
        super::NOW.store(now, Ordering::Relaxed);
        let mut next = [0u64; 2];
        // SAFETY: the entry takes the session like the fake it calls, and returns in rax and rdx.
        unsafe {
            eq_call_pair(
                std::ptr::from_ref(session).cast(),
                super::eq_gateway_deadline_entry as *const () as usize,
                &mut next,
            )
        };
        next
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn the_deadline_entry_forwards_the_session_and_returns_the_tag_and_the_time() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        gateway::reset_local();
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 0), [1, 100_000]);
        assert_eq!(next_deadline(eq_test_deadline_none, &100_000, 0), [0, 77]);
        assert_eq!(next_deadline(eq_test_deadline_none, &100_000, 1000), [0, 77]);
        let entry = super::eq_gateway_deadline_entry as *const () as u64;
        assert_eq!(next_deadline(eq_test_deadline_second, &100_000, 0), [1, entry]);
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn the_deadline_is_pulled_in_from_the_first_local_event_on() {
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        gateway::reset_local();
        gateway::enable_local();
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 1000), [1, 100_000]);
        gateway::dispatch_local("TYPING_START", "{}").unwrap();
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 1000), [1, 1500]);
        assert_eq!(next_deadline(eq_test_deadline_some, &1200, 1000), [1, 1200]);
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 0), [1, 100_000]);
        assert_eq!(next_deadline(eq_test_deadline_none, &100_000, 1000), [0, 77]);
        assert!(gateway::inbound(br#"{"t":"TEST_EVENT","s":7,"op":0,"d":{}}"#).is_none());
        assert_eq!(gateway::local_frames().len(), 1);
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 2000), [1, 2500]);
        gateway::reset_local();
        assert_eq!(next_deadline(eq_test_deadline_some, &100_000, 1000), [1, 100_000]);
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn the_deadline_proof_refuses_by_name() {
        use super::{keeps_to_its_own_stack as proof, Unproven};
        // ASM: sub rsp, 0x18 / mov [rsp+8], rcx / mov rax, [rsp+rax+8] / mov r8, rdx / add rsp, 0x18 / ret
        let clean = [
            0x48, 0x83, 0xEC, 0x18, 0x48, 0x89, 0x4C, 0x24, 0x08, 0x48, 0x8B, 0x44, 0x04, 0x08, 0x49, 0x89, 0xD0, 0x48,
            0x83, 0xC4, 0x18, 0xC3,
        ];
        assert_eq!(proof(&clean, 0x1000), Ok(()));
        // ASM: mov [rsp-8], rdi / mov rax, [rsp-8] / ret
        let red_zone = [0x48, 0x89, 0x7C, 0x24, 0xF8, 0x48, 0x8B, 0x44, 0x24, 0xF8, 0xC3];
        assert_eq!(proof(&red_zone, 0x1000), Ok(()));
        // ASM: test rcx, rcx / je +1 / ret / push rax / pop rcx / ret
        let two_frames = [0x48, 0x85, 0xC9, 0x74, 0x01, 0xC3, 0x50, 0x59, 0xC3];
        assert_eq!(proof(&two_frames, 0x1000), Ok(()));
        // ASM: mov rax, [rsp] / ret
        let return_address = [0x48, 0x8B, 0x04, 0x24, 0xC3];
        assert_eq!(proof(&return_address, 0x1000), Err(Unproven::ReadsCallerStack(0x1000)));
        // ASM: sub rsp, 0x18 / mov rax, [rsp+0x40] / add rsp, 0x18 / ret
        let stack_argument = [
            0x48, 0x83, 0xEC, 0x18, 0x48, 0x8B, 0x44, 0x24, 0x40, 0x48, 0x83, 0xC4, 0x18, 0xC3,
        ];
        assert_eq!(proof(&stack_argument, 0x1000), Err(Unproven::ReadsCallerStack(0x1004)));
        // ASM: sub rsp, 0x18 / mov rax, [rsp+rax+0x18] / add rsp, 0x18 / ret
        let indexed = [
            0x48, 0x83, 0xEC, 0x18, 0x48, 0x8B, 0x44, 0x04, 0x18, 0x48, 0x83, 0xC4, 0x18, 0xC3,
        ];
        assert_eq!(proof(&indexed, 0x1000), Err(Unproven::ReadsCallerStack(0x1004)));
        // ASM: sub rsp, 0x18 / lea rax, [rsp+0x20] / add rsp, 0x18 / ret
        let pointer = [
            0x48, 0x83, 0xEC, 0x18, 0x48, 0x8D, 0x44, 0x24, 0x20, 0x48, 0x83, 0xC4, 0x18, 0xC3,
        ];
        assert_eq!(proof(&pointer, 0x1000), Err(Unproven::ReadsCallerStack(0x1004)));
        // ASM: test rcx, rcx / je +1 / push rax / ret
        let two_depths = [0x48, 0x85, 0xC9, 0x74, 0x01, 0x50, 0xC3];
        assert_eq!(proof(&two_depths, 0x1000), Err(Unproven::UnknownDepth(0x1006)));
        // ASM: test rcx, rcx / je +1 / push rax / pop rcx / ret
        let joined = [0x48, 0x85, 0xC9, 0x74, 0x01, 0x50, 0x59, 0xC3];
        assert_eq!(proof(&joined, 0x1000), Err(Unproven::UnknownDepth(0x1006)));
        // ASM: and rsp, -16 / ret
        let aligned = [0x48, 0x83, 0xE4, 0xF0, 0xC3];
        assert_eq!(proof(&aligned, 0x1000), Err(Unproven::UnknownDepth(0x1000)));
        // ASM: mov rbp, rsp / ret
        let copied = [0x48, 0x89, 0xE5, 0xC3];
        assert_eq!(proof(&copied, 0x1000), Err(Unproven::UnknownDepth(0x1000)));
        // ASM: pop rax / ret
        let popped = [0x58, 0xC3];
        assert_eq!(proof(&popped, 0x1000), Err(Unproven::ReadsCallerStack(0x1000)));
        // ASM: call +0 / ret
        assert_eq!(proof(&[0xE8, 0, 0, 0, 0, 0xC3], 0x1000), Err(Unproven::Calls(0x1000)));
        // ASM: jmp +0x10
        assert_eq!(proof(&[0xEB, 0x10], 0x1000), Err(Unproven::Leaves(0x1000)));
        assert_eq!(
            Unproven::ReadsCallerStack(0x1004).describe(),
            "gateway: the deadline reads its caller's stack at 0x1004"
        );
    }

    #[cfg(not(target_arch = "aarch64"))]
    static ENCODED: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(Vec::new());

    #[cfg(not(target_arch = "aarch64"))]
    extern "C-unwind" fn counting_encode(out: *mut u8, _session: *const u8, text: *mut [usize; 3]) -> *mut u8 {
        // SAFETY: the test passes a live String shape.
        let sent = unsafe { super::phoenix_string_bytes(text) }.to_vec();
        ENCODED.lock().unwrap().push(sent);
        out
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn a_drop_at_the_encoder_still_sends_the_frame_and_runs_the_after_handlers() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::OUT_ENCODE_TRAMP.store(counting_encode as *const () as usize, Ordering::Release);
        ENCODED.lock().unwrap().clear();
        let owner = gateway::Owner::new();
        let observed = Arc::new(AtomicUsize::new(0));
        let sink = observed.clone();
        let ids = [
            gateway::before(owner, "equicord:out:VOICE_STATE_UPDATE", |_, _| gateway::Verdict::Drop),
            gateway::after(owner, "equicord:out:VOICE_STATE_UPDATE", move |_, _| {
                sink.fetch_add(1, Ordering::Relaxed);
            }),
        ];
        let wire = br#"{"op":4,"d":{"guild_id":"1","channel_id":"2","self_mute":false,"self_deaf":false}}"#;
        let mut text = [wire.len(), wire.as_ptr() as usize, wire.len()];
        let mut out = 0u8;
        for _ in 0..2 {
            assert_eq!(
                super::encode_detour(&mut out, std::ptr::null(), &mut text),
                &raw mut out
            );
        }
        ids.into_iter().for_each(gateway::remove);
        assert_eq!(*ENCODED.lock().unwrap(), [wire.to_vec(), wire.to_vec()]);
        assert_eq!(observed.load(Ordering::Relaxed), 2);
        assert!(gateway::drop_refused(4));
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn the_wake_status_names_the_hooks_that_are_installed() {
        use super::Woken;
        assert_eq!(
            Woken::Frames("gateway: session tick not unique (2 matches)".to_owned()).describe(),
            "local events wait for the next frame: gateway: session tick not unique (2 matches)"
        );
        assert_eq!(
            Woken::Tick {
                tick: 0x1000,
                refusal: "deadline hook failed: trampoline allocation failed".to_owned(),
            }
            .describe(),
            "local events wait for the session tick or the next frame (tick at 0x1000, deadline not hooked: deadline hook failed: trampoline allocation failed)"
        );
        assert_eq!(
            Woken::Deadline {
                tick: 0x1000,
                deadline: 0x2000,
            }
            .describe(),
            "local events wait for the session tick or the next frame, from the first one on the session wakes every 500 ms (tick at 0x1000, deadline at 0x2000)"
        );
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
            let mut pins = Pins::open(&image, "gateway_outbound");
            let out = match super::locate_outbound(&image, fh) {
                Ok(out) => out,
                Err(refusal) => {
                    println!("{variable}: {refusal}");
                    pins.pin("hooked_count", Count(0));
                    continue;
                }
            };
            println!(
                "{variable}: push_fg {:?}, events_push {:?}",
                out.push_fg, out.events_push
            );
            pins.pin("hooked_count", Count(1));
            pins.address("encode", out.encode);
            pins.address("alloc", out.alloc);
            pins.address("drop_string", out.drop_string);
            pins.list("push_fg_addresses", out.push_fg.ok().map(|at| Address(at - image.base)));
            pins.list(
                "events_push_addresses",
                out.events_push.ok().map(|at| Address(at - image.base)),
            );
        }
    }
}
