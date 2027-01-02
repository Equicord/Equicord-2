//! Offline checks for the Rich hit areas, trigger and TooltipView provider.

use super::preview::{Provider, Slot, address, at, button_attach, content_slot, hit_sites, make_site, provider};
use super::{TOOLTIP, WORD, direct_call, functions_referencing, locate, markup_code, stack};
use crate::components::gpui::{locate as gpui, surface_layers};
use crate::utils::image::{Callees, Image};
use crate::utils::pins::{Offset, Pins};
use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};
use std::collections::BTreeSet;

const TRIGGER: &[u8] = b"mana-gpui/src/components/tooltip_trigger.rs";

fn releases_field(code: &[Instruction], field: usize, release: usize) -> bool {
    code.windows(8).any(|p| {
        let [load, test, empty, dec, live, _, ptr, drop] = p else {
            return false;
        };
        direct_call(drop) == Some(release)
            && load.op0_register() == Register::RAX
            && at(load, Register::RAX, field)
            && test.mnemonic() == Mnemonic::Test
            && empty.mnemonic() == Mnemonic::Je
            && empty.near_branch_target() == live.near_branch_target()
            && live.near_branch_target() >= drop.next_ip()
            && dec.code() == Code::Dec_rm64
            && at(dec, Register::RAX, 0)
            && live.mnemonic() == Mnemonic::Jne
            && ptr.mnemonic() == Mnemonic::Lea
            && ptr.op0_register() == Register::RCX
            && at(ptr, Register::RAX, field)
    })
}

fn callees(image: &Image, file: &[u8]) -> BTreeSet<usize> {
    image
        .functions_in_file(file)
        .into_iter()
        .flat_map(|(entry, _)| image.callees(entry, Callees::DIRECT))
        .collect()
}

// Two vector moves carry the four native AnyElement words. Preserve the
// low/high order even if the compiler schedules the second store first.
fn moved(p: &[Instruction], base: Register, from: usize) -> Option<usize> {
    let [low, high, first, second, ..] = p else { return None };
    let (lo, hi) = if low.op0_register() == first.op1_register() {
        (first, second)
    } else {
        (second, first)
    };
    let dest = stack(lo)?;
    ([low, high, lo, hi]
        .iter()
        .all(|i| matches!(i.mnemonic(), Mnemonic::Movups | Mnemonic::Movaps))
        && low.op0_register() == lo.op1_register()
        && high.op0_register() == hi.op1_register()
        && at(low, base, from)
        && at(high, base, from.checked_add(2 * WORD)?)
        && stack(hi)? == dest.checked_add(2 * WORD)?)
    .then_some(dest)
}

// The fourth argument goes into the optional child slot. The null path
// skips the add. The present path moves that same element into Div.children.
fn body_child(image: &Image, body: usize, children: usize) -> Option<usize> {
    let code = markup_code(image, body)?;
    let saved = code
        .iter()
        .find_map(|i| (i.op1_register() == Register::R9).then(|| stack(i))?)?;
    let field = code.iter().enumerate().find_map(|(n, i)| {
        (stack(i) == Some(saved) && i.op0_register() == Register::RCX)
            .then(|| moved(&code[n + 1..], Register::RCX, 0))?
    })?;
    let guard = code.windows(2).position(|p| {
        p[0].code() == Code::Cmp_rm64_imm8
            && p[0].immediate8() == 0
            && stack(&p[0]) == Some(field)
            && p[1].mnemonic() == Mnemonic::Je
    })?;
    let skip = code[guard + 1].near_branch_target();
    let rest = &code[guard + 2..];
    let copy = rest.iter().position(|i| address(i, Register::RAX) == Some(field))?;
    let out = moved(&rest[copy + 1..], Register::RAX, 0)?;
    let site = rest[copy..].iter().position(|i| i.mnemonic() == Mnemonic::Call)? + copy;
    let child = direct_call(&rest[site])?;
    if rest[site].ip() >= skip || !rest[copy..site].iter().any(|i| address(i, Register::R8) == Some(out)) {
        return None;
    }
    let (_, end) = image.function_bounds(child)?;
    let add = markup_code(image, child)?;
    (surface_layers::returns_div(image, child, end)
        && add.windows(3).any(|p| {
            p[0].mnemonic() == Mnemonic::Lea
                && p[0].op0_register() == Register::RCX
                && at(&p[0], Register::RDX, children)
                && p[1].op0_register() == Register::RDX
                && p[1].op1_register() == Register::R8
                && direct_call(&p[2]).is_some()
        }))
    .then_some(child)
}

