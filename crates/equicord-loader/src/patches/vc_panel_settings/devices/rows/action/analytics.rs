//! The optional analytics slices are copied through the account-owned task.
//! With both pointers null, the native poll skips analytics and still selects.
use super::{load, moved, store, unique};
use crate::patches::locate::{x86_body, x86_has_immediate};
use crate::utils::image::Image;
#[cfg(test)]
use crate::utils::pins::Pins;
use iced_x86::{Instruction, Mnemonic, Register};

fn call(i: &Instruction) -> Option<usize> {
    i.is_call_near().then_some(i.near_branch_target() as usize)
}

fn address(i: &Instruction, out: Register, base: Register, offset: u64) -> bool {
    i.mnemonic() == Mnemonic::Lea && i.op0_register() == out && load(i, base, offset)
}

fn read(i: &Instruction, out: Register, base: Register, offset: u64) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == out && load(i, base, offset)
}

fn pair_load(i: &Instruction, out: Register, base: Register, offset: u64) -> bool {
    matches!(i.mnemonic(), Mnemonic::Movaps | Mnemonic::Movups) && i.op0_register() == out && load(i, base, offset)
}

fn pair_store(i: &Instruction, base: Register, offset: u64, from: Register) -> bool {
    matches!(i.mnemonic(), Mnemonic::Movaps | Mnemonic::Movups) && store(i, base, offset) && i.op1_register() == from
}

fn test(i: &Instruction, reg: Register) -> bool {
    i.mnemonic() == Mnemonic::Test && i.op0_register() == reg && i.op1_register() == reg
}

fn nullable(i: &Instruction, reg: Register, branch: &Instruction) -> Option<usize> {
    (test(i, reg) && branch.mnemonic() == Mnemonic::Je).then_some(branch.near_branch_target() as usize)
}

fn capture(choose: &[Instruction], image: &Image) -> Option<usize> {
    use Register::{R9, R12, R13, R14, RBP, RCX, RDX, RSP, XMM0, XMM1};
    if !choose.iter().any(|i| moved(i, R13, R9)) {
        return None;
    }
    unique(choose.windows(18).filter_map(|part| {
        let [
            lo,
            hi,
            low,
            high,
            _,
            _,
            _,
            _,
            _,
            _,
            opts,
            pass,
            _,
            _,
            name,
            account,
            app,
            send,
        ] = part
        else {
            return None;
        };
        (pair_load(lo, XMM0, R13, 0)
            && pair_load(hi, XMM1, R13, 16)
            && pair_store(low, RBP, 0x138, XMM0)
            && pair_store(high, RBP, 0x148, XMM1)
            && address(opts, RDX, RBP, 0x120)
            && store(pass, RSP, 0x30)
            && pass.op1_register() == RDX
            && name.mnemonic() == Mnemonic::Lea
            && name.op0_register() == R9
            && name.is_ip_rel_memory_operand()
            && image
                .read(name.ip_rel_memory_address() as usize, 12)
                .is_some_and(|text| text == b"voice device")
            && moved(account, RDX, R12)
            && moved(app, Register::R8, R14)
            && choose[..choose.iter().position(|i| i.ip() == lo.ip())?]
                .iter()
                .any(|i| read(i, R13, RBP, 0x2f8))
            && choose.iter().any(|i| store(i, RBP, 0x2f8) && i.op1_register() == R13)
            && choose.iter().filter(|i| i.memory_base() == R13).count() == 2
            && choose.iter().any(|i| address(i, RCX, RBP, 0x120)))
        .then_some(call(send)?)
    }))
}

