# Test the modeler's web build in a real browser (headless Chromium or
# Chrome), on Windows. The same as scripts/test_web_browser.sh.
#
#   scripts\test_web_browser.ps1             # build the modeler, then test it
#   scripts\test_web_browser.ps1 --no-build  # test the build in out\web\modeler
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\test_web_browser.ps1
#
# Deno runs web\tests\browser.mjs: it serves the build on a free port of
# this machine (scripts\serve_web.py), starts the browser without a window
# (--headless=new) and works with the page through the DevTools protocol,
# as a user does: File > Open with the mouse and a GLB in the browser's
# file picker, a GLB dropped onto the outliner, File > Save as a download,
# and Ctrl+O. Each must work, and the console must have no error.
# Pictures of each step are in out\web\test\browser\.
#
# The browser is found on the PATH or where its installer puts it, or named
# by RF_CHROMIUM. RF_CHROMIUM_FLAGS adds flags for the GPU. Without Deno,
# a browser or a toolchain for the web, the script says what it skips and
# ends with success.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$list = @(Get-ArgList $args)
$build = -not ($list -contains "--no-build")

Push-Location $root
try {
    $deno = Find-Program "deno.exe"
    if (-not $deno) {
        Write-Output "test_web_browser: SKIPPED (deno is not installed)"
        exit 0
    }
    if ($build) {
        & (Join-Path $PSScriptRoot "web_env.ps1")
        if ($LASTEXITCODE -ne 0) {
            Write-Output "test_web_browser: SKIPPED (no toolchain for the web)"
            exit 0
        }
        New-Item -ItemType Directory -Force -Path "out\web\test" | Out-Null
        $powershell = (Get-Process -Id $PID).Path
        $log = "out\web\test\modeler-browser.build.log"
        $script = Join-Path $PSScriptRoot "build_web.ps1"
        # build_web.ps1 in a PowerShell of its own: cmd writes all it prints to the log
        $line = "`"$powershell`" -NoProfile -ExecutionPolicy Bypass -File `"$script`" modeler > `"$log`" 2>&1"
        cmd /s /c $line
        if ($LASTEXITCODE -ne 0) {
            Get-Content $log
            exit $LASTEXITCODE
        }
    }
    & $deno run --allow-all --quiet web/tests/browser.mjs out/web/modeler out/web/test/browser
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