fn body_site(image: &Image, code: &[Instruction], output: usize) -> Option<usize> {
    let views = image.functions_in_file(b"leyline/src/tooltip_view.rs");
    code.iter().enumerate().find_map(|(site, i)| {
        let body = direct_call(i)?;
        if !views.iter().any(|&(entry, _)| entry == body) {
            return None;
        }
        let args = &code[..site];
        let dest = args.iter().rev().find_map(|i| address(i, Register::R9))?;
        let start = args.iter().rposition(|i| i.mnemonic() == Mnemonic::Call)?;
        args[start..]
            .windows(4)
            .any(|p| moved(p, Register::RBP, output) == Some(dest))
            .then_some(body)
    })
}

#[test]
fn message_link_tooltip_body_proves_the_rich_hit_areas_and_owned_element_endpoints() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let link = locate(&image).expect("typed inline link");
    assert!(link.hover.is_some());
    let labels = functions_referencing(&image, TOOLTIP);
    let mut hits = image
        .functions_in_file(b"leyline/src/rich.rs")
        .into_iter()
        .filter(|(paint, _)| labels.contains(paint))
        .filter_map(|(paint, _)| Some((paint, hit_sites(&image, paint, link.label)?)));
    let (paint, [(first, make, mount), (second, _, _)]) = hits.next().expect("both guarded tooltip hits");
    assert!(hits.next().is_none());
    assert_eq!(hit_sites(&image, paint, link.label + WORD), None);

    let (render, Provider { field, output, release }, drop) = tooltip_owner(&image);
    let code = markup_code(&image, render).unwrap();
    check_provider_contexts(&image, render, &code);
    let body = body_site(&image, &code, output).expect("provider output passed to TooltipView");
    assert_eq!(body_site(&image, &code, output + WORD), None);
    let children = gpui::basics(&image).unwrap().children;
    let child = body_child(&image, body, children).expect("optional native Div child");
    assert_eq!(body_child(&image, body, children + WORD), None);
    assert!(!releases_field(
        &markup_code(&image, drop).unwrap(),
        field + WORD,
        release
    ));

    // The constructor call precedes the mount call and is a plain rel32 call
    // to `make`. The mount call is not.
    for mount in [first, second] {
        let call = make_site(&image, paint, mount, make).expect("direct constructor call");
        assert!(call < mount);
        assert_eq!(make_site(&image, paint, mount, mount), None);
        assert_eq!(make_site(&image, paint, call, make), None);
    }
    let mut pins = Pins::open(&image, "message_link_tooltip_body");
    pins.address("first_hit", first);
    pins.address("second_hit", second);
    pins.address("make", make);
    pins.address("mount", mount);
    pins.address("render", render);
    pins.address("body", body);
    pins.address("child", child);
    pins.address("release", release);
    pins.address("drop", drop);
    pins.pin("provider_offset", Offset(field));
}

// Both provider calls borrow the same render context. The third argument
// is a direct field and the fourth goes through the adjacent owner.
fn check_provider_contexts(image: &Image, render: usize, code: &[Instruction]) {
    use crate::utils::flow::{self, Holder, Root, Value};
    use std::ops::ControlFlow;

    let mut sites = BTreeSet::new();
    for (index, _) in code.iter().enumerate() {
        if provider(&code[index..]).is_some() {
            let call = code[index..].iter().find(|i| i.mnemonic() == Mnemonic::Call).unwrap();
            sites.insert(call.ip() as usize);
        }
    }
    assert_eq!(sites.len(), 2);
    let (_, end) = image.function_bounds(render).unwrap();
    flow::walk(image, render, end, |ins, state| {
        if sites.remove(&ins.at) {
            assert_eq!(
                state.argument(2),
                Value::Loaded {
                    from: Holder::Argument(2),
                    offset: (2 * WORD) as i64,
                    size: WORD as u8,
                }
            );
            assert_eq!(
                state.argument(3),
                Value::Loaded {
                    from: Holder::Loaded {
                        from: Root::Argument(2),
                        offset: WORD as i64
                    },
                    offset: 0,
                    size: WORD as u8,
                }
            );
        }
        ControlFlow::<()>::Continue(())
    });
    assert!(sites.is_empty());
}

