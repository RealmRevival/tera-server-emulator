# Writes the GitHub release notes for a version using the shared RealmRevival/.github renderer.
#
#   packaging/release-notes.ps1 -Version 0.2.0-alpha -PackageDir target/package -Output notes.md
#
# Runs on Windows PowerShell 5.1 and PowerShell 7.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$PackageDir = 'target/package',
    [string]$Output = 'target/package/notes.md',
    [string]$Repository = 'RealmRevival/tera-server-emulator',
    [string]$Head = 'HEAD'
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$tag = "v$Version"

# The version's CHANGELOG.md section, without its heading.
$changelog = [System.IO.File]::ReadAllText((Resolve-Path 'CHANGELOG.md'))
$section = [regex]::Match($changelog, "(?ms)^## \[$([regex]::Escape($Version))\][^\n]*\n(.*?)(?=^## \[|^\[[0-9])")
if (!$section.Success) { throw "CHANGELOG.md has no section for $Version" }

$summary = $section.Groups[1].Value.Trim()
if (!$summary -or $summary.Contains('<!-- TODO') -or $summary -notmatch '(?m)^- \S') {
    throw "Finish the CHANGELOG.md summary for $Version (see docs/releases/TEMPLATE.md)."
}
$changes = $false
foreach ($line in $summary -split '\r?\n') {
    if ($line -match '^### ') { $changes = $true; continue }
    if ($changes -and $line.Trim() -and $line -notmatch '^- \S') {
        throw "Use one bullet per change in CHANGELOG.md under $Version."
    }
}

# Read the required catalog format from the same checkout as the packaged binaries.
$catalog = Select-String -Path crates/datacenter/src/catalog.rs -Pattern '^const FORMAT_VERSION: u32 = (\d+);'
if (!$catalog) { throw 'Cannot determine the runtime catalog format.' }
$format = $catalog.Matches[0].Groups[1].Value

$setup = "tera-emulator-$Version-windows-x64-setup.exe"
$portable = "tera-emulator-$Version-windows-x64-portable.zip"
$header = @(
    '### Quick Start (Windows x64; bring your own GF `115.02` client)',
    "1. Download ``$setup`` (per-user installer, no administrator rights) or extract ``$portable``.",
    '2. Start **TERA Emulator**, click the client badge and select `Client\Binaries\TERA.exe` (Gameforge EU `115.02` x64, SHA-256 `9fe1a5d6e53a89cca11cb9ea8eb2378e89984edd202cd4ea7e5be0fa71534b95`).',
    '3. Start the local server. The first start builds the game data from your client''s DataCenter (about 20 seconds).',
    '4. Press **PLAY TERA**.',
    '',
    "**Upgrading** Back up ``data/`` before updating. The launcher rebuilds the default catalog automatically. If you use a custom catalog, rebuild it with the bundled ``tera-datacenter`` for format $format."
)

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$shared = @(
    (Join-Path $repoRoot '.github-shared/scripts/render-release-notes.ps1'),
    (Join-Path (Split-Path $repoRoot -Parent) 'RealmRevival.github/scripts/render-release-notes.ps1')
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (!$shared) {
    throw 'Missing shared render-release-notes.ps1 (clone RealmRevival/.github as sibling RealmRevival.github or .github-shared).'
}

& $shared -Tag $tag -Repository $Repository -HeaderLines $header -Summary $summary -Output $Output -PackageDir $PackageDir -Head $Head
