# Build the website (www.renderfi.com) on Windows. The same as
# scripts/build_pages.sh: the landing page of site\ and every app of
# site\apps.txt for the web, under demos\.
#
#   scripts\build_pages.ps1              # every app of the list
#   scripts\build_pages.ps1 showcase     # only these apps (folders of the list)
#   scripts\build_pages.ps1 --site-only  # only the pages; the apps of an
#                                        # earlier build (out\web) stay
#   python scripts\serve_web.py out\pages   # then open http://localhost:8000/
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_pages.ps1
#
# Writes out\pages\ with:
#   index.html, style.css, CNAME   the landing page (site\, by site\build.py)
#   images\                        the pictures of docs\images
#   demos\index.html               the demos page, a card per app
#   demos\<folder>\                each app as scripts\build_web.ps1 builds it
#
# An app marked "required" in the list must build, or the script fails. An
# app marked "optional" that does not build is left out, with a warning.
# The workflow .github\workflows\web-demos.yml runs build_pages.sh and puts
# out/pages on GitHub Pages, so a local build is the same as the site.
#
# It needs what scripts\build_web.ps1 needs (a Rust toolchain with the
# wasm32-unknown-unknown target; wasm-opt when installed) and Python. It
# does not need fatmap (the CPU renderer): the web build has no CPU
# renderer.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$only = @(Get-ArgList $args)
$python = Find-Program "python3.exe"
if (-not $python) { $python = Find-Program "python.exe" }
if (-not $python) {
    Write-Err "build_pages: Python is missing"
    exit 1
}
# this PowerShell, to run build_web.ps1 with its output in a file
$powershell = (Get-Process -Id $PID).Path

Push-Location $root
try {
    New-Item -ItemType Directory -Force -Path "out\web" | Out-Null
    $list = @(Invoke-Quiet $python @("site\build.py", "list"))
    if ($LASTEXITCODE -ne 0) {
        Write-Err "build_pages: site\apps.txt has an error (python site\build.py list says why)"
        exit 1
    }
    $skipped = @()
    $site_only = ($only.Count -gt 0 -and $only[0] -eq "--site-only")
    foreach ($line in $list) {
        if ($site_only) { break }
        $words = @($line.Trim() -split "\s+")
        if ($words.Count -ne 3) { continue }
        $folder = $words[0]
        $package = $words[1]
        $need = $words[2]
        if ($only.Count -gt 0 -and -not ($only -contains $folder)) { continue }
        Write-Output "== $folder ($package, $need)"
        # (an old build must not stand in for a failed one)
        if (Test-Path "out\web\$folder") { Remove-Item -Recurse -Force "out\web\$folder" }
        $log = "out\web\$folder.build.log"
        # build_web.ps1 in a PowerShell of its own: cmd writes all it prints to the log
        $script = Join-Path $PSScriptRoot "build_web.ps1"
        $cmdline = "`"$powershell`" -NoProfile -ExecutionPolicy Bypass -File `"$script`" $package $package > `"$log`" 2>&1"
        # (cmd takes away the outer quotes that PowerShell puts around the line)
        Invoke-WithEnv @{ RF_WEB_NAME = $folder } { cmd /s /c $cmdline }
        if ($LASTEXITCODE -eq 0) {
            Get-Content $log | Select-Object -Last 2 | Select-Object -First 1
        } elseif ($need -eq "optional") {
            if (Test-Path "out\web\$folder") { Remove-Item -Recurse -Force "out\web\$folder" }
            Get-Content $log | Select-Object -Last 20
            Write-Output "build_pages: $folder does not build; it is left out of the site (log: $log)"
            $skipped += $folder
        } else {
            Get-Content $log
            Write-Err "build_pages: $folder does not build (log: $log)"
            exit 1
        }
    }

    Invoke-Tool $python @("site\build.py", "make", "out\web", "out\pages")
    if ($skipped.Count -gt 0) { Write-Output ("build_pages: left out: " + ($skipped -join " ")) }
    Write-Output "build_pages: python scripts\serve_web.py out\pages   # then open http://localhost:8000/"
} finally {
    Pop-Location
}
exit 0
