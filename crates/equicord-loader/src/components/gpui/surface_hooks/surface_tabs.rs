//! Pair each generated GPUI user-settings row id with its native page action.
//! The generated id contains localized text. Only the navigation table's
//! stable route is exposed to selectors.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};

use super::locate::{body, target};
use super::{surface_css, surface_refs};
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Survivors, choose};

const PROFILE: &str = "profile_sidebar_item_wysiwyg";
type Pages = BTreeMap<u8, String>;

fn field(i: &Instruction, base: Register, offset: u64) -> bool {
    i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement64() == offset
}

// The reverse lookup builds a slice iterator over (&'static str, Page)
// and attaches the requested enum byte. Page values are not table indices.
fn routes(image: &Image, site: usize) -> Option<Pages> {
    let mut code = Decoder::with_ip(64, image.read(site, 32)?, site as u64, DecoderOptions::NONE);
    let [begin, first, end, last, page, ret] = std::array::from_fn(|_| code.decode());
    if !begin.is_ip_rel_memory_operand()
        || !end.is_ip_rel_memory_operand()
        || end.mnemonic() != Mnemonic::Lea
        || first.code() != Code::Mov_rm64_r64
        || first.op1_register() != begin.op0_register()
        || !field(&first, Register::RAX, 0)
        || last.code() != Code::Mov_rm64_r64
        || last.op1_register() != end.op0_register()
        || !field(&last, Register::RAX, 8)
        || page.code() != Code::Mov_rm8_r8
        || page.op1_register() != Register::DL
        || !field(&page, Register::RAX, 16)
        || ret.mnemonic() != Mnemonic::Ret
    {
        return None;
    }
    let start = begin.ip_rel_memory_address() as usize;
    let len = (end.ip_rel_memory_address() as usize).checked_sub(start)?;
    if !len.is_multiple_of(24) || len > 256 * 24 {
        return None;
    }
    let mut pages = Pages::new();
    for entry in image.read(start, len)?.as_chunks::<24>().0 {
        let ptr = usize::from_le_bytes(entry[..8].try_into().ok()?);
        let len = usize::from_le_bytes(entry[8..16].try_into().ok()?);
        let route = std::str::from_utf8(image.read(ptr, len)?).ok()?;
        if (route.ends_with("_sidebar_item") || route == PROFILE)
            && route != "logout_sidebar_item"
            && pages.insert(entry[16], route.to_owned()).is_some()
        {
            return None;
        }
    }
    [
        PROFILE,
        "account_sidebar_item",
        "voice_and_video_sidebar_item",
        "appearance_sidebar_item",
    ]
    .iter()
    .all(|&route| pages.values().any(|id| id == route))
    .then_some(pages)
}

#[derive(PartialEq)]
struct Row {
    call: usize,
    make: usize,
    page: usize,
}

// The row builder borrows the generated String's data and length, then
// moves the click action into a 96-byte allocation. Verify both inputs.
fn constructor(image: &Image, make: usize) -> Option<()> {
    let code = body(image, make)?;
    let text = code.windows(5).any(|w| {
        w[0].op0_register() == Register::RAX
            && w[0].op1_register() == Register::RDX
            && w[1].op0_register() == Register::RBX
            && w[1].op1_register() == Register::RCX
            && w[2].code() == Code::Mov_r64_rm64
            && w[2].op0_register() == Register::RDX
            && field(&w[2], Register::RDX, 8)
            && w[4].code() == Code::Mov_r64_rm64
            && w[4].op0_register() == Register::R8
            && field(&w[4], Register::RAX, 16)
    });
    let action = code.windows(8).any(|w| {
        w[0].code() == Code::Mov_r32_imm32
            && w[0].op0_register() == Register::ECX
            && w[0].immediate32() == 12
            && w[1].code() == Code::Mov_r64_rm64
            && w[1].memory_base() == Register::RBP
            && w[2].op0_register() == Register::RSI
            && w[2].op1_register() == w[1].op0_register()
            && w[3].mnemonic() == Mnemonic::Movsq
            && w[3].has_rep_prefix()
            && w[5].code() == Code::Mov_r32_imm32
            && w[5].op0_register() == Register::ECX
            && w[5].immediate32() == 96
            && target(&w[7]).is_some()
    });
    (text && action).then_some(())
}

