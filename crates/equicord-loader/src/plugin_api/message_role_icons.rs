//! Locate the resolved role label in the same Rich builder that inserts
//! user avatars. An unresolved role has no ID and takes another branch.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::{Icon, Target, WORD, direct_call, functions_referencing, markup_code};
use crate::api::state;
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use crate::utils::ops::{Op, Target as Call};

struct Role {
    site: usize,
    setter: usize,
    rare: usize,
}

// The role-specific closure owns one snowflake. Both its consuming call
// and its borrowed calls format that ID with the same label prefix.
fn labels(image: &Image) -> BTreeSet<usize> {
    let key = b"role-mention:";
    let format = [key.len() as u8]
        .into_iter()
        .chain(key.iter().copied())
        .collect::<Vec<_>>();
    let methods = functions_referencing(image, &format);
    let mut builders = BTreeSet::new();
    for first in &methods {
        for slot in image.pointer_refs(*first) {
            let Some(table) = slot.checked_sub(3 * WORD) else {
                continue;
            };
            if image.read_uint(table, WORD) != Some(0)
                || image.read_uint(table + WORD, WORD) != Some(WORD)
                || image.read_uint(table + 2 * WORD, WORD) != Some(WORD)
                || !(1..=2).all(|i| {
                    image
                        .read_uint(slot + i * WORD, WORD)
                        .is_some_and(|at| methods.contains(&at))
                })
            {
                continue;
            }
            builders.extend(
                image
                    .lea_refs(table)
                    .into_iter()
                    .filter_map(|at| image.function_start(at)),
            );
        }
    }
    builders
}

// Require the checked Some(id) payload to become argument 3, with a
// complete move of the native Rich span into argument 2.
fn role_call(tree: &[Instruction], index: usize, span: usize) -> Option<usize> {
    let [flag, skip, _, _, id, bytes, local, out, _, copy, _, _, input, role] = &tree[index.checked_sub(14)?..index]
    else {
        return None;
    };
    if flag.code() != Code::Cmp_rm8_imm8
        || flag.immediate8() != 0
        || skip.mnemonic() != Mnemonic::Je
        || skip.near_branch_target() <= tree[index].ip()
        || id.code() != Code::Mov_r64_rm64
        || id.memory_base() == Register::None
        || id.memory_base() != flag.memory_base()
        || id.memory_displacement64() != flag.memory_displacement64().checked_add(WORD as u64)?
        || bytes.code() != Code::Mov_r32_imm32
        || bytes.op0_register() != Register::R8D
        || bytes.immediate32() as usize != span
        || local.mnemonic() != Mnemonic::Lea
        || local.memory_base() != Register::RBP
        || out.op0_register() != Register::RCX
        || out.op1_register() != local.op0_register()
        || input.op0_register() != Register::RDX
        || input.op1_register() != local.op0_register()
        || role.op0_register() != Register::R8
        || role.op1_register() != id.op0_register()
    {
        return None;
    }
    direct_call(copy)
}

