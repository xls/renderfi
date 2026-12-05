# Build the QuickJS example host (examples\quickjs: JavaScript and
# TypeScript) and run its headless test (no windows), on Windows. The same as
# scripts/build_quickjs_example.sh.
#
#   scripts\build_quickjs_example.ps1             build everything, run the test
#   scripts\build_quickjs_example.ps1 --no-test   only build out\quickjs\rf_qjs_host.exe
#   scripts\build_quickjs_example.ps1 --no-cargo  use the C library that is built already
#   scripts\build_quickjs_example.ps1 --no-fetch  do not download QuickJS
#   scripts\build_quickjs_example.ps1 --bench     build, then run the benchmark
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_quickjs_example.ps1
#
# It builds the C library (cargo build --release -p rf-capi --features cpu-renderer), gets QuickJS
# (scripts\bootstrap_quickjs.ps1, pinned in third_party\quickjs.lock), builds
# it once into out\quickjs\, then the generated bindings (bindings\quickjs) and
# the host. When there is no compiler, or QuickJS is not there and cannot be
# fetched, it prints "skipped: ..." and exits with 77, so a test that runs it
# can skip instead of fail.
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CXX names another one. QuickJS is C11 with atomics: cl needs
# /experimental:c11atomics, which this script passes. The network part of
# the test (a local HTTP server) needs POSIX sockets and is skipped here.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$cargo = $true
$test = $true
$fetch = $true
$bench = $false
foreach ($a in @(Get-ArgList $args)) {
    switch -CaseSensitive ($a) {
        "--no-cargo" { $cargo = $false }
        "--no-test" { $test = $false }
        "--no-fetch" { $fetch = $false }
        "--bench" { $bench = $true; $test = $false }
        default {
            Write-Err "unknown option $a"
            exit 2
        }
    }
}

Push-Location $root
try {
    $cxx = Get-Compiler $env:CXX
    if (-not $cxx) {
        $wanted = "clang-cl or cl"
        if ($env:CXX) { $wanted = $env:CXX }
        Write-Output "skipped: no C++ compiler ($wanted); set CXX to one"
        exit 77
    }

    $qjs = "third_party\quickjs"
    if ($fetch) {
        $fetched = $false
        try {
            & (Join-Path $PSScriptRoot "bootstrap_quickjs.ps1")
            $fetched = ($LASTEXITCODE -eq 0)
        } catch {
            Write-Err ([string]$_)
        }
        if (-not $fetched) {
            Write-Output "skipped: QuickJS could not be fetched (run scripts\bootstrap_quickjs.ps1)"
            exit 77
        }
    }
    if (-not (Test-Path "$qjs\quickjs-amalgam.c")) {
        Write-Output "skipped: QuickJS is not in third_party\quickjs (run scripts\bootstrap_quickjs.ps1)"
        exit 77
    }

    if ($cargo) {
        Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-capi", "--features", "cpu-renderer")
    }
    $lib = Get-CLibrary $root
    if (-not (Test-Path $lib)) {
        Write-Output "skipped: $lib is not built (cargo build --release -p rf-capi --features cpu-renderer)"
        exit 77
    }
    $native = @(Get-NativeLibs $lib -NoCargo:(-not $cargo))
    if ($native.Count -eq 0) {
        Write-Output "skipped: the list of system libraries of $lib is not there (run once without --no-cargo)"
        exit 77
    }

    $out = "out\quickjs"
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $version = "unknown"
    if (Test-Path "$qjs\.version") {
        $version = ([string](Get-Content "$qjs\.version" -TotalCount 1)).Trim()
    }
    $qobj = "$out\quickjs-$version.obj"
    if (-not (Test-Path $qobj)) {
        Write-Output "building QuickJS $version into $qobj"
        $c11 = @("/std:c11", "/experimental:c11atomics")
        if ((Split-Path -Leaf $cxx) -ieq "clang-cl.exe") { $c11 = @("/clang:-std=c11") }
        Invoke-Tool $cxx (@("/nologo", "/O2", "/MD", "/utf-8", "/w", "/D_CRT_SECURE_NO_WARNINGS", "/TC") + $c11 + @("/c", "$qjs\quickjs-amalgam.c", "/Fo$qobj"))
    }

    # the generated bindings and the host
    # QuickJS is upstream code: /external:I with /external:W0 keeps its warnings out of ours
    $inc = @("/external:W0", "/external:I$qjs", "/Iinclude", "/Ibindings\quickjs", "/Iexamples\quickjs")
    $flags = @("/nologo", "/std:c++17", "/O2", "/MD", "/EHsc", "/utf-8", "/W4", "/D_CRT_SECURE_NO_WARNINGS") + $inc
    $object = "$out\renderfi_qjs.obj"
    $stale = -not (Test-Path $object)
    if (-not $stale) {
        $built = (Get-Item $object).LastWriteTimeUtc
        $stale = ((Get-Item "bindings\quickjs\renderfi_qjs.cpp").LastWriteTimeUtc -gt $built) -or
            ((Get-Item "bindings\quickjs\renderfi_qjs.h").LastWriteTimeUtc -gt $built)
    }
    if ($stale) {
        Write-Output "building the bindings (bindings\quickjs\renderfi_qjs.cpp)"
        Invoke-Tool $cxx ($flags + @("/c", "bindings\quickjs\renderfi_qjs.cpp", "/Fo$object"))
    }
    $objects = @()
    foreach ($f in @("host", "test", "completion", "tsparse")) {
        Invoke-Tool $cxx ($flags + @("/c", "examples\quickjs\$f.cpp", "/Fo$out\$f.obj"))
        $objects += "$out\$f.obj"
    }
    Invoke-Tool $cxx (@("/nologo", "/MD") + $objects + @($object, $qobj, "/Fe$out\rf_qjs_host.exe", "/link", $lib) + $native + $RuntimeLibs)
    Write-Output "built $out\rf_qjs_host.exe"

    if ($test) {
        if (Test-Path "$out\work") { Remove-Item -Recurse -Force "$out\work" }
        Invoke-WithEnv @{ RF_PLATFORM = "headless"; RF_QJS_WORK = "$out\work" } {
            Invoke-Tool ".\$out\rf_qjs_host.exe" @("--test", "examples/quickjs/scripts")
        }
    }
    if ($bench) {
        Invoke-WithEnv @{ RF_PLATFORM = "headless" } {
            Invoke-Tool ".\$out\rf_qjs_host.exe" @("--bench")
        }
    }
} finally {
    Pop-Location
}
exit 0
