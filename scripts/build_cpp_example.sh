#!/bin/sh
# Build and run the C++ examples (examples/cpp) against the static C library.
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release -p rf-capi
mkdir -p out
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/hello.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/hello_cpp
./out/hello_cpp
# a native widget written in C++ (rf::NativeWidget)
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/scope.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/scope_cpp
./out/scope_cpp
# native widgets that place their children and lay out text
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/board.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/board_cpp
./out/board_cpp
