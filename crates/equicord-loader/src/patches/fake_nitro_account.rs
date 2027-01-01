// FakeNitro: reads from Phoenix's perks struct whether the account in use has Nitro.
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use crate::utils::hook::Hook;
use crate::utils::image::Image;

// A few functions ask for the upload limit experiment by this name. The perks builder is
// the one the rest of the app calls, so it has by far the most callers.
const ANCHOR: &[u8] = b"getUserMaxFileSize";
// Read from build cd130163: set when the account has any Nitro.
const ANY_NITRO: usize = 0x40;

const UNKNOWN: u8 = 0;
const WITHOUT: u8 = 1;
const WITH: u8 = 2;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static ACCOUNT: AtomicU8 = AtomicU8::new(UNKNOWN);

type Perks = unsafe extern "C-unwind" fn(*mut u8, usize, usize, usize) -> *mut u8;

/// Whether the account in use has Nitro. `None` until Phoenix first asks.
pub(crate) fn has_nitro() -> Option<bool> {
    let seen = ACCOUNT.load(Ordering::Relaxed);
    (seen != UNKNOWN).then_some(seen == WITH)
}

unsafe extern "C-unwind" fn perks(out: *mut u8, a1: usize, a2: usize, a3: usize) -> *mut u8 {
    // SAFETY: the trampoline is published before the detour runs, arguments pass through unchanged.
    let original: Perks = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let result = unsafe { original(out, a1, a2, a3) };
    // SAFETY: the original has just written the whole struct, which is longer than this offset.
    let nitro = unsafe { out.add(ANY_NITRO).read() } != 0;
    ACCOUNT.store(if nitro { WITH } else { WITHOUT }, Ordering::Relaxed);
    result
}

pub fn locate(image: &Image) -> Result<usize, String> {
    let mut found: Vec<usize> = image
        .find(ANCHOR)
        .into_iter()
        .flat_map(|text| image.lea_refs(text))
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    let mut ranked: Vec<(usize, usize)> = found.into_iter().map(|at| (image.callers(at).len(), at)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    match ranked[..] {
        [(_, builder)] => Ok(builder),
        [(most, builder), (next, _), ..] if most > next => Ok(builder),
        _ => Err(format!("perks builder: no single answer among {}", ranked.len())),
    }
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("FakeNitroAccount: {error}"),
    };
    // SAFETY: `target` is the perks builder and the detour forwards its arguments.
    match unsafe { Hook::install(target, perks as *const () as usize, &TRAMPOLINE) } {
        Ok(hook) => {
            std::mem::forget(hook);
            format!(
                "FakeNitroAccount: hooked the perks builder at {:#x}",
                target - image.base
            )
        }
        Err(error) => format!("FakeNitroAccount: hook failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_builder() {
        use crate::utils::pins::{Address, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let mut pins = Pins::open(&image, "fake_nitro_account");
        pins.pin("perks", locate(&image).ok().map(|at| Address(at - image.base)));
    }
}
