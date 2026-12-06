<#
.SYNOPSIS
    Build and install workbuddy-jailbreak.

.DESCRIPTION
    Builds the release binary with cargo and copies it to
    %LOCALAPPDATA%\workbuddy-jailbreak\, optionally creating a wbj.exe alias.

.PARAMETER InstallDir
    Destination directory. Defaults to %LOCALAPPDATA%\workbuddy-jailbreak.

.PARAMETER NoAlias
    Skip creating the wbj.exe alias.

.PARAMETER SkipBuild
    Skip cargo build; copy whatever is already in target\release.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\install.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -InstallDir C:\tools\wbj
#>

[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'workbuddy-jailbreak'),
    [switch]$NoAlias,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Fail($msg) {
    Write-Host "[ERROR] $msg" -ForegroundColor Red
    exit 1
}

$repo = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not (Test-Path (Join-Path $repo 'Cargo.toml'))) {
    Fail "Cargo.toml not found next to install.ps1 (looked in $repo)"
}

# --- build -----------------------------------------------------------------

$exeName = 'workbuddy-jailbreak.exe'
$built   = Join-Path $repo "target\release\$exeName"

if (-not $SkipBuild) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Fail 'cargo not found on PATH. Install Rust from https://rustup.rs and reopen the shell.'
    }
    Write-Host "==> cargo build --release" -ForegroundColor Cyan
    Push-Location $repo
    try {
        & cargo build --release
        if ($LASTEXITCODE -ne 0) { Fail "cargo build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $built)) {
    Fail "release binary not found at $built (run without -SkipBuild)"
}

# --- install ---------------------------------------------------------------

if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

$dest = Join-Path $InstallDir $exeName
try {
    Copy-Item -Path $built -Destination $dest -Force
} catch {
    Fail "could not copy to ${dest}: $($_.Exception.Message)"
}

Write-Host "==> installed $dest" -ForegroundColor Green

if (-not $NoAlias) {
    $alias = Join-Path $InstallDir 'wbj.exe'
    try {
        Copy-Item -Path $built -Destination $alias -Force
        Write-Host "==> alias     $alias" -ForegroundColor Green
    } catch {
        Write-Host "[warn] could not create wbj.exe alias: $($_.Exception.Message)" -ForegroundColor Yellow
    }
}

# --- verify ----------------------------------------------------------------

Write-Host ''
Write-Host "Next steps:" -ForegroundColor Cyan
Write-Host "  1. `"$dest`" status"
Write-Host "  2. `"$dest`" apply --dry-run"
Write-Host "  3. `"$dest`" apply"
Write-Host "  4. restart WorkBuddy"
Write-Host ''
Write-Host "Add $InstallDir to PATH to use 'workbuddy-jailbreak' directly." -ForegroundColor DarkGray

# Report whether the install dir is already on PATH.
$pathParts = $env:PATH -split [System.IO.Path]::PathSeparator
if ($pathParts -notcontains $InstallDir) {
    Write-Host "[note] $InstallDir is not on PATH." -ForegroundColor Yellow
}
