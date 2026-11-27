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
check -p rf-capi --no-default-features --features "renderfi/default-fonts"   # the slimmest C library
check --workspace --all-targets          # everything

if [ "$failed" != 0 ]; then
    echo "some feature combinations do not build"
    exit 1
fi
echo "all feature combinations build"

[ "${1:-}" = size ] || exit 0

# ---- the size table ---------------------------------------------------------
# Release builds with the `dist` profile (LTO, one codegen unit, no
# symbols). Resident memory is the peak while the app shows one frame on
# the headless platform (no window on the screen) and quits.
cargo build -q --profile dist -p slim-builds --bin hello --bin slim
cargo build -q --profile dist -p game-hud
cargo build -q --profile dist -p modeler
row() {
    name=$1
    bin=target/dist/$2
    size=$(wc -c <"$bin")
    rss=-
    if [ -x /usr/bin/time ]; then
        rss=$(RF_PLATFORM=headless RF_AUTOCLOSE_MS=1500 /usr/bin/time -f %M "$bin" 2>&1 >/dev/null | tail -n 1)
    fi
    printf '| %-10s | %6.1f MB | %6s MB |\n' "$name" "$(echo "$size / 1048576" | bc -l)" "$(echo "${rss:-0} / 1024" | bc)"
}
echo "| build      |  binary   | resident  |"
echo "|------------|-----------|-----------|"
row hello hello
row game-hud game-hud
row slim slim
row full modeler
