#!/bin/sh
# The renderfi regression set: the seven scenarios without a window, on
# the CPU renderer, in well under a minute. Prints the RFBENCH lines and
# writes bench/results/<date>-<machine>-renderfi-only.md.
#
#   sh bench/renderfi-only/run.sh                 # build, run, write the result
#   sh bench/renderfi-only/run.sh --out -         # print the result instead
#   python3 bench/compare.py OLD.md NEW.md        # then compare with a stored result
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} cargo build --release -p rf-bench --bin rf-bench-headless
python3 bench/run.py --renderfi-only "$@"
