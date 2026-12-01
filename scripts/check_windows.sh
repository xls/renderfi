#!/bin/sh
# Type-check (or lint) the Windows code on another OS. Nothing is linked and
# no C code is compiled (RF_CHECK_ONLY, see crates/fatmap-sys/build.rs).
#
# Needs a Rust toolchain with the Windows standard library:
#   rustup target add x86_64-pc-windows-msvc
# RF_TOOLCHAIN_BIN can point at the bin folder of another toolchain.
#
# Usage: scripts/check_windows.sh [check|clippy] [cargo arguments]
#   scripts/check_windows.sh                    # check the usual crates
#   scripts/check_windows.sh clippy -p rf-platform
set -e
cd "$(dirname "$0")/.."
cmd=${1:-check}
[ $# -gt 0 ] && shift
[ $# -eq 0 ] && set -- -p rf-net -p net-demo -p rf-platform -p rf-d3d12 -p rf-app -p rf-access -p rf-services -p renderfi -p rf-widgets -p rf-term -p rf-terminal -p terminal-demo -p modeler -p vterm -p multiwindow -p rf-lsp -p code -p skins -p showcase -p rf-capi -p rf-audio -p mixer -p rf-video
if [ -n "$RF_TOOLCHAIN_BIN" ]; then
    PATH="$RF_TOOLCHAIN_BIN:$PATH"
    export RUSTC="$RF_TOOLCHAIN_BIN/rustc"
fi
export RF_CHECK_ONLY=1
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-target/xcheck}
target=${RF_WINDOWS_TARGET:-x86_64-pc-windows-msvc}
# Run clippy's own program: `cargo clippy` may find another toolchain's.
if [ "$cmd" = clippy ] && command -v cargo-clippy >/dev/null; then
    exec cargo-clippy clippy --target "$target" "$@"
fi
exec cargo "$cmd" --target "$target" "$@"