fn tooltip_owner(image: &Image) -> (usize, Provider, usize) {
    let mut providers = functions_referencing(image, b"mana-tooltip-shake")
        .into_iter()
        .filter_map(|entry| {
            let code = markup_code(image, entry)?;
            let mut calls = (0..code.len()).filter_map(|i| provider(&code[i..]));
            let first = calls.next()?;
            (first == calls.next()? && calls.next().is_none()).then_some((entry, first))
        });
    let (render, body) = providers.next().expect("both owned tooltip body calls");
    assert!(providers.next().is_none());
    let layer = callees(image, b"leyline/src/tooltip_layer.rs");
    let triggers = callees(image, TRIGGER);
    let mut owners = layer
        .intersection(&triggers)
        .copied()
        .filter(|&entry| markup_code(image, entry).is_some_and(|code| releases_field(&code, body.field, body.release)));
    let drop = owners.next().expect("shared trigger and layer provider cleanup");
    assert!(owners.next().is_none());
    (render, body, drop)
}

// The third argument is an owned Tooltip. On a missing layer, drop
// that very argument. On success, move it into the callback's fourth
// argument. Establish the payload width from the latter path.
fn dispatch(image: &Image, entry: usize, drop: usize) -> Option<usize> {
    let code = markup_code(image, entry)?;
    let slot = code
        .iter()
        .find_map(|i| (i.op1_register() == Register::R8).then(|| stack(i))?)?;
    let empty = code.windows(2).find(|p| {
        p[0].mnemonic() == Mnemonic::Test && p[0].op0_register() == Register::RAX && p[1].mnemonic() == Mnemonic::Je
    })?[1]
        .near_branch_target();
    let fail = code.iter().position(|i| i.ip() == empty)?;
    if !code[fail..]
        .windows(2)
        .any(|p| p[0].op0_register() == Register::RCX && stack(&p[0]) == Some(slot) && direct_call(&p[1]) == Some(drop))
    {
        return None;
    }
    let move_at = code[..fail].windows(4).position(|p| {
        p[0].code() == Code::Mov_r32_imm32
            && p[0].op0_register() == Register::R8D
            && p[1].op0_register() == Register::RCX
            && p[2].op0_register() == Register::RDX
            && stack(&p[2]) == Some(slot)
            && direct_call(&p[3]).is_some()
    })?;
    let moved = code[move_at + 1].op1_register();
    code[move_at + 4..fail]
        .windows(2)
        .any(|p| p[0].op0_register() == Register::R9 && p[0].op1_register() == moved && p[1].code() == Code::Call_rm64)
        .then_some(code[move_at].immediate32() as usize)
}

// Follow the retained Rc pair from an argument of the delayed hover
// callback into the field consumed by both TooltipView render paths.
fn retained_argument(code: &[Instruction], send: usize, width: usize, provider: &Provider) -> Option<usize> {
    let site = code.iter().position(|i| direct_call(i) == Some(send))?;
    let copy = code[..site].windows(4).rposition(|p| {
        address(&p[0], Register::RDX).is_some()
            && p[1].code() == Code::Mov_r32_imm32
            && p[1].op0_register() == Register::R8D
            && p[1].immediate32() as usize == width
            && p[2].op0_register() == Register::RCX
            && direct_call(&p[3]).is_some()
    })?;
    let slot = stack(&code[copy])?.checked_add(provider.field)?;
    let dest = code[copy + 2].op1_register();
    if !code[copy + 4..site]
        .iter()
        .any(|i| i.op0_register() == Register::R8 && i.op1_register() == dest)
    {
        return None;
    }
    let replace = code[..copy].windows(6).position(|p| {
        p[0].code() == Code::Dec_rm64
            && at(&p[0], Register::RAX, 0)
            && p[1].mnemonic() == Mnemonic::Jne
            && address(&p[3], Register::RCX) == Some(slot)
            && direct_call(&p[4]) == Some(provider.release)
    })?;
    let stored = code.iter().find(|i| i.ip() == code[replace + 1].near_branch_target())?;
    if stored.mnemonic() != Mnemonic::Movups || stack(stored)? != slot {
        return None;
    }
    let args = code
        .iter()
        .take_while(|i| i.mnemonic() != Mnemonic::Call)
        .find(|i| {
            i.mnemonic() == Mnemonic::Mov && i.op1_register() == Register::RDX && i.op0_register() != Register::None
        })?
        .op0_register();
    code[..replace].windows(7).find_map(|p| {
        let [arg, data, test, skip, retain, _, pair] = p else {
            return None;
        };
        (arg.op0_register() == Register::RAX
            && arg.memory_base() == args
            && data.op0_register() == Register::RCX
            && at(data, Register::RAX, 0)
            && test.mnemonic() == Mnemonic::Test
            && skip.near_branch_target() == stored.ip()
            && retain.code() == Code::Inc_rm64
            && at(retain, Register::RCX, 0)
            && pair.mnemonic() == Mnemonic::Movups
            && at(pair, Register::RAX, 0)
            && pair.op0_register() == stored.op1_register())
        .then_some(arg.memory_displacement64() as usize)
    })
}

