<#
.SYNOPSIS
    Authenticode SHA-256 signature with an RFC 3161 timestamp. Fails rather than leave a file untimestamped.
#>
param(
    [Parameter(Mandatory)][string[]]$Targets,
    [string]$PfxPath = $env:ANCHOR_CERT_PFX,
    [string]$PfxPassword = $env:ANCHOR_CERT_PASSWORD,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'
if (-not $PfxPath) { throw 'No code-signing certificate: set ANCHOR_CERT_PFX and ANCHOR_CERT_PASSWORD' }
$signtool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) { throw 'signtool.exe not found (install the Windows SDK)' }

foreach ($file in $Targets) {
    $arguments = @('sign', '/fd', 'SHA256', '/f', $PfxPath, '/p', $PfxPassword, '/tr', $TimestampUrl, '/td', 'SHA256', $file)
    for ($try = 1; $try -le 5; $try++) {
        & $signtool.FullName @arguments
        if ($LASTEXITCODE -eq 0) { break }
        Start-Sleep -Seconds (5 * $try)
    }
    if ($LASTEXITCODE -ne 0) { throw "signtool failed to sign and timestamp $file" }
}
