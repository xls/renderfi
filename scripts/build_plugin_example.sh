#!/bin/sh
# Build the example plugins both ways and run the example app (no windows).
# Linux and macOS; on Windows the same script is build_plugin_example.ps1
# (.cmd for cmd.exe).
#
#   scripts/build_plugin_example.sh             build everything, run the tests
#   scripts/build_plugin_example.sh --no-test   only build
#   scripts/build_plugin_example.sh --no-cargo  use the C library and the Rust plugin that are built already
#
# It builds:
#   out/plugins/folder/gauge/   the C plugin as a shared library (-DRF_PLUGIN_DYNAMIC) and its manifest
#   out/plugins/folder/meter/   the Rust plugin (its cdylib) and its manifest
#   out/plugins/plugin_app      the example app that loads that folder at run time
#   out/plugins/plugin_app_static  the example app with the C plugin linked in, installed
#                               by the table that rf-gen --static-plugins writes
# then runs both apps with --test. Without a C compiler it prints "skipped: ..."
# and exits with 77, so a test that runs it can skip instead of fail.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
cargo=1
test=1
for a in "$@"; do
    case "$a" in
    --no-cargo) cargo=0 ;;
    --no-test) test=0 ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
    esac
done

cc=${CC:-cc}
if ! command -v "$cc" >/dev/null 2>&1; then
    echo "skipped: no C compiler ($cc); set CC to one"
    exit 77
fi

target=${CARGO_TARGET_DIR:-$root/target}
if [ $cargo = 1 ]; then
    cargo build -q --release -p rf-capi --features cpu-renderer
    cargo build -q --release -p rf-plugin-meter
    cargo run -q --release -p rf-gen -- --static-plugins examples/plugins/gauge/gauge.rfplugin --out out/plugins/rf_static_plugins.c
fi
lib="$target/release/librenderfi_c.a"
case $(uname -s) in
Darwin) ext=dylib; syslibs="-framework Cocoa -framework Metal -framework QuartzCore -lc++" ;;
*) ext=so; syslibs="-lpthread -ldl -lm" ;;
esac
meter="$target/release/librf_plugin_meter.$ext"
for f in "$lib" "$meter" out/plugins/rf_static_plugins.c; do
    if [ ! -f "$f" ]; then
        echo "skipped: $f is not built (run without --no-cargo)"
        exit 77
    fi
done

out=out/plugins
flags="-std=c11 -Wall -Wextra -O2 -Iinclude -Iexamples/plugins/gauge"
mkdir -p "$out/folder/gauge" "$out/folder/meter"

# the C plugin: a shared library next to its manifest (dynamic) ...
$cc $flags -fPIC -fvisibility=hidden -DRF_PLUGIN_DYNAMIC -shared examples/plugins/gauge/gauge.c -o "$out/folder/gauge/libgauge.$ext"
cp examples/plugins/gauge/gauge.rfplugin "$out/folder/gauge/"
# ... and an object file for apps that link it in (static)
$cc $flags -c examples/plugins/gauge/gauge.c -o "$out/gauge.o"

# the Rust plugin: its cdylib next to its manifest
cp "$meter" "$out/folder/meter/"
cp examples/plugins/meter/meter.rfplugin "$out/folder/meter/"

# the example app, both ways
$cc $flags examples/plugins/app/main.c "$lib" $syslibs -o "$out/plugin_app"
$cc $flags -DRF_STATIC_PLUGINS examples/plugins/app/main.c "$out/gauge.o" "$out/rf_static_plugins.c" "$lib" $syslibs -o "$out/plugin_app_static"
echo "built $out/plugin_app and $out/plugin_app_static"

if [ $test = 1 ]; then
    RF_PLATFORM=headless "$out/plugin_app_static" --test
    RF_PLATFORM=headless "$out/plugin_app" --test "$out/folder"
fi
