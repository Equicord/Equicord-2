// How many arguments an x86-64 function reads. The first ones come in registers (four on
// Windows x64, six in the System V ABI of Linux and macOS), so only a read of the caller's
// frame above the return address (and the Windows shadow space) shows a later one.

use std::cmp::Ordering;
use std::collections::HashSet;

use iced_x86::{
    Code, Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};

use crate::utils::image::Image;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abi {
    Win64,
    SysV,
}

impl Abi {
    fn registers(self) -> usize {
        match self {
            Abi::Win64 => 4,
            Abi::SysV => 6,
        }
    }

    fn first_stack_argument(self) -> i64 {
        match self {
            Abi::Win64 => 0x28,
            Abi::SysV => 8,
        }
    }

    fn stack_probe(self) -> Option<&'static [u8]> {
        match self {
            Abi::Win64 => Some(&CHKSTK),
            Abi::SysV => None,
        }
    }
}

// ASM: the whole of MSVC's __chkstk, which a Windows function calls with its frame size in eax.
const CHKSTK: [u8; 78] = [
    0x48, 0x83, 0xEC, 0x10, 0x4C, 0x89, 0x14, 0x24, 0x4C, 0x89, 0x5C, 0x24, 0x08, 0x4D, 0x33, 0xDB, 0x4C, 0x8D, 0x54,
    0x24, 0x18, 0x4C, 0x2B, 0xD0, 0x4D, 0x0F, 0x42, 0xD3, 0x65, 0x4C, 0x8B, 0x1C, 0x25, 0x10, 0x00, 0x00, 0x00, 0x4D,
    0x3B, 0xD3, 0x73, 0x16, 0x66, 0x41, 0x81, 0xE2, 0x00, 0xF0, 0x4D, 0x8D, 0x9B, 0x00, 0xF0, 0xFF, 0xFF, 0x41, 0xC6,
    0x03, 0x00, 0x4D, 0x3B, 0xD3, 0x75, 0xF0, 0x4C, 0x8B, 0x14, 0x24, 0x4C, 0x8B, 0x5C, 0x24, 0x08, 0x48, 0x83, 0xC4,
    0x10, 0xC3,
];

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Arm64,
    NoFunction(usize),
    Unreadable,
    UnknownFrame(usize),
    TailJump { at: usize, target: usize },
    NotStackProbe { at: usize, target: usize },
    Fewer(usize),
    More(usize),
}

impl Refusal {
    pub fn describe(&self, what: &str, forwarded: usize) -> String {
        match self {
            Refusal::Arm64 => format!("{what} is arm64 code, the argument check reads only x86-64"),
            Refusal::NoFunction(at) => format!("{what} at {at:#x} does not start a function"),
            Refusal::Unreadable => format!("{what} code outside the image"),
            Refusal::UnknownFrame(at) => format!("{what} stack frame not understood at {at:#x}"),
            Refusal::NotStackProbe { at, target } => {
                format!("{what} reserves its frame by a call at {at:#x} to {target:#x}, which is not the stack probe")
            }
            Refusal::TailJump { at, target } => {
                format!("{what} jumps out of the function at {at:#x} to {target:#x}, past the argument check")
            }
            Refusal::Fewer(found) => {
                format!("{what} reads {found} arguments, fewer than the {forwarded} the detour forwards")
            }
            Refusal::More(found) => {
                format!("{what} reads {found} arguments, more than the {forwarded} the detour forwards")
            }
        }
    }
}

pub fn abi(image: &Image) -> Result<Abi, Refusal> {
    if image.arm64 {
        Err(Refusal::Arm64)
    } else if image.read(image.base, 2) == Some(&b"MZ"[..]) {
        Ok(Abi::Win64)
    } else {
        Ok(Abi::SysV)
    }
}

pub fn stack_probe(image: &Image, abi: Abi) -> impl Fn(usize) -> bool + '_ {
    move |at| {
        abi.stack_probe()
            .is_some_and(|probe| image.read(at, probe.len()) == Some(probe))
    }
}

const PAGE: i64 = 0x1000;

