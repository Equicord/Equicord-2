//! Read Rich's own message-link action from the Div that receives its pointer
//! events. The two Mana context-menu paths have different closure layouts.

use super::{Fields, Link, TARGET, WORD, direct_call, functions_referencing, markup_code, read_link, rendered_channel};
use crate::api::state;
use crate::plugin_api::extensions;
use crate::utils::image::Image;
use iced_x86::{Code, Instruction, Mnemonic, Register};

const KEY: &[u8] = b"ManaContextMenuKey";

#[derive(Debug, PartialEq)]
pub(super) struct Layout {
    actions: usize,
    div_field: usize,
    direct: usize,
    shared: usize,
    link: usize,
}

#[derive(PartialEq)]
struct Append {
    actions: usize,
    getter: usize,
    kind: usize,
    table: usize,
}

fn vtable(image: &Image, table: usize, bytes: usize) -> Option<usize> {
    (image.read_uint(table + WORD, WORD)? == bytes && image.read_uint(table + 2 * WORD, WORD)? == WORD)
        .then_some(image.read_uint(table + 5 * WORD, WORD)?)
}

// The call operator loads the typed action through an Rc<dyn Fn>. Its data
// and vtable are the final pair of the capture, or of a shared pair of
// callbacks behind the first Rc. Require the dispatch and layout to agree.
fn action_slot(image: &Image, table: usize, shared: bool) -> Option<()> {
    let words = if shared { 2 } else { 5 };
    let body = markup_code(image, vtable(image, table, words * WORD)?)?;
    let receiver = body
        .iter()
        .find(|i| i.mnemonic() == Mnemonic::Mov && i.op1_register() == Register::RCX)?
        .op0_register();
    let (base, offset) = if shared {
        let load = body.iter().find(|i| {
            i.code() == Code::Mov_r64_rm64
                && i.memory_base() == receiver
                && i.memory_index() == Register::None
                && i.memory_displacement64() == 0
        })?;
        (load.op0_register(), 4 * WORD)
    } else {
        (receiver, 3 * WORD)
    };
    body.windows(4).find_map(|p| {
        let [data, meta, align, call] = p else { return None };
        ([data, meta, align, call]
            .into_iter()
            .all(|i| i.code() == Code::Mov_r64_rm64 && i.memory_index() == Register::None)
            && data.memory_base() == base
            && data.memory_displacement64() as usize == offset
            && data.op0_register() == Register::RCX
            && meta.memory_base() == base
            && meta.memory_displacement64() as usize == offset + WORD
            && align.memory_base() == meta.op0_register()
            && align.memory_displacement64() as usize == 2 * WORD
            && call.memory_base() == meta.op0_register()
            && call.memory_displacement64() as usize == 5 * WORD)
            .then_some(())
    })
}

// Interactivity::on_action pushes (TypeId, Box<dyn Fn>) into a Vec. Read
// the pointer, stride, two stores and length update together. Verify the
// length/capacity comparison and the ArenaRef getter feeding this write.
fn append(image: &Image, body: &[Instruction], shared: bool) -> Option<Append> {
    let mut candidates = body.windows(11).enumerate().filter_map(|(n, p)| {
        let [ptr, index, scale, kind, save, _, data, table, meta, inc, len] = p else {
            return None;
        };
        if ptr.code() != Code::Mov_r64_rm64
            || ptr.memory_index() != Register::None
            || index.mnemonic() != Mnemonic::Mov
            || scale.mnemonic() != Mnemonic::Shl
            || scale.op0_register() != index.op0_register()
            || scale.immediate8() != 5
            || !kind.is_ip_rel_memory_operand()
            || save.op1_register() != kind.op0_register()
            || data.code() != Code::Mov_rm64_r64
            || table.mnemonic() != Mnemonic::Lea
            || !table.is_ip_rel_memory_operand()
            || meta.code() != Code::Mov_rm64_r64
            || meta.op1_register() != table.op0_register()
            || inc.mnemonic() != Mnemonic::Inc
            || inc.op0_register() != index.op1_register()
            || len.code() != Code::Mov_rm64_r64
            || len.op1_register() != inc.op0_register()
            || len.memory_base() != ptr.memory_base()
            || ![(save, 0), (data, 2 * WORD), (meta, 3 * WORD)]
                .iter()
                .all(|(i, offset)| {
                    i.memory_base() == ptr.op0_register()
                        && i.memory_index() == index.op0_register()
                        && i.memory_index_scale() == 1
                        && i.memory_displacement64() as usize == *offset
                })
        {
            return None;
        }
        let actions = (ptr.memory_displacement64() as usize).checked_sub(WORD)?;
        let base = ptr.memory_base();
        if len.memory_displacement64() as usize != actions.checked_add(2 * WORD)?
            || !body[..n].windows(2).rev().take(12).any(|p| {
                p[0].code() == Code::Mov_r64_rm64
                    && p[0].memory_base() == base
                    && p[0].memory_displacement64() == len.memory_displacement64()
                    && p[0].op0_register() == inc.op0_register()
                    && p[1].mnemonic() == Mnemonic::Cmp
                    && p[1].op0_register() == inc.op0_register()
                    && p[1].memory_base() == base
                    && p[1].memory_displacement64() as usize == actions
            })
        {
            return None;
        }
        let table = table.ip_rel_memory_address() as usize;
        action_slot(image, table, shared)?;
        let getter = body[..n].iter().rposition(|i| {
            i.mnemonic() == Mnemonic::Mov && i.op0_register() == base && i.op1_register() == Register::RAX
        })?;
        let getter = body[..getter].iter().rev().take(2).find_map(direct_call)?;
        Some(Append {
            actions,
            getter,
            kind: kind.ip_rel_memory_address() as usize,
            table,
        })
    });
    candidates.next().filter(|_| candidates.next().is_none())
}

