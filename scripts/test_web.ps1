# Test the web build without a browser, on Windows. The same as
# scripts/test_web.sh.
#
#   scripts\test_web.ps1           # build and test hello, the effects gallery, the 3D views, the showcase,
#                                  # the game HUD, the modeler and the showcase's screen reader copy (showcase-access)
#   scripts\test_web.ps1 web-hello # one app
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\test_web.ps1
#
# What runs (see web\tests\):
# 1. The apps are built for wasm32-unknown-unknown (scripts\build_web.ps1).
#    The hello app is built twice: with its fonts in the program, and
#    without (web-hello-slim), where it fetches its font from the page.
# 2. Node (or Deno) runs each app with a host of the test in the place of
#    the page and a GPU that only records: the app starts, takes pointer,
#    wheel and key input through the exported functions, and draws frames.
#    A probe app (web-events) writes every event it gets: the test sends
#    what a page sends for DOM events (pointer, wheel, keys, text, IME,
#    focus, clipboard, drops, size, look) and checks each event.
#    For the hello app the bytes it gives the GPU (instances, clips, draw
#    calls) must be the bytes the native GPU builder makes for the same UI
#    and the same input (examples\web_hello\examples\web_hello_reference.rs).
# 3. With Deno, which has a real WebGPU: the WGSL shaders are compiled and
#    the apps are drawn by the GPU into a texture. The hello app's pixels
#    are compared with the native picture of the same frames, and so are
#    the effects gallery's (web-effects): blur, backdrop-filter, blend
#    modes, masks, group opacity, 3D (web\tests\effects.mjs). And the 3D
#    test views of examples\web_3d (web-3d-views): the built-in 3D
#    pipeline with every draw style, textures and materials
#    (web\tests\scene3d.mjs). The showcase runs the smoke test, then
#    web\tests\demos.mjs opens its demos of math, charts, Markdown, forms,
#    the store, requests, image files and fonts by the page's address
#    (?demo=...): each must draw with no warning in the console and no
#    WebGPU validation error. The 3D demo of the site (web-3d, a product
#    viewer) runs the smoke test; its first picture must show the shape.
#    The modeler (apps\modeler) runs the smoke test; its first picture
#    must show the default scene in its four 3D views. Then File > Open,
#    Ctrl+O, a drop of a file and File > Save run on a fake DOM: the file
#    picker opens inside the input event, and the picked GLB loads
#    (web\tests\files.mjs). scripts\test_web_browser.ps1 does the same in a
#    real Chromium.
#    Pictures to look at are in out\web\test\.
# 4. Screen reader support (showcase-access: the showcase with rf-app's
#    `accessibility` feature): the loader's own DOM host runs on a small
#    fake DOM; the test turns the copy of the tree on, as a screen reader
#    user does, and checks roles, names, clicks, the focus, typing, a
#    slider and the live region (web\tests\access.mjs). The same build
#    takes a phone's touch events (pointerType "touch") on the canvas: a
#    finger drag scrolls the demo list, a tap opens a demo, a tap on the
#    filter field focuses the hidden text field for the on-screen keyboard
#    (web\tests\touch.mjs).
#
# Nothing here opens a window. Without a toolchain for the target, or
# without node and deno, the script says what it skips and ends with success.
#
# RF_NATIVE_CARGO names the cargo that builds the native reference (the
# system's cargo when not set).
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$apps = @(Get-ArgList $args)
if ($apps.Count -eq 0) {
    $apps = @("web-events", "web-hello", "web-hello-slim", "web-effects", "web-3d", "web-3d-views", "showcase", "showcase-access", "game-hud", "modeler")
}

# (the native build must not see the web toolchain's RUSTC and PATH)
$native_env = @{ PATH = $env:PATH; RUSTC = $env:RUSTC }
$native_cargo = "cargo"
if ($env:RF_NATIVE_CARGO) { $native_cargo = $env:RF_NATIVE_CARGO }
# this PowerShell, to run build_web.ps1 with its output in a file
$powershell = (Get-Process -Id $PID).Path

