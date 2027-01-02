//! Reuse the plain Leyline link's tooltip options and native Div trigger.

use std::sync::OnceLock;

use iced_x86::{Code, Mnemonic, Register};

use super::{
    Image, Link, SharedString, address, arguments, decorate, direct_call, extensions, make, markup_code, stack, state,
};
use crate::components::gpui::Div;

struct Trigger {
    mount: usize,
    options: [u8; 0x108],
}

static TRIGGER: OnceLock<Trigger> = OnceLock::new();

// Unlike the first rich hit area, the second constructs plain options
// entirely from immediate stores. Check every discriminant and null owner
// against that caller before using its layout. Padding stays zero.
fn defaults(image: &Image, paint: usize, constructor: usize) -> Option<[u8; 0x108]> {
    let code = markup_code(image, paint)?;
    let end = code.iter().position(|i| i.ip() as usize == constructor)?;
    let before = &code[end.checked_sub(27)?..end];
    let base = address(&before[25], Register::R8)?;
    if address(&before[19], Register::RCX).is_none()
        || address(&before[20], Register::RDX).is_none()
        || before[21].code() != Code::Mov_r32_imm32
        || before[21].op0_register() != Register::R8D
        || before[21].immediate32() as usize != size_of::<Div>()
        || direct_call(&before[22]).is_none()
        || before[23].code() != Code::Mov_rm8_imm8
        || stack(&before[23])?.abs_diff(base) < 0x108
        || address(&before[24], Register::RCX).is_none()
        || before[26].mnemonic() != Mnemonic::Mov
        || before[26].op0_register() != Register::RDX
    {
        return None;
    }
    let zero = &before[10];
    let vector = &before[11];
    if zero.mnemonic() != Mnemonic::Xorps
        || zero.op0_register() != zero.op1_register()
        || vector.mnemonic() != Mnemonic::Movups
        || vector.op1_register() != zero.op0_register()
        || stack(vector)? != base + 0x88
    {
        return None;
    }
    let mut options = [0; 0x108];
    let stores = before[..10].iter().chain(&before[12..19]);
    let fields = [
        (0, 4, 0),
        (8, 4, 0),
        (0x10, 8, 0),
        (0x18, 4, 0),
        (0x38, 1, 2),
        (0x40, 1, 255),
        (0x58, 1, 255),
        (0x70, 8, 0),
        (0x80, 2, 0x100),
        (0x82, 1, 0),
        (0xb0, 8, 0),
        (0xc0, 8, 0),
        (0xd0, 8, 0),
        (0xe0, 8, 0),
        (0xf0, 8, 0),
        (0x100, 4, 0),
        (0xa8, 1, 2),
    ];
    for (store, (offset, width, value)) in stores.zip(fields) {
        if !matches!(
            store.code(),
            Code::Mov_rm8_imm8 | Code::Mov_rm16_imm16 | Code::Mov_rm32_imm32 | Code::Mov_rm64_imm32
        ) || stack(store)? != base + offset
            || store.memory_size().size() != width
            || store.immediate(1) != value
        {
            return None;
        }
        options[offset..offset + width].copy_from_slice(&value.to_le_bytes()[..width]);
    }
    Some(options)
}

const RECORD_BYTES: usize = 0x128;

pub(super) fn prepare(image: &Image, paint: usize, constructor: usize, mount: usize, attach: usize, slot: super::Slot) {
    if let Some(options) = defaults(image, paint, constructor)
        && slot.input == 0xc0
        && super::trigger_width(image, attach, slot) == Some(RECORD_BYTES)
        && arguments::forwards(image, mount, 4).is_ok()
    {
        let _ = TRIGGER.set(Trigger { mount, options });
    } else {
        crate::log("messages: reply tooltip options or mount unavailable");
    }
}

pub(crate) fn label([channel, source, account]: [usize; 3]) -> Option<SharedString> {
    TRIGGER.get()?;
    let (channel, source) = (channel as u64, source as u64);
    let Some((destination, message)) = state::reply_target(channel, source) else {
        return None;
    };
    let Some(text) = extensions::registered_tooltip(channel, source, destination, message, true) else {
        return None;
    };
    let text = match state::visible_message_owner(destination, message) {
        Some(guild) => decorate(
            &Link {
                source,
                channel: destination,
                message,
                guild,
            },
            text,
        ),
        None if state::message_author(&destination.to_string(), &message.to_string()).is_some() => return None,
        None => text,
    };
    if account as u64 != state::account_generation() {
        return None;
    }
    SharedString::try_owned(&text)
}

/// The caller owns the initialized Div and returns the replacement to its
/// caller. Both the label and the original Div move into Phoenix exactly once.
pub(crate) unsafe fn mount(out: *mut Div, div: *mut Div, text: SharedString) -> *mut Div {
    let trigger = TRIGGER.get().expect("reply tooltip prepared before label creation");
    #[repr(align(8))]
    struct Options([u8; 0x108]);
    let mut options = Options(trigger.options);
    // Mana's button attach copies the complete trigger by this width.
    let mut record = [0u128; RECORD_BYTES.div_ceil(size_of::<u128>())];
    let record = make(
        record.as_mut_ptr().cast(),
        (&raw const text).cast(),
        options.0.as_mut_ptr(),
    );
    type Mount = unsafe extern "C-unwind" fn(*mut Div, *mut Div, *mut u8, usize) -> *mut Div;
    // SAFETY: both Leyline hit sites pass the owned Div and the constructor's
    // result to this four-argument mount with the last argument zeroed.
    let mount: Mount = unsafe { std::mem::transmute(trigger.mount) };
    unsafe { mount(out, div, record, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_hit_area_has_owned_reply_tooltip_defaults() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let link = super::super::super::locate(&image).expect("typed inline link");
        let (paint, [(first, make, mount), (second, _, _)]) = image
            .functions_in_file(b"leyline/src/rich.rs")
            .into_iter()
            .find_map(|(paint, _)| Some((paint, super::super::hit_sites(&image, paint, link.label)?)))
            .expect("both native hits");
        let site = |hit| super::super::make_site(&image, paint, hit, make).unwrap();
        assert!(defaults(&image, paint, site(first)).is_none());
        let options = defaults(&image, paint, site(second)).expect("plain static options");
        let slot = super::super::content_slot(&image, make).expect("owned content pair");
        let (_, attach) = super::super::button_attach(&image, slot).expect("Mana trigger");
        assert_eq!(slot.input, 0xc0);
        assert_eq!(super::super::trigger_width(&image, attach, slot), Some(RECORD_BYTES));
        assert_eq!(&options[0xc0..0xd0], &[0; 16]);
        arguments::forwards(&image, mount, 4).expect("owned Div mount");
    }
}