// The callback passes &capture.provider in its argument record. Its
// destructor drops the original provider at that same field, including
// when the trigger disappears before the callback ever runs.
fn captured_provider(
    image: &Image,
    callback: usize,
    hover: usize,
    arg: usize,
    release: usize,
) -> Option<(usize, usize)> {
    let code = markup_code(image, callback)?;
    let site = code.iter().position(|i| direct_call(i) == Some(hover))?;
    let args = code.get(site.checked_sub(1)?)?;
    if args.mnemonic() != Mnemonic::Lea || args.op0_register() != Register::RDX || args.memory_base() != Register::RSP {
        return None;
    }
    let offset = (args.memory_displacement64() as usize).checked_add(arg)?;
    let pair = code[..site].windows(2).find(|p| {
        p[0].mnemonic() == Mnemonic::Lea
            && p[0].memory_base() == Register::RCX
            && p[0].op0_register() == p[1].op1_register()
            && at(&p[1], Register::RSP, offset)
    })?;
    let field = pair[0].memory_displacement64() as usize;
    image.pointer_refs(callback).into_iter().find_map(|slot| {
        if image.read_uint(slot + WORD, WORD)? != callback {
            return None;
        }
        let destroy = image.read_uint(slot.checked_sub(4 * WORD)?, WORD)?;
        let payload = *image.callees(destroy, Callees::DIRECT).first()?;
        releases_field(&markup_code(image, payload)?, field, release).then_some((field, payload))
    })
}

struct Delayed {
    callback: usize,
    field: usize,
    payload: usize,
    hover: usize,
    send: usize,
    width: usize,
    arg: usize,
}

fn delayed(image: &Image, body: &Provider, drop: usize) -> Delayed {
    let sends: BTreeSet<_> = image
        .callers(drop)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let mut paths = image.functions_in_file(TRIGGER).into_iter().filter_map(|(hover, _)| {
        let send = image
            .callees(hover, Callees::DIRECT)
            .into_iter()
            .find(|to| sends.contains(to))?;
        let width = dispatch(image, send, drop)?;
        let arg = retained_argument(&markup_code(image, hover)?, send, width, body)?;
        Some((hover, send, width, arg))
    });
    let (hover, send, width, arg) = paths.next().expect("provider cloned into owned Tooltip");
    assert!(paths.next().is_none());
    let mut callbacks = image.callers(hover).into_iter().filter_map(|site| {
        let callback = image.function_start(site)?;
        Some((callback, captured_provider(image, callback, hover, arg, body.release)?))
    });
    let (callback, (field, payload)) = callbacks.next().expect("captured trigger provider and destructor");
    assert!(callbacks.next().is_none());
    Delayed {
        callback,
        field,
        payload,
        hover,
        send,
        width,
        arg,
    }
}

#[test]
fn message_link_tooltip_handoff_retains_the_provider_and_cleans_up_undelivered_content() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (_, body, drop) = tooltip_owner(&image);
    let Delayed {
        callback,
        field,
        payload,
        hover,
        send,
        width,
        arg,
    } = delayed(&image, &body, drop);
    assert_eq!(
        captured_provider(&image, callback, hover, arg + WORD, body.release),
        None
    );
    assert_eq!(
        retained_argument(&markup_code(&image, hover).unwrap(), send, width + WORD, &body),
        None
    );
    assert_eq!(dispatch(&image, send, body.release), None);
    let mut pins = Pins::open(&image, "message_link_tooltip_handoff");
    pins.address("callback", callback);
    pins.address("drop_payload", payload);
    pins.address("hover", hover);
    pins.address("dispatch", send);
    pins.pin("capture_offset", Offset(field));
    pins.pin("tooltip_size", crate::utils::pins::Size(width));
}

