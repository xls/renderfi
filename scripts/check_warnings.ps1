# Build everything the repository has with warnings as errors, and fail on
# any warning, on Windows. The same as scripts/check_warnings.sh: rustc and
# rustdoc with "-D warnings", cargo's own warnings, build scripts
# (cargo:warning) and the C and C++ compilers (/W4 /WX).
#
# Usage: scripts\check_warnings.ps1 [step...]
#   scripts\check_warnings.ps1             every step
#   scripts\check_warnings.ps1 rust c      only these steps
#
# The steps: rust, doc, features, cross, templates, ssh, c (check_warnings.sh
# says what each does). On Windows, `cross` is the web and Android checks:
# the Windows code is the code of the rust step, and check-apple.sh and
# check_windows.sh have no twins. The C step needs clang-cl or cl (found by
# itself, scripts\win_common.ps1; CC names another one).
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\check_warnings.ps1
#
# The builds go to <target>\warnings (CARGO_TARGET_DIR or target). Each step
# writes its output to <target>\warnings\logs\<step>.log.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$argv = @(Get-ArgList $args)
$steps = @("rust", "doc", "features", "cross", "templates", "ssh", "c")
if ($argv.Count -gt 0) { $steps = $argv }

$base = $env:CARGO_TARGET_DIR
if (-not $base) { $base = Join-Path $root "target" }
$target = Join-Path $base "warnings"
$logs = Join-Path $target "logs"
New-Item -ItemType Directory -Force -Path $logs | Out-Null
$env:CARGO_TARGET_DIR = $target
$env:RUSTFLAGS = "-D warnings"
$env:RUSTDOCFLAGS = "-D warnings"
$script:failed = @()

# Run a command with its output in a log; it fails when the command fails or
# prints a warning.
function Invoke-Step([string]$Name, [string]$Exe, [string[]]$Arguments) {
    $log = Join-Path $logs "$Name.log"
    Write-Output "== ${Name}: $Exe $($Arguments -join ' ')"
    $ErrorActionPreference = "Continue"
    $lines = @(& $Exe @Arguments 2>&1 | ForEach-Object { [string]$_ })
    $code = $LASTEXITCODE
    $ErrorActionPreference = "Stop"
    Set-Content -Path $log -Value $lines -Encoding UTF8
    $warnings = @($lines | Where-Object { $_ -match "warning(\[[^\]]*\])?:|warning [A-Z]+[0-9]+:" })
    if ($code -ne 0) {
        $lines | Select-Object -Last 40 | ForEach-Object { Write-Output $_ }
        Write-Output "FAILED: $Name (all of it in $log)"
        $script:failed += $Name
    } elseif ($warnings.Count -gt 0) {
        $warnings | ForEach-Object { Write-Output $_ }
        Write-Output "FAILED: $Name prints warnings (all of it in $log)"
        $script:failed += $Name
    }
}

$powershell = (Get-Process -Id $PID).Path
function Invoke-Script([string]$Name, [string]$Script, [string[]]$Arguments = @()) {
    Invoke-Step $Name $powershell (@("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", (Join-Path $PSScriptRoot $Script)) + $Arguments)
}

# Compile one file, no linking: /Zs checks it and writes nothing.
function Invoke-Compile([string]$Name, [string]$Compiler, [string[]]$Arguments) {
    Invoke-Step "c-$Name" $Compiler (@("/nologo", "/W4", "/WX", "/utf-8", "/D_CRT_SECURE_NO_WARNINGS", "/Zs") + $Arguments)
}

