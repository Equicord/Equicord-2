//! Read native reply and forwarded labels before Leyline discards them.

use std::ops::ControlFlow;
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use super::locate::{body, target};
use super::{Div, SURFACE_STYLE, surface_reply, surface_reply_owner};
use crate::api::gateway;
use crate::patches::locate::functions_referencing;
use crate::plugin_api::message_decorations::reply_tooltip;
use crate::plugin_api::{extensions, message_decorations};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

const PREFIX: &str = "forward-";
const REPLY_BAR: &str = "reply-bar-";
static HEADER: OnceLock<Header> = OnceLock::new();

#[derive(Debug, PartialEq)]
struct Header {
    site: usize,
    render: usize,
    element: usize,
    rare: usize,
    label: usize,
    reply_bar: bool,
    reply_label: Option<usize>,
    #[cfg(test)]
    div: usize,
}

fn field(i: &Instruction, base: Register) -> Option<usize> {
    (i.memory_base() == base && i.memory_index() == Register::None).then_some(i.memory_displacement64() as usize)
}

// Both timeline branches call the same header. Check that its second
// argument comes from Message.id in both branches, then follow that exact
// argument into the formatter's reference and the resulting String setter.
fn setter(image: &Image, id: usize) -> Option<usize> {
    let compact = functions_referencing(image, b"compact-avatar");
    let system = functions_referencing(image, b"system-glyph");
    let mut rows = compact.intersection(&system);
    let row = *rows.next().filter(|_| rows.next().is_none())?;
    let format = [PREFIX.len() as u8]
        .into_iter()
        .chain(PREFIX.bytes())
        .collect::<Vec<_>>();
    let labels = functions_referencing(image, &format);
    let titles = functions_referencing(image, b"MESSAGE_FORWARDED");
    let (start, end) = image.function_bounds(row)?;
    let mut headers = Vec::new();
    flow::walk::<()>(image, start, end, |i, state| {
        if let Op::Call(Target::Direct(header)) = i.op
            && labels.contains(&header)
            && titles.contains(&header)
        {
            headers.push((header, state.argument(1)));
        }
        ControlFlow::Continue(())
    });
    let [(first, _), (second, _)] = headers.as_slice() else {
        return None;
    };
    if first != second
        || !headers
            .iter()
            .all(|(_, value)| matches!(value, Value::Loaded { offset, size: 8, .. } if *offset as usize == id))
    {
        return None;
    }
    Some(formatted_setter(image, *first, &format)?.1)
}

fn formatted_setter(image: &Image, header: usize, format: &[u8]) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(header)?;
    let mut formatted = false;
    flow::walk(image, start, end, |i, state| {
        if let Op::Call(Target::Direct(function)) = i.op {
            if formatted {
                return ControlFlow::Break((i.at, function));
            }
            if let Value::Address(at) = state.argument(1)
                && image.read(at, format.len()) == Some(format)
                && state.pointee(state.pointee(state.argument(2))) == Value::Argument(1)
            {
                formatted = true;
            }
        }
        ControlFlow::Continue(())
    })
}

fn reply_setter(image: &Image) -> Option<(usize, usize)> {
    let prefix = surface_reply::PREFIX;
    let format = [prefix.len() as u8]
        .into_iter()
        .chain(prefix.bytes())
        .collect::<Vec<_>>();
    let labels = functions_referencing(image, &format);
    let titles = functions_referencing(image, b"JUMP_TO_REPLY");
    let mut headers = labels.intersection(&titles);
    let header = *headers.next().filter(|_| headers.next().is_none())?;
    formatted_setter(image, header, &format)
}

fn reply_field(image: &Image, rare: usize) -> Option<usize> {
    let (_, setter) = reply_setter(image)?;
    let (field, label) = metadata(image, setter)?;
    (field == rare).then_some(label)
}

