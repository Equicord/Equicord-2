//! Insert an image at the start of the original Leyline mention span.
//! Phoenix retains ownership of the URL, image loading, layout and action.

use std::cell::Cell;
use std::mem::offset_of;
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::{direct_call, markup_code, mentions, rendered_channel, shortcuts};
use crate::api::{STATIC_TAG, SharedString, state};
use crate::components::gpui;
use crate::patches::{gateway, locate::functions_referencing};
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::image::{Callees, Image, Survivors, choose};

#[path = "message_input_avatars.rs"]
pub(super) mod input;
#[path = "message_role_icons.rs"]
pub(super) mod roles;

const GAME: &[u8] = b"game-mention-icon";
const GUILD: &[u8] = b"mention-guild-icon";
const ROLE: &[u8] = b"role-mention-dot";
const WORD: usize = size_of::<usize>();

// The native game icon stores its image resource and a separate owner
// of the same URL. The unused payload of the image variant is zeroed.
#[repr(C)]
struct Icon {
    resource: [usize; 4],
    url: [usize; 3],
    unused: [usize; 3],
    label: [usize; 3],
    class: SharedString,
    position: usize,
    color: [u32; 5],
    size: f32,
    spacing: [f32; 3],
    radius: f32,
}

struct Target {
    setter: usize,
    image: usize,
    font: usize,
    span: usize,
    spacing: [f32; 3],
}

static TARGET: OnceLock<Target> = OnceLock::new();

fn literal(image: &Image, code: &[Instruction], text: &[u8]) -> Option<usize> {
    code.iter().position(|i| {
        i.mnemonic() == Mnemonic::Lea
            && i.is_ip_rel_memory_operand()
            && image.read(i.ip_rel_memory_address() as usize, text.len()) == Some(text)
    })
}

fn metric(i: &Instruction, offset: usize) -> bool {
    i.memory_base() == Register::R8
        && i.memory_index() == Register::None
        && i.memory_displacement64() as usize == offset
}

// The icon owns its original URL alongside the image loader. Require a
// separate three-word move after the loader result, with no aliasing.
fn owns_url(icons: &[Instruction], call: usize) -> bool {
    let Some(out) = icons[..call].iter().rev().take(5).find(|ins| {
        ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == Register::RCX && ins.memory_base() == Register::RBP
    }) else {
        return false;
    };
    let source = out.memory_displacement64();
    icons[call + 1..]
        .windows(7)
        .take_while(|p| p[0].mnemonic() != Mnemonic::Jmp)
        .any(|p| {
            let [a, b, first, second, text, len, tail] = p else {
                return false;
            };
            let base = first.memory_displacement64();
            p.iter().all(|ins| ins.memory_base() == Register::RBP)
                && a.mnemonic() == Mnemonic::Movups
                && a.memory_displacement64() == source
                && b.mnemonic() == Mnemonic::Movups
                && b.memory_displacement64() == source + 16
                && first.mnemonic() == Mnemonic::Movaps
                && first.op1_register() == a.op0_register()
                && second.mnemonic() == Mnemonic::Movaps
                && second.op1_register() == b.op0_register()
                && second.memory_displacement64() == base + 16
                && text.mnemonic() == Mnemonic::Movaps
                && text.memory_displacement64() == base + offset_of!(Icon, url) as u64
                && len.code() == Code::Mov_rm64_r64
                && len.memory_displacement64() == text.memory_displacement64() + 16
                && tail.code() == Code::Mov_rm32_imm32
                && tail.immediate32() == 0
                && tail.memory_displacement64() == base + offset_of!(Icon, unused) as u64
        })
}