// The element returned to Rich supplies its own prepaint method. Follow
// its forwarding thunk to the implementation that captures our callback.
fn prepaint(image: &Image, pack: usize, callback: usize) -> Option<(usize, usize)> {
    let code = markup_code(image, pack)?;
    let table = code.windows(2).find_map(|p| {
        (p[0].mnemonic() == Mnemonic::Lea
            && p[0].is_ip_rel_memory_operand()
            && p[0].op0_register() == p[1].op1_register()
            && p[1].memory_displacement64() as usize == 2 * WORD)
            .then(|| p[0].ip_rel_memory_address() as usize)
    })?;
    let method = image.read_uint(table + 5 * WORD, WORD)?;
    let jump = Decoder::with_ip(64, image.read(method, 16)?, method as u64, DecoderOptions::NONE).decode();
    if !jump.is_jmp_short_or_near() {
        return None;
    }
    let calls = image.callees(jump.near_branch_target() as usize, Callees::DIRECT);
    image.pointer_refs(callback).into_iter().find_map(|slot| {
        if image.read_uint(slot + WORD, WORD)? != callback {
            return None;
        }
        let capture = slot.checked_sub(4 * WORD)?;
        image.lea_refs(capture).into_iter().find_map(|site| {
            let paint = image.function_start(site)?;
            calls.contains(&paint).then_some((paint, site))
        })
    })
}

// Prepaint moves the payload out of the element and marks it empty.
// An existing handler drops the local copy. Otherwise the tag and
// remaining bytes move into the callback behind both Rc counters.
fn take_payload(code: &[Instruction], site: usize, drop: usize) -> Option<(usize, usize)> {
    let table = code.iter().position(|i| i.ip() as usize == site)?;
    let release = code[..table].iter().position(|i| direct_call(i) == Some(drop))?;
    let [source, local, size, dest, copy, clear] = code[..release].windows(6).find(|p| {
        p[0].mnemonic() == Mnemonic::Lea
            && p[0].op0_register() == Register::RDX
            && p[2].code() == Code::Mov_r32_imm32
            && p[2].op0_register() == Register::R8D
            && direct_call(&p[4]).is_some()
            && p[5].code() == Code::Mov_rm32_imm32
            && p[5].immediate32() == u32::MAX
    })?
    else {
        return None;
    };
    let element = source.memory_base();
    let offset = source.memory_displacement64() as usize;
    let width = size.immediate32() as usize;
    if !at(clear, element, offset)
        || dest.op1_register() != local.op0_register()
        || code[release - 1].op1_register() != local.op0_register()
    {
        return None;
    }
    let copy = direct_call(copy)?;
    let rest = &code[release + 1..table];
    let tag = size_of::<u32>();
    let first = rest.windows(4).position(|p| {
        p[0].op0_register() == Register::RDX
            && at(&p[0], element, offset + tag)
            && p[2].code() == Code::Mov_r32_imm32
            && p[2].immediate32() as usize + tag == width
            && direct_call(&p[3]) == Some(copy)
    })?;
    let branch = rest.get(first.checked_sub(1)?)?;
    if stack(branch)? != stack(local)?
        || !code[..release]
            .iter()
            .any(|i| i.mnemonic() == Mnemonic::Je && i.near_branch_target() == branch.ip())
    {
        return None;
    }
    let tmp = address(&rest[first + 1], Register::RCX)?;
    let [to, _, _, _, strong, weak, discriminant] = rest[first + 4..].windows(7).find(|p| {
        address(&p[1], Register::RDX) == Some(tmp)
            && p[2].code() == Code::Mov_r32_imm32
            && p[2].immediate32() as usize + tag == width
            && direct_call(&p[3]) == Some(copy)
    })?
    else {
        return None;
    };
    let rc = stack(strong)?;
    let body = rc.checked_add(2 * WORD)?;
    if stack(weak)? != rc + WORD
        || ![strong, weak]
            .iter()
            .all(|i| i.code() == Code::Mov_rm64_imm32 && i.immediate32() == 1)
        || stack(discriminant)? != body
        || discriminant.op1_register() != branch.op0_register()
        || address(to, Register::RCX)? != body + tag
    {
        return None;
    }
    let [from, amount, _, finish, owner] = rest.last_chunk::<5>()?;
    (address(from, Register::RDX)? == rc
        && amount.code() == Code::Mov_r32_imm32
        && amount.immediate32() as usize == width + 3 * WORD
        && direct_call(finish)? == copy
        && stack(owner)? == rc
        && stack(code.get(table + 1)?)? == rc + WORD)
        .then_some((offset, width))
}