fn spawn_account_task(body: &[Instruction]) -> Option<usize> {
    use Register::{R8, R9, R12, R13, RAX, RBP, RBX, RCX, RDX, RSP, XMM0, XMM1, XMM2, XMM3};
    let copied = unique(body.windows(10).filter_map(|part| {
        let [argument, a, b, c, d, out, dd, cc, bb, aa] = part else {
            return None;
        };
        (read(argument, RAX, RBP, 0x7f0)
            && pair_load(a, XMM0, RAX, 0)
            && pair_load(b, XMM1, RAX, 16)
            && pair_load(c, XMM2, RAX, 32)
            && pair_load(d, XMM3, RAX, 48)
            && address(out, RAX, RBP, 0x280)
            && pair_store(dd, RAX, 48, XMM3)
            && pair_store(cc, RAX, 32, XMM2)
            && pair_store(bb, RAX, 16, XMM1)
            && pair_store(aa, RAX, 0, XMM0))
        .then_some(aa.ip())
    }))?;
    unique(body.windows(6).filter_map(|part| {
        let [capture, out, first, second, app, send] = part else {
            return None;
        };
        (capture.ip() > copied
            && store(capture, RSP, 32)
            && capture.op1_register() == RAX
            && address(out, RCX, RBP, 0x6b8)
            && moved(first, RDX, R12)
            && moved(second, R8, R13)
            && moved(app, R9, RBX))
        .then_some(call(send)?)
    }))
}

fn task_slots(image: &Image, task: &[Instruction], resolver: usize) -> Option<(usize, usize)> {
    use Register::{R8D, R12, R15, RAX, RBP, RCX, RDX, RSI};
    let [resolve, memcpy, box_task, _, _, _, rejected]: [usize; 7] =
        task.iter().filter_map(call).collect::<Vec<_>>().try_into().ok()?;
    if resolve != resolver {
        return None;
    }
    let missing = unique(task.windows(4).filter_map(|part| {
        let [lookup, _, save, check] = part else { return None };
        let branch = task.iter().find(|i| i.ip() == check.next_ip())?;
        (call(lookup) == Some(resolve) && moved(save, R15, RAX)).then_some(nullable(check, RAX, branch)?)
    }))?;
    let copied = unique(task.windows(5).filter_map(|part| {
        let [out, length, target, source, copy] = part else {
            return None;
        };
        (copy.ip() < missing as u64
            && address(out, R12, RBP, (-72_i64) as u64)
            && length.op0_register() == R8D
            && x86_has_immediate(length, 0xa0)
            && moved(target, RCX, R12)
            && read(source, RDX, RBP, 0x220)
            && call(copy) == Some(memcpy))
        .then_some(copy.ip())
    }))?;
    if !task.windows(3).any(|part| {
        part[0].ip() > copied
            && address(&part[0], RCX, RBP, 0x170)
            && moved(&part[1], RDX, R12)
            && call(&part[2]) == Some(box_task)
    }) || !task.windows(2).any(|part| {
        part[0].ip() >= missing as u64 && read(&part[0], RCX, RBP, 0x220) && call(&part[1]) == Some(rejected)
    }) {
        return None;
    }

    let (_, boxed) = x86_body(image, box_task)?;
    let vtable = unique(boxed.windows(4).filter_map(|part| {
        let [copy, put_data, table, put_table] = part else {
            return None;
        };
        (call(copy) == Some(memcpy)
            && store(put_data, RSI, 0)
            && table.mnemonic() == Mnemonic::Lea
            && table.op0_register() == RAX
            && table.is_ip_rel_memory_operand()
            && store(put_table, RSI, 8)
            && put_table.op1_register() == RAX)
            .then_some(table.ip_rel_memory_address() as usize)
    }))?;
    (image.read_uint(vtable, 8)? == rejected
        && image.read_uint(vtable + 8, 8)? == 0xa0
        && image.read_uint(vtable + 16, 8)? == 8)
        .then_some((image.read_uint(vtable + 24, 8)?, rejected))
}