pub(super) fn locate(image: &Image, binder: usize, fields: &Fields) -> Option<Layout> {
    let binder = markup_code(image, binder)?;
    let tables: std::collections::BTreeSet<_> = binder
        .iter()
        .filter_map(|i| {
            if !i.is_ip_rel_memory_operand() || i.mnemonic() != Mnemonic::Lea {
                return None;
            }
            let table = i.ip_rel_memory_address() as usize;
            vtable(image, table, fields.source + WORD).map(|_| table)
        })
        .collect();
    let mut tables = tables.into_iter();
    let link = tables.next().filter(|_| tables.next().is_none())?;
    let keys = functions_referencing(image, KEY);
    let mut rich = image
        .functions_in_file(b"leyline/src/rich.rs")
        .into_iter()
        .filter(|(entry, _)| keys.contains(entry));
    let (entry, _) = rich.next().filter(|_| rich.next().is_none())?;
    let paint = markup_code(image, entry)?;
    let markers: Vec<_> = paint
        .iter()
        .enumerate()
        .filter_map(|(n, i)| {
            (i.is_ip_rel_memory_operand() && image.read(i.ip_rel_memory_address() as usize, KEY.len()) == Some(KEY))
                .then_some(n)
        })
        .collect();
    let [first, second] = markers[..] else { return None };
    let direct = append(image, &paint[second..], false)?;
    let mut helpers = paint[first..second]
        .iter()
        .filter_map(direct_call)
        .filter_map(|helper| append(image, &markup_code(image, helper)?, true));
    let shared = helpers.next().filter(|_| helpers.next().is_none())?;
    if shared.actions != direct.actions || shared.kind != direct.kind || shared.getter != direct.getter {
        return None;
    }
    let getter = markup_code(image, direct.getter)?;
    let arena = b"attempted to dereference an ArenaRef";
    if !getter.iter().any(|i| {
        i.is_ip_rel_memory_operand() && image.read(i.ip_rel_memory_address() as usize, arena.len()) == Some(arena)
    }) {
        return None;
    }
    let div_field = getter.windows(3).find_map(|p| {
        (p[0].code() == Code::Mov_r64_rm64
            && p[0].op0_register() == Register::RAX
            && p[0].memory_base() == Register::RCX
            && p[0].memory_index() == Register::None
            && p[2].mnemonic() == Mnemonic::Ret)
            .then_some(p[0].memory_displacement64() as usize)
    })?;
    Some(Layout {
        actions: direct.actions,
        div_field,
        direct: direct.table,
        shared: shared.table,
        link,
    })
}

