#!/bin/sh
# Type-check the Android code (no NDK, no linker: nothing is linked or run).
# RF_CHECK_ONLY=1 skips the C build of fatmap.
#
#   scripts/check_android.sh            check
#   scripts/check_android.sh clippy     clippy (warnings are errors)
#
# Needs the Rust target: rustup target add aarch64-linux-android. Skipped
# (with a note) when it is missing.
#
# Clippy's missing_const_for_thread_local is allowed here: for Android it
# reports thread_local! blocks whose initializer is const already (the macro
# expands differently for this target). Every other lint counts.
# Twins: check_android.ps1, check_android.cmd.
set -e
cd "$(dirname "$0")/.."
cmd="${1:-check}"
target=aarch64-linux-android
if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
    echo "== skip $target (rustup target add $target)"
    exit 0
fi
export RF_CHECK_ONLY=1
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/xcheck-android}"
set -- "$cmd" --target "$target" --all-targets \
    -p rf-jni -p rf-platform -p rf-vulkan -p rf-app -p renderfi -p rf-widgets -p rf-text \
    -p rf-services -p rf-http -p rf-net -p rf-audio -p rf-intl -p rf-capi \
    -p showcase -p modeler -p web-3d -p web-hello -p game-hud -p mixer -p net-demo
echo "== $cmd $target"
if [ "$cmd" = clippy ]; then
    cargo "$@" -- -D warnings -A clippy::missing_const_for_thread_local
else
    cargo "$@"
fi
