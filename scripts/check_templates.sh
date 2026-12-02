#!/bin/sh
# Build and test the templates: templates/app (an app in a repository of its
# own) and templates/plugin (a widget as a plugin in a repository of its
# own). They are outside the workspace, with their own Cargo.lock, so the
# workspace tests do not build them. No windows: the tests are headless.
# On Windows the same script is check_templates.ps1 (.cmd for cmd.exe).
#
#   scripts/check_templates.sh           build and test both
#   scripts/check_templates.sh clippy    also cargo clippy -D warnings on both
#
# The app's tests draw with the CPU renderer: run scripts/bootstrap.sh once.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}/templates
for t in app plugin; do
    manifest="$root/templates/$t/Cargo.toml"
    cargo test -q --release --manifest-path "$manifest" --target-dir "$target"
    if [ "${1:-}" = clippy ]; then
        cargo clippy -q --release --all-targets --manifest-path "$manifest" --target-dir "$target" -- -D warnings
    fi
done
# the app on the phones: type-checked (nothing linked) when the Rust
# targets are there
for t in aarch64-linux-android aarch64-apple-ios; do
    if rustup target list --installed 2>/dev/null | grep -qx "$t"; then
        RF_CHECK_ONLY=1 cargo check -q --release --target "$t" --manifest-path "$root/templates/app/Cargo.toml" --target-dir "$target"
        echo "templates: the app type-checks for $t"
    fi
done
echo "templates: app and plugin build and pass their tests"
