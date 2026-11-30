#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub mod recognition;
pub mod settings_model;
