# Build and test the templates (templates\app and templates\plugin), on
# Windows. The same as scripts/check_templates.sh.
#
#   powershell -ExecutionPolicy Bypass -File scripts\check_templates.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\check_templates.ps1 clippy
#
# The app's tests draw with the CPU renderer: run scripts\bootstrap.cmd once.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$base = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$target = Join-Path $base "templates"
foreach ($t in @("app", "plugin")) {
    $manifest = Join-Path $root "templates\$t\Cargo.toml"
    Invoke-Tool cargo @("test", "-q", "--release", "--manifest-path", $manifest, "--target-dir", $target)
    if ($args.Count -gt 0 -and $args[0] -eq "clippy") {
        Invoke-Tool cargo @("clippy", "-q", "--release", "--all-targets", "--manifest-path", $manifest, "--target-dir", $target, "--", "-D", "warnings")
    }
}
# the app on the phones: type-checked (nothing linked) when the Rust
# targets are there
$installed = @()
if (Find-Program "rustup.exe") { $installed = @(Invoke-Quiet rustup @("target", "list", "--installed")) }
$app =Join-Path $root "templates\app\Cargo.toml"
foreach ($t in @("aarch64-linux-android", "aarch64-apple-ios")) {
    if ($installed -contains $t) {
        Invoke-WithEnv @{ RF_CHECK_ONLY = "1" } {
            Invoke-Tool cargo @("check", "-q", "--release", "--target", $t, "--manifest-path", $app, "--target-dir", $target)
        }
        Write-Output "templates: the app type-checks for $t"
    }
}
Write-Output "templates: app and plugin build and pass their tests"
exit 0
