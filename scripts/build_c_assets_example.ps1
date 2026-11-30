# Pack examples\c\assets into a C array and build examples\c\assets.c with it:
# one program that needs no files next to it. On Windows; the same as
# scripts/build_c_assets_example.sh.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build_c_assets_example.ps1
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CC names another one. The program is out\assets_c.exe.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $cc = Get-CompilerOrStop $env:CC
    Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-capi", "--features", "cpu-renderer")
    Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-bundle")
    $lib = Get-CLibrary $root
    $native = @(Get-NativeLibs $lib)
    New-Item -ItemType Directory -Force -Path "out" | Out-Null
    $bundle = Join-Path (Split-Path -Parent $lib) "rf-bundle.exe"
    Invoke-Tool $bundle @("pack", "examples/c/assets", "-o", "out/assets.c")
    Build-Example $cc "c11" @("examples\c\assets.c", "out\assets.c") "out\assets_c.exe" $lib $native
    Invoke-Tool ".\out\assets_c.exe"
} finally {
    Pop-Location
}
exit 0