// Require the same insertion routine for the role dot and both icon paths.
// The game icon's payload, class name, index, color and metrics are written
// through the third argument just before insertion.
fn insertion(image: &Image, icons: &[Instruction], game: usize, setter: usize) -> Option<([f32; 3], usize)> {
    let before = &icons[..game];
    let [size, gap, padding, radius, _, color, _, end, class] = before.last_chunk::<9>()?;
    if !metric(size, offset_of!(Icon, size))
        || size.mnemonic() != Mnemonic::Movss
        || !metric(gap, offset_of!(Icon, spacing))
        || gap.code() != Code::Mov_rm64_imm32
        || !metric(padding, offset_of!(Icon, spacing) + WORD)
        || padding.code() != Code::Mov_rm32_imm32
        || !metric(radius, offset_of!(Icon, radius))
        || radius.mnemonic() != Mnemonic::Movss
        || !metric(color, offset_of!(Icon, color))
        || color.mnemonic() != Mnemonic::Movups
        || !metric(end, offset_of!(Icon, color) + 16)
        || !metric(class, offset_of!(Icon, class))
        || class.immediate8() != STATIC_TAG
    {
        return None;
    }
    let payload = before
        .iter()
        .rposition(|i| i.mnemonic() == Mnemonic::Lea && i.op0_register() == Register::R8)?;
    let setup = &before[payload..];
    if !setup
        .iter()
        .any(|i| metric(i, offset_of!(Icon, position)) && i.code() == Code::Mov_rm64_r64)
        || !setup
            .iter()
            .any(|i| metric(i, offset_of!(Icon, label)) && i.mnemonic() == Mnemonic::Movups)
        || !setup
            .iter()
            .any(|i| i.has_rep_prefix() && i.mnemonic() == Mnemonic::Movsq)
        || !setup.iter().any(|i| {
            i.code() == Code::Mov_r32_imm32
                && i.op0_register() == Register::ECX
                && i.immediate32() as usize * WORD == offset_of!(Icon, label)
        })
    {
        return None;
    }
    let call = icons[game..].iter().position(|i| direct_call(i).is_some())? + game;
    let guild = literal(image, icons, GUILD)?;
    if direct_call(&icons[call]) != Some(setter)
        || !icons[guild..].iter().take(18).any(|i| direct_call(i) == Some(setter))
    {
        return None;
    }
    let span = icons
        .get(call + 3..)?
        .iter()
        .take(3)
        .find(|i| i.code() == Code::Mov_r32_imm32 && i.op0_register() == Register::R8D)?
        .immediate32() as usize;
    let body = markup_code(image, setter)?;
    let copies = |width| {
        body.iter()
            .filter(|i| {
                i.code() == Code::Mov_r32_imm32
                    && i.op0_register() == Register::R8D
                    && i.immediate32() as usize == width
            })
            .count()
    };
    if copies(size_of::<Icon>()) != 2 || copies(span) != 1 {
        return None;
    }
    let spacing = [
        f32::from_bits(gap.immediate32()),
        0.0,
        f32::from_bits(padding.immediate32()),
    ];
    spacing
        .iter()
        .all(|x| x.is_finite() && *x >= 0.0)
        .then_some((spacing, span))
}

// Follow the game's String -> resource helper to its URL-only branch. The
// native constructor takes a SharedString and repeats the same scheme check.
fn image_resource(image: &Image, wrapper: usize) -> Option<usize> {
    let body = markup_code(image, wrapper)?;
    let mut calls = body.iter().filter_map(direct_call);
    let url =
        calls.find(|&callee| markup_code(image, callee).is_some_and(|body| literal(image, &body, b"://").is_some()))?;
    let builder = calls.next()?;
    let init = markup_code(image, builder)?;
    let mut calls = init.iter().filter_map(direct_call);
    calls.find(|&callee| callee == url)?;
    let allocate = calls.next_back()?;
    let resource = markup_code(image, allocate)?;
    // The Arc-backed resource has a tag, data pointer and vtable. It fits
    // before the independent URL owner in the image variant.
    let stores = resource.windows(4).any(|p| {
        let [data, table, vtable, tag] = p else { return false };
        data.code() == Code::Mov_rm64_r64
            && data.memory_displacement64() as usize == WORD
            && table.mnemonic() == Mnemonic::Lea
            && table.is_ip_rel_memory_operand()
            && vtable.code() == Code::Mov_rm64_r64
            && vtable.memory_displacement64() as usize == 2 * WORD
            && vtable.op1_register() == table.op0_register()
            && tag.code() == Code::Mov_rm64_imm32
            && tag.memory_displacement64() == 0
            && tag.memory_base() == data.memory_base()
            && tag.memory_base() == vtable.memory_base()
    });
    stores.then_some(builder)
}

