# Used by the web scripts (build_web.ps1, check_web.ps1, test_web.ps1), on
# Windows: find a Rust toolchain that has the standard library for
# wasm32-unknown-unknown. The same as scripts/web_env.sh.
#
# Run it (do not dot-source it): it sets WEB_TARGET and RUSTC and puts the
# toolchain first in PATH, in the PowerShell session that runs it. When there
# is no such toolchain it prints why and ends with 1: the caller then skips.
#
#   scripts\web_env.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\web_env.ps1 --print
#
# --print also writes the toolchain's bin folder (web_env.cmd reads it: a
# program started from cmd.exe cannot change the variables of cmd.exe).
#
# The toolchain: RF_TOOLCHAIN_BIN (the bin folder of one), else the one in
# PATH, else rustup's 1.98.0. To add the target to a rustup toolchain:
#   rustup target add wasm32-unknown-unknown
# Without rustup, unpack the `rust-std` component for the target and the
# exact Rust version (https://static.rust-lang.org/dist/) into the
# toolchain's lib\rustlib.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$print = $false
foreach ($a in @(Get-ArgList $args)) {
    if ($a -ceq "--print") {
        $print = $true
    } else {
        Write-Err "unknown option $a"
        exit 2
    }
}

$target = "wasm32-unknown-unknown"

# Has the toolchain in this bin folder the standard library of the target?
function Test-WebTarget([string]$Bin) {
    $rustc = Join-Path $Bin "rustc.exe"
    if (-not (Test-Path (Join-Path $Bin "cargo.exe")) -or -not (Test-Path $rustc)) { return $false }
    $lines = @(Invoke-Quiet $rustc @("--print", "target-libdir", "--target", $target))
    if ($LASTEXITCODE -ne 0 -or $lines.Count -eq 0) { return $false }
    return (Test-Path -PathType Container ([string]$lines[0]).Trim())
}

$bins = @()
if ($env:RF_TOOLCHAIN_BIN) { $bins += $env:RF_TOOLCHAIN_BIN }
$inPath = Find-Program "rustc.exe"
if ($inPath) { $bins += (Split-Path -Parent $inPath) }
if ($env:USERPROFILE) { $bins += (Join-Path $env:USERPROFILE ".rustup\toolchains\1.98.0-x86_64-pc-windows-msvc\bin") }

foreach ($bin in $bins) {
    if (Test-WebTarget $bin) {
        $env:WEB_TARGET = $target
        if (-not $env:PATH.StartsWith("$bin;")) { $env:PATH = "$bin;$env:PATH" }
        $env:RUSTC = Join-Path $bin "rustc.exe"
        if ($print) { Write-Output $bin }
        exit 0
    }
}
Write-Err "no Rust toolchain with the $target target (see scripts\web_env.ps1)"
exit 1
