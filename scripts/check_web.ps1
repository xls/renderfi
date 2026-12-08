# Type-check (or lint) the web build, on Windows: the crates an app for a
# browser uses, for wasm32-unknown-unknown. Nothing is linked and nothing
# runs. The same as scripts/check_web.sh.
#
# Usage: scripts\check_web.ps1 [check|clippy] [cargo arguments]
#   scripts\check_web.ps1                  # check the web apps and all they use
#   scripts\check_web.ps1 clippy           # the same with clippy
#   scripts\check_web.ps1 clippy '--' -D warnings
#   scripts\check_web.ps1 check -p rf-webgpu
#
# PowerShell takes a bare -- away before the script sees it: write it in
# quotes, as above. (From cmd.exe, scripts\check_web.cmd clippy -- -D warnings
# may lose it the same way; if it does, use PowerShell and the quotes.)
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\check_web.ps1
#
# Without a toolchain for the target (scripts\web_env.ps1 says how to get
# one) the script says so and ends with success: a machine that cannot
# build for the web skips this check.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$argv = @(Get-ArgList $args)
$cmd = "check"
$rest = @()
if ($argv.Count -gt 0) { $cmd = $argv[0] }
if ($argv.Count -gt 1) { $rest = @($argv[1..($argv.Count - 1)]) }
# The three web apps bring in every crate of the web build. They are the
# packages unless the arguments name some (`-- -D warnings` names none).
$named = @($rest | Where-Object { $_ -ceq "-p" -or $_ -clike "--package*" -or $_ -ceq "--workspace" })
if ($named.Count -eq 0) {
    $rest = @("-p", "web-hello", "-p", "web-effects", "-p", "web-3d", "-p", "game-hud", "-p", "showcase", "-p", "web-parity", "-p", "modeler", "-p", "rf-services", "-p", "rf-webgpu", "-p", "rf-net", "-p", "rf-store", "-p", "rf-query", "-p", "rf-terminal", "-p", "rf-video") + $rest
}

Push-Location $root
try {
    & (Join-Path $PSScriptRoot "web_env.ps1")
    if ($LASTEXITCODE -ne 0) {
        Write-Output "check_web: SKIPPED"
        exit 0
    }
    # Run clippy's own program: `cargo clippy` may find another toolchain's.
    $clippy = Find-Program "cargo-clippy.exe"
    if ($cmd -eq "clippy" -and $clippy) {
        Invoke-Tool $clippy (@("clippy", "--target", $env:WEB_TARGET) + $rest)
    } else {
        Invoke-Tool cargo (@($cmd, "--target", $env:WEB_TARGET) + $rest)
    }
} finally {
    Pop-Location
}
exit 0
