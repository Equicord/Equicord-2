//! The editor's resolved user token owns a profile action. Its label is
//! the only child of a horizontal Div which becomes one editor element.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};

use super::{WORD, direct_call, functions_referencing, literal, markup_code};
use crate::api::state;
use crate::components::gpui::{Div, Gpui, locate as gpui, surface_layers};
use crate::plugin_api::{chat_buttons, composer, extensions, notifications};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

#[cfg(test)]
#[path = "message_input_geometry.rs"]
mod geometry;

struct Token {
    site: usize,
    render: usize,
    profile: usize,
    action: usize,
    label: usize,
    child: usize,
}

// Only the user action forwards the last word of its capture as the user
// and the leading pair as the optional guild to the native profile opener.
fn profile_action(image: &Image, table: usize) -> bool {
    let slot = |i: usize| image.read_uint(table + i * WORD, WORD);
    let Some(method) = slot(3) else { return false };
    if slot(0) != Some(0)
        || slot(1) != Some(3 * WORD)
        || slot(2) != Some(WORD)
        || slot(4) != Some(method)
        || slot(5) != Some(method)
    {
        return false;
    }
    let Some((start, end)) = image.function_bounds(method).filter(|&(start, _)| start == method) else {
        return false;
    };
    let field = |word: usize| Value::Loaded {
        from: Holder::Argument(0),
        offset: (word * WORD) as i64,
        size: WORD as u8,
    };
    let Some(wrapper) = flow::walk(image, start, end, |i, state| {
        if let Op::Jump(Target::Direct(to)) = i.op
            && state.argument(1) == field(2)
            && state.argument(2) == field(0)
            && state.argument(3) == field(1)
        {
            return ControlFlow::Break(to);
        }
        ControlFlow::Continue(())
    }) else {
        return false;
    };
    let calls = image.callees(wrapper, Callees::DIRECT);
    matches!(calls.as_slice(), [open] if image.functions_in_file(b"ops-profile/src/application_widgets.rs")
        .iter().any(|&(entry, _)| entry == *open))
}

fn pair(load: &Instruction, store: &Instruction) -> bool {
    load.mnemonic() == Mnemonic::Movups
        && store.mnemonic() == Mnemonic::Movups
        && load.memory_base() != Register::None
        && store.memory_base() != Register::None
        && load.op0_register() == store.op1_register()
}