fn poll_edge(body: &[Instruction]) -> Option<(usize, usize)> {
    use Register::{DL, R8, R9, RBP, RCX, RDX, RSP, XMM0, XMM1};
    unique(body.windows(10).filter_map(|part| {
        let [client, kind, id, len, a, b, high, low, _, send] = part else {
            return None;
        };
        let after = body.iter().position(|i| i.ip() == send.ip())? + 1;
        let [_, string, drop, ..] = body.get(after..)? else {
            return None;
        };
        let copied = body.windows(9).any(|part| {
            let [p0, p1, p2, _, p3, s3, s0, s1, s2] = part else {
                return false;
            };
            s2.next_ip() == client.ip()
                && pair_load(p0, XMM0, RCX, 0)
                && pair_load(p1, XMM1, RCX, 16)
                && pair_load(p2, Register::XMM2, RCX, 32)
                && pair_load(p3, Register::XMM3, RCX, 48)
                && pair_store(s0, RBP, (-64_i64) as u64, XMM0)
                && pair_store(s1, RBP, (-48_i64) as u64, XMM1)
                && pair_store(s2, RBP, (-32_i64) as u64, Register::XMM2)
                && pair_store(s3, RBP, (-16_i64) as u64, Register::XMM3)
        });
        (copied
            && address(client, RCX, RDX, 0x88)
            && read(kind, DL, RBP, (-8_i64) as u64)
            && read(id, R8, RBP, (-56_i64) as u64)
            && read(len, R9, RBP, (-48_i64) as u64)
            && pair_load(a, XMM0, RBP, (-40_i64) as u64)
            && pair_load(b, XMM1, RBP, (-24_i64) as u64)
            && pair_store(high, RSP, 0x30, XMM1)
            && pair_store(low, RSP, 0x20, XMM0)
            && address(string, RCX, RBP, (-64_i64) as u64))
        .then_some((call(send)?, call(drop)?))
    }))
}

fn cleanup(body: &[Instruction], string_drop: usize, state: u64) -> Option<usize> {
    use Register::{RAX, RCX};
    let state_check = body.iter().any(|i| load(i, RCX, state) || store(i, RCX, state));
    // Only the owned String and client Arc belong to this destructor. The
    // analytics slices are between them at +0x18 and +0x28.
    let capture_fields: Vec<_> = body.iter().filter(|i| i.memory_base() == RCX).collect();
    if !state_check
        || body.iter().filter_map(call).filter(|dst| *dst == string_drop).count() != 1
        || capture_fields
            .iter()
            .any(|i| ![state, 0x40, 0x48].contains(&i.memory_displacement64()))
    {
        return None;
    }
    unique(body.windows(7).filter_map(|part| {
        let [drop, _, _, arc, release, wait, inner] = part else {
            return None;
        };
        (call(drop) == Some(string_drop)
            && read(arc, RAX, RCX, 0x40)
            && release.mnemonic() == Mnemonic::Dec
            && release.memory_base() == RAX
            && release.memory_displacement64() == 0
            && release.has_lock_prefix()
            && wait.mnemonic() == Mnemonic::Jne
            && inner.mnemonic() == Mnemonic::Add
            && inner.op0_register() == RCX
            && x86_has_immediate(inner, 0x40))
        .then_some(drop.ip() as usize)
    }))
}

fn no_analytics(body: &[Instruction]) -> Option<(usize, usize)> {
    use Register::{R12, R13, R14L, RAX, RBP, RSP};
    unique(body.windows(5).filter_map(|part| {
        let [stack, location, a, b, guard] = part else {
            return None;
        };
        if !read(stack, R13, RBP, 0x80)
            || !read(location, R12, RBP, 0x70)
            || !moved(a, RAX, R12)
            || b.mnemonic() != Mnemonic::Or
            || b.op0_register() != RAX
            || b.op1_register() != R13
            || guard.mnemonic() != Mnemonic::Je
        {
            return None;
        }
        let skipped: Vec<_> = body
            .iter()
            .filter(|i| i.ip() > guard.ip() && i.ip() < guard.near_branch_target())
            .collect();
        let calls: Vec<_> = skipped.iter().filter_map(|i| call(i)).collect();
        let [_, analytics, _] = calls.as_slice() else {
            return None;
        };
        (skipped.iter().any(|i| store(i, RSP, 0x30) && i.op1_register() == R12)
            && skipped.iter().any(|i| store(i, RSP, 0x40) && i.op1_register() == R13)
            && body
                .iter()
                .any(|i| i.ip() == guard.near_branch_target() && test(i, R14L)))
        .then_some((guard.ip() as usize, *analytics))
    }))
}

