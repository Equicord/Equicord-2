// Every typing indicator Phoenix sends starts in one function, which returns
// nothing. Returning early is the same exit its throttle takes. See docs/re/typing.md.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use crate::plugins::natives;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static SILENT: AtomicBool = AtomicBool::new(false);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

type Entry = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize);

extern "C-unwind" fn detour(handle: usize, arg1: usize, arg2: usize, arg3: usize, arg4: usize, arg5: usize) {
    if SILENT.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Entry = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(handle, arg1, arg2, arg3, arg4, arg5);
}

fn entry(image: &Image) -> Result<usize, String> {
    let found = image.functions_at_column(b"ops/typing.rs", 14);
    let [(start, _)] = found[..] else {
        return Err(format!("typing: entry not unique ({} matches)", found.len()));
    };
    Ok(start)
}

pub fn install(image: &Image) -> String {
    let target = match entry(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the function that spawns the ops/typing.rs column 14 task,
    // and the detour forwards every argument it takes.
    match unsafe { Hook::install(target, detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("setSilentTyping", |args| {
                let enabled = args[0].as_bool().ok_or("expected a boolean")?;
                SILENT.store(enabled, Ordering::Relaxed);
                Ok(Value::Null)
            });
            format!("typing: hooked at {target:#x}")
        }
        Err(err) => format!("typing: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_entry() {
        for (variable, expected) in [("EQUICORD_TEST_PE", 0xab3c120), ("EQUICORD_TEST_ELF", 0xbb84530)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                super::entry(&image).map(|at| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }
}
