//! Offline proof for the owned AudioDeviceMenu submenu. The report can be
//! cached and the submenu can outlive its originating account's render.

pub(super) mod action;

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::{addresses, store};
use crate::patches::locate::{x86_body, x86_entry, x86_has_immediate};
use crate::utils::image::{Callees, Image};

pub(super) fn unique<T>(mut candidates: impl Iterator<Item = T>) -> Option<T> {
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

fn named(image: &Image, function: usize, name: &[u8]) -> bool {
    let Some((_, code)) = x86_body(image, function) else {
        return false;
    };
    addresses(&code).any(|at| image.read(at, name.len()) == Some(name))
}

pub(super) fn load(i: &Instruction, base: Register, offset: u64) -> bool {
    i.op1_kind() == OpKind::Memory && i.memory_base() == base && i.memory_displacement64() == offset
}

fn stride(code: &[Instruction], bytes: u64) -> bool {
    code.iter()
        .any(|i| i.mnemonic() == Mnemonic::Imul && x86_has_immediate(i, bytes))
}

fn callbacks(image: &Image, function: usize, size: usize) -> Vec<(usize, usize)> {
    let Some((_, code)) = x86_body(image, function) else {
        return Vec::new();
    };
    addresses(&code)
        .filter_map(|table| {
            if image.read_uint(table + 8, 8)? != size || image.read_uint(table + 16, 8)? != 8 {
                return None;
            }
            let drop = image.read_uint(table, 8)?;
            let borrow = image.read_uint(table + 32, 8)?;
            (image.function_start(drop) == Some(drop) && image.function_start(borrow) == Some(borrow))
                .then_some((drop, borrow))
        })
        .collect()
}

fn submenu(image: &Image, builder: usize) -> Option<()> {
    let (drop, borrow) = unique(callbacks(image, builder, 48).into_iter())?;
    let (_, read) = x86_body(image, borrow)?;
    // The borrowed callback walks the vector and forwards the device kind.
    if !stride(&read, 112)
        || ![8, 16, 40]
            .into_iter()
            .all(|off| read.iter().any(|i| load(i, Register::RDX, off)))
    {
        return None;
    }
    let release = unique(image.callees(drop, Callees::CALLS).into_iter())?;
    let (_, code) = x86_body(image, release)?;
    code.iter()
        .any(|i| i.mnemonic() == Mnemonic::Add && x86_has_immediate(i, 112))
        .then_some(())
}

fn allocation(image: &Image, target: usize) -> bool {
    let Some((_, code)) = x86_body(image, target) else {
        return false;
    };
    // Three 16-byte moves take the owned capture. The returned allocation
    // contains two reference counts before the 48-byte payload.
    [0, 16, 32].into_iter().all(|off| {
        code.iter()
            .any(|i| i.mnemonic() == Mnemonic::Movups && load(i, Register::RCX, off))
    }) && [0, 16, 32, 48].into_iter().all(|off| {
        code.iter()
            .any(|i| i.mnemonic() == Mnemonic::Movups && store(i, Register::RAX, off))
    }) && code
        .iter()
        .any(|i| i.op0_register() == Register::ECX && x86_has_immediate(i, 64))
        && code
            .iter()
            .any(|i| i.op0_register() == Register::EDX && x86_has_immediate(i, 8))
}

fn constructor(image: &Image, builder: usize) -> Option<(usize, usize)> {
    submenu(image, builder)?;
    let (_, code) = x86_body(image, builder)?;
    let saved = unique(code.iter().filter(|i| {
        i.mnemonic() == Mnemonic::Mov
            && i.op0_kind() == OpKind::Memory
            && i.memory_base() == Register::RBP
            && i.op1_register() == Register::R8
    }))?;
    // Follow the saved third argument into the one-argument allocation call.
    let call = unique(code.windows(2).filter_map(|pair| {
        let [arg, call] = pair else { return None };
        (arg.ip() > saved.ip()
            && arg.mnemonic() == Mnemonic::Mov
            && arg.op0_register() == Register::RCX
            && load(arg, Register::RBP, saved.memory_displacement64())
            && call.is_call_near())
        .then_some(call)
    }))?;
    let target = call.near_branch_target() as usize;
    if !allocation(image, target) {
        return None;
    }
    Some((call.ip() as usize, x86_entry(image, target, 1).ok()?))
}

pub(super) fn menu_items(image: &Image, open: usize) -> Option<(usize, usize)> {
    let calls = |at| image.callees(at, Callees::CALLS).into_iter();
    let host = unique(calls(open).filter(|&f| named(image, f, b"discord_desktop_kit::fn_view::FnView")))?;
    let render = unique(
        calls(host)
            .flat_map(|f| callbacks(image, f, 192))
            .flat_map(|(_, borrow)| calls(borrow))
            .filter(|&f| named(image, f, b"AudioDeviceMenu")),
    )?;
    // Input and output both construct the same submenu from the shared report.
    unique(calls(render).filter_map(|menu| {
        let targets: Vec<_> = calls(menu)
            .filter(|&f| named(image, f, b"useDeviceMenuItems"))
            .collect();
        let [input, output] = targets.as_slice() else {
            return None;
        };
        (input == output).then_some((menu, *input))
    }))
}

fn locate(image: &Image, open: usize) -> Option<(usize, usize)> {
    let (_, items) = menu_items(image, open)?;
    let (_, code) = x86_body(image, items)?;
    if !stride(&code, 104)
        || ![16, 24, 32, 40]
            .into_iter()
            .all(|off| code.iter().any(|i| store(i, Register::R8, off)))
    {
        return None;
    }
    unique(
        image
            .callees(items, Callees::CALLS)
            .into_iter()
            .filter_map(|builder| constructor(image, builder)),
    )
}

#[test]
fn refuses_missing_and_ambiguous_row_constructors() {
    assert_eq!(unique(std::iter::empty::<usize>()), None);
    assert_eq!(unique([1, 2].into_iter()), None);
    assert_eq!(unique([1, 1].into_iter()), None);
}

#[test]
fn locates_owned_device_submenu_constructor() {
    use crate::utils::pins::Pins;

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::locate(&image).unwrap();
    let (site, target) = locate(&image, picker.open).expect("unique owned audio device submenu constructor");
    assert!(locate(&image, picker.anchor).is_none());
    assert_eq!(image.function_start(target), Some(target));
    let mut pins = Pins::open(&image, "voice_device_rows");
    pins.address("call", site);
    pins.address("constructor", target);
}