fn reserves_rsp_by_immediate(ins: &Instruction) -> bool {
    ins.mnemonic() == Mnemonic::Sub
        && ins.op0_kind() == OpKind::Register
        && ins.op0_register() == Register::RSP
        && matches!(ins.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64)
}

fn reserved(
    next: &[Instruction],
    targets: &HashSet<u64>,
    probe: &dyn Fn(usize) -> bool,
) -> Result<Option<(i64, usize)>, Refusal> {
    let (size, taken) = match next {
        [mov, call, sub, ..]
            if mov.code() == Code::Mov_r32_imm32
                && mov.op0_register() == Register::EAX
                && call.code() == Code::Call_rel32_64
                && sub.code() == Code::Sub_rm64_r64
                && sub.op0_kind() == OpKind::Register
                && sub.op0_register() == Register::RSP
                && sub.op1_register() == Register::RAX =>
        {
            let target = call.near_branch_target() as usize;
            if !probe(target) {
                return Err(Refusal::NotStackProbe {
                    at: call.ip() as usize,
                    target,
                });
            }
            (i64::from(mov.immediate32()), 3)
        }
        [sub, store, then, ..]
            if reserves_rsp_by_immediate(sub)
                && sub.immediate(1) as i64 == PAGE
                && store.code() == Code::Mov_rm64_imm32
                && store.memory_base() == Register::RSP
                && store.memory_index() == Register::None
                && store.memory_displacement64() == 0
                && store.immediate(1) == 0
                && reserves_rsp_by_immediate(then) =>
        {
            (PAGE, 2)
        }
        _ => return Ok(None),
    };
    Ok(next[1..taken]
        .iter()
        .all(|ins| !targets.contains(&ins.ip()))
        .then_some((size, taken)))
}

