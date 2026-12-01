#!/bin/sh
# Type-check the macOS code from a machine that is not a Mac (no linker, no
# SDK). Nothing is linked or run: RF_CHECK_ONLY=1 skips the C build of fatmap.
#
#   scripts/check-apple.sh            check
#   scripts/check-apple.sh clippy     clippy
#
# Needs the Rust targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin
# RF_TOOLCHAIN_BIN: the bin folder of a rustup toolchain that has them, when
# the cargo on PATH does not.
set -e
cd "$(dirname "$0")/.."
cmd="${1:-check}"
if [ -n "$RF_TOOLCHAIN_BIN" ]; then
    export RUSTC="$RF_TOOLCHAIN_BIN/rustc"
    export PATH="$RF_TOOLCHAIN_BIN:$PATH"
    cargo="$RF_TOOLCHAIN_BIN/cargo"
    # run the toolchain's own cargo-clippy, not a rustup link on PATH
    [ "$cmd" = clippy ] && cargo="$RF_TOOLCHAIN_BIN/cargo-clippy"
else
    cargo=cargo
fi
export RF_CHECK_ONLY=1
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/xcheck}"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    echo "== $cmd $target"
    "$cargo" "$cmd" --target "$target" \
        -p rf-objc -p rf-metal -p rf-services -p rf-http -p rf-net -p net-demo -p rf-platform -p rf-access -p rf-term -p rf-terminal -p terminal-demo -p rf-app -p renderfi -p rf-widgets \
        -p modeler -p vterm -p multiwindow -p rf-lsp -p code -p skins -p showcase -p rf-capi -p rf-audio -p mixer -p rf-video
done