fn row(image: &Image, code: &[Instruction], index: usize) -> Option<Row> {
    let [capture, arg7, arg6, arg5, _, out, id, label, icon, call] = code.get(index.checked_sub(9)?..=index)? else {
        return None;
    };
    let make = target(call)?;
    if capture.mnemonic() != Mnemonic::Lea
        || capture.memory_base() != Register::RBP
        || arg7.op1_register() != capture.op0_register()
        || !field(arg7, Register::RSP, 48)
        || !field(arg6, Register::RSP, 40)
        || !field(arg5, Register::RSP, 32)
        || out.op0_register() != Register::RCX
        || id.mnemonic() != Mnemonic::Lea
        || id.op0_register() != Register::RDX
        || id.memory_base() != Register::RBP
        || label.mnemonic() != Mnemonic::Lea
        || label.op0_register() != Register::R8
        || label.memory_base() != Register::RBP
        || icon.op0_register() != Register::R9D
    {
        return None;
    }
    constructor(image, make)?;
    // The same enum byte passed to the page label getter is copied into
    // the action. Require a unique copy within that action's bounds.
    let getter = code[..index].windows(4).rfind(|w| {
        w[0].code() == Code::Mov_r8_rm8
            && w[0].op0_register() == Register::DL
            && w[0].memory_base() == Register::RBP
            && w[2].mnemonic() == Mnemonic::Lea
            && w[2].op0_register() == Register::RCX
            && field(&w[2], Register::RBP, label.memory_displacement64())
            && target(&w[3]).is_some()
    })?;
    let offset = getter[0].memory_displacement64();
    let mut copies = code[..index].windows(2).filter_map(|pair| {
        let [load, save] = pair else { return None };
        if load.ip() <= getter[3].ip()
            || load.code() != Code::Mov_r8_rm8
            || !field(load, Register::RBP, offset)
            || save.code() != Code::Mov_rm8_r8
            || save.op1_register() != load.op0_register()
            || save.memory_base() != Register::RBP
            || save.memory_index() != Register::None
        {
            return None;
        }
        let page = save
            .memory_displacement64()
            .checked_sub(capture.memory_displacement64())?;
        (page < 96).then_some(page as usize)
    });
    let page = copies.next()?;
    copies.next().is_none().then_some(Row {
        call: call.ip() as usize,
        make,
        page,
    })
}

fn locate(image: &Image) -> Result<(Row, Pages), String> {
    let sites = image
        .literal_slice_refs(PROFILE.as_bytes())
        .into_iter()
        .flat_map(|entry| image.lea_refs(entry))
        .filter_map(|site| routes(image, site));
    let pages = choose(sites, Survivors::One, Ok).named("settings page routes")?;
    let sidebar = functions_referencing(image, b"logout_sidebar_item");
    let entries = image
        .functions_in_file(b"settings/user/host/sidebar.rs")
        .into_iter()
        .filter(|(entry, _)| sidebar.contains(entry));
    let mut rows = Vec::new();
    for (entry, _) in entries {
        if let Some(code) = body(image, entry) {
            rows.extend((0..code.len()).filter_map(|index| row(image, &code, index)));
        }
    }
    let row = choose(rows, Survivors::One, Ok).named("user settings sidebar row")?;
    arguments::forwards(image, row.make, 7).map_err(|error| error.describe("settings page action"))?;
    Ok((row, pages))
}

static TARGET: OnceLock<(Row, Pages)> = OnceLock::new();
type Make = extern "C-unwind" fn(usize, *const usize, usize, u16, u8, u8, *const u8) -> usize;

extern "C-unwind" fn make(
    out: usize,
    id: *const usize,
    label: usize,
    icon: u16,
    selected: u8,
    disabled: u8,
    action: *const u8,
) -> usize {
    let (row, pages) = TARGET.get().expect("settings rows installed");
    if surface_css::needs_tabs() {
        // SAFETY: the caller still owns the initialized String and action.
        // Both move into the original call below, with all flags unchanged.
        unsafe {
            let [capacity, data, len] = id.cast::<[usize; 3]>().read_unaligned();
            if data != 0
                && (4..=96).contains(&len)
                && len <= capacity
                && let Ok(name) = std::str::from_utf8(std::slice::from_raw_parts(data as *const u8, len))
                && name.starts_with("us-")
                && !name.chars().any(char::is_control)
            {
                let page = action.add(row.page).read();
                surface_refs::observe_tab(page, name, pages.get(&page).map(String::as_str));
            }
        }
    }
    // SAFETY: this single call site and the constructor agree on all seven arguments.
    let original: Make = unsafe { std::mem::transmute(row.make) };
    original(out, id, label, icon, selected, disabled, action)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let (row, pages) = locate(image)?;
    replace_direct_call(image, row.call, row.make, make as *const () as usize, || {
        TARGET.set((row, pages)).map_err(|_| "settings rows already installed")
    })
}

#[test]
fn settings_tabs_pair_a_page_action_with_the_observed_native_id() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (row, pages) = locate(&image).expect("sidebar item and page enum");
    assert!(row.page < 96);
    assert!(
        !pages
            .values()
            .any(|id| id == "logout_sidebar_item" || id == "sessions_panel")
    );
    assert_eq!(pages.values().filter(|id| *id == "appearance_sidebar_item").count(), 1);
}
