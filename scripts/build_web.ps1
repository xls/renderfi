# Build a renderfi app for the web, on Windows. The same as
# scripts/build_web.sh.
#
#   scripts\build_web.ps1 <package> [binary] [cargo arguments]
#   scripts\build_web.ps1 showcase
#   scripts\build_web.ps1 game-hud
#   scripts\build_web.ps1 web-hello
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\build_web.ps1 showcase
#
# Writes out\web\<package>\ with:
#   index.html    the page (web\index.html with the package as its title)
#   renderfi.js   the loader (web\renderfi.js)
#   app.wasm      the program, for wasm32-unknown-unknown
#   assets\       the package's assets folder, when it has one (for apps
#                 that load files from the page with HttpAssets)
#   ...           the files the package lists in `web.files`, each line
#                 "<place in the page's folder> <file, from the package>"
# and prints the size of app.wasm, as it is and gzipped. (The gzipped size
# is from .NET's gzip: a little different from `gzip -9`.)
#
# Then: python scripts\serve_web.py out\web\<package>
#
# It builds the project of the folder it runs in: the renderfi workspace,
# or an app's own project (run renderfi's script from the app's folder;
# out\web goes there). A project without a `web` profile gets `release`.
#
# More arguments go to cargo (`--no-default-features`, `--features x`), and
# RF_WEB_NAME names the folder under out\web when it is not the package's
# name (two builds of one package).
#
# RF_WEB_PROFILE picks the Cargo profile (default `web`: optimized for size,
# see Cargo.toml; `release` builds faster). `wasm-opt` makes the file
# smaller still when it is installed; without it that step is skipped.
# See docs\platforms\web.md.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

