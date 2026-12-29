//! Background and on-demand updates for the Windows GUI, reported through window messages.

pub use anchor_core::update::APP;
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATE_STATUS: u32 = WM_APP + 3;
pub const WM_UPDATE_INSTALLED: u32 = WM_APP + 4;

static STATUS: Mutex<Option<String>> = Mutex::new(None);

fn post(hwnd: isize, msg: u32) {
    unsafe {
        PostMessageW(hwnd as HWND, msg, 0, 0);
    }
}

fn report(hwnd: isize, text: String) {
    if let Ok(mut status) = STATUS.lock() {
        *status = Some(text);
    }
    post(hwnd, WM_UPDATE_STATUS);
}

pub fn take_status() -> Option<String> {
    STATUS.lock().ok()?.take()
}

/// Asks the window to exit so the update can finish. Repeated because a message
/// posted while the tray menu is open is not delivered to the app.
fn request_exit(hwnd: isize) {
    loop {
        post(hwnd, WM_UPDATE_INSTALLED);
        std::thread::sleep(Duration::from_secs(5));
    }
}

pub fn start_auto(hwnd: isize) {
    APP.spawn_auto(Some(&["--minimized"]), move |_| request_exit(hwnd));
}

pub fn check_now(hwnd: isize) {
    std::thread::spawn(move || {
        report(hwnd, "Checking for updates...".into());
        match APP.check() {
            Ok(None) => report(hwnd, format!("Anchor {} is up to date", APP.version)),
            Ok(Some(update)) => {
                report(hwnd, format!("Installing {}...", update.version));
                match APP.install(&update, Some(&[])) {
                    Ok(()) => request_exit(hwnd),
                    Err(e) => report(hwnd, format!("Update failed: {e}")),
                }
            }
            Err(e) => report(hwnd, format!("Update check failed: {e}")),
        }
    });
}
