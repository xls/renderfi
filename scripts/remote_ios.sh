#!/bin/sh
# Reach an app on an iPhone or iPad from the desktop tools. Over Wi-Fi the
# app dials the desktop tool (--wifi); over USB iproxy (libimobiledevice,
# which talks to the usbmuxd of macOS) forwards the app's own port. It
# runs until Ctrl+C. See docs/guide/inspecting.md, "Remote devices".
#
#   # Wi-Fi: the app dials rf-inspect-ui --listen; nothing to type
#   RF_INSPECT=connect scripts/build_ios.sh showcase --device --features rf-app/remote-inspect
#   scripts/remote_ios.sh --wifi --start com.renderfi.showcase
#
# --wifi starts rf-inspect-ui --listen (the inspector and profiler window
# opens when the app has dialed in), reads the address and the key that
# it prints, and starts the installed app (--start) with RF_INSPECT=connect,
# RF_INSPECT_HOST and RF_INSPECT_KEY. Without --start it prints the
# variables for scripts/build_ios.sh <app> --device --run. The app must be
# built with RF_INSPECT=connect (or lan) in the environment of
# build_ios.sh: then its Info.plist asks for the local network
# (NSLocalNetworkUsageDescription), and iOS asks the person once. With
# --sim the app dials 127.0.0.1 (the simulator shares the Mac's network).
#
#   --wifi        the app dials this computer (see above)
#   --listen-port N  the port of rf-inspect-ui --listen (default 47816)
#   --tool PATH   the rf-inspect-ui program (default: rf-inspect-ui in
#                 PATH, else the release build of this repository, which
#                 is built first)
#
# macOS asks once whether rf-inspect-ui may take incoming connections:
# allow it, else the phone cannot reach it. The lines are not encrypted:
# use a network you trust.
#
# Or the app listens and the computer connects (USB):
#   # the app, with the listener (build_ios.sh makes a release build: it needs the feature)
#   RF_INSPECT=remote scripts/build_ios.sh showcase --device --run --features rf-app/remote-inspect
#   scripts/remote_ios.sh                                  # iproxy 47815:47815
#   scripts/remote_ios.sh --code                           # also print the pairing code from the device log
#   scripts/remote_ios.sh --start com.renderfi.showcase    # start the app again with RF_INSPECT=remote, and --code
#
# Then, in another terminal:
#   rf-inspect-ui --connect 127.0.0.1:47815      # asks for the pairing code
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --port N      the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N     the port on this computer (default: the same)
#   --udid U      the device (default: RF_IOS_DEVICE, else the only one)
#   --code        print the pairing code: wait up to 20 seconds for the
#                 app's line "inspect: remote inspection on ..., pairing
#                 code ..." in the device log (idevicesyslog), then go on
#                 printing each new code (the app makes a new one after
#                 each pairing). The log streams only new lines: for an
#                 app that started before, use --start, or read the code
#                 from the banner at the top of the app's screen
#   --start ID    start the installed app with this bundle id again, with
#                 RF_INSPECT=remote and the port (xcrun devicectl), and
#                 print its code (--code). The app must be built with the
#                 feature remote-inspect (or be a debug build)
#   --sim         the simulator (the booted one): no forward is needed,
#                 its apps share the Mac's network. With --code or
#                 --start the code comes from the simulator's log
#
# Keep the app in the foreground and the phone unlocked: iOS suspends an
# app in the background, and then nothing answers on the port.
# Over USB the pairing code is needed too: any app on the phone can reach
# the phone's own 127.0.0.1, where the app listens.
# iproxy and idevicesyslog: brew install libimobiledevice. (xcrun
# devicectl installs and starts apps, but it forwards no ports and shows
# no device log.)
# No twins: iOS apps are built and run from a Mac only.
set -e
port="${RF_INSPECT_PORT:-47815}"
local_port=""
udid="${RF_IOS_DEVICE:-}"
code=0
start=""
sim=0
wifi=0
listen_port=47816
tool=""
while [ $# -gt 0 ]; do
    case "$1" in
        --wifi) wifi=1 ;;
        --listen-port) listen_port="$2"; shift ;;
        --tool) tool="$2"; shift ;;
        --port) port="$2"; shift ;;
        --local) local_port="$2"; shift ;;
        --udid) udid="$2"; shift ;;
        --code) code=1 ;;
        --start) start="$2"; code=1; shift ;;
        --sim) sim=1 ;;
        --help) sed -n '2,/^set -e/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "remote_ios: no option '$1' (see --help)" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$local_port" ] || local_port="$port"