# renderfi: the loader, the page and the helpers. The build is of the
# project of the folder the script runs in (the renderfi workspace or an
# app's own project), and out\web goes there.
$root = Split-Path -Parent $PSScriptRoot
$here = (Get-Location).Path
$argv = @(Get-ArgList $args)
if ($argv.Count -eq 0 -or -not $argv[0]) {
    Write-Err "usage: scripts\build_web.ps1 <package> [binary] [cargo arguments]"
    exit 2
}
$package = $argv[0]
$binary = $package
if ($argv.Count -gt 1) { $binary = $argv[1] }
$rest = @()
if ($argv.Count -gt 2) { $rest = @($argv[2..($argv.Count - 1)]) }
$name = $package
if ($env:RF_WEB_NAME) { $name = $env:RF_WEB_NAME }
Push-Location $here
try {
    # the `web` profile is renderfi's (Cargo.toml); another project may have none
    $root_manifest = (Invoke-Quiet cargo @("locate-project", "--workspace", "--message-format", "plain")) -join ""
    $profile_name = "release"
    if ($env:RF_WEB_PROFILE) {
        $profile_name = $env:RF_WEB_PROFILE
    } elseif (Select-String -Quiet -Pattern '^\[profile\.web\]' -Path $root_manifest) {
        $profile_name = "web"
    }
    & (Join-Path $PSScriptRoot "web_env.ps1")
    if ($LASTEXITCODE -ne 0) { exit 1 }
    $web_target = $env:WEB_TARGET

    Invoke-Tool cargo (@("build", "--profile", $profile_name, "--target", $web_target, "-p", $package, "--bin", $binary) + $rest)

    # (the folder of a profile has the profile's name; `dev` is in `debug`)
    $meta = (Invoke-Quiet cargo @("metadata", "--no-deps", "--format-version", "1")) -join "`n"
    $target_dir = ($meta | ConvertFrom-Json).target_directory
    if ($env:CARGO_TARGET_DIR) { $target_dir = $env:CARGO_TARGET_DIR }
    $profile_dir = $profile_name
    if ($profile_name -eq "dev") { $profile_dir = "debug" }
    $built = Join-Path $target_dir "$web_target\$profile_dir\$binary.wasm"
    if (-not (Test-Path -PathType Leaf $built)) {
        Write-Err "build_web: $built is missing"
        exit 1
    }

    $out = "out\web\$name"
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $wasm_opt = Find-Program "wasm-opt.exe"
    if ($wasm_opt) {
        # the WebAssembly features rustc's wasm32 target uses by default:
        # wasm-opt rejects a file that uses features it was not told about
        Invoke-Tool $wasm_opt @("-Oz",
            "--enable-bulk-memory", "--enable-bulk-memory-opt", "--enable-nontrapping-float-to-int",
            "--enable-sign-ext", "--enable-mutable-globals", "--enable-multivalue", "--enable-reference-types",
            $built, "-o", "$out\app.wasm")
        Write-Output "build_web: wasm-opt -Oz"
    } else {
        Copy-Item -Force $built "$out\app.wasm"
        Write-Output "build_web: wasm-opt is not installed (the file stays as rustc made it)"
    }
    Copy-Item -Force (Join-Path $root "web\renderfi.js") "$out\renderfi.js"
    # (.NET reads and writes UTF-8 without a mark at the start; it needs full paths)
    $page = [IO.File]::ReadAllText((Join-Path $root "web\index.html"))
    $page = $page.Replace("<title>renderfi</title>", "<title>$name</title>")
    [IO.File]::WriteAllText((Join-Path $here "$out\index.html"), $page)

    # the package's folder, from Cargo
    $json = (Invoke-Quiet cargo @("metadata", "--no-deps", "--format-version", "1")) -join "`n"
    if ($LASTEXITCODE -ne 0) {
        Write-Err "build_web: cargo metadata failed"
        exit 1
    }
    $folder = $null
    foreach ($p in @(($json | ConvertFrom-Json).packages)) {
        if ($p.name -eq $package) { $folder = Split-Path -Parent $p.manifest_path }
    }
    if ($folder -and (Test-Path -PathType Container (Join-Path $folder "assets"))) {
        if (Test-Path "$out\assets") { Remove-Item -Recurse -Force "$out\assets" }
        Copy-Item -Recurse -Path (Join-Path $folder "assets") -Destination "$out\assets"
    }
    if ($folder -and (Test-Path -PathType Leaf (Join-Path $folder "web.files"))) {
        foreach ($line in @(Get-Content (Join-Path $folder "web.files"))) {
            if ($line.StartsWith("#")) { continue }
            # "<place> <file>": the file is the rest of the line
            $words = @($line.Trim() -split "\s+", 2)
            if ($words.Count -lt 2 -or -not $words[0]) { continue }
            $place = Join-Path $out $words[0]
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $place) | Out-Null
            Copy-Item -Force (Join-Path $folder $words[1]) $place
        }
    }

    # the list of apps for serve_web.py's default folder
    $list = '<!doctype html><meta charset="utf-8"><title>renderfi web builds</title><body style="font: 16px system-ui; margin: 2em"><h1>renderfi web builds</h1><ul>' + "`n"
    foreach ($dir in @(Get-ChildItem -Path "out\web" -Directory | Sort-Object Name)) {
        $app = $dir.Name
        $list += "<li><a href=`"$app/`">$app</a></li>`n"
    }
    $list += "</ul>`n"
    [IO.File]::WriteAllText((Join-Path $here "out\web\index.html"), $list)

    $wasm = Join-Path $here "$out\app.wasm"
    $raw = (Get-Item $wasm).Length
    $memory = New-Object IO.MemoryStream
    $gzip = New-Object IO.Compression.GZipStream($memory, [IO.Compression.CompressionLevel]::Optimal, $true)
    $bytes = [IO.File]::ReadAllBytes($wasm)
    $gzip.Write($bytes, 0, $bytes.Length)
    $gzip.Dispose()
    $zipped = $memory.Length
    Write-Output "build_web: $out\app.wasm: $raw bytes, $zipped bytes gzipped"
    Write-Output "build_web: python $root\scripts\serve_web.py $out   # then open http://localhost:8000/"
} finally {
    Pop-Location
}
exit 0
