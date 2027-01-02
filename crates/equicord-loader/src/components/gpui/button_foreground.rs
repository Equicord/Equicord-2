//! Mana Button's own text and leading icon overrides. Keep the stock
//! control responsible for motion, spacing, focus, hit testing and labels.

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::{Builders, Button};
use crate::patches::locate::functions_referencing;
use crate::utils::image::Image;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) static FIELDS: std::sync::OnceLock<Fields> = std::sync::OnceLock::new();

pub(super) struct Fields {
    icon: usize,
    text: usize,
}

impl Fields {
    pub(super) fn apply(&self, button: &mut Button, rgba: u32) {
        // Render expands a single icon color to all three motion states.
        // A separate optional hover override stays unset. Text takes the
        // entire triplet. Both use Mana's packed RRGGBBAA palette entries.
        for (at, words) in [(self.icon, 2), (self.text, 4)] {
            button.0[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
            for slot in button.0[at + 4..at + words * 4].as_chunks_mut::<4>().0 {
                *slot = rgba.to_le_bytes();
            }
        }
    }
}

// The motion calls each receive a name and the address of a triplet in
// the same palette. Identify the foreground slots independently of where
// the compiler placed the optional override fields inside Button.
fn motion(image: &Image, code: &[Instruction], name: &[u8]) -> Option<(u64, u64)> {
    let at = code.iter().position(|ins| {
        ins.mnemonic() == Mnemonic::Lea
            && ins.op0_register() == Register::R8
            && ins.is_ip_rel_memory_operand()
            && image.read(ins.ip_rel_memory_address() as usize, name.len()) == Some(name)
    })?;
    let arg = code.get(at.checked_sub(1)?)?;
    if arg.mnemonic() != Mnemonic::Mov || arg.memory_base() != Register::RSP || arg.memory_displacement64() != 0x20 {
        return None;
    }
    let address = code[..at - 1]
        .iter()
        .rev()
        .find(|ins| ins.op0_register() == arg.op1_register())?;
    if address.mnemonic() != Mnemonic::Lea || address.memory_base() != Register::RBP {
        return None;
    }
    let call = code[at..].iter().take(6).find(|ins| ins.is_call_near())?;
    Some((call.near_branch_target(), address.memory_displacement64()))
}

fn renderer(image: &Image, at: usize, variant: usize, fields: &Fields) -> Option<()> {
    let (start, end) = image.function_bounds(at)?;
    let bytes = image.read(start, end - start)?;
    let code: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let (animate, border) = motion(image, &code, b"border")?;
    if motion(image, &code, b"icon")? != (animate, border.checked_add(12)?)
        || motion(image, &code, b"text")? != (animate, border.checked_add(24)?)
        || !code.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.memory_base() == Register::RDX
                && ins.memory_size().size() == 1
                && ins.memory_displacement64() as usize == variant
        })
    {
        return None;
    }
    // Before computing the palette for this variant the renderer reads
    // background, border and text triplet tags, then both icon options.
    let reads: Vec<_> = code
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op1_kind() == OpKind::Memory
                && ins.op0_register().is_gpr32()
                && !matches!(ins.memory_base(), Register::RBP | Register::RSP | Register::RIP)
        })
        .collect();
    let icon = fields.icon;
    let expected = [icon + 16, icon + 32, fields.text, icon, icon + 4, icon + 8, icon + 12];
    reads
        .windows(expected.len())
        .any(|window| {
            window.iter().zip(expected).all(|(ins, offset)| {
                ins.memory_base() == window[0].memory_base() && ins.memory_displacement64() as usize == offset
            })
        })
        .then_some(())
}

pub(super) fn locate(image: &Image, builders: &Builders) -> Option<Fields> {
    let start = builders.button_new;
    let bytes = image.read(start, 0x400)?;
    let writes: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_base() == Register::RAX
                && ins.op1_register().is_gpr32()
        })
        .collect();
    // Button::new clears two optional single colors and three optional
    // triplets with the same zero register, leaving the payloads untouched.
    let mut groups = writes.windows(5).filter_map(|group| {
        let icon = group[0].memory_displacement64() as usize;
        let text = icon.checked_add(48)?;
        (text.checked_add(16)? <= builders.button_size
            && group.iter().zip([0, 8, 16, 32, 48]).all(|(ins, delta)| {
                ins.op1_register() == group[0].op1_register() && ins.memory_displacement64() as usize == icon + delta
            }))
        .then_some(Fields { icon, text })
    });
    let fields = groups.next()?;
    if groups.next().is_some() {
        return None;
    }
    functions_referencing(image, b"disabled-fade")
        .into_iter()
        .any(|at| renderer(image, at, builders.button_variant, &fields).is_some())
        .then_some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn button_foreground_matches_mana_palette_and_leaves_other_fields_intact() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let basics = super::super::locate::basics(&image).unwrap();
        let controls = super::super::controls(&image, &basics).unwrap();
        let fields = locate(&image, &controls.builders).expect("native button text and icon colors");
        let mut pins = Pins::open(&image, "gpui.button_foreground");
        pins.pin("icon_offset", Offset(fields.icon));
        pins.pin("text_offset", Offset(fields.text));
        let mut button = Button([0xaa; 0x400]);
        let mut expected = button.0;
        let color = 0x12345678;
        fields.apply(&mut button, color);
        for (offset, values) in [
            (fields.icon, &[1, color][..]),
            (fields.text, &[1, color, color, color][..]),
        ] {
            for (index, value) in values.iter().enumerate() {
                let start = offset + 4 * index;
                expected[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        assert_eq!(button.0, expected);
    }
}
