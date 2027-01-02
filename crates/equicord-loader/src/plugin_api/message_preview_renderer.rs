//! Locate the native preview entry. A preview mutably borrows the mounted
//! pane's ChatState even when the target Message is already in the client
//! cache. Every address comes from string, panic location or call graph
//! anchors and is checked against the live row ownership.

use std::ops::ControlFlow;

use super::{WORD, direct_call, functions_referencing, markup_code};
#[cfg(test)]
use crate::plugin_api::message_decorations::{locate_message_row_render, locate_row_fields, spoiler_pane};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op, Target};
#[cfg(test)]
use crate::utils::pins::{Offset, Pins};
use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};

// RowCx::as_any returns the original borrow and a second vtable. Follow
// Any::type_id on that table, independently of the preview downcast.
fn row_type(image: &Image, context: usize) -> Option<&[u8]> {
    let method = |table: usize| {
        let at = image.read_uint(table + 3 * WORD, WORD)?;
        Some(
            Decoder::with_ip(64, image.read(at, 32)?, at as u64, DecoderOptions::NONE)
                .into_iter()
                .take_while(|i| i.mnemonic() != Mnemonic::Ret)
                .collect::<Vec<_>>(),
        )
    };
    let returns_self = |i: &Instruction| {
        i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::RAX && i.op1_register() == Register::RCX
    };
    let any = method(context)?;
    let [data, table] = any.as_slice() else { return None };
    if !returns_self(data)
        || table.mnemonic() != Mnemonic::Lea
        || table.op0_register() != Register::RDX
        || !table.is_ip_rel_memory_operand()
    {
        return None;
    }
    let identity = method(table.ip_rel_memory_address() as usize)?;
    let [out, value, write] = identity.as_slice() else {
        return None;
    };
    if !returns_self(out)
        || value.mnemonic() != Mnemonic::Movups
        || !value.is_ip_rel_memory_operand()
        || write.mnemonic() != Mnemonic::Movups
        || write.memory_base() != Register::RCX
        || write.memory_displacement64() != 0
        || write.op1_register() != value.op0_register()
    {
        return None;
    }
    image.read(value.ip_rel_memory_address() as usize, 16)
}

fn accepts_context(image: &Image, check: usize, expected: &[u8]) -> bool {
    let Some(code) = markup_code(image, check) else {
        return false;
    };
    let calls = code.iter().filter(|i| {
        i.code() == Code::Mov_r64_rm64
            && i.op0_register() == Register::RAX
            && i.memory_base() == Register::RDX
            && i.memory_displacement64() as usize == 3 * WORD
    });
    calls.count() == 2
        && code.iter().any(|i| {
            i.mnemonic() == Mnemonic::Pcmpeqb
                && i.is_ip_rel_memory_operand()
                && image.read(i.ip_rel_memory_address() as usize, 16) == Some(expected)
        })
}

// The fifth argument is an optional, already prepared row. Only the
// null branch may borrow our locally owned Message with no prepared row.
fn unprepared(image: &Image, entry: usize, check: usize) -> Option<usize> {
    let (_, end) = image.function_bounds(entry)?;
    let mut checked = false;
    let mut branch = None;
    flow::walk(image, entry, end, |ins, state| {
        if let Op::Call(Target::Direct(to)) = ins.op {
            if to == check {
                checked = state.argument(0) == Value::Argument(1) && state.argument(1) == Value::Argument(2);
            } else if branch.is_some_and(|at| ins.at >= at) {
                return ControlFlow::Break(
                    (state.argument(0) == Value::Argument(0)
                        && state.argument(1) == Value::Constant(0)
                        && matches!(state.argument(2), Value::Stack(_)))
                    .then_some(to),
                );
            }
        }
        if checked
            && let Op::Branch(at) = ins.op
            && let Some(test) = state.test(ins)
            && test.cond == Cond::Equal
            && test.lhs == Value::Argument(4)
            && (test.rhs == Value::Constant(0) || test.and && test.rhs == test.lhs)
        {
            branch = Some(at);
        }
        ControlFlow::Continue(())
    })?
}

