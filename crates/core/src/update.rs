//! Auto-update description shared by the CLI/TUI and the Windows GUI.

pub use kuro_update::{InstallKind, Update};

pub const APP: kuro_update::App = kuro_update::App {
    name: "anchor",
    repo: "sh1neiNouzen86/anchor",
    version: env!("CARGO_PKG_VERSION"),
    public_key: include_str!("../../../packaging/update.pub"),
    msi_dir: "Anchor\\bin",
    files: if cfg!(windows) {
        &["anchor.exe", "anchor-gui.exe"]
    } else {
        &["anchor"]
    },
    gui: "anchor-gui.exe",
};
