//! Keep a Phoenix window above other applications, on Windows.
//!
//! Phoenix has no chat popout window (see `docs/re/popout-windows-and-forum-navigation.md`). It keeps its own
//! call, stream and soundboard popouts on top with `PopoutWindowState.alwaysOnTop`, which mana-gpui's
//! `native_window.rs` applies as `SetWindowPos(hwnd, HWND_TOPMOST or HWND_NOTOPMOST, 0, 0, 0, 0,
//! SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE)`. This does the same for the account frame that hosts the side
//! chat, so a plugin can offer an always-on-top chat window without a second GPUI window.
//!
//! One plugin owns the pin at a time. The pin is released when that plugin asks, or soon after the plugin
//! stops. A window that was already topmost before the pin, for example through another tool, is left so.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::api::RequestScope;
use crate::plugins::natives;

type Hwnd = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(each: extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
    fn GetClassNameW(window: Hwnd, name: *mut u16, length: i32) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindow(window: Hwnd, relation: u32) -> Hwnd;
    fn GetWindowLongPtrW(window: Hwnd, index: i32) -> isize;
    fn GetWindowRect(window: Hwnd, rect: *mut Rect) -> i32;
    fn GetWindowThreadProcessId(window: Hwnd, process: *mut u32) -> u32;
    fn IsWindow(window: Hwnd) -> i32;
    fn IsWindowVisible(window: Hwnd) -> i32;
    fn SetWindowPos(window: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}

// GPUI registers every window it opens under this class (vendor/gpui, platform/windows/window.rs).
const GPUI_CLASS: &str = "Zed::Window";
const GW_OWNER: u32 = 4;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_CHILD: isize = 0x4000_0000;
const WS_EX_TOPMOST: isize = 0x8;
const WS_EX_TOOLWINDOW: isize = 0x80;
const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;
// SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE like Phoenix, plus SWP_ASYNCWINDOWPOS: the plugin thread must
// never wait on the GPUI thread, which can itself be waiting on a plugin hook.
const SWP_FLAGS: u32 = 0x1 | 0x2 | 0x10 | 0x4000;
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// A top-level window of this process that could be pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Candidate {
    hwnd: usize,
    area: i64,
}

/// The window the user is in wins, so a toggle pressed in a call popout pins that popout. Otherwise the
/// largest GPUI frame, which is the account frame, since Phoenix's popouts are smaller tool-sized windows.
fn choose(candidates: &[Candidate], foreground: usize) -> Option<usize> {
    if foreground != 0 && candidates.iter().any(|c| c.hwnd == foreground) {
        return Some(foreground);
    }
    candidates
        .iter()
        .max_by_key(|c| (c.area, std::cmp::Reverse(c.hwnd)))
        .map(|c| c.hwnd)
}

struct Pin {
    owner: RequestScope,
    /// Zero while the plugin wants a pin but no window qualifies yet, such as during startup.
    hwnd: usize,
    /// Whether the window was topmost before the pin. Such a window is left topmost on release.
    was_topmost: bool,
}

static PIN: Mutex<Option<Pin>> = Mutex::new(None);
static WATCHING: AtomicBool = AtomicBool::new(false);

fn pin_state() -> std::sync::MutexGuard<'static, Option<Pin>> {
    PIN.lock().unwrap_or_else(|error| error.into_inner())
}

fn ours(hwnd: Hwnd) -> bool {
    let mut process = 0;
    // SAFETY: Windows validates the handle and writes the owning process to the local.
    unsafe { IsWindow(hwnd) != 0 && GetWindowThreadProcessId(hwnd, &mut process) != 0 && process == std::process::id() }
}

fn exstyle(hwnd: usize) -> isize {
    // SAFETY: Windows validates the handle and returns zero for a closed one.
    unsafe { GetWindowLongPtrW(hwnd as Hwnd, GWL_EXSTYLE) }
}

fn qualifies(hwnd: Hwnd) -> Option<Candidate> {
    if !ours(hwnd) {
        return None;
    }
    let mut class = [0u16; 64];
    let mut rect = Rect::default();
    // SAFETY: the handle belongs to this process. Both outputs are locals that outlive the calls.
    unsafe {
        if IsWindowVisible(hwnd) == 0
            || !GetWindow(hwnd, GW_OWNER).is_null()
            || GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_CHILD != 0
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW != 0
        {
            return None;
        }
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if length <= 0 || String::from_utf16_lossy(&class[..length as usize]) != GPUI_CLASS {
            return None;
        }
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
    }
    let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
    (area > 0).then_some(Candidate {
        hwnd: hwnd as usize,
        area,
    })
}