pub fn read(code: &[u8], start: usize, abi: Abi, probe: impl Fn(usize) -> bool) -> Result<usize, Refusal> {
    let (registers, first_stack_argument) = (abi.registers(), abi.first_stack_argument());
    let instructions: Vec<Instruction> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let targets: HashSet<u64> = instructions
        .iter()
        .filter(|ins| matches!(ins.op0_kind(), OpKind::NearBranch64) && ins.mnemonic() != Mnemonic::Call)
        .map(|ins| ins.near_branch_target())
        .collect();
    let (mut frame, mut base, mut prologue, mut highest) = (0i64, None, true, registers);
    let (mut body, mut body_base, mut epilogue) = (0i64, None, false);
    let mut pushed_immediate = None;
    let mut info = InstructionInfoFactory::new();
    let mut skipped = 0;
    for (index, ins) in instructions.iter().enumerate() {
        if skipped > 0 {
            skipped -= 1;
            continue;
        }
        let at = ins.ip() as usize;
        if ins.is_invalid() {
            return Err(Refusal::UnknownFrame(at));
        }
        if ins.op0_kind() == OpKind::NearBranch64
            && ins.mnemonic() != Mnemonic::Call
            && !(start..start + code.len()).contains(&(ins.near_branch_target() as usize))
        {
            return Err(Refusal::TailJump {
                at,
                target: ins.near_branch_target() as usize,
            });
        }
        if let Some(push) = pushed_immediate.take() {
            if ins.mnemonic() == Mnemonic::Pop
                && ins.op0_kind() == OpKind::Register
                && ins.op0_register() != Register::RSP
            {
                continue;
            }
            frame += 8;
            if ins.is_jcc_short_or_near() || targets.contains(&ins.ip()) {
                return Err(Refusal::UnknownFrame(push));
            }
        }
        if !prologue && targets.contains(&ins.ip()) {
            (frame, base, epilogue) = (body, body_base, false);
        }
        let immediate = |operand: OpKind| matches!(operand, OpKind::Immediate8to64 | OpKind::Immediate32to64);
        let target = (ins.op0_kind() == OpKind::Register).then(|| ins.op0_register());
        if prologue {
            if let Some((size, taken)) = reserved(&instructions[index..], &targets, &probe)? {
                frame += size;
                skipped = taken - 1;
                continue;
            }
        }
        let base_before = base;
        if info.info(ins).used_registers().iter().any(|used| {
            used.register().full_register() == Register::RBP
                && matches!(
                    used.access(),
                    OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                )
        }) {
            base = None;
        }
        let mut pushed = 0;
        match (ins.mnemonic(), target) {
            (Mnemonic::Push, Some(_)) if prologue => frame += 8,
            (Mnemonic::Sub, Some(Register::RSP)) if prologue && immediate(ins.op1_kind()) => {
                frame += ins.immediate(1) as i64
            }
            (Mnemonic::Lea, Some(Register::RBP))
                if ins.memory_base() == Register::RSP && ins.memory_index() == Register::None =>
            {
                base = Some(frame - ins.memory_displacement64() as i64);
                if prologue {
                    (prologue, body, body_base) = (false, frame, base);
                }
            }
            (Mnemonic::Mov, Some(Register::RBP)) if ins.op1_register() == Register::RSP => base = Some(frame),
            (Mnemonic::Pushfq | Mnemonic::Enter, _) => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Push, _) if prologue => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Push, None) if immediate(ins.op0_kind()) => pushed_immediate = Some(at),
            (Mnemonic::Push, _) => pushed = 8,
            (Mnemonic::Pop, Some(register)) if register != Register::RSP => {
                if prologue {
                    (prologue, body, body_base) = (false, frame, base_before);
                }
                frame -= 8
            }
            (Mnemonic::Sub, Some(Register::RSP)) if immediate(ins.op1_kind()) => pushed = ins.immediate(1) as i64,
            (Mnemonic::Add, Some(Register::RSP)) if !prologue && immediate(ins.op1_kind()) => {
                frame -= ins.immediate(1) as i64
            }
            (Mnemonic::Mov | Mnemonic::Lea, Some(Register::RSP))
                if !prologue && (ins.memory_base() == Register::RBP || ins.op1_register() == Register::RBP) =>
            {
                epilogue = true
            }
            (_, Some(Register::RSP)) => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Jmp, _) if !prologue && frame != body => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Ret | Mnemonic::Jmp | Mnemonic::Ud2 | Mnemonic::Int3, _) if !prologue => {
                (frame, base, epilogue) = (body, body_base, false)
            }
            _ if ins.is_jcc_short_or_near() && !prologue && frame != body => return Err(Refusal::UnknownFrame(at)),
            _ if prologue => (prologue, body, body_base) = (false, frame, base),
            _ => {}
        }
        if frame < 0 {
            return Err(Refusal::UnknownFrame(at));
        }
        if (0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory) {
            let below = match ins.memory_base() {
                Register::RSP if epilogue => return Err(Refusal::UnknownFrame(at)),
                Register::RSP => Some(frame),
                Register::RBP => base_before,
                _ => None,
            };
            if let Some(below) = below {
                if ins.memory_index() != Register::None {
                    return Err(Refusal::UnknownFrame(at));
                }
                let top = ins.memory_displacement64() as i64 - below + ins.memory_size().size().max(1) as i64 - 1;
                if top >= first_stack_argument {
                    highest = highest.max(registers + 1 + ((top - first_stack_argument) / 8) as usize);
                }
            }
        }
        frame += pushed;
    }
    Ok(highest)
}

fn compare(found: usize, forwarded: usize, abi: Abi) -> Result<(), Refusal> {
    match found.cmp(&forwarded.max(abi.registers())) {
        Ordering::Equal => Ok(()),
        Ordering::Less => Err(Refusal::Fewer(found)),
        Ordering::Greater => Err(Refusal::More(found)),
    }
}

pub fn check(
    code: &[u8],
    start: usize,
    forwarded: usize,
    abi: Abi,
    probe: impl Fn(usize) -> bool,
) -> Result<(), Refusal> {
    compare(read(code, start, abi, probe)?, forwarded, abi)
}

