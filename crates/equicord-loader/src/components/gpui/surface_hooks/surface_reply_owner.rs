//! Keep one native reply child alive between MessageRow::render and Leyline layout.

use std::cell::RefCell;
use std::sync::OnceLock;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use super::locate::{body, target};
use super::surface_reply::reply_preview_generation;
use crate::api::{gateway, state};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::message_decorations::{RENDERING_ROW, rendered_channel};
use crate::utils::{arguments, hook::replace_direct_call, image::Image};

pub(super) struct Transfer {
    sites: [usize; 2],
    constructor: usize,
    release: usize,
}

static CHILD: OnceLock<Transfer> = OnceLock::new();

struct SharedRender {
    render: usize,
    clone_el: usize,
}

static SHARED_RENDER: OnceLock<SharedRender> = OnceLock::new();

pub(super) fn sole_caller(image: &Image, entry: usize) -> Option<usize> {
    let [site]: [usize; 1] = image.call_refs(entry).try_into().ok()?;
    image.function_start(site)
}

// From the Div builder walk back through the Leyline backend to the
// recursive El renderer. Its shared-owner adapter clones argument 1 into
// a stack local, renders that exact local, then destroys it.
pub(super) fn shared_sites(image: &Image, builder_site: usize) -> Option<(usize, usize, usize, usize)> {
    let backend = image.function_start(builder_site)?;
    let renderer = sole_caller(image, sole_caller(image, backend)?)?;
    let mut sites = image.call_refs(renderer).into_iter().filter_map(|site| {
        let adapter = image.function_start(site)?;
        let code = body(image, adapter)?;
        let mut calls = code
            .iter()
            .enumerate()
            .filter_map(|(index, i)| Some((index, target(i)?)));
        let (copy, clone_el) = calls.next()?;
        let (render, entry) = calls.next()?;
        let (drop, _) = calls.next()?;
        if calls.next().is_some() || entry != renderer || code[render].ip() as usize != site {
            return None;
        }
        let local = code.get(copy.checked_sub(2)?)?;
        let output = &code[copy - 1];
        let input = code.get(render.checked_sub(3)?)?;
        let cleanup = &code[drop - 1];
        if local.mnemonic() != Mnemonic::Lea
            || local.memory_base() != Register::RBP
            || output.mnemonic() != Mnemonic::Mov
            || output.op0_register() != Register::RCX
            || output.op1_register() != local.op0_register()
            || input.mnemonic() != Mnemonic::Mov
            || input.op0_register() != Register::RDX
            || input.op1_register() != local.op0_register()
            || cleanup.mnemonic() != Mnemonic::Lea
            || cleanup.op0_register() != Register::RCX
            || cleanup.memory_base() != Register::RBP
            || cleanup.memory_displacement64() != local.memory_displacement64()
        {
            return None;
        }
        let [outer]: [usize; 1] = image.call_refs(adapter).try_into().ok()?;
        let parent = body(image, image.function_start(outer)?)?;
        let at = parent.iter().position(|i| i.ip() as usize == outer)?;
        let before = &parent[at.checked_sub(7)?..at];
        if before[0].code() != Code::Add_rm64_imm8
            || before[0].op0_register() != Register::RDX
            || before[0].immediate8() as usize != 2 * size_of::<usize>()
            || !before[2..6].iter().rev().enumerate().all(|(n, i)| {
                i.code() == Code::Mov_rm64_r64
                    && i.memory_base() == Register::RSP
                    && i.memory_displacement64() == 32 + n as u64 * 8
            })
        {
            return None;
        }
        arguments::forwards(image, adapter, 8).ok()?;
        arguments::forwards(image, clone_el, 2).ok()?;
        Some((outer, adapter, code[copy].ip() as usize, clone_el))
    });
    sites.next().filter(|_| sites.next().is_none())
}

// Each of these Windows cleanup funclets releases one owned Rc<El>.
// The optional child cleanup tests the saved child for null first.
fn cleanup(image: &Image, entry: usize) -> Option<(usize, usize)> {
    let (_, end) = image.function_bounds(entry)?;
    let mut calls = body(image, end)?.into_iter().filter_map(|i| target(&i));
    let drop = calls.next().filter(|_| calls.next().is_none())?;
    Some((drop, end))
}

fn count_at(i: &iced_x86::Instruction, offset: u64) -> bool {
    i.memory_base() == Register::RCX && i.memory_index() == Register::None && i.memory_displacement64() == offset
}

