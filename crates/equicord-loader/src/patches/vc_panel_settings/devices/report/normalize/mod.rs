//! The selected device ID belongs to the normalized output. The raw report
//! and the stored preference may both differ from the checked menu row.
//! For audio the normalizer inserts the native "default" row the report omits.

mod kind;

use super::{direct, load, menu_items, stack, store, unique};
use crate::patches::locate::{x86_body, x86_code, x86_entry, x86_has_immediate};
use crate::utils::arguments;
use crate::utils::image::Image;
use iced_x86::{Instruction, Mnemonic, Register};

/// Both entries are Win64 function starts. `normalize` takes
/// (out, kind, client cell, report) and fills a 48-byte result: the 144-byte
/// row vector, then the optional selected ID String. `release` drops it.
pub(super) struct Normalizer {
    pub(super) normalize: usize,
    pub(super) release: usize,
}

const MAX_INDEX: i64 = 2 * kind::RECORD;
const KINDS: [i64; 3] = [0, kind::RECORD, MAX_INDEX];

fn callsite(body: &[Instruction]) -> Option<(u64, usize, usize)> {
    use Register::{EBX, EDX, R8, R9, R12, R14, RCX, RDI, RSP};
    unique(body.windows(6).filter_map(|part| {
        let [app, buf, kind, client, report, call] = part else {
            return None;
        };
        (store(app, RSP, 32)
            && app.op1_register() == R12
            && kind.op0_register() == EDX
            && kind.op1_register() == EBX
            && client.op0_register() == R8
            && client.op1_register() == R14
            && report.op0_register() == R9
            && report.op1_register() == RDI)
            .then_some((stack(buf, RCX)?, call.ip() as usize, direct(call)?))
    }))
}

fn selected_read(normalized: &[Instruction]) -> Option<usize> {
    unique(normalized.windows(4).filter_map(|part| {
        let [kind, scale, flag, selected] = part else {
            return None;
        };
        (kind.mnemonic() == Mnemonic::Movzx
            && kind.op0_register() == Register::EAX
            && kind.op1_register() == Register::SIL
            && scale.mnemonic() == Mnemonic::Imul
            && scale.op0_register() == Register::RAX
            && scale.op1_register() == Register::RAX
            && x86_has_immediate(scale, kind::RECORD as u64)
            && flag.memory_base() == Register::RBP
            && flag.memory_index() == Register::RAX
            && selected.mnemonic() == Mnemonic::Cmp
            && selected.memory_base() == Register::RBP
            && selected.memory_index() == Register::RAX
            && x86_has_immediate(selected, u64::MAX))
        .then_some(selected.ip() as usize)
    }))
}

// The no-report exit writes an empty vector with a dangling 8-aligned pointer
// and an absent selected ID into the caller's 48-byte result.
fn empty_result(normalized: &[Instruction]) -> bool {
    use Register::{RBX, RCX};
    let saved = normalized
        .iter()
        .take(24)
        .any(|i| i.mnemonic() == Mnemonic::Mov && i.op0_register() == RBX && i.op1_register() == RCX);
    let wrote = |off, value| {
        normalized
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Mov && store(i, RBX, off) && x86_has_immediate(i, value))
    };
    saved && wrote(8, 8) && wrote(24, u64::MAX)
}

pub(super) fn locate(image: &Image, open: usize) -> Option<Normalizer> {
    let (menu, items) = menu_items(image, open)?;
    let (_, code) = x86_body(image, menu)?;
    audio_sites(&code, items)?;
    let (_, body) = x86_body(image, items)?;
    let (out, site, normalize) = callsite(&body)?;
    if image.function_start(normalize) != Some(normalize) {
        return None;
    }
    kind::stock_kind_path(&body, normalize)?;
    let (_, normalized) = x86_body(image, normalize)?;
    let selected = selected_read(&normalized)?;
    let (_, snapshot) = preference_reads(&normalized)?;
    let [flag, id] = kind::indexed_reads(&normalized, selected, snapshot)?;
    // The generic check refuses the indexed reads on its own. Give it only
    // the two proved reads and the kinds this module passes.
    arguments::forwards_with_proven_indexes(image, normalize, 4, &[(flag as usize, &KINDS), (id as usize, &KINDS)])
        .ok()?;
    if !empty_result(&normalized) || body.iter().filter(|i| stack(i, Register::R8) == Some(out)).count() != 2 {
        return None;
    }
    let release = unique(body.windows(2).filter_map(|p| {
        (p[0].ip() as usize > site && stack(&p[0], Register::RCX) == Some(out)).then_some(direct(&p[1])?)
    }))?;
    cleanup(image, release)?;
    x86_entry(image, release, 1).ok()?;
    Some(Normalizer { normalize, release })
}

