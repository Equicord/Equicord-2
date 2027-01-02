//! ABI checks for staging edits. Phoenix updates the pending model
//! and the three GPUI fields through different entry points.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

use crate::plugin_api::profile_sections::{function_using, functions_referencing};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{Op, Reg, Target};

const FIELDS: &[u8] = b"discord-desktop-profile-view/src/editor/fields.rs";
pub(super) const TYPES: [&str; 3] = [
    "discord_desktop_profile_view::editor::fields::NameField",
    "discord_desktop_profile_view::editor::fields::PronounsField",
    "discord_desktop_profile_view::editor::fields::BioField",
];

pub(super) struct Targets {
    pub pending: usize,
    pub permission: usize,
    pub limit: usize,
    pub update: usize,
    pub callbacks: [usize; 3],
    pub ids: [[u64; 2]; 3],
    pub group: usize,
    pub field: usize,
    pub text: usize,
    pub nested: usize,
    pub input: usize,
    pub working: usize,
    #[cfg(test)]
    read: usize,
    #[cfg(test)]
    write: usize,
}

fn unique<T>(mut values: impl Iterator<Item = T>, name: &str) -> Result<T, String> {
    let first = values.next().ok_or_else(|| format!("missing {name}"))?;
    if values.next().is_some() {
        return Err(format!("ambiguous {name}"));
    }
    Ok(first)
}

fn pending(image: &Image, index: usize, control: usize, weak: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(control)?;
    let commit = flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(action)) = insn.op
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Constant(index as u64)
            && let Value::Returned(Some(text)) = state.argument(2)
            && state.argument(3) == Value::SecondReturned(Some(text))
        {
            return ControlFlow::Break(action);
        }
        ControlFlow::Continue(())
    })?;
    let (start, end) = image.function_bounds(commit)?;
    flow::walk(image, start, end, |insn, state| {
        if let Op::Load { mem, size: 8, .. } = insn.op
            && state.load(mem, 0, 8)
                == (Value::Loaded {
                    from: Holder::Argument(0),
                    offset: weak as i64,
                    size: 8,
                })
        {
            return ControlFlow::Break(commit);
        }
        ControlFlow::Continue(())
    })
}

fn model(image: &Image, weak: usize) -> Result<(usize, usize, usize), String> {
    let name = function_using(image, b"CHANGE_IDENTITY_NICKNAME_PERMISSIONS_DISABLED")?;
    let pronouns = function_using(image, b"pe-pronouns")?;
    let bio = function_using(image, b"USER_PROFILE_EDITING_BIO_EDIT_BUTTON_LABEL")?;
    let mut setters = BTreeSet::new();
    for (index, field) in [name, pronouns, bio].into_iter().enumerate() {
        let commits = image
            .callers(field)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter_map(|entry| pending(image, index, entry, weak));
        setters.insert(unique(commits, TYPES[index])?);
    }
    let setter = unique(setters.into_iter(), "shared profile draft setter")?;
    arguments::forwards(image, setter, 4).map_err(|e| e.describe("profile text input"))?;
    let fields = image.functions_in_file(FIELDS);
    let permission = unique(
        image
            .branches_of(name, Callees::CODE_CALLS)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| fields.iter().any(|(at, _)| at == target)),
        "native nickname restriction",
    )?;
    arguments::forwards(image, permission, 3).map_err(|e| e.describe("nickname permissions"))?;
    let location_sites: BTreeSet<_> = image
        .locations_in_file(b"client/src/ops/account.rs")
        .into_iter()
        .flat_map(|loc| image.lea_refs(loc))
        .collect();
    let limit = unique(
        image
            .branches_of(bio, Callees::CODE_CALLS)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| location_sites.contains(target)),
        "native bio length query",
    )?;
    // The account operation supplies its Location and tail-calls the
    // per-account About Me limit. Never substitute a fixed premium cap.
    let code = image.read(limit, 30).ok_or("missing bio limit entry")?;
    let mut ops = Decoder::with_ip(64, code, limit as u64, DecoderOptions::NONE).into_iter();
    let location = ops.next().ok_or("missing bio limit location")?;
    let tail = ops.next().ok_or("missing bio limit target")?;
    if location.mnemonic() != Mnemonic::Lea
        || location.op0_register() != Register::RDX
        || !location.is_ip_rel_memory_operand()
        || !tail.is_jmp_short_or_near()
    {
        return Err("unexpected profile account query".into());
    }
    let target = tail.near_branch_target() as usize;
    let (start, end) = image.function_bounds(target).ok_or("missing account query")?;
    let key = b"profile_customization_about_me";
    if !flow::addresses(image, start, end)
        .into_iter()
        .any(|(_, addr)| image.read(addr, key.len()) == Some(key))
    {
        return Err("missing About Me limit".into());
    }
    arguments::forwards(image, target, 2).map_err(|e| e.describe("account bio limit"))?;
    Ok((setter, permission, limit))
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Controls {
    update: usize,
    callbacks: [usize; 3],
}

