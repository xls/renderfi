# Reach an app on an Android device (or the emulator) from the desktop
# tools, on Windows. Over Wi-Fi the app dials the desktop tool (--wifi);
# over USB adb forwards the app's port (the default) or the tool's port
# (--reverse). The same as scripts/remote_android.sh. See
# docs/guide/inspecting.md, "Remote devices".
#
# Usage: scripts\remote_android.ps1 [--wifi | --reverse] [--listen-port N] [--tool PATH]
#                                   [--port N] [--local N] [--serial S] [--start ID] [--code] [--remove]
#   scripts\remote_android.ps1 --wifi --start com.renderfi.showcase     # Wi-Fi: nothing to type
#   scripts\remote_android.ps1 --reverse --start com.renderfi.showcase  # the same over USB
#   scripts\remote_android.ps1                                # adb forward tcp:47815 tcp:47815
#   scripts\remote_android.ps1 --start com.renderfi.showcase  # also start the app with RF_INSPECT=remote
#   scripts\remote_android.ps1 --code                         # the pairing code from the app's log
#   scripts\remote_android.ps1 --remove                       # take the forward away
#
# With --wifi or --reverse the script starts rf-inspect-ui --listen (its
# window opens when the app has dialed in), reads the address and the key
# that it prints, and starts the app with RF_INSPECT=connect,
# RF_INSPECT_HOST and RF_INSPECT_KEY. Ctrl+C ends it.
# Else, on this computer:
#   rf-inspect-ui --connect 127.0.0.1:47815                   # asks for the pairing code
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --wifi        the app dials this computer's Wi-Fi address. Without
#                 --start the script prints the variables for
#                 scripts\build_android.ps1 <app> --device --run instead
#   --reverse     the app dials 127.0.0.1 of the device, which adb reverse
#                 brings to this computer over USB
#   --listen-port N  the port of rf-inspect-ui --listen (default 47816)
#   --tool PATH   the rf-inspect-ui program (default: rf-inspect-ui.exe in
#                 PATH, else the release build of this repository, which
#                 is built first)
#   --port N      the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N     the port on this computer (default: the same)
#   --serial S    the adb device (default: RF_ANDROID_SERIAL, else the only one)
#   --start ID    start the installed app with this package id again, with
#                 the variables in debug.renderfi.env (and env2), the
#                 system properties that rf-platform reads at the start.
#                 The app must be a debug build, or built with rf-app's
#                 feature remote-inspect (scripts/build_android.sh <app>
#                 --device --features rf-app/remote-inspect, on a Mac or
#                 on Linux)
#   --code        print the line of the app's log with the pairing code
#   --remove      take the forward away and end
#   --help        this text
#
# When scripts are not allowed to run:
#   powershell -ExecutionPolicy Bypass -File scripts\remote_android.ps1
#
# ANDROID_HOME is the SDK (adb is its platform-tools\adb.exe; else adb of
# PATH). The default and --reverse go over USB only. --wifi goes over the
# local network, and the lines are not encrypted: use a network you trust.
# Windows asks once whether rf-inspect-ui may take connections: allow it.
# Keep the app in the foreground and the screen on: in the background
# the app may stop answering, and then nothing answers on the port.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$argv = @(Get-ArgList $args)
$port = "47815"
if ($env:RF_INSPECT_PORT) { $port = $env:RF_INSPECT_PORT }
$localPort = ""
$serial = ""
if ($env:RF_ANDROID_SERIAL) { $serial = $env:RF_ANDROID_SERIAL }
$start = ""
$remove = $false
$code = $false
$dial = ""
$listenPort = "47816"
$tool = ""

# The value of an option: the argument after it.
function Get-Value([int]$Index, [string]$Name) {
    if ($Index -ge $argv.Count) {
        Write-Err "remote_android: $Name wants a value (see --help)"
        exit 2
    }
    return $argv[$Index]
}