fn audio_sites(code: &[Instruction], items: usize) -> Option<[usize; 2]> {
    use Register::{DL, EDX, R8, R9};
    let mut sites = [None; 2];
    for part in code.windows(4) {
        let [kind, client, report, call] = part else { continue };
        if direct(call) != Some(items) {
            continue;
        }
        let k = match kind.mnemonic() {
            Mnemonic::Xor if kind.op0_register() == EDX && kind.op1_register() == EDX => 0,
            Mnemonic::Mov if kind.op0_register() == DL && x86_has_immediate(kind, 1) => 1,
            _ => return None,
        };
        if sites[k]
            .replace((call.ip() as usize, stack(client, R8)?, stack(report, R9)?))
            .is_some()
        {
            return None;
        }
    }
    let [Some((input, a, b)), Some((output, c, d))] = sites else {
        return None;
    };
    (a == c && b == d && a != b).then_some([input, output])
}

fn tail(code: &[Instruction]) -> Option<usize> {
    unique(
        code.iter()
            .filter(|i| i.is_jmp_short_or_near())
            .map(|i| i.near_branch_target() as usize),
    )
}

fn only_call(image: &Image, f: usize) -> Option<usize> {
    let (_, code) = x86_body(image, f)?;
    unique(code.iter().filter_map(direct))
}

#[cfg_attr(not(test), allow(dead_code))]
struct Cleanup {
    row: usize,
    string: usize,
    vector: usize,
    free: usize,
}

fn cleanup(image: &Image, release: usize) -> Option<Cleanup> {
    use Register::{EDX, R8D, RCX};
    let (_, drop) = x86_body(image, release)?;
    // First drop the transformed rows, then the optional selected ID.
    let string = tail(&drop)?;
    if !drop
        .iter()
        .any(|i| i.mnemonic() == Mnemonic::Cmp && store(i, RCX, 24) && x86_has_immediate(i, u64::MAX))
    {
        return None;
    }
    let rows = only_call(image, release)?;
    let (_, body) = x86_body(image, rows)?;
    let vector = tail(&body)?;
    let walk = only_call(image, rows)?;
    let (_, body) = x86_body(image, walk)?;
    if !body
        .iter()
        .any(|i| i.mnemonic() == Mnemonic::Add && i.op0_register() == RCX && x86_has_immediate(i, 144))
    {
        return None;
    }
    let row = only_call(image, walk)?;
    let (_, fields) = x86_body(image, row)?;
    if fields.iter().filter_map(direct).ne([string; 5])
        || tail(&fields)? != string
        || ![48, 72, 96, 120].into_iter().all(|off| {
            fields.iter().any(|i| {
                i.mnemonic() == Mnemonic::Cmp && i.memory_displacement64() == off && x86_has_immediate(i, u64::MAX)
            })
        })
    {
        return None;
    }
    // The RawVec leaf forwards alignment and element size to the same
    // deallocator used by the string drop (alignment and size both one).
    let free = |leaf: usize, align, size| {
        let code = x86_code(image, leaf, leaf.checked_add(24)?);
        let [a, s, jump, ..] = code.as_slice() else { return None };
        (a.op0_register() == EDX
            && x86_has_immediate(a, align)
            && s.op0_register() == R8D
            && x86_has_immediate(s, size)
            && jump.is_jmp_short_or_near())
        .then(|| jump.near_branch_target() as usize)
    };
    let (_, body) = x86_body(image, string)?;
    let allocator = free(vector, 8, 144)?;
    if free(tail(&body)?, 1, 1)? != allocator {
        return None;
    }
    Some(Cleanup {
        row,
        string,
        vector,
        free: allocator,
    })
}

fn preference_reads(body: &[Instruction]) -> Option<(usize, usize)> {
    use Register::{R8L, RBP, RCX, RDX};
    // The audio branch clones the optional preference before resolving
    // the account snapshot. Both calls borrow the same client slot.
    let (slot, pref, from) = unique(body.windows(9).filter_map(|part| {
        let [audio, branch, _, out, client, kind, call, next, absent] = part else {
            return None;
        };
        (audio.mnemonic() == Mnemonic::Cmp
            && x86_has_immediate(audio, 1)
            && branch.mnemonic() == Mnemonic::Jne
            && absent.mnemonic() == Mnemonic::Cmp
            && x86_has_immediate(absent, u64::MAX)
            && stack(out, RCX).is_some()
            && client.op0_register() == RDX
            && client.memory_base() == RBP
            && kind.op0_register() == R8L
            && kind.memory_base() == RBP
            && next.mnemonic() == Mnemonic::Nop)
            .then_some((client.memory_displacement64(), direct(call)?, call.ip()))
    }))?;
    let snapshot = unique(
        body.windows(8)
            .filter_map(|part| {
                let [missing, saved_kind, _, out, client, call, _, absent] = part else {
                    return None;
                };
                (x86_has_immediate(missing, u64::MAX)
                    && saved_kind.op0_register() == Register::SIL
                    && call.ip() > from
                    && absent.mnemonic() == Mnemonic::Cmp
                    && x86_has_immediate(absent, u64::MAX)
                    && stack(out, RCX) == Some(absent.memory_displacement64())
                    && client.op0_register() == RDX
                    && load(client, RBP, slot))
                .then_some(direct(call)?)
            })
            .filter(|&f| body.iter().filter_map(direct).filter(|&target| target == f).count() == 2),
    )?;
    (pref != snapshot).then_some((pref, snapshot))
}

