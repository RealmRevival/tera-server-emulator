# SPDX-License-Identifier: AGPL-3.0-only
# Builds the release packages from target/release, the same way locally and in CI:
#   - tera-emulator-<version>-windows-x64-portable.zip: everything under one TeraEmulator/
#     folder; the launcher updates a portable copy by unpacking it (never touching data/);
#   - with -Installer, tera-emulator-<version>-windows-x64-setup.exe from packaging/installer.iss
#     (Inno Setup 6, per user, no administrator rights); installed copies update through it;
#   - SHA256SUMS.txt for both and notes.md from packaging/release-notes.ps1.
#
#   cargo build --release --locked -p tera-server -p tera-launcher -p tera-datacenter
#   packaging/package.ps1 -Installer
#
# Runs on Windows PowerShell 5.1 and PowerShell 7.
param(
    [string]$Version,
    [string]$OutDir = 'target/package',
    [switch]$Installer,
    [string]$Iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    [string]$Repository = 'RealmRevival/tera-server-emulator'
)
$ErrorActionPreference = 'Stop'

$cargoVersion = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
if (!$Version) { $Version = $cargoVersion }
if ($Version -ne $cargoVersion) { throw "Version $Version does not match the workspace version $cargoVersion." }
foreach ($exe in 'tera-launcher', 'tera-server', 'tera-datacenter') {
    if (!(Test-Path "target/release/$exe.exe")) { throw "target/release/$exe.exe is missing; run the release build first." }
}
if ($Installer -and !(Test-Path $Iscc)) { throw "Inno Setup compiler not found at $Iscc." }

if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
$stage = Join-Path $OutDir 'TeraEmulator'
New-Item -ItemType Directory -Force $stage | Out-Null
foreach ($exe in 'tera-launcher', 'tera-server', 'tera-datacenter') {
    Copy-Item "target/release/$exe.exe" $stage
}
Copy-Item LICENSE, NOTICE.md, README.md, CHANGELOG.md $stage

$portable = "tera-emulator-$Version-windows-x64-portable.zip"
Compress-Archive -Path $stage -DestinationPath (Join-Path $OutDir $portable)

if ($Installer) {
    $setup = "tera-emulator-$Version-windows-x64-setup"
    $source = (Resolve-Path $stage).Path
    $output = (Resolve-Path $OutDir).Path
    & $Iscc /Q "/DAppVersion=$Version" "/DSourceDir=$source" "/DOutputDir=$output" "/DOutputName=$setup" packaging/installer.iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE." }
}

Push-Location $OutDir
try {
    Get-ChildItem "tera-emulator-$Version-*" | ForEach-Object {
        "$((Get-FileHash $_.Name -Algorithm SHA256).Hash.ToLower())  $($_.Name)"
    } | Set-Content SHA256SUMS.txt -Encoding ascii
} finally {
    Pop-Location
}
& "$PSScriptRoot/release-notes.ps1" -Version $Version -PackageDir $OutDir -Output (Join-Path $OutDir 'notes.md') -Repository $Repository
Get-ChildItem $OutDir -File | ForEach-Object { Write-Host ("{0,12:N0}  {1}" -f $_.Length, $_.Name) }
