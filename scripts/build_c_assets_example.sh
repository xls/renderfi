#!/bin/sh
# Pack examples/c/assets into a C array and build examples/c/assets.c with it:
# one binary that needs no files next to it.
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p rf-capi --features cpu-renderer
cargo build -q --release -p rf-bundle
mkdir -p out
target/release/rf-bundle pack examples/c/assets -o out/assets.c
cc -std=c11 -Wall -Wextra -pedantic -O2 -Iinclude examples/c/assets.c out/assets.c \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/assets_c
./out/assets_c