fn handles(image: &Image, setter: usize) -> Option<Controls> {
    let (start, end) = image.function_bounds(setter)?;
    let mut callbacks = BTreeSet::new();
    let mut updates = BTreeSet::new();
    let mut seen = [0; 3];
    flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(update)) = insn.op
            && state.argument(0) == Value::Argument(4)
            && let Value::Address(name) = state.argument(2)
            && let Some(index) = TYPES.iter().position(|ty| {
                state.argument(3) == Value::Constant(ty.len() as u64)
                    && image.read(name, ty.len()) == Some(ty.as_bytes())
            })
            && let Value::Stack(data) = state.argument(4)
            && let Value::Address(vtable) = state.argument(5)
            && image.read_uint(vtable + 8, 8) == Some(size_of::<[usize; 3]>())
            && image.read_uint(vtable + 16, 8) == Some(align_of::<usize>())
            && let Some(callback) = image.slot(vtable + 4 * size_of::<usize>(), Slots::InCode)
        {
            let handle = if index == 0 {
                Value::Argument(1)
            } else {
                Value::Offset {
                    from: Holder::Argument(1),
                    offset: (index * size_of::<[u64; 4]>()) as i64,
                }
            };
            if state.argument(1) != handle
                || state.pointee(Value::Stack(data + 8)) != handle
                || !matches!(state.pointee(Value::Stack(data)), Value::Stack(_))
                || !matches!(state.pointee(Value::Stack(data + 16)), Value::Stack(_))
                || seen[index] != 0
            {
                return ControlFlow::Break(false);
            }
            seen[index] = callback;
            callbacks.insert(callback);
            updates.insert(update);
        }
        ControlFlow::Continue(())
    })
    .is_none()
    .then_some(())?;
    let [update] = updates.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    (callbacks.len() == 3).then_some(Controls {
        update,
        callbacks: seen,
    })
}

fn widgets(image: &Image, types: &[BTreeSet<usize>; 3]) -> Result<(usize, usize, Controls), String> {
    let [name, pronouns, bio] = types;
    let both: BTreeSet<_> = name
        .intersection(pronouns)
        .copied()
        .filter(|f| bio.contains(f))
        .collect();
    let pairs = both.iter().flat_map(|&read| {
        let fields = &both;
        image.pointer_refs(read).into_iter().filter_map(move |slot| {
            let setter = image.slot(slot + size_of::<usize>(), Slots::InCode)?;
            if !fields.contains(&setter) || setter == read {
                return None;
            }
            Some((read, setter, handles(image, setter)?))
        })
    });
    // The desktop editor and the auxiliary editor have separate vtables
    // pointing at the same pair of methods. Reject any competing methods.
    let (read, write, controls) = unique(
        pairs.collect::<BTreeSet<_>>().into_iter(),
        "profile field read and write vtable",
    )?;
    for (entry, args, label) in [
        (read, 3, "read fields"),
        (write, 5, "set field"),
        (controls.update, 6, "update field entity"),
    ] {
        arguments::forwards(image, entry, args).map_err(|e| e.describe(label))?;
    }
    for callback in controls.callbacks {
        arguments::forwards(image, callback, 4).map_err(|e| e.describe("native field callback"))?;
    }
    Ok((read, write, controls))
}