#[test]
fn locates_audio_normalizer_and_owned_cleanup() {
    use crate::utils::arguments::Refusal;
    use crate::utils::pins::Pins;
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let picker = super::super::locate(&image).unwrap();
    super::locate(&image, picker.open).expect("retained client and owned report");
    let (menu, items) = menu_items(&image, picker.open).unwrap();
    let (_, mut code) = x86_body(&image, menu).unwrap();
    let [input, output] = audio_sites(&code, items).unwrap();
    let at = code.iter().position(|i| i.ip() as usize == output).unwrap();
    code[at - 3].set_immediate8(0);
    assert!(audio_sites(&code, items).is_none());

    let found = locate(&image, picker.open).expect("proved normalizer and owned cleanup");
    let (_, body) = x86_body(&image, items).unwrap();
    let (_, site, normalize) = callsite(&body).unwrap();
    assert_eq!(normalize, found.normalize);
    let (_, normalized) = x86_body(&image, normalize).unwrap();
    let indexed = selected_read(&normalized).expect("kind-indexed optional selected ID");
    // The generic check still refuses the unbounded read by itself.
    assert_eq!(
        arguments::forwards(&image, normalize, 4),
        Err(Refusal::IndexedStackRead(indexed))
    );
    let (preference, snapshot) = preference_reads(&normalized).unwrap();
    let [flag, id] = kind::indexed_reads(&normalized, indexed, snapshot).unwrap();
    assert_eq!(id as usize, indexed);
    // The byte flag read already passes the generic frame-byte rule. Without
    // the selected-ID proof, or with a kind past the record array, it fails.
    assert_eq!(
        arguments::forwards_with_proven_indexes(&image, normalize, 4, &[(flag as usize, &KINDS)]),
        Err(Refusal::IndexedStackRead(indexed))
    );
    // A flag that fits both audio indexes but overruns for video must fail.
    let mut altered = normalized.clone();
    let at = altered.iter().position(|i| i.ip() == flag).unwrap();
    let out = altered[at - 11].memory_displacement64();
    altered[at].set_memory_displacement64(out + kind::SNAPSHOT - MAX_INDEX as u64);
    assert!(kind::indexed_reads(&altered, indexed, snapshot).is_none());
    let far: [i64; 2] = [0, 0x400];
    assert!(
        arguments::forwards_with_proven_indexes(&image, normalize, 4, &[(flag as usize, &far), (id as usize, &far)])
            .is_err()
    );
    // A changed reload slot, scale or stock kind path breaks the proof.
    for n in 0..normalized.len() {
        let i = &normalized[n];
        if i.op0_register() == Register::SIL && i.memory_base() == Register::RBP && i.memory_index() == Register::None {
            let mut altered = normalized.clone();
            altered[n].set_memory_displacement64(i.memory_displacement64() - 1);
            assert!(kind::indexed_reads(&altered, indexed, snapshot).is_none());
        }
        if i.ip() as usize == indexed {
            let mut altered = normalized.clone();
            altered[n - 2].set_immediate8(55);
            assert!(kind::indexed_reads(&altered, indexed, snapshot).is_none());
        }
    }
    let mut stock = body.clone();
    let save = stock
        .iter()
        .position(|i| {
            i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::BL && i.op1_register() == Register::DL
        })
        .unwrap();
    stock[save].set_op1_register(Register::CL);
    assert!(kind::stock_kind_path(&stock, normalize).is_none());
    assert!(empty_result(&normalized));
    let drops = cleanup(&image, found.release).unwrap();
    assert!(cleanup(&image, normalize).is_none());
    let mut pins = Pins::open(&image, "voice_device_normalizer");
    for (name, at) in [
        ("call", site),
        ("deallocate", drops.free),
        ("flag_read", flag as usize),
        ("input", input),
        ("normalize", normalize),
        ("output", output),
        ("preference", preference),
        ("release", found.release),
        ("row_drop", drops.row),
        ("selected_read", id as usize),
        ("snapshot", snapshot),
        ("string_drop", drops.string),
        ("vector_drop", drops.vector),
    ] {
        pins.address(name, at);
    }
}
