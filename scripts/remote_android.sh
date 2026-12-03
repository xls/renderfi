#!/bin/sh
# Reach an app on an Android device (or the emulator) from the desktop
# tools. Over Wi-Fi the app dials the desktop tool (--wifi); over USB adb
# forwards the app's port (the default) or the tool's port (--reverse).
# See docs/guide/inspecting.md, "Remote devices".
#
#   scripts/remote_android.sh --wifi --start com.renderfi.showcase   # Wi-Fi: nothing to type
#   scripts/remote_android.sh --reverse --start com.renderfi.showcase  # the same over USB
#   scripts/remote_android.sh                              # adb forward tcp:47815 tcp:47815
#   scripts/remote_android.sh --start com.renderfi.showcase   # also start the app with RF_INSPECT=remote
#   scripts/remote_android.sh --code                       # the pairing code from the app's log
#   scripts/remote_android.sh --remove                     # take the forward away
#
# With --wifi or --reverse the script starts rf-inspect-ui --listen (the
# inspector and profiler window opens when the app has dialed in), reads
# the address and the key that it prints, and starts the app with
# RF_INSPECT=connect, RF_INSPECT_HOST and RF_INSPECT_KEY. Ctrl+C ends it.
# Else, on this computer:
#   rf-inspect-ui --connect 127.0.0.1:47815                # asks for the pairing code
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --wifi        the app dials this computer's Wi-Fi address. Without
#                 --start the script prints the variables for
#                 scripts/build_android.sh <app> --device --run instead
#   --reverse     the app dials 127.0.0.1 of the device, which adb reverse
#                 brings to this computer over USB
#   --listen-port N  the port of rf-inspect-ui --listen (default 47816)
#   --tool PATH   the rf-inspect-ui program (default: rf-inspect-ui in
#                 PATH, else the release build of this repository, which
#                 is built first)
#   --port N      the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N     the port on this computer (default: the same)
#   --serial S    the adb device (default: RF_ANDROID_SERIAL, else the only one)
#   --start ID    start the installed app with this package id again, with
#                 the variables in debug.renderfi.env (and env2), the
#                 system properties that rf-platform reads at the start.
#                 The app must be a debug build, or built with rf-app's
#                 feature remote-inspect: scripts/build_android.sh <app>
#                 --device --features rf-app/remote-inspect builds and
#                 installs it
#   --code        print the line of the app's log with the pairing code
#   --remove      take the forward away and end
#
# ANDROID_HOME is the SDK (adb is its platform-tools/adb; else adb of PATH).
# The default and --reverse go over USB only. --wifi goes over the local
# network, and the lines are not encrypted: use a network you trust.
# The key is in a system property of the device while the app starts:
# other apps there can read it (they could dial the tool, never the app).
# Keep the app in the foreground and the screen on: in the background
# the app may stop answering.
# Twins: remote_android.ps1, remote_android.cmd.
set -e
port="${RF_INSPECT_PORT:-47815}"
local_port=""
serial="${RF_ANDROID_SERIAL:-}"
start=""
remove=0
code=0
dial=""
listen_port=47816
tool=""
while [ $# -gt 0 ]; do
    case "$1" in
        --wifi) dial=wifi ;;
        --reverse) dial=reverse ;;
        --listen-port) listen_port="$2"; shift ;;
        --tool) tool="$2"; shift ;;
        --port) port="$2"; shift ;;
        --local) local_port="$2"; shift ;;
        --serial) serial="$2"; shift ;;
        --start) start="$2"; shift ;;
        --code) code=1 ;;
        --remove) remove=1 ;;
        --help) sed -n '2,/^set -e/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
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

# ---- the app dials the desktop tool: --wifi, --reverse ----------------------
if [ -n "$dial" ]; then
    root=$(cd "$(dirname "$0")/.." && pwd)
    if [ -z "$tool" ]; then
        tool=$(command -v rf-inspect-ui || true)
    fi
    if [ -z "$tool" ]; then
        echo "== building rf-inspect-ui (cargo build --release -p rf-inspect-ui)"
        (cd "$root" && cargo build --release -p rf-inspect-ui)
        tool="${CARGO_TARGET_DIR:-$root/target}/release/rf-inspect-ui"
    fi
    out=$(mktemp "${TMPDIR:-/tmp}/remote_android.XXXXXX")
    "$tool" --listen "$listen_port" > "$out" 2>&1 &
    tool_pid=$!
    # (only what this script started)
    trap 'kill "$tool_pid" 2>/dev/null; rm -f "$out"' EXIT
    trap 'exit 130' INT TERM
    tries=0
    while ! grep -q '^RF_INSPECT=connect ' "$out" 2>/dev/null; do
        if ! kill -0 "$tool_pid" 2>/dev/null || [ "$tries" -ge 100 ]; then
            cat "$out" >&2
            echo "remote_android: rf-inspect-ui --listen did not start (above: what it said)" >&2
            exit 1
        fi
        tries=$((tries + 1))
        sleep 0.1
    done
    line=$(grep '^RF_INSPECT=connect ' "$out" | head -1)
    host=$(echo "$line" | sed 's/.*RF_INSPECT_HOST=\([^ ]*\).*/\1/')
    key=$(echo "$line" | sed 's/.*RF_INSPECT_KEY=\([^ ]*\).*/\1/')
    if [ "$dial" = reverse ]; then
        run_adb reverse "tcp:$listen_port" "tcp:$listen_port" >/dev/null
        host="127.0.0.1:$listen_port"
        echo "== port $listen_port of the device's 127.0.0.1 is port $listen_port of this computer (adb reverse, over USB)"
    else
        case "$host" in
            127.*) echo "remote_android: this computer has no address in a local network: use --reverse (USB)" >&2; exit 1 ;;
        esac
    fi
    if [ -n "$start" ]; then
        # (two properties: one holds at most 91 bytes)
        run_adb shell setprop debug.renderfi.env "'RF_INSPECT=connect;RF_INSPECT_HOST=$host'"
        run_adb shell setprop debug.renderfi.env2 "'RF_INSPECT_KEY=$key'"
        run_adb shell am start -W -S -n "$start/com.renderfi.RenderfiActivity" >/dev/null
        echo "== $start starts and dials $host (RF_INSPECT=connect)"
    else
        echo "== start the app with:"
        echo "RF_INSPECT=connect RF_INSPECT_HOST=$host RF_INSPECT_KEY=$key scripts/build_android.sh <app> --device --run"
    fi
    echo "== rf-inspect-ui opens its window when the app has dialed in; Ctrl+C ends it"
    echo "keep the app in the foreground and the screen on: in the background it may stop answering"
    tail -n +1 -f "$out" &
    tail_pid=$!
    trap 'kill "$tool_pid" "$tail_pid" 2>/dev/null; rm -f "$out"' EXIT
    wait "$tool_pid" || true
    exit 0
fi

if [ -n "$start" ]; then
    # the variables for the app: the listener on the device's 127.0.0.1
    run_adb shell setprop debug.renderfi.env "'RF_INSPECT=remote;RF_INSPECT_PORT=$port'"
    run_adb shell setprop debug.renderfi.env2 "'-'"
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
