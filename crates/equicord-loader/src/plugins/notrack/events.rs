use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions};

use super::BADGES;
use crate::api::settings_model::{self, ANALYTICS};
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static GATE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TRACK_TRAMP: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static SKIP_NEXT: Cell<bool> = const { Cell::new(false) };
}

type Gate = extern "C-unwind" fn(usize, *const u8, usize) -> bool;
#[cfg(not(target_arch = "aarch64"))]
type Track = extern "C-unwind" fn(usize, usize, usize, *const u8, usize, *const u64, usize, usize, usize) -> usize;
#[cfg(not(target_arch = "aarch64"))]
type TrackWithSource =
    extern "C-unwind" fn(usize, usize, usize, *const u8, usize, *const u64, usize, usize, usize, usize, usize) -> usize;
#[cfg(not(target_arch = "aarch64"))]
type TrackThirteen = extern "C-unwind" fn(
    usize,
    usize,
    usize,
    *const u8,
    usize,
    *const u64,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> usize;
const GATE_ARGUMENTS: usize = 3;
const WRAPPER_ARGUMENTS: usize = 9;

// The properties are a serde_json Value with preserve_order. An Object keeps its entries
// Vec at +0, the other variants store 1 << 63 | variant there. An entry is 0x68 bytes:
// the key String, the Value at +0x18, then the hash.
unsafe fn property<'a>(value: *const u64, key: &[u8]) -> Option<&'a [u8]> {
    if (*value as i64) < 0 {
        return None;
    }
    let text = |ptr: u64, len: u64| std::slice::from_raw_parts(ptr as *const u8, len as usize);
    let (entries, len) = (*value.add(1) as *const u64, *value.add(2) as usize);
    let entry = (0..len)
        .map(|i| entries.add(i * 13))
        .find(|&entry| text(*entry.add(1), *entry.add(2)) == key)?;
    let value = entry.add(3);
    (*value == 1 << 63 | 3).then(|| text(*value.add(2), *value.add(3)))
}

fn blocked(name: &[u8], properties: Option<*const u64>) -> bool {
    if !settings_model::get(ANALYTICS.key) {
        return false;
    }
    if !settings_model::get_or(BADGES, true) {
        return true;
    }
    match name {
        b"launch_game" | b"running_game_heartbeat" => false,
        b"media_session_joined" | b"video_stream_started" | b"video_stream_ended" => {
            // SAFETY: the tracker's properties argument is a live Value.
            properties.is_some_and(|properties| unsafe {
                property(properties, b"context") != Some(b"stream")
                    || property(properties, b"participant_type") == Some(b"receiver")
            })
        }
        _ => true,
    }
}

fn skip_if_blocked(name: *const u8, len: usize, properties: *const u64) {
    // SAFETY: the event name is a &str.
    SKIP_NEXT.set(blocked(
        unsafe { std::slice::from_raw_parts(name, len) },
        Some(properties),
    ));
}

extern "C-unwind" fn gate_detour(analytics: usize, name: *const u8, len: usize) -> bool {
    // SAFETY: the event name is a &str.
    if SKIP_NEXT.take() || blocked(unsafe { std::slice::from_raw_parts(name, len) }, None) {
        return true;
    }
    // SAFETY: set before the entry is patched.
    let original: Gate = unsafe { std::mem::transmute(GATE_TRAMP.load(Ordering::Acquire)) };
    original(analytics, name, len)
}

#[cfg(not(target_arch = "aarch64"))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original: Track = unsafe { std::mem::transmute(TRACK_TRAMP.load(Ordering::Acquire)) };
    original(out, analytics, flag, name, len, properties, a, b, c)
}

#[cfg(not(target_arch = "aarch64"))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_with_source_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
    source: usize,
    source_len: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original: TrackWithSource = unsafe { std::mem::transmute(TRACK_TRAMP.load(Ordering::Acquire)) };
    original(out, analytics, flag, name, len, properties, a, b, c, source, source_len)
}

#[cfg(not(target_arch = "aarch64"))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_thirteen_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original: TrackThirteen = unsafe { std::mem::transmute(TRACK_TRAMP.load(Ordering::Acquire)) };
    original(out, analytics, flag, name, len, properties, a, b, c, d, e, f, g)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Detour {
    Nine,
    Eleven,
    Thirteen,
    Arm64Nine,
}