Push-Location $root
try {
    foreach ($step in $steps) {
        switch -CaseSensitive ($step) {
            "rust" {
                Invoke-Step "rust-check" cargo @("check", "--workspace", "--all-targets")
                Invoke-Step "rust-release" cargo @("build", "--release", "--workspace", "--all-targets")
            }
            "doc" {
                Invoke-Step "doc" cargo @("doc", "--workspace", "--no-deps")
            }
            "features" {
                Invoke-Script "features" "check_features.ps1"
            }
            "cross" {
                Invoke-Script "cross-web" "check_web.ps1" @("check")
                Invoke-Script "cross-android" "check_android.ps1" @("check")
            }
            "templates" {
                foreach ($t in "app", "plugin") {
                    Invoke-Step "template-$t" cargo @("build", "--release", "--all-targets", "--manifest-path", "templates\$t\Cargo.toml", "--target-dir", (Join-Path $target "templates"))
                }
            }
            "ssh" {
                $manifest = "examples\ssh-client\Cargo.toml"
                $ErrorActionPreference = "Continue"
                & cargo fetch -q --manifest-path $manifest 2>$null | Out-Null
                $fetched = $LASTEXITCODE -eq 0
                $ErrorActionPreference = "Stop"
                if ($fetched) {
                    Invoke-Step "ssh-client" cargo @("build", "--release", "--all-targets", "--manifest-path", $manifest, "--target-dir", (Join-Path $target "ssh-client"))
                } else {
                    Write-Output "== ssh-client: skipped (its crates cannot be fetched)"
                }
            }
            "c" {
                $cc = Get-CompilerOrStop $env:CC
                foreach ($f in Get-ChildItem "examples\c\*.c") {
                    Invoke-Compile $f.Name $cc @("/std:c11", "/Iinclude", "/Iscripts\windows", $f.FullName)
                }
                foreach ($f in Get-ChildItem "examples\cpp\*.cpp") {
                    Invoke-Compile $f.Name $cc @("/std:c++20", "/EHsc", "/permissive-", "/Iinclude", "/Iscripts\windows", $f.FullName)
                }
                $plugin = @("/std:c11", "/Iinclude", "/Iexamples\plugins\gauge")
                Invoke-Compile "gauge" $cc ($plugin + @("/DRF_PLUGIN_DYNAMIC", "examples\plugins\gauge\gauge.c"))
                Invoke-Compile "plugin-app" $cc ($plugin + @("examples\plugins\app\main.c"))
                Invoke-Compile "plugin-app-static" $cc ($plugin + @("/DRF_STATIC_PLUGINS", "examples\plugins\app\main.c"))
                $as = "third_party\angelscript\sdk"
                if (Test-Path "$as\angelscript\include\angelscript.h") {
                    $inc = @("/std:c++17", "/EHsc", "/DAS_MAX_PORTABILITY", "/external:W0", "/external:I$as\angelscript\include", "/external:I$as\add_on\scriptarray", "/external:I$as\add_on\scriptstdstring",
                        "/external:I$as\add_on\scriptmath", "/external:I$as\add_on\scripthelper", "/external:I$as\add_on", "/Iinclude", "/Ibindings\angelscript")
                    foreach ($f in "bindings\angelscript\renderfi_as.cpp", "examples\angelscript\host.cpp", "examples\angelscript\completion.cpp") {
                        Invoke-Compile ("as-" + (Split-Path -Leaf $f)) $cc ($inc + @($f))
                    }
                } else {
                    Write-Output "== AngelScript host: skipped (scripts\bootstrap_angelscript.ps1 gets AngelScript)"
                }
                if (Test-Path "third_party\quickjs\quickjs-amalgam.c") {
                    $inc = @("/std:c++17", "/EHsc", "/external:W0", "/external:Ithird_party\quickjs", "/Iinclude", "/Ibindings\quickjs", "/Iexamples\quickjs")
                    foreach ($f in "bindings\quickjs\renderfi_qjs.cpp", "examples\quickjs\host.cpp", "examples\quickjs\test.cpp", "examples\quickjs\completion.cpp", "examples\quickjs\tsparse.cpp") {
                        Invoke-Compile ("qjs-" + (Split-Path -Leaf $f)) $cc ($inc + @($f))
                    }
                } else {
                    Write-Output "== QuickJS host: skipped (scripts\bootstrap_quickjs.ps1 gets QuickJS)"
                }
            }
            default {
                Write-Err "unknown step $step (rust doc features cross templates ssh c)"
                exit 2
            }
        }
    }
} finally {
    Pop-Location
}

if ($script:failed.Count -gt 0) {
    Write-Output "check_warnings: FAILED: $($script:failed -join ' ')"
    exit 1
}
Write-Output "check_warnings: no warnings"
exit 0
