#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod artwork;
mod gate;
#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
mod build_expiry;
#[cfg(windows)]
mod gpui;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod gpui_linux;
mod hook;
mod image;
#[cfg(windows)]
mod krisp;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod main_settings;
#[cfg(windows)]
mod plugins;
#[cfg(windows)]
mod proxy;
#[cfg(windows)]
mod relaunch;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod recognition;
#[cfg(windows)]
mod settings;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod settings_linux;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod notrack_linux;
pub mod settings_model;
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod startup_timings;
mod sys;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::image::Image;

static GATE_STATUS: Mutex<Option<String>> = Mutex::new(None);
#[cfg(windows)]
static DEVTOOLS_STATUS: Mutex<Option<String>> = Mutex::new(None);
#[cfg(windows)]
static SETTINGS_STATUS: Mutex<Option<Result<usize, String>>> = Mutex::new(None);
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
static LINUX_SETTINGS_STATUS: Mutex<Option<Result<(), String>>> = Mutex::new(None);

fn on_attach() {
    let host = Image::host();
    let status =
        host.as_ref().map_or_else(|| "gate: host image not found".to_owned(), gate::open);
    if let Ok(mut slot) = GATE_STATUS.lock() {
        *slot = Some(status);
    }
    #[cfg(windows)]
    {
        let status = host
            .as_ref()
            .map_or_else(|| "devtools: host image not found".to_owned(), plugins::devtools::enable);
        if let Ok(mut slot) = DEVTOOLS_STATUS.lock() {
            *slot = Some(status);
        }
    }
    #[cfg(windows)]
    if let Some(host) = &host {
        // Install the sidebar before Phoenix can open settings.
        if let Ok(mut status) = SETTINGS_STATUS.lock() {
            *status = Some(settings::install(host));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let status = host.as_ref().map_or_else(
            || Err("The host image was not found.".to_owned()),
            settings_linux::install,
        );
        if let Ok(mut slot) = LINUX_SETTINGS_STATUS.lock() {
            *slot = Some(status);
        }
    }
    let preferences = settings_model::init();
    #[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64"))]
    let expiry_status = if preferences.is_ok() && settings_model::get("patchBuildExpiry") {
        host.as_ref().map(build_expiry::disable)
    } else {
        None
    };
    #[cfg(not(all(any(windows, target_os = "linux"), target_arch = "x86_64")))]
    let expiry_status = None;
    std::thread::spawn(move || start(preferences, expiry_status));
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn DllMain(
    _module: *mut std::ffi::c_void,
    reason: u32,
    _reserved: *mut std::ffi::c_void,
) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        on_attach();
    }
    1
}

#[cfg(all(unix, not(target_os = "macos")))]
#[used]
#[link_section = ".init_array"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        #[cfg(target_os = "linux")]
        if !std::env::current_exe().is_ok_and(|path| path.file_name().is_some_and(|name| name == "discord-phoenix")) {
            return;
        }
        on_attach();
    }
    ctor
};

#[cfg(target_os = "macos")]
#[used]
#[link_section = "__DATA,__mod_init_func"]
static CTOR: extern "C" fn() = {
    extern "C" fn ctor() {
        on_attach();
    }
    ctor
};

fn start(preferences: std::io::Result<usize>, expiry_status: Option<String>) {
    log(&format!(
        "loaded into {}",
        std::env::current_exe().map_or_else(|_| "the host".into(), |p| p.display().to_string())
    ));
    log(&format!(
        "Equicord {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    if let Some(status) = GATE_STATUS.lock().ok().and_then(|mut s| s.take()) {
        log(&status);
    }
    #[cfg(windows)]
    if let Some(status) = DEVTOOLS_STATUS.lock().ok().and_then(|mut s| s.take()) {
        log(&status);
    }
    #[cfg(windows)]
    let developer_mode = match SETTINGS_STATUS.lock().ok().and_then(|mut status| status.take()) {
        Some(Ok(developer_mode)) => {
            log("settings: Equicord section installed");
            Some(developer_mode)
        }
        Some(Err(err)) => {
            log(&format!("settings: {err}"));
            None
        }
        None => None,
    };
    match preferences {
        Ok(invalid) => {
            log(&format!(
                "settings: preferences loaded (disableAnalytics={})",
                settings_model::get(settings_model::ANALYTICS.key)
            ));
            if invalid != 0 {
                log(&format!("settings: ignored {invalid} invalid entries without rewriting the file"));
            }
        }
        Err(error) => log(&format!("settings: could not initialize preferences: {error}")),
    }
    log(&hook::self_test());
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(status) = LINUX_SETTINGS_STATUS.lock().ok().and_then(|mut status| status.take()) {
        match status {
            Ok(()) => log("settings: Equicord page installed on Linux"),
            Err(error) => log(&format!("settings: Linux page unavailable: {error}")),
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        log(&notrack_linux::install());
        recognition::start();
    }
    if let Some(status) = expiry_status {
        log(&status);
    }
    #[cfg(windows)]
    log(&krisp::install());
    #[cfg(windows)]
    log(&plugins::notrack::install());
    #[cfg(windows)]
    relaunch::install();
    #[cfg(windows)]
    if let (Some(host), Some(developer_mode)) = (Image::host(), developer_mode) {
        recognition::start();
        if let Err(err) = gpui::prepare(&host, developer_mode) {
            log(&format!("settings: GPUI controls unavailable: {err}"));
        }
    }
}

pub(crate) fn home() -> PathBuf {
    if let Some(dir) = std::env::var_os("EQUICORD_HOME") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        base.join("Equicord")
    }
    #[cfg(unix)]
    {
        if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(data).join("equicord");
        }
        let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
        home.join(".local/share/equicord")
    }
}

pub(crate) fn log(message: &str) {
    let dir = home();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join("equicord.log"))
    {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let line = format!("[loader] {message} (pid {}, unix_ms {timestamp})\n", std::process::id());
        let _ = file.write_all(line.as_bytes());
    }
}
