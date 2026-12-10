# Test web builds in a real browser (headless Chromium or Chrome), on
# Windows. The same as scripts/test_web_browser.sh.
#
#   scripts\test_web_browser.ps1             # build the modeler, the autofill probe and the audio probe, then test them
#   scripts\test_web_browser.ps1 --no-build  # test the builds in out\web\modeler, out\web\web-autofill and out\web\web-audio
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\test_web_browser.ps1
#
# Deno runs three tests. Each serves its build on a free port of this machine
# (scripts\serve_web.py), starts the browser without a window
# (--headless=new) and works with the page through the DevTools protocol,
# as a user does (web\tests\chromium.mjs):
#
# - web\tests\browser.mjs, the modeler: File > Open with the mouse and a
#   GLB in the browser's file picker, a GLB dropped onto the outliner,
#   File > Save as a download, and Ctrl+O. Pictures of each step are in
#   out\web\test\browser\.
# - web\tests\autofill.mjs, the autofill probe (web-autofill, a program of
#   examples\web_hello): the hidden <form> of a sign-in, typing into its
#   inputs, a fill as the browser does it, Tab, and the submit that lets
#   the browser offer to save the password.
# - web\tests\audio.mjs, the audio probe (web-audio, a program of
#   examples\web_hello): rf-audio's Web Audio host waits for the first
#   gesture, then its AudioWorklet plays a tone (samples that are not
#   silent, with no break).
#
# Each step must work, and the console must have no error.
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

# build_web.ps1 in a PowerShell of its own: cmd writes all it prints to the log
function Build-Web([string]$log, [string[]]$buildArgs) {
    $powershell = (Get-Process -Id $PID).Path
    $script = Join-Path $PSScriptRoot "build_web.ps1"
    $line = "`"$powershell`" -NoProfile -ExecutionPolicy Bypass -File `"$script`" $($buildArgs -join ' ') > `"$log`" 2>&1"
    cmd /s /c $line
    if ($LASTEXITCODE -ne 0) {
        Get-Content $log
        exit $LASTEXITCODE
    }
}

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
        Build-Web "out\web\test\modeler-browser.build.log" @("modeler")
        $env:RF_WEB_NAME = "web-autofill"
        try {
            Build-Web "out\web\test\web-autofill.build.log" @("web-hello", "web-autofill")
        } finally {
            Remove-Item Env:RF_WEB_NAME
        }
        $env:RF_WEB_NAME = "web-audio"
        try {
            Build-Web "out\web\test\web-audio.build.log" @("web-hello", "web-audio")
        } finally {
            Remove-Item Env:RF_WEB_NAME
        }
    }
    $status = 0
    & $deno run --allow-all --quiet web/tests/browser.mjs out/web/modeler out/web/test/browser
    if ($LASTEXITCODE -ne 0) { $status = 1 }
    & $deno run --allow-all --quiet web/tests/autofill.mjs out/web/web-autofill
    if ($LASTEXITCODE -ne 0) { $status = 1 }
    & $deno run --allow-all --quiet web/tests/audio.mjs out/web/web-audio
    if ($LASTEXITCODE -ne 0) { $status = 1 }
    exit $status
} finally {
    Pop-Location
}