env_json="{\"RF_INSPECT\":\"remote\",\"RF_INSPECT_PORT\":\"$port\"}"
foreground="keep the app in the foreground and the phone unlocked: iOS suspends an app in the background"

# the paired device that devicectl names (RF_IOS_DEVICE or --udid first)
find_device() {
    if [ -n "$udid" ]; then echo "$udid"; return; fi
    xcrun devicectl list devices 2>/dev/null | grep -E 'physical' | grep -E 'available|connected' \
        | grep -oE '[0-9A-F]{8}-[0-9A-F]{16}|[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}' | head -1
}

# ---- Wi-Fi: the app dials rf-inspect-ui --listen ------------------------------
if [ "$wifi" = 1 ]; then
    root=$(cd "$(dirname "$0")/.." && pwd)
    [ -n "$tool" ] || tool=$(command -v rf-inspect-ui || true)
    if [ -z "$tool" ]; then
        echo "== building rf-inspect-ui (cargo build --release -p rf-inspect-ui)"
        (cd "$root" && cargo build --release -p rf-inspect-ui)
        tool="${CARGO_TARGET_DIR:-$root/target}/release/rf-inspect-ui"
    fi
    out=$(mktemp "${TMPDIR:-/tmp}/remote_ios.XXXXXX")
    "$tool" --listen "$listen_port" > "$out" 2>&1 &
    tool_pid=$!
    # (only what this script started)
    trap 'kill "$tool_pid" 2>/dev/null; rm -f "$out"' EXIT
    trap 'exit 130' INT TERM
    tries=0
    while ! grep -q '^RF_INSPECT=connect ' "$out" 2>/dev/null; do
        if ! kill -0 "$tool_pid" 2>/dev/null || [ "$tries" -ge 100 ]; then
            cat "$out" >&2
            echo "remote_ios: rf-inspect-ui --listen did not start (above: what it said)" >&2
            exit 1
        fi
        tries=$((tries + 1))
        sleep 0.1
    done
    line=$(grep '^RF_INSPECT=connect ' "$out" | head -1)
    host=$(echo "$line" | sed 's/.*RF_INSPECT_HOST=\([^ ]*\).*/\1/')
    key=$(echo "$line" | sed 's/.*RF_INSPECT_KEY=\([^ ]*\).*/\1/')
    if [ "$sim" = 1 ]; then
        host="127.0.0.1:$listen_port"
    else
        case "$host" in
            127.*) echo "remote_ios: this computer has no address in a local network: the phone cannot reach it" >&2; exit 1 ;;
        esac
    fi
    if [ -n "$start" ] && [ "$sim" = 1 ]; then
        SIMCTL_CHILD_RF_INSPECT=connect SIMCTL_CHILD_RF_INSPECT_HOST="$host" SIMCTL_CHILD_RF_INSPECT_KEY="$key" \
            xcrun simctl launch --terminate-running-process booted "$start" >/dev/null
        echo "== $start starts in the simulator and dials $host (RF_INSPECT=connect)"
    elif [ -n "$start" ]; then
        device=$(find_device)
        [ -n "$device" ] || { echo "remote_ios: no paired device found (xcrun devicectl list devices)" >&2; exit 1; }
        xcrun devicectl device process launch --terminate-existing \
            --environment-variables "{\"RF_INSPECT\":\"connect\",\"RF_INSPECT_HOST\":\"$host\",\"RF_INSPECT_KEY\":\"$key\"}" \
            --device "$device" "$start" >/dev/null
        echo "== $start starts and dials $host (RF_INSPECT=connect)"
        echo "   the first time iOS asks whether the app may use the local network: allow it (the app dials again)"
    else
        echo "== start the app with:"
        echo "RF_INSPECT=connect RF_INSPECT_HOST=$host RF_INSPECT_KEY=$key scripts/build_ios.sh <app> --device --run"
    fi
    echo "== rf-inspect-ui opens its window when the app has dialed in; Ctrl+C ends it"
    echo "$foreground"
    tail -n +1 -f "$out" &
    tail_pid=$!
    trap 'kill "$tool_pid" "$tail_pid" 2>/dev/null; rm -f "$out"' EXIT
    wait "$tool_pid" || true
    exit 0
