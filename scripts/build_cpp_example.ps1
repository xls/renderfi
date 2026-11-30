# Build and run the C++ examples (examples\cpp) against the static C library,
# on Windows. The same as scripts/build_cpp_example.sh.
# The header is C++17; hello, board and guide use C++20 designated
# initializers (`ui.renderToImage({.path = out, .width = 560, .height = 180})`).
#
#   powershell -ExecutionPolicy Bypass -File scripts\build_cpp_example.ps1
#
# The compiler is clang-cl or cl, found by itself (scripts\win_common.ps1);
# CXX names another one. The programs are out\<name>_cpp.exe.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $cxx = Get-CompilerOrStop $env:CXX
    Invoke-Tool cargo @("build", "-q", "--release", "-p", "rf-capi", "--features", "cpu-renderer")
    $lib = Get-CLibrary $root
    $native = @(Get-NativeLibs $lib)
    New-Item -ItemType Directory -Force -Path "out" | Out-Null
    Build-Example $cxx "c++20" @("examples\cpp\hello.cpp") "out\hello_cpp.exe" $lib $native
    Invoke-Tool ".\out\hello_cpp.exe"
    # a native widget written in C++ (rf::NativeWidget)
    Build-Example $cxx "c++17" @("examples\cpp\scope.cpp") "out\scope_cpp.exe" $lib $native
    Invoke-Tool ".\out\scope_cpp.exe"
    # native widgets that place their children and lay out text
    Build-Example $cxx "c++20" @("examples\cpp\board.cpp") "out\board_cpp.exe" $lib $native
    Invoke-Tool ".\out\board_cpp.exe"
    # a UI made in code, with no markup
    Build-Example $cxx "c++20" @("examples\cpp\code_only.cpp") "out\code_only_cpp.exe" $lib $native
    Invoke-Tool ".\out\code_only_cpp.exe"
    # a native widget that follows CSS, with the checklist of native widgets
    Build-Example $cxx "c++20" @("examples\cpp\dial.cpp") "out\dial_cpp.exe" $lib $native
    Invoke-Tool ".\out\dial_cpp.exe"
    # a window with widgets and the run loop (here headless and short; run
    # out\window_cpp.exe to see the window)
    Build-Example $cxx "c++17" @("examples\cpp\window.cpp") "out\window_cpp.exe" $lib $native
    Invoke-WithEnv @{ RF_PLATFORM = "headless"; RF_AUTOCLOSE_MS = "200" } {
        Invoke-Tool ".\out\window_cpp.exe"
    }
} finally {
    Pop-Location
}
exit 0