// The host copies [text color, font size, line height] into the style
// argument for each inline and block path. Use the same size as its icons.
fn font_field(image: &Image, render: usize, inline: usize) -> Option<usize> {
    let body = markup_code(image, render)?;
    let call = body.iter().position(|i| direct_call(i) == Some(inline))?;
    let [color, _, size, height] = body[..call].windows(4).find(|p| {
        p[0].mnemonic() == Mnemonic::Movups
            && p[0].memory_base() == Register::RCX
            && p[2].mnemonic() == Mnemonic::Movss
            && p[2].memory_base() == Register::RCX
            && p[3].mnemonic() == Mnemonic::Movss
            && p[3].memory_base() == Register::RCX
    })?
    else {
        return None;
    };
    let writes = body[..call]
        .windows(2)
        .filter(|p| {
            p[0].mnemonic() == Mnemonic::Movss
                && p[0].op1_register() == size.op0_register()
                && p[0].memory_displacement64() == 16
                && p[1].mnemonic() == Mnemonic::Movss
                && p[1].op1_register() == height.op0_register()
                && p[1].memory_base() == p[0].memory_base()
                && p[1].memory_displacement64() == 20
        })
        .count();
    (writes >= 2
        && color.memory_displacement64() + 16 == size.memory_displacement64()
        && size.memory_displacement64() + 4 == height.memory_displacement64())
    .then_some(size.memory_displacement64() as usize)
}

fn locate(image: &Image, render: usize, inline: usize) -> Result<Target, String> {
    let tree = markup_code(image, inline).ok_or("mention tree")?;
    let dot = literal(image, &tree, ROLE).ok_or("native role dot")?;
    let setter = tree[dot..]
        .iter()
        .find_map(direct_call)
        .ok_or("rich adornment insertion")?;
    let games = functions_referencing(image, GAME);
    let guilds = functions_referencing(image, GUILD);
    let helper = choose(
        image
            .callees(inline, Callees::DIRECT)
            .into_iter()
            .filter(|entry| games.contains(entry) && guilds.contains(entry)),
        Survivors::Agree,
        Ok,
    )
    .named("native mention icons")?;
    let icons = markup_code(image, helper).ok_or("native icon builder")?;
    let game = literal(image, &icons, GAME).ok_or("game icon")?;
    let (spacing, span) = insertion(image, &icons, game, setter).ok_or("rich icon layout")?;
    let resource = choose(
        icons[..game].iter().enumerate().filter_map(|(index, call)| {
            let wrapper = direct_call(call)?;
            owns_url(&icons[..game], index).then(|| image_resource(image, wrapper))?
        }),
        Survivors::One,
        Ok,
    )
    .named("native URL image constructor")?;
    let font = font_field(image, render, inline).ok_or("native mention font size")?;
    for (entry, count) in [(setter, 3), (resource, 2)] {
        arguments::forwards(image, entry, count).map_err(|e| e.describe("native mention icon"))?;
    }
    Ok(Target {
        setter,
        image: resource,
        font,
        span,
        spacing,
    })
}

pub(super) fn prepare(image: &Image, render: usize, inline: usize) -> Result<(), String> {
    let target = locate(image, render, inline)?;
    if !mentions::matches_span(target.span) {
        return Err("native icon and mention spans disagree".into());
    }
    TARGET.set(target).map_err(|_| "mention avatars already initialized")?;
    if let Err(reason) = roles::install(image, inline, TARGET.get().unwrap()) {
        crate::log(&format!("native role mention icons unavailable: {reason}"));
    }
    Ok(())
}

