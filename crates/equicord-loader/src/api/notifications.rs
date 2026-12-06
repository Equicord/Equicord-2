// Mana toasts need &mut App, so show() queues the text for the next App::push_effect.
#![cfg_attr(not(windows), allow(dead_code))]

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::Value;

use crate::api::SharedString;
use crate::log;
use crate::plugins::natives;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static TOAST: AtomicUsize = AtomicUsize::new(0);
static DEFER: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

// Box<dyn FnOnce(&mut App)> of a zero-sized closure.
#[repr(C)]
struct Vtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for Vtable {}

static SHOW: Vtable = Vtable {
    drop: 0,
    size: 0,
    align: 1,
    call_once: show_queued as *const c_void,
};

type PushEffect = extern "C-unwind" fn(*mut c_void, *mut c_void);

extern "C-unwind" fn detour(app: *mut c_void, effect: *mut c_void) {
    // SAFETY: set before the entry is patched.
    let original: PushEffect = unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    if PENDING.load(Ordering::Relaxed) && PENDING.swap(false, Ordering::Acquire) {
        #[cfg(target_arch = "aarch64")]
        {
            // On macOS arm64, App::defer is inlined as Effect::Defer (tag 4, 64-byte Effect) -> App::push_effect.
            let mut deferred: [usize; 8] = [
                4,
                NonNull::<u8>::dangling().as_ptr() as usize,
                &SHOW as *const Vtable as usize,
                0,
                0,
                0,
                0,
                0,
            ];
            original(app, deferred.as_mut_ptr().cast());
        }
        #[cfg(not(target_arch = "aarch64"))]
        // SAFETY: App::defer takes the app and a boxed FnOnce(&mut App), which runs
        // when effects flush, after any leased window is back.
        unsafe {
            let defer: extern "C-unwind" fn(*mut c_void, *mut u8, *const Vtable) =
                transmute(DEFER.load(Ordering::Relaxed));
            defer(app, NonNull::dangling().as_ptr(), &SHOW);
        }
    }
    original(app, effect);
}

extern "C-unwind" fn show_queued(_closure: *mut u8, app: *mut c_void) {
    let texts = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|err| err.into_inner()));
    // SAFETY: the helper takes a target (tag 0 is every window), the app, a
    // SharedString it moves and the toast kind.
    let toast: extern "C-unwind" fn(*const [usize; 3], *mut c_void, *const SharedString, u8) =
        unsafe { transmute(TOAST.load(Ordering::Relaxed)) };
    for text in texts {
        toast(&[0; 3], app, &SharedString::new(text), 0);
    }
}

pub fn show(text: &'static str) {
    if TRAMPOLINE.load(Ordering::Acquire) == 0 {
        return log(&format!("notification: {text}"));
    }
    QUEUE.lock().unwrap_or_else(|err| err.into_inner()).push(text);
    PENDING.store(true, Ordering::Release);
}

// Boot warning -> toast helper -> push -> boxed closure -> App::defer -> App::push_effect.
fn locate(image: &Image) -> Result<[usize; 3], String> {
    if image.arm64 {
        return locate_arm64(image);
    }
    let calls = |at: usize| -> Vec<usize> {
        let (start, end) = image.function_bounds(at).unwrap_or((at, at));
        image
            .calls_in(at, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(start..end).contains(target))
            .collect()
    };
    let sites: Vec<usize> = image
        .find(b"DESKTOP_SECRETS_SESSION_ONLY_WARNING")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("boot warning not unique ({} matches)", sites.len()));
    };
    let [_, toast, ..] = calls(site)[..] else {
        return Err("toast helper not found".to_owned());
    };
    let [_, push] = calls(toast)[..] else {
        return Err("toast push not found".to_owned());
    };
    let [_, boxed] = calls(push)[..] else {
        return Err("toast defer not found".to_owned());
    };
    let [_, defer] = calls(boxed)[..] else {
        return Err("App::defer not found".to_owned());
    };
    let [push_effect, ..] = calls(defer)[..] else {
        return Err("App::push_effect not found".to_owned());
    };
    Ok([toast, defer, push_effect])
}