// The message context builder creates two elements. Only the bar owns
// the reply text. Its spine is a separate jump target. Prove the bar
// formats argument 1 into the same Leyline ID setter as a forwarded row.
fn reply_bar(image: &Image, setter: usize) -> bool {
    let format = [REPLY_BAR.len() as u8]
        .into_iter()
        .chain(REPLY_BAR.bytes())
        .chain([0xc0, 0])
        .collect::<Vec<_>>();
    let mut bars = functions_referencing(image, &format).into_iter();
    let Some(bar) = bars.next().filter(|_| bars.next().is_none()) else {
        return false;
    };
    formatted_setter(image, bar, &format).is_some_and(|(_, target)| target == setter)
}

// The setter obtains mutable ElRare data through the optional Arc on the
// element. The renderer reads that same field through the two Arc counts.
fn metadata(image: &Image, setter: usize) -> Option<(usize, usize)> {
    let code = body(image, setter)?;
    let (getter, label) = code.windows(3).find_map(|p| {
        let getter = target(&p[0])?;
        (p[2].mnemonic() == Mnemonic::Add
            && p[2].op0_register() == Register::RAX
            && p[2].op1_kind() == OpKind::Immediate32to64)
            .then(|| (getter, p[2].immediate32() as usize))
    })?;
    let rare = image.functions_in_file(b"leyline/src/el_rare.rs");
    if !image
        .callees(getter, Callees::DIRECT)
        .iter()
        .any(|at| rare.iter().any(|(entry, _)| entry == at))
    {
        return None;
    }
    let data = body(image, getter)?;
    let field = data.windows(2).find_map(|p| {
        let offset = field(&p[1], Register::RAX)?;
        (p[0].mnemonic() == Mnemonic::Add
            && p[0].op0_register() == Register::RCX
            && matches!(p[0].op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64)
            && p[0].immediate(1) as usize == offset
            && matches!(p[1].code(), Code::Cmp_rm64_imm8 | Code::Cmp_rm64_imm32)
            && p[1].immediate(1) == 0)
            .then_some(offset)
    })?;
    let size = data
        .iter()
        .filter(|i| i.code() == Code::Mov_r32_imm32 && i.op0_register() == Register::R8D)
        .map(|i| i.immediate32() as usize)
        .min()?;
    (label.checked_add(24)? <= size).then_some((field, label + 2 * size_of::<usize>()))
}

fn local(i: &Instruction) -> Option<usize> {
    field(i, Register::RBP)
}

// The caller supplies a separate output slot and overwrites RAX before
// reading it. The builder can finish with a release of the captured Rc,
// so a register return carrying the address of the Div is not guaranteed.
fn div_call(code: &[Instruction], at: usize) -> Option<usize> {
    let [out, capture] = &code[at.checked_sub(2)?..at] else {
        return None;
    };
    let next = code[at + 1..].iter().find(|i| i.mnemonic() != Mnemonic::Nop)?;
    if out.mnemonic() != Mnemonic::Lea
        || out.op0_register() != Register::RCX
        || capture.mnemonic() != Mnemonic::Lea
        || capture.op0_register() != Register::RDX
        || next.code() != Code::Mov_r64_rm64
        || next.op0_register() != Register::RAX
        || local(next).is_none()
    {
        return None;
    }
    let base = local(capture)?;
    (local(out)?.checked_add(size_of::<Div>())? <= base).then_some(base)
}