// The unprepared branch passes the same borrowed context, its first
// option field (the message) and the original App to prepared.rs.
fn prepared(image: &Image, renderer: usize) -> Option<usize> {
    let (_, end) = image.function_bounds(renderer)?;
    let candidates = image.functions_in_file(b"discord-desktop-chat/src/chat/prepared.rs");
    let message = Value::Loaded {
        from: Holder::Argument(2),
        offset: 0,
        size: WORD as u8,
    };
    flow::walk(image, renderer, end, |ins, state| {
        if let Op::Call(Target::Direct(to)) = ins.op
            && candidates.iter().any(|&(start, _)| start == to)
            && state.argument(0) == Value::Argument(1)
            && state.argument(1) == message
            && state.argument(3) == Value::Argument(5)
        {
            return ControlFlow::Break(to);
        }
        ControlFlow::Continue(())
    })
}

// Empty and expired Weak values converge on a new Rc. Only the live
// increment skips initialization and returns the original allocation.
fn substitutes_expired_state(code: &[Instruction]) -> bool {
    let field = |i: &Instruction, base, offset| {
        i.memory_base() == base && i.memory_displacement64() == offset && i.memory_index() == Register::None
    };
    code.windows(10).any(|p| {
        let state = p[0].op0_register();
        let count = p[3].op0_register();
        if p[0].code() != Code::Mov_r64_rm64
            || !field(&p[0], Register::RCX, 0)
            || p[1].code() != Code::Cmp_rm64_imm8
            || p[1].op0_register() != state
            || p[1].immediate8() != 255
            || p[2].mnemonic() != Mnemonic::Je
            || p[2].near_branch_target() != p[9].next_ip()
            || p[3].code() != Code::Mov_r64_rm64
            || !field(&p[3], state, 0)
            || p[4].mnemonic() != Mnemonic::Test
            || p[4].op0_register() != count
            || p[4].op1_register() != count
            || p[5].mnemonic() != Mnemonic::Je
            || p[5].near_branch_target() != p[2].near_branch_target()
            || p[6].mnemonic() != Mnemonic::Inc
            || p[6].op0_register() != count
            || p[7].code() != Code::Mov_rm64_r64
            || !field(&p[7], state, 0)
            || p[7].op1_register() != count
            || p[8].mnemonic() != Mnemonic::Jne
            || p[9].mnemonic() != Mnemonic::Ud2
        {
            return false;
        }
        let live = p[8].near_branch_target();
        code.iter().any(|i| {
            i.ip() == live
                && i.mnemonic() == Mnemonic::Mov
                && i.op0_register() == Register::RAX
                && i.op1_register() == state
        }) && code.windows(2).any(|pair| {
            pair[0].ip() >= p[9].next_ip()
                && pair[1].ip() < live
                && pair
                    .iter()
                    .all(|i| i.code() == Code::Mov_rm64_r64 && i.op1_register() == count)
                && field(&pair[0], state, 0)
                && field(&pair[1], state, WORD as u64)
        })
    })
}

fn borrows_chat_state(image: &Image, prepare: usize, weak: usize, borrow: usize, id: usize) -> Option<(usize, usize)> {
    let code = markup_code(image, prepare)?;
    let [_, upgrade, _, free, reject, exclusive] = code.windows(6).find(|p| {
        p[0].mnemonic() == Mnemonic::Add
            && p[0].op0_register() == Register::RCX
            && p[0].immediate32() as usize == weak
            && direct_call(&p[1]).is_some()
    })?
    else {
        return None;
    };
    let flag = |i: &Instruction| i.memory_base() == Register::RAX && i.memory_displacement64() as usize == borrow;
    if free.code() != Code::Cmp_rm64_imm8
        || !flag(free)
        || free.immediate8() != 0
        || reject.mnemonic() != Mnemonic::Jne
        || exclusive.code() != Code::Mov_rm64_imm32
        || !flag(exclusive)
        || exclusive.immediate32() != u32::MAX
    {
        return None;
    }
    let upgrade = direct_call(upgrade)?;
    let (_, end) = image.function_bounds(prepare)?;
    let owned_id = Value::Loaded {
        from: Holder::Argument(1),
        offset: id.checked_sub(2 * WORD)? as i64,
        size: WORD as u8,
    };
    flow::walk(image, prepare, end, |ins, state| {
        if let Op::Call(Target::Direct(to)) = ins.op
            && ins.at > exclusive.ip() as usize
            && ins.at < reject.near_branch_target() as usize
            && state.argument(3) == owned_id
        {
            return ControlFlow::Break((to, upgrade));
        }
        ControlFlow::Continue(())
    })
}