fn absent_fields(body: &[Instruction]) -> Option<(usize, usize)> {
    use Register::{R8, RBP, RDI, RDX, RSI};
    let location = unique(body.windows(6).filter_map(|part| {
        let [ptr, _, _, test, branch, len] = part else {
            return None;
        };
        (read(ptr, RSI, RBP, 0x490) && read(len, RDI, RBP, 0x498) && nullable(test, RSI, branch)? > len.ip() as usize)
            .then_some(branch.ip() as usize)
    }))?;
    let stack = unique(body.windows(7).filter_map(|part| {
        let [ptr, test_pointer, branch, count, test_count, branch_count, stride] = part else {
            return None;
        };
        (read(ptr, RDX, RBP, 0x4a0)
            && read(count, R8, RBP, 0x4a8)
            && nullable(test_pointer, RDX, branch)? == nullable(test_count, R8, branch_count)?
            && branch.near_branch_target() > stride.ip()
            && stride.mnemonic() == Mnemonic::Shl
            && stride.op0_register() == R8
            && x86_has_immediate(stride, 4))
        .then_some(branch.ip() as usize)
    }))?;
    Some((location, stack))
}

pub(super) struct SelectionProof {
    pub(super) adapter: usize,
    pub(super) string_drop: usize,
    #[cfg(test)]
    witnesses: Witnesses,
}

#[cfg(test)]
struct Witnesses {
    account_task: usize,
    check_location: usize,
    check_stack: usize,
    drop: usize,
    drop_id: usize,
    poll: usize,
    resumed: usize,
    select: usize,
    skip: usize,
    spawn: usize,
    track: usize,
}

fn forwards_adapter(body: &[Instruction], choose: usize) -> bool {
    use Register::{BL, CL, EBX, EDX, R8, R9, RAX, RBP, RDI, RDX, RSI, RSP, XMM0};
    let captures = unique(body.windows(4).enumerate().filter_map(|(index, part)| {
        let [app, analytics, id, kind] = part else { return None };
        (moved(app, RDI, R9)
            && moved(analytics, RSI, R8)
            && store(id, RBP, 8)
            && id.op1_register() == RDX
            && moved(kind, BL, CL))
        .then_some(index)
    }));
    let Some(captures) = captures else { return false };
    unique(body.windows(10).enumerate().filter_map(|(index, part)| {
        let [id, len, copy, tail, front, save, app, kind, analytics, send] = part else {
            return None;
        };
        (index > captures
            && read(id, RDX, RBP, 8)
            && read(len, RAX, RDX, 16)
            && address(copy, R8, RBP, (-80_i64) as u64)
            && store(tail, R8, 16)
            && tail.op1_register() == RAX
            && pair_load(front, XMM0, RDX, 0)
            && pair_store(save, R8, 0, XMM0)
            && store(app, RSP, 32)
            && app.op1_register() == RDI
            && moved(kind, EDX, EBX)
            && moved(analytics, R9, RSI)
            && call(send) == Some(choose))
        .then_some(send.ip())
    }))
    .is_some()
}