// Find the move of the owned Div and the immediately following copy of
// the borrowed element into the closure. Require that the same backend
// reads the optional SharedString off that element before the move.
fn fields(code: &[Instruction], site: usize, rare: usize, label: usize) -> Option<(usize, usize, usize)> {
    let at = code.iter().position(|i| i.ip() as usize == site)?;
    let base = div_call(code, at)?;
    let (div, source, element, copy) = code[..at].windows(6).rev().find_map(|p| {
        let [to, from, bytes, call, load, store] = p else {
            return None;
        };
        if to.mnemonic() != Mnemonic::Lea
            || to.op0_register() != Register::RCX
            || from.mnemonic() != Mnemonic::Lea
            || from.op0_register() != Register::RDX
            || bytes.code() != Code::Mov_r32_imm32
            || bytes.op0_register() != Register::R8D
            || bytes.immediate32() as usize != size_of::<Div>()
            || load.code() != Code::Mov_r64_rm64
            || store.code() != Code::Mov_rm64_r64
            || store.op1_register() != load.op0_register()
        {
            return None;
        }
        Some((
            local(to)?.checked_sub(base)?,
            local(load)?,
            local(store)?.checked_sub(base)?,
            target(call)?,
        ))
    })?;
    let read = code[..at].windows(6).any(|p| {
        let [el, arc, test, skip, tag, none] = p else {
            return false;
        };
        local(el) == Some(source)
            && el.code() == Code::Mov_r64_rm64
            && field(arc, el.op0_register()) == Some(rare)
            && arc.code() == Code::Mov_r64_rm64
            && test.mnemonic() == Mnemonic::Test
            && test.op0_register() == arc.op0_register()
            && skip.mnemonic() == Mnemonic::Je
            && field(tag, arc.op0_register()) == Some(label)
            && tag.code() == Code::Movzx_r32_rm8
            && matches!(none.code(), Code::Cmp_EAX_imm32 | Code::Cmp_rm32_imm32)
            && none.op0_register() == tag.op0_register()
            && none.immediate32() == u8::MAX as u32
    });
    (read && element.checked_add(size_of::<usize>())? <= div).then_some((element, div, copy))
}

fn locate(image: &Image) -> Result<Header, &'static str> {
    let row = message_decorations::locate_message_row_render(image).map_err(|_| "message row")?;
    let id = message_decorations::locate_row_fields(image, row)
        .map_err(|_| "message id")?
        .id;
    let setter = setter(image, id).ok_or("forward source")?;
    let (rare, label) = metadata(image, setter).ok_or("forward metadata")?;
    let triggers = functions_referencing(image, b"float-trigger");
    let mut entries = triggers.into_iter();
    let render = entries
        .next()
        .filter(|_| entries.next().is_none())
        .ok_or("Leyline builder")?;
    arguments::forwards(image, render, 2).map_err(|_| "Leyline builder arguments")?;
    let callers = image.call_refs(render);
    let [site] = callers.as_slice() else {
        return Err("Leyline builder site");
    };
    let caller = image.function_start(*site).ok_or("Leyline backend")?;
    let code = body(image, caller).ok_or("Leyline backend instructions")?;
    let (element, div, copy) = fields(&code, *site, rare, label).ok_or("forward renderer fields")?;
    // Independently require the closure to follow its own borrowed El to
    // ElRare. After the native setters the same move helper transfers the
    // complete Div from its capture to the caller's output parameter.
    let (start, end) = image.function_bounds(render).ok_or("Leyline builder instructions")?;
    let metadata = Value::Loaded {
        from: Holder::Loaded {
            from: Root::Argument(1),
            offset: element as i64,
        },
        offset: rare as i64,
        size: 8,
    };
    let owned = Value::Offset {
        from: Holder::Argument(1),
        offset: div as i64,
    };
    let mut reads = false;
    let mut transfers = 0;
    flow::walk::<()>(image, start, end, |i, state| {
        if let Op::Load { mem, size: 8, .. } = i.op {
            reads |= state.load(mem, 0, 8) == metadata;
        }
        if let Op::Call(Target::Direct(function)) = i.op
            && function == copy
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == owned
            && state.argument(2) == Value::Constant(size_of::<Div>() as u64)
        {
            transfers += 1;
        }
        ControlFlow::Continue(())
    });
    if !reads {
        return Err("Leyline borrowed element");
    }
    if transfers != 1 {
        return Err("Leyline Div transfer");
    }
    Ok(Header {
        site: *site,
        render,
        element,
        rare,
        label,
        reply_bar: reply_bar(image, setter),
        reply_label: reply_field(image, rare),
        #[cfg(test)]
        div,
    })
}

