# Build the AngelScript example host (examples\angelscript) and run its
# headless test (no windows), on Windows. The same as
# scripts/build_angelscript_example.sh.
#
#   scripts\build_angelscript_example.ps1             build everything, run the test
#   scripts\build_angelscript_example.ps1 --no-test   only build out\angelscript\rf_as_host.exe
#   scripts\build_angelscript_example.ps1 --no-cargo  use the C library that is built already
#   scripts\build_angelscript_example.ps1 --no-fetch  do not download AngelScript
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_angelscript_example.ps1
#
# It builds the C library (cargo build --release -p rf-capi --features cpu-renderer), gets AngelScript
# (scripts\bootstrap_angelscript.ps1, pinned in third_party\angelscript.lock),
# builds it once into out\angelscript\, then the generated bindings
# (bindings\angelscript) and the host. When there is no C++ compiler, or
# AngelScript is not there and cannot be fetched, it prints "skipped: ..." and
# exits with 77, so a test that runs it can skip instead of fail.
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CXX names another one. JOBS is the number of files cl compiles at a time
# (4 when not set); clang-cl compiles one file at a time.
#
# Different from Linux: AngelScript is always built with AS_MAX_PORTABILITY.
# Its native calling conventions need an assembler file with MSVC, and the
# bindings use only the generic one.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$cargo = $true
$test = $true
$fetch = $true
foreach ($a in @(Get-ArgList $args)) {
    switch -CaseSensitive ($a) {
        "--no-cargo" { $cargo = $false }
        "--no-test" { $test = $false }
        "--no-fetch" { $fetch = $false }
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

    $as = "third_party\angelscript\sdk"
    if ($fetch) {
        $fetched = $false
        try {
            & (Join-Path $PSScriptRoot "bootstrap_angelscript.ps1")
            $fetched = ($LASTEXITCODE -eq 0)
        } catch {
            Write-Err ([string]$_)
        }
        if (-not $fetched) {
            Write-Output "skipped: AngelScript could not be fetched (run scripts\bootstrap_angelscript.ps1)"
            exit 77
        }
    }
    if (-not (Test-Path "$as\angelscript\include\angelscript.h")) {
        Write-Output "skipped: AngelScript is not in third_party\angelscript (run scripts\bootstrap_angelscript.ps1)"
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

    $defs = @("/DAS_MAX_PORTABILITY", "/D_CRT_SECURE_NO_WARNINGS")
    $flavor = "portable"
    $out = "out\angelscript"
    $version = "unknown"
    if (Test-Path "third_party\angelscript\.version") {
        $version = ([string](Get-Content "third_party\angelscript\.version" -TotalCount 1)).Trim()
    }
    $asobj = "$out\angelscript-$version-$flavor"
    $aslib = "$asobj\angelscript.lib"
    $jobs = "4"
    if ($env:JOBS) { $jobs = $env:JOBS }
    $addons = @(
        "scriptarray\scriptarray.cpp",
        "scriptstdstring\scriptstdstring.cpp",
        "scriptstdstring\scriptstdstring_utils.cpp",
        "scriptmath\scriptmath.cpp",
        "scripthelper\scripthelper.cpp"
    )
    # AngelScript is upstream code: /external:I with /external:W0 keeps its
    # warnings out of ours
    $inc = @(
        "/external:W0",
        "/external:I$as\angelscript\include",
        "/external:I$as\add_on\scriptarray",
        "/external:I$as\add_on\scriptstdstring",
        "/external:I$as\add_on\scriptmath",
        "/external:I$as\add_on\scripthelper",
        "/external:I$as\add_on",
        "/Iinclude",
        "/Ibindings\angelscript"
    )
    $common = @("/nologo", "/std:c++17", "/O2", "/MD", "/EHsc", "/utf-8") + $defs + $inc

    if (-not (Test-Path $aslib)) {
        Write-Output "building AngelScript $version ($flavor) into $asobj"
        New-Item -ItemType Directory -Force -Path $asobj | Out-Null
        $files = @(Get-ChildItem -Path "$as\angelscript\source" -Filter *.cpp | Sort-Object Name | ForEach-Object { "$as\angelscript\source\$($_.Name)" })
        foreach ($f in $addons) { $files += "$as\add_on\$f" }
        # each file to its own object, $jobs at a time (/MP; clang-cl takes one at a time)
        $parallel = @()
        if ((Split-Path -Leaf $cxx) -ieq "cl.exe") { $parallel = @("/MP$jobs") }
        Invoke-Tool $cxx ($common + $parallel + @("/c", "/Fo$asobj\") + $files)
        $objects = @(Get-ChildItem -Path $asobj -Filter *.obj | Sort-Object Name | ForEach-Object { "$asobj\$($_.Name)" })
        # lib.exe comes with cl; llvm-lib.exe is next to a clang-cl
        $ar = Find-Program "lib.exe"
        if (-not $ar) { $ar = Find-Program (Join-Path (Split-Path -Parent $cxx) "llvm-lib.exe") }
        if (-not $ar) { $ar = Find-Program "llvm-lib.exe" }
        if (-not $ar) {
            Write-Output "skipped: no lib.exe or llvm-lib.exe to make $aslib"
            exit 77
        }
        Invoke-Tool $ar (@("/nologo", "/OUT:$aslib") + $objects)
    }

    # the generated bindings and the host
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $flags = $common + @("/W4")
    $object = "$out\renderfi_as.obj"
    $stale = -not (Test-Path $object)
    if (-not $stale) {
        $built = (Get-Item $object).LastWriteTimeUtc
        $stale = ((Get-Item "bindings\angelscript\renderfi_as.cpp").LastWriteTimeUtc -gt $built) -or
            ((Get-Item "bindings\angelscript\renderfi_as.h").LastWriteTimeUtc -gt $built)
    }
    if ($stale) {
        Write-Output "building the bindings (bindings\angelscript\renderfi_as.cpp)"
        Invoke-Tool $cxx ($flags + @("/c", "bindings\angelscript\renderfi_as.cpp", "/Fo$object"))
    }
    Invoke-Tool $cxx ($flags + @("/c", "examples\angelscript\host.cpp", "/Fo$out\host.obj"))
    Invoke-Tool $cxx ($flags + @("/c", "examples\angelscript\completion.cpp", "/Fo$out\completion.obj"))
    Invoke-Tool $cxx (@("/nologo", "/MD", "$out\host.obj", "$out\completion.obj", $object, "/Fe$out\rf_as_host.exe", "/link", $aslib, $lib) + $native + $RuntimeLibs)
    Write-Output "built $out\rf_as_host.exe"

    # the example plugin in C as a DLL, for the test of native plugins
    New-Item -ItemType Directory -Force -Path "$out\plugins\gauge", "$out\obj" | Out-Null
    Invoke-Tool $cxx (@("/nologo", "/std:c11", "/W4", "/O2", "/MD", "/utf-8", "/D_CRT_SECURE_NO_WARNINGS", "/DRF_PLUGIN_DYNAMIC", "/Iinclude", "/Iexamples\plugins\gauge",
        "/LD", "/TC", "examples\plugins\gauge\gauge.c", "/Fo$out\obj\", "/Fe$out\plugins\gauge\gauge.dll", "/link") + $RuntimeLibs)
    Copy-Item "examples\plugins\gauge\gauge.rfplugin" "$out\plugins\gauge\"

    if ($test) {
        if (Test-Path "$out\work") { Remove-Item -Recurse -Force "$out\work" }
        Invoke-WithEnv @{ RF_PLATFORM = "headless"; RF_AS_WORK = "$out\work"; RF_AS_PLUGINS = "$out\plugins" } {
            Invoke-Tool ".\$out\rf_as_host.exe" @("--test", "examples/angelscript/scripts")
        }
    }
} finally {
    Pop-Location
}
exit 0
