# Builds the NSIS installer with the version taken from Cargo.toml.
#
# Why: the version has a single source of truth (Cargo.toml, which the
# binary embeds via env!("CARGO_PKG_VERSION")). Passing -DAPP_VERSION here
# keeps the installer's filename, file properties and uninstall entry in
# lockstep with the binary instead of drifting behind a hand-edited copy.
#
# Usage:
#   pwsh packaging/make-installer.ps1 [-Makensis <path-to-makensis.exe>]
#
# Output: dist\BasaltMonitor-<version>-setup.exe

param(
    [string]$Makensis = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent

# 1. Version from Cargo.toml (the [package] version, first top-level match).
$cargo = Get-Content (Join-Path $root "Cargo.toml") -Raw
if ($cargo -match '(?m)^version\s*=\s*"([^"]+)"') {
    $version = $Matches[1]
} else {
    throw "could not read version from Cargo.toml"
}

# 2. Locate makensis: PATH first, then the known toolchain directory.
if (-not $Makensis) {
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) {
        $Makensis = $cmd.Source
    } elseif (Test-Path "D:\Document\ToolChain\nsis\makensis.exe") {
        $Makensis = "D:\Document\ToolChain\nsis\makensis.exe"
    } else {
        throw "makensis not found on PATH (pass -Makensis <path>)"
    }
}

# 3. Build. The nsi keeps its own !ifndef APP_VERSION fallback for manual
#    invocations without -D; this script always passes the Cargo version.
& $Makensis "-DAPP_VERSION=$version" (Join-Path $PSScriptRoot "nsis-installer.nsi")
if ($LASTEXITCODE -ne 0) { throw "makensis failed (exit $LASTEXITCODE)" }

Write-Host "installer: dist\BasaltMonitor-$version-setup.exe"