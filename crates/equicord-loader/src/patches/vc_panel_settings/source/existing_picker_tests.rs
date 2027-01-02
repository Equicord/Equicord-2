//! Offline witness for the stock existing-capture picker event. The sink
//! identifies the account, and the event carries no stream identity.

use Register::{AL, ECX, R8, R8D, R9, R10, RAX, RBP, RBX, RCX, RDI, RDX, RSI};
use iced_x86::{Instruction, MemorySize, Mnemonic, OpKind, Register};

use super::{direct, engine_wrapper, immediate_to_memory, mov, only};
use crate::patches::locate::{caller_functions, x86_body, x86_code, x86_has_immediate};
use crate::utils::image::{Callees, Image};
use crate::utils::pins::{Id, Offset, Pins, Size};

fn imm(ins: &Instruction, register: Register, value: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == register && x86_has_immediate(ins, value)
}

fn rip_lea(ins: &Instruction, register: Register) -> Option<usize> {
    (ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == register && ins.is_ip_rel_memory_operand())
        .then(|| ins.ip_rel_memory_address() as usize)
}

fn memory(ins: &Instruction, op: u32, base: Register, offset: u64) -> bool {
    ins.op_kind(op) == OpKind::Memory
        && ins.memory_base() == base
        && ins.memory_index() == Register::None
        && ins.memory_displacement64() == offset
}

fn load(ins: &Instruction, to: Register, base: Register, offset: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == to && memory(ins, 1, base, offset)
}

fn lea(ins: &Instruction, to: Register, base: Register, offset: u64) -> bool {
    ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == to && memory(ins, 1, base, offset)
}

fn guard_target(ins: &Instruction) -> Option<usize> {
    (ins.mnemonic() == Mnemonic::Call && ins.is_ip_rel_memory_operand()).then(|| ins.ip_rel_memory_address() as usize)
}

fn label(image: &Image, ins: &Instruction, register: Register, name: &[u8]) -> bool {
    rip_lea(ins, register).and_then(|at| image.read(at, name.len())) == Some(name)
}

fn presentation(image: &Image, picker: usize) -> (usize, usize, usize, usize) {
    let [_, _, change, ..] = image.callees(picker, Callees::CALLS)[..] else {
        panic!("stock Change Source call chain changed");
    };
    let (_, code) = x86_body(image, change).unwrap();
    let present = only(
        code.windows(8)
            .filter_map(|w| {
                (w[0].mnemonic() == Mnemonic::Test
                    && w[0].op0_register() == AL
                    && w[0].op1_register() == AL
                    && w[1].mnemonic() == Mnemonic::Je
                    && w[1].near_branch_target() == w[4].ip()
                    && w[3].mnemonic() == Mnemonic::Jmp
                    && w[3].near_branch_target() > w[7].ip()
                    && label(image, &w[4], RDX, b"window")
                    && imm(&w[5], R8D, 6)
                    && mov(&w[6], RCX, RSI))
                .then_some(direct(&w[7])?)
            })
            .collect(),
        "Change Source window presentation",
    );
    let (_, code) = x86_body(image, present).unwrap();
    let (site, handle, guard) = only(
        code.windows(12)
            .filter_map(|w| {
                (w[1].mnemonic() == Mnemonic::Nop
                    && w[2].mnemonic() == Mnemonic::Test
                    && load(&w[7], R10, RDX, 0x178)
                    && mov(&w[8], RCX, RAX)
                    && mov(&w[9], RDX, R9)
                    && mov(&w[10], RAX, R10))
                .then_some((w[11].ip() as usize, direct(&w[0])?, guard_target(&w[11])?))
            })
            .collect(),
        "engine handle and present_capture_picker slot",
    );
    (present, site, handle, guard)
}

