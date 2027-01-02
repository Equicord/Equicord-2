//! Attach a tooltip to the real Leyline message link. Its native context
//! action carries the destination and the enclosing message ID together.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use crate::api::state;
use crate::patches::{gateway, locate::functions_referencing};
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Survivors, choose};

use super::{direct_call, markup_code, rendered_channel};

#[path = "message_link_hover.rs"]
pub(crate) mod hover;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_link_preview.rs"]
mod preview;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "message_preview_cache.rs"]
mod preview_cache;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "message_preview_renderer.rs"]
mod preview_renderer;
#[cfg(all(test, windows, target_arch = "x86_64"))]
#[path = "message_link_tooltip_body.rs"]
mod tooltip_body;

#[cfg(not(all(windows, target_arch = "x86_64")))]
mod preview {
    use super::Link;

    pub(super) fn decorate(_: &Link, text: String) -> String {
        text
    }

    pub(crate) fn decorate_ids(_: u64, _: u64, _: u64, text: &str) -> String {
        text.to_string()
    }

    pub(super) fn install(_: &super::Image, _: usize) -> Result<(), String> {
        Ok(())
    }
}

pub(crate) use preview::decorate_ids;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use preview::remember_row;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use preview::reply;

const WORD: usize = size_of::<usize>();
const LINK: &[u8] = b"Link guild channel message url";
const TOOLTIP: &[u8] = b"mana-tooltip-text";

#[derive(Debug, PartialEq)]
struct Fields {
    message: usize,
    channel: usize,
    source: usize,
}

#[derive(Debug, PartialEq)]
struct Binding {
    site: usize,
    binder: usize,
    width: usize,
}

struct Target {
    fields: Fields,
    binding: Binding,
    hover: Option<hover::Layout>,
    tooltip: usize,
    extras: usize,
    label: usize,
}

// This enum uses Option<GuildId> as its niche. Both None and Some select
// Link. Read that switch arm independently in Debug and Clone.
fn link_arm<'a>(image: &Image, body: &'a [Instruction]) -> Option<&'a [Instruction]> {
    body.windows(8).find_map(|p| {
        let [sub, index, select, _, table, offset, add, jump] = p else {
            return None;
        };
        if sub.code() != Code::Sub_rm64_imm8
            || sub.immediate8() != 2
            || index.code() != Code::Mov_r32_imm32
            || select.mnemonic() != Mnemonic::Cmovae
            || select.op0_register() != index.op0_register().full_register()
            || select.op1_register() != sub.op0_register()
            || table.mnemonic() != Mnemonic::Lea
            || !table.is_ip_rel_memory_operand()
            || offset.mnemonic() != Mnemonic::Movsxd
            || offset.memory_base() != table.op0_register()
            || offset.memory_index() != select.op0_register()
            || offset.memory_index_scale() != 4
            || add.mnemonic() != Mnemonic::Add
            || jump.mnemonic() != Mnemonic::Jmp
            || jump.op0_register() != offset.op0_register()
        {
            return None;
        }
        let base = table.ip_rel_memory_address() as usize;
        let slot = base.checked_add(index.immediate32() as usize * 4)?;
        let delta = image.read_uint(slot, 4)? as i32;
        let entry = base.checked_add_signed(delta as isize)?;
        Some(&body[body.iter().position(|i| i.ip() as usize == entry)?..])
    })
}

fn link_fields(image: &Image, debug: usize) -> Option<Fields> {
    let code = markup_code(image, debug)?;
    let arm = link_arm(image, &code)?;
    let [channel, message, url, ..] = arm else { return None };
    if !arm.iter().take_while(|i| i.mnemonic() != Mnemonic::Call).any(|i| {
        i.is_ip_rel_memory_operand() && image.read(i.ip_rel_memory_address() as usize, LINK.len()) == Some(LINK)
    }) || ![channel, message, url].iter().all(|i| {
        i.mnemonic() == Mnemonic::Lea && i.memory_base() == channel.memory_base() && i.memory_index() == Register::None
    }) {
        return None;
    }
    let channel = channel.memory_displacement64() as usize;
    let message = message.memory_displacement64() as usize;
    let url = url.memory_displacement64() as usize;
    // Both optional snowflakes occupy two words. The optional SharedString
    // ends immediately before the channel, the last word of the action.
    (message == 2 * WORD && url == message + 2 * WORD && channel == url + size_of::<crate::api::SharedString>())
        .then_some(Fields {
            message,
            channel,
            source: channel + WORD,
        })
}