// An accessory clones the live RowCx by value. Its first two calls take
// &mut copy and &copy.chat_state respectively. Only accept the drop from
// the mounted context's vtable when it consumes that exact stack slot.
fn paired_row(image: &Image, entry: usize, weak: usize, upgrade: usize, drop_row: usize) -> Option<(usize, usize)> {
    let (_, end) = image.function_bounds(entry)?;
    let mut calls = Vec::new();
    flow::walk::<()>(image, entry, end, |ins, state| {
        if let Op::Call(Target::Direct(to)) = ins.op {
            calls.push((to, state.argument(0), state.argument(1), ins.at));
        }
        ControlFlow::Continue(())
    });
    let [
        (clone, Value::Stack(copy), Value::Argument(1), _),
        (read, Value::Stack(field), _, _),
        (_, _, _, at),
        rest @ ..,
    ] = calls.as_slice()
    else {
        return None;
    };
    if *read != upgrade || copy.checked_add(weak as i64)? != *field {
        return None;
    }
    let mut drops = rest.iter().filter(|&&(to, ..)| to == drop_row);
    let (_, dest, _, _) = drops.next()?;
    (*dest == Value::Stack(*copy) && drops.next().is_none()).then_some((*clone, *at))
}

// The helper can synthesize an empty ChatState for an expired Weak. Its
// return value alone is never proof of a live pane. Track the owned Rc
// through release separately from the drop of the copied RowCx.
fn releases_state(image: &Image, entry: usize, upgrade: usize, borrow: usize, release: usize) -> Option<usize> {
    let code = markup_code(image, entry)?;
    let at = code.iter().position(|i| direct_call(i) == Some(upgrade))?;
    let mut after = code[at + 1..].iter().filter(|i| i.mnemonic() != Mnemonic::Nop);
    let save = after.next()?;
    let flag = after.next()?;
    let slot = super::stack(save)?;
    if save.code() != Code::Mov_rm64_r64
        || save.op1_register() != Register::RAX
        || flag.code() != Code::Mov_r64_rm64
        || flag.memory_base() != Register::RAX
        || flag.memory_displacement64() as usize != borrow
    {
        return None;
    }
    let [restore, dec, live, ptr, drop] = code.windows(5).find(|p| p[4].ip() as usize == release)? else {
        return None;
    };
    (restore.code() == Code::Mov_rm64_r64
        && restore.memory_base() == Register::RAX
        && restore.memory_displacement64() as usize == borrow
        && restore.op1_register() == flag.op0_register()
        && dec.code() == Code::Dec_rm64
        && dec.memory_base() == Register::RAX
        && dec.memory_displacement64() == 0
        && live.mnemonic() == Mnemonic::Jne
        && live.near_branch_target() >= drop.next_ip()
        && ptr.mnemonic() == Mnemonic::Lea
        && ptr.op0_register() == Register::RCX
        && super::stack(ptr) == Some(slot))
    .then(|| direct_call(drop))?
}

// Both preview_row and accessories read the account key from the same
// field of RowCx. The renderer's App is the last of six arguments.
fn session_keys(image: &Image, render: usize) -> Option<(usize, usize, usize)> {
    let (_, end) = image.function_bounds(render)?;
    flow::walk(image, render, end, |ins, state| {
        if let Op::Call(Target::Direct(to)) = ins.op
            && let Value::Loaded {
                from:
                    Holder::Loaded {
                        from: Root::Argument(1),
                        offset: owner,
                    },
                offset: key,
                size: 8,
            } = state.argument(0)
            && owner >= 0
            && key >= 0
            && state.argument(1)
                == (Value::Loaded {
                    from: Holder::Loaded {
                        from: Root::Argument(1),
                        offset: owner,
                    },
                    offset: key + WORD as i64,
                    size: 8,
                })
            && state.argument(2) == Value::Argument(5)
        {
            return ControlFlow::Break((to, owner as usize, key as usize));
        }
        ControlFlow::Continue(())
    })
}

