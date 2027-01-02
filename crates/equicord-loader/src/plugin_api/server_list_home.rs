//! Replace the stock Home glyph inside its existing BlobMask. The separate
//! custom image branch, notification mask and outer Home button stay native.

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use crate::components::gpui::{self, Gpui};
use crate::plugin_api::member_list_decorators::typing_dots;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Survivors};

const ITEMS: &[u8] = b"discord-desktop-guild-rail/src/rail/items.rs";
const CLYDE: &str = "icons/Clyde.svg";

#[derive(Clone, Copy, PartialEq)]
struct Home {
    site: usize,
    erase: usize,
    glyph: usize,
}

fn code(image: &Image, function: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(function)?;
    Some(
        Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn local(ins: &Instruction) -> Option<usize> {
    (ins.memory_base() == Register::RBP && ins.memory_index() == Register::None)
        .then_some(ins.memory_displacement64() as usize)
}

// The stock mask starts with an absent icon. Its constructor then installs
// the 24-byte SharedString and the icon's float size just before moving the
// whole mask to the output. Check the same size in the GPUI conversion.
fn glyph_field(image: &Image, builder: usize, erase: usize) -> Option<usize> {
    let init = image.callees(builder, Callees::CALLS).pop()?;
    let body = code(image, init)?;
    let call = body.iter().rposition(|op| op.is_call_near())?;
    let [slot, tail, load, head, _, size, src, bytes, _] = body.get(call.checked_sub(9)?..call)? else {
        return None;
    };
    let offset = local(slot)?;
    let field = offset.checked_sub(local(src)?)?;
    if slot.mnemonic() != Mnemonic::Lea
        || slot.op0_register() != Register::RCX
        || tail.mnemonic() != Mnemonic::Mov
        || tail.memory_base() != Register::RCX
        || tail.memory_displacement64() != 16
        || load.mnemonic() != Mnemonic::Movaps
        || head.mnemonic() != Mnemonic::Movups
        || head.memory_base() != Register::RCX
        || head.memory_displacement64() != 0
        || head.op1_register() != load.op0_register()
        || size.mnemonic() != Mnemonic::Movss
        || size.op0_kind() != OpKind::Memory
        || local(size)? != offset.checked_add(size_of::<crate::api::SharedString>())?
        || src.mnemonic() != Mnemonic::Lea
        || src.op0_register() != Register::RDX
        || bytes.mnemonic() != Mnemonic::Mov
        || bytes.op0_register() != Register::R8D
        || bytes.op1_kind() != OpKind::Immediate32
        || field.checked_add(size_of::<crate::api::SharedString>())? > bytes.immediate32() as usize
        || !body[..call].iter().any(|op| {
            local(op) == Some(offset)
                && op.mnemonic() == Mnemonic::Mov
                && op.op0_kind() == OpKind::Memory
                && op.op1_kind() == OpKind::Immediate8
                && op.immediate8() == u8::MAX
        })
    {
        return None;
    }
    let erase = code(image, erase)?;
    let copy = erase.iter().position(|op| op.is_call_near())?;
    let len = erase.get(copy.checked_sub(1)?)?;
    (erase[copy].near_branch_target() == body[call].near_branch_target()
        && len.mnemonic() == Mnemonic::Mov
        && len.op0_register() == Register::R8D
        && len.op1_kind() == OpKind::Immediate32
        && len.immediate32() == bytes.immediate32())
    .then_some(field)
}

fn locate(image: &Image) -> Result<Home, String> {
    let clyde = gpui::locate::icon_names(image, CLYDE)?
        .into_iter()
        .find(|(path, _)| path == CLYDE)
        .ok_or("missing bundled Home icon")?
        .1;
    let masks = crate::patches::locate::functions_referencing(image, b"mana_gpui::components::blob_mask::BlobMask");
    image
        .choose_in_file(&[ITEMS], 30, Survivors::One, |(entry, _)| {
            let body = code(image, entry).ok_or("invalid rail item")?;
            let anchor = body
                .iter()
                .position(|op| {
                    op.mnemonic() == Mnemonic::Lea
                        && op.op0_register() == Register::RDX
                        && op.is_ip_rel_memory_operand()
                        && image.read(op.ip_rel_memory_address() as usize, 4) == Some(b"home")
                })
                .ok_or("no Home face")?;
            let icon = body
                .get(anchor.checked_sub(1).ok_or("missing Home icon")?)
                .ok_or("missing Home icon")?;
            if icon.mnemonic() != Mnemonic::Mov
                || icon.memory_base() != Register::RSP
                || icon.op1_kind() != OpKind::Immediate16
                || icon.immediate16() != clyde
            {
                return Err("expected the stock Home icon".into());
            }
            let calls: Vec<_> = body[anchor..]
                .iter()
                .filter(|op| op.is_call_near())
                .map(|op| (op.ip() as usize, op.near_branch_target() as usize))
                .collect();
            let [(_, builder), (_, count), (site, erase), rest @ ..] = calls.as_slice() else {
                return Err("missing Home mask".into());
            };
            if !masks.contains(erase) || !rest.windows(2).any(|pair| pair[0].1 == *count && pair[1].1 == *erase) {
                return Err("Home image and icon use different notification masks".into());
            }
            arguments::forwards(image, *erase, 3).map_err(|refusal| refusal.describe("Home mask conversion"))?;
            let glyph = glyph_field(image, *builder, *erase).ok_or("Home mask glyph not found")?;
            Ok(Home {
                site: *site,
                erase: *erase,
                glyph,
            })
        })
        .named("Home icon")
}

static HOME: std::sync::OnceLock<Home> = std::sync::OnceLock::new();
static INSTALLED: super::AtomicBool = super::AtomicBool::new(false);

pub(super) fn ready() -> bool {
    INSTALLED.load(super::Ordering::Acquire) && typing_dots::leaf_ready() && gpui::is_ready()
}

pub(super) fn install(image: &Image) -> Result<usize, String> {
    let found = locate(image)?;
    replace_direct_call(image, found.site, found.erase, erase as *const () as usize, || {
        HOME.set(found).map_err(|_| "Home icon already initialized")
    })?;
    INSTALLED.store(true, super::Ordering::Release);
    Ok(found.site)
}

fn is_clyde(glyph: &[u8]) -> bool {
    glyph.first() == Some(&(CLYDE.len() as u8)) && glyph.get(1..) == Some(CLYDE.as_bytes())
}

fn replacement(mask: *mut u8, field: usize) -> Option<crate::components::gpui::Div> {
    if mask.is_null() || !ready() {
        return None;
    }
    let entry = super::home_entry().filter(|entry| entry.meta["typingDots"] == true)?;
    // SAFETY: the constructor and converter agree on this in-bounds
    // SharedString field. Only touch the stock inline icon. A native image
    // takes another branch, and an Arc or a later icon change stays owned.
    let glyph = unsafe { mask.add(field) };
    if unsafe { glyph.read() } as usize != CLYDE.len()
        || !is_clyde(unsafe { std::slice::from_raw_parts(glyph, CLYDE.len() + 1) })
    {
        return None;
    }
    let [h, s, l, a] = Gpui::bar_icon_colors(&entry.meta, false).0;
    let color = crate::components::theme_engine::hsl_to_rgba_u32(h * 360.0, s, l, (a * 255.0) as u8);
    let dots = typing_dots::leaf(0, color)?;
    let g = Gpui;
    let centered = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.position, 1u8);
        style.px::<4>(style.layout.inset, 0.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 4u8);
    });
    let overlay = g.push_any(centered, dots);
    // SAFETY: Phoenix initialized this field to None before installing
    // the inline glyph. It contains no allocation that needs dropping.
    unsafe { glyph.write(u8::MAX) };
    Some(overlay)
}

