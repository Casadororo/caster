<#
.SYNOPSIS
Installs caster, caster-cockpit and caster-guard from a GitHub release of Casadororo/caster.

.DESCRIPTION
The repository is private, so the download goes through an authenticated GitHub CLI (run `gh auth login`
first). The archive is verified against the release's sha256sums.txt before anything is installed.

.PARAMETER Version
The release tag, for example v0.1.0. Default: the latest release.

.PARAMETER Dir
Where the binaries go. Default: %LOCALAPPDATA%\caster\bin.

.PARAMETER Repo
The repository. Default: Casadororo/caster.
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Dir = (Join-Path $env:LOCALAPPDATA "caster\bin"),
    [string]$Repo = "Casadororo/caster"
)

$ErrorActionPreference = "Stop"

function Fail([string]$Message) {
    Write-Error "install: $Message"
    exit 1
}

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    Fail "the GitHub CLI (gh) is required: https://cli.github.com, then gh auth login"
}
& gh auth status *> $null
if ($LASTEXITCODE -ne 0) {
    Fail "gh is not authenticated: run gh auth login (the repository is private)"
}

switch ($env:PROCESSOR_ARCHITECTURE) {
    "AMD64" { $arch = "x86_64" }
    "ARM64" { $arch = "aarch64" }
    default { Fail "unsupported architecture $($env:PROCESSOR_ARCHITECTURE)" }
}
$target = "$arch-pc-windows-msvc"

if ($Version -eq "") {
    $Version = (& gh release view -R $Repo --json tagName -q .tagName)
    if ($LASTEXITCODE -ne 0 -or -not $Version) { Fail "cannot find the latest release of $Repo" }
}
$name = "caster-$Version-$target"

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("caster-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "install: downloading $name from $Repo"
    & gh release download $Version -R $Repo -p "$name.zip" -p sha256sums.txt -D $tmp
    if ($LASTEXITCODE -ne 0) { Fail "cannot download $name.zip and sha256sums.txt" }

    $line = Get-Content (Join-Path $tmp "sha256sums.txt") | Where-Object { $_ -match " $([regex]::Escape("$name.zip"))$" } | Select-Object -First 1
    if (-not $line) { Fail "sha256sums.txt has no entry for $name.zip" }
    $expected = ($line -split "\s+")[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp "$name.zip")).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { Fail "checksum mismatch for $name.zip" }

    Expand-Archive -Path (Join-Path $tmp "$name.zip") -DestinationPath $tmp -Force
    New-Item -ItemType Directory -Path $Dir -Force | Out-Null
    foreach ($bin in @("caster.exe", "caster-cockpit.exe", "caster-guard.exe")) {
        Copy-Item -Path (Join-Path $tmp "$name\$bin") -Destination (Join-Path $Dir $bin) -Force
    }
    Write-Host "install: caster $Version installed in $Dir"
    $onPath = ($env:PATH -split ";") | Where-Object { $_.TrimEnd("\") -ieq $Dir.TrimEnd("\") }
    if (-not $onPath) { Write-Host "install: add $Dir to PATH" }
    Write-Host "install: next, in a project: caster setup, then caster doctor"
}
finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
