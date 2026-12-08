# Construit l'installateur Windows de Dawal PDF : dist\DawalPDF-Setup-<version>.exe
# Prérequis : Flutter, Rust, Inno Setup 6 (winget install JRSoftware.InnoSetup).
param([switch]$SkipBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = ((Select-String -Path pubspec.yaml -Pattern '^version:\s*([0-9.]+)').Matches[0].Groups[1].Value)
Write-Host "Dawal PDF $version"

if (-not $SkipBuild) {
    flutter build windows --release
    if ($LASTEXITCODE -ne 0) { throw "La compilation Flutter a échoué." }
}

$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 introuvable : winget install JRSoftware.InnoSetup" }

& $iscc "/DAppVersion=$version" installer\dawal-pdf.iss
if ($LASTEXITCODE -ne 0) { throw "La création de l'installateur a échoué." }
Write-Host "Installateur : dist\DawalPDF-Setup-$version.exe"
