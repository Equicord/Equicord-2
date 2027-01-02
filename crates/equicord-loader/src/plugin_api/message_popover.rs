//! Native message hover bar buttons and quick reaction controls.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{self, Op, Target};

static HOVER_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);
static REACT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MESSAGE_FIELD: AtomicUsize = AtomicUsize::new(0);
static IN_HOVER_BAR: AtomicBool = AtomicBool::new(false);

pub(crate) fn buttons_in_hover_bar() -> bool {
    #[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
    let hosted = crate::plugin_api::message_decorations::hosts_views();
    #[cfg(not(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64"))))]
    let hosted = false;
    hosted && IN_HOVER_BAR.load(Ordering::Acquire)
}

#[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
extern "C-unwind" fn react_button(bar: usize, show: *const bool, context: *const *const u8) -> usize {
    type Build = extern "C-unwind" fn(usize, *const bool, *const *const u8) -> usize;
    // SAFETY: set before the entry is patched.
    let original: Build = unsafe { std::mem::transmute(REACT_TRAMP.load(Ordering::Acquire)) };
    let field = MESSAGE_FIELD.load(Ordering::Relaxed);
    // SAFETY: the render passes its context by double reference, and the locator found the pointer to the
    // message id at `field` in it.
    let message = unsafe {
        context
            .as_ref()
            .and_then(|context| context.add(field).cast::<*const u64>().read().as_ref())
            .map_or(0, |id| *id)
    };
    let bar =
        std::panic::catch_unwind(|| crate::plugin_api::message_decorations::append_hover_bar_buttons(bar, message))
            .unwrap_or(bar);
    original(bar, show, context)
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Locate Phoenix's real floating chat `MessageHoverBar::render` by finding the unique
/// `"hover-bar"` ∩ `"MESSAGE_UTILITIES_A11Y_LABEL"` shell builder and picking its full-bar
/// caller (`>= 0x180` bytes).
pub fn locate_hover_bar_render(image: &Image) -> Result<usize, String> {
    let hb = functions_referencing(image, b"hover-bar");
    let a11y = functions_referencing(image, b"MESSAGE_UTILITIES_A11Y_LABEL");
    let shells: Vec<usize> = hb.intersection(&a11y).copied().collect();
    let [shell] = shells[..] else {
        return Err(format!("hover-bar shell not unique ({} matches)", shells.len()));
    };
    let mut callers: Vec<usize> = image
        .callers(shell)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(from, to)| to.saturating_sub(from) >= 0x180)
        .map(|(from, _)| from)
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let mut jumped_to = Vec::new();
    for &from in &callers {
        let Some((_, to)) = image.function_bounds(from) else {
            continue;
        };
        // The render can tail-jump or call into a second bar builder that calls the shell too.
        for insn in ops::code(image, from, to) {
            let target = match insn.op {
                Op::Call(Target::Direct(target)) | Op::Jump(Target::Direct(target)) => Some(target),
                Op::Call(Target::Slot(slot)) | Op::Jump(Target::Slot(slot)) => image.slot(slot, Slots::InCode),
                _ => None,
            };
            jumped_to.extend(target.filter(|target| !(from..to).contains(target)));
        }
    }
    callers.retain(|at| !jumped_to.contains(at));
    match callers[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "MessageHoverBar::render not unique ({} matches)",
            callers.len()
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverBarButtons {
    pub primitive: usize,
    pub react: usize,
    pub message_field: usize,
}

pub fn locate_hover_bar_buttons(image: &Image, render: usize) -> Result<HoverBarButtons, String> {
    let primitives: Vec<usize> = functions_referencing(image, b"bar-slot-").into_iter().collect();
    let [primitive] = primitives[..] else {
        return Err(format!("hover bar button not unique ({} matches)", primitives.len()));
    };
    let reactions = functions_referencing(image, b"ADD_REACTION");
    let mut builders: Vec<usize> = image
        .branches_of(render, Callees::DIRECT_AND_SLOT_CALLS)
        .into_iter()
        .map(|(_, target)| target)
        .filter(|target| reactions.contains(target) && image.callees(*target, Callees::DIRECT).contains(&primitive))
        .collect();
    builders.dedup();
    let [react] = builders[..] else {
        return Err(format!(
            "hover bar React builder not unique ({} matches)",
            builders.len()
        ));
    };
    let (_, end) = image.function_bounds(render).ok_or("hover bar render has no bounds")?;
    let mut props = Vec::new();
    let mut themes = Vec::new();
    let mut ids = Vec::new();
    // The context the render hands every button builder starts with its props and theme arguments and holds a
    // pointer to its copy of the message id.
    flow::walk(image, render, end, |insn, state| {
        if let Op::Store {
            src,
            pair,
            mem,
            size: 8,
        } = insn.op
        {
            for (word, value) in [Some(state.operand(src)), pair.map(|pair| state.value(pair))]
                .into_iter()
                .enumerate()
            {
                let (Some(value), Value::Stack(to)) = (value, state.address(mem, word as i64 * 8)) else {
                    continue;
                };
                match (value, state.pointee(value)) {
                    (Value::Argument(0), _) => props.push(to),
                    (Value::Argument(1), _) => themes.push(to),
                    (
                        Value::Stack(_),
                        Value::Loaded {
                            from: Holder::Argument(0),
                            size: 8,
                            ..
                        },
                    ) => ids.push(to),
                    _ => {}
                }
            }
        }
        ControlFlow::<()>::Continue(())
    });
    props.retain(|at| themes.contains(&(at + 8)));
    let mut fields: Vec<usize> = ids
        .iter()
        .flat_map(|&id| props.iter().filter_map(move |&props| usize::try_from(id - props).ok()))
        .filter(|field| (8..0x20).contains(field))
        .collect();
    fields.sort_unstable();
    fields.dedup();
    let [message_field] = fields[..] else {
        return Err(format!(
            "hover bar message id field not unique ({} matches)",
            fields.len()
        ));
    };
    if image.arm64 {
        Ok(())
    } else {
        match arguments::forwards(image, react, 3) {
            Ok(()) | Err(arguments::Refusal::Fewer { .. }) => Ok(()),
            Err(refusal) => Err(refusal.describe("hover bar React builder")),
        }
    }?;
    Ok(HoverBarButtons {
        primitive,
        react,
        message_field,
    })
}

extern "C" fn eq_hover_bar_pre(props: *mut u8) {
    if props.is_null() || (props as usize) < 0x10000 {
        return;
    }
    let show_all = crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.enabled", false);
    let custom_quick_reacts = buttons_in_hover_bar()
        && !crate::plugin_api::extensions::visible_matching(["message_popover"], |entry| {
            entry.owner == "MoreQuickReactions" && entry.meta["reactionEmoji"] == true
        })[0]
            .is_empty();
    // SAFETY: `props` is `&HoverBarProps` passed as `x0` (`rcx` or `rdi` on x86) to `MessageHoverBar::render`.
    // Verified field offsets on live binary (`0x103e59558`):
    //   +49 = show_quick_reacts, +52 = show_delete, +68 = can_add_reaction, +69 = can_edit.
    unsafe {
        if (*props.add(68) != 0 && custom_quick_reacts)
            || (show_all && crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noQuickReacts", true))
        {
            *props.add(49) = 0;
        }
        if show_all
            && crate::api::settings_model::get_or("plugins.ShowAllMessageButtons.noShiftDelete", true)
            && *props.add(69) != 0
        {
            *props.add(52) = 1;
        }
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_hover_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_hover_bar_entry}",
    ".p2align 2",
    "{eq_hover_bar_entry}:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    str x8, [sp, #48]",
    "    bl {hb_pre}",
    "    ldr x8, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    crate::utils::arm64::load_trampoline!("{hb_tramp}"),
    "    br x16",
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
    eq_hover_bar_entry = sym eq_hover_bar_entry,
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn eq_hover_bar_entry();
}

// The render tail-jumps, which arguments::forwards cannot follow, so this keeps every argument register and the stack.
#[cfg(all(target_arch = "x86_64", windows))]
core::arch::global_asm!(
    ".globl eq_hover_bar_entry",
    ".p2align 4",
    "eq_hover_bar_entry:",
    "    push rcx",
    "    push rdx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x68",
    "    movdqu [rsp + 0x20], xmm0",
    "    movdqu [rsp + 0x30], xmm1",
    "    movdqu [rsp + 0x40], xmm2",
    "    movdqu [rsp + 0x50], xmm3",
    "    call {hb_pre}",
    "    movdqu xmm0, [rsp + 0x20]",
    "    movdqu xmm1, [rsp + 0x30]",
    "    movdqu xmm2, [rsp + 0x40]",
    "    movdqu xmm3, [rsp + 0x50]",
    "    add rsp, 0x68",
    "    pop r9",
    "    pop r8",
    "    pop rdx",
    "    pop rcx",
    "    jmp qword ptr [rip + {hb_tramp}]",
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);
#[cfg(all(target_arch = "x86_64", not(windows)))]
core::arch::global_asm!(
    ".globl eq_hover_bar_entry",
    ".p2align 4",
    "eq_hover_bar_entry:",
    "    push rdi",
    "    push rsi",
    "    push rdx",
    "    push rcx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x88",
    "    movdqu [rsp], xmm0",
    "    movdqu [rsp + 0x10], xmm1",
    "    movdqu [rsp + 0x20], xmm2",
    "    movdqu [rsp + 0x30], xmm3",
    "    movdqu [rsp + 0x40], xmm4",
    "    movdqu [rsp + 0x50], xmm5",
    "    movdqu [rsp + 0x60], xmm6",
    "    movdqu [rsp + 0x70], xmm7",
    "    call {hb_pre}",
    "    movdqu xmm0, [rsp]",
    "    movdqu xmm1, [rsp + 0x10]",
    "    movdqu xmm2, [rsp + 0x20]",
    "    movdqu xmm3, [rsp + 0x30]",
    "    movdqu xmm4, [rsp + 0x40]",
    "    movdqu xmm5, [rsp + 0x50]",
    "    movdqu xmm6, [rsp + 0x60]",
    "    movdqu xmm7, [rsp + 0x70]",
    "    add rsp, 0x88",
    "    pop r9",
    "    pop r8",
    "    pop rcx",
    "    pop rdx",
    "    pop rsi",
    "    pop rdi",
    "    jmp qword ptr [rip + {hb_tramp}]",
    hb_pre = sym eq_hover_bar_pre,
    hb_tramp = sym HOVER_BAR_TRAMP,
);

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let hb = match locate_hover_bar_render(image) {
        Ok(at) => at,
        Err(err) => return format!("message_popover: {err}"),
    };
    let mut msg = String::new();
    // SAFETY: the render entry preserves all arguments before jumping to the trampoline.
    match unsafe { Hook::install(hb, eq_hover_bar_entry as *const () as usize, &HOVER_BAR_TRAMP) } {
        Ok(hook) => {
            std::mem::forget(hook);
            msg.push_str(&format!(
                "message_popover: hooked MessageHoverBar at {:#x}",
                hb - image.base
            ));
        }
        Err(err) => msg.push_str(&format!(
            "message_popover: MessageHoverBar hook failed at {hb:#x}: {err}"
        )),
    }
    #[cfg(any(target_arch = "x86_64", all(target_os = "macos", target_arch = "aarch64")))]
    match locate_hover_bar_buttons(image, hb) {
        Ok(buttons) => {
            MESSAGE_FIELD.store(buttons.message_field, Ordering::Relaxed);
            // SAFETY: `buttons.react` takes three pointer arguments and returns the bar, checked by the locator,
            // and the detour forwards all three.
            match unsafe { Hook::install(buttons.react, react_button as *const () as usize, &REACT_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    IN_HOVER_BAR.store(true, Ordering::Release);
                    msg.push_str(&format!(" (+ plugin buttons at {:#x})", buttons.react - image.base));
                }
                Err(err) => msg.push_str(&format!(
                    " (+ plugin buttons: hook failed at {:#x}: {err})",
                    buttons.react - image.base
                )),
            }
        }
        Err(err) => msg.push_str(&format!(" (+ plugin buttons: {err})")),
    }
    msg
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Offset, Pins};

    #[test]
    fn locates_message_popover_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "message_popover");
            let menu = super::functions_referencing(&image, b"message-menu");
            let actions = super::functions_referencing(&image, b"Message Actions");
            let mut anchors = menu.intersection(&actions).copied();
            let renderer = anchors.next().filter(|_| anchors.next().is_none());
            pins.pin("renderer", renderer.map(|at| Address(at - image.base)));
            let hover_bar = super::locate_hover_bar_render(&image).ok();
            if let Some(at) = renderer {
                assert_ne!(hover_bar, Some(at), "the per-row menu anchor is not a hover bar");
            }
            pins.pin("hover_bar", hover_bar.map(|at| Address(at - image.base)));
            let buttons = hover_bar.map(|render| {
                super::locate_hover_bar_buttons(&image, render).unwrap_or_else(|err| panic!("{variable}: {err}"))
            });
            pins.pin("bar_button", buttons.map(|found| Address(found.primitive - image.base)));
            pins.pin("react_button", buttons.map(|found| Address(found.react - image.base)));
            pins.pin("bar_message_offset", buttons.map(|found| Offset(found.message_field)));
        }
    }

    #[test]
    fn hover_bar_buttons_are_28_px_with_20_px_icons() {
        use crate::utils::flow::{self, Value};
        use crate::utils::ops::Op;
        use std::ops::ControlFlow;
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let render = super::locate_hover_bar_render(&image).unwrap();
            let primitive = super::locate_hover_bar_buttons(&image, render).unwrap().primitive;
            let (_, end) = image.function_bounds(primitive).unwrap();
            let mut floats = Vec::new();
            flow::walk(&image, primitive, end, |insn, state| {
                if let Op::Store { src, size: 4, .. } = insn.op
                    && let Value::Constant(bits) = state.operand(src)
                {
                    floats.push(f32::from_bits(bits as u32));
                }
                ControlFlow::<()>::Continue(())
            });
            assert!(
                floats.contains(&28.0) && floats.contains(&20.0),
                "{variable}: {floats:?}"
            );
        }
    }
}
