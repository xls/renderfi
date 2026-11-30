#!/bin/sh
# Build and run the Swift example (examples/swift) against the static C library.
# Needs swift (Xcode or the command line tools on macOS, swift.org on Linux).
set -eu
cd "$(dirname "$0")/.."
command -v swift >/dev/null || { echo "swift is not installed" >&2; exit 1; }
cargo build -q --release --features rf-capi/cpu-renderer -p rf-capi
# the system libraries and frameworks the Rust static library needs, as linker flags
# (rustc prints them only when it builds the crate: touch it so that it does)
touch crates/rf-capi/src/lib.rs
NATIVE=$(cargo rustc -q --release -p rf-capi --features cpu-renderer --lib --crate-type staticlib -- --print native-static-libs 2>&1 \
    | sed -n 's/.*native-static-libs: //p' | tail -n 1)
FLAGS=""
FRAMEWORK=0
for word in $NATIVE; do
    if [ "$FRAMEWORK" = 1 ]; then
        FLAGS="$FLAGS -Xlinker -framework -Xlinker $word"
        FRAMEWORK=0
    elif [ "$word" = "-framework" ]; then
        FRAMEWORK=1
    else
        FLAGS="$FLAGS -Xlinker $word"
    fi
done
mkdir -p out
# shellcheck disable=SC2086
swift build -c release --package-path examples/swift $FLAGS
"$(swift build -c release --package-path examples/swift --show-bin-path)/Demo"