impl Layout {
    unsafe fn extract(&self, inter: *const u8, fields: &Fields) -> Option<Link> {
        // SAFETY: both native branches agree on the Vec in this live Interactivity.
        let [capacity, entries, length] = unsafe { inter.add(self.actions).cast::<[usize; 3]>().read_unaligned() };
        let entries = entries as *const [usize; 4];
        if length > capacity || length > 64 || entries.is_null() || !entries.is_aligned() {
            return None;
        }
        let mut found = None;
        for n in 0..length {
            // SAFETY: each initialized action entry ends in an owned Box of
            // the exact layout checked above. Ignore unrelated action types.
            let [_, _, capture, table] = unsafe { entries.add(n).read() };
            let capture = capture as *const usize;
            if capture.is_null() || !capture.is_aligned() {
                continue;
            }
            let (base, offset) = if table == self.direct {
                (capture, 3)
            } else if table == self.shared {
                (unsafe { capture.read() } as *const usize, 4)
            } else {
                continue;
            };
            if base.is_null() || !base.is_aligned() {
                return None;
            }
            // SAFETY: read the pair while the Div owns the closure and its Rc.
            let [rc, action] = unsafe { base.add(offset).cast::<[usize; 2]>().read() };
            if action != self.link {
                continue;
            }
            let rc = rc as *const usize;
            if found.is_some() || rc.is_null() || !rc.is_aligned() {
                return None;
            }
            // SAFETY: the link vtable verifies word alignment. The Rc has
            // strong and weak counts directly before the binder's payload.
            found = Some(unsafe { read_link(rc.add(2).cast(), fields) }?);
        }
        found
    }
}

pub(crate) fn visible(channel: u64) -> bool {
    channel != 0 && (channel == extensions::selected_channel_id() || channel == crate::patches::sidebar_chat::active())
}

pub(crate) unsafe fn capture(inter: *const u8, div_field: usize) -> Option<[usize; 5]> {
    let target = TARGET.get()?;
    let layout = target.hover.as_ref().filter(|layout| layout.div_field == div_field)?;
    let account = state::account_generation();
    // SAFETY: the layout hook owns the verified Interactivity through this call.
    let link = unsafe { layout.extract(inter, &target.fields) }?;
    if crate::api::gateway::private_preview(link.source) {
        return None;
    }
    let channel = rendered_channel(link.source).filter(|&id| extensions::is_snowflake(id))?;
    Some([channel, link.source, account, link.channel, link.message].map(|n| n as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_link_hover_locates_both_native_context_actions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let target = super::super::locate(&image).unwrap();
        let layout = target.hover.expect("Rich context actions");
        let mut pins = crate::utils::pins::Pins::open(&image, "inline_link_hover");
        pins.address("direct", layout.direct);
        pins.address("shared", layout.shared);
        pins.address("link", layout.link);
        pins.pin("actions_offset", crate::utils::pins::Offset(layout.actions));
        pins.pin("div_offset", crate::utils::pins::Offset(layout.div_field));
    }

    #[test]
    fn inline_link_hover_accepts_typed_unique_actions_and_skips_unrelated_menus() {
        let fields = Fields {
            message: 2 * WORD,
            channel: 7 * WORD,
            source: 8 * WORD,
        };
        let layout = Layout {
            actions: 0,
            div_field: 0,
            direct: 1,
            shared: 2,
            link: 3,
        };
        let target = 1_234_567_890_123_456_789usize;
        let rc = [1, 1, 0, 0, 1, target, 0, 0, 0, target + 1, target + 2];
        let direct = [0, 0, 0, rc.as_ptr() as usize, layout.link];
        let shared = [1, 1, 0, 0, rc.as_ptr() as usize, layout.link];
        let outer = [shared.as_ptr() as usize, 0];
        let a = [0, 0, direct.as_ptr() as usize, layout.direct];
        let b = [0, 0, outer.as_ptr() as usize, layout.shared];
        let foreign = [0, 0, usize::MAX, 4];
        let read = |actions: &[[usize; 4]], length| {
            let inter = [actions.len(), actions.as_ptr() as usize, length];
            // SAFETY: the fixture owns both captures and their Rc payloads.
            unsafe { layout.extract(inter.as_ptr().cast(), &fields) }
        };
        assert_eq!(read(&[a], 1), read(&[foreign, b], 2));
        let link = read(&[b], 1).unwrap();
        assert_eq!(link.source as usize, target + 2);
        assert_eq!(link.channel as usize, target + 1);
        assert_eq!(link.message as usize, target);
        assert_eq!(read(&[foreign], 1), None);
        assert_eq!(read(&[a, b], 2), None);
        assert_eq!(read(&[a], 2), None);
    }
}
