#!/bin/sh
# Build the important combinations of Cargo features with `cargo check`:
# each crate with no default features, each feature alone on top of none,
# the slim and the game presets, and everything. Run it before a release
# (it is not part of `cargo test`). See docs/guide/slim-builds.md.
#
# Usage:
#   scripts/check_features.sh          # the checks
#   scripts/check_features.sh size     # also the size table: dist builds of
#                                      # hello, game-hud, slim and the modeler,
#                                      # with their size and resident memory
#   scripts/check_features.sh size-only # the size table without the checks
#
# CARGO_BUILD_JOBS limits the parallel jobs, as for any cargo command.
set -eu
cd "$(dirname "$0")/.."

failed=0
check() {
    echo "== cargo check $*"
    if ! cargo check -q "$@"; then
        echo "FAILED: cargo check $*"
        failed=1
    fi
}

# check_crate <package> <feature>...: no default features, then each
# feature alone, then the defaults.
check_crate() {
    pkg=$1
    shift
    check -p "$pkg" --no-default-features
    for f in "$@"; do
        check -p "$pkg" --no-default-features --features "$f"
    done
    check -p "$pkg"
}

if [ "${1:-}" != size-only ]; then
check_crate rf-image jpeg webp gif tiff bmp ico tga qoi psd hdr dds
check_crate rf-text bidi color-emoji system-fonts
check_crate renderfi default-fonts bidi color-emoji system-fonts components sandbox html-preset inspect accessibility animations images jpeg
check_crate rf-widgets basic tree-view data-grid property-grid dock pickers code-editor node-graph skins
check_crate rf-access bridge
check_crate rf-app tools accessibility
check_crate rf-capi widgets code-editor lsp tools accessibility images

# the presets of the guide
check -p slim-builds                     # core + basic widgets, no tools, PNG and JPEG
check -p game-hud                        # core only, no widgets, no tools
check -p rf-capi --no-default-features --features default-fonts,animations   # the slimmest C library
check --workspace --all-targets          # everything

if [ "$failed" != 0 ]; then
    echo "some feature combinations do not build"
    exit 1
fi
echo "all feature combinations build"
fi

case "${1:-}" in size | size-only) ;; *) exit 0 ;; esac

# ---- the size table ---------------------------------------------------------
# Release builds with the `dist` profile (LTO, one codegen unit, no
# symbols), each package by itself (so its features are its own). Resident
# memory is the peak (VmHWM, Linux) while the app shows its first frames on
# the headless platform, so no window opens on the screen.
cargo build -q --profile dist -p slim-builds
cargo build -q --profile dist -p game-hud
cargo build -q --profile dist -p modeler
row() {
    bin=target/dist/$2
    RF_PLATFORM=headless RF_AUTOCLOSE_MS=2500 "$bin" >/dev/null 2>&1 &
    pid=$!
    sleep 2
    rss=$(awk '/VmHWM/ { print $2 }' "/proc/$pid/status" 2>/dev/null || echo 0)
    wait "$pid" || true
    awk -v name="$1" -v size="$(wc -c <"$bin")" -v rss="${rss:-0}" \
        'BEGIN { printf "| %-8s | %6.1f MB | %6.1f MB |\n", name, size / 1048576, rss / 1024 }'
}
echo "| build    |  binary   | resident  |"
echo "|----------|-----------|-----------|"
row hello hello
row game-hud game-hud
row slim slim
row full modeler
