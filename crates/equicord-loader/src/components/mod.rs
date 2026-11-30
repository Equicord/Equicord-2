pub mod artwork;
#[cfg(windows)]
pub mod gpui;
#[cfg(windows)]
pub mod settings;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod settings {
    pub mod tabs {
        pub mod equicord;
        pub mod startup_timings;
    }
}
