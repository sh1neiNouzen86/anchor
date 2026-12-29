<#
.SYNOPSIS
    Tests and builds the Windows release: EXEs, MSI and portable ZIP in dist\. -Sign needs ANCHOR_CERT_PFX.
#>
param([switch]$Sign)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$dist = "$root\dist"
function Assert-Exit([string]$What) { if ($LASTEXITCODE -ne 0) { throw "$What failed (exit $LASTEXITCODE)" } }

Push-Location $root
try {
    $version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
    Assert-Exit 'cargo metadata'
    # MSI versions are numeric only.
    $numeric = ($version -split '[-+]')[0]

    cargo test --workspace --locked; Assert-Exit 'cargo test'
    cargo build --workspace --release --locked; Assert-Exit 'cargo build'

    if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
    New-Item -ItemType Directory $dist | Out-Null
    Copy-Item "$root\target\release\anchor.exe", "$root\target\release\anchor-gui.exe" $dist
    if ($Sign) { & "$PSScriptRoot\sign.ps1" -Targets "$dist\anchor.exe", "$dist\anchor-gui.exe" }

    $msi = "$dist\anchor-$version-x64.msi"
    wix build "$root\packaging\msi\anchor.wxs" -arch x64 -d "ProductVersion=$numeric.0" -d "BinDir=$dist" -o $msi
    Assert-Exit 'wix build'
    if ($Sign) { & "$PSScriptRoot\sign.ps1" -Targets $msi }

    Copy-Item "$root\README.md" $dist
    $zip = "$dist\anchor-$version-x64-portable.zip"
    # Windows bsdtar explicitly: a GNU tar earlier on PATH cannot write ZIP files.
    & "$env:SystemRoot\System32\tar.exe" -a -cf $zip -C $dist anchor.exe anchor-gui.exe README.md
    Assert-Exit 'portable ZIP'
    Remove-Item "$dist\README.md", "$dist\*.wixpdb" -ErrorAction SilentlyContinue
} finally {
    Pop-Location
}
