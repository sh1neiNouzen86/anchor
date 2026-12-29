# Build anchor (release) and install it to a stable place, so git's credential-helper path never moves.
#   pwsh -File install.ps1
# Installs: %LOCALAPPDATA%\Programs\anchor\{anchor,anchor-gui}.exe, user PATH, Start Menu "anchor".
param([switch]$NoGui)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"   # fresh rustup install, PATH not reloaded yet
}

cargo build --release -p anchor
if ($LASTEXITCODE) { throw "cargo build (cli) failed" }
$guiExe = $null
if (-not $NoGui) {
    # Windows GUI uses native Direct2D/DirectWrite via kuro-ui (no fxc.exe / shader compiler needed).
    cargo build --release -p anchor-gui
    if ($LASTEXITCODE) { throw "cargo build (gui) failed" }
    $guiExe = 'target\release\anchor-gui.exe'
}

$dest = Join-Path $env:LOCALAPPDATA 'Programs\anchor'
New-Item -ItemType Directory -Force $dest | Out-Null
# wait for it to exit: Stop-Process returns before Windows releases the exe's file lock
Get-Process anchor-gui -ErrorAction SilentlyContinue | Stop-Process -Force -PassThru | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
Copy-Item target\release\anchor.exe $dest -Force
if ($guiExe) { Copy-Item $guiExe (Join-Path $dest 'anchor-gui.exe') -Force; "gui: $guiExe" }

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $dest) {
    [Environment]::SetEnvironmentVariable('Path', "$userPath;$dest", 'User')
    "added $dest to your user PATH (new terminals)"
}

if (-not $NoGui) {
    $lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'anchor.lnk'
    $sh = New-Object -ComObject WScript.Shell
    $s = $sh.CreateShortcut($lnk); $s.TargetPath = "$dest\anchor-gui.exe"; $s.WorkingDirectory = $dest
    $s.Description = 'forge accounts: GitHub, GitLab, Codeberg, Gitea'; $s.Save()
    "Start Menu: anchor"
}

# re-point git/gh at the installed binary (no-op when there are no accounts yet)
& "$dest\anchor.exe" sync
"installed to $dest"
