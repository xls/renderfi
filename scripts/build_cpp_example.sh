#!/bin/sh
# Build and run examples/cpp/hello.cpp against the static C library.
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p rf-capi
mkdir -p out
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/hello.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/hello_cpp
./out/hello_cpp
