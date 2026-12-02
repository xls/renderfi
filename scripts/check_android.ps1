# Type-check (or lint) the Android code, on Windows: no NDK and no linker,
# nothing is linked or run. The same as scripts/check_android.sh.
#
# Usage: scripts\check_android.ps1 [check|clippy]
#   scripts\check_android.ps1            # check
#   scripts\check_android.ps1 clippy     # clippy (warnings are errors)
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\check_android.ps1
#
# Needs the Rust target: rustup target add aarch64-linux-android. Without
# it the script says so and ends with success.
#
# Clippy's missing_const_for_thread_local is allowed here: for Android it
# reports thread_local! blocks whose initializer is const already (the macro
# expands differently for this target). Every other lint counts.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$argv = @(Get-ArgList $args)
$cmd = "check"
if ($argv.Count -gt 0) { $cmd = $argv[0] }
$target = "aarch64-linux-android"
$installed = @(& rustup target list --installed 2>$null)
if ($installed -notcontains $target) {
    Write-Output "== skip $target (rustup target add $target)"
    exit 0
}
$env:RF_CHECK_ONLY = "1"
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "target\xcheck-android" }
$packages = @("rf-jni", "rf-platform", "rf-vulkan", "rf-app", "renderfi", "rf-widgets", "rf-text",
    "rf-services", "rf-http", "rf-net", "rf-audio", "rf-intl", "rf-capi",
    "showcase", "modeler", "web-3d", "web-hello", "game-hud", "mixer", "net-demo")
$rest = @("--target", $target, "--all-targets")
foreach ($p in $packages) { $rest += @("-p", $p) }

Push-Location $root
try {
    Write-Output "== $cmd $target"
    if ($cmd -eq "clippy") {
        # Run clippy's own program: `cargo clippy` may find another toolchain's.
        $clippy = Find-Program "cargo-clippy.exe"
        $lints = @("--", "-D", "warnings", "-A", "clippy::missing_const_for_thread_local")
        if ($clippy) {
            Invoke-Tool $clippy (@("clippy") + $rest + $lints)
        } else {
            Invoke-Tool cargo (@("clippy") + $rest + $lints)
        }
    } else {
        Invoke-Tool cargo (@($cmd) + $rest)
    }
} finally {
    Pop-Location
}
exit 0