// The public accessor retries on a missing session. Only the first call
// checks both identity words. Its null result must stop a delayed preview
// before it can enter the retry path.
fn exact_session(image: &Image, accessor: usize, client: usize) -> Option<usize> {
    let code = markup_code(image, accessor)?;
    let first = code.iter().position(|i| direct_call(i).is_some())?;
    let strict = direct_call(&code[first])?;
    let next = code.get(first + 3)?;
    let retry = code[first + 1..].iter().find(|i| direct_call(i).is_some())?;
    if code[first + 2].mnemonic() != Mnemonic::Test
        || code[first + 2].op0_register() != Register::RAX
        || next.mnemonic() != Mnemonic::Jne
        || next.near_branch_target() <= retry.ip()
    {
        return None;
    }
    let member = Decoder::with_ip(64, image.read(client, 16)?, client as u64, DecoderOptions::NONE).decode();
    if member.mnemonic() != Mnemonic::Lea
        || member.op0_register() != Register::RAX
        || member.memory_base() != Register::RCX
    {
        return None;
    }
    let code = markup_code(image, strict)?;
    let [client_ptr, first, read, second, compare, clear, combine, select] = code.windows(8).find(|p| {
        p[0].mnemonic() == Mnemonic::Lea && p[2].mnemonic() == Mnemonic::Call && p[7].mnemonic() == Mnemonic::Cmove
    })?
    else {
        return None;
    };
    let preserved = |saved: Register, arg| {
        code.iter()
            .take_while(|i| i.mnemonic() != Mnemonic::Call)
            .any(|i| i.op0_register() == saved && i.op1_register() == arg)
    };
    (direct_call(read).is_some()
        && client_ptr.op0_register() == Register::RCX
        && client_ptr.memory_base() == Register::RAX
        && client_ptr.memory_displacement64() == member.memory_displacement64()
        && first.mnemonic() == Mnemonic::Xor
        && first.memory_base() == Register::RAX
        && preserved(first.op0_register(), Register::RCX)
        && second.op1_register() == Register::RAX
        && compare.mnemonic() == Mnemonic::Xor
        && compare.op0_register() == second.op0_register()
        && preserved(compare.op1_register(), Register::RDX)
        && clear.mnemonic() == Mnemonic::Xor
        && clear.op0_register() == Register::EAX
        && clear.op1_register() == Register::EAX
        && combine.mnemonic() == Mnemonic::Or
        && combine.op0_register() == compare.op0_register()
        && combine.op1_register() == first.op0_register()
        && select.op0_register() == Register::RAX)
        .then_some(strict)
}

// The hover renderer takes an options record by pointer. Prove that the
// two optional Rc fields are tested before their locked increments, that
// the display mode feeds a bounded jump table and that the fifth argument
// (the Window, as the provider passes it) is only forwarded once, with the
// App. Returns the optional field offsets.
fn options_guards(image: &Image, render: usize) -> Option<[usize; 2]> {
    let code = markup_code(image, render)?;
    let reads = |i: &Instruction, offset: usize| {
        i.code() == Code::Mov_r64_rm64
            && i.memory_index() == Register::None
            && i.memory_displacement64() as usize == offset
    };
    let guarded = |offset: usize| {
        code.windows(4).any(|p| {
            let [load, test, first, second] = p else { return false };
            let skip = if first.mnemonic() == Mnemonic::Je {
                first
            } else {
                second
            };
            reads(load, offset)
                && test.mnemonic() == Mnemonic::Test
                && test.op0_register() == load.op0_register()
                && test.op1_register() == load.op0_register()
                && skip.mnemonic() == Mnemonic::Je
                && skip.near_branch_target() > skip.ip()
        })
    };
    let bounded = code
        .windows(2)
        .any(|p| p[0].code() == Code::Cmp_rm32_imm8 && p[0].immediate8() == 6 && p[1].mnemonic() == Mnemonic::Ja);
    // Stack argument four sits right above the shadow space and the frame.
    let frame = code.iter().find_map(|i| {
        (i.mnemonic() == Mnemonic::Sub && i.op0_register() == Register::RSP).then(|| i.immediate32() as usize)
    })?;
    let pushes = code.iter().take_while(|i| i.mnemonic() == Mnemonic::Push).count();
    let rbp = code.iter().find_map(|i| {
        (i.mnemonic() == Mnemonic::Lea && i.op0_register() == Register::RBP && i.memory_base() == Register::RSP)
            .then(|| i.memory_displacement64() as usize)
    })?;
    let aux = frame.checked_sub(rbp)? + pushes * WORD + 5 * WORD;
    let loads = code
        .iter()
        .filter(|i| {
            i.code() == Code::Mov_r64_rm64
                && i.memory_base() == Register::RBP
                && i.memory_displacement64() as usize == aux
        })
        .count();
    let forwarded = loads == 1;
    (guarded(0x10) && guarded(0x28) && bounded && forwarded).then_some([0x10, 0x28])
}

