//! Native Windows Direct2D / DirectWrite `kuro-ui` desktop app for Anchor.
//! Win10 Fluent Acrylic NavigationView, Reveal Highlight, live theme switching,
//! system tray integration, background OAuth/sync workers, and signed auto-update.

use crate::update;
use anchor_core::{model::days_until, sync, Account, Forge, LoginPrompt, Store};
use kuro_ui::{
    anim_id, detect_os_accent_color, run, BackdropEffect, ButtonVariant, ChromeStyle, Color,
    FrameInfo, IconKind, KuroApp, NavItem, Rect, TextAlign, TextStyle, Theme, ThemePreset, Tone,
    Ui,
};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HWND, POINT,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos,
    IsWindowVisible, LoadIconW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    ShowWindow, TrackPopupMenu, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR, MF_STRING, SW_HIDE,
    SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_CLOSE, WM_LBUTTONUP,
    WM_RBUTTONUP,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const WM_WORKER_EVENT: u32 = WM_APP + 2;
const WM_SHOW_EXISTING: u32 = WM_APP + 5;
const CF_UNICODETEXT: u32 = 13;

const SINGLETON_MUTEX_NAME: &str = "Local\\Anchor.SingleInstance.Mutex.v1";
const WINDOW_CLASS_NAME: &str = "AnchorKuroWinClass";

const MENU_OPEN: usize = 3001;
const MENU_CHECK: usize = 3002;
const MENU_SYNC: usize = 3003;
const MENU_UPDATE: usize = 3004;
const MENU_AUTO_UPDATE: usize = 3005;
const MENU_AUTOSTART: usize = 3006;
const MENU_EXIT: usize = 3007;

const NAV_ITEMS: &[NavItem<'static>] = &[
    NavItem {
        label: "Accounts",
        icon: IconKind::Shield,
    },
    NavItem {
        label: "Git & tools",
        icon: IconKind::Sliders,
    },
    NavItem {
        label: "Theme & Effects",
        icon: IconKind::Themes,
    },
];

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn cli_exe() -> PathBuf {
    std::env::current_exe()
        .map(|e| e.with_file_name("anchor.exe"))
        .unwrap_or_default()
}

fn open_url(url: &str) {
    if url.is_empty() || std::env::var("ANCHOR_NO_BROWSER").is_ok_and(|v| v == "1") {
        return;
    }
    let _ = webbrowser::open(url);
}

fn copy_to_clipboard(text: &str) {
    let units = wide(text);
    let bytes = units.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), dst, units.len());
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem as HANDLE);
            }
        }
        CloseClipboard();
    }
}

fn read_clipboard() -> Option<String> {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if !handle.is_null() {
            let ptr = GlobalLock(handle as HGLOBAL) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                GlobalUnlock(handle as HGLOBAL);
                Some(text)
            } else {
                None
            }
        } else {
            None
        };
        CloseClipboard();
        result
    }
}

fn add_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        let tip = wide("Anchor — Forge Accounts & Git Credentials");
        let n = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn is_autostart_enabled() -> bool {
    unsafe {
        let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let value_name = wide("Anchor");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut ty = 0u32;
        let mut len = 0u32;
        let ok = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            null(),
            &mut ty,
            null_mut(),
            &mut len,
        ) == 0;
        RegCloseKey(hkey);
        ok
    }
}

fn set_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy();
    unsafe {
        let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let value_name = wide("Anchor");
        let mut hkey: HKEY = null_mut();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey);
        if status != 0 {
            return Err(format!("RegOpenKeyExW failed ({status})"));
        }
        let res = if enabled {
            let data = wide(&format!("\"{exe_str}\" --minimized"));
            let byte_len = (data.len() * 2) as u32;
            let s = RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                byte_len,
            );
            if s == 0 {
                Ok(())
            } else {
                Err(format!("RegSetValueExW failed ({s})"))
            }
        } else {
            let s = RegDeleteValueW(hkey, value_name.as_ptr());
            if s == 0 || s == 2 {
                Ok(())
            } else {
                Err(format!("RegDeleteValueW failed ({s})"))
            }
        };
        RegCloseKey(hkey);
        res
    }
}

