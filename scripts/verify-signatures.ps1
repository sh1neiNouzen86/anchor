<#
.SYNOPSIS
    Fails unless every EXE, DLL, MSI and MSIX in -Dir is signed by packaging\codesign.cer and timestamped.
#>
param([string]$Dir = "$PSScriptRoot\..\dist")

$ErrorActionPreference = 'Stop'
$expected = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
    (Resolve-Path "$PSScriptRoot\..\packaging\codesign.cer").Path).Thumbprint
$files = @(Get-ChildItem $Dir -File | Where-Object { $_.Extension -in '.exe', '.dll', '.msi', '.msix' })
if ($files.Count -eq 0) { throw "Nothing to verify in $Dir" }

foreach ($file in $files) {
    $sig = Get-AuthenticodeSignature -FilePath $file.FullName
    # The certificate is self-signed, so chain trust is not required; identity and integrity are.
    if ($sig.Status -in 'NotSigned', 'HashMismatch', 'NotSupportedFileFormat', 'Incompatible') {
        throw "$($file.Name): signature status $($sig.Status)"
    }
    if ($sig.SignerCertificate.Thumbprint -ne $expected) { throw "$($file.Name): unexpected signer" }
    if (-not $sig.TimeStamperCertificate) { throw "$($file.Name): signature is not timestamped" }
    Write-Host "[VERIFIED] $($file.Name)"
}