// GPUI's typed callbacks compare the complete TypeId returned by Any
// before using their entity. Require the getter and all three callbacks
// to agree before using these IDs to check handles at capture time.
fn type_ids(image: &Image, entry: usize) -> Result<Vec<[u64; 2]>, String> {
    let (start, end) = image.function_bounds(entry).ok_or("missing typed field method")?;
    let code = image.read(start, end - start).ok_or("missing typed field body")?;
    Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .filter(|op| op.mnemonic() == Mnemonic::Pcmpeqb && op.is_ip_rel_memory_operand())
        .map(|op| {
            let at = op.ip_rel_memory_address() as usize;
            Ok([
                image.read_uint(at, 8).ok_or("missing field type")? as u64,
                image.read_uint(at + 8, 8).ok_or("incomplete field type")? as u64,
            ])
        })
        .collect()
}

// Both desktop layouts pass the same field group to the locale setter
// immediately before building the typed Name / Pronouns / Bio views. The
// views' handles must have the same order and stride as App::update_entity.
fn sync(image: &Image, types: &[BTreeSet<usize>; 3]) -> Result<usize, String> {
    let builders = types.each_ref().map(|entries| {
        entries
            .iter()
            .flat_map(|&entry| image.lea_refs(entry))
            .filter_map(|site| image.function_start(site))
            .collect::<BTreeSet<_>>()
    });
    let fields = image.functions_in_file(FIELDS);
    let candidates = builders[0]
        .iter()
        .flat_map(|&builder| image.callers(builder))
        .filter_map(|site| image.function_start(site))
        .collect::<BTreeSet<_>>();
    let mut groups = Vec::new();
    for frame in candidates {
        let Some((start, end)) = image.function_bounds(frame) else {
            continue;
        };
        let mut calls = Vec::new();
        let mut views = Vec::new();
        flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Call(Target::Direct(target)) = insn.op {
                if let Some(index) = builders.iter().position(|set| set.contains(&target)) {
                    views.push((index, state.argument(0)));
                } else if views.is_empty()
                    && fields.iter().any(|&(entry, _)| target == entry)
                    && matches!(state.argument(1), Value::Stack(_))
                {
                    calls.push((target, state.argument(0)));
                }
            }
            ControlFlow::Continue(())
        });
        let [(0, first @ Value::Offset { from, offset }), (1, middle), (2, last)] = views[..] else {
            continue;
        };
        let stride = size_of::<[u64; 4]>() as i64;
        if middle
            != (Value::Offset {
                from,
                offset: offset + stride,
            })
            || last
                != (Value::Offset {
                    from,
                    offset: offset + 2 * stride,
                })
        {
            continue;
        }
        if let Ok(group) = unique(
            calls
                .into_iter()
                .filter_map(|(target, arg)| (first == arg).then_some(target)),
            "field group",
        ) {
            groups.push(group);
        }
    }
    if groups.len() < 2 {
        return Err(format!("missing shared profile field group ({} layouts)", groups.len()));
    }
    let entry = unique(
        groups.into_iter().collect::<BTreeSet<_>>().into_iter(),
        "field group setter",
    )?;
    arguments::forwards(image, entry, 2).map_err(|e| e.describe("field group setter"))?;
    Ok(entry)
}