fn tracker_detour(arm64: bool, arguments: usize) -> Result<Detour, String> {
    match (arm64, arguments) {
        (false, 9) => Ok(Detour::Nine),
        (false, 11) => Ok(Detour::Eleven),
        (false, 13) => Ok(Detour::Thirteen),
        (true, 9) => Ok(Detour::Arm64Nine),
        (false, _) => Err(format!(
            "notrack: event tracker takes {arguments} arguments, not 9, 11 or 13"
        )),
        (true, _) => Err(format!(
            "notrack: event tracker takes {arguments} arguments, the arm64 detour forwards 9"
        )),
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn detour_entry(detour: Detour) -> Result<usize, String> {
    match detour {
        Detour::Nine => Ok(track_detour as *const () as usize),
        Detour::Eleven => Ok(track_with_source_detour as *const () as usize),
        Detour::Thirteen => Ok(track_thirteen_detour as *const () as usize),
        Detour::Arm64Nine => Err("notrack: the event tracker is arm64 code and this loader is not".to_string()),
    }
}

#[cfg(target_arch = "aarch64")]
fn detour_entry(detour: Detour) -> Result<usize, String> {
    match detour {
        Detour::Arm64Nine => Ok(eq_track_entry as *const () as usize),
        Detour::Nine | Detour::Eleven | Detour::Thirteen => {
            Err("notrack: the event tracker is x86-64 code and this loader is not".to_string())
        }
    }
}

// On AArch64, the 8 non-sret arguments arrive in x0..x7 and indirect return `out` arrives in x8.
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_track_entry",
    "_eq_track_entry:",
    "stp x29, x30, [sp, #-80]!",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "mov x0, x8",
    "add x1, sp, #16",
    "bl _eq_track_detour",
    "ldp x29, x30, [sp], #80",
    "ret",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_track_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_track_detour(out: *mut u8, args: *const [usize; 8]) -> crate::utils::arm64::Pair {
    // SAFETY: `eq_track_entry` spilled x0..x7 into `args`.
    let args = unsafe { *args };
    let name = args[2] as *const u8;
    let len = args[3];
    let properties = args[4] as *const u64;
    skip_if_blocked(name, len, properties);
    let tramp = TRACK_TRAMP.load(Ordering::Acquire);
    // SAFETY: set before the entry is patched, preserving x8 (`out`) and x0..x7.
    unsafe { crate::utils::arm64::call_sret(tramp, out, args) }
}

#[derive(Debug)]
struct Hooks {
    gate: usize,
    track: usize,
    arguments: usize,
}

fn locate(image: &Image) -> Result<Hooks, String> {
    let unique = |name: &str, mut found: Vec<usize>| {
        found.sort_unstable();
        found.dedup();
        match found[..] {
            [found] => Ok(found),
            _ => Err(format!("notrack: {name} not unique ({} matches)", found.len())),
        }
    };
    let lists = image
        .find(b"session_start_client")
        .into_iter()
        .flat_map(|name| image.pointer_refs(name))
        .filter(|&entry| image.read(entry + 8, 8) == Some(&20usize.to_le_bytes()[..]));
    let gate = unique(
        "event gate",
        lists
            .flat_map(|list| image.lea_refs(list))
            .filter_map(|site| image.function_start(site))
            .collect(),
    )?;
    // The Linux build calls through GOT slots as well as directly.
    let calls = |function: usize| {
        let Some((start, end)) = image.function_bounds(function) else {
            return Vec::new();
        };
        if image.arm64 {
            return image
                .calls_in(start, end)
                .into_iter()
                .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
                .map(|(from, _)| from)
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
            .collect::<Vec<_>>()
    };
    let launch = unique(
        "launch_game tracking",
        image
            .find(b"launch_game")
            .into_iter()
            .flat_map(|name| image.lea_refs(name))
            .filter_map(|site| image.function_start(site))
            .filter(|&function| calls(function).contains(&gate))
            .collect(),
    )?;
    let sret = usize::from(image.arm64);
    let asks_gate = |target: usize| {
        let called = calls(target);
        if called.contains(&gate) {
            return Some(target);
        }
        let mut reaching: Vec<usize> = called
            .into_iter()
            .filter(|&inner| calls(inner).contains(&gate))
            .collect();
        reaching.sort_unstable();
        reaching.dedup();
        let [inner] = reaching[..] else {
            return None;
        };
        arguments::forwards(image, target, WRAPPER_ARGUMENTS - sret)
            .is_ok()
            .then_some(inner)
    };
    let track = unique(
        "event tracker",
        calls(launch)
            .into_iter()
            .filter(|&target| target != gate && image.function_start(target) == Some(target))
            .filter_map(asks_gate)
            .collect(),
    )?;
    arguments::forwards(image, gate, GATE_ARGUMENTS).map_err(|refusal| refusal.describe("notrack: event gate"))?;
    let read = arguments::count(image, track).map_err(|refusal| refusal.describe("notrack: event tracker"))?;
    Ok(Hooks {
        gate,
        track,
        arguments: read + sret,
    })
}

pub fn install(image: &Image) -> String {
    let Hooks { gate, track, arguments } = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    let track_entry = match tracker_detour(image.arm64, arguments).and_then(detour_entry) {
        Ok(entry) => entry,
        Err(err) => return err,
    };
    // SAFETY: both start functions with the ABIs above, the tracker's detour forwards as many arguments as it
    // reads, and Phoenix has not started yet.
    match unsafe {
        Hook::install_all(&[
            (gate, gate_detour as *const () as usize, &GATE_TRAMP),
            (track, track_entry, &TRACK_TRAMP),
        ])
    } {
        Ok(()) => format!("notrack: event gate hooked at {gate:#x}, tracker at {track:#x} with {arguments} arguments"),
        Err((_, err)) => format!("notrack: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Count, Pins};

    #[test]
    fn locates_the_event_gate() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let super::Hooks { gate, track, arguments } =
                super::locate(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            assert_ne!(gate, track, "{variable}");
            let mut pins = Pins::open(&image, "notrack");
            pins.address("gate", gate);
            pins.address("tracker", track);
            pins.pin("tracker_arguments", Count(arguments));
            super::tracker_detour(image.arm64, arguments).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
        }
    }
}
