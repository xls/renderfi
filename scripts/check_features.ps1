# Build the important combinations of Cargo features with `cargo check`, on
# Windows: each crate with no default features, each feature alone on top of
# none, the slim and the game presets, and everything. The same as
# scripts/check_features.sh. Run it before a release (it is not part of
# `cargo test`). See docs\guide\slim-builds.md.
#
# Usage:
#   scripts\check_features.ps1           # the checks
#   scripts\check_features.ps1 size      # the checks, then the size table:
#                                        # hello, game HUD and slim with the
#                                        # `slim` profile, the modeler and the
#                                        # C library with `dist`; it fails
#                                        # when a build is over its limit
#   scripts\check_features.ps1 size-only # the size table without the checks
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\check_features.ps1
#
# CARGO_BUILD_JOBS limits the parallel jobs, as for any cargo command.
#
# The size limits (bytes) of `size` are read from scripts\check_features.sh
# (HELLO_LIMIT, SLIM_LIMIT, GAME_HUD_LIMIT), so there is one place to change
# them. They were set for the Linux builds.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot
$argv = @(Get-ArgList $args)
$mode = ""
if ($argv.Count -gt 0) { $mode = $argv[0] }

$script:failed = $false
function Invoke-Check([string[]]$List) {
    Write-Output "== cargo check $($List -join ' ')"
    & cargo (@("check", "-q") + $List)
    if ($LASTEXITCODE -ne 0) {
        Write-Output "FAILED: cargo check $($List -join ' ')"
        $script:failed = $true
    }
}

# Invoke-CheckCrate <package> <feature>...: no default features, then each
# feature alone, then the defaults.
function Invoke-CheckCrate([string]$Package, [string]$Features) {
    Invoke-Check @("-p", $Package, "--no-default-features")
    foreach ($f in @($Features -split "\s+" | Where-Object { $_ })) {
        Invoke-Check @("-p", $Package, "--no-default-features", "--features", $f)
    }
    Invoke-Check @("-p", $Package)
}

# The limit with this name in check_features.sh.
function Get-Limit([string]$Name) {
    $found = @(Get-Content (Join-Path $PSScriptRoot "check_features.sh") | Where-Object { $_ -match "^$Name=(\d+)\s*$" })
    if ($found.Count -eq 0) {
        Write-Err "check_features: no $Name in scripts\check_features.sh"
        exit 1
    }
    return [long]($found[0] -replace "^$Name=(\d+)\s*$", '$1')
}

# a number with a point, also where the system writes a comma
function Format-Number([string]$Format, [double]$Value) {
    return $Value.ToString($Format, [Globalization.CultureInfo]::InvariantCulture)
}