// The profile handler owns a reference-counted copy, with the data after
// the two counts. Verify the allocation, pair copy and separate ID copy.
fn copies_profile(image: &Image, make: usize) -> bool {
    let Some(code) = markup_code(image, make) else {
        return false;
    };
    let Some((start, end)) = image.function_bounds(make) else {
        return false;
    };
    let mut allocated = false;
    let mut counts = [false; 2];
    let mut id = false;
    flow::walk::<()>(image, start, end, |i, state| {
        match i.op {
            Op::Call(Target::Direct(_))
                if state.argument(0) == Value::Constant((5 * WORD) as u64)
                    && state.argument(1) == Value::Constant(WORD as u64) =>
            {
                allocated = true
            }
            Op::Store { mem, src, size: 8, .. }
                if allocated && matches!(state.address(mem, -mem.offset), Value::Returned(_)) =>
            {
                let at = mem.offset as usize;
                if at < 2 * WORD && at.is_multiple_of(WORD) {
                    counts[at / WORD] = state.operand(src) == Value::Constant(1);
                } else if at == 4 * WORD {
                    id = state.operand(src)
                        == Value::Loaded {
                            from: Holder::Argument(0),
                            offset: (2 * WORD) as i64,
                            size: 8,
                        };
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    id && counts == [true; 2]
        && code.windows(2).any(|p| {
            pair(&p[0], &p[1])
                && p[0].memory_displacement64() == 0
                && p[1].memory_base() == Register::RAX
                && p[1].memory_displacement64() as usize == 2 * WORD
        })
}

// Follow the Rc and vtable through the temporary stack slot into the
// second renderer argument. The token's own ElementId is a position.
fn action_field(image: &Image, before: &[Instruction], render: usize) -> Option<(usize, usize)> {
    let mut candidates = before.windows(5).enumerate().filter_map(|(index, p)| {
        let [make, _, owned, table, saved] = p else { return None };
        let make = direct_call(make)?;
        if owned.code() != Code::Mov_rm64_r64
            || owned.op1_register() != Register::RAX
            || owned.memory_base() != Register::RBP
            || !table.is_ip_rel_memory_operand()
            || table.mnemonic() != Mnemonic::Lea
            || saved.code() != Code::Mov_rm64_r64
            || saved.op1_register() != table.op0_register()
            || saved.memory_base() != Register::RBP
            || saved.memory_displacement64() != owned.memory_displacement64().checked_add(WORD as u64)?
        {
            return None;
        }
        let profile = table.ip_rel_memory_address() as usize;
        if !profile_action(image, profile) || !copies_profile(image, make) {
            return None;
        }
        let mut moves = before[index + p.len()..].windows(2).filter(|w| {
            pair(&w[0], &w[1])
                && w[0].memory_base() == Register::RBP
                && w[0].memory_displacement64() == owned.memory_displacement64()
                && w[1].memory_base() == Register::RDX
        });
        let placed = moves.next().filter(|_| moves.next().is_none())?;
        let offset = placed[1].memory_displacement64() as usize;
        let (start, end) = image.function_bounds(render)?;
        let mut reads = [false; 2];
        flow::walk::<()>(image, start, end, |i, state| {
            if let Op::Load { mem, size: 8, .. } = i.op {
                for (word, read) in reads.iter_mut().enumerate() {
                    *read |= state.load(mem, 0, 8)
                        == Value::Loaded {
                            from: Holder::Argument(1),
                            offset: (offset + word * WORD) as i64,
                            size: 8,
                        };
                }
            }
            ControlFlow::Continue(())
        });
        (reads == [true; 2]).then_some((profile, offset))
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

// The label goes through the AnyElement identity conversion. A typed
// Div, SharedString or button child is not interchangeable with it.
fn moves_element(image: &Image, entry: usize) -> bool {
    let Some(bytes) = image.read(entry, 32) else {
        return false;
    };
    let code: Vec<_> = Decoder::with_ip(64, bytes, entry as u64, DecoderOptions::NONE)
        .into_iter()
        .take_while(|i| i.mnemonic() != Mnemonic::Ret)
        .collect();
    let [out, low, high, second, first] = code.as_slice() else {
        return false;
    };
    out.op0_register() == Register::RAX
        && out.op1_register() == Register::RCX
        && [low, high].iter().all(|i| i.memory_base() == Register::RDX)
        && [first, second].iter().all(|i| i.memory_base() == Register::RCX)
        && pair(low, first)
        && pair(high, second)
        && low.memory_displacement64() == 0
        && first.memory_displacement64() == 0
        && high.memory_displacement64() as usize == 2 * WORD
        && second.memory_displacement64() as usize == 2 * WORD
}

fn label_child(image: &Image, render: usize, basics: &gpui::Basics) -> Option<(usize, usize)> {
    let calls = image.branches_of(render, Callees::DIRECT);
    let mut candidates = calls.windows(4).filter_map(|p| {
        let [(_, flex), (_, align), (_, _), (site, child)] = *p else {
            return None;
        };
        if flex != basics.div_flex || align == basics.flex_col {
            return None;
        }
        let (start, end) = image.function_bounds(child)?;
        let calls = gpui::direct_calls(image, start, end - start, true).ok()?;
        let [convert, append, ..] = calls.as_slice() else {
            return None;
        };
        (moves_element(image, *convert)
            && surface_layers::appends_element(image, *append, basics)
            && surface_layers::returns_div(image, start, end))
        .then_some((site, child))
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

fn locate(image: &Image) -> Result<Token, String> {
    let users = b"text-area-user-mention";
    let editors = functions_referencing(image, users);
    let games = functions_referencing(image, b"text-area-game-mention");
    let mut sources = editors.intersection(&games);
    let editor = *sources
        .next()
        .filter(|_| sources.next().is_none())
        .ok_or("unique chat editor token switch")?;
    let code = markup_code(image, editor).ok_or("editor token switch")?;
    let marker = literal(image, &code, users).ok_or("editor user token")?;
    let basics = gpui::basics(image)?;
    let mentions = image.functions_in_file(b"discord-desktop-chat-editor-view/src/editor/mentions.rs");
    let mut sites = code.iter().enumerate().skip(marker).filter_map(|(index, ins)| {
        let render = direct_call(ins)?;
        if !mentions.iter().any(|&(entry, _)| entry == render) {
            return None;
        }
        let (label, child) = label_child(image, render, &basics)?;
        Some((index, render, label, child))
    });
    let (index, render, label, child) = sites
        .next()
        .filter(|_| sites.next().is_none())
        .ok_or("unique editor user label")?;
    let (profile, action) = action_field(image, &code[marker..index], render).ok_or("editor user profile action")?;
    arguments::forwards(image, render, 5).map_err(|err| err.describe("editor user token"))?;
    arguments::forwards(image, child, 3).map_err(|err| err.describe("editor user label"))?;
    Ok(Token {
        site: code[index].ip() as usize,
        render,
        profile,
        action,
        label,
        child,
    })
}

fn editor_callback(image: &Image, token: &Token) -> Option<usize> {
    let formatter = image.function_start(token.site)?;
    let editors = image.functions_in_file(b"discord-desktop-chat-editor-view/src/editor.rs");
    let mut callbacks = image
        .callers(formatter)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|&callback| {
            editors.iter().any(|&(entry, _)| entry == callback)
                && image.pointer_refs(callback).into_iter().any(|slot| {
                    let Some(invoke) = slot.checked_sub(WORD).and_then(|at| image.read_uint(at, WORD)) else {
                        return false;
                    };
                    image.read_uint(slot + WORD, WORD) == Some(callback)
                        && image.callees(invoke, Callees::DIRECT).contains(&callback)
                })
        });
    let callback = callbacks.next().filter(|_| callbacks.next().is_none())?;
    arguments::forwards(image, callback, 6).ok()?;
    Some(callback)
}

// The token callback first reads its RichTextState using the captured
// entity, the original token and App. Require both halves of the generation-
// tagged ID at the start of that entity before using its identity.
fn editor_field(image: &Image, callback: usize) -> Option<(usize, usize)> {
    let (_, end) = image.function_bounds(callback)?;
    let (reader, field, input, app) = flow::walk(image, callback, end, |i, state| {
        if let Op::Call(Target::Direct(to)) = i.op {
            return ControlFlow::Break((to, state.argument(0), state.argument(1), state.argument(2)));
        }
        ControlFlow::Continue(())
    })?;
    let Value::Offset {
        from: Holder::Argument(1),
        offset,
    } = field
    else {
        return None;
    };
    let offset = usize::try_from(offset).ok()?;
    if input != Value::Argument(2) || app != Value::Argument(5) || !offset.is_multiple_of(WORD) {
        return None;
    }
    let code = markup_code(image, reader)?;
    literal(image, &code, b"mana_gpui::components::rich_text::state::RichTextState")?;
    let call = code.iter().position(|i| direct_call(i).is_some())?;
    let part = |i: &Instruction, reg, at| {
        i.code() == Code::Mov_r32_rm32
            && i.op0_register() == reg
            && i.memory_base() == Register::RCX
            && i.memory_index() == Register::None
            && i.memory_displacement64() == at
    };
    code[..call]
        .windows(2)
        .any(|p| part(&p[0], Register::EDX, 0) && part(&p[1], Register::R8D, 4))
        .then_some((reader, offset))
}

static EDITOR: AtomicUsize = AtomicUsize::new(0);
static EDITOR_FIELD: OnceLock<usize> = OnceLock::new();
static TOKEN: OnceLock<Token> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

// Borrow only the typed profile capture, before the original call consumes
// it. The optional guild's payload is uninitialized for a DM.
unsafe fn identity(action: *const *const u64, profile: usize) -> Option<(u64, Option<u64>)> {
    // SAFETY: action_field located this Rc, copies_profile verified both
    // header words and the allocation, and profile_action verified the
    // capture type and field order. No pointer escapes the call.
    unsafe {
        let owner = action.read_unaligned();
        if owner.is_null() || !owner.is_aligned() || action.add(1).read_unaligned() as usize != profile {
            return None;
        }
        let guild = match owner.add(2).read() {
            0 => None,
            1 => Some(owner.add(3).read()),
            _ => return None,
        };
        let user = owner.add(4).read();
        (extensions::is_snowflake(user) && guild.is_none_or(extensions::is_snowflake)).then_some((user, guild))
    }
}

thread_local! {
    static INPUT: Cell<Option<(u64, usize, usize)>> = const { Cell::new(None) };
    static AVATAR: Cell<Option<(u64, String)>> = const { Cell::new(None) };
}

struct InputScope(Option<(u64, usize, usize)>);

impl Drop for InputScope {
    fn drop(&mut self) {
        INPUT.set(self.0);
    }
}

fn current_input(window: usize, app: usize) -> Option<u64> {
    let (id, owner, session) = INPUT.get()?;
    (id != 0 && owner == window && session == app).then_some(id)
}

type Editor = extern "C-unwind" fn(*mut u8, *const u8, *mut u8, *const u8, usize, usize) -> *mut u8;

extern "C-unwind" fn editor(
    out: *mut u8,
    capture: *const u8,
    input: *mut u8,
    style: *const u8,
    window: usize,
    app: usize,
) -> *mut u8 {
    // SAFETY: editor_callback verifies the six-argument closure with a
    // caller-owned result. Forward its borrowed arguments once, unchanged.
    let original: Editor = unsafe { std::mem::transmute(EDITOR.load(Ordering::Acquire)) };
    let id = if capture.is_null() || window == 0 || app == 0 {
        None
    } else {
        // SAFETY: editor_field verifies the two consecutive u32 loads
        // from this live capture. No pointer or draft text is retained.
        let offset = *EDITOR_FIELD.get().unwrap();
        let handle = unsafe { capture.add(offset).cast::<u64>().read_unaligned() };
        Some((handle, window, app))
    };
    let _scope = InputScope(INPUT.replace(id));
    original(out, capture, input, style, window, app)
}

struct LabelScope(Option<(u64, String)>);

impl Drop for LabelScope {
    fn drop(&mut self) {
        AVATAR.set(self.0.take());
    }
}

type Render = extern "C-unwind" fn(*mut u8, *mut u8, *const u8, usize, usize) -> *mut u8;
type Child = unsafe extern "C-unwind" fn(*mut Div, *const [u64; 4]) -> Div;

extern "C-unwind" fn render(out: *mut u8, input: *mut u8, style: *const u8, window: usize, app: usize) -> *mut u8 {
    let token = TOKEN.get().unwrap();
    // SAFETY: locate checked the five arguments of the editor's user branch.
    let original: Render = unsafe { std::mem::transmute(token.render) };
    if !extensions::has_visible_slot(extensions::INPUT_AVATAR) || input.is_null() {
        return original(out, input, style, window, app);
    }
    let avatar = std::panic::catch_unwind(|| {
        // SAFETY: the verified call still owns this token and its profile Rc.
        let (user, guild) = unsafe { identity(input.add(token.action).cast(), token.profile) }?;
        let id = current_input(window, app)?;
        let channel = composer::input_mention_channel(window, id)?;
        if state::try_channel_owner(channel)? != guild {
            return None;
        }
        let url = extensions::input_mention_avatar(user, guild)?;
        Some((Gpui::drawing_view_id(), url))
    })
    .ok()
    .flatten();
    let _scope = LabelScope(AVATAR.replace(avatar));
    original(out, input, style, window, app)
}

unsafe extern "C-unwind" fn child(parent: *mut Div, label: *const [u64; 4]) -> Div {
    // SAFETY: label_child verified the AnyElement move and Div return.
    let original: Child = unsafe { std::mem::transmute(TOKEN.get().unwrap().child) };
    if let Some((view, url)) = AVATAR.take()
        && Gpui::drawing_view_id() == view
        && Gpui.raster_ready()
    {
        // The native editor measures this flex element as a single token.
        // The original label, menu handlers and text stay in Phoenix.
        let image = Gpui.rounded_image(&url, 16.0);
        // SAFETY: the original call still owns its initialized parent.
        unsafe { parent.write(Gpui.child(parent.read(), image)) };
    }
    // SAFETY: pass the original label and owned parent exactly once.
    unsafe { original(parent, label) }
}

pub(in super::super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire)
        && chat_buttons::COMPOSER_RENDER.get().is_some()
        && composer::entity_lookup_ready()
        && notifications::app_tasks_available()
        && Gpui::view_images_available()
}

pub(in super::super) fn install(image: &Image) -> Result<(), String> {
    let token = locate(image)?;
    let callback = editor_callback(image, &token).ok_or("chat editor token callback")?;
    let (_, offset) = editor_field(image, callback).ok_or("chat editor RichTextState handle")?;
    EDITOR_FIELD
        .set(offset)
        .map_err(|_| "input editor already initialized")?;
    // SAFETY: the verified callback retains the same six arguments and
    // result. Install its scope before enabling the nested token branch.
    unsafe { Hook::install(callback, editor as *const () as usize, &EDITOR)? };
    replace_direct_call(image, token.label, token.child, child as *const () as usize, || {
        TOKEN
            .set(token)
            .map_err(|_| "input mention avatars already initialized")
    })?;
    let token = TOKEN.get().unwrap();
    replace_direct_call(image, token.site, token.render, render as *const () as usize, || Ok(()))?;
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

#[test]
fn input_mention_avatar_requires_the_same_editor_callback_and_restores_nested_inputs() {
    assert_eq!(current_input(3, 4), None);
    {
        let _outer = InputScope(INPUT.replace(Some((1, 3, 4))));
        assert_eq!(current_input(3, 4), Some(1));
        assert_eq!(current_input(5, 4), None);
        assert_eq!(current_input(3, 5), None);
        {
            let _nested = InputScope(INPUT.replace(Some((2, 3, 4))));
            assert_eq!(current_input(3, 4), Some(2));
        }
        assert_eq!(current_input(3, 4), Some(1));
    }
    assert_eq!(current_input(3, 4), None);
}

#[test]
fn input_mention_avatar_borrows_only_an_identified_user_action() {
    let user = 123456789012345678;
    let guild = user + 1;
    let profile = [0u64; 6];
    let check = |capture: &[u64; 5], expected| {
        let action = [capture.as_ptr(), profile.as_ptr()];
        // SAFETY: both words and the full simulated allocation are live.
        unsafe { identity(action.as_ptr(), expected) }
    };
    let target = profile.as_ptr() as usize;
    assert_eq!(check(&[1, 1, 0, guild, user], target), Some((user, None)));
    assert_eq!(check(&[1, 1, 1, guild, user], target), Some((user, Some(guild))));
    assert_eq!(check(&[1, 1, 1, guild, user], target + WORD), None);
    assert_eq!(check(&[1, 1, 2, guild, user], target), None);
    assert_eq!(check(&[1, 1, 1, 0, user], target), None);
    assert_eq!(check(&[1, 1, 0, 0, 0], target), None);
}

#[test]
fn input_mention_avatar_locates_the_user_profile_and_native_flex_label() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let token = locate(&image).expect("editor user mention and native label");
    let mut pins = crate::utils::pins::Pins::open(&image, "input_mention_avatar");
    pins.address("site", token.site);
    pins.address("render", token.render);
    pins.address("profile", token.profile);
    pins.pin("action_offset", crate::utils::pins::Offset(token.action));
    pins.address("label", token.label);
    pins.address("child", token.child);
}