fn locate_arm64(image: &Image) -> Result<[usize; 3], String> {
    let sites: Vec<usize> = image
        .find(b"DESKTOP_SECRETS_SESSION_ONLY_WARNING")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("boot warning not unique ({} matches)", sites.len()));
    };
    let (_, end) = image.function_bounds(site).ok_or("boot warning has no bounds")?;
    // The toast call takes toast kind `2` (warning) in w3 shortly before `bl toast`.
    let toast = image
        .calls_in(site, end)
        .into_iter()
        .find_map(|(call_at, target)| {
            let back = call_at.saturating_sub(24).max(site);
            let bytes = image.read(back, call_at - back)?;
            let sets_warning = bytes.chunks_exact(4).enumerate().any(|(i, chunk)| {
                let word = u32::from_le_bytes(chunk.try_into().unwrap());
                matches!(arm64::decode(word, back + i * 4), Ins::Mov { rd: 3, imm: 2 })
            });
            sets_warning.then_some(target)
        })
        .ok_or("toast helper not found")?;

    // Walk callees from `toast` (handling LLVM AArch64 outlined epilogue/tail-call helpers) to
    // find App::defer, which constructs Effect::Defer (discriminant 4 on the stack) and passes it
    // to App::push_effect.
    let code_range = image.code().map(|c| c.base..c.base + c.size);
    let unwrap_tail = |mut target: usize| -> usize {
        for _ in 0..3 {
            let Some(range) = code_range.as_ref().filter(|r| r.contains(&target)) else {
                break;
            };
            if image.function_bounds(target).is_some_and(|(from, _)| from == target) {
                // Still follow a 1-instruction branch island.
                let Some(bytes) = image.read(target, 4) else { break };
                let word = u32::from_le_bytes(bytes.try_into().unwrap());
                if let Ins::B(dest) = arm64::decode(word, target) {
                    target = dest;
                    continue;
                }
                break;
            }
            let len = (range.end - target).min(40);
            let Some(bytes) = image.read(target, len) else { break };
            let mut jumped = None;
            for (i, chunk) in bytes.chunks_exact(4).enumerate() {
                let pc = target + i * 4;
                let word = u32::from_le_bytes(chunk.try_into().unwrap());
                match arm64::decode(word, pc) {
                    Ins::B(dest) => {
                        jumped = Some(dest);
                        break;
                    }
                    Ins::Ret | Ins::Bl(_) | Ins::Blr(_) | Ins::Br(_) => break,
                    _ => {}
                }
            }
            match jumped {
                Some(dest) => target = dest,
                None => break,
            }
        }
        target
    };
    let mut visited = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from([(toast, 0usize)]);
    let mut found: Vec<(usize, usize)> = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 4 || !visited.insert(func) {
            continue;
        }
        let Some((from, to)) = image.function_bounds(func).filter(|&(from, _)| from == func) else {
            continue;
        };
        let Some(bytes) = image.read(from, to - from) else {
            continue;
        };
        let words: Vec<(usize, Ins)> = bytes
            .chunks_exact(4)
            .enumerate()
            .map(|(i, chunk)| {
                let at = from + i * 4;
                (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
            })
            .collect();
        // App::defer writes discriminant 4 into Effect on the stack, sets x1 = sp (+ imm), and
        // calls or tail-branches to App::push_effect.
        let mut matched = false;
        if words.len() <= 16
            && words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { rd: 8, imm: 4 }))
        {
            if let Some(&(_, Ins::B(push_effect))) = words.last() {
                if !(from..to).contains(&push_effect) {
                    found.push((func, unwrap_tail(push_effect)));
                    matched = true;
                }
            }
        }
        if !matched {
            for (i, &(_, ins)) in words.iter().enumerate() {
                if !matches!(ins, Ins::Mov { rd: 8, imm: 4 }) {
                    continue;
                }
                let window = &words[i + 1..words.len().min(i + 7)];
                let passes_sp = window.iter().any(|&(_, w)| {
                    matches!(
                        w,
                        Ins::Add {
                            rd: 1,
                            rn: 31,
                            flags: false,
                            ..
                        }
                    )
                });
                if !passes_sp {
                    continue;
                }
                if let Some(push_effect) = window.iter().find_map(|&(_, w)| match w {
                    Ins::Bl(t) | Ins::B(t) if !(from..to).contains(&t) => Some(unwrap_tail(t)),
                    _ => None,
                }) {
                    found.push((func, push_effect));
                    matched = true;
                    break;
                }
            }
        }
        if matched {
            continue;
        }
        for (_, target) in image.calls_in(from, to) {
            let target = unwrap_tail(target);
            if !(from..to).contains(&target) {
                queue.push_back((target, depth + 1));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let [(defer, push_effect)] = found[..] else {
        return Err(format!("App::push_effect not unique ({} matches)", found.len()));
    };
    Ok([toast, defer, push_effect])
}

pub fn install(image: &Image) -> String {
    let [toast, defer, push_effect] = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("notifications: {err}"),
    };
    TOAST.store(toast, Ordering::Relaxed);
    DEFER.store(defer, Ordering::Relaxed);
    // SAFETY: the target starts App::push_effect(&mut App, Effect), and the detour
    // matches its ABI.
    match unsafe { Hook::install(push_effect, detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("showToast", |args| {
                let text = args[0].as_str().ok_or("expected a string")?;
                show(Box::leak(text.to_owned().into_boxed_str()));
                Ok(Value::Null)
            });
            format!("notifications: hooked at {push_effect:#x}")
        }
        Err(err) => format!("notifications: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_toast_path() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "notifications").addresses("toast_path", found);
        }
    }
}
