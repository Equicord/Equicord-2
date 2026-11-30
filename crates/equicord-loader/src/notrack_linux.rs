/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::api::settings_model::{self, ANALYTICS};

type Resolve = unsafe extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int;
static RESOLVE: OnceLock<Option<Resolve>> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(false);

#[link(name = "dl")]
extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn resolver() -> Option<Resolve> {
    *RESOLVE.get_or_init(|| unsafe {
        let address = dlsym((-1isize) as *mut c_void, c"getaddrinfo".as_ptr());
        (!address.is_null()).then(|| std::mem::transmute::<*mut c_void, Resolve>(address))
    })
}

fn is_analytics_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let under = |root: &str| host == root || host.strip_suffix(root).is_some_and(|prefix| prefix.ends_with('.'));
    under("sentry.io") || under("vibeyard.tools") || host == "science.discord.com"
}

#[no_mangle]
unsafe extern "C" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> c_int {
    if !node.is_null()
        && ENABLED.load(Ordering::Relaxed)
        && settings_model::get(ANALYTICS.key)
        && is_analytics_host(&CStr::from_ptr(node).to_string_lossy())
    {
        if !result.is_null() {
            *result = std::ptr::null_mut();
        }
        return -2;
    }
    match resolver() {
        Some(resolve) => resolve(node, service, hints, result),
        None => -11,
    }
}

pub fn install() -> String {
    if resolver().is_none() {
        return "notrack: the native DNS resolver is unavailable".to_owned();
    }
    ENABLED.store(true, Ordering::Relaxed);
    "notrack: telemetry DNS block installed (getaddrinfo)".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dedicated_analytics_hosts_are_blocked() {
        for host in [
            "sentry.io",
            "o123.ingest.sentry.io",
            "VIBEYARD.TOOLS.",
            "science.discord.com",
        ] {
            assert!(is_analytics_host(host));
        }
        for host in [
            "discord.com",
            "gateway.discord.gg",
            "notsentry.io",
            "sentry.io.example.org",
        ] {
            assert!(!is_analytics_host(host));
        }
    }

    #[test]
    fn blocked_hosts_return_no_addresses_and_disabled_calls_pass_through() {
        unsafe {
            let mut result = std::ptr::dangling_mut();
            ENABLED.store(true, Ordering::Relaxed);
            assert_eq!(
                getaddrinfo(
                    c"science.discord.com".as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut result
                ),
                -2
            );
            assert!(result.is_null());
            ENABLED.store(false, Ordering::Relaxed);
            assert_eq!(
                getaddrinfo(c"127.0.0.1".as_ptr(), std::ptr::null(), std::ptr::null(), &mut result),
                0
            );
            extern "C" {
                fn freeaddrinfo(result: *mut c_void);
            }
            freeaddrinfo(result);
        }
    }
}
