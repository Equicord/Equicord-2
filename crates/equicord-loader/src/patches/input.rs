// Every input event of every window goes through GPUI's Window::dispatch_event, which names
// its event kinds for the profiler.

use core::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{
    Code, FlowControl, Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess, OpKind, Register,
};

use crate::api::keybinds::{self, Kind, Modifiers};
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

static TRAMPOLINE: Trampoline<Dispatch> = Trampoline::new();
static KINDS: OnceLock<Kinds> = OnceLock::new();

// (propagate, default_prevented), returned in two registers like Phoenix's own.
type Dispatch = extern "Rust" fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);

const ARGUMENTS: usize = 3;
const MOST_NAMES: usize = 32;
// The bytes after the table load that are decoded with it.
const AFTER_LOAD: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    KeyDown,
    KeyUp,
    ModifiersChanged,
    MouseDown,
    MouseUp,
}

const EVENTS: [Event; 5] = [
    Event::KeyDown,
    Event::KeyUp,
    Event::ModifiersChanged,
    Event::MouseDown,
    Event::MouseUp,
];

impl Event {
    fn name(self) -> &'static str {
        match self {
            Event::KeyDown => "key_down",
            Event::KeyUp => "key_up",
            Event::ModifiersChanged => "modifiers_changed",
            Event::MouseDown => "mouse_down",
            Event::MouseUp => "mouse_up",
        }
    }
}

// The kind number of each event the hook reads, from dispatch_event's own code and name table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kinds([(u32, Event); EVENTS.len()]);

impl Kinds {
    fn event(&self, kind: u32) -> Option<Event> {
        self.0
            .iter()
            .find_map(|&(number, event)| (number == kind).then_some(event))
    }
}

// How dispatch_event turns the event kind into a place in its name table. A kind below the first
// one gets the place after the names, which names the one event that has no kind of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Indexing {
    first: u32,
    names: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum KindsRefusal {
    TableLoads {
        function: usize,
        loads: usize,
    },
    Undecodable(usize),
    NotIndexedByKind(usize),
    KindOffset {
        at: usize,
        offset: u64,
    },
    FirstKind {
        at: usize,
        taken: u32,
    },
    Names {
        at: usize,
        last: u64,
    },
    Name {
        table: usize,
        name: &'static str,
        entries: usize,
    },
}

impl KindsRefusal {
    fn describe(&self) -> String {
        match self {
            KindsRefusal::TableLoads { function, loads } => {
                format!("dispatch_event at {function:#x} loads its kind names {loads} times, not once")
            }
            KindsRefusal::Undecodable(at) => format!("dispatch_event does not decode at {at:#x}"),
            KindsRefusal::NotIndexedByKind(load) => {
                format!("the kind names loaded at {load:#x} are not indexed by the event kind less a first kind")
            }
            KindsRefusal::KindOffset { at, offset } => {
                format!("the event kind read at {at:#x} is at +{offset:#x} of the event, not at its start")
            }
            KindsRefusal::FirstKind { at, taken } => {
                format!("the first kind {taken:#x} taken off at {at:#x} is not a kind number")
            }
            KindsRefusal::Names { at, last } => {
                format!("the last kind name set at {at:#x} is place {last}, more than {MOST_NAMES} names before it")
            }
            KindsRefusal::Name { table, name, entries } => {
                format!("the kind names at {table:#x} hold {name} {entries} times, not once")
            }
        }
    }
}

// The key's String (cap, ptr, len) in a key event. Modifiers are four bools: ctrl, alt, shift,
// platform. All of these count from the kind, a u32 at the start of the event.
const KEY: usize = 0x08;
const KEY_MODIFIERS: usize = 0x38;
const IS_HELD: usize = 0x40;
const CHANGED_MODIFIERS: usize = 0x04;
const MOUSE_MODIFIERS: usize = 0x19;
const KEY_LIMIT: usize = 32;

