#!/bin/sh
# Reach an app on an Android device (or the emulator) from the desktop
# tools: forward its remote inspection port over USB with adb, and say how
# to connect. See docs/guide/inspecting.md, "Remote devices".
#
#   scripts/remote_android.sh                              # adb forward tcp:47815 tcp:47815
#   scripts/remote_android.sh --start com.renderfi.showcase   # also start the app with RF_INSPECT=remote
#   scripts/remote_android.sh --code                       # the pairing code from the app's log
#   scripts/remote_android.sh --remove                     # take the forward away
#
# Then, on this computer:
#   rf-inspect-ui --connect 127.0.0.1:47815                # asks for the pairing code
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --port N      the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N     the port on this computer (default: the same)
#   --serial S    the adb device (default: RF_ANDROID_SERIAL, else the only one)
#   --start ID    start the installed app with this package id again, with
#                 RF_INSPECT=remote (and the port) in debug.renderfi.env,
#                 the system property that rf-platform reads at the start.
#                 The app must be a debug build, or built with rf-app's
#                 feature remote-inspect: scripts/build_android.sh <app>
#                 --device --features rf-app/remote-inspect builds and
#                 installs it
#   --code        print the line of the app's log with the pairing code
#   --remove      take the forward away and end
#
# ANDROID_HOME is the SDK (adb is its platform-tools/adb; else adb of PATH).
# Nothing here goes over the network: adb forwards the port over USB to
# the device's own 127.0.0.1, where the app listens.
# Keep the app in the foreground and the screen on: in the background
# the app may stop answering, and then nothing answers on the port.
# Twins: remote_android.ps1, remote_android.cmd.
set -e
port="${RF_INSPECT_PORT:-47815}"
local_port=""
serial="${RF_ANDROID_SERIAL:-}"
start=""
remove=0
code=0
while [ $# -gt 0 ]; do
    case "$1" in
        --port) port="$2"; shift ;;
        --local) local_port="$2"; shift ;;
        --serial) serial="$2"; shift ;;
        --start) start="$2"; shift ;;
        --code) code=1 ;;
        --remove) remove=1 ;;
        --help) sed -n '2,33p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "remote_android: no option '$1' (see --help)" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$local_port" ] || local_port="$port"

adb="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}/platform-tools/adb"
[ -x "$adb" ] || adb=$(command -v adb || true)
[ -n "$adb" ] || { echo "remote_android: no adb (set ANDROID_HOME to the Android SDK, or put adb in PATH)" >&2; exit 1; }
# (with a serial: `adb -s SERIAL ...`; without: adb's only device)
run_adb() {
    if [ -n "$serial" ]; then "$adb" -s "$serial" "$@"; else "$adb" "$@"; fi
}

if [ "$remove" = 1 ]; then
    run_adb forward --remove "tcp:$local_port"
    echo "== the forward of 127.0.0.1:$local_port is gone"
    exit 0
fi

if [ -n "$start" ]; then
    # the variables for the app: the listener on the device's 127.0.0.1
    run_adb shell setprop debug.renderfi.env "'RF_INSPECT=remote;RF_INSPECT_PORT=$port'"
    run_adb logcat -c
    run_adb shell am start -S -n "$start/com.renderfi.RenderfiActivity" >/dev/null
    echo "== $start starts with RF_INSPECT=remote"
    code=1
fi

run_adb forward "tcp:$local_port" "tcp:$port"
echo "== 127.0.0.1:$local_port on this computer is port $port of the app (over USB)"

if [ "$code" = 1 ]; then
    # the app writes the code to its log when the listener starts (the tag
    # is renderfi); wait a little for an app that just started
    tries=0
    line=""
    while [ "$tries" -lt 20 ]; do
        line=$(run_adb logcat -d -s renderfi 2>/dev/null | grep 'pairing code' | tail -1 || true)
        [ -n "$line" ] && break
        tries=$((tries + 1))
        sleep 0.5
    done
    if [ -n "$line" ]; then
        echo "== $line"
    else
        echo "== no pairing code in the app's log yet: the app shows it in a banner at the top of its screen"
        echo "   (no banner: the app does not run with RF_INSPECT=remote, or it is a release build without the feature remote-inspect)"
    fi
fi
echo "connect with:  rf-inspect-ui --connect 127.0.0.1:$local_port"
echo "          or:  rf-inspect --connect 127.0.0.1:$local_port tree"
echo "keep the app in the foreground and the screen on: in the background it may stop answering"
