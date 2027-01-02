//! Mount on the reply's styled Div as Phoenix moves it into AnyElement.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::sync::OnceLock;

use iced_x86::{Code, Mnemonic, Register};

use super::locate::{body, target};
use super::surface_reply_owner::{bound_clone, sole_caller, take};
use super::{BASICS, Div, SURFACE_STYLE, surface_reply};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::message_decorations::reply_tooltip;
use crate::utils::{arguments, hook::replace_direct_call, image::Image};

struct Branch {
    render: usize,
    exits: Vec<usize>,
}

static TEXT: OnceLock<Branch> = OnceLock::new();
static FULL: OnceLock<Branch> = OnceLock::new();

thread_local! {
    static ROOT: Cell<Option<(bool, usize)>> = const { Cell::new(None) };
}

struct Scope(Option<(bool, usize)>);

impl Scope {
    fn enter(text: bool, element: usize) -> Self {
        let current = bound_clone(element).then_some((text, element));
        Self(ROOT.replace(current))
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        ROOT.set(self.0);
    }
}

unsafe extern "C-unwind" fn text(out: usize, element: usize, a: usize, b: usize, c: usize, d: usize, e: usize) {
    let _scope = Scope::enter(true, element);
    // SAFETY: the text renderer consumes seven Win64 words and initializes out.
    let original: unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) =
        unsafe { std::mem::transmute(TEXT.get().unwrap().render) };
    unsafe { original(out, element, a, b, c, d, e) };
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C-unwind" fn full(
    out: usize,
    element: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
) {
    let _scope = Scope::enter(false, element);
    // SAFETY: the general renderer receives the same borrowed El and nine words.
    let original: unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize) =
        unsafe { std::mem::transmute(FULL.get().unwrap().render) };
    unsafe { original(out, element, a, b, c, d, e, f, g) };
}

pub(super) fn pending() -> bool {
    ROOT.get().is_some()
}

// The styled Div can be rebuilt between pointer entry and Mana's delay
// expiring. Keep its GPUI state keyed by the source, even for sibling
// replies that reference the same message.
unsafe fn identify_reply(div: *mut Div, source: usize) {
    let Some(style) = SURFACE_STYLE.get() else { return };
    // SAFETY: the caller owns the initialized Div. The style locator verifies
    // the Interactivity pointer and the optional ElementId discriminant.
    unsafe {
        let inter = div.cast::<u8>().add(style.div_field).cast::<*mut u8>().read_unaligned();
        if inter.is_null() {
            return;
        }
        let id = inter.add(style.id_field);
        if id.read() != u8::MAX {
            return;
        }
        // ElementId::Integer, as for animated Img. Separate the reply from
        // ordinary snowflake IDs without allocating a string on every draw.
        id.add(8).cast::<usize>().write_unaligned(source ^ (1 << 63));
        id.write(1);
    }
}

unsafe extern "C-unwind" fn into_any<const IS_TEXT: bool>(out: *mut u8, div: *mut Div) -> *mut u8 {
    // SAFETY: both backends call the same consuming converter as Gpui::into_any.
    let original: unsafe extern "C-unwind" fn(*mut u8, *mut Div) -> *mut u8 =
        unsafe { std::mem::transmute(BASICS.get().unwrap().into_any) };
    let Some((_, element)) = ROOT.get().filter(|(text, _)| *text == IS_TEXT) else {
        return unsafe { original(out, div) };
    };
    ROOT.set(None);
    let Some(ids) = bound_clone(element).then(|| take(element)).flatten() else {
        return unsafe { original(out, div) };
    };
    // SAFETY: the incoming Div moves exactly once, either directly to the
    // converter or through the native trigger into the converter.
    let mut mounted = MaybeUninit::<Div>::uninit();
    unsafe {
        let owned = if let Some(label) = reply_tooltip::label(ids) {
            identify_reply(div, ids[1]);
            reply_tooltip::mount(mounted.as_mut_ptr(), div, label);
            mounted.as_mut_ptr()
        } else {
            div
        };
        surface_reply::attach_reply(owned, ids);
        original(out, owned)
    }
}