fn stack(ins: &Instruction) -> Option<usize> {
    (ins.memory_base() == Register::RBP && ins.memory_index() == Register::None)
        .then_some(ins.memory_displacement64() as usize)
}

fn binding(image: &Image, tree: &[Instruction], fields: &Fields, p: &[Instruction]) -> Option<Binding> {
    let [
        clone,
        _,
        size,
        _,
        _,
        _,
        copy,
        load,
        save,
        chunks @ ..,
        _,
        _,
        _,
        arg,
        call,
        _,
        moved,
    ] = p
    else {
        return None;
    };
    let source = stack(load)?;
    if size.code() != Code::Mov_r32_imm32
        || size.op0_register() != Register::R8D
        || moved.code() != size.code()
        || moved.immediate32() != size.immediate32()
        || load.code() != Code::Mov_r64_rm64
        || save.code() != Code::Mov_rm64_r64
        || load.op0_register() != save.op1_register()
        || arg.mnemonic() != Mnemonic::Lea
        || arg.op0_register() != Register::R8
        || stack(save)? != stack(arg)?.checked_add(fields.source)?
        || !tree
            .iter()
            .any(|i| i.code() == Code::Mov_rm64_r64 && i.op1_register() == Register::R8 && stack(i) == Some(source))
    {
        return None;
    }
    // The binder takes a byte-for-byte copy of the action followed by the
    // source snowflake, all owned by the native context-menu callback.
    let (reads, writes) = chunks.split_at(chunks.len() / 2);
    let start = stack(reads.first()?)?;
    let end = stack(arg)?;
    if fields.source != reads.len() * 16
        || !reads.iter().zip(writes).enumerate().all(|(n, (read, write))| {
            read.mnemonic() == Mnemonic::Movups
                && write.mnemonic() == Mnemonic::Movaps
                && read.op0_register() == write.op1_register()
                && stack(read) == Some(start + n * 16)
                && stack(write) == Some(end + n * 16)
        })
    {
        return None;
    }
    let cloned = markup_code(image, direct_call(clone)?)?;
    let arm = link_arm(image, &cloned)?;
    let copies = &arm[..arm.len().min(6)];
    if ![fields.message, fields.message + WORD, fields.channel]
        .iter()
        .all(|&field| {
            copies
                .iter()
                .any(|ins| ins.code() == Code::Mov_r64_rm64 && ins.memory_displacement64() as usize == field)
        })
    {
        return None;
    }
    let binder = direct_call(call)?;
    let body = markup_code(image, binder)?;
    let memcpy = direct_call(copy)?;
    if body.iter().filter(|ins| direct_call(ins) == Some(memcpy)).count() != 2
        || !body.iter().any(|i| {
            i.mnemonic() == Mnemonic::Lea
                && i.is_ip_rel_memory_operand()
                && image.read_uint(i.ip_rel_memory_address() as usize + WORD, WORD) == Some(fields.source + WORD)
        })
    {
        return None;
    }
    Some(Binding {
        site: call.ip() as usize,
        binder,
        width: size.immediate32() as usize,
    })
}