fi

# ---- the simulator: no forward ----------------------------------------------
if [ "$sim" = 1 ]; then
    if [ -n "$start" ]; then
        SIMCTL_CHILD_RF_INSPECT=remote SIMCTL_CHILD_RF_INSPECT_PORT="$port" \
            xcrun simctl launch --terminate-running-process booted "$start" >/dev/null
        echo "== $start starts in the simulator with RF_INSPECT=remote"
    fi
    if [ "$code" = 1 ]; then
        tries=0
        line=""
        while [ "$tries" -lt 20 ]; do
            line=$(xcrun simctl spawn booted log show --last 10m --style compact \
                --predicate 'eventMessage CONTAINS "pairing code"' 2>/dev/null | grep 'pairing code' | tail -1 || true)
            [ -n "$line" ] && break
            tries=$((tries + 1))
            sleep 1
        done
        if [ -n "$line" ]; then
            echo "== inspect: ${line#*inspect: }"
        else
            echo "== no pairing code in the simulator's log: the app shows it in a banner at the top of its screen"
        fi
    fi
    echo "connect with:  rf-inspect-ui --connect 127.0.0.1:$port"
    exit 0
fi

# ---- a device over USB ------------------------------------------------------
if ! command -v iproxy >/dev/null 2>&1; then
    echo "remote_ios: no iproxy (brew install libimobiledevice)." >&2
    echo "The simulator needs none: connect to 127.0.0.1:$port at once (or use --sim)." >&2
    exit 1
fi
if [ "$code" = 1 ] && ! command -v idevicesyslog >/dev/null 2>&1; then
    echo "remote_ios: no idevicesyslog for --code (brew install libimobiledevice)." >&2
    exit 1
fi

# the device log: the lines with a pairing code, as they come
if [ "$code" = 1 ]; then
    seen=$(mktemp "${TMPDIR:-/tmp}/remote_ios.XXXXXX")
    : > "$seen"
    if [ -n "$udid" ]; then set -- -u "$udid"; else set --; fi
    idevicesyslog "$@" 2>/dev/null | while IFS= read -r l; do
        case "$l" in
            *"pairing code"*) echo "== inspect: ${l#*inspect: }"; echo x >> "$seen" ;;
        esac
    done &
    log_pid=$!
    # (only what this script started; idevicesyslog ends at its next line)
    trap 'kill "$log_pid" 2>/dev/null; rm -f "$seen"' EXIT
    trap 'exit 130' INT TERM
fi

if [ -n "$start" ]; then
    device="$udid"
    [ -n "$device" ] || device=$(xcrun devicectl list devices 2>/dev/null | grep -E 'physical' | grep -E 'available|connected' \
        | grep -oE '[0-9A-F]{8}-[0-9A-F]{16}|[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}' | head -1)
    [ -n "$device" ] || { echo "remote_ios: no paired device found (xcrun devicectl list devices)" >&2; exit 1; }
    xcrun devicectl device process launch --terminate-existing --environment-variables "$env_json" \
        --device "$device" "$start" >/dev/null
    echo "== $start starts with RF_INSPECT=remote"
fi

if [ "$code" = 1 ]; then
    tries=0
    while [ "$tries" -lt 40 ] && [ ! -s "$seen" ]; do
        tries=$((tries + 1))
        sleep 0.5
    done
    if [ ! -s "$seen" ]; then
        echo "== no pairing code in the device log in 20 seconds. The app shows it in a banner at the top of its screen."
        echo "   An app that started before writes no new line: use --start <bundle id>. No banner either: the app does"
        echo "   not run with RF_INSPECT=remote, or it is a release build without the feature remote-inspect."
    fi
fi

echo "== 127.0.0.1:$local_port on this computer is port $port of the app (over USB); Ctrl+C ends it"
echo "connect with:  rf-inspect-ui --connect 127.0.0.1:$local_port"
echo "          or:  rf-inspect --connect 127.0.0.1:$local_port tree"
[ "$code" = 1 ] || echo "the pairing code is in the banner at the top of the app's screen (or run with --code)"
echo "$foreground"
if [ -n "$udid" ]; then
    iproxy -u "$udid" "$local_port:$port"
else
    iproxy "$local_port:$port"
fi
