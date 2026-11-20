<#
.SYNOPSIS
Installs caster, caster-cockpit, caster-engine and caster-guard from this clone, from build\dist, or from the private remote.

.DESCRIPTION
caster is private and distributed from source only. By default this script runs `cargo install --path` for each
package of the clone it belongs to (Rust 1.95 or newer). With -Dist it installs the binaries that
`cargo run -p xtask --locked -- dist` wrote, after checking them against the directory's sha256sums.txt. With
-Git it runs `cargo install --git`, letting git fetch with the credentials you already use. It downloads no
release, and nothing comes from crates.io or a site.

The guard is installed in its own cargo invocation (cargo unifies features within one invocation, and the guard
needs the policy engine without its primary-side rules), with the home, cargo home and source paths remapped as
`cargo xtask guard-scan` builds it.

.PARAMETER Dist
A directory written by `cargo xtask dist`, for example build\dist.

.PARAMETER Git
The repository URL for `cargo install --git`, for example https://github.com/Casadororo/caster.git.

.PARAMETER Branch
With -Git: the branch to install. -Tag and -Rev name a tag or a commit instead.

.PARAMETER Root
Install into <Root>\bin. Default: cargo's own (%USERPROFILE%\.cargo\bin); %LOCALAPPDATA%\caster\bin for -Dist.

.PARAMETER Plan
Print what would run, and run nothing.
#>
[CmdletBinding()]
param(
    [string]$Dist = "",
    [string]$Git = "",
    [string]$Branch = "",
    [string]$Tag = "",
    [string]$Rev = "",
    [string]$Root = "",
    [switch]$Plan
)

$ErrorActionPreference = "Stop"
$Here = Split-Path -Parent $PSScriptRoot
$Packages = @("caster", "caster-cockpit", "caster-engine", "caster-guard")

function Fail([string]$Message) {
    Write-Error "install: $Message"
    exit 1
}

if ($Dist -and $Git) { Fail "-Dist and -Git exclude each other" }
$refArgs = @()
if ($Branch) { $refArgs += @("--branch", $Branch) }
if ($Tag) { $refArgs += @("--tag", $Tag) }
if ($Rev) { $refArgs += @("--rev", $Rev) }
if ($refArgs.Count -gt 2) { Fail "give one of -Branch, -Tag and -Rev" }
if ($refArgs.Count -gt 0 -and -not $Git) { Fail "-Branch, -Tag and -Rev need -Git" }

switch ($env:PROCESSOR_ARCHITECTURE) {
    "AMD64" { $arch = "x86_64" }
    "ARM64" { $arch = "aarch64" }
    default { Fail "unsupported architecture $($env:PROCESSOR_ARCHITECTURE)" }
}
$target = "$arch-pc-windows-msvc"