fn field_state(image: &Image, controls: &Controls) -> Result<usize, String> {
    let (start, end) = image
        .function_bounds(controls.callbacks[2])
        .ok_or("missing Bio update")?;
    let ty = b"mana_gpui::field_state::FieldState";
    flow::walk(image, start, end, |insn, state| {
        if insn.op == Op::Call(Target::Direct(controls.update))
            && state.argument(0) == Value::Argument(3)
            && let Value::Offset {
                from: Holder::Argument(1),
                offset,
            } = state.argument(1)
            && let Value::Address(name) = state.argument(2)
            && image.read(name, ty.len()) == Some(ty)
            && state.argument(3) == Value::Constant(ty.len() as u64)
            && offset > 0
            && offset % 8 == 0
        {
            return ControlFlow::Break(offset as usize);
        }
        ControlFlow::Continue(())
    })
    .ok_or_else(|| "missing nested Bio field state".into())
}

// The live read loads three entities. The first two pass the same
// SharedString member to Display. The third reads a nested editor.
fn contents(image: &Image, read: usize) -> Result<(usize, usize), String> {
    let (start, end) = image.function_bounds(read).ok_or("missing native field reader")?;
    let mut shared = Vec::new();
    let mut bio = None;
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(call)) = insn.op {
            if let Value::Offset {
                from: Holder::Returned(Some(get)),
                offset,
            } = state.argument(0)
                && matches!(state.argument(1), Value::Stack(_))
                && offset > 0
                && offset % 8 == 0
            {
                shared.push((get, offset as usize, call));
            } else if matches!(state.argument(0), Value::Stack(_))
                && let Value::Returned(Some(get)) = state.argument(1)
                && state.argument(2) == Value::Argument(2)
            {
                bio = Some((get, call));
            }
        }
        ControlFlow::Continue(())
    });
    let [first, second] = shared[..] else {
        return Err(format!("missing visible Name and Pronouns text ({})", shared.len()));
    };
    let (get, nested) = bio.ok_or("missing visible Bio reader")?;
    if first != second || first.0 != get {
        return Err("inconsistent profile field readers".into());
    }
    arguments::forwards(image, nested, 3).map_err(|e| e.describe("visible Bio reader"))?;
    Ok((first.1, nested))
}

// Native Bio::text first reads FieldState, then the input it owns. Both
// lookups panic on a stale or currently leased entity. Check those IDs first.
fn editor_id(image: &Image, nested: usize, field: usize) -> Result<usize, String> {
    let (start, end) = image.function_bounds(nested).ok_or("missing Bio text reader")?;
    let mut ids = Vec::new();
    let mut transfer = None;
    flow::walk::<()>(image, start, end, |insn, state| {
        // The optional FieldState ID's lower half is also its presence
        // check. Flow intentionally drops narrowing moves. Recover only
        // the 32-bit copy to edx immediately before this lookup.
        if insn.writes & Reg(2).bit() != 0
            && let Some(code) = image.read(insn.at, insn.len)
        {
            let op = Decoder::with_ip(64, code, insn.at as u64, DecoderOptions::NONE).decode();
            if op.mnemonic() == Mnemonic::Mov
                && op.op0_register() == Register::EDX
                && op.op1_register() == Register::EAX
            {
                transfer = Some((insn.next(), state.value(Reg(0))));
            }
        }
        let lower = transfer
            .filter(|&(site, _)| site == insn.at)
            .map_or(state.argument(1), |(_, value)| value);
        if let Op::Call(Target::Direct(get)) = insn.op
            && let Value::Offset {
                from: Holder::Argument(2),
                ..
            } = state.argument(0)
            && let Value::Loaded { from, offset, size: 4 } = lower
            && state.argument(2)
                == (Value::Loaded {
                    from,
                    offset: offset + 4,
                    size: 4,
                })
            && offset > 0
            && offset % 8 == 0
        {
            ids.push((get, from, offset as usize));
        }
        ControlFlow::Continue(())
    });
    let [
        (get, Holder::Argument(1), outer),
        (second, Holder::Returned(Some(source)), inner),
    ] = ids[..]
    else {
        return Err(format!("missing nested editor lookups ({})", ids.len()));
    };
    (get == second && source == get && outer == field)
        .then_some(inner)
        .ok_or_else(|| "Bio state read/write disagreement".into())
}