unsafe fn metadata_ptr(header: &Header, capture: *const u8) -> Option<*const u8> {
    if capture.is_null() {
        return None;
    }
    // SAFETY: both the backend and its closure follow this borrowed El.
    // Its optional Arc<ElRare> stays live until the original consumes the
    // capture. The label offset includes the two Arc counts.
    let element = unsafe { capture.add(header.element).cast::<*const u8>().read_unaligned() };
    if element.is_null() {
        return None;
    }
    let data = unsafe { element.add(header.rare).cast::<*const u8>().read_unaligned() };
    (!data.is_null()).then_some(data)
}

unsafe fn source(header: &Header, capture: *const u8) -> Option<[usize; 4]> {
    // SAFETY: the closure owns the borrowed El until render returns.
    let data = unsafe { metadata_ptr(header, capture) }?;
    let generation = surface_reply::forward_preview_generation();
    let [channel, message, account] = unsafe { surface_reply::capture(data.add(header.label), PREFIX) }?;
    Some([channel, message, account, generation as usize])
}

unsafe fn reply_source(header: &Header, capture: *const u8) -> Option<[usize; 3]> {
    if capture.is_null() || super::surface_reply_root::pending() {
        return None;
    }
    // SAFETY: same borrowed El as metadata_ptr below.
    let element = unsafe { capture.add(header.element).cast::<usize>().read_unaligned() };
    if let Some(source) = surface_reply_owner::take(element) {
        return Some(source);
    }
    // SAFETY: the verified reply bar and forward setters write the same
    // optional SharedString on the borrowed element.
    let data = unsafe { metadata_ptr(header, capture) };
    if header.reply_bar
        && let Some(data) = data
        && let Some(source) = unsafe { surface_reply::capture(data.add(header.label), REPLY_BAR) }
    {
        return Some(source);
    }
    let field = header.reply_label?;
    if let Some(&id) = surface_reply::CAPTURE_ID.get()
        && id.checked_add(24)? <= header.element
    {
        // SAFETY: the builder reads this optional SharedString from its
        // closure before moving it into the accessibility setter.
        let label = unsafe { capture.add(id) };
        if let Some(source) = unsafe { surface_reply::capture(label, surface_reply::PREFIX) } {
            return Some(source);
        }
    }
    // SAFETY: the reply setter and forwarded setter both select this
    // ElRare allocation. Only their optional SharedString offsets differ.
    let data = data?;
    unsafe { surface_reply::capture(data.add(field), surface_reply::PREFIX) }
}

unsafe extern "C-unwind" fn render(out: *mut Div, capture: *mut u8) {
    let header = HEADER.get().expect("installed forward preview hook");
    // SAFETY: the verified original consumes the closure and initializes
    // the caller's Div. Only integer IDs and generations outlive that call.
    let original: unsafe extern "C-unwind" fn(*mut Div, *mut u8) = unsafe { std::mem::transmute(header.render) };
    if gateway::observes_reply_previews() || extensions::has_visible_slot("message_link_tooltip") {
        let reply = std::panic::catch_unwind(|| {
            // SAFETY: capture is still borrowed by this call.
            let ids = unsafe { reply_source(header, capture) }?;
            Some((ids, reply_tooltip::label(ids)))
        });
        if let Ok(Some((ids, label))) = reply {
            // SAFETY: render initializes one owned Div. The mount consumes
            // that Div and initializes the same output expected by Leyline.
            unsafe {
                if let Some(label) = label {
                    let mut div = std::mem::MaybeUninit::<Div>::uninit();
                    original(div.as_mut_ptr(), capture);
                    reply_tooltip::mount(out, div.as_mut_ptr(), label);
                } else {
                    original(out, capture);
                }
                surface_reply::attach_reply(out, ids);
            }
            return;
        }
    }
    let source = if gateway::observes_forward_previews() {
        unsafe { source(header, capture) }
    } else {
        None
    };
    unsafe { original(out, capture) };
    if let Some(source) = source {
        // SAFETY: the caller has not yet taken back the initialized Div.
        unsafe { surface_reply::attach_forward(out, source) };
    }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    if SURFACE_STYLE.get().is_none_or(|style| style.pointer_hits.is_none()) {
        return Err("native hit testing unavailable".into());
    }
    let header = locate(image)?;
    if header.reply_label.is_some() {
        if let Some((site, setter)) = reply_setter(image)
            && let Err(error) = surface_reply_owner::install(image, site, setter, header.site)
        {
            crate::log(&format!("messages: reply constructor unavailable, {error}"));
        }
    } else {
        crate::log("messages: native Leyline reply field unavailable");
    }
    replace_direct_call(image, header.site, header.render, render as *const () as usize, || {
        HEADER
            .set(header)
            .map_err(|_| "forward preview hook already initialized")
    })
}