extern "C-unwind" fn erase(out: *mut [u64; 4], mask: *mut u8, location: usize) -> *mut [u64; 4] {
    let home = HOME.get().expect("initialized before patching the Home call");
    let dots = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| replacement(mask, home.glyph)))
        .ok()
        .flatten();
    // SAFETY: the direct call and argument count are checked at install.
    // The original consumes the mask and returns its GPUI AnyElement.
    let original: extern "C-unwind" fn(*mut [u64; 4], *mut u8, usize) -> *mut [u64; 4] =
        unsafe { std::mem::transmute(home.erase) };
    original(out, mask, location);
    if let Some(dots) = dots {
        let g = Gpui;
        // SAFETY: the initialized AnyElement moves into a parent with
        // the same dimensions. Absolute dots never participate in layout.
        let native = g.push_any(g.flex(g.div()), unsafe { out.read() });
        g.into_any(g.child(native, dots), out.cast());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_typing_replaces_only_the_inline_stock_icon() {
        let mut inline = vec![CLYDE.len() as u8];
        inline.extend_from_slice(CLYDE.as_bytes());
        assert!(is_clyde(&inline));
        for tag in [crate::api::STATIC_TAG, crate::api::ARC_TAG, u8::MAX] {
            inline[0] = tag;
            assert!(!is_clyde(&inline));
        }
        inline[0] = CLYDE.len() as u8;
        inline[1] = b'x';
        assert!(!is_clyde(&inline));
    }

    #[test]
    fn home_typing_locates_stock_glyph_inside_the_notification_mask() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let home = locate(&image).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "home_typing");
        pins.address("site", home.site);
        pins.address("erase", home.erase);
        pins.pin("glyph_offset", crate::utils::pins::Offset(home.glyph));
    }
}