/// Strict Win32 kernel-mutex singleton. Guarantees only one real Anchor GUI instance
/// exists per user session with zero ghost/hoax instances or duplicate tray icons.
/// If an instance is already running and this launch is interactive (not `--minimized` /
/// `--background`), wakes and focuses the existing window before exiting immediately.
fn acquire_singleton_or_signal(start_minimized: bool) -> Option<HANDLE> {
    unsafe {
        let name = wide(SINGLETON_MUTEX_NAME);
        let h = CreateMutexW(null(), 1, name.as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            if !start_minimized {
                let cls = wide(WINDOW_CLASS_NAME);
                // Retry briefly in case two launches raced during initial HWND creation.
                for _ in 0..10 {
                    let existing = FindWindowW(cls.as_ptr(), null());
                    if !existing.is_null() {
                        PostMessageW(existing, WM_SHOW_EXISTING, 0, 0);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            return None;
        }
        Some(h)
    }
}

fn forge_short_badge(forge: Forge) -> (&'static str, Color) {
    match forge {
        Forge::GitHub => ("GH", Color::hex(0x6E5494)),
        Forge::GitLab => ("GL", Color::hex(0xFC6D26)),
        Forge::Forgejo => ("CB", Color::hex(0x2185D0)),
        Forge::Gitea => ("GT", Color::hex(0x609926)),
    }
}

fn forge_label(forge: Forge) -> &'static str {
    match forge {
        Forge::GitHub => "GitHub",
        Forge::GitLab => "GitLab",
        Forge::Forgejo => "Codeberg",
        Forge::Gitea => "Gitea / Forgejo",
    }
}

fn status_of(a: &Account) -> (Tone, String) {
    let Some(h) = &a.health else {
        return (Tone::Neutral, "Not checked yet".into());
    };
    if !h.ok {
        let e = h.error.clone().unwrap_or_default();
        return (
            Tone::Danger,
            if e.contains("401") {
                "Sign-in revoked or expired".into()
            } else {
                e.chars().take(80).collect()
            },
        );
    }
    let owners = if a.owners.is_empty() {
        String::new()
    } else {
        format!(
            " · used for {}",
            a.owners
                .iter()
                .map(|o| format!("{o}/*"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    match h.expires.as_deref() {
        Some("never") => (Tone::Success, format!("Signed in · never expires{owners}")),
        Some("auto-renewed") => (
            Tone::Success,
            format!("Signed in · renews automatically{owners}"),
        ),
        Some(d) => match days_until(d) {
            Some(n) if n < 0 => (Tone::Danger, "Token expired".into()),
            Some(n) if n <= 14 => (Tone::Warning, format!("Token expires in {n} days")),
            Some(n) => (
                Tone::Success,
                format!("Signed in · expires in {n} days{owners}"),
            ),
            None => (Tone::Success, format!("Signed in{owners}")),
        },
        None => (Tone::Success, format!("Signed in{owners}")),
    }
}

#[derive(Clone)]
struct Banner {
    tone: Tone,
    title: String,
    detail: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusField {
    None,
    Host,
    Token,
}

#[derive(Clone)]
enum Overlay {
    None,
    Add,
    Token,
    Code {
        forge: Forge,
        code: Option<String>,
        url: String,
    },
    Browser {
        forge: Forge,
        url: Option<String>,
    },
    Remove {
        key: String,
    },
}

enum WorkerEvent {
    CheckDone(Result<Vec<Account>, String>),
    ImportDone(Result<(Vec<Account>, Tone, String, String), String>),
    SyncDone(Result<(Vec<String>, Option<sync::ToolsStatus>), String>),
    HelperOffDone(Result<Option<sync::ToolsStatus>, String>),
    ToolsLoaded(Result<Option<sync::ToolsStatus>, String>),
    TokenAdded(Result<(Vec<Account>, String), String>),
    SignInPrompt(LoginPrompt),
    SignInDone(Result<(Vec<Account>, String), String>),
}

struct AnchorKuroUi {
    hwnd: HWND,
    force_quit: bool,
    start_hidden: bool,
    msg_taskbar_created: u32,
    autostart_on: bool,

    active_tab: usize,
    nav_expanded: bool,
    theme_preset: ThemePreset,
    override_acrylic: Option<bool>,
    override_reveal: Option<bool>,
    sync_os_accent: bool,

    store_path: String,
    accounts: Vec<Account>,
    selected_account: usize,
    scroll_accounts: f32,

    tools: Option<sync::ToolsStatus>,
    tools_requested: bool,

    overlay: Overlay,
    add_forge: Forge,
    host_input: String,
    token_input: String,
    show_token: bool,
    focus: FocusField,

    busy: bool,
    cancel_signin: Option<Arc<AtomicBool>>,
    banner: Option<Banner>,
    status_msg: String,
    auto_update_on: bool,

    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
}

impl AnchorKuroUi {
    fn new(start_hidden: bool) -> Self {
        let (store_path, accounts) = match Store::load() {
            Ok(s) => (s.path.display().to_string(), s.accounts),
            Err(_) => (String::new(), Vec::new()),
        };
        let status_msg = Self::summary_line(&accounts);
        let (tx, rx) = mpsc::channel();
        Self {
            hwnd: null_mut(),
            force_quit: false,
            start_hidden,
            msg_taskbar_created: 0,
            autostart_on: is_autostart_enabled(),
            active_tab: 0,
            nav_expanded: true,
            theme_preset: ThemePreset::Win10FluentDark,
            override_acrylic: None,
            override_reveal: None,
            sync_os_accent: false,
            store_path,
            accounts,
            selected_account: 0,
            scroll_accounts: 0.0,
            tools: None,
            tools_requested: false,
            overlay: Overlay::None,
            add_forge: Forge::GitHub,
            host_input: Forge::GitHub.default_host().to_string(),
            token_input: String::new(),
            show_token: false,
            focus: FocusField::None,
            busy: false,
            cancel_signin: None,
            banner: None,
            status_msg,
            auto_update_on: update::APP.auto_enabled(),
            tx,
            rx,
        }
    }

    fn summary_line(accounts: &[Account]) -> String {
        if accounts.is_empty() {
            "No accounts yet · Add an account or import existing credentials".into()
        } else {
            let bad = accounts
                .iter()
                .filter(|a| a.health.as_ref().is_some_and(|h| !h.ok))
                .count();
            if bad == 0 {
                format!(
                    "{} account{} ready · Windows Credential Manager",
                    accounts.len(),
                    if accounts.len() == 1 { "" } else { "s" }
                )
            } else {
                format!(
                    "{} account{} · {} need{} attention",
                    accounts.len(),
                    if accounts.len() == 1 { "" } else { "s" },
                    bad,
                    if bad == 1 { "s" } else { "" }
                )
            }
        }
    }

    fn notify_hwnd(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_WORKER_EVENT, 0, 0);
            }
        }
    }

    fn reload_accounts(&mut self) {
        if let Ok(s) = Store::load() {
            self.store_path = s.path.display().to_string();
            self.accounts = s.accounts;
        }
        if self.selected_account >= self.accounts.len() {
            self.selected_account = 0;
        }
    }

    fn show_banner(&mut self, tone: Tone, title: impl Into<String>, detail: impl Into<String>) {
        let title = title.into();
        let detail = detail.into();
        self.status_msg = if detail.is_empty() {
            title.clone()
        } else {
            format!("{title} — {detail}")
        };
        self.banner = Some(Banner {
            tone,
            title,
            detail,
        });
    }

    fn resolved_theme(&self) -> Theme {
        let mut t = Theme::resolve(self.theme_preset);
        if let Some(acr) = self.override_acrylic {
            t.effects.backdrop = if acr {
                BackdropEffect::Acrylic
            } else {
                BackdropEffect::Flat
            };
        }
        if let Some(rev) = self.override_reveal {
            t.effects.reveal_highlight = rev;
        }
        if self.sync_os_accent {
            if let Some(acc) = detect_os_accent_color() {
                t = t.with_accent(acc);
            }
        }
        t
    }

    fn set_auto_update(&mut self, on: bool) {
        match update::APP.set_auto_enabled(on) {
            Ok(()) => {
                self.status_msg = format!("Automatic updates {}", if on { "on" } else { "off" });
            }
            Err(e) => self.show_banner(Tone::Danger, "Update setting failed", e.to_string()),
        }
        self.auto_update_on = update::APP.auto_enabled();
    }

    fn toggle_autostart(&mut self, on: bool) {
        match set_autostart(on) {
            Ok(()) => {
                self.autostart_on = is_autostart_enabled();
                self.status_msg = if self.autostart_on {
                    "Start with Windows enabled (background tray)".into()
                } else {
                    "Start with Windows disabled".into()
                };
            }
            Err(e) => {
                self.autostart_on = is_autostart_enabled();
                self.show_banner(Tone::Danger, "Autostart setting failed", e);
            }
        }
    }

    fn spawn_check_all(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = "Checking accounts against forges...".into();
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| {
                Store::load()
                    .map(|mut s| anchor_core::check_all(&mut s))
                    .map_err(|e| format!("{e:#}"))
            })
            .and_then(|r| r);
            let _ = tx.send(WorkerEvent::CheckDone(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_import(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = "Importing credentials from gh, glab, tea, and git...".into();
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| -> Result<_, String> {
                let mut store = Store::load().map_err(|e| format!("{e:#}"))?;
                let outcomes =
                    anchor_core::import::import_all(&mut store, false).map_err(|e| format!("{e:#}"))?;
                let changed = outcomes.iter().any(|o| {
                    matches!(
                        o.result,
                        anchor_core::import::Result_::Added | anchor_core::import::Result_::Updated
                    )
                });
                if changed {
                    if let Ok(fresh) = Store::load() {
                        let _ = sync::sync_all(&fresh, &cli_exe());
                    }
                }
                let added: Vec<String> = outcomes
                    .iter()
                    .filter(|x| {
                        matches!(
                            x.result,
                            anchor_core::import::Result_::Added
                                | anchor_core::import::Result_::Updated
                        )
                    })
                    .filter_map(|x| x.account.clone())
                    .collect();
                let tone = if added.is_empty() {
                    Tone::Accent
                } else {
                    Tone::Success
                };
                let accounts = Store::load().map(|s| s.accounts).unwrap_or_default();
                Ok((
                    accounts,
                    tone,
                    anchor_core::import::summary(&outcomes),
                    added.join(", "),
                ))
            })
            .and_then(|r| r);
            let _ = tx.send(WorkerEvent::ImportDone(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_sync(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = "Syncing git credential helper and forge CLIs...".into();
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| {
                let store = Store::load().ok();
                let steps = store
                    .as_ref()
                    .map(|s| sync::sync_all(s, &cli_exe()))
                    .unwrap_or_default();
                let status = store.as_ref().map(|s| sync::tools_status(s, &cli_exe()));
                let failed: Vec<String> = steps
                    .iter()
                    .filter(|s| !s.ok)
                    .map(|s| format!("{}: {}", s.what, s.detail))
                    .collect();
                (failed, status)
            });
            let _ = tx.send(WorkerEvent::SyncDone(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_load_tools(&mut self) {
        self.tools_requested = true;
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| {
                Store::load().ok().map(|s| sync::tools_status(&s, &cli_exe()))
            });
            let _ = tx.send(WorkerEvent::ToolsLoaded(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_set_helper(&mut self, on: bool) {
        if on {
            self.spawn_sync();
            return;
        }
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = "Disabling Anchor git credential helper...".into();
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| {
                let store = Store::load().ok();
                if let Some(s) = &store {
                    let mut hosts: Vec<&str> = s.accounts.iter().map(|a| a.host.as_str()).collect();
                    hosts.sort();
                    hosts.dedup();
                    for h in hosts {
                        let _ = sync::unset_git_helper(h);
                    }
                }
                store.map(|s| sync::tools_status(&s, &cli_exe()))
            });
            let _ = tx.send(WorkerEvent::HelperOffDone(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_sign_in(&mut self, forge: Forge, host: String) {
        if self.cancel_signin.is_some() {
            return;
        }
        let host = if host.trim().is_empty() {
            forge.default_host().to_string()
        } else {
            host.trim().to_string()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_signin = Some(cancel.clone());
        self.focus = FocusField::None;
        self.overlay = match forge {
            Forge::GitHub | Forge::GitLab => Overlay::Code {
                forge,
                code: None,
                url: String::new(),
            },
            _ => Overlay::Browser { forge, url: None },
        };
        self.status_msg = format!("Signing in to {} ({})...", host, forge_label(forge));
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let txp = tx.clone();
            let prompt = move |p: LoginPrompt| {
                let _ = txp.send(WorkerEvent::SignInPrompt(p));
                Self::notify_hwnd(hwnd);
            };
            let r = anchor_core::guarded(|| {
                anchor_core::login(forge, &host, None, &prompt, &|| {
                    cancel.load(Ordering::Relaxed)
                })
            })
            .map_err(|e| format!("{e:#}"))
            .map(|acct| {
                if let Ok(s) = Store::load() {
                    let _ = sync::sync_all(&s, &cli_exe());
                }
                let accounts = Store::load().map(|s| s.accounts).unwrap_or_default();
                (accounts, acct.username)
            });
            let _ = tx.send(WorkerEvent::SignInDone(r));
            Self::notify_hwnd(hwnd);
        });
    }

    fn spawn_add_token(&mut self) {
        if self.busy {
            return;
        }
        let token = self.token_input.trim().to_string();
        if token.is_empty() {
            self.show_banner(Tone::Warning, "Token required", "Paste a personal access token first");
            return;
        }
        let forge = self.add_forge;
        let host = if self.host_input.trim().is_empty() {
            forge.default_host().to_string()
        } else {
            self.host_input.trim().to_string()
        };
        self.busy = true;
        self.status_msg = format!("Verifying token with {host}...");
        let tx = self.tx.clone();
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let res = anchor_core::catch_panic(|| {
                Store::load()
                    .and_then(|mut s| {
                        let a = anchor_core::add_account(&mut s, forge, &host, &token, None)?;
                        let _ = sync::sync_all(&s, &cli_exe());
                        Ok((s.accounts, a.username))
                    })
                    .map_err(|e| format!("{e:#}"))
            })
            .and_then(|r| r);
            let _ = tx.send(WorkerEvent::TokenAdded(res));
            Self::notify_hwnd(hwnd);
        });
    }

    fn make_default(&mut self, key: String) {
        let r = Store::load().and_then(|mut s| {
            anchor_core::set_default(&mut s, &key)?;
            let steps = sync::sync_all(&s, &cli_exe());
            let failures: Vec<_> = steps
                .iter()
                .filter(|step| !step.ok)
                .map(|step| format!("{}: {}", step.what, step.detail))
                .collect();
            anyhow::ensure!(
                failures.is_empty(),
                "default saved, but switching tools failed: {}",
                failures.join("; ")
            );
            Ok(())
        });
        self.reload_accounts();
        match r {
            Ok(()) => self.show_banner(
                Tone::Success,
                format!("{key} is the default"),
                "git and available forge tools updated",
            ),
            Err(e) => self.show_banner(Tone::Danger, "Switch incomplete", e.to_string()),
        }
    }

    fn remove_account(&mut self, key: String) {
        let r = Store::load().and_then(|mut s| anchor_core::remove_account(&mut s, &key));
        self.overlay = Overlay::None;
        self.reload_accounts();
        match r {
            Ok(()) => self.show_banner(
                Tone::Accent,
                format!("Removed {key}"),
                "its token is deleted from this device",
            ),
            Err(e) => self.show_banner(Tone::Danger, "Not removed", e.to_string()),
        }
    }

    fn cancel_overlay(&mut self) {
        if let Some(c) = &self.cancel_signin {
            c.store(true, Ordering::Relaxed);
            self.status_msg = "Cancelling sign-in...".into();
        } else {
            self.overlay = Overlay::None;
            self.focus = FocusField::None;
        }
    }

    fn drain_worker_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::CheckDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(accts) => {
                            self.accounts = accts;
                            if self.selected_account >= self.accounts.len() {
                                self.selected_account = 0;
                            }
                            let bad = self
                                .accounts
                                .iter()
                                .filter(|a| a.health.as_ref().is_some_and(|h| !h.ok))
                                .count();
                            if bad == 0 {
                                self.show_banner(Tone::Success, "All accounts work", "");
                            } else {
                                self.show_banner(
                                    Tone::Danger,
                                    format!("{bad} account(s) need attention"),
                                    "",
                                );
                            }
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Check failed", e),
                    }
                }
                WorkerEvent::ImportDone(res) => {
                    self.busy = false;
                    match res {
                        Ok((accts, tone, title, detail)) => {
                            self.accounts = accts;
                            if self.selected_account >= self.accounts.len() {
                                self.selected_account = 0;
                            }
                            self.show_banner(tone, title, detail);
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Import failed", e),
                    }
                }
                WorkerEvent::SyncDone(res) => {
                    self.busy = false;
                    match res {
                        Ok((failed, status)) => {
                            self.tools = status;
                            if failed.is_empty() {
                                self.show_banner(
                                    Tone::Success,
                                    "In sync",
                                    "git and forge CLIs use your accounts",
                                );
                            } else {
                                self.show_banner(
                                    Tone::Danger,
                                    "Sync failed",
                                    failed.join(" · "),
                                );
                            }
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Sync failed", e),
                    }
                }
                WorkerEvent::HelperOffDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(status) => {
                            self.tools = status;
                            self.show_banner(
                                Tone::Accent,
                                "Credential helper off",
                                "git uses its own helper again",
                            );
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Failed", e),
                    }
                }
                WorkerEvent::ToolsLoaded(res) => {
                    if let Ok(status) = res {
                        self.tools = status;
                    }
                }
                WorkerEvent::TokenAdded(res) => {
                    self.busy = false;
                    match res {
                        Ok((accts, user)) => {
                            self.accounts = accts;
                            self.token_input.clear();
                            self.overlay = Overlay::None;
                            self.focus = FocusField::None;
                            self.show_banner(
                                Tone::Success,
                                format!("Signed in as {user}"),
                                "git and gh use it now",
                            );
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Token not added", e),
                    }
                }
                WorkerEvent::SignInPrompt(prompt) => match prompt {
                    LoginPrompt::DeviceCode {
                        user_code,
                        url,
                        url_with_code,
                    } => {
                        copy_to_clipboard(&user_code);
                        open_url(url_with_code.as_deref().unwrap_or(&url));
                        if let Overlay::Code {
                            code, url: u, ..
                        } = &mut self.overlay
                        {
                            *code = Some(user_code);
                            *u = url;
                        }
                    }
                    LoginPrompt::Browser { url } => {
                        open_url(&url);
                        if let Overlay::Browser { url: u, .. } = &mut self.overlay {
                            *u = Some(url);
                        }
                    }
                },
                WorkerEvent::SignInDone(res) => {
                    self.cancel_signin = None;
                    self.overlay = Overlay::None;
                    self.focus = FocusField::None;
                    match res {
                        Ok((accts, user)) => {
                            self.accounts = accts;
                            self.show_banner(
                                Tone::Success,
                                format!("Signed in as {user}"),
                                "git and gh use it now",
                            );
                        }
                        Err(e) if e == "cancelled" => {
                            self.status_msg = "Sign-in cancelled".into();
                        }
                        Err(e) => self.show_banner(Tone::Danger, "Sign-in failed", e),
                    }
                }
            }
        }
    }

    fn show_tray_menu(&mut self, hwnd: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            AppendMenuW(menu, MF_STRING, MENU_OPEN, wide("Open Anchor").as_ptr());
            AppendMenuW(menu, MF_STRING, MENU_CHECK, wide("Check All Accounts").as_ptr());
            AppendMenuW(menu, MF_STRING, MENU_SYNC, wide("Sync Git & CLI Tools").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_UPDATE,
                wide(concat!("Check for Updates (v", env!("CARGO_PKG_VERSION"), ")")).as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING | if self.auto_update_on { MF_CHECKED } else { 0 },
                MENU_AUTO_UPDATE,
                wide("Automatic Updates").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING | if self.autostart_on { MF_CHECKED } else { 0 },
                MENU_AUTOSTART,
                wide("Start with Windows (Background)").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, MENU_EXIT, wide("Quit Anchor").as_ptr());

            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | 0x0100,
                pt.x,
                pt.y,
                0,
                hwnd,
                null(),
            ) as usize;
            DestroyMenu(menu);

            match cmd {
                MENU_OPEN => {
                    ShowWindow(hwnd, SW_SHOW);
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                MENU_CHECK => self.spawn_check_all(),
                MENU_SYNC => self.spawn_sync(),
                MENU_UPDATE => update::check_now(hwnd as isize),
                MENU_AUTO_UPDATE => self.set_auto_update(!self.auto_update_on),
                MENU_AUTOSTART => self.toggle_autostart(!self.autostart_on),
                MENU_EXIT => {
                    self.force_quit = true;
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------ widgets

    fn draw_text_field(
        ui: &mut Ui<'_>,
        r: Rect,
        value: &mut String,
        placeholder: &str,
        focused: bool,
        masked: bool,
    ) -> bool {
        let c = ui.theme.colors;
        let hov = ui.is_hovered(r);
        let down = hov && ui.input.mouse_down;

        let bg = if focused {
            c.bg_canvas
        } else if hov {
            c.bg_hover
        } else {
            c.bg_subtle
        };
        ui.canvas.fill_rounded_rect(r, ui.theme.radius.sm, bg);
        ui.canvas.stroke_rounded_rect(
            r,
            ui.theme.radius.sm,
            1.0,
            if focused { c.accent } else { c.border_strong },
        );
        if focused {
            ui.canvas.fill_rect(
                Rect::new(r.x + 1.0, r.bottom() - 2.0, (r.w - 2.0).max(0.0), 2.0),
                c.accent,
            );
        }
        ui.apply_reveal(r, ui.theme.radius.sm, hov, down);

        let clear_w = if !value.is_empty() { 28.0 } else { 0.0 };
        let text_r = Rect::new(r.x + 10.0, r.y, (r.w - 18.0 - clear_w).max(0.0), r.h);

        if value.is_empty() {
            let ph = if focused {
                format!("| {placeholder}")
            } else {
                placeholder.to_string()
            };
            ui.canvas.draw_text(
                &ph,
                text_r,
                TextStyle::BodySingleLine,
                TextAlign::Left,
                true,
                c.text_muted,
            );
        } else {
            let visible = if masked {
                "•".repeat(value.chars().count().min(36))
            } else {
                value.clone()
            };
            let shown = if focused {
                format!("{visible}|")
            } else {
                visible
            };
            ui.canvas.draw_text(
                &shown,
                text_r,
                if masked {
                    TextStyle::Mono
                } else {
                    TextStyle::BodySingleLine
                },
                TextAlign::Left,
                true,
                c.text_primary,
            );
        }

        if !value.is_empty() {
            let clr_r = Rect::new(r.right() - clear_w, r.y, clear_w, r.h);
            let chov = ui.is_hovered(clr_r);
            ui.canvas.draw_icon(
                IconKind::Close,
                clr_r,
                if chov { c.text_primary } else { c.text_muted },
            );
            if ui.clicked(clr_r) {
                value.clear();
                return true;
            }
        }
        ui.clicked(r)
    }

    fn render_banner(&mut self, ui: &mut Ui<'_>, area: Rect) -> Rect {
        let Some(b) = self.banner.clone() else {
            return area;
        };
        let (bar_r, rest) = area.split_top(44.0, 10.0);
        let c = ui.theme.colors;
        let tone_col = ui.tone_color(b.tone);
        ui.canvas
            .fill_rounded_rect(bar_r, ui.theme.radius.md, tone_col.with_alpha(0.14));
        ui.canvas
            .stroke_rounded_rect(bar_r, ui.theme.radius.md, 1.0, tone_col.with_alpha(0.55));
        ui.canvas
            .fill_circle(bar_r.x + 16.0, bar_r.y + bar_r.h * 0.5, 4.5, tone_col);

        let text = if b.detail.is_empty() {
            b.title
        } else {
            format!("{}  ·  {}", b.title, b.detail)
        };
        let (txt_r, close_r) =
            Rect::new(bar_r.x + 30.0, bar_r.y, (bar_r.w - 34.0).max(0.0), bar_r.h)
                .split_right(32.0, 4.0);
        ui.canvas.draw_text(
            &text,
            txt_r,
            TextStyle::BodyStrong,
            TextAlign::Left,
            true,
            c.text_primary,
        );
        let hov = ui.is_hovered(close_r);
        ui.canvas.draw_icon(
            IconKind::Close,
            close_r,
            if hov { c.text_primary } else { c.text_secondary },
        );
        if ui.clicked(close_r) {
            self.banner = None;
        }
        rest
    }

    // ------------------------------------------------------------------ pages

    fn render_accounts(&mut self, ui: &mut Ui<'_>, area: Rect, info: &FrameInfo, slide_y: f32) {
        let c = ui.theme.colors;
        let lay = ui.theme.layout;
        let area = Rect::new(area.x, area.y + slide_y, area.w, area.h);

        let (main_pane, insp) = if info.viewport.w >= 900.0 && !self.accounts.is_empty() {
            area.split_right(lay.inspector_width + 44.0, 0.0)
        } else {
            (area, Rect::default())
        };

        let (hdr, body_raw) = main_pane.split_top(lay.header_height + 4.0, 0.0);
        ui.hairline_h(hdr.x, hdr.right(), hdr.bottom() - 0.5);

        let h_in = hdr.inset_xy(20.0, 10.0);
        let is_fluent = lay.chrome == ChromeStyle::FluentNavView;
        let (title_col, btn_col) = h_in.split_right(320.0, 12.0);
        let (t1, t2) = title_col.split_top(if is_fluent { 30.0 } else { 24.0 }, 2.0);
        ui.canvas.draw_text(
            "Accounts",
            t1,
            if is_fluent {
                TextStyle::Hero
            } else {
                TextStyle::Title
            },
            TextAlign::Left,
            true,
            c.text_primary,
        );
        let sub = if self.busy {
            "Working...".to_string()
        } else {
            format!(
                "{} account{} · GitHub, GitLab, Codeberg, Gitea",
                self.accounts.len(),
                if self.accounts.len() == 1 { "" } else { "s" }
            )
        };
        ui.canvas
            .draw_text(&sub, t2, TextStyle::Caption, TextAlign::Left, true, c.text_muted);

        // Header actions: Check, Import, Add account
        let by = btn_col.y + (btn_col.h - 32.0) * 0.5;
        let add_r = Rect::new(btn_col.right() - 114.0, by, 114.0, 32.0);
        let imp_r = Rect::new(add_r.x - 86.0, by, 78.0, 32.0);
        let chk_r = Rect::new(imp_r.x - 82.0, by, 74.0, 32.0);
        if ui.button(chk_r, "Check", ButtonVariant::Secondary) {
            self.spawn_check_all();
        }
        if ui.button(imp_r, "Import", ButtonVariant::Secondary) {
            self.spawn_import();
        }
        if ui.button(add_r, "+ Add account", ButtonVariant::Primary) {
            self.host_input = self.add_forge.default_host().to_string();
            self.overlay = Overlay::Add;
            self.focus = FocusField::Host;
        }

        let body_pad = body_raw.inset_xy(20.0, 14.0);
        let list_area = self.render_banner(ui, body_pad);

        if self.accounts.is_empty() {
            // Centered empty state card
            let card_w = 380.0_f32.min(list_area.w);
            let card_h = 210.0;
            let card = Rect::new(
                list_area.x + (list_area.w - card_w) * 0.5,
                list_area.y + (list_area.h - card_h) * 0.42,
                card_w,
                card_h,
            );
            if ui.theme.effects.depth_shadows {
                ui.canvas
                    .draw_soft_shadow(card, ui.theme.radius.lg, ui.theme.is_dark);
            }
            ui.canvas
                .fill_rounded_rect(card, ui.theme.radius.lg, c.bg_surface);
            ui.canvas
                .stroke_rounded_rect(card, ui.theme.radius.lg, 1.0, c.border);

            let ci = card.inset(24.0);
            ui.canvas.draw_text(
                "No accounts yet",
                Rect::new(ci.x, ci.y + 8.0, ci.w, 28.0),
                TextStyle::Title,
                TextAlign::Center,
                true,
                c.text_primary,
            );
            ui.canvas.draw_text(
                "Sign in once per forge so git, gh, and glab stay authenticated.",
                Rect::new(ci.x, ci.y + 42.0, ci.w, 38.0),
                TextStyle::Body,
                TextAlign::Center,
                false,
                c.text_secondary,
            );
            let b1 = Rect::new(ci.x + (ci.w - 168.0) * 0.5, ci.y + 96.0, 168.0, 34.0);
            if ui.button(b1, "Add account", ButtonVariant::Primary) {
                self.host_input = self.add_forge.default_host().to_string();
                self.overlay = Overlay::Add;
                self.focus = FocusField::Host;
            }
            let b2 = Rect::new(ci.x + (ci.w - 220.0) * 0.5, ci.y + 138.0, 220.0, 30.0);
            if ui.button(b2, "Import from this computer", ButtonVariant::Ghost) {
                self.spawn_import();
            }
            return;
        }

        // Scrollable account cards
        let card_h = 84.0;
        let gap = 10.0;
        let total_h = self.accounts.len() as f32 * (card_h + gap);
        let scroll = ui.apply_scroll(
            anim_id("anchor_acct_scroll"),
            list_area,
            &mut self.scroll_accounts,
            total_h,
        );

        ui.canvas.push_clip(list_area);
        let mut cy = list_area.y - scroll;
        let accounts_snapshot = self.accounts.clone();
        for (idx, acct) in accounts_snapshot.iter().enumerate() {
            let r = Rect::new(list_area.x, cy, (list_area.w - 10.0).max(0.0), card_h);
            if r.bottom() >= list_area.y && r.y <= list_area.bottom() {
                let sel = self.selected_account == idx;
                let hov = ui.is_hovered(r);
                let down = hov && ui.input.mouse_down;

                if ui.theme.effects.depth_shadows && (sel || hov) {
                    ui.canvas
                        .draw_soft_shadow(r, ui.theme.radius.md, ui.theme.is_dark);
                }
                let bg = if sel {
                    c.bg_active.with_alpha(0.72)
                } else if hov {
                    c.bg_hover.with_alpha(0.55)
                } else {
                    c.bg_surface
                };
                ui.canvas.fill_rounded_rect(r, ui.theme.radius.md, bg);
                ui.canvas.stroke_rounded_rect(
                    r,
                    ui.theme.radius.md,
                    if sel { 1.5 } else { 1.0 },
                    if sel { c.accent } else { c.border },
                );
                if sel {
                    ui.canvas.fill_rounded_rect(
                        Rect::new(r.x + 1.0, r.y + 12.0, 3.0, r.h - 24.0),
                        1.5,
                        c.accent,
                    );
                }
                ui.apply_reveal(r, ui.theme.radius.md, hov, down);

                let inner = r.inset_xy(14.0, 12.0);
                let (badge_txt, badge_col) = forge_short_badge(acct.forge);
                let badge = Rect::new(inner.x, inner.y + 4.0, 34.0, 34.0);
                ui.canvas
                    .fill_rounded_rect(badge, ui.theme.radius.md, badge_col.with_alpha(0.22));
                ui.canvas.stroke_rounded_rect(
                    badge,
                    ui.theme.radius.md,
                    1.0,
                    badge_col.with_alpha(0.65),
                );
                ui.canvas.draw_text(
                    badge_txt,
                    badge,
                    TextStyle::BodyStrong,
                    TextAlign::Center,
                    true,
                    badge_col.lighten(0.25),
                );

                let tx = badge.right() + 12.0;
                let tw = (inner.right() - tx).max(0.0);
                let (top_r, rest) = Rect::new(tx, inner.y, tw, inner.h).split_top(20.0, 2.0);
                let (mid_r, bot_r) = rest.split_top(17.0, 4.0);

                ui.canvas.draw_text(
                    &acct.username,
                    Rect::new(top_r.x, top_r.y, (top_r.w - 72.0).max(0.0), top_r.h),
                    TextStyle::BodyStrong,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                if acct.default {
                    let pill = Rect::new(top_r.right() - 62.0, top_r.y + 1.0, 62.0, 18.0);
                    ui.canvas
                        .fill_rounded_rect(pill, ui.theme.radius.pill, c.accent.with_alpha(0.22));
                    ui.canvas.draw_text(
                        "Default",
                        pill,
                        TextStyle::Caption,
                        TextAlign::Center,
                        true,
                        c.accent_secondary,
                    );
                }

                ui.canvas.draw_text(
                    &format!("{} · {}", acct.host, forge_label(acct.forge)),
                    mid_r,
                    TextStyle::Caption,
                    TextAlign::Left,
                    true,
                    c.text_secondary,
                );

                let (tone, detail) = status_of(acct);
                ui.canvas
                    .fill_circle(bot_r.x + 4.0, bot_r.y + bot_r.h * 0.5, 3.5, ui.tone_color(tone));
                ui.canvas.draw_text(
                    &detail,
                    Rect::new(bot_r.x + 14.0, bot_r.y, (bot_r.w - 14.0).max(0.0), bot_r.h),
                    TextStyle::Caption,
                    TextAlign::Left,
                    true,
                    c.text_muted,
                );

                if ui.clicked(r) {
                    self.selected_account = idx;
                }
            }
            cy += card_h + gap;
        }
        ui.canvas.pop_clip();

        // Right account inspector pane
        if insp.w > 1.0 {
            ui.canvas.fill_rect(insp, c.bg_surface);
            ui.hairline_v(insp.x + 0.5, insp.y, insp.bottom());
            if let Some(acct) = self.accounts.get(self.selected_account).cloned() {
                let mut y = insp.y + 16.0;
                ui.pane_label(
                    Rect::new(insp.x + 14.0, y, insp.w - 28.0, 18.0),
                    "SELECTED ACCOUNT",
                );
                y += 22.0;
                ui.canvas.draw_text(
                    &acct.username,
                    Rect::new(insp.x + 14.0, y, insp.w - 28.0, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                y += 26.0;
                ui.canvas.draw_text(
                    &acct.host,
                    Rect::new(insp.x + 14.0, y, insp.w - 28.0, 18.0),
                    TextStyle::Mono,
                    TextAlign::Left,
                    true,
                    c.text_muted,
                );
                y += 26.0;
                ui.hairline_h(insp.x, insp.right(), y);

                let auth_kind = if acct.is_oauth() {
                    "OAuth sign-in"
                } else {
                    "Personal token"
                };
                let expires = acct
                    .health
                    .as_ref()
                    .and_then(|h| h.expires.as_deref())
                    .unwrap_or("—");
                let owners = if acct.owners.is_empty() {
                    "Host default".to_string()
                } else {
                    acct.owners.join(", ")
                };

                for (k, v) in [
                    ("Forge", forge_label(acct.forge)),
                    ("Git user", acct.git_username()),
                    ("Auth", auth_kind),
                    ("Expires", expires),
                    ("Routing", owners.as_str()),
                ] {
                    ui.prop_kv_row(Rect::new(insp.x, y, insp.w, 34.0), k, v);
                    y += 34.0;
                }

                if let Some(h) = &acct.health {
                    if let Some(err) = &h.error {
                        y += 8.0;
                        ui.canvas.draw_text(
                            err,
                            Rect::new(insp.x + 14.0, y, insp.w - 28.0, 44.0),
                            TextStyle::Caption,
                            TextAlign::Left,
                            false,
                            c.danger,
                        );
                        y += 46.0;
                    } else if !h.warnings.is_empty() {
                        y += 8.0;
                        ui.canvas.draw_text(
                            &h.warnings.join(" · "),
                            Rect::new(insp.x + 14.0, y, insp.w - 28.0, 44.0),
                            TextStyle::Caption,
                            TextAlign::Left,
                            false,
                            c.warning,
                        );
                        y += 46.0;
                    }
                }

                y += 14.0;
                ui.pane_label(Rect::new(insp.x + 14.0, y, insp.w - 28.0, 18.0), "ACTIONS");
                y += 24.0;
                let bw = insp.w - 28.0;
                if !acct.default {
                    if ui.button(
                        Rect::new(insp.x + 14.0, y, bw, 32.0),
                        "Make default for host",
                        ButtonVariant::Primary,
                    ) {
                        self.make_default(acct.key());
                    }
                    y += 40.0;
                }
                if ui.button(
                    Rect::new(insp.x + 14.0, y, bw, 32.0),
                    "Sign in again",
                    ButtonVariant::Secondary,
                ) {
                    self.spawn_sign_in(acct.forge, acct.host.clone());
                }
                y += 40.0;
                if ui.button(
                    Rect::new(insp.x + 14.0, y, bw, 32.0),
                    "Copy username",
                    ButtonVariant::Secondary,
                ) {
                    copy_to_clipboard(acct.git_username());
                    self.show_banner(Tone::Accent, format!("Copied {}", acct.git_username()), "");
                }
                y += 40.0;
                if ui.button(
                    Rect::new(insp.x + 14.0, y, bw, 32.0),
                    &format!("Open on {}", acct.host),
                    ButtonVariant::Secondary,
                ) {
                    open_url(&format!("https://{}/{}", acct.host, acct.username));
                }
                y += 46.0;
                if ui.button(
                    Rect::new(insp.x + 14.0, y, bw, 32.0),
                    "Remove account",
                    ButtonVariant::Danger,
                ) {
                    self.overlay = Overlay::Remove { key: acct.key() };
                }
            }
        }
    }

    fn render_tools(&mut self, ui: &mut Ui<'_>, area: Rect, slide_y: f32) {
        if !self.tools_requested {
            self.spawn_load_tools();
        }
        let c = ui.theme.colors;
        let lay = ui.theme.layout;
        let area = Rect::new(area.x, area.y + slide_y, area.w, area.h);

        let (hdr, body_raw) = area.split_top(lay.header_height + 4.0, 0.0);
        ui.hairline_h(hdr.x, hdr.right(), hdr.bottom() - 0.5);
        let h_in = hdr.inset_xy(20.0, 10.0);
        let is_fluent = lay.chrome == ChromeStyle::FluentNavView;
        let (title_col, btn_col) = h_in.split_right(220.0, 12.0);
        let (t1, t2) = title_col.split_top(if is_fluent { 30.0 } else { 24.0 }, 2.0);
        ui.canvas.draw_text(
            "Git & tools",
            t1,
            if is_fluent {
                TextStyle::Hero
            } else {
                TextStyle::Title
            },
            TextAlign::Left,
            true,
            c.text_primary,
        );
        ui.canvas.draw_text(
            "Wire git credential helper, gh, and glab to Anchor",
            t2,
            TextStyle::Caption,
            TextAlign::Left,
            true,
            c.text_muted,
        );

        let by = btn_col.y + (btn_col.h - 32.0) * 0.5;
        let sync_r = Rect::new(btn_col.right() - 104.0, by, 104.0, 32.0);
        let ref_r = Rect::new(sync_r.x - 92.0, by, 84.0, 32.0);
        if ui.button(ref_r, "Refresh", ButtonVariant::Secondary) {
            self.spawn_load_tools();
        }
        if ui.button(sync_r, "Sync now", ButtonVariant::Primary) {
            self.spawn_sync();
        }

        let body_pad = body_raw.inset_xy(20.0, 14.0);
        let content = self.render_banner(ui, body_pad);
        let card_w = content.w.min(760.0);
        let mut y = content.y;

        let Some(st) = self.tools.clone() else {
            ui.canvas.draw_text(
                "Checking git, gh, and glab configuration...",
                Rect::new(content.x, y + 12.0, card_w, 28.0),
                TextStyle::Body,
                TextAlign::Left,
                true,
                c.text_secondary,
            );
            return;
        };

        // Git credential helper card
        let mut helper_on = !st.helper.is_empty() && st.helper.iter().all(|(_, on)| *on);
        let hosts = if st.helper.is_empty() {
            "No accounts yet".to_string()
        } else {
            st.helper
                .iter()
                .map(|(h, _)| h.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let card1 = Rect::new(content.x, y, card_w, 60.0);
        ui.canvas
            .fill_rounded_rect(card1, ui.theme.radius.md, c.bg_surface);
        ui.canvas
            .stroke_rounded_rect(card1, ui.theme.radius.md, 1.0, c.border);
        if ui.prop_toggle_row(card1, "Git credential helper", &hosts, &mut helper_on) {
            self.spawn_set_helper(helper_on);
        }
        y += 70.0;

        // gh CLI row
        let gh_card = Rect::new(content.x, y, card_w, 64.0);
        ui.canvas
            .fill_rounded_rect(gh_card, ui.theme.radius.md, c.bg_surface);
        ui.canvas
            .stroke_rounded_rect(gh_card, ui.theme.radius.md, 1.0, c.border);
        let gi = gh_card.inset_xy(14.0, 10.0);
        let (gl, gr) = gi.split_right(210.0, 12.0);
        let (gt1, gt2) = gl.split_top(20.0, 2.0);
        ui.canvas.draw_text("GitHub CLI (gh)", gt1, TextStyle::BodyStrong, TextAlign::Left, true, c.text_primary);
        ui.canvas.draw_text("Uses your default github.com account", gt2, TextStyle::Caption, TextAlign::Left, true, c.text_muted);
        match &st.gh {
            None => {
                if ui.button(Rect::new(gr.right() - 96.0, gr.y + 6.0, 96.0, 30.0), "Get gh", ButtonVariant::Secondary) {
                    open_url("https://cli.github.com/");
                }
            }
            Some(None) => {
                ui.canvas.draw_text("Not signed in · Sync now", gr, TextStyle::Caption, TextAlign::Right, true, c.warning);
            }
            Some(Some(u)) => {
                ui.canvas.draw_text(&format!("In sync · {u}"), gr, TextStyle::BodyStrong, TextAlign::Right, true, c.success);
            }
        }
        y += 74.0;

        // glab CLI row
        let glab_card = Rect::new(content.x, y, card_w, 64.0);
        ui.canvas
            .fill_rounded_rect(glab_card, ui.theme.radius.md, c.bg_surface);
        ui.canvas
            .stroke_rounded_rect(glab_card, ui.theme.radius.md, 1.0, c.border);
        let li = glab_card.inset_xy(14.0, 10.0);
        let (ll, lr) = li.split_right(210.0, 12.0);
        let (lt1, lt2) = ll.split_top(20.0, 2.0);
        ui.canvas.draw_text("GitLab CLI (glab)", lt1, TextStyle::BodyStrong, TextAlign::Left, true, c.text_primary);
        ui.canvas.draw_text("Uses your default GitLab PAT", lt2, TextStyle::Caption, TextAlign::Left, true, c.text_muted);
        if st.glab_installed {
            ui.canvas.draw_text("Installed", lr, TextStyle::Body, TextAlign::Right, true, c.text_secondary);
        } else if ui.button(Rect::new(lr.right() - 96.0, lr.y + 6.0, 96.0, 30.0), "Get glab", ButtonVariant::Secondary) {
            open_url("https://gitlab.com/gitlab-org/cli");
        }
        y += 74.0;

        // Storage & config details card
        let info_card = Rect::new(content.x, y, card_w, 72.0);
        ui.canvas
            .fill_rounded_rect(info_card, ui.theme.radius.md, c.bg_surface);
        ui.canvas
            .stroke_rounded_rect(info_card, ui.theme.radius.md, 1.0, c.border);
        ui.prop_kv_row(
            Rect::new(info_card.x, info_card.y, info_card.w, 36.0),
            "Credential storage",
            "Windows Credential Manager",
        );
        ui.prop_kv_row(
            Rect::new(info_card.x, info_card.y + 36.0, info_card.w, 36.0),
            "Accounts config",
            &self.store_path,
        );
    }

    fn render_themes(&mut self, ui: &mut Ui<'_>, area: Rect, info: &FrameInfo, slide_y: f32) {
        let c = ui.theme.colors;
        let lay = ui.theme.layout;
        let area = Rect::new(area.x, area.y + slide_y, area.w, area.h);

        let (main_pane, insp) = if info.viewport.w >= 880.0 {
            area.split_right(lay.inspector_width + 32.0, 0.0)
        } else {
            (area, Rect::default())
        };

        let (hdr, body) = main_pane.split_top(lay.header_height + 4.0, 0.0);
        ui.hairline_h(hdr.x, hdr.right(), hdr.bottom() - 0.5);
        let h_in = hdr.inset_xy(20.0, 10.0);
        let is_fluent = lay.chrome == ChromeStyle::FluentNavView;
        let (t1, t2) = h_in.split_top(if is_fluent { 30.0 } else { 24.0 }, 2.0);
        ui.canvas.draw_text(
            "Theme & Effects",
            t1,
            if is_fluent {
                TextStyle::Hero
            } else {
                TextStyle::Title
            },
            TextAlign::Left,
            true,
            c.text_primary,
        );
        ui.canvas.draw_text(
            "kuro-ui Direct2D adaptive shell · Win10 Acrylic, Reveal Highlight, and Motion",
            t2,
            TextStyle::Caption,
            TextAlign::Left,
            true,
            c.text_muted,
        );

        let grid = body.inset_xy(20.0, 16.0);
        let cols = if grid.w >= 540.0 { 2 } else { 1 };
        let gap = 12.0;
        let cw = (grid.w - gap * (cols - 1) as f32) / cols as f32;
        let ch = 92.0;

        for (idx, preset) in ThemePreset::ALL.iter().copied().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let rect = Rect::new(
                grid.x + col as f32 * (cw + gap),
                grid.y + row as f32 * (ch + gap),
                cw,
                ch,
            );
            let p = Theme::resolve(preset);
            let sel = self.theme_preset == preset;
            let hov = ui.is_hovered(rect);
            let down = hov && ui.input.mouse_down;

            if ui.theme.effects.depth_shadows && (sel || hov) {
                ui.canvas
                    .draw_soft_shadow(rect, ui.theme.radius.md, ui.theme.is_dark);
            }
            ui.canvas
                .fill_rounded_rect(rect, ui.theme.radius.md, p.colors.bg_surface);
            ui.canvas.stroke_rounded_rect(
                rect,
                ui.theme.radius.md,
                if sel { 2.0 } else { 1.0 },
                if sel { c.accent } else { p.colors.border_strong },
            );
            ui.apply_reveal(rect, ui.theme.radius.md, hov, down);

            let inner = rect.inset_xy(12.0, 10.0);
            let (thumb, text_col) = inner.split_left(58.0, 12.0);
            ui.canvas.fill_rounded_rect(thumb, 2.0, p.colors.bg_canvas);
            ui.canvas
                .stroke_rounded_rect(thumb, 2.0, 1.0, p.colors.border_strong);
            match p.layout.chrome {
                ChromeStyle::FluentNavView => {
                    let rail = Rect::new(thumb.x + 1.0, thumb.y + 1.0, 16.0, thumb.h - 2.0);
                    ui.canvas.fill_rect(rail, p.colors.bg_sidebar);
                    ui.canvas.fill_rect(
                        Rect::new(rail.x + 2.0, rail.y + 16.0, 2.0, 10.0),
                        p.colors.accent,
                    );
                }
                ChromeStyle::TopTabStrip => {
                    let bar = Rect::new(thumb.x + 1.0, thumb.y + 1.0, thumb.w - 2.0, 11.0);
                    ui.canvas.fill_rect(bar, p.colors.bg_sidebar);
                    ui.canvas.fill_rect(
                        Rect::new(bar.x + 10.0, bar.bottom() - 2.0, 14.0, 2.0),
                        p.colors.accent,
                    );
                }
            }
            let (top, rest) = text_col.split_top(20.0, 2.0);
            let (sub, sw_row) = rest.split_top(18.0, 8.0);
            ui.canvas.draw_text(
                preset.label(),
                top,
                TextStyle::BodyStrong,
                TextAlign::Left,
                true,
                p.colors.text_primary,
            );
            ui.canvas.draw_text(
                preset.subtitle(),
                sub,
                TextStyle::Caption,
                TextAlign::Left,
                true,
                p.colors.text_muted,
            );

            let mut sx = sw_row.x;
            for col in [
                p.colors.bg_canvas,
                p.colors.bg_sidebar,
                p.colors.border_strong,
                p.colors.text_primary,
                p.colors.accent,
            ] {
                let sr = Rect::new(sx, sw_row.y, 16.0, 14.0);
                ui.canvas.fill_rounded_rect(sr, 2.0, col);
                sx += 20.0;
            }
            if ui.clicked(rect) {
                self.theme_preset = preset;
                self.override_acrylic = None;
                self.override_reveal = None;
                self.status_msg = format!("Theme -> {}", preset.label());
            }
        }

        if insp.w > 1.0 {
            ui.canvas.fill_rect(insp, c.bg_surface);
            ui.hairline_v(insp.x + 0.5, insp.y, insp.bottom());
            let mut y = insp.y + 14.0;
            ui.pane_label(Rect::new(insp.x + 14.0, y, insp.w - 28.0, 20.0), "LIVE EFFECTS");
            y += 26.0;

            let mut acrylic_on = ui.theme.effects.backdrop == BackdropEffect::Acrylic;
            if ui.prop_toggle_row(
                Rect::new(insp.x, y, insp.w, 46.0),
                "Win10 Acrylic",
                "DWM blur + micro-noise",
                &mut acrylic_on,
            ) {
                self.override_acrylic = Some(acrylic_on);
            }
            y += 46.0;
            let mut reveal_on = ui.theme.effects.reveal_highlight;
            if ui.prop_toggle_row(
                Rect::new(insp.x, y, insp.w, 46.0),
                "Reveal Highlight",
                "Cursor radial light",
                &mut reveal_on,
            ) {
                self.override_reveal = Some(reveal_on);
            }
            y += 46.0;
            ui.prop_toggle_row(
                Rect::new(insp.x, y, insp.w, 46.0),
                "Sync Windows Accent",
                "Use DWM AccentColor",
                &mut self.sync_os_accent,
            );
            y += 52.0;

            ui.pane_label(
                Rect::new(insp.x + 14.0, y, insp.w - 28.0, 20.0),
                concat!("BACKGROUND & UPDATES · v", env!("CARGO_PKG_VERSION")),
            );
            y += 24.0;
            let mut autostart = self.autostart_on;
            if ui.prop_toggle_row(
                Rect::new(insp.x, y, insp.w, 46.0),
                "Start with Windows",
                "Run silently in tray on login",
                &mut autostart,
            ) {
                self.toggle_autostart(autostart);
            }
            y += 46.0;
            let mut auto_on = self.auto_update_on;
            if ui.prop_toggle_row(
                Rect::new(insp.x, y, insp.w, 46.0),
                "Automatic Updates",
                "Signed GitHub releases",
                &mut auto_on,
            ) {
                self.set_auto_update(auto_on);
            }
            y += 54.0;
            if ui.button(
                Rect::new(insp.x + 14.0, y, insp.w - 28.0, 32.0),
                "Check for Updates",
                ButtonVariant::Secondary,
            ) {
                update::check_now(self.hwnd as isize);
            }
            y += 42.0;
            if ui.button(
                Rect::new(insp.x + 14.0, y, insp.w - 28.0, 30.0),
                "Open GitHub Repository",
                ButtonVariant::Ghost,
            ) {
                open_url("https://github.com/sh1neiNouzen86/anchor");
            }
        }
    }

    // ------------------------------------------------------------------ modal overlays

    fn render_overlay(&mut self, ui: &mut Ui<'_>, bounds: Rect) {
        let overlay = self.overlay.clone();
        if matches!(overlay, Overlay::None) {
            return;
        }
        let c = ui.theme.colors;

        // Dimmed modal scrim
        ui.canvas.fill_rect(
            bounds,
            Color::rgba(0, 0, 0, if ui.theme.is_dark { 148 } else { 96 }),
        );

        let (dlg_w, dlg_h) = match &overlay {
            Overlay::Add => (480.0, 344.0),
            Overlay::Token => (480.0, 318.0),
            Overlay::Code { .. } => (460.0, 240.0),
            Overlay::Browser { .. } => (440.0, 192.0),
            Overlay::Remove { .. } => (420.0, 176.0),
            Overlay::None => return,
        };
        let dlg = Rect::new(
            bounds.x + (bounds.w - dlg_w) * 0.5,
            bounds.y + (bounds.h - dlg_h) * 0.48,
            dlg_w,
            dlg_h,
        );

        ui.canvas
            .draw_soft_shadow(dlg, ui.theme.radius.lg, ui.theme.is_dark);
        ui.canvas
            .fill_rounded_rect(dlg, ui.theme.radius.lg, c.bg_surface);
        ui.canvas
            .stroke_rounded_rect(dlg, ui.theme.radius.lg, 1.0, c.border_strong);

        let inner = dlg.inset(22.0);
        let footer_h = 34.0;
        let footer = Rect::new(inner.x, inner.bottom() - footer_h, inner.w, footer_h);

        match overlay {
            Overlay::None => {}
            Overlay::Add => {
                ui.canvas.draw_text(
                    "Add account",
                    Rect::new(inner.x, inner.y, inner.w, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                let forges = [
                    Forge::GitHub,
                    Forge::GitLab,
                    Forge::Forgejo,
                    Forge::Gitea,
                ];
                let tile_gap = 8.0;
                let tile_w = (inner.w - tile_gap) * 0.5;
                let tile_h = 52.0;
                let grid_y = inner.y + 38.0;
                for (i, f) in forges.iter().copied().enumerate() {
                    let tx = inner.x + (i % 2) as f32 * (tile_w + tile_gap);
                    let ty = grid_y + (i / 2) as f32 * (tile_h + tile_gap);
                    let tr = Rect::new(tx, ty, tile_w, tile_h);
                    let sel = self.add_forge == f;
                    let hov = ui.is_hovered(tr);
                    let down = hov && ui.input.mouse_down;
                    let bg = if sel {
                        c.bg_active
                    } else if hov {
                        c.bg_hover
                    } else {
                        c.bg_subtle
                    };
                    ui.canvas.fill_rounded_rect(tr, ui.theme.radius.md, bg);
                    ui.canvas.stroke_rounded_rect(
                        tr,
                        ui.theme.radius.md,
                        if sel { 2.0 } else { 1.0 },
                        if sel { c.accent } else { c.border },
                    );
                    ui.apply_reveal(tr, ui.theme.radius.md, hov, down);

                    let (btxt, bcol) = forge_short_badge(f);
                    let br = Rect::new(tr.x + 12.0, tr.y + 12.0, 28.0, 28.0);
                    ui.canvas
                        .fill_rounded_rect(br, ui.theme.radius.sm, bcol.with_alpha(0.24));
                    ui.canvas.draw_text(
                        btxt,
                        br,
                        TextStyle::Caption,
                        TextAlign::Center,
                        true,
                        bcol.lighten(0.25),
                    );
                    ui.canvas.draw_text(
                        forge_label(f),
                        Rect::new(br.right() + 10.0, tr.y, tr.right() - br.right() - 16.0, tr.h),
                        if sel {
                            TextStyle::BodyStrong
                        } else {
                            TextStyle::Body
                        },
                        TextAlign::Left,
                        true,
                        c.text_primary,
                    );
                    if ui.clicked(tr) {
                        self.add_forge = f;
                        self.host_input = f.default_host().to_string();
                    }
                }

                let host_lbl_y = grid_y + tile_h * 2.0 + tile_gap + 14.0;
                ui.canvas.draw_text(
                    "Host",
                    Rect::new(inner.x, host_lbl_y, inner.w, 18.0),
                    TextStyle::Caption,
                    TextAlign::Left,
                    true,
                    c.text_secondary,
                );
                let host_r = Rect::new(inner.x, host_lbl_y + 22.0, inner.w, 34.0);
                if Self::draw_text_field(
                    ui,
                    host_r,
                    &mut self.host_input,
                    self.add_forge.default_host(),
                    self.focus == FocusField::Host,
                    false,
                ) {
                    self.focus = FocusField::Host;
                }

                let alt_y = host_r.bottom() + 10.0;
                if ui.button(
                    Rect::new(inner.x, alt_y, 134.0, 28.0),
                    "Use a token instead",
                    ButtonVariant::Ghost,
                ) {
                    self.overlay = Overlay::Token;
                    self.focus = FocusField::Token;
                }
                if ui.button(
                    Rect::new(inner.x + 142.0, alt_y, 178.0, 28.0),
                    "Import from this computer",
                    ButtonVariant::Ghost,
                ) {
                    self.overlay = Overlay::None;
                    self.focus = FocusField::None;
                    self.spawn_import();
                }

                let cancel_r = Rect::new(footer.right() - 92.0, footer.y, 92.0, footer.h);
                let signin_r = Rect::new(cancel_r.x - 118.0, footer.y, 110.0, footer.h);
                if ui.button(signin_r, "Sign in", ButtonVariant::Primary) {
                    let host = self.host_input.clone();
                    self.spawn_sign_in(self.add_forge, host);
                }
                if ui.button(cancel_r, "Cancel", ButtonVariant::Secondary) {
                    self.cancel_overlay();
                }
            }
            Overlay::Token => {
                ui.canvas.draw_text(
                    &format!("Use a token · {}", forge_label(self.add_forge)),
                    Rect::new(inner.x, inner.y, inner.w, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                let y1 = inner.y + 40.0;
                ui.canvas.draw_text(
                    "Host",
                    Rect::new(inner.x, y1, inner.w, 18.0),
                    TextStyle::Caption,
                    TextAlign::Left,
                    true,
                    c.text_secondary,
                );
                let host_r = Rect::new(inner.x, y1 + 22.0, inner.w, 34.0);
                if Self::draw_text_field(
                    ui,
                    host_r,
                    &mut self.host_input,
                    self.add_forge.default_host(),
                    self.focus == FocusField::Host,
                    false,
                ) {
                    self.focus = FocusField::Host;
                }

                let y2 = host_r.bottom() + 14.0;
                ui.canvas.draw_text(
                    "Personal access token (Ctrl+V to paste)",
                    Rect::new(inner.x, y2, inner.w - 70.0, 18.0),
                    TextStyle::Caption,
                    TextAlign::Left,
                    true,
                    c.text_secondary,
                );
                if ui.button(
                    Rect::new(inner.right() - 64.0, y2 - 2.0, 64.0, 22.0),
                    if self.show_token { "Hide" } else { "Show" },
                    ButtonVariant::Ghost,
                ) {
                    self.show_token = !self.show_token;
                }
                let tok_r = Rect::new(inner.x, y2 + 22.0, inner.w, 34.0);
                if Self::draw_text_field(
                    ui,
                    tok_r,
                    &mut self.token_input,
                    "Paste token here",
                    self.focus == FocusField::Token,
                    !self.show_token,
                ) {
                    self.focus = FocusField::Token;
                }

                let host_for_url = if self.host_input.trim().is_empty() {
                    self.add_forge.default_host().to_string()
                } else {
                    self.host_input.trim().to_string()
                };
                if ui.button(
                    Rect::new(inner.x, tok_r.bottom() + 12.0, 220.0, 28.0),
                    &format!("Create token on {host_for_url}"),
                    ButtonVariant::Ghost,
                ) {
                    open_url(&self.add_forge.token_url(&host_for_url));
                }

                let cancel_r = Rect::new(footer.right() - 92.0, footer.y, 92.0, footer.h);
                let add_r = Rect::new(cancel_r.x - 102.0, footer.y, 94.0, footer.h);
                let back_r = Rect::new(footer.x, footer.y, 82.0, footer.h);
                if ui.button(back_r, "Back", ButtonVariant::Ghost) {
                    self.overlay = Overlay::Add;
                    self.focus = FocusField::Host;
                }
                if ui.button(add_r, "Add token", ButtonVariant::Primary) {
                    self.spawn_add_token();
                }
                if ui.button(cancel_r, "Cancel", ButtonVariant::Secondary) {
                    self.cancel_overlay();
                }
            }
            Overlay::Code { forge, code, url } => {
                ui.canvas.draw_text(
                    &format!("Sign in to {}", forge_label(forge)),
                    Rect::new(inner.x, inner.y, inner.w, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                match &code {
                    Some(code_str) => {
                        let code_box = Rect::new(inner.x, inner.y + 42.0, inner.w, 54.0);
                        ui.canvas
                            .fill_rounded_rect(code_box, ui.theme.radius.md, c.bg_canvas);
                        ui.canvas
                            .stroke_rounded_rect(code_box, ui.theme.radius.md, 1.0, c.accent);
                        ui.canvas.draw_text(
                            code_str,
                            code_box,
                            TextStyle::Hero,
                            TextAlign::Center,
                            true,
                            c.text_primary,
                        );
                        ui.canvas.draw_text(
                            &format!(
                                "Code copied to clipboard · waiting for approval at {}",
                                url.trim_start_matches("https://")
                            ),
                            Rect::new(inner.x, code_box.bottom() + 14.0, inner.w, 24.0),
                            TextStyle::Caption,
                            TextAlign::Left,
                            true,
                            c.success,
                        );
                    }
                    None => {
                        ui.canvas.draw_text(
                            &format!("Contacting {}...", forge_label(forge)),
                            Rect::new(inner.x, inner.y + 56.0, inner.w, 28.0),
                            TextStyle::Body,
                            TextAlign::Left,
                            true,
                            c.text_secondary,
                        );
                    }
                }
                let cancel_r = Rect::new(footer.right() - 92.0, footer.y, 92.0, footer.h);
                let open_r = Rect::new(cancel_r.x - 134.0, footer.y, 126.0, footer.h);
                if ui.button(
                    open_r,
                    if forge == Forge::GitHub {
                        "Open GitHub"
                    } else {
                        "Open GitLab"
                    },
                    ButtonVariant::Primary,
                ) {
                    open_url(&url);
                }
                if let Some(code_str) = code {
                    if ui.button(
                        Rect::new(footer.x, footer.y, 102.0, footer.h),
                        "Copy code",
                        ButtonVariant::Secondary,
                    ) {
                        copy_to_clipboard(&code_str);
                    }
                }
                if ui.button(cancel_r, "Cancel", ButtonVariant::Secondary) {
                    self.cancel_overlay();
                }
            }
            Overlay::Browser { forge, url } => {
                ui.canvas.draw_text(
                    &format!("Sign in to {}", forge_label(forge)),
                    Rect::new(inner.x, inner.y, inner.w, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                ui.canvas.draw_text(
                    "Approve Anchor in your browser. This dialog closes automatically once approved.",
                    Rect::new(inner.x, inner.y + 44.0, inner.w, 44.0),
                    TextStyle::Body,
                    TextAlign::Left,
                    false,
                    c.text_secondary,
                );
                let cancel_r = Rect::new(footer.right() - 92.0, footer.y, 92.0, footer.h);
                let open_r = Rect::new(cancel_r.x - 156.0, footer.y, 148.0, footer.h);
                if ui.button(open_r, "Open browser again", ButtonVariant::Primary) {
                    if let Some(u) = &url {
                        open_url(u);
                    }
                }
                if ui.button(cancel_r, "Cancel", ButtonVariant::Secondary) {
                    self.cancel_overlay();
                }
            }
            Overlay::Remove { key } => {
                ui.canvas.draw_text(
                    &format!("Remove {key}?"),
                    Rect::new(inner.x, inner.y, inner.w, 26.0),
                    TextStyle::Title,
                    TextAlign::Left,
                    true,
                    c.text_primary,
                );
                ui.canvas.draw_text(
                    "Its token will be deleted from Windows Credential Manager on this device.",
                    Rect::new(inner.x, inner.y + 40.0, inner.w, 40.0),
                    TextStyle::Body,
                    TextAlign::Left,
                    false,
                    c.text_secondary,
                );
                let cancel_r = Rect::new(footer.right() - 92.0, footer.y, 92.0, footer.h);
                let rm_r = Rect::new(cancel_r.x - 110.0, footer.y, 102.0, footer.h);
                if ui.button(rm_r, "Remove", ButtonVariant::Danger) {
                    self.remove_account(key);
                }
                if ui.button(cancel_r, "Cancel", ButtonVariant::Secondary) {
                    self.cancel_overlay();
                }
            }
        }
    }
}

impl KuroApp for AnchorKuroUi {
    fn title(&self) -> &str {
        "Anchor — Forge Account Manager"
    }

    fn window_class(&self) -> &str {
        WINDOW_CLASS_NAME
    }

    fn initial_size(&self) -> (u32, u32) {
        (1080, 680)
    }

    fn start_hidden(&self) -> bool {
        self.start_hidden
    }

    fn theme_preset(&self) -> ThemePreset {
        self.theme_preset
    }

    fn custom_theme(&self) -> Option<Theme> {
        Some(self.resolved_theme())
    }

    fn on_init(&mut self, hwnd: isize) {
        let h = hwnd as HWND;
        self.hwnd = h;
        unsafe {
            self.msg_taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        }
        add_tray_icon(h);
        update::start_auto(hwnd);
    }

    fn on_close_request(&mut self, hwnd: isize) -> bool {
        if self.force_quit {
            true
        } else {
            unsafe {
                ShowWindow(hwnd as HWND, SW_HIDE);
            }
            false
        }
    }

    fn on_destroy(&mut self, hwnd: isize) {
        remove_tray_icon(hwnd as HWND);
    }

    fn on_native_msg(
        &mut self,
        hwnd: isize,
        msg: u32,
        _wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        let h = hwnd as HWND;
        if self.msg_taskbar_created != 0 && msg == self.msg_taskbar_created {
            add_tray_icon(h);
            return Some(0);
        }
        match msg {
            WM_WORKER_EVENT => {
                self.drain_worker_events();
                Some(0)
            }
            WM_SHOW_EXISTING => {
                unsafe {
                    ShowWindow(h, SW_SHOW);
                    ShowWindow(h, SW_RESTORE);
                    SetForegroundWindow(h);
                }
                Some(0)
            }
            update::WM_UPDATE_STATUS => {
                if let Some(text) = update::take_status() {
                    self.status_msg = text;
                }
                Some(0)
            }
            update::WM_UPDATE_INSTALLED => {
                if !self.force_quit {
                    self.force_quit = true;
                    unsafe {
                        PostMessageW(h, WM_CLOSE, 0, 0);
                    }
                }
                Some(0)
            }
            WM_TRAYICON => {
                let ev = (lparam & 0xFFFF) as u32;
                if ev == WM_RBUTTONUP {
                    self.show_tray_menu(h);
                } else if ev == WM_LBUTTONUP {
                    unsafe {
                        if IsWindowVisible(h) != 0 {
                            ShowWindow(h, SW_HIDE);
                        } else {
                            ShowWindow(h, SW_SHOW);
                            ShowWindow(h, SW_RESTORE);
                            SetForegroundWindow(h);
                        }
                    }
                }
                Some(0)
            }
            _ => None,
        }
    }

    fn on_key_down(&mut self, vk: u32, ctrl: bool) {
        // Escape closes active overlay
        if vk == 0x1B && !matches!(self.overlay, Overlay::None) {
            self.cancel_overlay();
            return;
        }
        // Tab switches between Host and Token in Token dialog
        if vk == 0x09 && matches!(self.overlay, Overlay::Token) {
            self.focus = if self.focus == FocusField::Host {
                FocusField::Token
            } else {
                FocusField::Host
            };
            return;
        }
        // Enter submits active dialog
        if vk == 0x0D {
            match self.overlay.clone() {
                Overlay::Add => {
                    let host = self.host_input.clone();
                    self.spawn_sign_in(self.add_forge, host);
                    return;
                }
                Overlay::Token => {
                    self.spawn_add_token();
                    return;
                }
                Overlay::Remove { key } => {
                    self.remove_account(key);
                    return;
                }
                _ => {}
            }
        }
        // Backspace / Ctrl+V / Ctrl+U when editing a text input
        if self.focus != FocusField::None {
            if vk == 0x08 {
                match self.focus {
                    FocusField::Host => {
                        self.host_input.pop();
                    }
                    FocusField::Token => {
                        self.token_input.pop();
                    }
                    FocusField::None => {}
                }
                return;
            }
            if ctrl && vk == 0x56 {
                // Ctrl+V paste
                if let Some(clip) = read_clipboard() {
                    let clean: String = clip.chars().filter(|ch| !ch.is_control()).collect();
                    match self.focus {
                        FocusField::Host => {
                            self.host_input.push_str(&clean);
                            self.host_input.truncate(128);
                        }
                        FocusField::Token => {
                            self.token_input.push_str(&clean);
                            self.token_input.truncate(512);
                        }
                        FocusField::None => {}
                    }
                }
                return;
            }
            if ctrl && vk == 0x55 {
                match self.focus {
                    FocusField::Host => self.host_input.clear(),
                    FocusField::Token => self.token_input.clear(),
                    FocusField::None => {}
                }
                return;
            }
            return;
        }

        if ctrl {
            match vk {
                0x31 => self.active_tab = 0,
                0x32 => self.active_tab = 1,
                0x33 => self.active_tab = 2,
                0x42 => self.nav_expanded = !self.nav_expanded,
                0x4E => {
                    self.host_input = self.add_forge.default_host().to_string();
                    self.overlay = Overlay::Add;
                    self.focus = FocusField::Host;
                }
                0x52 => {
                    if self.active_tab == 1 {
                        self.spawn_sync();
                    } else {
                        self.spawn_check_all();
                    }
                }
                0x54 => {
                    self.theme_preset = self.theme_preset.next();
                    self.override_acrylic = None;
                    self.override_reveal = None;
                    self.status_msg = format!("Theme -> {}", self.theme_preset.label());
                }
                _ => {}
            }
        }
    }

    fn on_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        match self.focus {
            FocusField::Host if self.host_input.len() < 128 => self.host_input.push(ch),
            FocusField::Token if self.token_input.len() < 512 => self.token_input.push(ch),
            _ => {}
        }
    }

    fn render(&mut self, ui: &mut Ui<'_>, info: &FrameInfo) {
        self.drain_worker_events();

        let has_overlay = !matches!(self.overlay, Overlay::None);
        let saved_input = ui.input;
        if has_overlay {
            // Keep titlebar caption buttons interactive while suppressing page clicks behind modal.
            let in_titlebar = saved_input.mouse_inside
                && saved_input.mouse_y >= 0.0
                && saved_input.mouse_y < ui.theme.layout.titlebar_height;
            if !in_titlebar {
                ui.input.mouse_inside = false;
                ui.input.mouse_down = false;
                ui.input.mouse_just_pressed = false;
                ui.input.mouse_just_released = false;
                ui.input.wheel_delta = 0.0;
            }
        }

        let shell = ui.app_shell(
            info.viewport,
            "Anchor",
            NAV_ITEMS,
            &mut self.active_tab,
            &mut self.nav_expanded,
            self.theme_preset.label(),
            info.breakpoint,
            info.is_maximized,
            info.is_focused,
        );

        if shell.theme_cycled {
            self.theme_preset = self.theme_preset.next();
            self.override_acrylic = None;
            self.override_reveal = None;
            self.status_msg = format!("Theme -> {}", self.theme_preset.label());
        }

        let slide_y = ui.page_entrance_offset();
        ui.canvas.push_clip(shell.content);
        match self.active_tab {
            0 => self.render_accounts(ui, shell.content, info, slide_y),
            1 => self.render_tools(ui, shell.content, slide_y),
            _ => self.render_themes(ui, shell.content, info, slide_y),
        }
        ui.canvas.pop_clip();

        let right_status = format!(
            "{} · {}",
            if self.busy { "Working" } else { "Ready" },
            self.theme_preset.label()
        );
        let status_tone = if self.busy {
            Tone::Warning
        } else if self
            .accounts
            .iter()
            .any(|a| a.health.as_ref().is_some_and(|h| !h.ok))
        {
            Tone::Danger
        } else if !self.accounts.is_empty() {
            Tone::Success
        } else {
            Tone::Neutral
        };
        ui.status_bar(shell.status_bar, &self.status_msg, &right_status, status_tone);

        if has_overlay {
            ui.input = saved_input;
            let overlay_bounds = Rect::new(
                info.viewport.x,
                info.viewport.y + ui.theme.layout.titlebar_height,
                info.viewport.w,
                (info.viewport.h - ui.theme.layout.titlebar_height).max(0.0),
            );
            ui.canvas.push_clip(overlay_bounds);
            self.render_overlay(ui, overlay_bounds);
            ui.canvas.pop_clip();
        }
    }
}

pub fn run_gui() {
    let start_minimized = std::env::args()
        .skip(1)
        .any(|a| a == "--minimized" || a == "--background" || a == "-m");

    let Some(singleton_mutex) = acquire_singleton_or_signal(start_minimized) else {
        return;
    };

    let _ = run(AnchorKuroUi::new(start_minimized));

    unsafe {
        CloseHandle(singleton_mutex);
    }
}
