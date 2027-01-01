// FakeNitro: Phoenix's emoji availability check answers 0xff usable, 2 needs Nitro, else another block.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::api::settings_model;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};

// The check has no strings of its own, so it is named by who calls it and what it asks.
const SHORTCODES: &[u8] = b"expressions/src/composer_shortcodes.rs";
const AUTOCOMPLETE: &[u8] = b"expressions/src/autocomplete.rs";
const GATE: &[u8] = b"ROLE_SUBSCRIPTIONS_ENABLED";

const NEEDS_NITRO: u8 = 2;
const USABLE: usize = 0xff;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static REPORTED: AtomicBool = AtomicBool::new(false);

type Check = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;

unsafe extern "C-unwind" fn check(a0: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) -> usize {
    // SAFETY: the trampoline is published before the detour runs, arguments pass through unchanged.
    let original: Check = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let result = unsafe { original(a0, a1, a2, a3, a4, a5) };
    if result as u8 == NEEDS_NITRO
        && settings_model::get_or("plugins.FakeNitro.enabled", false)
        && settings_model::get_or("plugins.FakeNitro.enableEmojiBypass", true)
    {
        if !REPORTED.swap(true, Ordering::Relaxed) {
            crate::log("FakeNitroEmoji: treating a Nitro-locked emoji as usable");
        }
        return (result & !0xff) | USABLE;
    }
    result
}

fn called_from(image: &Image, file: &[u8]) -> Vec<usize> {
    let mut called: Vec<usize> = image
        .functions_in_file(file)
        .into_iter()
        .flat_map(|(start, _)| image.callees(start, Callees::DIRECT))
        .collect();
    called.sort_unstable();
    called.dedup();
    called
}

pub fn locate(image: &Image) -> Result<usize, String> {
    let gates: Vec<usize> = image
        .find(GATE)
        .into_iter()
        .flat_map(|text| image.lea_refs(text))
        .filter_map(|site| image.function_start(site))
        .collect();
    let autocomplete = called_from(image, AUTOCOMPLETE);
    let found: Vec<usize> = called_from(image, SHORTCODES)
        .into_iter()
        .filter(|at| autocomplete.binary_search(at).is_ok())
        .filter(|&at| {
            image
                .callees(at, Callees::DIRECT)
                .iter()
                .any(|callee| gates.contains(callee))
        })
        .collect();
    match found[..] {
        [check] => Ok(check),
        _ => Err(format!("emoji availability check: {} candidates", found.len())),
    }
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("FakeNitroEmoji: {error}"),
    };
    // SAFETY: `target` is the availability check and the detour forwards all six arguments.
    match unsafe { Hook::install(target, check as *const () as usize, &TRAMPOLINE) } {
        Ok(hook) => {
            std::mem::forget(hook);
            format!(
                "FakeNitroEmoji: hooked the availability check at {:#x}",
                target - image.base
            )
        }
        Err(error) => format!("FakeNitroEmoji: hook failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_check() {
        use crate::utils::pins::{Address, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = locate(&image);
        println!("{:x?}", found.as_ref().map(|at| at - image.base));
        let mut pins = Pins::open(&image, "fake_nitro_emoji");
        pins.pin("check", found.ok().map(|at| Address(at - image.base)));
    }
}
