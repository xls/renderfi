# Get AngelScript for the example script host (examples/angelscript), on
# Windows. The same as scripts/bootstrap_angelscript.sh: it downloads the SDK
# zip named in third_party/angelscript.lock, checks its SHA-256 and unpacks it
# into third_party/angelscript (git-ignored). Nothing happens when that
# version is there already. It needs nothing but PowerShell.
#
#   powershell -ExecutionPolicy Bypass -File scripts\bootstrap_angelscript.ps1
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$lock = Join-Path $root "third_party\angelscript.lock"
$dir = Join-Path $root "third_party\angelscript"
$lines = @(Get-Content $lock)
$url = [string](($lines | Where-Object { $_ -match '^url\s*=' }) -replace '^url\s*=\s*', '')
$version = [string](($lines | Where-Object { $_ -match '^version\s*=' }) -replace '^version\s*=\s*', '')
$sha = [string](($lines | Where-Object { $_ -match '^sha256\s*=' }) -replace '^sha256\s*=\s*', '')

$mark = Join-Path $dir ".version"
if ((Test-Path $mark) -and ([string](Get-Content $mark -TotalCount 1)).Trim() -eq $version) {
    Write-Output "angelscript $version is there"
    exit 0
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("rf-angelscript-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    $zip = Join-Path $tmp "angelscript.zip"
    try {
        # Windows PowerShell 5 does not use TLS 1.2 by itself, and its progress bar is slow
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        $ProgressPreference = "SilentlyContinue"
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    } catch {
        Write-Err "bootstrap_angelscript: the download of $url failed: $($_.Exception.Message)"
        exit 1
    }
    $got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($got -ne $sha) {
        Write-Err "bootstrap_angelscript: the download has SHA-256 $got, the lock file wants $sha"
        exit 1
    }
    $unpacked = Join-Path $tmp "x"
    Expand-Archive -Path $zip -DestinationPath $unpacked
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    # (a copy: the temporary folder can be on another drive)
    Copy-Item -Recurse -Path (Join-Path $unpacked "sdk") -Destination (Join-Path $dir "sdk")
    Set-Content -Path $mark -Value $version -Encoding ASCII
    Write-Output "angelscript $version in third_party/angelscript"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
exit 0
