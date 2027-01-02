//! The native cache-only Message lookup. Both production readers own their
//! hit until its final drop, and so does the link preview that uses it.

use std::ops::ControlFlow;

use super::{WORD, direct_call, markup_code};
#[cfg(test)]
use crate::plugin_api::message_decorations::{locate_message_row_render, locate_row_fields};
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};
#[cfg(test)]
use crate::utils::pins::{Pins, Size};
use iced_x86::{Code, Mnemonic, Register};

#[derive(Debug, PartialEq)]
struct Reader {
    lookup: usize,
    copy: usize,
    size: usize,
    drop: usize,
}

// The chat host and masked-link check use the same three inputs, compare
// the returned option's tag and move only a present Message. No retained
// pointer into the client's history cache survives that call.
fn reader(image: &Image, file: &[u8], saved: &[(usize, usize)]) -> Option<Reader> {
    let mut matches = image.functions_in_file(file).into_iter().filter_map(|(start, end)| {
        let lookup = *image.callees(start, Callees::DIRECT).first()?;
        if !saved.iter().any(|&(entry, _)| entry == lookup) {
            return None;
        }
        let mut calls = Vec::new();
        flow::walk::<()>(image, start, end, |ins, state| {
            if let Op::Call(Target::Direct(to)) = ins.op {
                let args: [Value; 4] = std::array::from_fn(|n| state.argument(n));
                calls.push((to, args));
            }
            ControlFlow::Continue(())
        });
        let [
            (get, [result, Value::Argument(0), Value::Argument(1), Value::Argument(2)]),
            (copy, [owned, from, Value::Constant(size), _]),
            ..,
            (drop, [released, ..]),
        ] = calls.as_slice()
        else {
            return None;
        };
        if *get != lookup
            || !matches!((result, owned), (Value::Stack(_), Value::Stack(_)))
            || result != from
            || owned == from
            || released != owned
        {
            return None;
        }
        let code = markup_code(image, start)?;
        let tagged = code.windows(3).any(|p| {
            direct_call(&p[0]) == Some(lookup)
                && p[1].code() == Code::Cmp_rm32_imm8
                && p[1].memory_displacement64() == 0
                && p[1].immediate8() == 2
                && matches!(p[2].mnemonic(), Mnemonic::Je | Mnemonic::Jne)
        });
        tagged.then_some(Reader {
            lookup,
            copy: *copy,
            size: *size as usize,
            drop: *drop,
        })
    });
    matches.next().filter(|_| matches.next().is_none())
}

// The cache holds two slices of Arc<Message> slots. Both scans must
// converge on a single clone of the payload after the Arc header. The
// missing entry writes the None tag and rejoins the unlock path.
fn cache_clone(image: &Image, reader: &Reader, id: usize) -> Option<usize> {
    let code = markup_code(image, reader.lookup)?;
    let mut hits = code.windows(3).filter_map(|p| {
        let [load, cmp, found] = p else { return None };
        (load.code() == Code::Mov_r64_rm64
            && load.memory_base() != Register::None
            && load.memory_displacement64() == 0
            && cmp.mnemonic() == Mnemonic::Cmp
            && cmp.memory_base() == load.op0_register()
            && cmp.memory_displacement64() as usize == id
            && found.mnemonic() == Mnemonic::Je)
            .then_some(found.near_branch_target())
    });
    let hit = hits.next()?;
    if hits.next() != Some(hit) || hits.next().is_some() {
        return None;
    }
    let index = code.iter().position(|i| i.ip() == hit)?;
    let [miss, skip] = code[..index].last_chunk::<2>()?;
    let [arc, header, _, clone, ..] = &code[index..] else {
        return None;
    };
    if miss.code() != Code::Mov_rm64_imm32
        || miss.immediate32() != 2
        || skip.mnemonic() != Mnemonic::Jmp
        || arc.code() != Code::Mov_r64_rm64
        || arc.op0_register() != Register::RDX
        || header.mnemonic() != Mnemonic::Add
        || header.op0_register() != Register::RDX
        || header.immediate8() as usize != 2 * WORD
    {
        return None;
    }
    let copy = code[index..].iter().position(|i| direct_call(i) == Some(reader.copy))? + index;
    let unlock = code.iter().position(|i| i.ip() == skip.near_branch_target())?;
    if copy >= unlock
        || !code[index..copy].iter().any(|i| {
            i.code() == Code::Mov_r32_imm32
                && i.op0_register() == Register::R8D
                && i.immediate32() as usize == reader.size
        })
        || !code[unlock..]
            .iter()
            .take_while(|i| i.mnemonic() != Mnemonic::Call)
            .any(|i| i.mnemonic() == Mnemonic::Xadd && i.has_lock_prefix())
    {
        return None;
    }
    let clone = direct_call(clone)?;
    let id = id.checked_sub(2 * WORD)?;
    // The adjacent ID and channel pair is copied into the same position
    // in the owned Message. Check against the independent row locator.
    let body = markup_code(image, clone)?;
    let source = body.iter().find(|i| {
        i.mnemonic() == Mnemonic::Movups && i.memory_base() == Register::RDX && i.memory_displacement64() as usize == id
    })?;
    (id + 2 * WORD <= reader.size
        && body.iter().any(|i| {
            i.mnemonic() == Mnemonic::Movups
                && i.memory_displacement64() as usize == id
                && i.op1_register() == source.op0_register()
        }))
    .then_some(clone)
}

