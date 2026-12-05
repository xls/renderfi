#!/bin/sh
# Build the AngelScript example host (examples/angelscript) and run its
# headless test (no windows). Linux; on Windows the same script is
# build_angelscript_example.ps1 (.cmd for cmd.exe), and
# docs/guide/scripting.md has the steps for macOS.
#
#   scripts/build_angelscript_example.sh             build everything, run the test
#   scripts/build_angelscript_example.sh --no-test   only build out/angelscript/rf_as_host
#   scripts/build_angelscript_example.sh --no-cargo  use the C library that is built already
#   scripts/build_angelscript_example.sh --no-fetch  do not download AngelScript
#
# It builds the C library (cargo build --release -p rf-capi --features cpu-renderer), gets AngelScript
# (scripts/bootstrap_angelscript.sh, pinned in third_party/angelscript.lock),
# builds it once into out/angelscript/, then the generated bindings
# (bindings/angelscript) and the host. When there is no C++ compiler, or
# AngelScript is not there and cannot be fetched, it prints "skipped: ..." and
# exits with 77, so a test that runs it can skip instead of fail.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
cargo=1
test=1
fetch=1
for a in "$@"; do
    case "$a" in
    --no-cargo) cargo=0 ;;
    --no-test) test=0 ;;
    --no-fetch) fetch=0 ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
    esac
done

cxx=${CXX:-c++}
if ! command -v "$cxx" >/dev/null 2>&1; then
    echo "skipped: no C++ compiler ($cxx); set CXX to one"
    exit 77
fi

as_dir=third_party/angelscript/sdk
if [ $fetch = 1 ] && ! scripts/bootstrap_angelscript.sh; then
    echo "skipped: AngelScript could not be fetched (run scripts/bootstrap_angelscript.sh)"
    exit 77
fi
if [ ! -f "$as_dir/angelscript/include/angelscript.h" ]; then
    echo "skipped: AngelScript is not in third_party/angelscript (run scripts/bootstrap_angelscript.sh)"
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

# AngelScript's native calling conventions need code for each CPU; the
# bindings use only the generic one, so other CPUs build it portable.
case $(uname -m) in
x86_64 | amd64) defs="" ; flavor=native ;;
*) defs="-DAS_MAX_PORTABILITY" ; flavor=portable ;;
esac

out=out/angelscript
version=$(cat third_party/angelscript/.version 2>/dev/null || echo unknown)
asobj="$out/angelscript-$version-$flavor"
aslib="$asobj/libangelscript.a"
jobs=${JOBS:-4}
addons="scriptarray/scriptarray.cpp scriptstdstring/scriptstdstring.cpp scriptstdstring/scriptstdstring_utils.cpp scriptmath/scriptmath.cpp scripthelper/scripthelper.cpp"
# AngelScript is upstream code: -isystem keeps its warnings out of ours
inc="-isystem $as_dir/angelscript/include -isystem $as_dir/add_on/scriptarray -isystem $as_dir/add_on/scriptstdstring -isystem $as_dir/add_on/scriptmath -isystem $as_dir/add_on/scripthelper -isystem $as_dir/add_on -Iinclude -Ibindings/angelscript"

if [ ! -f "$aslib" ]; then
    echo "building AngelScript $version ($flavor) into $asobj"
    mkdir -p "$asobj"
    srcdir="$as_dir/angelscript/source"
    files=""
    for f in "$srcdir"/*.cpp; do files="$files $f"; done
    for f in $addons; do files="$files $as_dir/add_on/$f"; done
    # each file to its own object, $jobs at a time
    printf '%s\n' $files | xargs -P "$jobs" -I{} sh -c \
        'o="$1/$(basename "$2" .cpp).o"; '"$cxx"' -std=c++17 -O2 -fno-strict-aliasing '"$defs $inc"' -c "$2" -o "$o"' _ "$asobj" {}
    ar rcs "$aslib" "$asobj"/*.o
fi

# the generated bindings and the host
mkdir -p "$out"
flags="-std=c++17 -O2 -Wall -Wextra $defs $inc"
if [ ! -f "$out/renderfi_as.o" ] || [ bindings/angelscript/renderfi_as.cpp -nt "$out/renderfi_as.o" ] || [ bindings/angelscript/renderfi_as.h -nt "$out/renderfi_as.o" ]; then
    echo "building the bindings (bindings/angelscript/renderfi_as.cpp)"
    $cxx $flags -c bindings/angelscript/renderfi_as.cpp -o "$out/renderfi_as.o"
fi
$cxx $flags -c examples/angelscript/host.cpp -o "$out/host.o"
$cxx $flags -c examples/angelscript/completion.cpp -o "$out/completion.o"
$cxx -o "$out/rf_as_host" "$out/host.o" "$out/completion.o" "$out/renderfi_as.o" "$aslib" "$lib" -lpthread -ldl -lm
echo "built $out/rf_as_host"

# the example plugin in C as a shared library, for the test of native plugins
case $(uname -s) in Darwin) soext=dylib ;; *) soext=so ;; esac
cc=${CC:-cc}
mkdir -p "$out/plugins/gauge"
if command -v "$cc" >/dev/null 2>&1; then
    $cc -std=c11 -Wall -Wextra -O2 -fPIC -fvisibility=hidden -DRF_PLUGIN_DYNAMIC -shared -Iinclude -Iexamples/plugins/gauge \
        examples/plugins/gauge/gauge.c -o "$out/plugins/gauge/libgauge.$soext"
    cp examples/plugins/gauge/gauge.rfplugin "$out/plugins/gauge/"
fi

if [ $test = 1 ]; then
    rm -rf "$out/work"
    RF_PLATFORM=headless RF_AS_WORK="$out/work" RF_AS_PLUGINS="$out/plugins" "$out/rf_as_host" --test examples/angelscript/scripts
fi