fn registration(image: &Image, engine_handle: usize, guard: usize) -> (usize, usize, usize, usize) {
    let wrapper = engine_wrapper(image, b"the engine library's set_capture_picker_event_sink panicked: ");
    let present = engine_wrapper(image, b"the engine library's present_capture_picker panicked: ");
    assert!(
        image
            .pointer_refs(wrapper)
            .iter()
            .any(|at| image.read_uint(at + 8, 8) == Some(present))
    );

    let mut candidates = Vec::new();
    for register in caller_functions(image, engine_handle) {
        let Some((_, code)) = x86_body(image, register) else {
            continue;
        };
        candidates.extend(code.windows(7).filter_map(|w| {
            let vtable = rip_lea(&w[2], R8)?;
            let consume = image.read_uint(vtable + 24, 8)?;
            let sink = image.read_uint(vtable + 32, 8)?;
            (load(&w[0], R9, RBX, 0x170)
                && mov(&w[3], RCX, RDI)
                && mov(&w[4], RDX, RAX)
                && mov(&w[5], RAX, R9)
                && guard_target(&w[6]) == Some(guard)
                && image.read_uint(vtable + 8, 8) == Some(8)
                && image.read_uint(vtable + 16, 8) == Some(8)
                && image.read_uint(vtable + 40, 8) == Some(sink)
                && image.callees(consume, Callees::CALLS).first() == Some(&sink))
            .then_some((register, w[6].ip() as usize, vtable, sink))
        }));
    }
    only(candidates, "stock capture picker event sink registration")
}

fn formatter(image: &Image, existing: u64, source: u64) -> usize {
    let names = b"Updated existing content source_id";
    let mut candidates = Vec::new();
    for site in image.find(names).into_iter().flat_map(|at| image.lea_refs(at)) {
        let Some(((start, _), code)) = x86_body(image, site) else {
            continue;
        };
        candidates.extend(code.windows(13).filter_map(|w| {
            let optional = rip_lea(&w[4], RDX)?;
            let content = rip_lea(&w[7], RDX)?;
            let boolean = rip_lea(&w[10], RCX)?;
            (lea(&w[0], R9, RCX, existing)
                && lea(&w[1], RDX, RCX, source)
                && w[3].mnemonic() == Mnemonic::Mov
                && w[3].op1_register() == RDX
                && w[9].mnemonic() == Mnemonic::Mov
                && w[9].op1_register() == RCX
                && w[12].ip() as usize == site
                && label(image, &w[12], RDX, names)
                && image.read_uint(boolean + 8, 8) == Some(1)
                && image.read_uint(content + 8, 8) == Some(source as usize)
                && image.read_uint(optional + 8, 8) == Some(8))
            .then_some(start)
        }));
    }
    only(
        candidates,
        "Updated formatter with named existing, content and source_id fields",
    )
}

fn option_layout(image: &Image, extract: usize) -> (u64, u64, u64, u64) {
    // The extractor is a leaf without unwind bounds. Require the first
    // return to follow the shared reject target and the borrowed slice reads.
    let code = x86_code(image, extract, extract + 0x60);
    let [
        _,
        tag,
        _,
        limit,
        cmp,
        other,
        existing,
        skip_existing,
        source,
        none,
        ptr,
        len,
        ..,
    ] = code[..]
    else {
        panic!("capture picker source extractor missing");
    };
    let existing_offset = existing.memory_displacement64();
    let source_offset = source.memory_displacement64();
    let ptr_offset = ptr.memory_displacement64();
    let len_offset = len.memory_displacement64();
    assert!(
        load(&tag, R8, RDX, 0)
            && imm(&limit, R9, 0x8000000000000002)
            && cmp.mnemonic() == Mnemonic::Cmp
            && cmp.op0_register() == R8
            && cmp.op1_register() == R9
            && other.mnemonic() == Mnemonic::Jl
            && existing.mnemonic() == Mnemonic::Cmp
            && memory(&existing, 0, RDX, existing_offset)
            && existing.memory_size() == MemorySize::UInt8
            && x86_has_immediate(&existing, 0)
            && skip_existing.mnemonic() == Mnemonic::Jne
            && source.mnemonic() == Mnemonic::Cmp
            && memory(&source, 0, RDX, source_offset)
            && source.memory_size() == MemorySize::UInt64
            && x86_has_immediate(&source, u64::MAX)
            && none.mnemonic() == Mnemonic::Je
            && other.near_branch_target() == skip_existing.near_branch_target()
            && other.near_branch_target() == none.near_branch_target()
            && load(&ptr, RCX, RDX, source_offset + 8)
            && load(&len, R9, RDX, source_offset + 16)
            && existing_offset == source_offset + 24
            && code.iter().take_while(|i| i.mnemonic() != Mnemonic::Ret).any(|i| {
                i.ip() == none.near_branch_target()
                    && i.mnemonic() == Mnemonic::Mov
                    && memory(i, 0, RAX, 0)
                    && i.op1_register() == RCX
            }),
        "Go Live must extract an optional source_id only from Updated with existing=false"
    );
    (existing_offset, source_offset, ptr_offset, len_offset)
}

