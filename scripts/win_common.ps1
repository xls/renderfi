# Shared by the PowerShell scripts of this folder (Windows). A script reads it
# with
#
#   . (Join-Path $PSScriptRoot "win_common.ps1")
#
# It has no .sh twin: it holds what a Unix shell and its tools do by
# themselves (stop at a failed command, find cc) and what only Windows needs
# (Visual Studio, the list of system libraries to link).
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# Print a line on the error stream. (Write-Error would stop the script.)
function Write-Err([string]$Text) {
    [Console]::Error.WriteLine($Text)
}

# The arguments of a script as plain strings. PowerShell makes an array of
# `a,b` (as in `--features a,b`): this puts the comma back.
function Get-ArgList($List) {
    $out = @()
    foreach ($a in $List) {
        if ($a -is [array]) { $out += ($a -join ",") } else { $out += [string]$a }
    }
    return $out
}

# Run a program. When it fails, the script ends with the program's exit code
# (what `set -e` does in the .sh scripts).
function Invoke-Tool {
    param([string]$Exe, [string[]]$Arguments = @())
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

# Run a program and give its output; what it prints as errors is dropped
# (`2>/dev/null`). The caller looks at $LASTEXITCODE. The error stream of a
# program stops a script whose $ErrorActionPreference is "Stop", so it is
# "Continue" in here.
function Invoke-Quiet {
    param([string]$Exe, [string[]]$Arguments = @())
    $ErrorActionPreference = "Continue"
    & $Exe @Arguments 2>$null
}

# Run a block with environment variables set, and put the old values back
# after it (`NAME=value command` in the .sh scripts). The block sees the
# variables of its script, but not ones with the names used in here.
function Invoke-WithEnv {
    param([hashtable]$EnvVars, [scriptblock]$EnvBody)
    $envOld = @{}
    foreach ($envName in @($EnvVars.Keys)) {
        $envOld[$envName] = [Environment]::GetEnvironmentVariable($envName)
        [Environment]::SetEnvironmentVariable($envName, [string]$EnvVars[$envName])
    }
    try {
        & $EnvBody
    } finally {
        foreach ($envName in @($envOld.Keys)) {
            [Environment]::SetEnvironmentVariable($envName, $envOld[$envName])
        }
    }
}

# The full path of a program on PATH (or of a path to a program), or $null.
function Find-Program([string]$Name) {
    $found = @(Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue)
    if ($found.Count -gt 0) { return $found[0].Path }
    return $null
}

# The folder of the newest Visual Studio (or Build Tools) with the C++ tools,
# from vswhere.exe, or $null. The same search as crates/fatmap-sys/build.rs.
function Get-VisualStudio {
    $programs = ${env:ProgramFiles(x86)}
    if (-not $programs) { $programs = $env:ProgramFiles }
    if (-not $programs) { return $null }
    $vswhere = Join-Path $programs "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $null }
    $found = @(& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    if ($LASTEXITCODE -ne 0 -or $found.Count -eq 0) { return $null }
    $folder = ([string]$found[0]).Trim()
    if (-not $folder) { return $null }
    return $folder
}

# Load PATH, INCLUDE, LIB and LIBPATH of a Visual Studio developer prompt
# into this session (vcvarsall.bat prints them). Gives $true when it worked.
function Import-VisualStudioEnv([string]$VisualStudio) {
    $vcvars = Join-Path $VisualStudio "VC\Auxiliary\Build\vcvarsall.bat"
    if (-not (Test-Path $vcvars)) { return $false }
    # the host is x64 (or arm64, which runs the x64 tools)
    $arch = "x64"
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $arch = "x64_arm64" }
    # cmd takes away the outer quotes; the inner ones keep a path with spaces whole
    $lines = @(cmd /s /c "`"$vcvars`" $arch >nul 2>&1 && set")
    if ($LASTEXITCODE -ne 0) { return $false }
    foreach ($line in $lines) {
        $at = $line.IndexOf("=")
        if ($at -le 0) { continue }
        $name = $line.Substring(0, $at)
        if (@("PATH", "INCLUDE", "LIB", "LIBPATH", "VSCMD_ARG_TGT_ARCH", "VSCMD_ARG_HOST_ARCH") -contains $name.ToUpperInvariant()) {
            [Environment]::SetEnvironmentVariable($name, $line.Substring($at + 1))
        }
    }
    return $true
}

# The machine the Rust library is built for, as Visual Studio names its
# library folders: x64, or arm64 on an ARM64 Windows.
function Get-TargetArch {
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { return "arm64" }
    return "x64"
}

# True when the folders in LIB hold the C and C++ runtime libraries that
# /MD needs (ucrt.lib, vcruntime.lib, msvcprt.lib) for the target machine.
# A "Developer Command Prompt" is x86 by default: its LIB has the 32-bit
# libraries, the linker skips them for x64 objects (warning LNK4272), and the
# link then misses strlen, memcpy and operator delete.
function Test-RuntimeLibs {
    $arch = Get-TargetArch
    if ($env:VSCMD_ARG_TGT_ARCH -and $env:VSCMD_ARG_TGT_ARCH -ine $arch) { return $false }
    $dirs = @(([string]$env:LIB) -split ";" | Where-Object { $_ -match "[\\/]$arch([\\/]|$)" })
    foreach ($lib in "ucrt.lib", "vcruntime.lib", "msvcprt.lib") {
        $found = $false
        foreach ($d in $dirs) { if (Test-Path (Join-Path $d $lib)) { $found = $true; break } }
        if (-not $found) { return $false }
    }
    return $true
}

# The libraries of the C and C++ runtime that /MD code links against. Named
# on the link line as well, so a missing one is a clear "cannot open" error
# instead of hundreds of unresolved symbols.
$RuntimeLibs = @("msvcrt.lib", "vcruntime.lib", "ucrt.lib", "msvcprt.lib")

# The compiler for the C and C++ examples, as a full path, or $null when
# there is none. It is one that takes the options of cl: $FromEnv (the value
# of CC or CXX) when that is set, else clang-cl (on PATH, in Visual Studio,
# in C:\Program Files\LLVM), else cl.
#
# Outside a developer prompt (no cl on PATH) this loads the environment of
# the newest Visual Studio first, so the compiler finds the headers and the
# linker. Those variables stay in a PowerShell session that runs the script.
function Get-Compiler([string]$FromEnv) {
    $studio = Get-VisualStudio
    # load Visual Studio's PATH, INCLUDE and LIB when cl is not found, or
    # when LIB does not reach the C runtime (a shell set up only half way:
    # the link then misses strlen, memcpy and operator delete)
    if ($studio -and (-not (Find-Program "cl.exe") -or -not (Test-RuntimeLibs))) {
        [void](Import-VisualStudioEnv $studio)
    }
    if (-not (Test-RuntimeLibs)) {
        Write-Err "the $(Get-TargetArch) C runtime libraries are not in LIB (an x86 Developer Command Prompt?): run from a plain prompt, an x64 Native Tools prompt, or set LIB for $(Get-TargetArch)"
    }
    if ($FromEnv) { return (Find-Program $FromEnv) }
    $cpu = "x64"
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $cpu = "ARM64" }
    $names = @("clang-cl.exe")
    if ($studio) { $names += (Join-Path $studio "VC\Tools\Llvm\$cpu\bin\clang-cl.exe") }
    if ($env:ProgramFiles) { $names += (Join-Path $env:ProgramFiles "LLVM\bin\clang-cl.exe") }
    $names += "cl.exe"
    foreach ($name in $names) {
        $path = Find-Program $name
        if ($path) { return $path }
    }
    return $null
}

# The static C library of a release build (cargo build --release -p rf-capi --features cpu-renderer).
function Get-CLibrary([string]$Root) {
    $target = $env:CARGO_TARGET_DIR
    if (-not $target) { $target = Join-Path $Root "target" }
    return (Join-Path $target "release\renderfi_c.lib")
}

# The system libraries a program needs when it links the static C library
# (`-lpthread -ldl -lm` on Linux), as rustc names them: kernel32.lib,
# ws2_32.lib and so on. The list is kept in a file next to the library, and
# rustc is asked again when the library is newer than that file.
# With -NoCargo only the file is read; the answer is empty when there is none.
# Run it from the root of the repository.
function Get-NativeLibs {
    param([string]$Library, [switch]$NoCargo)
    $cache = "$Library.native-libs.txt"
    $fresh = (Test-Path $cache) -and (Test-Path $Library)
    if ($fresh -and -not $NoCargo) {
        $fresh = (Get-Item $cache).LastWriteTimeUtc -ge (Get-Item $Library).LastWriteTimeUtc
    }
    if ($fresh) {
        return @(([string](Get-Content $cache -TotalCount 1)) -split "\s+" | Where-Object { $_ })
    }
    if ($NoCargo) { return @() }
    foreach ($try in 1, 2) {
        # rustc prints the list as a note on the error stream; cmd joins the streams
        $lines = @(cmd /s /c "cargo rustc -q --release -p rf-capi --features cpu-renderer --lib --crate-type staticlib -- --print native-static-libs 2>&1")
        if ($LASTEXITCODE -ne 0) {
            foreach ($line in $lines) { Write-Err ([string]$line) }
            exit 1
        }
        $notes = @($lines | Where-Object { $_ -match "native-static-libs: " })
        if ($notes.Count -gt 0) {
            $list = ([string]$notes[$notes.Count - 1] -replace "^.*native-static-libs: ", "").Trim()
            Set-Content -Path $cache -Value $list -Encoding ASCII
            return @($list -split "\s+" | Where-Object { $_ })
        }
        # rustc prints the list only when it builds the crate: touch it so that it does
        (Get-Item "crates\rf-capi\src\lib.rs").LastWriteTime = Get-Date
    }
    Write-Err "rustc did not print the system libraries (native-static-libs)"
    exit 1
}

# Compile C or C++ files and link them with the static C library into a
# program. $Std is c11, c++17 or c++20. Run it from the root of the
# repository. The options are those of cl; clang-cl takes them too:
#   /W4                  -Wall -Wextra
#   /MD                  the C runtime the Rust library uses
#   /utf-8               the sources are UTF-8
#   /Iscripts\windows    a small <pthread.h> for the examples that start a thread
function Build-Example {
    param([string]$Compiler, [string]$Std, [string[]]$Sources, [string]$Exe, [string]$Library, [string[]]$NativeLibs = @())
    New-Item -ItemType Directory -Force -Path "out\obj" | Out-Null
    $list = @("/nologo", "/std:$Std", "/W4", "/O2", "/MD", "/utf-8", "/D_CRT_SECURE_NO_WARNINGS", "/Iinclude", "/Iscripts\windows")
    if ($Std -like "c++*") { $list += @("/EHsc", "/permissive-") }
    $list += $Sources
    $list += @("/Foout\obj\", "/Fe$Exe", "/link", $Library) + $RuntimeLibs
    $list += $NativeLibs
    Invoke-Tool $Compiler $list
}

# The compiler for the examples, or the end of the script with a message.
function Get-CompilerOrStop([string]$FromEnv) {
    $compiler = Get-Compiler $FromEnv
    if (-not $compiler) {
        Write-Err "no C/C++ compiler: install Visual Studio (or the Build Tools) with `"Desktop development with C++`", or set CC and CXX to clang-cl or cl"
        exit 1
    }
    return $compiler
}

# Python 3 as a full path (python, python3 or the py launcher), or $null.
function Get-Python {
    foreach ($name in "python.exe", "python3.exe", "py.exe") {
        $path = Find-Program $name
        if ($path) { return $path }
    }
    return $null
}
