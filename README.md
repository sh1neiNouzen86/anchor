# anchor

One place for your GitHub, GitLab, Codeberg/Forgejo and Gitea accounts, on public or self-hosted instances. You sign in once per forge, and after that git, `gh` and `glab` stay logged in.

anchor comes as a CLI, a terminal UI and a native desktop app. On Windows, the desktop app is built on [`kuro-ui`](https://github.com/sh1neiNouzen86/kuro-ui) (native Direct2D/DirectWrite with Win10 Fluent Acrylic, Reveal Highlight, live theme presets and a notification-area tray icon). On macOS, the desktop app places its panel at the top-left of the usable screen with a menu-bar icon. On Linux, the Omarchy plugin provides the bar panel.

## Why

`gh auth login` creates an **OAuth-app token**. GitHub allows at most 10 of these per user per app, and when an 11th is created it silently revokes the oldest. Every login counts: another machine, a devbox, WSL, a container. Logging in again only restarts the countdown, so `gh` keeps getting logged out somewhere.

anchor owns the credential instead. It signs in with **its own** OAuth client, or uses a long-lived token you paste. It keeps the token in the OS credential store and acts as git's credential helper, so every tool reads from one place.

## Install

```bash
./install.sh               # macOS / Linux: ~/.local/bin/anchor (+ ~/Applications/anchor.app on macOS)
./install.sh --no-gui      # CLI only
```
```powershell
pwsh -File install.ps1     # Windows: %LOCALAPPDATA%\Programs\anchor, user PATH, Start Menu entry
```

Both scripts build a release binary, install it at a fixed path (so git's helper entry never moves) and run `anchor sync`.

Requirements:
- Rust (rustup).
- On macOS, the Xcode command line tools.
- On Linux, the libdbus development files and `pkg-config` (`libdbus-1-dev` on Debian/Ubuntu, `dbus` on Arch), and a Secret Service provider at run time: gnome-keyring, KWallet or KeePassXC.
- On Windows, the native `kuro-ui` GUI uses Direct2D/DirectWrite directly — no Windows SDK shader compiler (`fxc.exe`) is required.

## Omarchy bar interface

The Anchor plugin manages accounts directly in the Omarchy bar: add a token or start OAuth, import credentials, check accounts, change defaults and owner routing, remove accounts, sync tools, and diagnose configuration. Opening the panel only reads local data. OAuth approval requires visiting the displayed forge address; the plugin does not open a browser. Tokens are sent to the Anchor CLI over standard input and stored by Anchor in the credential store.

The repository root is the plugin (`manifest.json`, `Panel.qml`, `i18n/`), so Omarchy installs it like any other shell plugin. `omarchy plugin add` only clones files, and the panel runs the `anchor` CLI, so `setup` builds that:

```bash
omarchy plugin add https://github.com/sh1neiNouzen86/anchor.git --enable
~/.config/omarchy/plugins/io.github.sh1neinouzen86.anchor/setup
```

`setup` installs `dbus`, `pkgconf` and `gnome-keyring` if they are missing, builds the CLI with Rust (`omarchy install dev-env rust` if you have none), installs it to `~/.local/bin/anchor` (already on Omarchy's PATH) and runs `anchor sync`. It builds in `~/.cache/anchor-target`, not in the plugin folder.

```bash
omarchy plugin update io.github.sh1neinouzen86.anchor     # pull new versions
~/.config/omarchy/plugins/io.github.sh1neinouzen86.anchor/setup   # then rebuild the CLI
omarchy plugin remove io.github.sh1neinouzen86.anchor
```

To install the CLI by hand instead of running `setup`:

```bash
cargo install --locked --git https://github.com/sh1neiNouzen86/anchor.git --root ~/.local anchor
anchor sync
```

Without the CLI the panel says "Could not load accounts. Check that Anchor is installed." Select an account to manage it. The list refreshes after each operation.

## Add your accounts

### Sign in (recommended)

| Forge | Flow | OAuth client |
|---|---|---|
| github.com | device code: the browser opens and the code is on your clipboard | pre-registered public client, separate from gh's |
| gitlab.com | device code | pre-registered public client (scopes `read_repository`/`write_repository`, so the account is named `user-<id>`) |
| codeberg.org, gitea.com | browser → approve → back to `127.0.0.1` (PKCE) | pre-registered |
| any Gitea ≥ 1.22 / Forgejo | same | the client every instance ships for git helpers |
| self-hosted GitLab, GitHub Enterprise | same | your own app: `anchor login --host … --client-id …` |

GitHub sign-in requests `repo`, `gist`, `workflow`, `read:org`, and `delete_repo`. The last scope allows deletion of repositories the account is permitted to administer. Existing and imported credentials do not gain new scopes automatically: sign in again or replace the token to grant it. GitHub, organization policies, and other forges may still require additional authorization or restrict operations.

GitLab and Gitea access tokens expire after 1–2 hours. anchor keeps the refresh token in its own credential entry. Whenever git, `anchor check` or `anchor sync` needs an access token that is within 5 minutes of expiring, anchor renews it.

### Import what the computer already has

`anchor import` (TUI: `i`; app: **Import from this computer**) collects the tokens already on the machine:
- **gh**: every account on every host
- **glab** and **tea** configs
- **git's credential helpers**: Git Credential Manager, macOS Keychain, libsecret, cache and others. Each helper is asked non-interactively for the public forges, every host anchor already knows, and any `--host …` you pass
- `~/.git-credentials`
- `GH_TOKEN`, `GITHUB_TOKEN`, `GITLAB_TOKEN`, `GLAB_TOKEN`, `CODEBERG_TOKEN`

Each token is checked with its forge before it is kept. When several tokens belong to one account, anchor keeps the best one (fewest warnings, then no expiry). Accounts whose anchor token still works are left alone. Tokens are never printed. Add `--dry-run` to see what would happen, and `--json` for scripts.

An imported `gho_` token from gh is still a gh OAuth token, so the 10-token limit can still revoke it. `anchor check` keeps warning about it until you sign in with anchor or paste a personal access token.

### Paste a token

`anchor add --forge github --open` opens the forge's token page and reads the token at a hidden prompt. A classic GitHub personal access token can be set to never expire, and it is not an OAuth-app token, so the 10-token limit doesn't apply to it. anchor reads the token back from the credential store after writing it, to prove the store kept it.

## Use

```text
anchor                          terminal UI (same as `anchor tui`)
anchor gui                      desktop app
anchor login --forge github     browser sign-in
anchor add --forge codeberg     paste a token
anchor add --host git.example.com --forge gitea
anchor import [--dry-run]       take over what gh, glab, tea and git already have
anchor ls | check | sync | doctor   (--json for scripts)
anchor default github.com/work  # switch the host default and sync git/forge tools
anchor owners github.com/work acme other-org   # route those owners' repos to that account
anchor rm github.com/old
```

`anchor check` verifies every token against its forge (identity, scopes, expiry). It warns 14 days before a token expires, and whenever a token is a revocable gh OAuth token.

## How git and gh use it

When a host has several accounts, anchor routes each repo by its owner: first the owners listed with `anchor owners`, then the account's own username, then the host's default account. This is why `sync` turns on `credential.<host>.useHttpPath`.

`anchor sync` changes the following:
- **`~/.gitconfig`, for each host:** first an empty `credential.https://<host>.helper` line, which clears Git Credential Manager and gh's helper for that host, then anchor's own `git-credential` helper. The previous values are backed up to `git-helper-backup.txt` in the config directory.
- **gh and glab:** `gh auth login --with-token` and `glab auth login --stdin` for each host's default account. The token goes in on stdin, never on the command line.
- **git's `store`/`erase` requests are ignored**, so a failed push can't delete a token anchor manages. Fix tokens in anchor instead.

## Where things live

| What | Where |
|---|---|
| `accounts.toml`: forge, host, username, default, owners, sign-in kind. **No secrets.** | config dir: `%APPDATA%\anchor`, `~/Library/Application Support/anchor`, `~/.config/anchor` |
| `local.toml`: this machine's last checks and token expiry | next to `accounts.toml` |
| tokens | Windows Credential Manager (`<host>/<user>.rebro`), macOS login Keychain (service `rebro`), Secret Service on Linux |

On Linux the Secret Service is the durable store. The kernel keyring (keyutils) in front of it is only a cache that serves shells without a D-Bus session and is refilled from the Secret Service on demand. An earlier build used the kernel keyring alone, which a reboot clears: tokens stored by that build are gone, and `anchor login` once more puts them in the Secret Service. Saving a token fails with an error when the Secret Service cannot be reached, rather than keeping a token that would disappear.

## When it doesn't work

`anchor doctor` separates the cases that need different fixes:
- `FAIL git helper for <host>`: git still asks another helper (often `gh auth git-credential`, which answers as gh's active account). Run `anchor sync` after the tokens below are in place.
- `FAIL credential store has no token for <account>`: the store answered and holds nothing for that account on this machine (a new machine, the old keyutils-only build after a reboot, or a removed login). Run `anchor login`.
- `FAIL credential store unreachable for <account>`: the store did not answer, so the token may exist. Start or unlock the Secret Service, then retry. This is not "not signed in".
- When a host has several accounts and the repo's owner matches none of them, the helper writes `anchor: no account is mapped to owner "<owner>" ...` to stderr and says which account it used. `anchor owners <account> <owner>` fixes it.

Apps launched from Finder on macOS get a bare `PATH`, so anchor adds the usual Homebrew, MacPorts, Nix, `~/.local/bin` and `~/.cargo/bin` directories itself in order to find gh and glab.

## Several machines

`accounts.toml` holds no secrets, so you can sync it between your machines with any file-sync tool. Tokens never leave a machine's own credential store.
- **Accounts added elsewhere:** an account added on another machine shows up as **"not signed in on this machine yet"**. Sign in once on this machine; after that, each machine refreshes its own token.
- **What checks write:** checks write only `local.toml`, so routine use never touches the shared file, and identical content is never rewritten.
- **Conflicting edits:** if two machines change the list while out of sync, Syncthing-style conflict copies (`accounts.sync-conflict-*.toml`) are merged in on the next start. The merge is a union by account, so nothing is dropped, and the copy is deleted afterwards. An account removed on one side can come back this way; remove it again.

## Design

The UI is designed first in Penpot (file **rebro**), then implemented to match:
- **Windows (Fluent):** Settings-style navigation, cards, ContentDialogs, a MenuFlyout and InfoBars.
- **macOS:** a sidebar, a unified toolbar, an inset grouped list and sheets.
- **GNOME (libadwaita):** a split view, boxed lists and AdwDialog.

The app picks the look from the OS and follows the system's light/dark setting live. To preview the other looks on one machine, set `ANCHOR_STYLE=windows|mac|gnome` and `ANCHOR_THEME=light|dark`. Design exports sit next to screenshots of the running app in [docs/design](docs/design/README.md).

## Releases and Updates

- **Downloads**: [GitHub Releases](https://github.com/sh1neiNouzen86/anchor/releases): Windows MSI and portable ZIP; Linux and macOS CLI/TUI archives.
- **Versioning**: SemVer, sourced from `Cargo.toml`. Release with `.\scripts\bump.ps1 X.Y.Z`, commit, then push the tag `vX.Y.Z`.
- **Signing**: Windows binaries and MSI are Authenticode-signed and timestamped with the self-signed certificate in `packaging/codesign.cer` (SmartScreen may warn). macOS binaries are ad-hoc signed, not notarized. Every release has a signed `SHA256SUMS`.
- **Auto-update**: the Windows GUI and TUI install newer signed releases automatically via [`kuro-update`](https://github.com/sh1neiNouzen86/kuro-update). Control it with `anchor auto-update on|off|status`; update manually with `anchor update`.

## Development

```bash
cargo test --workspace                      # model, routing, credential protocol, TOML, import parsing
bash tests/e2e-credential.sh target/debug/anchor   # macOS Keychain / Linux Secret Service
pwsh -File tests\e2e-credential.ps1         # Windows Credential Manager
```

The end-to-end tests use real git and the real credential store, fully isolated: their own config directory (`ANCHOR_HOME`), their own credential service (`ANCHOR_KEYRING_SERVICE`) and a temporary git config, with gh and glab untouched. CI (`.github/workflows/macos.yml`) runs the unit tests, the macOS end-to-end test and `install.sh` on Apple Silicon, then starts the app.

Existing rebro installations keep using their existing config directory when no Anchor config directory exists. Anchor retains the `rebro` credential-store service name so existing tokens remain accessible. Run `anchor sync` after upgrading to update Git’s helper path.
