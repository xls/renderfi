# Get the third-party code renderfi builds with (Windows PowerShell): today
# only fatmap, the CPU renderer (C). The same as scripts/bootstrap.sh: clone
# the repository named in third_party/fatmap.lock into third_party/fatmap and
# check out the pinned commit.
#
#   powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$lock = Join-Path $root "third_party/fatmap.lock"
$dir = Join-Path $root "third_party/fatmap"
$lines = Get-Content $lock
$url = ($lines | Where-Object { $_ -match '^url\s*=' }) -replace '^url\s*=\s*', ''
$commit = ($lines | Where-Object { $_ -match '^commit\s*=' }) -replace '^commit\s*=\s*', ''
if (-not (Test-Path (Join-Path $dir ".git"))) {
    git clone --quiet $url $dir
    if ($LASTEXITCODE -ne 0) { exit 1 }
}
if (git -C $dir status --porcelain) {
    Write-Error "third_party/fatmap has local changes; commit or remove them first"
}
# (what git prints as an error would stop the script while the setting is "Stop")
$ErrorActionPreference = "Continue"
git -C $dir cat-file -e "$commit^{commit}" 2>$null
$ErrorActionPreference = "Stop"
if ($LASTEXITCODE -ne 0) {
    git -C $dir fetch --quiet origin
    if ($LASTEXITCODE -ne 0) { exit 1 }
}
git -C $dir checkout --quiet --detach $commit
if ($LASTEXITCODE -ne 0) { exit 1 }
Write-Output ("fatmap at " + (git -C $dir log -1 --format='%h %s'))