fn branch(image: &Image, builder_site: usize, div: usize, text: bool) -> Option<Branch> {
    let backend = image.function_start(builder_site)?;
    let general = sole_caller(image, backend)?;
    let recursive = sole_caller(image, general)?;
    let code = body(image, recursive)?;
    let headings = functions_referencing(image, b"mana-heading-named-by-text");
    let mut branches = code.iter().enumerate().filter_map(|(index, i)| {
        let entry = target(i)?;
        if (text && !headings.contains(&entry)) || (!text && entry != general) {
            return None;
        }
        let before = &code[index.checked_sub(5)?..index];
        if !before.iter().any(|i| {
            i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::RDX && i.memory_base() == Register::RBP
        }) {
            return None;
        }
        Some(entry)
    });
    let render = branches.next().filter(|_| branches.next().is_none())?;
    // The full renderer delegates the root to the backend. Its own separate
    // inline helper Div is not the root and must never own the reply hover.
    let owner = if text { render } else { backend };
    let code = body(image, owner)?;
    // Both full renderer exits take their Div from the same final local.
    let mut exits = Vec::new();
    let mut source = None;
    for (at, call) in code.iter().enumerate().filter(|(_, i)| target(i) == Some(div)) {
        let before = &code[..at];
        let copy = before.iter().rposition(|i| i.mnemonic() == Mnemonic::Call)?;
        let [slot, from, size, dest] = &before[copy.checked_sub(4)?..copy] else {
            return None;
        };
        let input = before.last()?;
        if slot.mnemonic() != Mnemonic::Lea
            || slot.memory_base() != Register::RBP
            || from.mnemonic() != Mnemonic::Lea
            || from.memory_base() != Register::RBP
            || from.op0_register() != Register::RDX
            || size.code() != Code::Mov_r32_imm32
            || size.op0_register() != Register::R8D
            || size.immediate32() as usize != size_of::<Div>()
            || dest.mnemonic() != Mnemonic::Mov
            || dest.op0_register() != Register::RCX
            || dest.op1_register() != slot.op0_register()
            || input.mnemonic() != Mnemonic::Mov
            || input.op0_register() != Register::RDX
            || input.op1_register() != slot.op0_register()
            || source
                .replace(from.memory_displacement64())
                .is_some_and(|prior| prior != from.memory_displacement64())
        {
            return None;
        }
        exits.push(call.ip() as usize);
    }
    (exits.len() == if text { 1 } else { 2 }).then_some(Branch { render, exits })
}

fn install_branch<const IS_TEXT: bool>(image: &Image, builder_site: usize, div: usize) -> Result<(), String> {
    let plan = branch(image, builder_site, div, IS_TEXT).ok_or("root or renderer")?;
    let entry = plan.render;
    arguments::forwards(image, entry, if IS_TEXT { 7 } else { 9 }).map_err(|error| error.describe("reply renderer"))?;
    let calls = image.call_refs(entry);
    if calls.is_empty() {
        return Err("missing renderer calls".into());
    }
    let (slot, detour) = if IS_TEXT {
        (&TEXT, text as *const () as usize)
    } else {
        (&FULL, full as *const () as usize)
    };
    slot.set(plan).map_err(|_| "reply root already installed")?;
    for &exit in &slot.get().unwrap().exits {
        replace_direct_call(image, exit, div, into_any::<IS_TEXT> as *const () as usize, || Ok(()))?;
    }
    for site in calls {
        replace_direct_call(image, site, entry, detour, || Ok(()))?;
    }
    Ok(())
}

pub(super) fn install(image: &Image, builder_site: usize) -> Result<(), String> {
    let div = BASICS.get().ok_or("GPUI builders unavailable")?.into_any;
    let text = install_branch::<true>(image, builder_site, div);
    let full = install_branch::<false>(image, builder_site, div);
    text.and(full)
}

#[test]
fn native_reply_renderers_transfer_their_own_styled_divs() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let basics = super::super::locate::basics(&image).expect("GPUI builders");
    let mut builders = functions_referencing(&image, b"float-trigger").into_iter();
    let builder = builders.next().expect("Leyline builder");
    assert!(builders.next().is_none());
    let [site]: [usize; 1] = image.call_refs(builder).try_into().expect("one builder owner");
    let text = branch(&image, site, basics.into_any, true).expect("text root");
    let full = branch(&image, site, basics.into_any, false).expect("full root");
    assert!(!full.exits.contains(&text.exits[0]));
    assert_ne!(text.render, full.render);
    arguments::forwards(&image, text.render, 7).expect("text argument layout");
    arguments::forwards(&image, full.render, 9).expect("full argument layout");
    assert!(branch(&image, site, 0, false).is_none());
}
