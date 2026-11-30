# Build the example plugins both ways and run the example app (no windows),
# on Windows. The same as scripts/build_plugin_example.sh.
#
#   scripts\build_plugin_example.ps1             build everything, run the tests
#   scripts\build_plugin_example.ps1 --no-test   only build
#   scripts\build_plugin_example.ps1 --no-cargo  use the C library and the Rust plugin that are built already
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_plugin_example.ps1
#
# It builds:
#   out\plugins\folder\gauge\   the C plugin as a DLL (/DRF_PLUGIN_DYNAMIC) and its manifest
#   out\plugins\folder\meter\   the Rust plugin (rf_plugin_meter.dll) and its manifest
#   out\plugins\plugin_app.exe          the example app that loads that folder at run time
#   out\plugins\plugin_app_static.exe   the example app with the C plugin linked in
# then runs both with --test. The compiler is clang-cl or cl, found by itself
# (scripts\win_common.ps1); CC names another one. Without a compiler it prints
# "skipped: ..." and exits with 77, so a test that runs it can skip.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$cargo = $true
$test = $true
foreach ($a in @(Get-ArgList $args)) {
    switch ($a) {
        "--no-cargo" { $cargo = $false }
        "--no-test" { $test = $false }
        default { Write-Err "unknown option $a"; exit 2 }
    }
}
Push-Location $root
try {
    $cc = Get-Compiler $env:CC
    if (-not $cc) {
        Write-Output "skipped: no C compiler (install Visual Studio with `"Desktop development with C++`", or set CC)"
        exit 77
    }
    if ($cargo) {
        Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-capi", "--features", "cpu-renderer")
        Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-plugin-meter")
        Invoke-Tool cargo @("run", "-q", "--release", "-p", "rf-gen", "--", "--static-plugins", "examples\plugins\gauge\gauge.rfplugin", "--out", "out\plugins\rf_static_plugins.c")
    }
    $lib = Get-CLibrary $root
    $target = $env:CARGO_TARGET_DIR
    if (-not $target) { $target = Join-Path $root "target" }
    $meter = Join-Path $target "release\rf_plugin_meter.dll"
    foreach ($f in @($lib, $meter, "out\plugins\rf_static_plugins.c")) {
        if (-not (Test-Path $f)) {
            Write-Output "skipped: $f is not built (run without --no-cargo)"
            exit 77
        }
    }
    $native = @(Get-NativeLibs $lib -NoCargo:(-not $cargo))
    $out = "out\plugins"
    New-Item -ItemType Directory -Force -Path "$out\folder\gauge", "$out\folder\meter", "$out\obj" | Out-Null
    $flags = @("/nologo", "/std:c11", "/W4", "/O2", "/MD", "/utf-8", "/D_CRT_SECURE_NO_WARNINGS", "/Iinclude", "/Iexamples\plugins\gauge")

    # the C plugin: a DLL next to its manifest (dynamic) ...
    Invoke-Tool $cc ($flags + @("/DRF_PLUGIN_DYNAMIC", "/LD", "examples\plugins\gauge\gauge.c", "/Fo$out\obj\", "/Fe$out\folder\gauge\gauge.dll", "/link") + $RuntimeLibs)
    Copy-Item "examples\plugins\gauge\gauge.rfplugin" "$out\folder\gauge\"
    # ... and an object file for apps that link it in (static)
    Invoke-Tool $cc ($flags + @("/c", "examples\plugins\gauge\gauge.c", "/Fo$out\gauge.obj"))

    # the Rust plugin: its DLL next to its manifest
    Copy-Item $meter "$out\folder\meter\"
    Copy-Item "examples\plugins\meter\meter.rfplugin" "$out\folder\meter\"

    # the example app, both ways
    Invoke-Tool $cc ($flags + @("examples\plugins\app\main.c", "/Fo$out\obj\", "/Fe$out\plugin_app.exe", "/link", $lib) + $native + $RuntimeLibs)
    Invoke-Tool $cc ($flags + @("/DRF_STATIC_PLUGINS", "examples\plugins\app\main.c", "$out\gauge.obj", "$out\rf_static_plugins.c", "/Fo$out\obj\", "/Fe$out\plugin_app_static.exe", "/link", $lib) + $native + $RuntimeLibs)
    Write-Output "built $out\plugin_app.exe and $out\plugin_app_static.exe"

    if ($test) {
        Invoke-WithEnv @{ RF_PLATFORM = "headless" } {
            Invoke-Tool ".\out\plugins\plugin_app_static.exe" @("--test")
            Invoke-Tool ".\out\plugins\plugin_app.exe" @("--test", "out\plugins\folder")
        }
    }
} finally {
    Pop-Location
}
exit 0
