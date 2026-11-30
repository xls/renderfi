# Build and run a C example against the static C library, on Windows. The
# same as scripts/build_c_example.sh.
#   scripts\build_c_example.ps1          examples\c\hello.c (headless, a PNG)
#   scripts\build_c_example.ps1 window   examples\c\window.c (a real window;
#                                        RF_AUTOCLOSE_MS=2000 closes it)
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_c_example.ps1
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CC names another one. The program is out\<name>_c.exe.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$argv = @(Get-ArgList $args)
$name = "hello"
if ($argv.Count -gt 0) { $name = $argv[0] }
Push-Location $root
try {
    $cc = Get-CompilerOrStop $env:CC
    Invoke-Tool cargo @("build", "-q", "--release", "--features", "rf-capi/cpu-renderer", "-p", "rf-capi")
    $lib = Get-CLibrary $root
    $native = @(Get-NativeLibs $lib)
    New-Item -ItemType Directory -Force -Path "out" | Out-Null
    Build-Example $cc "c11" @("examples\c\$name.c") "out\${name}_c.exe" $lib $native
    Invoke-Tool ".\out\${name}_c.exe"
} finally {
    Pop-Location
}
exit 0
