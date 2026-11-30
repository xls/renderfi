#!/bin/sh
# Build and run a C example against the static C library.
#   scripts/build_c_example.sh          examples/c/hello.c (headless, a PNG)
#   scripts/build_c_example.sh window   examples/c/window.c (a real window;
#                                        RF_AUTOCLOSE_MS=2000 closes it)
set -eu
cd "$(dirname "$0")/.."
name=${1:-hello}
cargo build -q --release --features rf-capi/cpu-renderer -p rf-capi
mkdir -p out
cc -std=c11 -Wall -Wextra -pedantic -O2 -Iinclude "examples/c/$name.c" \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o "out/${name}_c"
"./out/${name}_c"