// In Rich::paint, the presence check must guard both the Mana hover area
// and its tooltip text. The span setter consumes a String, drops the prior
// optional label and moves the resulting span into its out parameter.
fn tooltip_label(image: &Image) -> Result<usize, String> {
    let hover = functions_referencing(image, b"mana-tooltip-hover");
    let rich = functions_referencing(image, TOOLTIP);
    let mut candidates = Vec::new();
    for (entry, _) in image.functions_in_file(b"leyline/src/rich.rs") {
        if !rich.contains(&entry) {
            continue;
        }
        let Some(body) = markup_code(image, entry) else {
            continue;
        };
        for (n, pair) in body.windows(2).enumerate() {
            let [test, branch] = pair else { continue };
            if test.code() != Code::Cmp_rm8_imm8
                || test.immediate8() != u8::MAX
                || test.memory_base() == Register::RBP
                || branch.mnemonic() != Mnemonic::Je
            {
                continue;
            }
            let mut region = body[n + 2..]
                .iter()
                .take_while(|i| i.ip() < branch.near_branch_target());
            if region
                .clone()
                .filter_map(direct_call)
                .any(|target| hover.contains(&target))
                && region.any(|i| {
                    i.is_ip_rel_memory_operand()
                        && image.read(i.ip_rel_memory_address() as usize, TOOLTIP.len()) == Some(TOOLTIP)
                })
            {
                candidates.push(test.memory_displacement64() as usize);
            }
        }
    }
    choose(candidates, Survivors::Agree, Ok).named("Leyline rich tooltip label")
}

fn tooltip_setter(image: &Image, target: usize, label: usize, width: usize) -> Option<(usize, usize)> {
    let body = markup_code(image, target)?;
    let argument = |offset| {
        body.iter().take_while(|i| i.mnemonic() != Mnemonic::Call).any(|ins| {
            ins.code() == Code::Mov_r64_rm64
                && ins.memory_base() == Register::R8
                && ins.memory_displacement64() as usize == offset
        })
    };
    if !argument(WORD) || !argument(2 * WORD) {
        return None;
    }
    let [load, _, skip] = body.windows(3).find(|p| {
        p[0].code() == Code::Mov_r64_rm64
            && p[1].mnemonic() == Mnemonic::Test
            && p[0].op0_register() == p[1].op0_register()
            && p[2].mnemonic() == Mnemonic::Jne
    })?
    else {
        return None;
    };
    let store = &body[body.iter().position(|i| i.ip() == skip.near_branch_target())?..];
    let labels = store
        .iter()
        .filter(|i| {
            i.mnemonic() == Mnemonic::Lea
                && i.memory_base() == load.op0_register()
                && i.memory_displacement64() as usize == label
        })
        .count();
    let extras = load.memory_displacement64() as usize;
    (labels == 2
        && extras.checked_add(WORD)? <= width
        && store.iter().any(|ins| {
            ins.code() == Code::Mov_r32_imm32
                && ins.op0_register() == Register::R8D
                && ins.immediate32() as usize == width
        }))
    .then_some((target, extras))
}

fn locate(image: &Image) -> Result<Target, String> {
    let fields = choose(
        functions_referencing(image, LINK)
            .into_iter()
            .filter_map(|f| link_fields(image, f)),
        Survivors::One,
        Ok,
    )
    .named("message link action fields")?;
    let roles = functions_referencing(image, b"role-mention-dot");
    let inline = choose(
        functions_referencing(image, b"mention-pill")
            .intersection(&roles)
            .copied(),
        Survivors::One,
        Ok,
    )
    .named("inline chat markup")?;
    let tree = markup_code(image, inline).ok_or("inline chat markup bounds")?;
    let binding = choose(
        tree.windows(24).filter_map(|p| binding(image, &tree, &fields, p)),
        Survivors::One,
        Ok,
    )
    .named("message link context action")?;
    let label = tooltip_label(image)?;
    let (tooltip, extras) = choose(
        image
            .callees(inline, Callees::DIRECT)
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|target| tooltip_setter(image, target, label, binding.width)),
        Survivors::One,
        Ok,
    )
    .named("inline tooltip setter")?;
    for target in [binding.binder, tooltip] {
        arguments::forwards(image, target, 3).map_err(|e| e.describe("native rich link span"))?;
    }
    Ok(Target {
        hover: hover::locate(image, binding.binder, &fields),
        fields,
        binding,
        tooltip,
        extras,
        label,
    })
}

