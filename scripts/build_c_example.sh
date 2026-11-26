#!/bin/sh
# Build and run examples/c/hello.c against the static C library.
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p rf-capi
mkdir -p out
cc -std=c11 -Wall -Wextra -pedantic -O2 -Iinclude examples/c/hello.c \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/hello_c
./out/hello_c