pub(super) fn available() -> bool {
    TARGET.get().is_some()
        && mentions::available()
        && shortcuts::available()
        && (gpui::is_ready() || gateway::allocator() != 0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Context {
    channel: u64,
    size: Option<f32>,
}

thread_local! {
    static ROW: Cell<Option<Context>> = const { Cell::new(None) };
}

pub(super) struct Row(Option<Context>);

impl Drop for Row {
    fn drop(&mut self) {
        ROW.set(self.0);
    }
}

pub(super) unsafe fn enter(owner: *const u8, message: u64) -> Row {
    // Guild colors only need the retained row. They also work when Phoenix's
    // image builder could not be located.
    let size = TARGET.get().map(|target| {
        // SAFETY: the active hosted renderer owns this verified style.
        unsafe { owner.add(target.font).cast::<f32>().read_unaligned() }
    });
    enter_font(message, size)
}

pub(super) fn enter_font(message: u64, size: Option<f32>) -> Row {
    let row = rendered_channel(message)
        .filter(|&channel| extensions::is_snowflake(channel))
        .map(|channel| Context {
            channel,
            size: size.filter(|n| n.is_finite() && *n > 0.0),
        });
    Row(ROW.replace(row))
}

pub(super) fn guild() -> Option<u64> {
    state::channel_guild_id(ROW.get()?.channel)
}

fn registered(user: u64, guild: Option<u64>) -> Option<(String, f32)> {
    if !extensions::is_snowflake(user) {
        return None;
    }
    let size = ROW.get()?.size?;
    let url = extensions::user_mention_avatar(user, guild)?;
    Some((url, size))
}

pub(super) unsafe fn decorate(
    storage: &mut Vec<u128>,
    span: *mut u8,
    user: u64,
    guild: Option<u64>,
) -> Option<*mut u8> {
    let (url, size) = std::panic::catch_unwind(|| registered(user, guild)).ok()??;
    // SAFETY: the user binder owns this span until insertion consumes it.
    unsafe { insert(storage, span, &url, size, "mention-avatar", size * 0.5) }
}

unsafe fn insert(
    storage: &mut Vec<u128>,
    span: *mut u8,
    url: &str,
    size: f32,
    class: &'static str,
    radius: f32,
) -> Option<*mut u8> {
    let target = TARGET.get()?;
    storage
        .try_reserve_exact(target.span.div_ceil(size_of::<u128>()))
        .ok()?;
    let mut source = SharedString::try_owned(url)?;
    // SAFETY: the native resolver and the adornment each consume one
    // owner of this newly created SharedString. No owner stays in Rust.
    let url = unsafe { SharedString::second_owner(std::mem::transmute_copy(&source)) }?;
    let mut icon = Icon {
        resource: [0; 4],
        url,
        unused: [0; 3],
        label: [u8::MAX as usize, 0, 0],
        class: SharedString::new(class),
        position: 0,
        color: [0; 5],
        size,
        spacing: target.spacing,
        radius,
    };
    // SAFETY: both native builders have verified out parameters. The
    // caller immediately moves the decorated span into its action setter.
    unsafe {
        let image: extern "C-unwind" fn(*mut usize, *mut SharedString) -> *mut usize =
            std::mem::transmute(target.image);
        let insert: extern "C-unwind" fn(*mut u8, *mut u8, *mut Icon) -> *mut u8 = std::mem::transmute(target.setter);
        image(icon.resource.as_mut_ptr(), &mut source);
        Some(insert(storage.as_mut_ptr().cast(), span, &mut icon))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_mention_avatar_uses_the_host_font_and_the_leyline_icon_setter() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (render, inline) = shortcuts::test_message_host(&image);
        let target = locate(&image, render, inline).expect("native avatar resource and adornment");
        assert_ne!(target.setter, target.image);
        assert_ne!(target.font, 0);
        assert!(target.span > size_of::<SharedString>());
    }

    #[test]
    fn nested_mentions_use_each_rendered_rows_guild_without_an_avatar_provider_or_cached_message() {
        use super::super::{remember_rendered, shortcuts::during_message};
        use crate::api::settings_model::tests::LOCK;
        use serde_json::json;

        let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        state::reset();
        let channel = 123456789012345670u64;
        let server = channel + 1;
        let user = channel + 2;
        let message = channel + 3;
        let nested = message + (1 << 32);
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        state::ingest(
            "CHANNEL_CREATE",
            r#"{"id":"123456789012345670","guild_id":"123456789012345671","type":0}"#,
        );
        state::ingest("CHANNEL_CREATE", r#"{"id":"123456789012345674","type":1}"#);
        remember_rendered(channel, message);
        remember_rendered(channel + 4, nested);
        extensions::register(
            "MentionRow",
            "user_mention",
            &user.to_string(),
            "highlight",
            json!({"guildId":server.to_string(), "color":"#33bbdd"}),
        )
        .unwrap();
        let lookup = || extensions::user_mention_color(user, guild());
        assert_eq!(lookup(), None);
        during_message(
            message,
            || enter_font(message, None),
            || {
                assert_eq!(lookup().as_deref(), Some("#33bbdd"));
                during_message(
                    nested,
                    || enter_font(nested, Some(18.0)),
                    || {
                        assert_eq!(lookup(), None);
                        0
                    },
                );
                assert_eq!(lookup().as_deref(), Some("#33bbdd"));
                0
            },
        );
        assert_eq!(lookup(), None);
        state::reset();
    }

    #[test]
    fn nested_mentions_restore_the_rendering_channel_and_size() {
        let row = Some(Context {
            channel: 123456789012345678,
            size: Some(18.0),
        });
        let _outer = Row(ROW.replace(row));
        {
            let _child = Row(ROW.replace(None));
            assert_eq!(ROW.get(), None);
        }
        assert_eq!(ROW.get(), row);
    }
}
