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
Write-Output "templates: app and plugin build and pass their tests"
exit 0
