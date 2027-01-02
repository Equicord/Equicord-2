//! Offline witness for the stock Go Live modal's source-bearing app button.
//! The fresh equality below is current modal selection, not a StreamKey check.

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::{direct, functions_referencing, mov, only, x86_body, x86_has_immediate};
use crate::utils::image::Image;
use crate::utils::pins::{Offset, Pins};

fn mem(ins: &Instruction, index: u32, reg: Register, displacement: u64) -> bool {
    ins.op_kind(index) == OpKind::Memory
        && ins.memory_base() == reg
        && ins.memory_index() == Register::None
        && ins.memory_displacement64() == displacement
}

fn store(ins: &Instruction, base: Register, displacement: u64, value: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov && mem(ins, 0, base, displacement) && ins.op1_register() == value
}

fn load(ins: &Instruction, value: Register, base: Register, displacement: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == value && mem(ins, 1, base, displacement)
}

fn literal(image: &Image, ins: &Instruction, name: &[u8]) -> bool {
    ins.mnemonic() == Mnemonic::Lea
        && ins.is_ip_rel_memory_operand()
        && image.read(ins.ip_rel_memory_address() as usize, name.len()) == Some(name)
}

fn owns_string(code: &[Instruction], capture: Register) -> bool {
    code.windows(2).any(|w| {
        w[0].mnemonic() == Mnemonic::Cmp
            && mem(&w[0], 0, capture, 0)
            && x86_has_immediate(&w[0], u64::MAX)
            && w[1].mnemonic() == Mnemonic::Je
    })
}

#[test]
fn locates_app_picker_final_button_and_owned_selection() {
    use Register::{EAX, EDX, R8, R8D, R9, RAX, RBP, RBX, RCX, RDX, RSI, RSP};

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let normal = functions_referencing(&image, b"go-live-stream");
    let native = functions_referencing(&image, b"go-live-native-select");
    let cta = functions_referencing(&image, b"GoLiveModal.GO_LIVE_MODAL_STREAM_CTA");
    let renderer = only(
        normal
            .intersection(&native)
            .copied()
            .filter(|at| cta.contains(at))
            .collect(),
        "stock picker renderer with normal and native button labels",
    );
    let (_, code) = x86_body(&image, renderer).unwrap();
    let (label_site, attach_site, attach, table) = only(
        code.iter()
            .enumerate()
            .filter_map(|(index, ins)| {
                if !literal(&image, ins, b"go-live-stream") {
                    return None;
                }
                code[index..].iter().take(45).find_map(|call| {
                    let attach = direct(call)?;
                    let (_, attach_code) = x86_body(&image, attach)?;
                    attach_code.windows(3).find_map(|w| {
                        (store(&w[0], RDX, 0x2e8, RAX)
                            && w[1].mnemonic() == Mnemonic::Lea
                            && w[1].op0_register() == RAX
                            && w[1].is_ip_rel_memory_operand()
                            && store(&w[2], RDX, 0x2f0, RAX))
                        .then_some((
                            ins.ip() as usize,
                            call.ip() as usize,
                            attach,
                            w[1].ip_rel_memory_address() as usize,
                        ))
                    })
                })
            })
            .collect(),
        "go-live-stream button and owned click slot",
    );

    assert_eq!(image.read_uint(table + 8, 8), Some(0x20));
    assert_eq!(image.read_uint(table + 16, 8), Some(8));
    let consume = image.read_uint(table + 24, 8).unwrap();
    let borrow = image.read_uint(table + 32, 8).unwrap();
    assert_eq!(image.read_uint(table + 40, 8), Some(borrow));
    let (_, borrowed) = x86_body(&image, borrow).unwrap();
    assert!(owns_string(&borrowed, RCX));
    let (clone, invoke, submit) = only(
        borrowed
            .windows(7)
            .filter_map(|w| {
                (load(&w[1], EDX, RBX, 0x18)
                    && load(&w[2], R8D, RBX, 0x1c)
                    && store(&w[3], RSP, 0x20, Register::RDI)
                    && mov(&w[4], RCX, Register::R14)
                    && mov(&w[5], R9, RSI))
                .then_some((direct(&w[0])?, w[6].ip() as usize, direct(&w[6])?))
            })
            .collect(),
        "borrowed click clones and forwards the selected String",
    );

    let (_, consumed) = x86_body(&image, consume).unwrap();
    assert!(owns_string(&consumed, RCX));
    let calls: Vec<_> = consumed
        .iter()
        .filter_map(|ins| Some((ins.ip() as usize, direct(ins)?)))
        .collect();
    let &[(.., cloned), (consume_site, submitted), (_, drop), ..] = calls.as_slice() else {
        panic!("owning click must clone, submit, and destroy the capture");
    };
    assert_eq!(cloned, clone);
    assert_eq!(submitted, submit);
    assert_ne!(drop, clone);
    assert_ne!(drop, submit);

    let (_, submit_code) = x86_body(&image, submit).unwrap();
    let (lookup, compare_site, compare) = only(
        submit_code
            .windows(20)
            .filter_map(|w| {
                (w[2].mnemonic() == Mnemonic::Test
                    && w[2].op0_register() == RAX
                    && w[3].mnemonic() == Mnemonic::Je
                    && load(&w[4], RSI, RAX, 0xe0)
                    && load(&w[11], RDX, RBP, 0x358)
                    && w[13].mnemonic() == Mnemonic::Cmp
                    && x86_has_immediate(&w[13], u64::MAX)
                    && w[15].mnemonic() == Mnemonic::Cmp
                    && x86_has_immediate(&w[15], u64::MAX))
                .then_some((direct(&w[0])?, w[19].near_branch_target() as usize))
                .and_then(|(lookup, mismatch)| {
                    let equal = w[19].next_ip();
                    let bytes = submit_code.iter().position(|ins| ins.ip() == equal)?;
                    let tail = submit_code.get(bytes..bytes + 5)?;
                    (w[19].mnemonic() == Mnemonic::Jne
                        && load(&w[17], R8, RSI, 0x20)
                        && w[18].mnemonic() == Mnemonic::Cmp
                        && w[18].op0_register() == R8
                        && mem(&w[18], 1, RDX, 0x10)
                        && load(&tail[0], RDX, RDX, 8)
                        && load(&tail[1], RCX, RSI, 0x18)
                        && tail[3].mnemonic() == Mnemonic::Test
                        && tail[3].op0_register() == EAX
                        && tail[4].mnemonic() == Mnemonic::Jne
                        && tail[4].near_branch_target() as usize == mismatch)
                        .then_some((lookup, tail[2].ip() as usize, direct(&tail[2])?))
                })
            })
            .collect(),
        "fresh modal selection compares length and bytes",
    );

    // The runtime locator observes exactly these two submissions.
    let runtime = super::super::super::submit::locate(&image).unwrap();
    assert_eq!((runtime.target, runtime.sites), (submit, [invoke, consume_site]));

    let mut pins = Pins::open(&image, "voice_app_picker");
    for (name, at) in [
        ("attach", attach),
        ("attach_site", attach_site),
        ("borrowed", borrow),
        ("clone", clone),
        ("compare", compare),
        ("compare_site", compare_site),
        ("consume", consume),
        ("consume_site", consume_site),
        ("drop", drop),
        ("invoke", invoke),
        ("label_site", label_site),
        ("modal_lookup", lookup),
        ("renderer", renderer),
        ("submit", submit),
        ("table", table),
    ] {
        pins.address(name, at);
    }
    pins.pin("button_capture_offset", Offset(0x2e8));
    pins.pin("button_vtable_offset", Offset(0x2f0));
}
