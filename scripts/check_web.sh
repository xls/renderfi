#!/bin/sh
# Type-check (or lint) the web build: the crates an app for a browser uses,
# for wasm32-unknown-unknown. Nothing is linked and nothing runs.
#
# Usage: scripts/check_web.sh [check|clippy] [cargo arguments]
#   scripts/check_web.sh                  # check the web apps and all they use
#   scripts/check_web.sh clippy           # the same with clippy
#   scripts/check_web.sh clippy -- -D warnings
#   scripts/check_web.sh check -p rf-webgpu
#
# Without a toolchain for the target (scripts/web_env.sh says how to get
# one) the script says so and ends with success: a machine that cannot
# build for the web skips this check.
set -e
cd "$(dirname "$0")/.."
cmd=${1:-check}
[ $# -gt 0 ] && shift
# The three web apps bring in every crate of the web build. They are the
# packages unless the arguments name some (`-- -D warnings` names none).
case " $* " in
*" -p "* | *" --package"* | *" --workspace "*) ;;
*) set -- -p web-hello -p web-effects -p web-3d -p game-hud -p showcase -p web-parity -p modeler -p rf-services -p rf-webgpu -p rf-net -p rf-store -p rf-query -p rf-terminal -p rf-video "$@" ;;
esac

. scripts/web_env.sh
if ! web_toolchain; then
    echo "check_web: SKIPPED"
    exit 0
fi
# Run clippy's own program: `cargo clippy` may find another toolchain's.
if [ "$cmd" = clippy ] && command -v cargo-clippy >/dev/null; then
    exec cargo-clippy clippy --target "$WEB_TARGET" "$@"
fi
exec cargo "$cmd" --target "$WEB_TARGET" "$@"