Push-Location $root
try {
    if ($mode -cne "size-only") {
        Invoke-CheckCrate "rf-image" "jpeg webp gif tiff bmp ico tga qoi psd hdr dds"
        Invoke-CheckCrate "rf-text" "bidi color-emoji system-fonts hyphenation"
        Invoke-CheckCrate "rf-render" "cpu-renderer svg-filters liquid-glass"
        Invoke-CheckCrate "renderfi" "cpu-renderer default-fonts font-sans font-sans-bold font-mono bidi color-emoji system-fonts hyphenation components sandbox html-preset contenteditable observers virtual-lists inspect accessibility animations motion-path svg-filters liquid-glass images jpeg intl intl-locales"
        Invoke-CheckCrate "rf-intl" "locales"
        Invoke-CheckCrate "rf-widgets" "basic tree-view data-grid property-grid dock pickers code-editor skins autofill"
        Invoke-CheckCrate "rf-services" "autofill"
        Invoke-CheckCrate "rf-access" "bridge"
        Invoke-CheckCrate "rf-app" "cpu-renderer tools accessibility remote-inspect"
        Invoke-CheckCrate "rf-testkit" "cpu-renderer"
        Invoke-CheckCrate "rf-inspect" "agent cpu-renderer remote"
        Invoke-CheckCrate "modeler" "cpu-renderer"
        Invoke-CheckCrate "rf-capi" "cpu-renderer widgets code-editor node-graph lsp tools accessibility images font-sans store net router intl remote-inspect"
        Invoke-CheckCrate "rf-terminal" ""
        Invoke-CheckCrate "rf-video" "gstreamer"

        # the presets of the guide
        Invoke-Check @("-p", "slim-builds")                          # core + basic widgets, no tools, no CPU renderer, PNG and JPEG
        Invoke-Check @("-p", "game-hud", "--no-default-features")    # core only, no widgets, no tools, no CPU renderer
        Invoke-Check @("-p", "game-hud", "--features", "shots")      # ... with its screenshots (the CPU renderer)
        Invoke-Check @("-p", "rf-capi", "--no-default-features", "--features", "font-sans,animations")   # the slimmest C library
        Invoke-Check @("--workspace", "--all-targets")               # everything

        if ($script:failed) {
            Write-Output "some feature combinations do not build"
            exit 1
        }
        Write-Output "all feature combinations build"
    }

    if ($mode -cne "size" -and $mode -cne "size-only") { exit 0 }

    # ---- the size table ---------------------------------------------------------
    # Each package by itself (so its features are its own). The small builds
    # use the `slim` profile (dist, optimized for size, panic = "abort"); the
    # modeler and the C library `dist`. Resident memory is the peak working
    # set while the app runs for two seconds on the headless platform, so
    # no window opens on the screen. (A build without the CPU renderer draws
    # no pixels there: its frames fail, which costs nothing.)
    $target = "target"
    if ($env:CARGO_TARGET_DIR) { $target = $env:CARGO_TARGET_DIR }
    Invoke-Tool cargo @("build", "-q", "--profile", "slim", "-p", "slim-builds")
    # the game preset: core renderfi with the sound, without the tuning panel (rf-widgets)
    Invoke-Tool cargo @("build", "-q", "--profile", "slim", "-p", "game-hud", "--no-default-features", "--features", "sound")
    Invoke-Tool cargo @("build", "-q", "--profile", "dist", "-p", "modeler")

    function Write-Row([string]$Name, [string]$File) {
        $bin = (Resolve-Path (Join-Path $target $File)).Path
        # what the app prints goes to two files that are removed after
        $log = Join-Path ([IO.Path]::GetTempPath()) ("rf-size-" + [Guid]::NewGuid().ToString("N"))
        $rss = @(Invoke-WithEnv @{ RF_PLATFORM = "headless"; RF_AUTOCLOSE_MS = "2500" } {
            $peak = 0
            $process = Start-Process -FilePath $bin -NoNewWindow -PassThru -RedirectStandardOutput "$log.out" -RedirectStandardError "$log.err"
            Start-Sleep -Seconds 2
            if (-not $process.HasExited) {
                $process.Refresh()
                $peak = $process.PeakWorkingSet64
            }
            $process.WaitForExit()
            $peak
        })[-1]
        Remove-Item -Force "$log.out", "$log.err" -ErrorAction SilentlyContinue
        $size = (Get-Item $bin).Length
        Write-Output ("| {0,-8} | {1,6} MB | {2,6} MB |" -f $Name, (Format-Number "F2" ($size / 1048576)), (Format-Number "F1" ($rss / 1048576)))
    }
    Write-Output "| build    |  binary   | resident  |"
    Write-Output "|----------|-----------|-----------|"
    Write-Row "hello" "slim\hello.exe"
    Write-Row "game-hud" "slim\game-hud.exe"
    Write-Row "slim" "slim\slim.exe"
    Write-Row "full" "dist\modeler.exe"

    Invoke-Tool cargo @("build", "-q", "--profile", "dist", "-p", "rf-capi")
    $full = (Get-Item (Join-Path $target "dist\renderfi_c.dll")).Length
    Invoke-Tool cargo @("build", "-q", "--profile", "slim", "-p", "rf-capi", "--no-default-features", "--features", "font-sans,animations")
    $slim = (Get-Item (Join-Path $target "slim\renderfi_c.dll")).Length
    Write-Output ("renderfi_c.dll: {0} MB with every feature (dist), {1} MB with font-sans,animations (slim)" -f (Format-Number "F2" ($full / 1048576)), (Format-Number "F2" ($slim / 1048576)))

    # ---- the limits ---------------------------------------------------------------
    $script:over = $false
    function Test-Limit([string]$File, [string]$LimitName) {
        $limit = Get-Limit $LimitName
        $size = (Get-Item (Join-Path $target $File)).Length
        if ($size -gt $limit) {
            Write-Output "FAILED: $File is $size bytes, over its limit of $limit (see the top of scripts\check_features.sh)"
            $script:over = $true
        }
    }
    Test-Limit "slim\hello.exe" "HELLO_LIMIT"
    Test-Limit "slim\slim.exe" "SLIM_LIMIT"
    Test-Limit "slim\game-hud.exe" "GAME_HUD_LIMIT"
    if ($script:over) { exit 1 }
    Write-Output "all builds are within their size limits"
} finally {
    Pop-Location
}
exit 0