static TARGET: OnceLock<Target> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static BODY: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}

pub(super) struct Scope(Option<(u64, u64)>);

// An action can be rendered again by a different body, including a nested
// reply. A retained channel alone cannot establish which body owns it.
pub(super) fn enter(message: u64) -> Scope {
    Scope(BODY.replace(Some((message, state::account_generation()))))
}

impl Drop for Scope {
    fn drop(&mut self) {
        BODY.set(self.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Link {
    source: u64,
    channel: u64,
    message: u64,
    guild: Option<u64>,
}

unsafe fn read_link(action: *const u8, fields: &Fields) -> Option<Link> {
    // SAFETY: the clone and binder agree on the layout. Read optional
    // payloads only for the active variant. No string is dereferenced.
    let at = |offset| unsafe { action.add(offset).cast::<u64>().read_unaligned() };
    let guild = match at(0) {
        0 => None,
        1 => Some(at(WORD)),
        _ => return None,
    };
    if at(fields.message) != 1 {
        return None;
    }
    let source = at(fields.source);
    let channel = at(fields.channel);
    let message = at(fields.message + WORD);
    if ![source, channel, message].into_iter().all(extensions::is_snowflake)
        || !guild.is_none_or(extensions::is_snowflake)
        || message == source
    {
        return None;
    }
    Some(Link {
        source,
        channel,
        message,
        guild,
    })
}

fn registered(link: Link) -> Option<String> {
    let (source, generation) = BODY.get()?;
    if link.source != source
        || generation != state::account_generation()
        || crate::api::gateway::private_preview(source)
        || !state::original_body_visible(source)
    {
        return None;
    }
    let source_channel = rendered_channel(link.source).filter(|&id| extensions::is_snowflake(id))?;
    let text = extensions::message_link_tooltip(source_channel, link.source, link.channel, link.message)?;
    (state::message_link_target_available(link.channel, link.message, link.guild)
        && generation == state::account_generation())
    .then_some(text)
}

type Setter = extern "C-unwind" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;

extern "C-unwind" fn attach(out: *mut u8, span: *mut u8, action: *mut u8) -> *mut u8 {
    let target = TARGET.get().unwrap();
    // SAFETY: both native setters take an out pointer, owned rich span and
    // an owned payload, and return the same out pointer.
    let original: Setter = unsafe { std::mem::transmute(target.binding.binder) };
    if !extensions::has_visible_slot("message_link_tooltip") {
        return original(out, span, action);
    }
    // SAFETY: only the validated context-menu binder calls this wrapper.
    let Some(link) = (unsafe { read_link(action, &target.fields) }) else {
        return original(out, span, action);
    };
    // SAFETY: the setter checks this optional extras pointer before it
    // touches the tooltip. Preserve every existing native label.
    let extras = unsafe { span.add(target.extras).cast::<*const u8>().read_unaligned() };
    if !extras.is_null() && unsafe { extras.add(target.label).read() } != u8::MAX {
        return original(out, span, action);
    }
    let Ok(Some(text)) = std::panic::catch_unwind(|| registered(link)) else {
        return original(out, span, action);
    };
    let text = preview::decorate(&link, text);
    // The temporary span moves directly into Phoenix's original binder.
    // Only the spare storage, never the moved fields, belongs to this DLL.
    let mut storage = Vec::<u128>::new();
    if storage
        .try_reserve_exact(target.binding.width.div_ceil(size_of::<u128>()))
        .is_err()
    {
        return original(out, span, action);
    }
    // SAFETY: alloc_phoenix_string checks the live allocator. The tooltip
    // setter converts and drops the owned String exactly once.
    let Some(mut label) = (unsafe { gateway::alloc_phoenix_string(&text) }) else {
        return original(out, span, action);
    };
    let tooltip: Setter = unsafe { std::mem::transmute(target.tooltip) };
    let decorated = storage.as_mut_ptr().cast();
    tooltip(decorated, span, label.as_mut_ptr().cast());
    original(out, decorated, action)
}

pub(super) fn available() -> bool {
    INSTALLED.load(Ordering::Acquire) && super::shortcuts::available() && gateway::allocator() != 0
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let target = locate(image)?;
    let label = target.label;
    replace_direct_call(
        image,
        target.binding.site,
        target.binding.binder,
        attach as *const () as usize,
        || {
            TARGET
                .set(target)
                .map_err(|_| "message link tooltip hook already initialized")
        },
    )?;
    INSTALLED.store(true, Ordering::Release);
    if let Err(error) = preview::install(image, label) {
        crate::log(&format!("link preview unavailable: {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_link_tooltip_is_scoped_to_each_nested_body_and_visible_owner() {
        use super::super::{remember_rendered, shortcuts::during_message};
        use crate::api::settings_model::tests::LOCK;
        use serde_json::json;

        let _lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        state::reset();
        let channel = 123456789012345670u64;
        let source = channel + 1;
        let nested = source + (1 << 32);
        let lookup = || {
            registered(Link {
                source,
                channel,
                message: channel + 2,
                guild: None,
            })
        };
        state::ingest("READY", r#"{"user":{"id":"1"}}"#);
        state::ingest("CHANNEL_CREATE", r#"{"id":"123456789012345670","type":1}"#);
        state::ingest(
            "MESSAGE_CREATE",
            r#"{"channel_id":"123456789012345670","id":"123456789012345672","author":{"id":"323456789012345678"}}"#,
        );
        remember_rendered(channel, source);
        remember_rendered(channel, nested);
        for owner in ["NestedOne", "NestedTwo"] {
            extensions::register(
                owner,
                "message_link_tooltip",
                &source.to_string(),
                "label",
                json!({
                    "channelId":channel.to_string(), "targetChannelId":channel.to_string(),
                    "targetMessageId":(channel + 2).to_string(), "tooltip":owner,
                }),
            )
            .unwrap();
        }
        assert_eq!(lookup(), None);
        during_message(
            source,
            || unreachable!(),
            || {
                assert_eq!(lookup().as_deref(), Some("NestedOne"));
                during_message(
                    nested,
                    || unreachable!(),
                    || {
                        assert_eq!(lookup(), None);
                        0
                    },
                );
                assert_eq!(lookup().as_deref(), Some("NestedOne"));
                extensions::clear_owner("NestedOne");
                assert_eq!(lookup().as_deref(), Some("NestedTwo"));
                0
            },
        );
        assert_eq!(lookup(), None);
        extensions::clear_owner("NestedTwo");
        state::reset();
    }

    #[test]
    fn inline_link_and_tooltip_share_a_native_span() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let target = locate(&image).expect("native inline message links");
        assert_ne!(target.tooltip, target.binding.binder);
        assert!(target.extras + WORD <= target.binding.width);
    }

    #[test]
    fn link_requires_an_actual_message_in_the_right_action_variant() {
        let fields = Fields {
            message: 2 * WORD,
            channel: 7 * WORD,
            source: 8 * WORD,
        };
        let guild = 1_288_888_111_222_333_444;
        let channel = guild + (1 << 32);
        let message = channel + (1 << 32);
        let source = message + (1 << 32);
        let mut data: [u64; 9] = [1, guild, 1, message, 0, 0, 0, channel, source];
        let extract = |data: &[u64; 9]| unsafe { read_link(data.as_ptr().cast(), &fields) };
        assert_eq!(
            extract(&data),
            Some(Link {
                source,
                guild: Some(guild),
                channel,
                message
            })
        );
        data[0] = 0;
        assert_eq!(extract(&data).unwrap().guild, None);
        data[2] = 0;
        assert!(extract(&data).is_none());
        data[2] = 1;
        data[0] = 2;
        assert!(extract(&data).is_none());
        data[0] = 1;
        data[3] = source;
        assert!(extract(&data).is_none());
    }
}
