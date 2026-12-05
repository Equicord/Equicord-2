// How many arguments a Windows x64 function reads. The first four come in registers, so
// only a read above the shadow space shows a fifth or later one.

use std::cmp::Ordering;

use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use crate::utils::image::Image;

const REGISTERS: usize = 4;
const FIRST_STACK_ARGUMENT: i64 = 0x28;

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    NoFunction(usize),
    Unreadable,
    UnknownFrame(usize),
    Fewer(usize),
    More(usize),
}

impl Refusal {
    pub fn describe(&self, what: &str, forwarded: usize) -> String {
        match self {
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

#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    Forwarded,
    OtherAbi,
}

pub fn read(code: &[u8], start: usize) -> Result<usize, Refusal> {
    let (mut frame, mut base, mut prologue, mut highest) = (0i64, None, true, REGISTERS);
    let mut pushed_immediate = None;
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
            return Err(Refusal::UnknownFrame(push));
        }
        let immediate = |operand: OpKind| matches!(operand, OpKind::Immediate8to64 | OpKind::Immediate32to64);
        let target = (ins.op0_kind() == OpKind::Register).then(|| ins.op0_register());
        match (ins.mnemonic(), target) {
            (Mnemonic::Push, Some(_)) if prologue => frame += 8,
            (Mnemonic::Push, None) if !prologue && immediate(ins.op0_kind()) => pushed_immediate = Some(at),
            (Mnemonic::Sub, Some(Register::RSP)) if prologue && immediate(ins.op1_kind()) => {
                frame += ins.immediate(1) as i64
            }
            (Mnemonic::Lea, Some(Register::RBP))
                if prologue && ins.memory_base() == Register::RSP && ins.memory_index() == Register::None =>
            {
                base = Some(frame - ins.memory_displacement64() as i64);
                prologue = false;
            }
            (Mnemonic::Mov, Some(Register::RBP)) if prologue && ins.op1_register() == Register::RSP => {
                base = Some(frame);
                prologue = false;
            }
            (Mnemonic::Push | Mnemonic::Pushfq | Mnemonic::Enter, _) => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Add | Mnemonic::Lea | Mnemonic::Pop, Some(Register::RSP)) => prologue = false,
            (_, Some(Register::RSP)) => return Err(Refusal::UnknownFrame(at)),
            _ => prologue = false,
        }
        if !(0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory) {
            continue;
        }
        let below = match ins.memory_base() {
            Register::RSP => Some(frame),
            Register::RBP => base,
            _ => None,
        };
        let Some(below) = below else {
            continue;
        };
        if ins.memory_index() != Register::None {
            return Err(Refusal::UnknownFrame(at));
        }
        let top = ins.memory_displacement64() as i64 - below + ins.memory_size().size().max(1) as i64 - 1;
        if top >= FIRST_STACK_ARGUMENT {
            highest = highest.max(REGISTERS + 1 + ((top - FIRST_STACK_ARGUMENT) / 8) as usize);
        }
    }
    Ok(highest)
}

fn compare(found: usize, forwarded: usize) -> Result<(), Refusal> {
    match found.cmp(&forwarded.max(REGISTERS)) {
        Ordering::Equal => Ok(()),
        Ordering::Less => Err(Refusal::Fewer(found)),
        Ordering::Greater => Err(Refusal::More(found)),
    }
}

pub fn check(code: &[u8], start: usize, forwarded: usize) -> Result<(), Refusal> {
    compare(read(code, start)?, forwarded)
}

// Up to four forwarded arguments this only proves the target reads no stack argument.
pub fn forwards(image: &Image, target: usize, forwarded: usize) -> Result<Checked, Refusal> {
    if image.read(image.base, 2) != Some(&b"MZ"[..]) {
        return Ok(Checked::OtherAbi);
    }
    let (start, end) = image
        .function_bounds(target)
        .filter(|&(start, _)| start == target)
        .ok_or(Refusal::NoFunction(target))?;
    check(
        image.read(start, end - start).ok_or(Refusal::Unreadable)?,
        start,
        forwarded,
    )?;
    Ok(Checked::Forwarded)
}

#[cfg(test)]
mod tests {
    use super::{check, read, Refusal};

    const PROLOGUE: [u8; 11] = [0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20];
    const EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3];

    fn entry_reading(body: &[u8]) -> Vec<u8> {
        [&PROLOGUE[..], body, &EPILOGUE[..]].concat()
    }

    #[test]
    fn accepts_an_entry_reading_six_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40]);
        assert_eq!(read(&code, 0x1000), Ok(6));
        assert_eq!(check(&code, 0x1000, 6), Ok(()));
    }

    #[test]
    fn refuses_an_entry_reading_five_arguments() {
        let code = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&code, 0x1000, 6), Err(Refusal::Fewer(5)));
    }

    #[test]
    fn refuses_an_entry_reading_seven_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40, 0x48, 0x8B, 0x54, 0x24, 0x70]);
        assert_eq!(check(&code, 0x1000, 6), Err(Refusal::More(7)));
    }

    #[test]
    fn a_pushed_immediate_popped_into_a_register_is_a_move() {
        let code = entry_reading(&[0x6A, 0x0B, 0x41, 0x58, 0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(read(&code, 0x1000), Ok(5));
        let kept = entry_reading(&[0x6A, 0x0B, 0x90, 0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(read(&kept, 0x1000), Err(Refusal::UnknownFrame(0x1000 + PROLOGUE.len())));
    }

    #[test]
    fn a_register_only_entry_forwards_up_to_four() {
        let code = entry_reading(&[0x48, 0x8B, 0x45, 0x00]);
        assert_eq!(read(&code, 0x1000), Ok(4));
        assert_eq!(check(&code, 0x1000, 2), Ok(()));
        assert_eq!(check(&code, 0x1000, 4), Ok(()));
        assert_eq!(check(&code, 0x1000, 5), Err(Refusal::Fewer(4)));
        let five = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(check(&five, 0x1000, 3), Err(Refusal::More(5)));
    }
}