if ($Dist) {
    if (-not (Test-Path -PathType Container $Dist)) { Fail "no directory ${Dist}: run cargo run -p xtask --locked -- dist first" }
    $sums = Join-Path $Dist "sha256sums.txt"
    if (-not (Test-Path -PathType Leaf $sums)) {
        # A common slip: pointing at one build inside the dist dir (build\dist\caster-<version>-<target>).
        $parent = Split-Path -Parent ((Resolve-Path $Dist).Path)
        if ($parent -and (Test-Path -PathType Leaf (Join-Path $parent "sha256sums.txt"))) {
            Fail "$Dist has no sha256sums.txt, but its parent does: try -Dist $parent (the dir cargo xtask dist wrote, not one build inside it)"
        }
        Fail "$Dist has no sha256sums.txt, so it is not the output of cargo xtask dist"
    }
    $builds = @(Get-ChildItem -Path $Dist -Directory -Filter "caster-*-$target")
    if ($builds.Count -eq 0) { Fail "$Dist holds no build for $target" }
    if ($builds.Count -gt 1) { Fail "$Dist holds more than one build for $target" }
    $name = $builds[0].Name
    $lines = Get-Content $sums
    foreach ($pkg in $Packages) {
        $file = "$name/$pkg.exe"
        $line = $lines | Where-Object { ($_ -split "\s+", 2)[1] -eq $file } | Select-Object -First 1
        if (-not $line) { Fail "sha256sums.txt has no entry for $file" }
        $expected = ($line -split "\s+")[0].ToLowerInvariant()
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $Dist $file)).Hash.ToLowerInvariant()
        if ($expected -ne $actual) { Fail "checksum mismatch for $file" }
    }
    $base = if ($Root) { $Root } else { Join-Path $env:LOCALAPPDATA "caster" }
    $binDir = Join-Path $base "bin"
    if ($Plan) {
        foreach ($pkg in $Packages) { Write-Host "copy $(Join-Path $Dist "$name\$pkg.exe") -> $(Join-Path $binDir "$pkg.exe")" }
        exit 0
    }
    New-Item -ItemType Directory -Path $binDir -Force | Out-Null
    foreach ($pkg in $Packages) {
        Copy-Item -Path (Join-Path $Dist "$name\$pkg.exe") -Destination (Join-Path $binDir "$pkg.exe") -Force
    }
    Write-Host "install: $name installed in $binDir (checksums verified)"
    $onPath = ($env:PATH -split ";") | Where-Object { $_.TrimEnd("\") -ieq $binDir.TrimEnd("\") }
    if (-not $onPath) { Write-Host "install: add $binDir to PATH" }
}
else {
    if (-not $Plan -and -not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Fail "cargo is required (Rust 1.95 or newer, from rustup)"
    }
    # The guard's rustc flags: RUSTFLAGS, then the remapped paths, most specific last (rustc applies the last
    # matching prefix). A remote install builds from cargo's git checkouts, under the cargo home.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $flags = @()
    if ($env:RUSTFLAGS) { $flags += ($env:RUSTFLAGS -split "\s+" | Where-Object { $_ }) }
    $flags += "--remap-path-prefix=$($env:USERPROFILE)=/home"
    $flags += "--remap-path-prefix=$cargoHome=/cargo"
    if (-not $Git) { $flags += "--remap-path-prefix=$Here=/src" }
    if ($Git) {
        # The repository is private: let git fetch, so that your credential helper or SSH key is used.
        $env:CARGO_NET_GIT_FETCH_WITH_CLI = "true"
    }
    foreach ($pkg in $Packages) {
        $cargoArgs = @("install", "--locked")
        if ($Git) {
            $cargoArgs += @("--git", $Git)
            $cargoArgs += $refArgs
            $cargoArgs += $pkg
        }
        else {
            $cargoArgs += @("--path", (Join-Path $Here "crates\$pkg"))
        }
        if ($Root) { $cargoArgs += @("--root", $Root) }
        $guard = $pkg -eq "caster-guard"
        if ($Plan) {
            $prefix = if ($guard) { "CARGO_ENCODED_RUSTFLAGS=`"$($flags -join ' ')`" " } else { "" }
            Write-Host "${prefix}cargo $($cargoArgs -join ' ')"
            continue
        }
        $saved = @{ Encoded = $env:CARGO_ENCODED_RUSTFLAGS; Plain = $env:RUSTFLAGS }
        try {
            if ($guard) {
                $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
                $env:RUSTFLAGS = $null
            }
            & cargo @cargoArgs
            if ($LASTEXITCODE -ne 0) { Fail "cargo install of $pkg failed" }
        }
        finally {
            $env:CARGO_ENCODED_RUSTFLAGS = $saved.Encoded
            $env:RUSTFLAGS = $saved.Plain
        }
    }
    if (-not $Plan) {
        $where = if ($Root) { " in $(Join-Path $Root 'bin')" } else { "" }
        Write-Host "install: caster, caster-cockpit, caster-engine and caster-guard installed$where"
    }
}
if (-not $Plan) { Write-Host "install: next, in a project: caster setup, then caster doctor" }