/// The lookup fills an `Option<Message>` of `size` bytes, None when its
/// first word is 2, from `(out, client, channel, message)`. `release` drops a
/// present Message in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cache {
    pub lookup: usize,
    pub release: usize,
    pub size: usize,
}

/// The tag of an absent Message.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
pub(super) const NONE: u64 = 2;

/// `id` is the Message ID field offset inside its Arc.
pub(super) fn locate(image: &Image, id: usize) -> Result<Cache, String> {
    let fail = |what: &str| format!("message cache: {what}");
    let saved = image.functions_in_file(b"client/src/ops/saved_messages.rs");
    let host = reader(image, b"ops-chat/src/chat_host.rs", &saved).ok_or_else(|| fail("chat host read"))?;
    let masked = reader(image, b"ops-chat/src/masked_links.rs", &saved).ok_or_else(|| fail("masked link read"))?;
    if host != masked {
        return Err(fail("readers disagree"));
    }
    let clone = cache_clone(image, &host, id).ok_or_else(|| fail("owned clone of a hit"))?;
    let drop = markup_code(image, host.drop).ok_or_else(|| fail("release code"))?;
    let counted = drop
        .iter()
        .filter(|i| i.mnemonic() == Mnemonic::Dec && i.has_lock_prefix())
        .count();
    if counted < 2 || !(id + 2 * WORD..0x1000).contains(&host.size) {
        return Err(fail("release or size"));
    }
    for (entry, args) in [(host.lookup, 4), (clone, 2), (host.drop, 1)] {
        arguments::forwards(image, entry, args).map_err(|e| e.describe("message ownership ABI"))?;
    }
    Ok(Cache {
        lookup: host.lookup,
        release: host.drop,
        size: host.size,
    })
}

#[test]
fn message_preview_cache_locates_an_owned_hit_and_matching_release() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let saved = image.functions_in_file(b"client/src/ops/saved_messages.rs");
    let host = reader(&image, b"ops-chat/src/chat_host.rs", &saved).expect("chat host cache read");
    let masked = reader(&image, b"ops-chat/src/masked_links.rs", &saved).expect("masked link cache read");
    assert_eq!(host, masked);
    let fields = locate_row_fields(&image, locate_message_row_render(&image).unwrap()).unwrap();
    let clone = cache_clone(&image, &host, fields.id).expect("owned message cache result");
    let drop = markup_code(&image, host.drop).unwrap();
    assert!(
        drop.iter()
            .filter(|i| i.mnemonic() == Mnemonic::Dec && i.has_lock_prefix())
            .count()
            >= 2
    );
    for (entry, args) in [(host.lookup, 4), (clone, 2), (host.drop, 1)] {
        arguments::forwards(&image, entry, args).expect("message ownership ABI");
    }
    let cache = locate(&image, fields.id).expect("runtime cache locator");
    assert_eq!(
        (cache.lookup, cache.release, cache.size),
        (host.lookup, host.drop, host.size)
    );
    assert!(locate(&image, fields.id + WORD).is_err());
    let mut pins = Pins::open(&image, "message_preview_cache");
    pins.address("lookup", host.lookup);
    pins.address("clone", clone);
    pins.address("release", host.drop);
    pins.pin("message_size", Size(host.size));
}
