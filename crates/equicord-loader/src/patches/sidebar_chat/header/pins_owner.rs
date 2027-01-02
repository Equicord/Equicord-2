use std::ops::ControlFlow;

use iced_x86::{Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use super::type_keys;
use crate::patches::locate::{functions_referencing, x86_code};
use crate::plugin_api::header_bar::locate_header_bar_render;
use crate::utils::flow::{self, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Addressing, Mem, Op, Reg, Target};

const MODEL: &[u8] = b"discord_desktop_workspace::nav::overlay_stack::OverlayModel";
pub(super) type Call = (usize, usize);

pub(super) struct Sites {
    pub(super) indicator: Call,
    pub(super) compare: Call,
    pub(super) insert: Call,
    pub(super) name_offset: usize,
    pub(super) serial_offset: usize,
    #[cfg(test)]
    evidence: Evidence,
}

#[cfg(test)]
struct Evidence {
    registry: Registry,
    registered_open: usize,
    install: usize,
    create: usize,
}

fn one<T>(mut found: Vec<T>) -> Option<T> {
    if found.len() == 1 { found.pop() } else { None }
}

fn body(image: &Image, entry: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(entry)?;
    (start == entry).then(|| x86_code(image, start, end))
}

fn direct(ins: &Instruction) -> Option<usize> {
    ins.is_call_near().then(|| ins.near_branch_target() as usize)
}

fn named_query(image: &Image, entry: usize) -> Option<Call> {
    let (start, end) = image.function_bounds(entry)?;
    let mut hits = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op
            && let Value::Address(name) = state.argument(1)
            && image.read(name, 4) == Some(b"pins".as_slice())
            && state.argument(2) == Value::Constant(4)
        {
            hits.push((ins.at, target));
        }
        ControlFlow::Continue(())
    });
    one(hits)
}

fn registered_open(image: &Image, getter: usize) -> Option<usize> {
    let adapter = x86_code(image, getter, getter.checked_add(8)?).into_iter().next()?;
    if !adapter.is_jmp_short_or_near() {
        return None;
    }
    let keys: Vec<_> = body(image, adapter.near_branch_target() as usize)?
        .iter()
        .filter(|ins| ins.is_jmp_short_or_near())
        .flat_map(|ins| type_keys(image, ins.near_branch_target() as usize))
        .collect();
    if keys.is_empty() {
        return None;
    }
    let renderers = functions_referencing(image, b"PINNED_MESSAGES");
    let mut found = Vec::new();
    for (start, end) in image.functions_at_column(b"discord-desktop-chat/src/lib.rs", 7) {
        flow::walk::<()>(image, start, end, |ins, state| {
            if let Op::Call(Target::Direct(register)) = ins.op
                && let (Value::Address(open), Value::Address(render), Value::Address(_)) =
                    (state.argument(1), state.argument(2), state.argument(3))
                && renderers.contains(&render)
                && type_keys(image, register).iter().any(|key| keys.contains(key))
            {
                found.push(open);
            }
            ControlFlow::Continue(())
        });
    }
    found.sort_unstable();
    found.dedup();
    one(found)
}

fn memory(ins: &Instruction, mnemonic: Mnemonic, base: Register, size: usize) -> bool {
    ins.mnemonic() == mnemonic
        && ins.memory_base() == base
        && ins.memory_index() == Register::None
        && ins.memory_size().size() == size
}

fn moves(ins: &Instruction, to: Register, from: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == to && ins.op1_register() == from
}

struct Registry {
    getter: usize,
    compare: Call,
    stride: usize,
    name: usize,
    #[cfg(test)]
    data: usize,
    #[cfg(test)]
    len: usize,
}