#[test]
fn forward_preview_hover_borrows_only_the_mounted_native_source() {
    use crate::api::{settings_model::tests::LOCK, state};

    let _lock = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    state::reset();
    let channel = 123456789012345671u64;
    let message = channel + 1;
    let header = Header {
        site: 0,
        render: 0,
        element: size_of::<usize>(),
        rare: size_of::<usize>(),
        label: 2 * size_of::<usize>(),
        reply_label: None,
        reply_bar: true,
        div: 0,
    };
    let probe = |name: &str, tag: usize| {
        let mut bytes = vec![0u8; 2 * size_of::<usize>()];
        bytes.extend_from_slice(name.as_bytes());
        let rare = [0, 0, tag, bytes.as_ptr() as usize, name.len()];
        let element = [0, rare.as_ptr() as usize];
        let capture = [0, element.as_ptr() as usize];
        // SAFETY: all three mock records and the counted text are live
        // for this call. Returning only IDs cannot retain their storage.
        let ptr = capture.as_ptr().cast();
        unsafe { (source(&header, ptr), reply_source(&header, ptr)) }
    };
    let read = |name: &str, tag: usize| probe(name, tag).0;
    let bar = format!("reply-bar-{message}");
    assert_eq!(probe(&bar, 25).1, None);
    let name = format!("forward-{message}");
    assert_eq!(read(&name, 25), None);
    message_decorations::remember_rendered(channel, message);
    assert_eq!(
        probe(&bar, 25),
        (
            None,
            Some([channel as usize, message as usize, state::account_generation() as usize])
        )
    );
    assert_eq!(probe(&format!("reply-spine-{message}"), 25).1, None);
    assert_eq!(probe(&name, 25).1, None);
    assert_eq!(
        read(&name, 25),
        Some([
            channel as usize,
            message as usize,
            state::account_generation() as usize,
            surface_reply::forward_preview_generation() as usize,
        ])
    );
    for other in [
        format!("forward-0{message}"),
        format!("forward-{message}-avatar"),
        format!("message-reply-context-{message}"),
        format!("forward-{channel}"),
    ] {
        assert_eq!(read(&other, 25), None);
    }
    assert_eq!(read(&name, 255), None);
    assert_eq!(read(&name, 24), None);
    state::reset();
    assert_eq!(read(&name, 25), None);
}

#[test]
fn forward_preview_hover_proves_the_header_source_and_native_div_owner() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let header = locate(&image).expect("native forwarded message header");
    assert!(header.reply_bar);
    let (site, setter) = reply_setter(&image).expect("reply context setter");
    assert!(surface_reply_owner::locate(&image, site, setter).is_some());
    assert!(surface_reply_owner::shared_sites(&image, header.site).is_some());
    let reply = header.reply_label.expect("native reply metadata");
    assert_ne!(reply, header.label);
    assert_eq!(reply_field(&image, header.rare + 8), None);
    let mut pins = crate::utils::pins::Pins::open(&image, "forward_preview");
    pins.address("site", header.site);
    pins.address("render", header.render);
    for (name, offset) in [
        ("element_offset", header.element),
        ("rare_offset", header.rare),
        ("label_offset", header.label),
        ("div_offset", header.div),
    ] {
        pins.pin(name, crate::utils::pins::Offset(offset));
    }
}