// The drop thunk loads the allocation from its handle. Shared owners take
// the decrement path. Only the unique owner may recycle an element.
fn rc_drop(image: &Image, release: usize) -> Option<()> {
    let mut code = Decoder::with_ip(64, image.read(release, 16)?, release as u64, DecoderOptions::NONE);
    let load = code.decode();
    let jump = code.decode();
    if load.code() != Code::Mov_r64_rm64
        || load.op0_register() != Register::RCX
        || !count_at(&load, 0)
        || jump.mnemonic() != Mnemonic::Jmp
        || jump.op0_kind() != OpKind::NearBranch64
    {
        return None;
    }
    let drop = body(image, jump.near_branch_target() as usize)?;
    let [weak, shared, strong, cloned] = drop.windows(4).find(|p| {
        p[0].code() == Code::Cmp_rm64_imm8
            && p[2].code() == Code::Cmp_rm64_imm8
            && count_at(&p[0], 8)
            && count_at(&p[2], 0)
    })?
    else {
        return None;
    };
    if weak.immediate8() != 1
        || strong.immediate8() != 1
        || shared.mnemonic() != Mnemonic::Jne
        || cloned.mnemonic() != Mnemonic::Jne
        || shared.near_branch_target() != cloned.near_branch_target()
    {
        return None;
    }
    let dec = drop.iter().find(|i| i.ip() == shared.near_branch_target())?;
    (dec.code() == Code::Dec_rm64 && count_at(dec, 0)).then_some(())
}

// Both callers supply three words, an XMM3 scalar, and five stack slots.
// The final two words are either the callback pair or one zeroed vector.
fn constructor_arguments(image: &Image, site: usize) -> Option<()> {
    let caller = body(image, image.function_start(site)?)?;
    let at = caller.iter().position(|i| i.ip() as usize == site)?;
    let [a, b, c, width, mode, height, first, source, context, scalar] = &caller[at.checked_sub(10)?..at] else {
        return None;
    };
    let stack = |i: &iced_x86::Instruction, at| {
        i.memory_base() == Register::RSP
            && i.memory_index() == Register::None
            && i.memory_displacement64() == at
            && i.op0_kind() == OpKind::Memory
    };
    let pair = (stack(c, 0x38)
        && c.mnemonic() == Mnemonic::Movups
        && b.mnemonic() == Mnemonic::Xorps
        && b.op0_register() == b.op1_register()
        && b.op0_register() == c.op1_register())
        || (stack(c, 0x38) && c.code() == Code::Mov_rm64_r64 && stack(a, 0x40) && a.code() == Code::Mov_rm64_r64);
    (pair
        && stack(width, 0x30)
        && width.mnemonic() == Mnemonic::Movss
        && stack(mode, 0x28)
        && mode.code() == Code::Mov_rm32_r32
        && stack(height, 0x20)
        && height.mnemonic() == Mnemonic::Movss
        && first.op0_register() == Register::RCX
        && source.op0_register() == Register::RDX
        && context.op0_register() == Register::R8
        && scalar.op0_register() == Register::XMM3
        && scalar.mnemonic() == Mnemonic::Movaps)
        .then_some(())
}

pub(super) fn locate(image: &Image, formatter: usize, setter: usize) -> Option<Transfer> {
    let constructor = image.function_start(formatter)?;
    let (release, _) = cleanup(image, setter)?;
    if cleanup(image, constructor)?.0 != release {
        return None;
    }
    rc_drop(image, release)?;
    arguments::forwards(image, constructor, 9).ok()?;
    let sites: [usize; 2] = image.call_refs(constructor).try_into().ok()?;
    for site in sites {
        constructor_arguments(image, site)?;
    }
    let rows = functions_referencing(image, b"message-article");
    let mut calls = image
        .call_refs(constructor)
        .into_iter()
        .filter(|site| image.function_start(*site).is_some_and(|entry| rows.contains(&entry)));
    let call = calls.next().filter(|_| calls.next().is_none())?;
    let row = body(image, image.function_start(call)?)?;
    let at = row.iter().position(|i| i.ip() as usize == call)?;
    let (index, save) = row
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|(_, i)| i.mnemonic() != Mnemonic::Nop)?;
    if save.code() != Code::Mov_rm64_r64
        || save.op1_register() != Register::RAX
        || save.memory_base() != Register::RBP
        || save.memory_index() != Register::None
    {
        return None;
    }
    let mut later = row[index + 1..].iter();
    let load = later
        .find(|i| i.memory_base() == Register::RBP && i.memory_displacement64() == save.memory_displacement64())?;
    if load.code() != Code::Mov_r64_rm64
        || load.op0_register() != Register::RDX
        || load.memory_index() != Register::None
    {
        return None;
    }
    let child = later.take(12).find(|i| i.mnemonic() == Mnemonic::Call)?;
    let append = target(child)?;
    let (parent_drop, parent_cleanup) = cleanup(image, append)?;
    if parent_drop != release || cleanup(image, parent_cleanup)?.0 != release {
        return None;
    }
    let other = sites.into_iter().find(|&site| site != call)?;
    if cleanup(image, image.function_start(other)?)?.0 != release {
        return None;
    }
    Some(Transfer {
        sites,
        constructor,
        release,
    })
}