// The first comparison operand is a field in a native record. Verify the
// array stride, both operands and the match exit before making it hookable.
fn direct_registry(image: &Image, query: usize) -> Option<Registry> {
    let code = body(image, query)?;
    let mut found = Vec::new();
    for seq in code.windows(14) {
        let [
            call,
            len,
            _,
            _,
            data,
            mul,
            name,
            descriptor,
            record_arg,
            key_arg,
            equal,
            test,
            matches,
            advance,
        ] = seq
        else {
            continue;
        };
        let (Some(getter), Some(compare)) = (direct(call), direct(equal)) else {
            continue;
        };
        let record = data.op0_register();
        if !memory(len, Mnemonic::Mov, Register::RAX, 8)
            || !memory(data, Mnemonic::Mov, Register::RAX, 8)
            || mul.mnemonic() != Mnemonic::Imul
            || mul.op_count() != 3
            || mul.op1_register() != len.op0_register()
            || name.mnemonic() != Mnemonic::Add
            || name.op0_register() != record
            || !matches!(name.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64)
            || descriptor.mnemonic() != Mnemonic::Lea
            || descriptor.memory_base() != Register::RSP
            || descriptor.memory_index() != Register::None
            || !moves(record_arg, Register::RCX, record)
            || !moves(key_arg, Register::RDX, descriptor.op0_register())
            || test.mnemonic() != Mnemonic::Test
            || test.op0_register() != Register::AL
            || test.op1_register() != Register::AL
            || matches.mnemonic() != Mnemonic::Jne
            || advance.mnemonic() != Mnemonic::Add
            || advance.op0_register() != record
            || !matches!(advance.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64)
        {
            continue;
        }
        let stride = mul.immediate(2) as usize;
        let name = name.immediate(1) as usize;
        if advance.immediate(1) as usize != stride
            || name.checked_add(24).is_none_or(|end| end > stride)
            || matches.near_branch_target() <= advance.ip()
        {
            continue;
        }
        found.push(Registry {
            getter,
            compare: (equal.ip() as usize, compare),
            stride,
            name,
            #[cfg(test)]
            data: data.memory_displacement64() as usize,
            #[cfg(test)]
            len: len.memory_displacement64() as usize,
        });
    }
    let found = one(found)?;
    let (start, end) = image.function_bounds(query)?;
    let key = Mem {
        base: Some(Reg(2)),
        offset: 0,
        mode: Addressing::Offset,
    };
    flow::walk(image, start, end, |ins, state| {
        if ins.at == found.compare.0
            && matches!(state.argument(1), Value::Stack(_))
            && state.load(key, 0, 8) == Value::Argument(1)
            && state.load(key, 8, 8) == Value::Argument(2)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    Some(found)
}

fn writes(info: &mut InstructionInfoFactory, ins: &Instruction, register: Register) -> bool {
    info.info(ins).used_registers().iter().any(|used| {
        used.register().full_register() == register
            && matches!(
                used.access(),
                OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            )
    })
}

fn overlay_copy(image: &Image, entry: usize, size: usize) -> bool {
    let Some(code) = body(image, entry) else { return false };
    code.iter().any(|ins| {
        ins.is_ip_rel_memory_operand() && image.read(ins.ip_rel_memory_address() as usize, MODEL.len()) == Some(MODEL)
    }) && code.windows(4).any(|seq| {
        seq[0].mnemonic() == Mnemonic::Mov
            && seq[0].op0_register() == Register::R8D
            && seq[0].op1_kind() == OpKind::Immediate32
            && seq[0].immediate32() as usize == size
            && seq[1].op0_register() == Register::RCX
            && seq[2].op0_register() == Register::RDX
            && direct(&seq[3]).is_some()
    })
}

fn serial_offset(image: &Image, create: usize, size: usize) -> Option<((usize, usize), usize)> {
    let (start, end) = image.function_bounds(create)?;
    if start != create {
        return None;
    }
    let code = x86_code(image, start, end);
    let mut info = InstructionInfoFactory::new();
    let mut candidates = Vec::new();
    for (call, target) in code
        .iter()
        .enumerate()
        .filter_map(|(i, ins)| direct(ins).map(|target| (i, target)))
    {
        if !image.function_bounds(target).is_some_and(|(start, _)| start == target)
            || !overlay_copy(image, target, size)
        {
            continue;
        }
        let read_base = |seq: &[Instruction]| {
            seq.iter().rposition(|ins| {
                ins.mnemonic() == Mnemonic::Lea
                    && ins.op0_register() == Register::R8
                    && ins.memory_base() == Register::RBP
                    && ins.memory_index() == Register::None
            })
        };
        let Some(insert_base) = read_base(&code[..call]) else {
            continue;
        };
        if code[insert_base + 1..call]
            .iter()
            .any(|ins| writes(&mut info, ins, Register::R8))
            || !code[call + 1..]
                .iter()
                .find(|ins| ins.mnemonic() != Mnemonic::Nop)
                .is_some_and(|ins| {
                    ins.mnemonic() == Mnemonic::Xor
                        && ins.op0_register() == Register::EAX
                        && ins.op1_register() == Register::EAX
                })
        {
            continue;
        }
        let Some(write_base) = read_base(&code[..insert_base]) else {
            continue;
        };
        let serial_base = code[write_base].memory_displacement64() as i64;
        let record_base = code[insert_base].memory_displacement64() as i64;
        let Some(exchange) = code[..write_base]
            .iter()
            .rposition(|ins| ins.mnemonic() == Mnemonic::Xadd && ins.has_lock_prefix())
        else {
            continue;
        };
        let register = code[exchange].op1_register();
        if register != Register::RBX {
            continue;
        }
        for (index, ins) in code.iter().enumerate().take(insert_base).skip(write_base + 1) {
            if memory(ins, Mnemonic::Mov, Register::R8, 8)
                && ins.op0_kind() == OpKind::Memory
                && ins.op1_register() == register
                && let Ok(offset) = usize::try_from(serial_base + ins.memory_displacement64() as i64 - record_base)
                && offset.checked_add(8).is_some_and(|end| end <= size)
                && !code[exchange + 1..index]
                    .iter()
                    .any(|ins| writes(&mut info, ins, register))
            {
                candidates.push(((code[call].ip() as usize, target), offset));
            }
        }
    }
    one(candidates)
}

pub(super) fn locate(image: &Image, header: usize, provider: usize) -> Result<Sites, String> {
    if image.arm64 {
        return Err("Pins indicator requires the verified x64 call ABI".into());
    }
    let toolbar = locate_header_bar_render(image)?;
    let hosts = functions_referencing(image, b"tb-pins-host");
    let main = one(image
        .branches_of(toolbar, Callees::DIRECT)
        .into_iter()
        .filter_map(|(_, target)| hosts.contains(&target).then_some(target))
        .collect())
    .ok_or("main toolbar Pins host unavailable or ambiguous")?;
    let (site, query) = named_query(image, main).ok_or("main Pins query unavailable or ambiguous")?;
    if named_query(image, header).is_none_or(|(_, callee)| callee != query)
        || !body(image, main).is_some_and(|code| {
            code.windows(2).any(|seq| {
                (site..site + 0x80).contains(&(seq[0].ip() as usize))
                    && seq[0].mnemonic() == Mnemonic::Movzx
                    && seq[0].op0_register() == Register::EAX
                    && seq[0].op1_register() == Register::AL
                    && seq[1].mnemonic() == Mnemonic::Shl
                    && seq[1].op0_register() == Register::EAX
                    && seq[1].op1_kind() == OpKind::Immediate8
                    && seq[1].immediate8() == 8
            })
        })
    {
        return Err("Pins query result does not drive the verified main indicator".into());
    }
    let registry = direct_registry(image, query).ok_or("native named-record comparison unavailable or ambiguous")?;
    let open = registered_open(image, provider).ok_or("registered Pins opener unavailable or ambiguous")?;
    let code = body(image, open).ok_or("registered Pins opener body unavailable")?;
    let key = one(code
        .iter()
        .enumerate()
        .filter_map(|(index, ins)| {
            (ins.mnemonic() == Mnemonic::Lea
                && ins.op0_register() == Register::RDX
                && ins.is_ip_rel_memory_operand()
                && image.read(ins.ip_rel_memory_address() as usize, 4) == Some(b"pins".as_slice()))
            .then_some(index)
        })
        .collect())
    .ok_or("registered Pins popup name unavailable or ambiguous")?;
    let install = code[key + 1..]
        .iter()
        .filter_map(direct)
        .nth(1)
        .ok_or("Pins key constructor or named installer unavailable")?;
    let toggle_or_insert = one(body(image, install)
        .ok_or("named installer body unavailable")?
        .iter()
        .filter_map(direct)
        .collect())
    .ok_or("named installer call unavailable or ambiguous")?;
    let branches = body(image, toggle_or_insert).ok_or("named toggle or insert body unavailable")?;
    let targets: Vec<_> = branches.iter().filter_map(direct).collect();
    one(targets
        .iter()
        .filter(|&&toggle| {
            image.function_bounds(toggle).is_some_and(|(_, end)| {
                let inner = image.calls_in(toggle, end);
                inner.iter().any(|&(_, callee)| callee == registry.getter)
                    && inner.iter().any(|&(_, callee)| callee == registry.compare.1)
            })
        })
        .copied()
        .collect())
    .ok_or("native same-name toggle unavailable or ambiguous")?;
    let (_create, insert, serial_offset) = one(targets
        .into_iter()
        .filter_map(|create| {
            serial_offset(image, create, registry.stride).map(|(insert, serial)| (create, insert, serial))
        })
        .collect())
    .ok_or("typed serial insertion unavailable or ambiguous")?;
    if serial_offset < registry.name + 24 {
        return Err("popup serial overlaps the record name".into());
    }
    Ok(Sites {
        indicator: (site, query),
        compare: registry.compare,
        insert,
        name_offset: registry.name,
        serial_offset,
        #[cfg(test)]
        evidence: Evidence {
            registry,
            registered_open: open,
            install,
            create: _create,
        },
    })
}

#[test]
fn locates_pane_pins_popup_indicator_and_serial() {
    use crate::utils::pins::{Offset, Pins, Size};

    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (header, ..) = super::super::locate_rows(&image).unwrap();
    let pins = super::locate(&image, header).unwrap();
    let sites = locate(&image, header, pins.provider).unwrap();
    let evidence = sites.evidence;
    let mut witness = Pins::open(&image, "sidebar_pins_owner");
    witness.address("indicator_site", sites.indicator.0);
    witness.address("named_query", sites.indicator.1);
    witness.address("compare_site", sites.compare.0);
    witness.address("compare_target", sites.compare.1);
    witness.address("registry_getter", evidence.registry.getter);
    witness.pin("registry_data_offset", Offset(evidence.registry.data));
    witness.pin("registry_len_offset", Offset(evidence.registry.len));
    witness.pin("record_size", Size(evidence.registry.stride));
    witness.pin("record_name_offset", Offset(sites.name_offset));
    witness.address("registered_open", evidence.registered_open);
    witness.address("install", evidence.install);
    witness.address("create", evidence.create);
    witness.address("insert_site", sites.insert.0);
    witness.address("typed_insert", sites.insert.1);
    witness.pin("serial_offset", Offset(sites.serial_offset));
}
