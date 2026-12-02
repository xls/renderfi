# Reach an app on an Android device (or the emulator) from the desktop
# tools, on Windows: forward its remote inspection port over USB with adb,
# and say how to connect. The same as scripts/remote_android.sh. See
# docs/guide/inspecting.md, "Remote devices".
#
# Usage: scripts\remote_android.ps1 [--port N] [--local N] [--serial S] [--start ID] [--code] [--remove]
#   scripts\remote_android.ps1                                # adb forward tcp:47815 tcp:47815
#   scripts\remote_android.ps1 --start com.renderfi.showcase  # also start the app with RF_INSPECT=remote
#   scripts\remote_android.ps1 --code                         # the pairing code from the app's log
#   scripts\remote_android.ps1 --remove                       # take the forward away
#
# Then, on this computer:
#   rf-inspect-ui --connect 127.0.0.1:47815                   # asks for the pairing code
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --port N      the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N     the port on this computer (default: the same)
#   --serial S    the adb device (default: RF_ANDROID_SERIAL, else the only one)
#   --start ID    start the installed app with this package id again, with
#                 RF_INSPECT=remote (and the port) in debug.renderfi.env,
#                 the system property that rf-platform reads at the start.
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
# PATH). Nothing here goes over the network: adb forwards the port over USB
# to the device's own 127.0.0.1, where the app listens.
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
    if ($a -eq "--port") { $i++; $port = Get-Value $i $a }
    elseif ($a -eq "--local") { $i++; $localPort = Get-Value $i $a }
    elseif ($a -eq "--serial") { $i++; $serial = Get-Value $i $a }
    elseif ($a -eq "--start") { $i++; $start = Get-Value $i $a }
    elseif ($a -eq "--code") { $code = $true }
    elseif ($a -eq "--remove") { $remove = $true }
    elseif ($a -eq "--help") {
        Get-Content $PSCommandPath | Select-Object -First 37 | ForEach-Object { $_ -replace "^# ?", "" }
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

if ($start) {
    # the variables for the app: the listener on the device's 127.0.0.1
    $value = "'RF_INSPECT=remote;RF_INSPECT_PORT=$port'"
    Invoke-Tool $adb ($device + @("shell", "setprop", "debug.renderfi.env", $value))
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