/// Everything the preview runtime and the pins need from the native code.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Native {
    pub entry: usize,
    pub render: usize,
    pub prepare: usize,
    pub lookup: usize,
    pub accessory: usize,
    pub clone_row: usize,
    pub drop_row: usize,
    pub upgrade: usize,
    pub drop_state: usize,
    pub session: usize,
    pub strict: usize,
    pub client: usize,
    pub owner: usize,
    pub key: usize,
    pub optional: [usize; 2],
}

/// `row` is `(vtable, weak, borrow)` from the spoiler pane layout and `id`
/// the Message ID field offset inside its Arc.
pub(super) fn locate(image: &Image, row: (usize, usize, usize), id: usize) -> Result<Native, String> {
    let (context, weak, borrow) = row;
    let fail = |what: &str| format!("native preview: {what}");
    let kind = row_type(image, context).ok_or_else(|| fail("mounted row type"))?;
    let checks = functions_referencing(image, b"row contextmessage preview");
    let mut routes = functions_referencing(image, b"preview_row")
        .into_iter()
        .filter_map(|entry| {
            let check = *image.callees(entry, Callees::DIRECT).first()?;
            if !checks.contains(&check) || !accepts_context(image, check, kind) {
                return None;
            }
            Some((entry, unprepared(image, entry, check)?))
        });
    let (entry, show) = routes
        .next()
        .ok_or_else(|| fail("typed entry without a prepared message"))?;
    if routes.next().is_some() {
        return Err(fail("ambiguous entry"));
    }
    let hover = functions_referencing(image, b"preview-row-hover");
    let preview = image.functions_in_file(b"discord-desktop-chat/src/chat/preview_row.rs");
    let mut renderers = image
        .callees(show, Callees::DIRECT)
        .into_iter()
        .flat_map(|wrapper| image.callees(wrapper, Callees::DIRECT))
        .filter(|to| hover.contains(to));
    let render = renderers.next().ok_or_else(|| fail("hover renderer"))?;
    if renderers.next().is_some() || !preview.iter().any(|&(start, _)| start == render) {
        return Err(fail("hover renderer outside preview_row.rs"));
    }
    let prepare = prepared(image, render).ok_or_else(|| fail("unprepared native message"))?;
    let (lookup, upgrade) =
        borrows_chat_state(image, prepare, weak, borrow, id).ok_or_else(|| fail("ChatState borrow"))?;
    if !substitutes_expired_state(&markup_code(image, upgrade).ok_or_else(|| fail("upgrade code"))?) {
        return Err(fail("weak upgrade"));
    }
    let drop_row = image.read_uint(context, WORD).ok_or_else(|| fail("RowCx drop glue"))?;
    let mut pairs = image
        .functions_in_file(b"discord-desktop-chat/src/ui/accessories.rs")
        .into_iter()
        .filter(|&(entry, _)| image.callees(entry, Callees::DIRECT).contains(&drop_row))
        .filter_map(|(entry, _)| {
            let (clone, release) = paired_row(image, entry, weak, upgrade, drop_row)?;
            let drop_state = releases_state(image, entry, upgrade, borrow, release)?;
            Some((entry, clone, drop_state))
        });
    let (accessory, clone_row, drop_state) = pairs.next().ok_or_else(|| fail("paired RowCx clone and release"))?;
    if pairs.next().is_some() {
        return Err(fail("ambiguous accessory"));
    }
    let (session, owner, key) = session_keys(image, render).ok_or_else(|| fail("session keys"))?;
    let code = markup_code(image, accessory).ok_or_else(|| fail("accessory code"))?;
    let client = code
        .windows(7)
        .find_map(|p| {
            let [low, high, _, get, _, pass, read] = p else {
                return None;
            };
            (direct_call(get) == Some(session)
                && low.memory_base() == high.memory_base()
                && low.memory_displacement64() as usize == key
                && high.memory_displacement64() as usize == key + WORD
                && pass.op0_register() == Register::RCX
                && pass.op1_register() == Register::RAX)
                .then(|| direct_call(read))?
        })
        .ok_or_else(|| fail("session client"))?;
    if !image.callees(render, Callees::DIRECT).contains(&client) {
        return Err(fail("renderer client"));
    }
    let strict = exact_session(image, session, client).ok_or_else(|| fail("exact session"))?;
    if exact_session(image, strict, client).is_some() || exact_session(image, session, drop_row).is_some() {
        return Err(fail("exact session ambiguity"));
    }
    arguments::forwards(image, strict, 3).map_err(|e| e.describe("native exact session"))?;
    arguments::forwards_leaf(image, client, 1).map_err(|e| e.describe("native session client"))?;
    // The same copy operation constructs the typed descriptor used by
    // MessageRow. Do not infer a clone from stack addresses alone.
    if !image.lea_refs(context).into_iter().any(|site| {
        image
            .function_start(site)
            .is_some_and(|entry| image.callees(entry, Callees::DIRECT).first() == Some(&clone_row))
    }) {
        return Err(fail("descriptor clone"));
    }
    for (target, count) in [(entry, 7), (render, 6), (prepare, 4)] {
        arguments::forwards(image, target, count).map_err(|e| e.describe("native preview arguments"))?;
    }
    let optional = options_guards(image, render).ok_or_else(|| fail("options guards"))?;
    Ok(Native {
        entry,
        render,
        prepare,
        lookup,
        accessory,
        clone_row,
        drop_row,
        upgrade,
        drop_state,
        session,
        strict,
        client,
        owner,
        key,
        optional,
    })
}