// Up to the ABI's register count this only proves the target reads no stack argument.
pub fn forwards(image: &Image, target: usize, forwarded: usize) -> Result<(), Refusal> {
    let abi = abi(image)?;
    let (start, end) = image
        .function_bounds(target)
        .filter(|&(start, _)| start == target)
        .ok_or(Refusal::NoFunction(target))?;
    check(
        image.read(start, end - start).ok_or(Refusal::Unreadable)?,
        start,
        forwarded,
        abi,
        stack_probe(image, abi),
    )
}

#[cfg(test)]
mod tests {
    use super::{check, read, Abi, Refusal};

    fn no_probe(_: usize) -> bool {
        false
    }

    const PROLOGUE: [u8; 11] = [0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20];
    const EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3];

    fn entry_reading(body: &[u8]) -> Vec<u8> {
        [&PROLOGUE[..], body, &EPILOGUE[..]].concat()
    }

    #[test]
    fn accepts_an_entry_reading_six_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(6));
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64, no_probe), Ok(()));
    }

    #[test]
    fn refuses_an_entry_reading_five_arguments() {
        let code = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64, no_probe), Err(Refusal::Fewer(5)));
    }

    #[test]
    fn refuses_an_entry_reading_seven_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40, 0x48, 0x8B, 0x54, 0x24, 0x70]);
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64, no_probe), Err(Refusal::More(7)));
    }

    #[test]
    fn a_pushed_immediate_popped_into_a_register_is_a_move() {
        let code = entry_reading(&[0x6A, 0x0B, 0x41, 0x58, 0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(5));
        let kept = entry_reading(&[0x6A, 0x0B, 0x48, 0x8B, 0x44, 0x24, 0x68]);
        assert_eq!(read(&kept, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn pushes_and_releases_in_the_body_move_the_stack_pointer() {
        let pushed = entry_reading(&[
            0x50, 0x48, 0x8B, 0x44, 0x24, 0x68, 0x48, 0x83, 0xC4, 0x08, 0x48, 0x8B, 0x44, 0x24, 0x60,
        ]);
        assert_eq!(read(&pushed, 0x1000, Abi::Win64, no_probe), Ok(5));
        let reserved = entry_reading(&[0x48, 0x83, 0xEC, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x70]);
        assert_eq!(read(&reserved, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn refuses_a_branch_while_arguments_are_pushed() {
        let code = entry_reading(&[0x6A, 0x01, 0x74, 0x00]);
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownFrame(0x1000 + PROLOGUE.len()))
        );
        let pushed = entry_reading(&[0x50, 0x74, 0x00]);
        assert_eq!(
            read(&pushed, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownFrame(0x1000 + PROLOGUE.len() + 1))
        );
    }

    #[test]
    fn a_return_puts_the_body_frame_back() {
        let early = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x45, 0x40]);
        assert_eq!(read(&early, 0x1000, Abi::Win64, no_probe), Ok(5));
        let early_rsp = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x44, 0x24, 0x60]);
        assert_eq!(read(&early_rsp, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn a_register_only_entry_forwards_up_to_four() {
        let code = entry_reading(&[0x48, 0x8B, 0x45, 0x00]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(4));
        assert_eq!(check(&code, 0x1000, 2, Abi::Win64, no_probe), Ok(()));
        assert_eq!(check(&code, 0x1000, 4, Abi::Win64, no_probe), Ok(()));
        assert_eq!(check(&code, 0x1000, 5, Abi::Win64, no_probe), Err(Refusal::Fewer(4)));
        let five = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&five, 0x1000, 3, Abi::Win64, no_probe), Err(Refusal::More(5)));
    }

    const SYSV_PROLOGUE: [u8; 9] = [0x55, 0x48, 0x89, 0xE5, 0x53, 0x48, 0x83, 0xEC, 0x18];
    const SYSV_EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x18, 0x5B, 0x5D, 0xC3];

    fn sysv_entry_reading(body: &[u8]) -> Vec<u8> {
        [&SYSV_PROLOGUE[..], body, &SYSV_EPILOGUE[..]].concat()
    }

    #[test]
    fn a_sysv_entry_reads_six_register_arguments_then_the_frame_above_rbp() {
        let registers = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x08, 0x48, 0x8B, 0x45, 0xF0]);
        assert_eq!(read(&registers, 0x1000, Abi::SysV, no_probe), Ok(6));
        assert_eq!(check(&registers, 0x1000, 3, Abi::SysV, no_probe), Ok(()));
        assert_eq!(check(&registers, 0x1000, 6, Abi::SysV, no_probe), Ok(()));
        assert_eq!(
            check(&registers, 0x1000, 9, Abi::SysV, no_probe),
            Err(Refusal::Fewer(6))
        );
        let seventh = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV, no_probe), Ok(7));
        assert_eq!(check(&seventh, 0x1000, 6, Abi::SysV, no_probe), Err(Refusal::More(7)));
        let ninth = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10, 0x48, 0x8B, 0x45, 0x20]);
        assert_eq!(check(&ninth, 0x1000, 9, Abi::SysV, no_probe), Ok(()));
    }

    #[test]
    fn a_sysv_call_with_pushed_arguments_keeps_its_own_frame() {
        let call = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0x6A, 0x18, 0xFF, 0x74, 0x24, 0x08, 0xE8, 0, 0, 0, 0, 0x48, 0x83,
            0xC4, 0x18, 0x48, 0x8B, 0x44, 0x24, 0x28,
        ]);
        assert_eq!(read(&call, 0x1000, Abi::SysV, no_probe), Ok(6));
        let seventh = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0xFF, 0x74, 0x24, 0x38, 0x48, 0x83, 0xC4, 0x08,
        ]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    const PROBED: [u8; 25] = [
        0x55, 0x41, 0x57, 0xB8, 0x28, 0x10, 0x00, 0x00, 0xE8, 0xF3, 0x0F, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x48, 0x8B,
        0x84, 0x24, 0x60, 0x10, 0x00, 0x00, 0xC3,
    ];

    const PAGED: [u8; 51] = [
        0x55, 0x48, 0x81, 0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81,
        0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81, 0xEC, 0x48, 0x08,
        0x00, 0x00, 0x85, 0xFF, 0x74, 0x00, 0x48, 0x8B, 0x84, 0x24, 0x58, 0x28, 0x00, 0x00, 0xC3,
    ];

    #[test]
    fn a_frame_reserved_through_the_stack_probe_call_counts_its_size() {
        assert_eq!(read(&PROBED, 0x1000, Abi::Win64, |at| at == 0x2000), Ok(5));
    }

    #[test]
    fn a_frame_reserved_page_by_page_counts_every_page() {
        assert_eq!(read(&PAGED, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_frame_reserved_by_an_unknown_size() {
        assert_eq!(
            read(&[0x55, 0x48, 0x29, 0xC4, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::UnknownFrame(0x1001))
        );
        let uncalled = [0x55, 0xB8, 0x28, 0x10, 0x00, 0x00, 0x48, 0x29, 0xC4, 0xC3];
        assert_eq!(
            read(&uncalled, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownFrame(0x1006))
        );
    }

    #[test]
    fn a_size_moved_into_eax_without_the_probe_ends_the_prologue() {
        let reserved_in_the_body = [
            0x48, 0x83, 0xEC, 0x28, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x83, 0xEC, 0x10, 0x85, 0xC9, 0x74, 0x06, 0x48,
            0x83, 0xC4, 0x10, 0xEB, 0x04, 0x48, 0x83, 0xC4, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x50, 0x48, 0x83, 0xC4, 0x28,
            0xC3,
        ];
        assert_eq!(
            read(&reserved_in_the_body, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownFrame(0x100F))
        );
        let popped_in_the_body = [
            0x53, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x5B, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(read(&popped_in_the_body, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_frame_reserved_by_a_call_to_anything_but_the_probe() {
        let code = [
            0x55, 0xB8, 0x00, 0x10, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x48, 0x8B, 0x44, 0x24,
            0x50, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, |at| at == 0x2000),
            Err(Refusal::NotStackProbe {
                at: 0x1006,
                target: 0x100B
            })
        );
        assert_eq!(read(&code, 0x1000, Abi::Win64, |at| at == 0x100B), Ok(4));
    }

    #[test]
    fn the_windows_image_has_one_stack_probe_and_calls_it() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = image.find_code(&super::CHKSTK).unwrap();
        assert_eq!(found.len(), 1);
        assert!(super::stack_probe(&image, Abi::Win64)(found[0]));
        assert!(!super::stack_probe(&image, Abi::SysV)(found[0]));
        assert!(!image.call_refs(found[0]).is_empty());
    }

    #[test]
    fn a_page_store_without_another_page_ends_the_prologue() {
        let code = [
            0x48, 0x81, 0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x53, 0x85, 0xFF,
            0x74, 0x00, 0x5B, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::UnknownFrame(0x1012))
        );
    }

    #[test]
    fn a_frame_pointer_set_after_the_prologue_is_followed() {
        let moved = [
            0x55, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&moved, 0x1000, Abi::SysV, no_probe), Ok(7));
        let cleared = [0x55, 0x31, 0xC0, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3];
        assert_eq!(read(&cleared, 0x1000, Abi::SysV, no_probe), Ok(7));
        let pointed = [
            0x55, 0x48, 0x83, 0xEC, 0x20, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x8B, 0x45,
            0x30, 0x48, 0x83, 0xC4, 0x20, 0x5D, 0xC3,
        ];
        assert_eq!(read(&pointed, 0x1000, Abi::Win64, no_probe), Ok(5));
        let reserved_late = [
            0x55, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x8B, 0x45,
            0x30, 0xC3,
        ];
        assert_eq!(read(&reserved_late, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn rbp_loaded_from_another_register_is_no_frame_pointer() {
        let code = [
            0x55, 0x48, 0x89, 0xE5, 0x48, 0x89, 0xFD, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(6));
    }

    #[test]
    fn a_pop_right_after_the_prologue_lowers_the_frame() {
        let popped = [0x53, 0x5B, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3];
        assert_eq!(read(&popped, 0x1000, Abi::SysV, no_probe), Ok(7));
        let probed = [
            0x50, 0xB8, 0x00, 0x10, 0x00, 0x00, 0xE8, 0xF5, 0x0F, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x58, 0x48, 0x8B, 0x84,
            0x24, 0x28, 0x10, 0x00, 0x00, 0xC3,
        ];
        assert_eq!(read(&probed, 0x1000, Abi::Win64, |at| at == 0x2000), Ok(5));
    }

    #[test]
    fn refuses_a_jump_while_the_frame_differs_from_the_body() {
        let code = [
            0x55, 0x48, 0x83, 0xEC, 0x20, 0x85, 0xC9, 0x74, 0x06, 0x48, 0x83, 0xC4, 0x20, 0xEB, 0x04, 0x48, 0x83, 0xC4,
            0x20, 0x48, 0x8B, 0x44, 0x24, 0x30, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownFrame(0x100D))
        );
    }

    #[test]
    fn refuses_a_jump_out_of_the_function() {
        let tail = [0x48, 0x89, 0xF8, 0xE9, 0x00, 0x10, 0x00, 0x00, 0xC3];
        assert_eq!(
            read(&tail, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1003,
                target: 0x2008
            })
        );
        let framed = [0x55, 0x48, 0x89, 0xE5, 0x5D, 0xE9, 0x00, 0x10, 0x00, 0x00];
        assert_eq!(
            read(&framed, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1005,
                target: 0x200A
            })
        );
        let conditional = [0x85, 0xFF, 0x0F, 0x84, 0x00, 0x10, 0x00, 0x00, 0xC3];
        assert_eq!(
            read(&conditional, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1002,
                target: 0x2008
            })
        );
    }

    #[test]
    fn a_read_in_the_windows_shadow_space_is_a_stack_argument_in_sysv() {
        let spill = entry_reading(&[0x48, 0x89, 0x4D, 0x28]);
        assert_eq!(read(&spill, 0x1000, Abi::Win64, no_probe), Ok(4));
        assert_eq!(read(&spill, 0x1000, Abi::SysV, no_probe), Ok(8));
    }
}
