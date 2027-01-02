//! Place substitutions inside the native name wrapper. Observe the
//! existing media selector once so a custom image cannot cover voice,
//! streaming or other media status on a collapsed or transitioning folder.

use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, Mnemonic, OpKind, Register};

use super::{FOLDER, Targets, arguments, functions_referencing};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};

struct Face {
    icon_site: usize,
    media_site: usize,
    selector: usize,
}

fn media_test(image: &Image, site: usize) -> bool {
    let Some(bytes) = image.read(site, 24) else {
        return false;
    };
    let mut ops = Decoder::with_ip(64, bytes, site as u64, DecoderOptions::NONE)
        .into_iter()
        .skip(1)
        .filter(|op| op.mnemonic() != Mnemonic::Nop);
    let (Some(shift), Some(test), Some(present)) = (ops.next(), ops.next(), ops.next()) else {
        return false;
    };
    shift.code() == Code::Shr_rm64_imm8
        && shift.op0_register() == Register::RAX
        && shift.immediate8() == 56
        && test.code() == Code::Cmp_EAX_imm32
        && test.immediate32() == u8::MAX as u32
        && present.mnemonic() == Mnemonic::Setb
}

// This selector loops to the first comparison after stack reservation,
// which the general argument checker treats as part of the prologue.
// Verify the two Win64 iterator arguments directly. There can be no other
// input registers or stack arguments, even on the loop's other branches.
fn media_iterator(image: &Image, entry: usize) -> Option<()> {
    if arguments::abi(image).ok()? != arguments::Abi::Win64 {
        return None;
    }
    let (start, end) = image.function_bounds(entry)?;
    if start != entry {
        return None;
    }
    let body: Vec<_> = Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let mut cursor = None;
    let mut element = false;
    let mut advance = false;
    let mut looped = false;
    for op in &body {
        for n in 0..op.op_count() {
            match op.op_kind(n) {
                OpKind::Register
                    if !matches!(
                        op.op_register(n).full_register(),
                        Register::RAX | Register::RCX | Register::RDX | Register::RSP
                    ) =>
                {
                    return None;
                }
                OpKind::Memory
                    if !matches!(op.memory_base(), Register::RCX | Register::RAX)
                        || op.memory_index() != Register::None =>
                {
                    return None;
                }
                _ => {}
            }
        }
        match op.flow_control() {
            FlowControl::Next | FlowControl::Call | FlowControl::Return => {}
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                let target = op.near_branch_target();
                if !body.iter().any(|other| other.ip() == target) {
                    return None;
                }
                if target < op.ip() {
                    if Some(target) != cursor || !element || !advance {
                        return None;
                    }
                    looped = true;
                }
            }
            _ => return None,
        }
        if op.mnemonic() == Mnemonic::Cmp && op.op0_register() == Register::RCX && op.op1_register() == Register::RDX {
            cursor = Some(op.ip());
        }
        if op.code() == Code::Mov_r64_rm64 && op.memory_base() == Register::RCX && op.op0_register() == Register::RAX {
            element = cursor.is_some() && op.memory_displacement64() == 0;
        }
        if op.code() == Code::Add_rm64_imm8 && op.op0_register() == Register::RCX {
            advance = element && op.immediate8() as usize == size_of::<usize>();
        }
    }
    (looped && body.last()?.mnemonic() == Mnemonic::Ret).then_some(())
}

fn locate(image: &Image, folder: &Targets) -> Result<Face, String> {
    let calls = image.branches_of(folder.render, Callees::CALLS);
    let labels = functions_referencing(image, b"nav-item-text");
    let mut wraps = calls.iter().filter(|(_, target)| labels.contains(target));
    let Some(&(wrapper_site, wrapper)) = wraps.next().filter(|_| wraps.next().is_none()) else {
        return Err("folder label wrapper is not unique".into());
    };
    // The wrapper adds the native label before handing its visual to the
    // same Div::child constructor as the outer rail pill.
    let children: Vec<_> = image
        .branches_of(wrapper, Callees::CALLS)
        .into_iter()
        .filter(|&(_, target)| target == folder.child)
        .collect();
    let [(icon_site, _)] = children[..] else {
        return Err("folder face child is not unique".into());
    };
    if icon_site == folder.site {
        return Err("folder face and pill child coincide".into());
    }
    let mut selectors = calls
        .iter()
        .filter(|(site, _)| *site > wrapper_site && media_test(image, *site));
    let Some(&(_, selector)) = selectors.next().filter(|_| selectors.next().is_none()) else {
        return Err("folder media test is not unique".into());
    };
    media_iterator(image, selector).ok_or("folder media iterator is not a two-bound guild scan")?;
    // Both the collapsed and animated cases build the same media badge.
    let anchors: Vec<_> = image
        .find(b"guild-folder-media-badge")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|site| (folder.render..wrapper_site).contains(site))
        .collect();
    if anchors.len() != 2 {
        return Err("folder media anchors are not unique".into());
    }
    let mut badges = anchors
        .iter()
        .filter_map(|anchor| calls.iter().find(|(site, _)| site > anchor).map(|&(_, target)| target));
    let Some(badge) = badges.next().filter(|&target| badges.next() == Some(target)) else {
        return Err("folder media badge is not unique".into());
    };
    let sites: Vec<_> = image
        .branches_of(badge, Callees::CALLS)
        .into_iter()
        .filter(|&(_, target)| target == selector)
        .collect();
    let [(media_site, _)] = sites[..] else {
        return Err("folder media selector site is not unique".into());
    };
    Ok(Face {
        icon_site,
        media_site,
        selector,
    })
}

static SELECTOR: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C-unwind" fn media(start: usize, end: usize) -> u64 {
    // SAFETY: the verified call consumes the unchanged two iterator bounds
    // and returns the media option in RAX. The caller still owns it.
    let original: unsafe extern "C-unwind" fn(usize, usize) -> u64 =
        unsafe { std::mem::transmute(SELECTOR.load(Ordering::Acquire)) };
    let result = unsafe { original(start, end) };
    guard_media(result);
    result
}

fn guard_media(result: u64) {
    if result >> 56 != u8::MAX as u64 {
        FOLDER.set(0);
    }
}

#[test]
fn folder_face_media_yields_only_the_current_render() {
    let _outer = super::Restore(FOLDER.replace(3));
    {
        let _inner = super::Restore(FOLDER.replace(4));
        guard_media(0xff << 56);
        assert_eq!(FOLDER.get(), 4);
        guard_media(0x42 << 56);
        assert_eq!(FOLDER.get(), 0);
    }
    assert_eq!(FOLDER.get(), 3);
}

pub(super) fn install(image: &Image, folder: &Targets) -> Result<usize, String> {
    let face = locate(image, folder)?;
    replace_direct_call(
        image,
        face.media_site,
        face.selector,
        media as *const () as usize,
        || {
            SELECTOR.store(face.selector, Ordering::Release);
            Ok(())
        },
    )?;
    Ok(face.icon_site)
}

#[test]
fn folder_face_locates_native_label_and_media_selector() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let folder = super::locate(&image).unwrap();
    let face = locate(&image, &folder).unwrap();
    let mut pins = crate::utils::pins::Pins::open(&image, "folder_face");
    pins.address("icon_child", face.icon_site);
    pins.address("media_call", face.media_site);
    pins.address("media_selector", face.selector);
}
