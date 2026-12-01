#!/usr/bin/env bash
# Build anchor (release) and install it on macOS (or Linux), at a stable path so git's credential-helper
# entry never moves.
#   ./install.sh            CLI -> ~/.local/bin/anchor, app -> ~/Applications/anchor.app (macOS)
#   ./install.sh --no-gui
# Needs: rustup (https://rustup.rs) and, on macOS, the Xcode command line tools (xcode-select --install).
set -euo pipefail
cd "$(dirname "$0")"
NO_GUI=${1:-}
command -v cargo >/dev/null || { [ -x "$HOME/.cargo/bin/cargo" ] && export PATH="$HOME/.cargo/bin:$PATH"; }
command -v cargo >/dev/null || { echo "cargo missing: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2; exit 1; }

cargo build --release -p anchor
BIN="$HOME/.local/bin"
mkdir -p "$BIN"
install -m 0755 target/release/anchor "$BIN/anchor"
echo "cli: $BIN/anchor"
case ":$PATH:" in *":$BIN:"*) ;; *) echo "add to your shell profile: export PATH=\"$BIN:\$PATH\"";; esac

if [ "$NO_GUI" != --no-gui ]; then
  # GPUI on macOS draws with Metal; gpui-kit's runtime shaders need no full Xcode
  cargo build --release -p anchor-gui
  if [ "$(uname)" = Darwin ]; then
    APP="$HOME/Applications/anchor.app"
    pkill -x anchor-gui 2>/dev/null || true
    mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
    install -m 0755 target/release/anchor-gui "$APP/Contents/MacOS/anchor-gui"
    install -m 0755 target/release/anchor "$APP/Contents/MacOS/anchor"   # the GUI wires git to its sibling CLI
    cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>anchor</string>
  <key>CFBundleDisplayName</key><string>anchor</string>
  <key>CFBundleIdentifier</key><string>dev.anchor.app</string>
  <key>CFBundleExecutable</key><string>anchor-gui</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
    echo "app: $APP (Spotlight: anchor)"
  else
    install -m 0755 target/release/anchor-gui "$BIN/anchor-gui"
    echo "gui: $BIN/anchor-gui"
  fi
fi

# point git/gh at the installed CLI (no-op without accounts)
"$BIN/anchor" sync
echo "installed"
