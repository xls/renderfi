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
echo "templates: app and plugin build and pass their tests"