// Track the provider pair backwards from payload+field through the
// staging slot to the mount's borrowed input and its options constructor.
fn vector_source(code: &[Instruction], target: Register, offset: usize, source: Register) -> Option<usize> {
    let mut pairs = code.windows(2).filter(|p| {
        [p[0], p[1]]
            .iter()
            .all(|i| matches!(i.mnemonic(), Mnemonic::Movups | Mnemonic::Movaps))
            && p[0].memory_base() == source
            && p[0].op0_register() == p[1].op1_register()
            && at(&p[1], target, offset)
    });
    let [load, _] = pairs.next()? else { return None };
    pairs.next().is_none().then_some(load.memory_displacement64() as usize)
}

#[test]
fn message_link_tooltip_prepaint_moves_the_owned_trigger_or_releases_its_payload() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (_, body, drop) = tooltip_owner(&image);
    let delayed = delayed(&image, &body, drop);
    let link = locate(&image).expect("typed message link");
    let labels = functions_referencing(&image, TOOLTIP);
    let [(_, make, mount), _] = image
        .functions_in_file(b"leyline/src/rich.rs")
        .into_iter()
        .filter(|(paint, _)| labels.contains(paint))
        .find_map(|(paint, _)| hit_sites(&image, paint, link.label))
        .expect("both rich trigger constructors");
    let code = markup_code(&image, mount).unwrap();
    let (index, pack, paint, site) = code
        .iter()
        .enumerate()
        .find_map(|(index, i)| {
            let pack = direct_call(i)?;
            let (paint, site) = prepaint(&image, pack, delayed.callback)?;
            Some((index, pack, paint, site))
        })
        .expect("trigger element prepaint capturing the delayed callback");
    let handler = markup_code(&image, paint).unwrap();
    let (offset, width) = take_payload(&handler, site, delayed.payload).expect("disarm, release or capture");
    assert_eq!(take_payload(&handler, site, drop), None);
    assert!(delayed.field + 2 * WORD <= width);
    let [source, bytes, out, copy, _, _, input] = &code[index - 7..index] else {
        unreachable!()
    };
    let element = address(source, Register::RDX).expect("element source");
    assert_eq!(input.op0_register(), Register::RDX);
    assert_eq!(out.op1_register(), input.op1_register());
    assert!(offset + width <= bytes.immediate32() as usize);
    let payload = code[..index]
        .windows(4)
        .find_map(|p| {
            (address(&p[0], Register::RCX) == Some(element + offset)
                && p[2].code() == Code::Mov_r32_imm32
                && p[2].immediate32() as usize == width
                && direct_call(&p[3]).is_some()
                && direct_call(&p[3]) == direct_call(copy))
            .then(|| address(&p[1], Register::RDX))?
        })
        .expect("payload moved into the prepainted element");
    let constructor = markup_code(&image, make).unwrap();
    let origin = |field| {
        let staged = vector_source(&code[..index], Register::RBP, payload + field, Register::RBP)?;
        let trigger = vector_source(&code[..index], Register::RBP, staged, Register::RDX)?;
        let options = vector_source(&constructor, Register::RSI, trigger, Register::R8)?;
        Some((trigger, options))
    };
    let (trigger, options) = origin(delayed.field).expect("body provider from trigger options");
    assert_eq!(origin(delayed.field + WORD), None);
    // The runtime finds the same pair from the Leyline content tooltip.
    let slot = content_slot(&image, make).expect("content builder pair");
    assert_eq!((slot.input, slot.trigger), (options, trigger));
    assert!(slot.text + size_of::<crate::api::SharedString>() <= slot.trigger);
    let (button, attach) = button_attach(&image, slot).expect("Mana button tooltip attach");
    let wider = Slot {
        trigger: 0x1000,
        ..slot
    };
    assert_eq!(button_attach(&image, wider), None);
    let mut pins = Pins::open(&image, "message_link_tooltip_prepaint");
    pins.address("pack", pack);
    pins.address("prepaint", paint);
    pins.pin("payload_offset", Offset(offset));
    pins.pin("payload_size", crate::utils::pins::Size(width));
    pins.pin("trigger_offset", Offset(trigger));
    pins.pin("options_offset", Offset(options));
    pins.pin("text_offset", Offset(slot.text));
    pins.address("button_attach_site", button);
    pins.address("button_attach", attach);
}