struct Retained {
    rc: usize,
    ids: [usize; 3],
    generation: u64,
    release: unsafe extern "C-unwind" fn(*mut usize),
}

impl Drop for Retained {
    fn drop(&mut self) {
        // SAFETY: release the single retained count on the owning draw thread
        // through the exact native cleanup shared by setter and child transfer.
        unsafe { (self.release)(&mut self.rc) };
    }
}

thread_local! {
    static FRAME: RefCell<Option<Vec<Retained>>> = const { RefCell::new(None) };
    static CLONED: RefCell<Option<(Retained, usize)>> = const { RefCell::new(None) };
}

struct CloneScope(Option<(Retained, usize)>);

impl Drop for CloneScope {
    fn drop(&mut self) {
        drop(CLONED.replace(self.0.take()));
    }
}

unsafe extern "C-unwind" fn clone_el(out: usize, source: usize) -> usize {
    // SAFETY: the adapter calls this two-argument clone on its own stack slot.
    let original: unsafe extern "C-unwind" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(SHARED_RENDER.get().expect("installed El clone").clone_el) };
    let result = unsafe { original(out, source) };
    CLONED.with_borrow_mut(|pending| {
        if let Some((child, slot)) = pending
            && *slot == 0
            && source.checked_sub(2 * size_of::<usize>()) == Some(child.rc)
        {
            *slot = out;
        }
    });
    result
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C-unwind" fn render_shared(
    out: usize,
    source: usize,
    mode: u8,
    context: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
) {
    // SAFETY: the adapter takes four register and four stack arguments.
    // The caller consumes only the output slot and overwrites RAX.
    let original: unsafe extern "C-unwind" fn(usize, usize, u8, usize, usize, usize, usize, usize) =
        unsafe { std::mem::transmute(SHARED_RENDER.get().expect("installed shared El render").render) };
    let child = take_retained(source);
    let _scope = child.map(|child| CloneScope(CLONED.replace(Some((child, 0)))));
    unsafe { original(out, source, mode, context, a, b, c, d) };
}

pub(super) struct Frame(Option<Vec<Retained>>);

pub(super) fn begin_frame() -> Frame {
    Frame(FRAME.replace(Some(Vec::new())))
}

impl Drop for Frame {
    fn drop(&mut self) {
        // Restore the parent first. Dropping unused native children can reenter GPUI.
        drop(FRAME.replace(self.0.take()));
    }
}

fn take_retained(element: usize) -> Option<Retained> {
    let rc = element.checked_sub(2 * size_of::<usize>())?;
    FRAME.with_borrow_mut(|frame| {
        let children = frame.as_mut()?;
        let index = children.iter().position(|child| child.rc == rc)?;
        Some(children.swap_remove(index))
    })
}

pub(super) fn take(element: usize) -> Option<[usize; 3]> {
    if element == 0 {
        return None;
    }
    let child = CLONED
        .with_borrow_mut(|pending| {
            let (_, slot) = pending.as_ref()?;
            if *slot != element {
                return None;
            }
            Some(pending.take()?.0)
        })
        .or_else(|| take_retained(element))?;
    let [channel, source, account] = child.ids.map(|v| v as u64);
    if account != state::account_generation()
        || child.generation != reply_preview_generation()
        || rendered_channel(source) != Some(channel)
        || gateway::private_preview(source)
        || state::reply_target(channel, source).is_none()
    {
        return None;
    }
    Some(child.ids)
}

pub(super) fn bound_clone(element: usize) -> bool {
    element != 0 && CLONED.with_borrow(|pending| pending.as_ref().is_some_and(|(_, slot)| *slot == element))
}

type Constructor = unsafe extern "C-unwind" fn(usize, u64, usize, f32, f32, u32, f32, usize, usize) -> usize;