fn candidates() -> Vec<Candidate> {
    extern "system" fn each(hwnd: Hwnd, data: isize) -> i32 {
        // SAFETY: `data` is the address of the vector below, alive for the whole EnumWindows call.
        let found = unsafe { &mut *(data as *mut Vec<Candidate>) };
        if let Some(candidate) = qualifies(hwnd) {
            found.push(candidate);
        }
        1
    }
    let mut found = Vec::new();
    // SAFETY: the callback only borrows `found`, which outlives the call.
    unsafe { EnumWindows(each, &mut found as *mut Vec<Candidate> as isize) };
    found
}

fn target() -> Option<usize> {
    // SAFETY: GetForegroundWindow takes no arguments and may return null.
    let foreground = unsafe { GetForegroundWindow() } as usize;
    choose(&candidates(), foreground)
}

fn set_topmost(hwnd: usize, topmost: bool) -> bool {
    let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: the handle was checked to belong to this process. The call is queued asynchronously.
    ours(hwnd as Hwnd) && unsafe { SetWindowPos(hwnd as Hwnd, after as Hwnd, 0, 0, 0, 0, SWP_FLAGS) } != 0
}

fn attach(pin: &mut Pin) {
    let Some(hwnd) = target() else { return };
    pin.hwnd = hwnd;
    pin.was_topmost = exstyle(hwnd) & WS_EX_TOPMOST != 0;
    if !pin.was_topmost && !set_topmost(hwnd, true) {
        crate::log(&format!("window pin: SetWindowPos failed on {hwnd:#x}"));
    }
}

fn release(pin: Pin) {
    if pin.hwnd != 0 && !pin.was_topmost {
        set_topmost(pin.hwnd, false);
    }
}

// Releases the pin of a stopped plugin and follows a window that Phoenix closed and reopened.
fn watch() {
    loop {
        std::thread::sleep(WATCH_INTERVAL);
        let mut state = pin_state();
        let Some(pin) = state.as_mut() else { break };
        if !pin.owner.owner_alive() {
            if let Some(pin) = state.take() {
                release(pin);
            }
            break;
        }
        if pin.hwnd == 0 || !ours(pin.hwnd as Hwnd) {
            pin.hwnd = 0;
            attach(pin);
        }
    }
    WATCHING.store(false, Ordering::Release);
    // A pin made while this thread was leaving still needs a watcher.
    if pin_state().is_some() && !WATCHING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(watch);
    }
}

fn set(enabled: bool, owner: RequestScope) -> Result<Value, String> {
    let mut state = pin_state();
    if let Some(current) = state.as_ref()
        && current.owner.owner_alive()
        && !current.owner.same_owner(&owner)
    {
        return Err("setAlwaysOnTop: another plugin owns the pin".into());
    }
    if let Some(previous) = state.take() {
        release(previous);
    }
    if !enabled {
        return Ok(json!(true));
    }
    let mut pin = Pin {
        owner,
        hwnd: 0,
        was_topmost: false,
    };
    attach(&mut pin);
    *state = Some(pin);
    drop(state);
    if !WATCHING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(watch);
    }
    Ok(json!(true))
}

fn pinned() -> bool {
    pin_state()
        .as_ref()
        .is_some_and(|pin| pin.hwnd != 0 && ours(pin.hwnd as Hwnd) && exstyle(pin.hwnd) & WS_EX_TOPMOST != 0)
}

pub(crate) fn register() {
    natives::register_scoped("setAlwaysOnTop", |args, owner| {
        let Some(enabled) = args.get(0).and_then(Value::as_bool) else {
            return Err("setAlwaysOnTop expects a boolean".into());
        };
        set(enabled, owner)
    });
    natives::register("isAlwaysOnTop", |_| Ok(json!(pinned())));
}

#[cfg(test)]
mod tests {
    use super::{Candidate, choose};

    #[test]
    fn window_pin_prefers_the_foreground_frame_then_the_largest() {
        let frames = [
            Candidate { hwnd: 10, area: 400 },
            Candidate { hwnd: 20, area: 900 },
            Candidate { hwnd: 30, area: 100 },
        ];
        assert_eq!(choose(&frames, 30), Some(30));
        assert_eq!(choose(&frames, 99), Some(20));
        assert_eq!(choose(&frames, 0), Some(20));
        assert_eq!(choose(&[], 30), None);
    }

    #[test]
    fn window_pin_breaks_area_ties_by_the_older_handle() {
        let frames = [Candidate { hwnd: 50, area: 500 }, Candidate { hwnd: 40, area: 500 }];
        assert_eq!(choose(&frames, 0), Some(40));
    }

    #[test]
    fn window_pin_owner_is_one_plugin_lifetime() {
        let first = std::sync::Arc::new(());
        let second = std::sync::Arc::new(());
        let a = crate::api::RequestScope::plugin(&first);
        let b = crate::api::RequestScope::plugin(&second);
        assert!(a.same_owner(&a.clone()));
        assert!(!a.same_owner(&b));
        assert!(!a.same_owner(&crate::api::RequestScope::account()));
        drop(first);
        assert!(!a.owner_alive());
    }
}
