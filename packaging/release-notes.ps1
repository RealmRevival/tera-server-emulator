# Writes the GitHub release notes for a version: a quick start, the version's CHANGELOG.md
# section, every commit since the previous tag grouped by Conventional Commit type (with its
# author's GitHub login), the package checksums and the compare link.
#
#   packaging/release-notes.ps1 -Version 0.2.0-alpha -PackageDir target/package -Output notes.md
#
# Runs on Windows PowerShell 5.1 and PowerShell 7. Authors resolve through `gh api` when it is
# authenticated; otherwise the commit author name is used.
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

# Commits since the previous release tag, oldest tag reachable before this one.
$previous = git describe --tags --match 'v[0-9]*' --abbrev=0 --always "$Head^"
if ($LASTEXITCODE -ne 0) { throw "Cannot inspect the parent of $Head." }
if ($previous -notlike "v*") { $previous = $null }
$range = if ($previous) { "$previous..$Head" } else { $Head }
$log = @(git -c i18n.logOutputEncoding=UTF-8 log --no-merges '--format=%h%x1f%H%x1f%an%x1f%ae%x1f%s' $range)
if ($LASTEXITCODE -ne 0) { throw 'git log failed' }

$logins = @{}
function Resolve-Login([string]$sha, [string]$name, [string]$email) {
    if ($logins.ContainsKey($email)) { return $logins[$email] }
    $login = $null
    if ($email -match '^(?:\d+\+)?([^@]+)@users\.noreply\.github\.com$') {
        $login = $Matches[1]
    } else {
        try {
            $login = gh api "repos/$Repository/commits/$sha" --jq '.author.login' 2>$null
            if ($LASTEXITCODE -ne 0) { $login = $null }
        } catch { $login = $null }
    }
    $value = if ($login) { "@$login" } else { $name }
    $logins[$email] = $value
    return $value
}

$groups = [ordered]@{
    'Features' = New-Object System.Collections.Generic.List[string]
    'Bug Fixes' = New-Object System.Collections.Generic.List[string]
    'Refactoring & Performance' = New-Object System.Collections.Generic.List[string]
    'Docs, Tests & Tooling' = New-Object System.Collections.Generic.List[string]
}
$commits = @()
$byName = @{}
foreach ($line in $log) {
    $parts = $line -split [char]0x1f
    if ($parts.Count -ne 5) { continue }
    $short, $sha, $name, $email, $subject = $parts
    if ($subject -match '\[skip ci\]' -or $name -match '\[bot\]') { continue }
    $author = Resolve-Login $sha $name $email
    if ($author.StartsWith('@')) { $byName[$name] = $author }
    $commits += , @($short, $name, $author, $subject)
}
$count = $commits.Count
foreach ($commit in $commits) {
    $short, $name, $author, $subject = $commit
    # An email not linked to GitHub takes the login the same author name resolved to.
    if (!$author.StartsWith('@') -and $byName.ContainsKey($name)) { $author = $byName[$name] }
    $group = 'Docs, Tests & Tooling'
    $text = $subject
    if ($subject -match '^(\w+)(?:\(([^)]+)\))?!?:\s*(.+)$') {
        $kind = $Matches[1].ToLower()
        $text = if ($Matches[2]) { "**$($Matches[2])**: $($Matches[3])" } else { $Matches[3] }
        switch ($kind) {
            'feat' { $group = 'Features' }
            'fix' { $group = 'Bug Fixes' }
            { $_ -in 'refactor', 'perf' } { $group = 'Refactoring & Performance' }
        }
    }
    $groups[$group].Add("- $text (``$short``, $author)")
}

$setup = "tera-emulator-$Version-windows-x64-setup.exe"
$portable = "tera-emulator-$Version-windows-x64-portable.zip"
$out = New-Object System.Collections.Generic.List[string]
$out.Add('### Quick Start (Windows x64; bring your own GF `115.02` client)')
$out.Add("1. Download ``$setup`` (per-user installer, no administrator rights) or extract ``$portable``.")
$out.Add('2. Start **TERA Emulator**, click the client badge and select `Client\Binaries\TERA.exe` (Gameforge EU `115.02` x64, SHA-256 `9fe1a5d6e53a89cca11cb9ea8eb2378e89984edd202cd4ea7e5be0fa71534b95`).')
$out.Add('3. Start the local server. The first start builds the game data from your client''s DataCenter (about 20 seconds).')
$out.Add('4. Press **PLAY TERA**.')
$out.Add('')
$out.Add("**Upgrading** Back up ``data/`` before updating. The launcher rebuilds the default catalog automatically. If you use a custom catalog, rebuild it with the bundled ``tera-datacenter`` for format $format.")
$out.Add('')
$out.Add($summary)
$out.Add('')
$out.Add($(if ($previous) { "### Changes since ``$previous`` ($count commits)" } else { "### Changes ($count commits)" }))
$out.Add('')
foreach ($entry in $groups.GetEnumerator()) {
    if ($entry.Value.Count -eq 0) { continue }
    $out.Add("#### $($entry.Key) ($($entry.Value.Count))")
    foreach ($bullet in $entry.Value) { $out.Add($bullet) }
    $out.Add('')
}

$sums = Join-Path $PackageDir 'SHA256SUMS.txt'
if (Test-Path $sums) {
    $out.Add('### Checksums')
    $out.Add('```text')
    foreach ($sum in Get-Content $sums) { if ($sum.Trim()) { $out.Add($sum) } }
    $out.Add('```')
    $out.Add('')
}
$out.Add($(if ($previous) {
    "**Full Changelog**: https://github.com/$Repository/compare/$previous...$tag"
} else {
    "**Full Changelog**: https://github.com/$Repository/commits/$tag"
}))

$directory = Split-Path -Parent $Output
if ($directory) { New-Item -ItemType Directory -Force $directory | Out-Null }
[System.IO.File]::WriteAllText($Output, ($out -join "`n") + "`n", (New-Object System.Text.UTF8Encoding $false))
Write-Host "Wrote $Output ($count commits since $(if ($previous) { $previous } else { 'the start' }))"
