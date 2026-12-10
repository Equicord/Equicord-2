// Every input event of every window goes through GPUI's Window::dispatch_event, which names
// its event kinds for the profiler.

use core::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess, OpKind, Register};

use crate::api::keybinds::{self, Kind, Modifiers};
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Image};

static TRAMPOLINE: Trampoline<Dispatch> = Trampoline::new();
static KINDS: OnceLock<Kinds> = OnceLock::new();

// (propagate, default_prevented), returned in two registers like Phoenix's own.
type Dispatch = extern "Rust" fn(*mut c_void, *mut u8, *mut c_void) -> (bool, bool);

const ARGUMENTS: usize = 3;
// The names dispatch_event has for its event kinds, counted from the first kind it names.
const MOST_NAMES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    KeyDown,
    KeyUp,
    ModifiersChanged,
    MouseDown,
    MouseUp,
}

// Where a PlatformInput keeps its kind, a u32, and the kinds the hook reads. Both come from
// dispatch_event's own code and name table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kinds {
    offset: usize,
    key_down: u32,
    key_up: u32,
    modifiers_changed: u32,
    mouse_down: u32,
    mouse_up: u32,
}

impl Kinds {
    fn event(&self, kind: u32) -> Option<Event> {
        [
            (self.key_down, Event::KeyDown),
            (self.key_up, Event::KeyUp),
            (self.modifiers_changed, Event::ModifiersChanged),
            (self.mouse_down, Event::MouseDown),
            (self.mouse_up, Event::MouseUp),
        ]
        .into_iter()
        .find_map(|(number, event)| (number == kind).then_some(event))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum KindsRefusal {
    Arm64,
    NoTableLoad(usize),
    Undecodable,
    NoKindRead,
    NoFirstKind(usize),
    Name { name: &'static str, entries: usize },
    TooLarge(&'static str),
}

impl KindsRefusal {
    fn describe(&self) -> String {
        match self {
            KindsRefusal::Arm64 => "the event kinds are not read on arm64".to_owned(),
            KindsRefusal::NoTableLoad(loads) => {
                format!("dispatch_event loads its kind names {loads} times, not once")
            }
            KindsRefusal::Undecodable => "dispatch_event does not decode up to its kind names".to_owned(),
            KindsRefusal::NoKindRead => "dispatch_event does not read the event kind before its kind names".to_owned(),
            KindsRefusal::NoFirstKind(found) => {
                format!("dispatch_event takes {found} different first kinds from the event kind, not one")
            }
            KindsRefusal::Name { name, entries } => {
                format!("the kind names hold {name} {entries} times, not once")
            }
            KindsRefusal::TooLarge(name) => format!("the kind of {name} does not fit a u32"),
        }
    }
}

// Modifiers are four bools: ctrl, alt, shift, platform.
// The key's String (cap, ptr, len) in a key event.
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
    let Some(kinds) = KINDS.get() else {
        return false;
    };
    // SAFETY: the kind is the u32 dispatch_event itself reads there.
    let kind = unsafe { event.add(kinds.offset).cast::<u32>().read_unaligned() };
    let Some(event_kind) = kinds.event(kind) else {
        return false;
    };
    match event_kind {
        Event::KeyDown | Event::KeyUp => {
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
            let state = match event_kind {
                Event::KeyDown => Kind::Down { repeat: byte(IS_HELD) },
                Event::KeyUp | Event::ModifiersChanged | Event::MouseDown | Event::MouseUp => Kind::Up,
            };
            keybinds::key(state, key, modifiers(KEY_MODIFIERS)) && event_kind == Event::KeyDown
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

// The place of a name in the table, where no other entry starts with it.
fn named(image: &Image, table: usize, name: &'static str) -> Result<u32, KindsRefusal> {
    let places: Vec<usize> = (0..MOST_NAMES)
        .filter(|&at| names(image, table, at, name.as_bytes()))
        .collect();
    match places[..] {
        [place] => u32::try_from(place).map_err(|_| KindsRefusal::TooLarge(name)),
        _ => Err(KindsRefusal::Name {
            name,
            entries: places.len(),
        }),
    }
}

// Where code reads a u32 through its second argument, and the one number it then takes off it.
fn first_kind(code: &[Instruction], abi: Abi) -> Result<(usize, i64), KindsRefusal> {
    let event = match abi {
        Abi::Win64 => Register::RDX,
        Abi::SysV => Register::RSI,
    };
    let mut holding = Holding::new(event, abi);
    let mut info = InstructionInfoFactory::new();
    let mut kind: Option<(Register, usize)> = None;
    let mut reads = 0usize;
    let mut firsts: Vec<(usize, i64)> = Vec::new();
    for ins in code {
        let taken = kind.and_then(|(register, offset)| {
            let on_kind = ins.op0_kind() == OpKind::Register && ins.op0_register() == register;
            let immediate = || matches!(ins.op1_kind(), OpKind::Immediate8to32 | OpKind::Immediate32);
            match ins.mnemonic() {
                Mnemonic::Sub if on_kind && immediate() => Some((offset, ins.immediate(1) as i32 as i64)),
                Mnemonic::Add if on_kind && immediate() => Some((offset, -(ins.immediate(1) as i32 as i64))),
                Mnemonic::Lea
                    if ins.memory_base().full_register() == register.full_register()
                        && ins.memory_index() == Register::None =>
                {
                    Some((offset, -(ins.memory_displacement64() as i64)))
                }
                _ => None,
            }
        });
        firsts.extend(taken);
        let read = ins.mnemonic() == Mnemonic::Mov
            && ins.op0_kind() == OpKind::Register
            && ins.op0_register().size() == 4
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_size() == MemorySize::UInt32
            && ins.memory_index() == Register::None
            && holding.holds(ins.memory_base());
        if let Some((register, _)) = kind {
            let written = info.info(ins).used_registers().iter().any(|used| {
                used.register().full_register() == register.full_register()
                    && matches!(
                        used.access(),
                        OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                    )
            });
            if written {
                kind = None;
            }
        }
        if read {
            reads += 1;
            kind = Some((ins.op0_register(), ins.memory_displacement64() as usize));
        }
        holding.step(ins);
    }
    firsts.sort_unstable();
    firsts.dedup();
    match firsts[..] {
        [] if reads == 0 => Err(KindsRefusal::NoKindRead),
        [found] => Ok(found),
        [] | [_, _, ..] => Err(KindsRefusal::NoFirstKind(firsts.len())),
    }
}

// dispatch_event reads the kind from its event argument, takes the first kind it names off it
// and looks the rest up in the table, so a name's kind is that first kind plus its place.
fn kinds(image: &Image, function: usize, table: usize) -> Result<Kinds, KindsRefusal> {
    let abi = arguments::abi(image).map_err(|_| KindsRefusal::Arm64)?;
    let loads: Vec<usize> = image
        .lea_refs(table)
        .into_iter()
        .filter(|&site| image.function_start(site) == Some(function))
        .collect();
    let [load] = loads[..] else {
        return Err(KindsRefusal::NoTableLoad(loads.len()));
    };
    let code = image
        .instructions(function, load - function)
        .ok_or(KindsRefusal::Undecodable)?;
    let (offset, first) = first_kind(&code, abi)?;
    let kind_of = |name: &'static str| {
        let place = named(image, table, name)?;
        u32::try_from(first)
            .ok()
            .and_then(|first| first.checked_add(place))
            .ok_or(KindsRefusal::TooLarge(name))
    };
    Ok(Kinds {
        offset,
        key_down: kind_of("key_down")?,
        key_up: kind_of("key_up")?,
        modifiers_changed: kind_of("modifiers_changed")?,
        mouse_down: kind_of("mouse_down")?,
        mouse_up: kind_of("mouse_up")?,
    })
}

pub fn install(image: &Image) -> String {
    let (target, table) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("input: {err}"),
    };
    let kinds = match kinds(image, target, table) {
        Ok(kinds) => kinds,
        Err(refusal) => return format!("input: {}", refusal.describe()),
    };
    if let Err(refusal) = arguments::forwards(image, target, ARGUMENTS) {
        return refusal.describe("input: dispatch_event");
    }
    let kinds = *KINDS.get_or_init(|| kinds);
    // SAFETY: target starts Window::dispatch_event(&mut Window, PlatformInput, &mut App), whose
    // pair return the detour's (bool, bool) matches.
    match unsafe { Hook::install(target, &TRAMPOLINE, detour) } {
        Ok(_) => format!(
            "input: hooked at {target:#x}, key_down is kind {} at +{:#x}",
            kinds.key_down, kinds.offset
        ),
        Err(err) => format!("input: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{first_kind, Event, Kinds, KindsRefusal};
    use crate::utils::arguments::Abi;
    use crate::utils::image::testing::{decoded, load};
    use crate::utils::pins::{Id, Offset, Pins};

    fn first(abi: Abi, code: &[&[u8]]) -> Result<(usize, i64), KindsRefusal> {
        first_kind(&decoded(0x1000, &code.concat()), abi)
    }

    // ASM: mov eax, [rdx+4]
    const READ_WIN64: &[u8] = &[0x8B, 0x42, 0x04];
    // ASM: mov eax, [rsi+8]
    const READ_SYSV: &[u8] = &[0x8B, 0x46, 0x08];
    // ASM: sub eax, 7
    const SUB_7: &[u8] = &[0x83, 0xE8, 0x07];

    #[test]
    fn the_first_kind_is_what_is_taken_off_the_kind_read_through_the_event() {
        assert_eq!(first(Abi::Win64, &[READ_WIN64, SUB_7]), Ok((4, 7)));
        assert_eq!(first(Abi::SysV, &[READ_SYSV, SUB_7]), Ok((8, 7)));
        // ASM: add eax, -9
        assert_eq!(first(Abi::Win64, &[READ_WIN64, &[0x83, 0xC0, 0xF7]]), Ok((4, 9)));
        // ASM: lea ecx, [rax-5]
        assert_eq!(first(Abi::Win64, &[READ_WIN64, &[0x8D, 0x48, 0xFB]]), Ok((4, 5)));
        // ASM: mov rcx, rdx; mov eax, [rcx+4]
        assert_eq!(
            first(Abi::Win64, &[&[0x48, 0x89, 0xD1], &[0x8B, 0x41, 0x04], SUB_7]),
            Ok((4, 7))
        );
    }

    #[test]
    fn a_read_through_the_other_abis_argument_is_not_the_kind() {
        assert_eq!(first(Abi::Win64, &[READ_SYSV, SUB_7]), Err(KindsRefusal::NoKindRead));
        assert_eq!(first(Abi::SysV, &[READ_WIN64, SUB_7]), Err(KindsRefusal::NoKindRead));
    }

    #[test]
    fn a_kind_overwritten_before_the_subtraction_gives_no_first_kind() {
        // ASM: xor eax, eax
        assert_eq!(
            first(Abi::Win64, &[READ_WIN64, &[0x31, 0xC0], SUB_7]),
            Err(KindsRefusal::NoFirstKind(0))
        );
        // ASM: sub ecx, 7
        assert_eq!(
            first(Abi::Win64, &[READ_WIN64, &[0x83, 0xE9, 0x07]]),
            Err(KindsRefusal::NoFirstKind(0))
        );
    }

    #[test]
    fn an_event_register_overwritten_before_the_read_gives_no_kind() {
        // ASM: mov rdx, rcx
        assert_eq!(
            first(Abi::Win64, &[&[0x48, 0x89, 0xCA], READ_WIN64, SUB_7]),
            Err(KindsRefusal::NoKindRead)
        );
    }

    #[test]
    fn two_different_first_kinds_refuse() {
        // ASM: sub eax, 3
        assert_eq!(
            first(Abi::Win64, &[READ_WIN64, SUB_7, READ_WIN64, &[0x83, 0xE8, 0x03]]),
            Err(KindsRefusal::NoFirstKind(2))
        );
        assert_eq!(first(Abi::Win64, &[READ_WIN64, SUB_7, READ_WIN64, SUB_7]), Ok((4, 7)));
    }

    #[test]
    fn each_kind_number_names_its_own_event() {
        let kinds = Kinds {
            offset: 0,
            key_down: 21,
            key_up: 22,
            modifiers_changed: 23,
            mouse_down: 24,
            mouse_up: 25,
        };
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
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (function, table) = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let kinds = super::kinds(&image, function, table).unwrap_or_else(|err| panic!("{variable}: {err:?}"));
            assert_eq!(
                crate::utils::arguments::forwards(&image, function, super::ARGUMENTS),
                Ok(()),
                "{variable}"
            );
            let mut pins = Pins::open(&image, "input_kinds");
            pins.pin("kind_offset", Offset(kinds.offset));
            pins.pin("key_down", Id(kinds.key_down as usize));
            pins.pin("key_up", Id(kinds.key_up as usize));
            pins.pin("modifiers_changed", Id(kinds.modifiers_changed as usize));
            pins.pin("mouse_down", Id(kinds.mouse_down as usize));
            pins.pin("mouse_up", Id(kinds.mouse_up as usize));
        }
    }
}
