// How many arguments an x86-64 function reads. The first ones come in registers (four on
// Windows x64, six in the System V ABI of Linux and macOS), so only a read of the caller's
// frame above the return address (and the Windows shadow space) shows a later one.

use std::cmp::Ordering;
use std::collections::HashSet;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, OpKind, Register};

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
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Arm64,
    NoFunction(usize),
    Unreadable,
    UnknownFrame(usize),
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

const PAGE: u64 = 0x1000;

#[derive(Clone, Copy)]
enum Probe {
    None,
    Page,
    Size(i64),
    Called(i64),
}

pub fn read(code: &[u8], start: usize, abi: Abi) -> Result<usize, Refusal> {
    let (registers, first_stack_argument) = (abi.registers(), abi.first_stack_argument());
    let targets: HashSet<u64> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .filter(|ins| matches!(ins.op0_kind(), OpKind::NearBranch64) && ins.mnemonic() != Mnemonic::Call)
        .map(|ins| ins.near_branch_target())
        .collect();
    let (mut frame, mut base, mut prologue, mut highest) = (0i64, None, true, registers);
    let (mut body, mut epilogue) = (0i64, false);
    let mut pushed_immediate = None;
    let mut probe = Probe::None;
    for ins in Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE) {
        let at = ins.ip() as usize;
        if ins.is_invalid() {
            return Err(Refusal::UnknownFrame(at));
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
            (frame, epilogue) = (body, false);
        }
        let immediate = |operand: OpKind| matches!(operand, OpKind::Immediate8to64 | OpKind::Immediate32to64);
        let target = (ins.op0_kind() == OpKind::Register).then(|| ins.op0_register());
        if prologue {
            let next = match (probe, ins.code()) {
                (Probe::Page, Code::Mov_rm64_imm32)
                    if ins.memory_base() == Register::RSP
                        && ins.memory_index() == Register::None
                        && ins.memory_displacement64() == 0
                        && ins.immediate(1) == 0 =>
                {
                    Some(Probe::None)
                }
                (_, Code::Mov_r32_imm32) if ins.op0_register() == Register::EAX => {
                    Some(Probe::Size(i64::from(ins.immediate32())))
                }
                (Probe::Size(size), Code::Call_rel32_64) => Some(Probe::Called(size)),
                (Probe::Called(size), Code::Sub_rm64_r64)
                    if target == Some(Register::RSP) && ins.op1_register() == Register::RAX =>
                {
                    frame += size;
                    Some(Probe::None)
                }
                _ => None,
            };
            if let Some(next) = next {
                probe = next;
                continue;
            }
            probe = match (ins.mnemonic(), target) {
                (Mnemonic::Sub, Some(Register::RSP)) if immediate(ins.op1_kind()) && ins.immediate(1) == PAGE => {
                    Probe::Page
                }
                _ => Probe::None,
            };
        }
        let mut pushed = 0;
        match (ins.mnemonic(), target) {
            (Mnemonic::Push, Some(_)) if prologue => frame += 8,
            (Mnemonic::Sub, Some(Register::RSP)) if prologue && immediate(ins.op1_kind()) => {
                frame += ins.immediate(1) as i64
            }
            (Mnemonic::Lea, Some(Register::RBP))
                if prologue && ins.memory_base() == Register::RSP && ins.memory_index() == Register::None =>
            {
                base = Some(frame - ins.memory_displacement64() as i64);
                (prologue, body) = (false, frame);
            }
            (Mnemonic::Mov, Some(Register::RBP)) if prologue && ins.op1_register() == Register::RSP => {
                base = Some(frame)
            }
            (Mnemonic::Pushfq | Mnemonic::Enter, _) => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Push, _) if prologue => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Push, None) if immediate(ins.op0_kind()) => pushed_immediate = Some(at),
            (Mnemonic::Push, _) => pushed = 8,
            (Mnemonic::Pop, Some(register)) if register != Register::RSP && !prologue => frame -= 8,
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
            (Mnemonic::Ret | Mnemonic::Jmp | Mnemonic::Ud2 | Mnemonic::Int3, _) if !prologue => {
                (frame, epilogue) = (body, false)
            }
            _ if ins.is_jcc_short_or_near() && !prologue && frame != body => return Err(Refusal::UnknownFrame(at)),
            _ if prologue => (prologue, body) = (false, frame),
            _ => {}
        }
        if frame < 0 {
            return Err(Refusal::UnknownFrame(at));
        }
        if (0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory) {
            let below = match ins.memory_base() {
                Register::RSP if epilogue => return Err(Refusal::UnknownFrame(at)),
                Register::RSP => Some(frame),
                Register::RBP => base,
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

pub fn check(code: &[u8], start: usize, forwarded: usize, abi: Abi) -> Result<(), Refusal> {
    compare(read(code, start, abi)?, forwarded, abi)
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
    )
}

#[cfg(test)]
mod tests {
    use super::{check, read, Abi, Refusal};

    const PROLOGUE: [u8; 11] = [0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20];
    const EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3];

    fn entry_reading(body: &[u8]) -> Vec<u8> {
        [&PROLOGUE[..], body, &EPILOGUE[..]].concat()
    }

    #[test]
    fn accepts_an_entry_reading_six_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64), Ok(6));
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64), Ok(()));
    }

    #[test]
    fn refuses_an_entry_reading_five_arguments() {
        let code = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64), Err(Refusal::Fewer(5)));
    }

    #[test]
    fn refuses_an_entry_reading_seven_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40, 0x48, 0x8B, 0x54, 0x24, 0x70]);
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64), Err(Refusal::More(7)));
    }

    #[test]
    fn a_pushed_immediate_popped_into_a_register_is_a_move() {
        let code = entry_reading(&[0x6A, 0x0B, 0x41, 0x58, 0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64), Ok(5));
        let kept = entry_reading(&[0x6A, 0x0B, 0x48, 0x8B, 0x44, 0x24, 0x68]);
        assert_eq!(read(&kept, 0x1000, Abi::Win64), Ok(5));
    }

    #[test]
    fn pushes_and_releases_in_the_body_move_the_stack_pointer() {
        let pushed = entry_reading(&[
            0x50, 0x48, 0x8B, 0x44, 0x24, 0x68, 0x48, 0x83, 0xC4, 0x08, 0x48, 0x8B, 0x44, 0x24, 0x60,
        ]);
        assert_eq!(read(&pushed, 0x1000, Abi::Win64), Ok(5));
        let reserved = entry_reading(&[0x48, 0x83, 0xEC, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x70]);
        assert_eq!(read(&reserved, 0x1000, Abi::Win64), Ok(5));
    }

    #[test]
    fn refuses_a_branch_while_arguments_are_pushed() {
        let code = entry_reading(&[0x6A, 0x01, 0x74, 0x00]);
        assert_eq!(
            read(&code, 0x1000, Abi::Win64),
            Err(Refusal::UnknownFrame(0x1000 + PROLOGUE.len()))
        );
        let pushed = entry_reading(&[0x50, 0x74, 0x00]);
        assert_eq!(
            read(&pushed, 0x1000, Abi::Win64),
            Err(Refusal::UnknownFrame(0x1000 + PROLOGUE.len() + 1))
        );
    }

    #[test]
    fn a_return_puts_the_body_frame_back() {
        let early = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x45, 0x40]);
        assert_eq!(read(&early, 0x1000, Abi::Win64), Ok(5));
        let early_rsp = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x44, 0x24, 0x60]);
        assert_eq!(read(&early_rsp, 0x1000, Abi::Win64), Ok(5));
    }

    #[test]
    fn a_register_only_entry_forwards_up_to_four() {
        let code = entry_reading(&[0x48, 0x8B, 0x45, 0x00]);
        assert_eq!(read(&code, 0x1000, Abi::Win64), Ok(4));
        assert_eq!(check(&code, 0x1000, 2, Abi::Win64), Ok(()));
        assert_eq!(check(&code, 0x1000, 4, Abi::Win64), Ok(()));
        assert_eq!(check(&code, 0x1000, 5, Abi::Win64), Err(Refusal::Fewer(4)));
        let five = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&five, 0x1000, 3, Abi::Win64), Err(Refusal::More(5)));
    }

    const SYSV_PROLOGUE: [u8; 9] = [0x55, 0x48, 0x89, 0xE5, 0x53, 0x48, 0x83, 0xEC, 0x18];
    const SYSV_EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x18, 0x5B, 0x5D, 0xC3];

    fn sysv_entry_reading(body: &[u8]) -> Vec<u8> {
        [&SYSV_PROLOGUE[..], body, &SYSV_EPILOGUE[..]].concat()
    }

    #[test]
    fn a_sysv_entry_reads_six_register_arguments_then_the_frame_above_rbp() {
        let registers = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x08, 0x48, 0x8B, 0x45, 0xF0]);
        assert_eq!(read(&registers, 0x1000, Abi::SysV), Ok(6));
        assert_eq!(check(&registers, 0x1000, 3, Abi::SysV), Ok(()));
        assert_eq!(check(&registers, 0x1000, 6, Abi::SysV), Ok(()));
        assert_eq!(check(&registers, 0x1000, 9, Abi::SysV), Err(Refusal::Fewer(6)));
        let seventh = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV), Ok(7));
        assert_eq!(check(&seventh, 0x1000, 6, Abi::SysV), Err(Refusal::More(7)));
        let ninth = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10, 0x48, 0x8B, 0x45, 0x20]);
        assert_eq!(check(&ninth, 0x1000, 9, Abi::SysV), Ok(()));
    }

    #[test]
    fn a_sysv_call_with_pushed_arguments_keeps_its_own_frame() {
        let call = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0x6A, 0x18, 0xFF, 0x74, 0x24, 0x08, 0xE8, 0, 0, 0, 0, 0x48, 0x83,
            0xC4, 0x18, 0x48, 0x8B, 0x44, 0x24, 0x28,
        ]);
        assert_eq!(read(&call, 0x1000, Abi::SysV), Ok(6));
        let seventh = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0xFF, 0x74, 0x24, 0x38, 0x48, 0x83, 0xC4, 0x08,
        ]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV), Ok(7));
    }

    #[test]
    fn a_frame_reserved_through_the_stack_probe_call_counts_its_size() {
        let code = [
            0x55, 0x41, 0x57, 0xB8, 0x28, 0x10, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x48, 0x8D,
            0x6C, 0x24, 0x20, 0x85, 0xC9, 0x74, 0x00, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::Win64), Ok(4));
    }

    #[test]
    fn a_frame_reserved_page_by_page_counts_every_page() {
        let code = [
            0x55, 0x48, 0x81, 0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81,
            0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81, 0xEC, 0x48, 0x08,
            0x00, 0x00, 0x48, 0x8B, 0x84, 0x24, 0x58, 0x28, 0x00, 0x00, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV), Ok(7));
    }

    #[test]
    fn refuses_a_frame_reserved_by_an_unknown_size() {
        assert_eq!(
            read(&[0x55, 0x48, 0x29, 0xC4, 0xC3], 0x1000, Abi::SysV),
            Err(Refusal::UnknownFrame(0x1001))
        );
        let uncalled = [0x55, 0xB8, 0x28, 0x10, 0x00, 0x00, 0x48, 0x29, 0xC4, 0xC3];
        assert_eq!(read(&uncalled, 0x1000, Abi::Win64), Err(Refusal::UnknownFrame(0x1006)));
    }

    #[test]
    fn a_read_in_the_windows_shadow_space_is_a_stack_argument_in_sysv() {
        let spill = entry_reading(&[0x48, 0x89, 0x4D, 0x28]);
        assert_eq!(read(&spill, 0x1000, Abi::Win64), Ok(4));
        assert_eq!(read(&spill, 0x1000, Abi::SysV), Ok(8));
    }
}