/// Returns addresses only after the native adapter follows both absent analytics
/// pointers through the owned task to selection and its ID destructor.
pub(super) fn locate(image: &Image, adapter: usize, choose: usize, resolver: usize) -> Option<SelectionProof> {
    let ((entry, _), body) = x86_body(image, adapter)?;
    if image.arm64 || entry != adapter || !forwards_adapter(&body, choose) {
        return None;
    }
    let ((entry, _), choice) = x86_body(image, choose)?;
    if entry != choose {
        return None;
    }
    let spawn = capture(&choice, image)?;
    let (_, spawn_body) = x86_body(image, spawn)?;
    let account_task = spawn_account_task(&spawn_body)?;
    let (_, task) = x86_body(image, account_task)?;
    let (poll, drop) = task_slots(image, &task, resolver)?;
    let (_, poll_body) = x86_body(image, poll)?;
    let (select, string_drop) = poll_edge(&poll_body)?;
    if image.function_start(string_drop) != Some(string_drop) {
        return None;
    }
    let (_, drop_body) = x86_body(image, drop)?;
    let _drop_id = cleanup(&drop_body, string_drop, 0x98)?;
    let _resumed = unique(drop_body.iter().filter_map(|i| {
        if !i.is_jmp_short_or_near() {
            return None;
        }
        let target = i.near_branch_target() as usize;
        (image.function_start(target) == Some(target)
            && x86_body(image, target).is_some_and(|(_, body)| cleanup(&body, string_drop, 0x48).is_some()))
        .then_some(target)
    }))?;
    let (_, select_body) = x86_body(image, select)?;
    let (_skip, track) = no_analytics(&select_body)?;
    let (_, track_body) = x86_body(image, track)?;
    let (_check_location, _check_stack) = absent_fields(&track_body)?;
    Some(SelectionProof {
        adapter,
        string_drop,
        #[cfg(test)]
        witnesses: Witnesses {
            account_task,
            check_location: _check_location,
            check_stack: _check_stack,
            drop,
            drop_id: _drop_id,
            poll,
            resumed: _resumed,
            select,
            skip: _skip,
            spawn,
            track,
        },
    })
}

#[cfg(test)]
fn check(image: &Image, proof: &SelectionProof) {
    let Witnesses {
        account_task,
        check_location,
        check_stack,
        drop,
        drop_id,
        poll,
        resumed,
        select,
        skip,
        spawn,
        track,
    } = proof.witnesses;
    let string_drop = proof.string_drop;
    let (_, select_body) = x86_body(image, select).unwrap();
    let (_, track_body) = x86_body(image, track).unwrap();
    let (_, drop_body) = x86_body(image, drop).unwrap();
    let mut altered = select_body.clone();
    let branch = altered.iter_mut().find(|i| i.ip() as usize == skip).unwrap();
    branch.set_code(iced_x86::Code::Jne_rel8_64);
    assert!(no_analytics(&altered).is_none());
    let mut altered = track_body.clone();
    let branch = altered.iter_mut().find(|i| i.ip() as usize == check_stack).unwrap();
    branch.set_code(iced_x86::Code::Jne_rel8_64);
    assert!(absent_fields(&altered).is_none());
    let mut altered = drop_body.clone();
    let owned_client = altered
        .iter_mut()
        .find(|i| read(i, Register::RAX, Register::RCX, 0x40))
        .unwrap();
    owned_client.set_memory_displacement64(0x18);
    assert!(cleanup(&altered, string_drop, 0x98).is_none());

    let mut pins = Pins::open(image, "voice_device_analytics");
    pins.address("account_task", account_task);
    pins.address("check_location", check_location);
    pins.address("check_stack", check_stack);
    pins.address("drop", drop);
    pins.address("drop_id", drop_id);
    pins.address("poll", poll);
    pins.address("resumed_drop", resumed);
    pins.address("select", select);
    pins.address("skip", skip);
    pins.address("spawn", spawn);
    pins.address("track", track);
}

#[test]
fn locates_voice_device_analytics_absence_and_cleanup() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::super::super::locate(&image).expect("native audio device picker");
    let action = super::locate(&image, picker.open).expect("native device row adapter");
    let key = crate::plugin_api::streamer_mode::locate_account_key(&image).expect("typed account key");
    let owner = super::account::locate(&image, action.adapter, key).expect("native device account task");
    let proof =
        locate(&image, action.adapter, owner.choose, owner.resolve.0).expect("native absent analytics and cleanup");
    assert_eq!(proof.adapter, action.adapter);
    let (_, mut adapter) = x86_body(&image, action.adapter).unwrap();
    let argument = adapter
        .iter_mut()
        .find(|i| moved(i, Register::RSI, Register::R8))
        .unwrap();
    argument.set_op1_register(Register::R9);
    assert!(!forwards_adapter(&adapter, owner.choose));
    check(&image, &proof);
}
