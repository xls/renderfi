#!/bin/sh
# Build and run the C, C++ and Python code of docs/guide/c-and-bindings.md,
# the Python native widget of docs/guide/native-widgets.md and the
# Python code of README.md.
# (The Rust code is run by `cargo test -p renderfi --test guide`.)
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p rf-capi --features cpu-renderer
mkdir -p out
cc -std=c11 -Wall -Wextra -pedantic -O2 -Iinclude examples/c/guide.c \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/guide_c
./out/guide_c
c++ -std=c++20 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/guide.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/guide_cpp
./out/guide_cpp
python3 examples/python/guide.py
python3 examples/python/widget.py
python3 examples/python/window.py --test
python3 examples/python/async_fetch.py
python3 examples/python/intl.py
python3 examples/python/hello.py
python3 examples/python/terminal.py