// The pending setter borrows the same Draft as the renderer. The helper
// clones the client and downgrades the working text Rc into its descriptor.
fn working(image: &Image, pending: usize, draft: &super::locate::Targets) -> Result<usize, String> {
    let header = size_of::<[usize; 3]>();
    let (start, end) = image.function_bounds(pending).ok_or("missing pending setter")?;
    let builder = flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(call)) = insn.op
            && matches!(state.argument(0), Value::Stack(_))
            && let Value::Offset {
                from:
                    Holder::Loaded {
                        from: Root::Argument(0),
                        offset: weak,
                    },
                offset,
            } = state.argument(1)
            && weak == draft.weak as i64
            && offset == header as i64
            && state.argument(2) == Value::Argument(1)
        {
            return ControlFlow::Break(call);
        }
        ControlFlow::Continue(())
    })
    .ok_or("missing draft change descriptor")?;
    let (start, end) = image
        .function_bounds(builder)
        .ok_or("missing change descriptor builder")?;
    let mut working = None;
    let mut client = None;
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Store { src, mem, size: 8, .. } = insn.op
            && let Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.address(mem, 0)
            && let Value::Loaded {
                from: Holder::Argument(1),
                offset: at,
                size: 8,
            } = state.operand(src)
            && at >= 0
            && at % 8 == 0
        {
            match offset {
                40 => working = Some(header + at as usize),
                48 => client = Some(header + at as usize),
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    working
        .filter(|&offset| client == Some(draft.client) && offset != draft.client)
        .ok_or_else(|| "inconsistent working text or client".into())
}

pub(super) fn locate(image: &Image, draft: &super::locate::Targets) -> Result<Targets, String> {
    let (pending, permission, limit) = model(image, draft.weak)?;
    let types = TYPES.map(|ty| functions_referencing(image, ty.as_bytes()));
    let (read, write, controls) = widgets(image, &types)?;
    if write == pending || read == draft.resolve {
        return Err("expected separate live and pending profile operations".into());
    }
    let ids: [[u64; 2]; 3] = type_ids(image, read)?
        .try_into()
        .map_err(|_| "missing typed profile reads")?;
    for (index, callback) in controls.callbacks.into_iter().enumerate() {
        if ids[..index].contains(&ids[index]) || type_ids(image, callback)? != [ids[index]] {
            return Err("inconsistent profile field types".into());
        }
    }
    let group = sync(image, &types)?;
    let field = field_state(image, &controls)?;
    let (text, nested) = contents(image, read)?;
    let input = editor_id(image, nested, field)?;
    let working = working(image, pending, draft)?;
    Ok(Targets {
        pending,
        permission,
        limit,
        update: controls.update,
        callbacks: controls.callbacks,
        ids,
        group,
        field,
        text,
        nested,
        input,
        working,
        #[cfg(test)]
        read,
        #[cfg(test)]
        write,
    })
}

#[test]
fn profile_stage_locates_distinct_pending_and_visible_field_operations() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let draft = super::locate::locate(&image).unwrap();
    let Targets {
        pending,
        permission,
        limit,
        read,
        write,
        update,
        callbacks,
        ids,
        group,
        field,
        text,
        nested,
        input,
        working,
    } = locate(&image, &draft).unwrap();
    assert!(ids.iter().all(|id| *id != [0, 0]));
    let mut pins = crate::utils::pins::Pins::open(&image, "profile_stage");
    pins.address("pending", pending);
    pins.address("permission", permission);
    pins.address("bio_limit", limit);
    pins.address("read", read);
    pins.address("write", write);
    pins.address("update", update);
    pins.address("group", group);
    pins.address("bio_read", nested);
    pins.pin("bio_state_offset", crate::utils::pins::Offset(field));
    pins.pin("input_offset", crate::utils::pins::Offset(input));
    pins.pin("working_offset", crate::utils::pins::Offset(working));
    pins.pin("shared_offset", crate::utils::pins::Offset(text));
    for (name, callback) in ["name", "pronouns", "bio"].into_iter().zip(callbacks) {
        pins.address(name, callback);
    }
}
