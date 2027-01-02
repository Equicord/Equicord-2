use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::null;
use std::sync::Mutex;

use super::Hwnd;

#[link(name = "user32")]
unsafe extern "system" {
    pub(super) fn GetActiveWindow() -> Hwnd;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    fn InvalidateRect(window: Hwnd, rect: *const c_void, erase: i32) -> i32;
}

// Store only handles seen in GPUI's platform draw. A global stylesheet
// change has to force each window independently, including inactive ones.
static DRAWS: Mutex<Draws> = Mutex::new(Draws(BTreeMap::new()));
struct Draws(BTreeMap<Hwnd, bool>);

impl Draws {
    fn begin(&mut self, hwnd: Hwnd, force: bool, live: impl Fn(Hwnd) -> bool) -> (bool, Vec<Hwnd>) {
        let mut closed = Vec::new();
        if hwnd == 0 {
            return (false, closed);
        }
        let previous = self.0.insert(hwnd, false);
        if self.0.len() > 1 && (force || previous != Some(false)) {
            // Prune on discovery and forced refresh, never per element.
            self.0.retain(|&other, _| {
                if other == hwnd || live(other) {
                    return true;
                }
                closed.push(other);
                false
            });
        }
        (previous == Some(true), closed)
    }

    fn request(&mut self, hwnd: Hwnd) -> bool {
        // A direct wake can arrive before GPUI's first draw. It must
        // invalidate the handle without enrolling it in style refreshes.
        self.0
            .get_mut(&hwnd)
            .is_none_or(|pending| !std::mem::replace(pending, true))
    }

    fn failed(&mut self, hwnd: Hwnd) {
        if let Some(pending) = self.0.get_mut(&hwnd) {
            *pending = false;
        }
    }
}

fn live(hwnd: Hwnd) -> bool {
    let mut process = 0;
    // SAFETY: the OS resolves the handle and writes the current owner. A
    // closed or recycled handle must never repaint another application.
    unsafe { GetWindowThreadProcessId(hwnd as *mut c_void, &mut process) };
    process == std::process::id()
}

fn draws() -> std::sync::MutexGuard<'static, Draws> {
    DRAWS.lock().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn begin_draw(hwnd: Hwnd, force: bool) -> bool {
    let (force, closed) = draws().begin(hwnd, force, live);
    for handle in closed {
        super::surface_refs::forget_window(handle);
    }
    force
}

pub(super) fn redraw_all() {
    let windows: Vec<_> = draws().0.keys().copied().collect();
    for hwnd in windows {
        redraw(hwnd);
    }
}

pub(super) fn redraw(hwnd: Hwnd) -> bool {
    if hwnd == 0 || !live(hwnd) {
        return false;
    }
    if !draws().request(hwnd) {
        return true;
    }
    // SAFETY: null asks Win32 to invalidate the whole Phoenix client area.
    if unsafe { InvalidateRect(hwnd, null(), 0) } != 0 {
        return true;
    }
    draws().failed(hwnd);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_windows_force_each_observed_draw_once_in_either_order() {
        let mut draws = Draws(BTreeMap::new());
        for handle in [10, 20] {
            assert!(!draws.begin(handle, false, |_| true).0);
        }
        for order in [[10, 20], [20, 10]] {
            assert!(draws.request(10));
            assert!(draws.request(20));
            assert!(!draws.request(10));
            for handle in order {
                assert!(draws.begin(handle, false, |_| true).0);
                assert!(!draws.begin(handle, false, |_| true).0);
            }
        }
    }

    #[test]
    fn surface_windows_native_refresh_retires_closed_popouts_without_an_extra_draw() {
        let mut draws = Draws(BTreeMap::new());
        draws.begin(10, false, |_| true);
        draws.begin(20, false, |_| true);
        draws.begin(10, false, |_| panic!("ordinary frames need no handle scan"));
        assert_eq!(draws.begin(10, true, |other| other != 20), (false, vec![20]));
        assert!(!draws.0.contains_key(&20));
    }

    #[test]
    fn surface_windows_retry_failed_requests_and_retire_closed_handles() {
        let mut draws = Draws(BTreeMap::new());
        assert!(draws.request(77));
        assert!(draws.0.is_empty());
        draws.begin(10, false, |_| true);
        draws.begin(20, false, |_| true);
        assert!(draws.request(10));
        draws.failed(10);
        assert!(draws.request(10));
        assert!(draws.request(20));
        assert_eq!(draws.begin(10, false, |handle| handle != 20), (true, vec![20]));
        assert_eq!(draws.0.keys().copied().collect::<Vec<_>>(), vec![10]);
        assert!(!draws.begin(20, false, |_| true).0);
    }
}
