use std::sync::OnceLock;

use iced_x86::{Code, Mnemonic};

use super::locate::{functions_referencing, x86_code};
use crate::api::settings_model;
use crate::utils::image::{Callees, Image};

static BOOST_GOAL: OnceLock<usize> = OnceLock::new();

// The channel list tests the optional boost goal before appending its row and key.
// Require the skip branch to span that key but not the following actions divider.
fn boost_goal(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    for label in image.find(b"boost-goaldivider-actions") {
        for key in image.lea_refs(label) {
            let Some(start) = image.function_start(key) else {
                continue;
            };
            let Some(divider) = image
                .lea_refs(label + b"boost-goal".len())
                .into_iter()
                .filter(|&at| at > key && image.function_start(at) == Some(start))
                .min()
            else {
                continue;
            };
            for pair in x86_code(image, start, key).windows(2) {
                let [test, skip] = pair else { continue };
                if test.code() == Code::Test_rm8_imm8
                    && test.immediate8() == 1
                    && skip.mnemonic() == Mnemonic::Je
                    && (key + 1..divider).contains(&(skip.near_branch_target() as usize))
                {
                    sites.push(test.next_ip() as usize - 1);
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

static DECORATIONS: OnceLock<[usize; 2]> = OnceLock::new();

// The avatar chooses between two optional images before constructing the sprite.
// Follow the first fallback to the second and verify that the last one produces None.
fn decorations(image: &Image) -> Option<[usize; 2]> {
    let sprites = functions_referencing(image, b"decoration-sprite");
    let mut sites = Vec::new();
    for key in image.find(b"mana-avatar").into_iter().flat_map(|at| image.lea_refs(at)) {
        let Some(start) = image.function_start(key) else {
            continue;
        };
        if !image
            .callees(start, Callees::CALLS)
            .iter()
            .any(|at| sprites.contains(at))
        {
            continue;
        }
        let code = x86_code(image, start, key);
        let absent = |cmp: &iced_x86::Instruction, branch: &iced_x86::Instruction| {
            cmp.code() == Code::Cmp_rm64_imm8 && cmp.immediate8() == 255 && branch.code() == Code::Je_rel8_64
        };
        for pair in code.windows(2) {
            if !absent(&pair[0], &pair[1]) {
                continue;
            }
            let Some(fallback) = code.windows(5).find(|w| w[0].ip() == pair[1].near_branch_target()) else {
                continue;
            };
            if fallback[0].code() != Code::Mov_r64_rm64
                || !absent(&fallback[3], &fallback[4])
                || fallback[0].op0_register() != fallback[3].op0_register()
            {
                continue;
            }
            if code.iter().any(|i| {
                i.ip() == fallback[4].near_branch_target()
                    && i.code() == Code::Mov_rm64_imm32
                    && i.immediate32() == u32::MAX
                    && i.op0_register() == fallback[0].op0_register()
            }) {
                sites.push([pair[1].ip() as usize, fallback[4].ip() as usize]);
            }
        }
    }
    let [pair] = sites[..] else { return None };
    Some(pair)
}

static CHAT_DECORATION: OnceLock<usize> = OnceLock::new();

// Chat builds the static and animated decoration URLs together. Find the guard
// that skips both calls for a user with no decoration.
fn chat_decoration(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    let parents = |target| {
        image
            .call_refs(target)
            .into_iter()
            .filter_map(|at| image.function_start(at))
            .collect::<Vec<_>>()
    };
    for url in functions_referencing(image, b"\xc0\x1b/avatar-decoration-presets/") {
        for asset in parents(url).into_iter().flat_map(parents) {
            let calls = image.call_refs(asset);
            let [first, second] = calls[..] else { continue };
            let start = image.function_start(first)?;
            if image.function_start(second) != Some(start) {
                continue;
            }
            let code = x86_code(image, start, first);
            for pair in code.windows(2) {
                if pair[0].code() == Code::Cmp_rm64_imm8
                    && pair[0].immediate8() == 2
                    && pair[1].code() == Code::Je_rel32_64
                {
                    let target = pair[1].near_branch_target() as usize;
                    if target > second
                        && image.function_start(target) == Some(start)
                        && x86_code(image, first, second)
                            .iter()
                            .any(|i| i.mnemonic() == Mnemonic::Je && i.near_branch_target() as usize == target)
                    {
                        sites.push(pair[1].ip() as usize);
                    }
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

static FRAME: OnceLock<usize> = OnceLock::new();

// The card and its overflow layer share the same frame sizing function.
// Its minimum-size check returns None before allocating the frame artwork.
fn frame_check(image: &Image) -> Option<usize> {
    let callees = |key: &[u8]| {
        functions_referencing(image, key)
            .into_iter()
            .flat_map(|at| image.callees(at, Callees::CALLS))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let card = callees(b"cosmetic.profile-frame");
    let cover = callees(b"profile-frame-cover-");
    let mut sites = Vec::new();
    for &start in card.intersection(&cover) {
        let Some((_, end)) = image.function_bounds(start) else {
            continue;
        };
        let code = x86_code(image, start, end);
        for pair in code.windows(2) {
            if pair[0].mnemonic() != Mnemonic::Ucomiss || pair[1].code() != Code::Jbe_rel32_64 {
                continue;
            }
            let target = pair[1].near_branch_target();
            if target > pair[1].ip()
                && code.iter().any(|i| {
                    i.ip() == target
                        && i.code() == Code::Mov_rm64_imm32
                        && i.memory_base() != iced_x86::Register::None
                        && i.memory_displacement64() == 0
                        && i.immediate32() == u32::MAX
                })
            {
                sites.push(pair[1].ip() as usize);
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

fn skip_if_absent(site: usize, hide: bool) {
    // SAFETY: the verified near JE and NOP + JMP share the same length and destination.
    if !unsafe { crate::utils::sys::write_code(site, if hide { &[0x90, 0xe9] } else { &[0x0f, 0x84] }) } {
        crate::log("Declutter: could not update cosmetic visibility");
    }
}

static EFFECT: OnceLock<usize> = OnceLock::new();

fn profile_effect(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    for variant in functions_referencing(image, b"profile-effect-variant") {
        for at in image.call_refs(variant) {
            let start = image.function_start(at)?;
            // The accessibility guard and missing-effect check return the same empty element.
            for w in x86_code(image, start, at).windows(3) {
                if w[0].mnemonic() == Mnemonic::Jne
                    && w[1].code() == Code::Cmp_rm64_imm8
                    && w[1].immediate8() == 255
                    && w[2].code() == Code::Je_rel32_64
                    && w[0].near_branch_target() == w[2].near_branch_target()
                {
                    sites.push(w[2].ip() as usize);
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

fn apply_effect() {
    if let Some(&site) = EFFECT.get() {
        skip_if_absent(
            site,
            settings_model::get_or("plugins.Declutter.enabled", false)
                && settings_model::get_or("plugins.Declutter.removeProfileEffect", true),
        );
    }
}

fn apply_frames() {
    let Some(&site) = FRAME.get() else { return };
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeProfileFrame", true);
    // SAFETY: the verified near JBE and NOP + JMP use the same displacement.
    if !unsafe { crate::utils::sys::write_code(site, if hide { &[0x90, 0xe9] } else { &[0x0f, 0x86] }) } {
        crate::log("Declutter: could not update frame visibility");
    }
}

fn apply_decorations() {
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeAvatarDecoration", false)
        && !settings_model::get_or("plugins.Decor.enabled", false);
    if let Some(&site) = CHAT_DECORATION.get() {
        skip_if_absent(site, hide);
    }
    let Some(sites) = DECORATIONS.get() else { return };
    for &site in sites {
        // SAFETY: both sites are short JE instructions. JMP keeps the same displacement.
        if !unsafe { crate::utils::sys::write_code(site, &[if hide { 0xeb } else { 0x74 }]) } {
            crate::log("Declutter: could not update decoration visibility");
        }
    }
}

fn apply_boost() {
    let Some(&site) = BOOST_GOAL.get() else { return };
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeServerBoostInfo", true);
    // SAFETY: only the verified test's single-byte mask changes. Zero takes the normal absent-row branch.
    if !unsafe { crate::utils::sys::write_code(site, &[u8::from(!hide)]) } {
        crate::log("Declutter: could not update boost goal visibility");
    }
}

fn changed(path: &str) {
    let all = path == "plugins.Declutter.enabled";
    if all || path == "plugins.Declutter.removeProfileEffect" {
        apply_effect();
    }
    if all || path == "plugins.Declutter.removeProfileFrame" {
        apply_frames();
    }
    if all
        || matches!(
            path,
            "plugins.Declutter.removeAvatarDecoration" | "plugins.Decor.enabled"
        )
    {
        apply_decorations();
    }
    if all || path == "plugins.Declutter.removeServerBoostInfo" {
        apply_boost();
    }
}

pub fn install(image: &Image) -> String {
    fn register<T>(slot: &OnceLock<T>, site: Option<T>, name: &str) {
        if let Some(site) = site {
            let _ = slot.set(site);
        } else {
            crate::log(&format!("Declutter: {name} check not found"));
        }
    }
    register(&EFFECT, profile_effect(image), "profile effect");
    register(&FRAME, frame_check(image), "profile frame");
    register(&CHAT_DECORATION, chat_decoration(image), "chat decoration");
    register(&DECORATIONS, decorations(image), "avatar decoration");
    register(&BOOST_GOAL, boost_goal(image), "boost goal");
    if settings_model::get_or("plugins.Declutter.enabled", false) {
        changed("plugins.Declutter.enabled");
    }
    settings_model::on_change(changed);
    "Declutter: registered visibility settings".into()
}