#[test]
fn locates_existing_capture_picker_event_and_go_live_exclusion() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::super::locate(&image).unwrap();
    let (present, present_site, engine_handle, guard) = presentation(&image, picker.handler);
    let (register, register_site, vtable, sink) = registration(&image, engine_handle, guard);
    let (_, code) = x86_body(&image, sink).unwrap();
    let (record_site, record) = only(
        code.windows(4)
            .filter_map(|w| {
                (w[0].mnemonic() == Mnemonic::Add
                    && w[0].op0_register() == RSI
                    && x86_has_immediate(&w[0], 0x7890)
                    && mov(&w[1], RCX, RSI)
                    && load(&w[2], RDX, RBP, 0xc8))
                .then_some((w[3].ip() as usize, direct(&w[3])?))
            })
            .collect(),
        "picker record borrows the received event",
    );
    let (extract_site, extract) = only(
        code.windows(3)
            .filter_map(|w| {
                (lea(&w[0], RCX, RBP, 0x90) && load(&w[1], RDX, RBP, 0xc8))
                    .then_some((w[2].ip() as usize, direct(&w[2])?))
            })
            .collect(),
        "Go Live extractor borrows that same event",
    );
    let (existing, source, ptr, len) = option_layout(&image, extract);
    let formatter = formatter(&image, existing, source);
    let (dispatch_site, dispatch) = only(
        code.windows(10)
            .filter_map(|w| {
                (imm(&w[0], ECX, 13)
                    && mov(&w[1], RDI, RAX)
                    && w[2].mnemonic() == Mnemonic::Movsq
                    && w[2].has_rep_prefix()
                    && immediate_to_memory(&w[3], RAX, (-8i64) as u64, 0x27)
                    && immediate_to_memory(&w[4], RAX, (-16i64) as u64, 8)
                    && lea(&w[7], RCX, RBP, 0xd0)
                    && lea(&w[8], RDX, RBP, (-80i64) as u64))
                .then_some((w[9].ip() as usize, direct(&w[9])?))
            })
            .collect(),
        "full owned picker event delivery",
    );
    assert!((existing as usize) < 0x68);

    let mut pins = Pins::open(&image, "voice_existing_picker");
    for (name, address) in [
        ("dispatch", dispatch),
        ("dispatch_site", dispatch_site),
        ("extract", extract),
        ("extract_site", extract_site),
        ("formatter", formatter),
        ("present", present),
        ("present_site", present_site),
        ("record", record),
        ("record_site", record_site),
        ("register", register),
        ("register_site", register_site),
        ("sink", sink),
        ("vtable", vtable),
    ] {
        pins.address(name, address);
    }
    for (name, offset) in [
        ("existing_offset", existing),
        ("source_offset", source),
        ("source_len_offset", len),
        ("source_ptr_offset", ptr),
    ] {
        pins.pin(name, Offset(offset as usize));
    }
    pins.pin("event_size", Size(0x68));
    pins.pin("subtype_id", Id(0x27));
}