$i = 0
while ($i -lt $argv.Count) {
    $a = $argv[$i]
    if ($a -eq "--wifi") { $dial = "wifi" }
    elseif ($a -eq "--reverse") { $dial = "reverse" }
    elseif ($a -eq "--listen-port") { $i++; $listenPort = Get-Value $i $a }
    elseif ($a -eq "--tool") { $i++; $tool = Get-Value $i $a }
    elseif ($a -eq "--port") { $i++; $port = Get-Value $i $a }
    elseif ($a -eq "--local") { $i++; $localPort = Get-Value $i $a }
    elseif ($a -eq "--serial") { $i++; $serial = Get-Value $i $a }
    elseif ($a -eq "--start") { $i++; $start = Get-Value $i $a }
    elseif ($a -eq "--code") { $code = $true }
    elseif ($a -eq "--remove") { $remove = $true }
    elseif ($a -eq "--help") {
        # (the comment at the top of this file)
        foreach ($l in (Get-Content $PSCommandPath)) {
            if ($l -notmatch "^#") { break }
            $l -replace "^# ?", ""
        }
        exit 0
    }
    else {
        Write-Err "remote_android: no option '$a' (see --help)"
        exit 2
    }
    $i++
}
if (-not $localPort) { $localPort = $port }

$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = $env:ANDROID_SDK_ROOT }
$adb = $null
if ($sdk) {
    $candidate = Join-Path $sdk "platform-tools\adb.exe"
    if (Test-Path $candidate) { $adb = $candidate }
}
if (-not $adb) { $adb = Find-Program "adb.exe" }
if (-not $adb) {
    Write-Err "remote_android: no adb (set ANDROID_HOME to the Android SDK, or put adb in PATH)"
    exit 1
}
# (with a serial: adb -s SERIAL ...; without: adb's only device)
$device = @()
if ($serial) { $device = @("-s", $serial) }

if ($remove) {
    Invoke-Tool $adb ($device + @("forward", "--remove", "tcp:$localPort"))
    Write-Output "== the forward of 127.0.0.1:$localPort is gone"
    exit 0
}

# ---- the app dials the desktop tool: --wifi, --reverse ----------------------
if ($dial) {
    $root = Split-Path -Parent $PSScriptRoot
    if (-not $tool) { $tool = Find-Program "rf-inspect-ui.exe" }
    if (-not $tool) {
        Write-Output "== building rf-inspect-ui (cargo build --release -p rf-inspect-ui)"
        Push-Location $root
        try { Invoke-Tool "cargo" @("build", "--release", "-p", "rf-inspect-ui") } finally { Pop-Location }
        $targetDir = Join-Path $root "target"
        if ($env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
        $tool = Join-Path $targetDir "release\rf-inspect-ui.exe"
    }
    $out = [System.IO.Path]::GetTempFileName()
    $errOut = [System.IO.Path]::GetTempFileName()
    $proc = Start-Process -FilePath $tool -ArgumentList @("--listen", $listenPort) -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $errOut
    try {
        $line = ""
        for ($try = 0; $try -lt 100 -and -not $line; $try++) {
            $found = @(Get-Content $out -ErrorAction SilentlyContinue | Where-Object { $_ -match "^RF_INSPECT=connect " })
            if ($found.Count -gt 0) { $line = [string]$found[0]; break }
            if ($proc.HasExited) { break }
            Start-Sleep -Milliseconds 100
        }
        if (-not $line) {
            Get-Content $out, $errOut -ErrorAction SilentlyContinue | ForEach-Object { Write-Err $_ }
            Write-Err "remote_android: rf-inspect-ui --listen did not start (above: what it said)"
            exit 1
        }
        $hostAddr = ($line -replace '.*RF_INSPECT_HOST=(\S+).*', '$1')
        $key = ($line -replace '.*RF_INSPECT_KEY=(\S+).*', '$1')
        if ($dial -eq "reverse") {
            $null = Invoke-Quiet $adb ($device + @("reverse", "tcp:$listenPort", "tcp:$listenPort"))
            if ($LASTEXITCODE -ne 0) { Write-Err "remote_android: adb reverse failed"; exit 1 }
            $hostAddr = "127.0.0.1:$listenPort"
            Write-Output "== port $listenPort of the device's 127.0.0.1 is port $listenPort of this computer (adb reverse, over USB)"
        } elseif ($hostAddr.StartsWith("127.")) {
            Write-Err "remote_android: this computer has no address in a local network: use --reverse (USB)"
            exit 1
        }
        if ($start) {
            # (two properties: one holds at most 91 bytes)
            Invoke-Tool $adb ($device + @("shell", "setprop", "debug.renderfi.env", "'RF_INSPECT=connect;RF_INSPECT_HOST=$hostAddr'"))
            Invoke-Tool $adb ($device + @("shell", "setprop", "debug.renderfi.env2", "'RF_INSPECT_KEY=$key'"))
            $null = Invoke-Quiet $adb ($device + @("shell", "am", "start", "-W", "-S", "-n", "$start/com.renderfi.RenderfiActivity"))
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            Write-Output "== $start starts and dials $hostAddr (RF_INSPECT=connect)"
        } else {
            Write-Output "== start the app with (PowerShell):"
            Write-Output "`$env:RF_INSPECT='connect'; `$env:RF_INSPECT_HOST='$hostAddr'; `$env:RF_INSPECT_KEY='$key'; scripts\build_android.ps1 <app> --device --run"
        }
        Write-Output "== rf-inspect-ui opens its window when the app has dialed in; Ctrl+C ends it"
        Write-Output "keep the app in the foreground and the screen on: in the background it may stop answering"
        # what the tool says, as it comes
        $shown = 0
        while (-not $proc.HasExited) {
            $lines = @(Get-Content $out -ErrorAction SilentlyContinue)
            for ($n = $shown; $n -lt $lines.Count; $n++) { Write-Output $lines[$n] }
            $shown = $lines.Count
            Start-Sleep -Milliseconds 300
        }
    } finally {
        # (only the process this script started)
        if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue }
        Remove-Item $out, $errOut -ErrorAction SilentlyContinue
    }
    exit 0
}

