#!/bin/sh
# Build the QuickJS example host (examples/quickjs: JavaScript and TypeScript)
# and run its headless test (no windows). Linux and macOS; on Windows the same
# script is build_quickjs_example.ps1 (.cmd for cmd.exe).
#
#   scripts/build_quickjs_example.sh             build everything, run the test
#   scripts/build_quickjs_example.sh --no-test   only build out/quickjs/rf_qjs_host
#   scripts/build_quickjs_example.sh --no-cargo  use the C library that is built already
#   scripts/build_quickjs_example.sh --no-fetch  do not download QuickJS
#   scripts/build_quickjs_example.sh --bench     build, then run the benchmark
#
# It builds the C library (cargo build --release -p rf-capi --features cpu-renderer), gets QuickJS
# (scripts/bootstrap_quickjs.sh, pinned in third_party/quickjs.lock), builds
# it once into out/quickjs/, then the generated bindings (bindings/quickjs)
# and the host. When there is no C or C++ compiler, or QuickJS is not there
# and cannot be fetched, it prints "skipped: ..." and exits with 77, so a
# test that runs it can skip instead of fail.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
cargo=1
test=1
fetch=1
bench=0
for a in "$@"; do
    case "$a" in
    --no-cargo) cargo=0 ;;
    --no-test) test=0 ;;
    --no-fetch) fetch=0 ;;
    --bench) bench=1 ; test=0 ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
    esac
done

cxx=${CXX:-c++}
cc=${CC:-cc}
if ! command -v "$cxx" >/dev/null 2>&1 || ! command -v "$cc" >/dev/null 2>&1; then
    echo "skipped: no C or C++ compiler ($cc, $cxx); set CC and CXX"
    exit 77
fi

qjs_dir=third_party/quickjs
if [ $fetch = 1 ] && ! scripts/bootstrap_quickjs.sh; then
    echo "skipped: QuickJS could not be fetched (run scripts/bootstrap_quickjs.sh)"
    exit 77
fi
if [ ! -f "$qjs_dir/quickjs-amalgam.c" ]; then
    echo "skipped: QuickJS is not in third_party/quickjs (run scripts/bootstrap_quickjs.sh)"
    exit 77
fi

target=${CARGO_TARGET_DIR:-$root/target}
if [ $cargo = 1 ]; then
    cargo build -q --release -p rf-capi --features cpu-renderer
fi
lib="$target/release/librenderfi_c.a"
if [ ! -f "$lib" ]; then
    echo "skipped: $lib is not built (cargo build --release -p rf-capi --features cpu-renderer)"
    exit 77
fi

out=out/quickjs
version=$(cat $qjs_dir/.version 2>/dev/null || echo unknown)
mkdir -p "$out"
qobj="$out/quickjs-$version.o"
if [ ! -f "$qobj" ]; then
    echo "building QuickJS $version into $qobj"
    $cc -std=gnu11 -O2 -w -c "$qjs_dir/quickjs-amalgam.c" -o "$qobj"
fi

# the generated bindings and the host
# QuickJS is upstream code: -isystem keeps its warnings out of ours
inc="-isystem $qjs_dir -Iinclude -Ibindings/quickjs -Iexamples/quickjs"
flags="-std=c++17 -O2 -Wall -Wextra $inc"
if [ ! -f "$out/renderfi_qjs.o" ] || [ bindings/quickjs/renderfi_qjs.cpp -nt "$out/renderfi_qjs.o" ] || [ bindings/quickjs/renderfi_qjs.h -nt "$out/renderfi_qjs.o" ]; then
    echo "building the bindings (bindings/quickjs/renderfi_qjs.cpp)"
    $cxx $flags -c bindings/quickjs/renderfi_qjs.cpp -o "$out/renderfi_qjs.o"
fi
for f in host test completion tsparse; do
    rm -f "$out/$f.o"
    $cxx $flags -c examples/quickjs/$f.cpp -o "$out/$f.o" &
done
wait
for f in host test completion tsparse; do
    [ -f "$out/$f.o" ] || { echo "the build of examples/quickjs/$f.cpp failed" >&2; exit 1; }
done
case $(uname -s) in Darwin) syslibs="-lpthread -lm" ;; *) syslibs="-lpthread -ldl -lm" ;; esac
$cxx -o "$out/rf_qjs_host" "$out/host.o" "$out/test.o" "$out/completion.o" "$out/tsparse.o" "$out/renderfi_qjs.o" "$qobj" "$lib" $syslibs
echo "built $out/rf_qjs_host"

if [ $test = 1 ]; then
    rm -rf "$out/work"
    RF_PLATFORM=headless RF_QJS_WORK="$out/work" "$out/rf_qjs_host" --test examples/quickjs/scripts
fi
if [ $bench = 1 ]; then
    RF_PLATFORM=headless "$out/rf_qjs_host" --bench
fi
