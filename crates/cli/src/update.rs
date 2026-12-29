//! `update` / `auto-update` commands and the TUI's background updater.

use anchor_core::update::{InstallKind, APP};
use std::sync::mpsc::{channel, Receiver};

/// Handles `anchor update [--check]`; returns the exit code.
pub fn run(check_only: bool) -> i32 {
    let result = APP.check().and_then(|found| match found {
        None => {
            println!("anchor {} is up to date", APP.version);
            Ok(())
        }
        Some(update) if check_only => {
            println!("anchor {} is available", update.version);
            Ok(())
        }
        Some(update) => {
            APP.install(&update, None)?;
            if update.kind == InstallKind::Msi {
                println!("anchor {} installs now that this command exits", update.version);
            } else {
                println!("anchor {} installed", update.version);
            }
            Ok(())
        }
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("update failed: {e}");
            1
        }
    }
}

/// Handles `anchor auto-update [on|off|status]`; returns the exit code.
pub fn auto(state: &str) -> i32 {
    if state != "status" {
        if let Err(e) = APP.set_auto_enabled(state == "on") {
            eprintln!("error: {e}");
            return 1;
        }
    }
    println!(
        "automatic updates: {}",
        if APP.auto_enabled() { "on" } else { "off" }
    );
    0
}

/// Starts automatic updates for a long-running session; yields a status line
/// once an update has been installed.
pub fn spawn_background() -> Receiver<String> {
    let (tx, rx) = channel();
    let msi = APP.install_kind() == InstallKind::Msi;
    APP.spawn_auto(None, move |version| {
        let when = if msi {
            "installs when you quit"
        } else {
            "installed; restart to apply"
        };
        let _ = tx.send(format!("Update {version} {when}"));
    });
    rx
}