if ($start) {
    # the variables for the app: the listener on the device's 127.0.0.1
    $value = "'RF_INSPECT=remote;RF_INSPECT_PORT=$port'"
    Invoke-Tool $adb ($device + @("shell", "setprop", "debug.renderfi.env", $value))
    Invoke-Tool $adb ($device + @("shell", "setprop", "debug.renderfi.env2", "'-'"))
    Invoke-Tool $adb ($device + @("logcat", "-c"))
    $null = Invoke-Quiet $adb ($device + @("shell", "am", "start", "-S", "-n", "$start/com.renderfi.RenderfiActivity"))
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Output "== $start starts with RF_INSPECT=remote"
    $code = $true
}

Invoke-Tool $adb ($device + @("forward", "tcp:$localPort", "tcp:$port"))
Write-Output "== 127.0.0.1:$localPort on this computer is port $port of the app (over USB)"

if ($code) {
    # the app writes the code to its log when the listener starts (the tag
    # is renderfi); wait a little for an app that just started
    $line = ""
    for ($try = 0; $try -lt 20 -and -not $line; $try++) {
        $log = @(Invoke-Quiet $adb ($device + @("logcat", "-d", "-s", "renderfi")))
        $found = @($log | Where-Object { $_ -match "pairing code" })
        if ($found.Count -gt 0) { $line = [string]$found[$found.Count - 1] } else { Start-Sleep -Milliseconds 500 }
    }
    if ($line) {
        Write-Output "== $line"
    } else {
        Write-Output "== no pairing code in the app's log yet: the app shows it in a banner at the top of its screen"
        Write-Output "   (no banner: the app does not run with RF_INSPECT=remote, or it is a release build without the feature remote-inspect)"
    }
}
Write-Output "connect with:  rf-inspect-ui --connect 127.0.0.1:$localPort"
Write-Output "          or:  rf-inspect --connect 127.0.0.1:$localPort tree"
Write-Output "keep the app in the foreground and the screen on: in the background it may stop answering"
exit 0
