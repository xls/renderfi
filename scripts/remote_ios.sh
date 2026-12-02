#!/bin/sh
# Reach an app on an iPhone or iPad from the desktop tools: forward its
# remote inspection port over USB with iproxy (libimobiledevice, which
# talks to the usbmuxd of macOS). It runs until Ctrl+C. See
# docs/guide/inspecting.md, "Remote devices".
#
#   # the app, with the listener (build_ios.sh makes a release build: it needs the feature)
#   RF_INSPECT=remote scripts/build_ios.sh showcase --device --run --features rf-app/remote-inspect
#   scripts/remote_ios.sh                                            # iproxy 47815:47815
#
# Then, in another terminal:
#   rf-inspect-ui --connect 127.0.0.1:47815      # asks for the pairing code the app shows
#   rf-inspect --connect 127.0.0.1:47815 --code 418207 tree
#
#   --port N     the app's port on the device (default: RF_INSPECT_PORT, else 47815)
#   --local N    the port on this computer (default: the same)
#   --udid U     the device (default: RF_IOS_DEVICE, else the only one)
#
# The simulator needs no forward: its apps share the Mac's network, so
# connect to 127.0.0.1:47815 at once.
# iproxy: brew install libimobiledevice. (xcrun devicectl installs and
# starts apps, but it forwards no ports.)
# No twins: iOS apps are built and run from a Mac only.
set -e
port="${RF_INSPECT_PORT:-47815}"
local_port=""
udid="${RF_IOS_DEVICE:-}"
while [ $# -gt 0 ]; do
    case "$1" in
        --port) port="$2"; shift ;;
        --local) local_port="$2"; shift ;;
        --udid) udid="$2"; shift ;;
        --help) sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "remote_ios: no option '$1' (see --help)" >&2; exit 2 ;;
    esac
    shift
done
[ -n "$local_port" ] || local_port="$port"
if ! command -v iproxy >/dev/null 2>&1; then
    echo "remote_ios: no iproxy (brew install libimobiledevice)." >&2
    echo "The simulator needs none: connect to 127.0.0.1:$port at once." >&2
    exit 1
fi
echo "== 127.0.0.1:$local_port on this computer is port $port of the app (over USB); Ctrl+C ends it"
echo "connect with:  rf-inspect-ui --connect 127.0.0.1:$local_port"
echo "          or:  rf-inspect --connect 127.0.0.1:$local_port tree"
echo "the pairing code is in the banner at the top of the app's window, and in its log"
if [ -n "$udid" ]; then
    exec iproxy -u "$udid" "$local_port:$port"
fi
exec iproxy "$local_port:$port"