// Both setters access the same optional box on the owned span. The
// adornment inserter loads the vector's pointer and length before looking
// for the icon's insertion position.
fn adornments(image: &Image, setter: usize) -> Option<usize> {
    let body = markup_code(image, setter)?;
    let mut candidates = body.windows(6).filter_map(|p| {
        let [load, test, skip, ptr, len, position] = p else {
            return None;
        };
        let base = load.op0_register();
        (load.code() == Code::Mov_r64_rm64
            && load.memory_base() == Register::RDX
            && test.mnemonic() == Mnemonic::Test
            && test.op0_register() == base
            && test.op1_register() == base
            && skip.mnemonic() == Mnemonic::Je
            && ptr.code() == Code::Mov_r64_rm64
            && ptr.memory_base() == base
            && ptr.memory_displacement64() as usize == WORD
            && len.code() == Code::Mov_r64_rm64
            && len.memory_base() == base
            && len.memory_displacement64() as usize == 2 * WORD
            && position.mnemonic() == Mnemonic::Lea
            && position.op0_register() == Register::R8
            && position.memory_displacement64() as usize == std::mem::offset_of!(Icon, position))
        .then_some(load.memory_displacement64() as usize)
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

fn locate(image: &Image, inline: usize, avatar: &Target) -> Result<Role, &'static str> {
    let tree = markup_code(image, inline).ok_or("mention tree")?;
    let labels = labels(image);
    let mut calls = tree.iter().enumerate().filter_map(|(i, call)| {
        let setter = direct_call(call)?;
        labels.contains(&setter).then_some((i, setter))
    });
    let (index, setter) = calls
        .next()
        .filter(|_| calls.next().is_none())
        .ok_or("unique role label")?;
    let copy = role_call(&tree, index, avatar.span).ok_or("role ID and span arguments")?;
    let rare = adornments(image, avatar.setter).ok_or("native icon list")?;
    if rare.checked_add(WORD).is_none_or(|end| end > avatar.span) {
        return Err("icon list outside Rich span");
    }
    arguments::forwards(image, setter, 3).map_err(|_| "role label ABI")?;
    let (start, end) = image.function_bounds(setter).ok_or("role label bounds")?;
    let mut accesses = false;
    let mut captures = false;
    let mut moves = 0;
    flow::walk::<()>(image, start, end, |i, state| {
        match i.op {
            Op::Load { mem, size: 8, .. } => {
                accesses |= state.load(mem, 0, 8)
                    == Value::Loaded {
                        from: Holder::Argument(1),
                        offset: rare as i64,
                        size: 8,
                    };
            }
            Op::Store { src, mem, size: 8, .. } if mem.offset == (2 * WORD) as i64 => {
                captures |= state.operand(src) == Value::Argument(2);
            }
            Op::Call(Call::Direct(at))
                if at == copy
                    && state.argument(0) == Value::Argument(0)
                    && state.argument(1) == Value::Argument(1)
                    && state.argument(2) == Value::Constant(avatar.span as u64) =>
            {
                moves += 1;
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if !accesses || !captures || moves != 1 {
        return Err("role label and adornment ownership");
    }
    Ok(Role {
        site: tree[index].ip() as usize,
        setter,
        rare,
    })
}

static ROLE: OnceLock<Role> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

// The original label setter and icon insertion both move the entire span.
// Only augment a span that has no native role dot or other image already.
unsafe fn undecorated(span: *const u8, offset: usize) -> bool {
    // SAFETY: both setters use this verified optional box on the live span.
    let rare = unsafe { span.add(offset).cast::<*const u8>().read_unaligned() };
    if rare.is_null() {
        return true;
    }
    // SAFETY: the first field is the native icon vector read by insertion.
    let [capacity, ptr, len] = unsafe { rare.cast::<[usize; 3]>().read_unaligned() };
    len == 0
        && ptr != 0
        && ptr.is_multiple_of(align_of::<Icon>())
        && capacity <= isize::MAX as usize / size_of::<Icon>()
}

type Bind = extern "C-unwind" fn(*mut u8, *mut u8, u64) -> *mut u8;

extern "C-unwind" fn attach(out: *mut u8, span: *mut u8, role: u64) -> *mut u8 {
    let target = ROLE.get().unwrap();
    // SAFETY: the matched role label call owns its input and returns the output span.
    let original: Bind = unsafe { std::mem::transmute(target.setter) };
    if !extensions::has_visible_slot(extensions::ROLE_MENTION_ICONS) || !extensions::is_snowflake(role) {
        return original(out, span, role);
    }
    let Some(super::Context {
        channel,
        size: Some(size),
    }) = super::ROW.get()
    else {
        return original(out, span, role);
    };
    // SAFETY: inspect the span before either native setter consumes it.
    if !span.is_null()
        && unsafe { undecorated(span, target.rare) }
        && let Ok(Some(url)) = std::panic::catch_unwind(|| state::role_mention_icon(channel, role))
    {
        let mut storage = Vec::new();
        // SAFETY: the original binder consumes the decorated span while storage is alive.
        if let Some(decorated) = unsafe { super::insert(&mut storage, span, &url, size, "mention-icon", 0.0) } {
            return original(out, decorated, role);
        }
    }
    original(out, span, role)
}

pub(in super::super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

pub(super) fn install(image: &Image, inline: usize, avatar: &Target) -> Result<(), String> {
    let target = locate(image, inline, avatar)?;
    replace_direct_call(image, target.site, target.setter, attach as *const () as usize, || {
        ROLE.set(target).map_err(|_| "role mention icons already initialized")
    })?;
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[test]
fn role_mention_icon_preserves_native_dots_and_nonempty_lists() {
    let mut span = [0usize; 2];
    let check = |span: &[usize; 2]| {
        // SAFETY: the second word points to a live three-word list or is null.
        unsafe { undecorated(span.as_ptr().cast(), WORD) }
    };
    assert!(check(&span));
    for (list, empty) in [
        ([0, align_of::<Icon>(), 0], true),
        ([1, align_of::<Icon>(), 1], false),
        ([usize::MAX, align_of::<Icon>(), 0], false),
        ([0, 0, 0], false),
    ] {
        span[1] = list.as_ptr() as usize;
        assert_eq!(check(&span), empty);
    }
}

#[test]
fn role_mention_icon_locates_only_the_typed_id_and_owned_span() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (render, inline) = super::shortcuts::test_message_host(&image);
    let avatar = super::locate(&image, render, inline).expect("native mention avatar");
    let role = locate(&image, inline, &avatar).expect("native role icon label");
    let mut pins = crate::utils::pins::Pins::open(&image, "role_mention_icon");
    pins.address("site", role.site);
    pins.address("setter", role.setter);
    pins.pin("rare_offset", crate::utils::pins::Offset(role.rare));
}
