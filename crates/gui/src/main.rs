#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod kuro_app;
#[cfg(windows)]
mod update;

#[cfg(not(windows))]
mod gpui_app;
#[cfg(not(windows))]
mod theme;

fn main() {
    anchor_core::extend_path();
    #[cfg(windows)]
    kuro_app::run_gui();
    #[cfg(not(windows))]
    gpui_app::run_gui();
}
