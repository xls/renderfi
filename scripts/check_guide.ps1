# Build and run the C, C++ and Python code of docs\guide\c-and-bindings.md
# and the Python native widget of docs\guide\native-widgets.md, on Windows.
# The same as scripts/check_guide.sh.
# (The Rust code is run by `cargo test -p renderfi --test guide`.)
#
#   powershell -ExecutionPolicy Bypass -File scripts\check_guide.ps1
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CC and CXX name others. Python is python, python3 or the py launcher.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $cc = Get-CompilerOrStop $env:CC
    $cxx = Get-CompilerOrStop $env:CXX
    $python = Get-Python
    if (-not $python) {
        Write-Err "check_guide: Python 3 is not installed (python, python3 or py)"
        exit 1
    }
    Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-capi", "--features", "cpu-renderer")
    $lib = Get-CLibrary $root
    $native = @(Get-NativeLibs $lib)
    New-Item -ItemType Directory -Force -Path "out" | Out-Null
    Build-Example $cc "c11" @("examples\c\guide.c") "out\guide_c.exe" $lib $native
    Invoke-Tool ".\out\guide_c.exe"
    Build-Example $cxx "c++20" @("examples\cpp\guide.cpp") "out\guide_cpp.exe" $lib $native
    Invoke-Tool ".\out\guide_cpp.exe"
    Invoke-Tool $python @("examples/python/guide.py")
    Invoke-Tool $python @("examples/python/widget.py")
    Invoke-Tool $python @("examples/python/window.py", "--test")
    Invoke-Tool $python @("examples/python/async_fetch.py")
    Invoke-Tool $python @("examples/python/intl.py")
    Invoke-Tool $python @("examples/python/hello.py")
    Invoke-Tool $python @("examples/python/terminal.py")
} finally {
    Pop-Location
}
exit 0