Push-Location $root
try {
    & (Join-Path $PSScriptRoot "web_env.ps1")
    if ($LASTEXITCODE -ne 0) {
        Write-Output "test_web: SKIPPED (no toolchain for the web)"
        exit 0
    }
    $node = Find-Program "node.exe"
    $deno = Find-Program "deno.exe"
    if (-not $node -and -not $deno) {
        Write-Output "test_web: SKIPPED (neither node nor deno is installed)"
        exit 0
    }
    # Deno runs the same scripts as Node, and has WebGPU. The result is in $LASTEXITCODE.
    function Invoke-Js([string[]]$List) {
        if ($deno) {
            & $deno (@("run", "--allow-all", "--quiet") + $List)
        } else {
            & $node $List
        }
    }
    # Run the native reference of a package; what it prints goes to a file
    # (UTF-8, as the tests read it).
    function Write-Reference([string]$Package, [string[]]$Features, [string]$Folder) {
        # the example of web-hello is web_hello_reference, and so on
        $example = ($Package -replace "-", "_") + "_reference"
        $list = @("run", "--release", "-q", "-p", $Package, "--example", $example) + $Features + @("--", "--pixels", $Folder)
        $lines = @(Invoke-WithEnv $native_env { & $native_cargo $list })
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        [IO.File]::WriteAllText((Join-Path $root "$Folder\reference.txt"), (($lines -join "`n") + "`n"))
    }

    $shots = "out\web\test"
    New-Item -ItemType Directory -Force -Path $shots | Out-Null

    $status = 0
    Write-Output "== the WGSL shaders"
    Invoke-Js @("web/tests/shaders.mjs")
    if ($LASTEXITCODE -ne 0) { $status = 1 }
    foreach ($app in $apps) {
        Write-Output "== $app"
        # web-hello-slim: the hello app without the fonts in the program; it
        # fetches its font from the page (here: from the test's host)
        # web-events: the probe of the window backend, a second program of
        # the hello package
        # showcase-access: the showcase with the screen reader bridge
        $slim = @()
        $package = $app
        $binary = $app
        switch -CaseSensitive ($app) {
            "web-hello-slim" {
                $slim = @("--no-default-features")
                $package = "web-hello"
                $binary = "web-hello"
            }
            "web-events" {
                $package = "web-hello"
            }
            "web-3d-views" {
                $package = "web-3d"
            }
            "showcase-access" {
                $slim = @("--features", "rf-app/accessibility")
                $package = "showcase"
                $binary = "showcase"
            }
        }
        # build_web.ps1 in a PowerShell of its own: cmd writes all it prints to the log
        $log = "$shots\$app.build.log"
        $script = Join-Path $PSScriptRoot "build_web.ps1"
        $line = "`"$powershell`" -NoProfile -ExecutionPolicy Bypass -File `"$script`" " + ((@($package, $binary) + $slim) -join " ") + " > `"$log`" 2>&1"
        # (cmd takes away the outer quotes that PowerShell puts around the line)
        Invoke-WithEnv @{ RF_WEB_NAME = $app } { cmd /s /c $line }
        if ($LASTEXITCODE -ne 0) {
            Get-Content $log
            exit 1
        }
        Get-Content $log | Select-Object -Last 2 | Select-Object -First 1
        $wasm = "out/web/$app/app.wasm"
        switch -CaseSensitive ($app) {
            "web-events" {
                Invoke-Js @("web/tests/events.mjs", $wasm)
            }
            { $_ -ceq "web-hello" -or $_ -ceq "web-hello-slim" } {
                New-Item -ItemType Directory -Force -Path "$shots\$app" | Out-Null
                Write-Reference "web-hello" $slim "$shots\$app"
                Invoke-Js @("web/tests/hello.mjs", $wasm, "$shots\$app\reference.txt", "--pixels", "$shots\$app")
            }
            "web-effects" {
                New-Item -ItemType Directory -Force -Path "$shots\$app" | Out-Null
                Write-Reference "web-effects" @() "$shots\$app"
                Invoke-Js @("web/tests/effects.mjs", $wasm, "$shots\$app")
            }
            "web-3d-views" {
                New-Item -ItemType Directory -Force -Path "$shots\$app" | Out-Null
                Write-Reference "web-3d" @() "$shots\$app"
                Invoke-Js @("web/tests/scene3d.mjs", $wasm, "$shots\$app")
            }
            "web-3d" {
                # the product viewer: the first picture shows the shape (its shades)
                Invoke-Js @("web/tests/smoke.mjs", $wasm, "1280", "800", "--pixels", $shots, "--colors", "8000")
            }
            "showcase" {
                Invoke-Js @("web/tests/smoke.mjs", $wasm, "1280", "820", "--pixels", $shots)
                if ($LASTEXITCODE -ne 0) { $status = 1 }
                # the demos of crates the web build once left out, opened by the
                # page's address (?demo=...)
                Invoke-Js @("web/tests/demos.mjs", $wasm, "--pixels", $shots, "text/math", "input/math-editor", "input/forms", "widgets/charts",
                    "widgets/markdown", "app/store@282,155", "app/net@298,187", "pictures/formats", "text/fonts")
            }
            "showcase-access" {
                Invoke-Js @("web/tests/access.mjs", $wasm)
                if ($LASTEXITCODE -ne 0) { $status = 1 }
                Invoke-Js @("web/tests/touch.mjs", $wasm)
            }
            "modeler" {
                # the default scene in four 3D views (render targets, GPU picking):
                # the first picture shows them (their colors)
                Invoke-Js @("web/tests/smoke.mjs", $wasm, "1600", "1000", "--pixels", $shots, "--colors", "2700")
                if ($LASTEXITCODE -ne 0) { $status = 1 }
                # the file picker, drops of files and downloads
                Invoke-Js @("web/tests/files.mjs", $wasm)
            }
            default {
                Invoke-Js @("web/tests/smoke.mjs", $wasm, "1280", "720", "--pixels", $shots)
            }
        }
        if ($LASTEXITCODE -ne 0) { $status = 1 }
    }
    if ($status -eq 0) { Write-Output "test_web: passed" } else { Write-Output "test_web: FAILED" }
    exit $status
} finally {
    Pop-Location
}
