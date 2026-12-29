<#
.SYNOPSIS
    Sets the SemVer version (Cargo workspace is the source of truth), or checks that all files agree.
.EXAMPLE
    .\scripts\bump.ps1 0.2.0
    .\scripts\bump.ps1 -Check
#>
param([string]$Version, [switch]$Check)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$manifest = "$root\manifest.json"

function Set-Match([string]$Path, [string]$Pattern, [string]$Value) {
    $text = [IO.File]::ReadAllText($Path)
    $regex = [regex]$Pattern
    if (-not $regex.IsMatch($text)) { throw "No version field in $Path" }
    [IO.File]::WriteAllText($Path, $regex.Replace($text, "`${1}$Value", 1))
}

if ($Version) {
    if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') { throw "Not a SemVer version: $Version" }
    Set-Match "$root\Cargo.toml" '(?m)^(version = ")[^"]+' $Version
    Set-Match $manifest '("version": ")[^"]+' $Version
    cargo update --workspace --manifest-path "$root\Cargo.toml"
    if ($LASTEXITCODE -ne 0) { throw 'cargo update failed' }
}

if ($Check -or $Version) {
    $current = (cargo metadata --no-deps --format-version 1 --manifest-path "$root\Cargo.toml" | ConvertFrom-Json).packages[0].version
    if ((Get-Content $manifest -Raw | ConvertFrom-Json).version -ne $current) { throw "$manifest is not at $current" }
    Write-Host "Version $current is consistent."
}