extern "Rust" fn detour(window: *mut c_void, event: *mut u8, cx: *mut c_void) -> (bool, bool) {
    // SAFETY: Phoenix passes the PlatformInput it moves into dispatch_event, alive until it returns.
    let prevent = std::panic::catch_unwind(|| unsafe { seen(event) }).unwrap_or(false);
    if prevent {
        // Not dispatched, so the event's key strings are never freed. The platform layer takes
        // default_prevented as handled and does not turn the key into text.
        return (false, true);
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    original(window, event, cx)
}

// True when a keybind keeps this key down from Phoenix.
unsafe fn seen(event: *const u8) -> bool {
    // SAFETY: every offset read is inside the variant the kind names.
    let byte = |at: usize| unsafe { event.add(at).read() } != 0;
    let modifiers = |at: usize| Modifiers {
        ctrl: byte(at),
        alt: byte(at + 1),
        shift: byte(at + 2),
        meta: byte(at + 3),
    };
    let pressed = |state: Kind| {
        // SAFETY: the key is a String, its pointer and length after its capacity.
        let (pointer, len) = unsafe {
            (
                event.add(KEY + 8).cast::<*const u8>().read(),
                event.add(KEY + 16).cast::<usize>().read(),
            )
        };
        if pointer.is_null() || len == 0 || len > KEY_LIMIT {
            return false;
        }
        // SAFETY: as above.
        let Ok(key) = core::str::from_utf8(unsafe { core::slice::from_raw_parts(pointer, len) }) else {
            return false;
        };
        keybinds::key(state, key, modifiers(KEY_MODIFIERS))
    };
    let Some(kinds) = KINDS.get() else {
        return false;
    };
    // SAFETY: the kind is the u32 dispatch_event itself reads at the start of the event.
    let kind = unsafe { event.cast::<u32>().read() };
    let Some(event_kind) = kinds.event(kind) else {
        return false;
    };
    match event_kind {
        Event::KeyDown => pressed(Kind::Down { repeat: byte(IS_HELD) }),
        Event::KeyUp => {
            pressed(Kind::Up);
            false
        }
        Event::ModifiersChanged => {
            keybinds::modifiers_changed(modifiers(CHANGED_MODIFIERS));
            false
        }
        Event::MouseDown | Event::MouseUp => {
            keybinds::modifiers_changed(modifiers(MOUSE_MODIFIERS));
            false
        }
    }
}

fn names(image: &Image, table: usize, at: usize, name: &[u8]) -> bool {
    image
        .read_usize(table + at * size_of::<usize>())
        .and_then(|pointer| image.read(pointer, name.len()))
        == Some(name)
}

// The kind names table starts with "key_down", "key_up" and "modifiers_changed", and only
// dispatch_event loads it. Returns dispatch_event and the table.
fn locate(image: &Image) -> Result<(usize, usize), String> {
    let tables: Vec<usize> = image
        .find(b"key_down")
        .into_iter()
        .flat_map(|name| image.pointer_refs(name))
        .filter(|&table| names(image, table, 1, b"key_up") && names(image, table, 2, b"modifiers_changed"))
        .collect();
    let functions: Vec<(usize, usize)> = tables
        .iter()
        .flat_map(|&table| image.lea_refs(table).into_iter().map(move |site| (site, table)))
        .filter_map(|(site, table)| Some((image.function_start(site)?, table)))
        .collect();
    unique(functions, "dispatch_event")
}

// The place of a name among the table's names, where no other name starts with it.
fn named(image: &Image, table: usize, names_in: usize, name: &'static str) -> Result<u32, KindsRefusal> {
    let places: Vec<u32> = (0u32..)
        .take(names_in.min(MOST_NAMES))
        .filter(|&at| names(image, table, at as usize, name.as_bytes()))
        .collect();
    match places[..] {
        [place] => Ok(place),
        [] | [_, _, ..] => Err(KindsRefusal::Name {
            table,
            name,
            entries: places.len(),
        }),
    }
}

fn writes(info: &mut InstructionInfoFactory, ins: &Instruction) -> Vec<Register> {
    info.info(ins)
        .used_registers()
        .iter()
        .filter(|used| {
            matches!(
                used.access(),
                OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            )
        })
        .map(|used| used.register().full_register())
        .collect()
}

#[derive(Clone, Copy)]
struct Read {
    register: Register,
    at: usize,
    offset: u64,
}

#[derive(Clone, Copy)]
struct Taken {
    read: Read,
    at: usize,
    first: u32,
}

#[derive(Clone, Copy)]
struct Chosen {
    taken: Taken,
    register: Register,
    at: usize,
    last: u64,
}

// The code ends with the table load and the instruction after it. Before the load it reads the
// kind through the event argument, takes the first kind off it and picks that, or the last
// name's place when the kind is below the first one. The instruction after the load reads the
// table at that place. All of it in straight-line code, or this refuses.
fn indexing(code: &[Instruction], abi: Abi) -> Result<Indexing, KindsRefusal> {
    let [before @ .., load, lookup] = code else {
        return Err(KindsRefusal::NotIndexedByKind(0));
    };
    if let Some(bad) = code.iter().find(|ins| ins.is_invalid()) {
        return Err(KindsRefusal::Undecodable(bad.ip() as usize));
    }
    let at_load = load.ip() as usize;
    let event = match abi {
        Abi::Win64 => Register::RDX,
        Abi::SysV => Register::RSI,
    };
    let mut holding = Holding::new(event, abi);
    let mut info = InstructionInfoFactory::new();
    let mut constants: Vec<(Register, u64)> = Vec::new();
    let mut read: Option<Read> = None;
    let mut taken: Option<Taken> = None;
    let mut chosen: Option<Chosen> = None;
    for ins in before.iter().chain([load]) {
        let at = ins.ip() as usize;
        if ins.flow_control() != FlowControl::Next {
            (read, taken, chosen) = (None, None, None);
            constants.clear();
            holding.step(ins);
            continue;
        }
        let register_operands = ins.op0_kind() == OpKind::Register && ins.op1_kind() == OpKind::Register;
        let now_taken = read.filter(|read| {
            ins.mnemonic() == Mnemonic::Sub
                && ins.op0_kind() == OpKind::Register
                && ins.op0_register() == read.register
                && matches!(ins.op1_kind(), OpKind::Immediate8to32 | OpKind::Immediate32)
        });
        let now_chosen = taken.and_then(|taken| {
            let last = constants
                .iter()
                .find(|(register, _)| register_operands && *register == ins.op0_register().full_register())?
                .1;
            (ins.code() == Code::Cmovae_r32_rm32 && ins.op1_register() == taken.read.register).then_some(Chosen {
                taken,
                register: ins.op0_register().full_register(),
                at,
                last,
            })
        });
        let now_read = (ins.code() == Code::Mov_r32_rm32
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_size() == MemorySize::UInt32
            && ins.memory_index() == Register::None
            && holding.holds(ins.memory_base()))
        .then(|| Read {
            register: ins.op0_register(),
            at,
            offset: ins.memory_displacement64(),
        });
        let constant = (ins.code() == Code::Mov_r32_imm32)
            .then(|| (ins.op0_register().full_register(), u64::from(ins.immediate32())));
        for written in writes(&mut info, ins) {
            constants.retain(|(register, _)| *register != written);
            read = read.filter(|read| read.register.full_register() != written);
            taken = taken.filter(|taken| taken.read.register.full_register() != written);
            chosen = chosen.filter(|chosen| chosen.register != written);
        }
        if let Some(read) = now_taken {
            taken = Some(Taken {
                read,
                at,
                first: ins.immediate(1) as u32,
            });
        }
        chosen = now_chosen.or(chosen);
        read = now_read.or(read);
        constants.extend(constant);
        holding.step(ins);
    }
    let chosen = chosen.ok_or(KindsRefusal::NotIndexedByKind(at_load))?;
    let looked_up = load.code() == Code::Lea_r64_m
        && lookup.mnemonic() == Mnemonic::Mov
        && lookup.op1_kind() == OpKind::Memory
        && lookup.memory_base() == load.op0_register()
        && lookup.memory_index() == chosen.register
        && lookup.memory_displacement64() == 0
        && lookup.memory_index_scale() == size_of::<usize>() as u32;
    if !looked_up {
        return Err(KindsRefusal::NotIndexedByKind(at_load));
    }
    let Taken { read, at, first } = chosen.taken;
    if read.offset != 0 {
        return Err(KindsRefusal::KindOffset {
            at: read.at,
            offset: read.offset,
        });
    }
    if i32::try_from(first).is_err() {
        return Err(KindsRefusal::FirstKind { at, taken: first });
    }
    let names = usize::try_from(chosen.last)
        .ok()
        .filter(|&last| last <= MOST_NAMES)
        .ok_or(KindsRefusal::Names {
            at: chosen.at,
            last: chosen.last,
        })?;
    Ok(Indexing { first, names })
}

fn kinds_of(image: &Image, table: usize, indexing: Indexing) -> Result<Kinds, KindsRefusal> {
    let mut kinds = [(0, Event::KeyDown); EVENTS.len()];
    for (slot, event) in kinds.iter_mut().zip(EVENTS) {
        let place = named(image, table, indexing.names, event.name())?;
        *slot = (indexing.first + place, event);
    }
    Ok(Kinds(kinds))
}

fn kinds(image: &Image, abi: Abi, function: usize, table: usize) -> Result<Kinds, KindsRefusal> {
    let loads: Vec<usize> = image
        .lea_refs(table)
        .into_iter()
        .filter(|&site| image.function_start(site) == Some(function))
        .collect();
    let [load] = loads[..] else {
        return Err(KindsRefusal::TableLoads {
            function,
            loads: loads.len(),
        });
    };
    let code = image
        .instructions(function, load - function + AFTER_LOAD)
        .ok_or(KindsRefusal::Undecodable(function))?;
    let end = code
        .iter()
        .position(|ins| ins.ip() as usize == load)
        .ok_or(KindsRefusal::Undecodable(load))?
        + 2;
    let code = code.get(..end).ok_or(KindsRefusal::Undecodable(load))?;
    kinds_of(image, table, indexing(code, abi)?)
}

pub fn install(image: &Image) -> String {
    let (target, table) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("input: {err}"),
    };
    let abi = match arguments::abi(image) {
        Ok(abi) => abi,
        Err(refusal) => return refusal.describe("input: dispatch_event"),
    };
    let kinds = match kinds(image, abi, target, table) {
        Ok(kinds) => kinds,
        Err(refusal) => return format!("input: {}", refusal.describe()),
    };
    if let Err(refusal) = arguments::forwards(image, target, ARGUMENTS) {
        return refusal.describe("input: dispatch_event");
    }
    let Kinds([(key_down, _), ..]) = *KINDS.get_or_init(|| kinds);
    // SAFETY: target starts Window::dispatch_event(&mut Window, PlatformInput, &mut App), whose
    // pair return the detour's (bool, bool) matches.
    match unsafe { Hook::install(target, &TRAMPOLINE, detour) } {
        Ok(_) => format!("input: hooked at {target:#x}, key_down is kind {key_down}"),
        Err(err) => format!("input: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{indexing, kinds_of, Event, Indexing, Kinds, KindsRefusal};
    use crate::utils::arguments::Abi;
    use crate::utils::image::testing::{decoded, load};
    use crate::utils::image::Image;
    use crate::utils::pins::{Count, Id, Pins};

    const BASE: u64 = 0x1000;

    fn index(abi: Abi, code: &[&[u8]]) -> Result<Indexing, KindsRefusal> {
        indexing(&decoded(BASE, &code.concat()), abi)
    }

    fn at(code: &[&[u8]], instruction: usize) -> usize {
        BASE as usize + code[..instruction].iter().map(|bytes| bytes.len()).sum::<usize>()
    }

    // ASM: mov eax, [rdx]
    const READ_WIN64: &[u8] = &[0x8B, 0x02];
    // ASM: mov eax, [rsi]
    const READ_SYSV: &[u8] = &[0x8B, 0x06];
    // ASM: sub eax, 7
    const SUB_7: &[u8] = &[0x83, 0xE8, 0x07];
    // ASM: mov ecx, 13
    const LAST_13: &[u8] = &[0xB9, 0x0D, 0x00, 0x00, 0x00];
    // ASM: cmovae ecx, eax
    const CHOOSE: &[u8] = &[0x0F, 0x43, 0xC8];
    // ASM: lea rax, [rip+0x100]
    const LOAD: &[u8] = &[0x48, 0x8D, 0x05, 0x00, 0x01, 0x00, 0x00];
    // ASM: mov rdi, [rax+rcx*8]
    const LOOKUP: &[u8] = &[0x48, 0x8B, 0x3C, 0xC8];
    // ASM: call +0
    const CALL: &[u8] = &[0xE8, 0x00, 0x00, 0x00, 0x00];

    const FOUND: Indexing = Indexing { first: 7, names: 13 };

    #[test]
    fn the_kind_less_the_first_kind_indexes_the_names() {
        assert_eq!(
            index(Abi::Win64, &[READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP]),
            Ok(FOUND)
        );
        assert_eq!(
            index(Abi::SysV, &[READ_SYSV, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP]),
            Ok(FOUND)
        );
        // ASM: sub eax, 0x1234
        let wide: &[u8] = &[0x2D, 0x34, 0x12, 0x00, 0x00];
        assert_eq!(
            index(Abi::Win64, &[READ_WIN64, wide, LAST_13, CHOOSE, LOAD, LOOKUP]),
            Ok(Indexing {
                first: 0x1234,
                names: 13
            })
        );
        // ASM: mov rcx, rdx; mov eax, [rcx]; mov r9d, 13; cmovae r9d, eax; mov rdi, [rax+r9*8]
        assert_eq!(
            index(
                Abi::Win64,
                &[
                    &[0x48, 0x89, 0xD1],
                    &[0x8B, 0x01],
                    SUB_7,
                    &[0x41, 0xB9, 0x0D, 0x00, 0x00, 0x00],
                    &[0x44, 0x0F, 0x43, 0xC8],
                    LOAD,
                    &[0x4A, 0x8B, 0x3C, 0xC8],
                ]
            ),
            Ok(FOUND)
        );
    }

    #[test]
    fn a_read_through_the_other_abis_argument_is_not_the_kind() {
        let code = [READ_SYSV, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::NotIndexedByKind(at(&code, 4)))
        );
        let code = [READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::SysV, &code),
            Err(KindsRefusal::NotIndexedByKind(at(&code, 4)))
        );
    }

    #[test]
    fn a_call_anywhere_in_the_chain_refuses() {
        for place in 1..=4 {
            let mut code = vec![READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP];
            code.insert(place, CALL);
            assert_eq!(
                index(Abi::Win64, &code),
                Err(KindsRefusal::NotIndexedByKind(at(&code, 5))),
                "call before instruction {place}"
            );
        }
    }

    #[test]
    fn a_branch_in_the_chain_refuses() {
        // ASM: jb +0
        let code = [READ_WIN64, SUB_7, &[0x72, 0x00], LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::NotIndexedByKind(at(&code, 5)))
        );
    }

    #[test]
    fn an_overwritten_link_of_the_chain_refuses() {
        // ASM: xor eax, eax
        let clear_kind: &[u8] = &[0x31, 0xC0];
        // ASM: xor ecx, ecx
        let clear_place: &[u8] = &[0x31, 0xC9];
        // ASM: mov rdx, rcx
        let lose_event: &[u8] = &[0x48, 0x89, 0xCA];
        for code in [
            vec![lose_event, READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP],
            vec![READ_WIN64, clear_kind, SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP],
            vec![READ_WIN64, SUB_7, clear_kind, LAST_13, CHOOSE, LOAD, LOOKUP],
            vec![READ_WIN64, SUB_7, LAST_13, clear_place, CHOOSE, LOAD, LOOKUP],
            vec![READ_WIN64, SUB_7, LAST_13, CHOOSE, clear_place, LOAD, LOOKUP],
        ] {
            assert_eq!(
                index(Abi::Win64, &code),
                Err(KindsRefusal::NotIndexedByKind(at(&code, 5))),
                "{code:x?}"
            );
        }
    }

    #[test]
    fn a_table_read_at_another_place_refuses() {
        // ASM: mov rdi, [rax+rdx*8]
        let other_index: &[u8] = &[0x48, 0x8B, 0x3C, 0xD0];
        // ASM: mov rdi, [rax+rcx*4]
        let other_scale: &[u8] = &[0x48, 0x8B, 0x3C, 0x88];
        // ASM: mov rdi, [rbx+rcx*8]
        let other_table: &[u8] = &[0x48, 0x8B, 0x3C, 0xCB];
        // ASM: mov rdi, [rax+rcx*8+8]
        let next_place: &[u8] = &[0x48, 0x8B, 0x7C, 0xC8, 0x08];
        // ASM: lea ecx, [rax-7]
        let lea: &[u8] = &[0x8D, 0x48, 0xF9];
        for code in [
            [READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, other_index],
            [READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, other_scale],
            [READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, other_table],
            [READ_WIN64, SUB_7, LAST_13, CHOOSE, LOAD, next_place],
            [READ_WIN64, lea, LAST_13, CHOOSE, LOAD, LOOKUP],
        ] {
            assert_eq!(
                index(Abi::Win64, &code),
                Err(KindsRefusal::NotIndexedByKind(at(&code, 4))),
                "{code:x?}"
            );
        }
        assert_eq!(index(Abi::Win64, &[LOAD]), Err(KindsRefusal::NotIndexedByKind(0)));
    }

    #[test]
    fn bytes_that_are_no_instruction_refuse() {
        // ASM: 06 is no instruction in 64-bit code
        let code = [READ_WIN64, SUB_7, &[0x06], LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(index(Abi::Win64, &code), Err(KindsRefusal::Undecodable(at(&code, 2))));
    }

    #[test]
    fn a_kind_that_is_not_at_the_start_of_the_event_refuses() {
        // ASM: mov eax, [rdx+0x48]
        let code = [&[0x8B, 0x42, 0x48], SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::KindOffset {
                at: at(&code, 0),
                offset: 0x48
            })
        );
        // ASM: mov eax, [rdx-4]
        let code = [&[0x8B, 0x42, 0xFC], SUB_7, LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::KindOffset {
                at: at(&code, 0),
                offset: 0xFFFF_FFFF_FFFF_FFFC
            })
        );
    }

    #[test]
    fn a_negative_first_kind_refuses() {
        // ASM: sub eax, -3
        let code = [READ_WIN64, &[0x83, 0xE8, 0xFD], LAST_13, CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::FirstKind {
                at: at(&code, 1),
                taken: 0xFFFF_FFFD
            })
        );
    }

    #[test]
    fn a_last_place_past_the_most_names_refuses() {
        // ASM: mov ecx, 33
        let code = [READ_WIN64, SUB_7, &[0xB9, 0x21, 0x00, 0x00, 0x00], CHOOSE, LOAD, LOOKUP];
        assert_eq!(
            index(Abi::Win64, &code),
            Err(KindsRefusal::Names {
                at: at(&code, 3),
                last: 33
            })
        );
        // ASM: mov ecx, 32
        assert_eq!(
            index(
                Abi::Win64,
                &[READ_WIN64, SUB_7, &[0xB9, 0x20, 0x00, 0x00, 0x00], CHOOSE, LOAD, LOOKUP]
            ),
            Ok(Indexing { first: 7, names: 32 })
        );
    }

    // A name table at the start of the memory, its strings after it.
    fn table(names: &[&str]) -> (Vec<u64>, usize) {
        let mut memory = vec![0u64; 64];
        let base = memory.as_ptr() as usize;
        let mut text = names.len() * 8;
        let mut bytes = vec![0u8; memory.len() * 8];
        for (place, name) in names.iter().enumerate() {
            bytes[place * 8..place * 8 + 8].copy_from_slice(&((base + text) as u64).to_le_bytes());
            bytes[text..text + name.len()].copy_from_slice(name.as_bytes());
            text += name.len();
        }
        for (word, chunk) in memory.iter_mut().zip(bytes.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*chunk);
        }
        (memory, base)
    }

    const NAMES: [&str; 7] = [
        "scroll",
        "key_down",
        "key_up",
        "modifiers_changed",
        "mouse_down",
        "mouse_up",
        "pinch",
    ];

    #[test]
    fn a_kind_is_the_first_kind_plus_the_place_of_its_name() {
        let (memory, base) = table(&NAMES);
        let image = Image::new(base, memory.len() * 8);
        let found = kinds_of(&image, base, Indexing { first: 20, names: 7 });
        assert_eq!(
            found,
            Ok(Kinds([
                (21, Event::KeyDown),
                (22, Event::KeyUp),
                (23, Event::ModifiersChanged),
                (24, Event::MouseDown),
                (25, Event::MouseUp),
            ]))
        );
    }

    #[test]
    fn a_name_at_the_place_after_the_names_is_not_found() {
        let (memory, base) = table(&NAMES);
        let image = Image::new(base, memory.len() * 8);
        assert_eq!(
            kinds_of(&image, base, Indexing { first: 20, names: 5 }),
            Err(KindsRefusal::Name {
                table: base,
                name: "mouse_up",
                entries: 0
            })
        );
    }

    #[test]
    fn a_name_two_entries_start_with_refuses() {
        let mut names = NAMES.to_vec();
        names.push("key_up_again");
        let (memory, base) = table(&names);
        let image = Image::new(base, memory.len() * 8);
        assert_eq!(
            kinds_of(&image, base, Indexing { first: 20, names: 8 }),
            Err(KindsRefusal::Name {
                table: base,
                name: "key_up",
                entries: 2
            })
        );
    }

    #[test]
    fn each_kind_number_names_its_own_event() {
        let kinds = Kinds([
            (21, Event::KeyDown),
            (22, Event::KeyUp),
            (23, Event::ModifiersChanged),
            (24, Event::MouseDown),
            (25, Event::MouseUp),
        ]);
        assert_eq!(kinds.event(21), Some(Event::KeyDown));
        assert_eq!(kinds.event(22), Some(Event::KeyUp));
        assert_eq!(kinds.event(23), Some(Event::ModifiersChanged));
        assert_eq!(kinds.event(24), Some(Event::MouseDown));
        assert_eq!(kinds.event(25), Some(Event::MouseUp));
        assert_eq!(kinds.event(20), None);
        assert_eq!(kinds.event(26), None);
    }

    #[test]
    fn locates_dispatch_event() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (found, _) = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "input").address("dispatch_event", found);
        }
    }

    #[test]
    fn reads_the_event_kinds_from_dispatch_event() {
        for (variable, abi) in [("EQUICORD_TEST_PE", Abi::Win64), ("EQUICORD_TEST_ELF", Abi::SysV)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(crate::utils::arguments::abi(&image), Ok(abi), "{variable}");
            let (function, table) = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let Kinds(kinds) = super::kinds(&image, abi, function, table)
                .unwrap_or_else(|refusal| panic!("{variable}: {}", refusal.describe()));
            assert_eq!(
                crate::utils::arguments::forwards(&image, function, super::ARGUMENTS),
                Ok(()),
                "{variable}"
            );
            let mut pins = Pins::open(&image, "input_kinds");
            pins.pin("event_count", Count(kinds.len()));
            for (kind, event) in kinds {
                pins.pin(event.name(), Id(kind as usize));
            }
        }
    }
}