#[test]
fn message_preview_renderer_checks_the_mounted_context_and_borrows_its_chat_state() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let row = locate_message_row_render(&image).unwrap();
    let fields = locate_row_fields(&image, row).unwrap();
    spoiler_pane::context_argument(&image, row).expect("mounted row context");
    let (context, weak, borrow) = spoiler_pane::test_row_context(&image).expect("native row ownership");
    let native = locate(&image, (context, weak, borrow), fields.id).expect("native preview");
    // Negative checks on the individual anchors.
    assert_eq!(
        paired_row(&image, native.accessory, weak + WORD, native.upgrade, native.drop_row),
        None
    );
    assert_eq!(
        paired_row(&image, native.accessory, weak, native.upgrade, native.drop_state),
        None
    );
    assert_eq!(exact_session(&image, native.strict, native.client), None);
    assert_eq!(options_guards(&image, native.prepare), None);
    assert_eq!(native.optional, [0x10, 0x28]);
    assert!(locate(&image, (context, weak + WORD, borrow), fields.id).is_err());
    assert!(locate(&image, (context, weak, borrow + WORD), fields.id).is_err());
    let mut pins = Pins::open(&image, "message_preview_renderer");
    pins.address("entry", native.entry);
    pins.address("render", native.render);
    pins.address("prepare", native.prepare);
    pins.address("lookup", native.lookup);
    pins.address("accessory", native.accessory);
    pins.address("clone_row", native.clone_row);
    pins.address("drop_row", native.drop_row);
    pins.address("upgrade", native.upgrade);
    pins.address("drop_state", native.drop_state);
    pins.address("session", native.session);
    pins.address("exact_session", native.strict);
    pins.address("client", native.client);
    pins.pin("owner_offset", Offset(native.owner));
    pins.pin("session_key_offset", Offset(native.key));
    pins.pin("optional_rc_offset", Offset(native.optional[0]));
    pins.pin("optional_style_rc_offset", Offset(native.optional[1]));
}
