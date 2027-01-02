//! Camera handling inside choose_for re-resolves an account by both opaque
//! key words. This witnesses the native identity lookup.
use super::{load, moved, unique};
use crate::patches::locate::{x86_body, x86_entry, x86_has_immediate};
use crate::utils::image::{Callees, Image};
use iced_x86::{Instruction, Mnemonic, Register};

/// Address only. The native Win64 resolver takes (word0, word1, App)
/// and returns a nullable service borrowed for the current App turn.
pub(super) struct ResolveService(pub(super) usize);

pub(super) struct Account {
    pub(super) resolve: ResolveService,
    pub(super) choose: usize,
    pub(super) key: usize,
    pub(super) registry: usize,
    pub(super) lookup: usize,
    pub(super) check_first: usize,
    pub(super) check_second: usize,
    pub(super) missing: usize,
}

fn registers(i: &Instruction, op: Mnemonic, dst: Register, src: Register) -> bool {
    i.mnemonic() == op && i.op0_register() == dst && i.op1_register() == src
}

fn call(i: &Instruction) -> Option<usize> {
    i.is_call_near().then(|| i.near_branch_target() as usize)
}

fn key_parts(image: &Image, key: usize) -> Option<(u64, u64, usize)> {
    use Register::{RAX, RCX, RDX, RSI};
    let (_, code) = x86_body(image, key)?;
    unique(code.windows(5).filter_map(|part| {
        let [first, cell, second, hi, lo] = part else {
            return None;
        };
        let getter = call(second)?;
        (first.mnemonic() == Mnemonic::Mov
            && first.op0_register() == RSI
            && first.memory_base() == RCX
            && cell.mnemonic() == Mnemonic::Add
            && cell.op0_register() == RCX
            && x86_has_immediate(cell, 32)
            && moved(hi, RDX, RAX)
            && moved(lo, RAX, RSI))
        .then(|| (first.memory_displacement64(), cell.immediate(1), getter))
    }))
}

fn null_guard(test: &Instruction, branch: &Instruction, missing: &Instruction) -> bool {
    registers(test, Mnemonic::Test, Register::RAX, Register::RAX)
        && branch.mnemonic() == Mnemonic::Je
        && branch.near_branch_target() == missing.ip()
}

fn proof(code: &[Instruction], parts: (u64, u64, usize)) -> Option<[usize; 5]> {
    use Register::{EAX, R8, RAX, RBX, RCX, RDI, RDX, RSI};
    let (word, cell, get) = parts;
    unique(code.windows(23).filter_map(|part| {
        let [
            save_b,
            save_a,
            app,
            registry,
            exists,
            no_registry,
            owner,
            key,
            lookup,
            found,
            no_service,
            service,
            client,
            first,
            second,
            copy,
            compare,
            zero,
            merge,
            result,
            done,
            missing,
            exit,
        ] = part
        else {
            return None;
        };
        // Reject either null input before dereferencing the service. Both
        // missing branches must land on the same explicit null return.
        if !moved(save_b, RDI, RDX)
            || !moved(save_a, RSI, RCX)
            || !moved(app, RCX, R8)
            || !null_guard(exists, no_registry, missing)
            || !moved(owner, RCX, RAX)
            || !moved(key, RDX, RSI)
            || !null_guard(found, no_service, missing)
            || !moved(service, RBX, RAX)
            || !registers(missing, Mnemonic::Xor, EAX, EAX)
            || !done.is_jmp_short_or_near()
            || done.near_branch_target() != exit.ip()
        {
            return None;
        }
        // Return the service only when both XOR differences OR to zero.
        (client.mnemonic() == Mnemonic::Lea
            && client.op0_register() == RCX
            && load(client, RAX, cell)
            && first.mnemonic() == Mnemonic::Xor
            && first.op0_register() == RSI
            && load(first, RAX, word)
            && call(second) == Some(get)
            && moved(copy, RCX, RAX)
            && registers(compare, Mnemonic::Xor, RCX, RDI)
            && registers(zero, Mnemonic::Xor, EAX, EAX)
            && registers(merge, Mnemonic::Or, RCX, RSI)
            && registers(result, Mnemonic::Cmove, RAX, RBX))
        .then_some([
            call(registry)?,
            call(lookup)?,
            first.ip() as usize,
            compare.ip() as usize,
            missing.ip() as usize,
        ])
    }))
}

pub(super) fn locate(image: &Image, adapter: usize, helper: usize) -> Option<Account> {
    use Register::{R8, R12, R14, R15L, RAX, RCX, RDI, RDX, RSI};
    let calls = image.callees(adapter, Callees::CALLS);
    let [context, choose, _] = calls.as_slice() else {
        return None;
    };
    let (_, body) = x86_body(image, *choose)?;
    let key = unique(body.windows(8).filter_map(|part| {
        let [kind, branch, _, source, get, _, a, b] = part else {
            return None;
        };
        (kind.mnemonic() == Mnemonic::Cmp
            && kind.op0_register() == R15L
            && x86_has_immediate(kind, 2)
            && branch.mnemonic() == Mnemonic::Jne
            && moved(source, RCX, R12)
            && moved(a, RDI, RAX)
            && moved(b, RSI, RDX))
        .then_some(call(get)?)
    }))?;
    if !image.callees(helper, Callees::CALLS).contains(&key) {
        return None;
    }
    let resolve = unique(body.windows(4).filter_map(|part| {
        let [a, b, app, send] = part else { return None };
        (moved(a, RCX, RDI) && moved(b, RDX, RSI) && moved(app, R8, R14)).then_some(call(send)?)
    }))?;
    let (_, code) = x86_body(image, resolve)?;
    let parts = key_parts(image, key)?;
    let [registry, lookup, check_first, check_second, missing] = proof(&code, parts)?;
    // The optional voice controller getter starts from the same App registry.
    let get = *image.callees(*context, Callees::CALLS).first()?;
    if image.callees(get, Callees::CALLS).first() != Some(&registry) {
        return None;
    }
    Some(Account {
        resolve: ResolveService(x86_entry(image, resolve, 3).ok()?),
        choose: *choose,
        key,
        registry,
        lookup,
        check_first,
        check_second,
        missing,
    })
}

#[cfg(test)]
pub(super) fn check_mutations(image: &Image, found: &Account) {
    let (_, body) = x86_body(image, found.resolve.0).unwrap();
    let parts = key_parts(image, found.key).unwrap();
    for at in [found.check_first, found.check_second, found.missing] {
        let mut altered = body.clone();
        let i = altered.iter_mut().find(|i| i.ip() as usize == at).unwrap();
        i.set_op0_register(Register::R8);
        assert!(proof(&altered, parts).is_none());
    }
}