#[allow(clippy::too_many_arguments)]
unsafe extern "C-unwind" fn construct(
    reply: usize,
    source: u64,
    context: usize,
    scalar: f32,
    height: f32,
    mode: u32,
    width: f32,
    callback: usize,
    payload: usize,
) -> usize {
    let transfer = CHILD.get().expect("installed reply constructor");
    // SAFETY: both call sites agree on the mixed Win64 argument layout.
    // The original consumes the callback pair and returns a complete Rc<El>.
    let original: Constructor = unsafe { std::mem::transmute(transfer.constructor) };
    if !gateway::observes_reply_previews() && !crate::plugin_api::extensions::has_visible_slot("message_link_tooltip") {
        return unsafe { original(reply, source, context, scalar, height, mode, width, callback, payload) };
    }
    let generation = reply_preview_generation();
    let account = state::account_generation();
    let row = RENDERING_ROW.get();
    let rc = unsafe { original(reply, source, context, scalar, height, mode, width, callback, payload) };
    if rc == 0
        || !rc.is_multiple_of(align_of::<usize>())
        || row.1 != source
        || row != RENDERING_ROW.get()
        || account != state::account_generation()
        || generation != reply_preview_generation()
        || rendered_channel(source) != Some(row.0)
        || gateway::private_preview(source)
        || state::reply_target(row.0, source).is_none()
    {
        return rc;
    }
    let ids = [row.0 as usize, source as usize, account as usize];
    FRAME.with_borrow_mut(|frame| {
        let Some(children) = frame else {
            return;
        };
        // SAFETY: the completed return value is still owned by the caller.
        // Both caller cleanups use the same non-atomic Rc destructor.
        let count = rc as *mut usize;
        let strong = unsafe { count.read() };
        if !(1..isize::MAX as usize).contains(&strong) {
            return;
        }
        children.reserve(1);
        let release =
            unsafe { std::mem::transmute::<usize, unsafe extern "C-unwind" fn(*mut usize)>(transfer.release) };
        unsafe { count.write(strong + 1) };
        children.push(Retained {
            rc,
            ids,
            generation,
            release,
        });
    });
    rc
}

pub(super) fn install(image: &Image, formatter: usize, setter: usize, builder_site: usize) -> Result<(), String> {
    let transfer = locate(image, formatter, setter).ok_or("native reply arguments or Rc ownership")?;
    let (outer, render, copy, clone) = shared_sites(image, builder_site).ok_or("shared El adapter")?;
    replace_direct_call(image, copy, clone, clone_el as *const () as usize, || {
        SHARED_RENDER
            .set(SharedRender {
                render,
                clone_el: clone,
            })
            .map_err(|_| "El clone already installed")
    })?;
    replace_direct_call(image, outer, render, render_shared as *const () as usize, || Ok(()))?;
    let [first, second] = transfer.sites;
    let constructor = transfer.constructor;
    let detour = construct as *const () as usize;
    replace_direct_call(image, first, constructor, detour, || {
        CHILD.set(transfer).map_err(|_| "reply constructor already installed")
    })?;
    replace_direct_call(image, second, constructor, detour, || Ok(()))?;
    if let Err(error) = super::surface_reply_root::install(image, builder_site) {
        crate::log(&format!("messages: reply root Div unavailable, {error}"));
    }
    Ok(())
}

#[test]
fn nested_draw_unwind_restores_the_outer_collector() {
    unsafe extern "C-unwind" fn release(handle: *mut usize) {
        // SAFETY: test frames are nested within the lifetime of the counts below.
        let count = unsafe { &*(*handle as *const std::cell::Cell<usize>) };
        count.set(count.get() - 1);
    }
    let retain = |count: &std::cell::Cell<usize>| {
        let rc = std::ptr::from_ref(count) as usize;
        count.set(count.get() + 1);
        FRAME.with_borrow_mut(|frame| {
            frame.as_mut().unwrap().push(Retained {
                rc,
                ids: [0, 0, state::account_generation().wrapping_add(1) as usize],
                generation: reply_preview_generation(),
                release,
            })
        });
        rc + 2 * size_of::<usize>()
    };
    let outer_count = std::cell::Cell::new(0);
    let nested_count = std::cell::Cell::new(0);
    assert!(FRAME.with_borrow(Option::is_none));
    let outer = begin_frame();
    let element = retain(&outer_count);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _nested = begin_frame();
        retain(&nested_count);
        let _ = take(element);
        panic!("draw unwound");
    }));
    assert!(result.is_err());
    assert_eq!(nested_count.get(), 0);
    assert_eq!(outer_count.get(), 1);
    assert_eq!(take(element + 1), None);
    assert_eq!(outer_count.get(), 1);
    assert_eq!(take(element), None);
    assert_eq!(outer_count.get(), 0);
    let local = 0x1000;
    let child = take_retained(retain(&outer_count)).unwrap();
    let scope = CloneScope(CLONED.replace(Some((child, local))));
    let nested = std::panic::catch_unwind(|| {
        let _nested = CloneScope(CLONED.replace(None));
        let _ = take(local);
        panic!("nested render unwound");
    });
    assert!(nested.is_err());
    assert_eq!(outer_count.get(), 1);
    assert_eq!(take(local + 1), None);
    assert_eq!(outer_count.get(), 1);
    assert_eq!(take(local), None);
    assert_eq!(outer_count.get(), 0);
    drop(scope);
    assert!(CLONED.with_borrow(Option::is_none));
    retain(&outer_count);
    drop(outer);
    assert_eq!(outer_count.get(), 0);
    assert!(FRAME.with_borrow(Option::is_none));
}
