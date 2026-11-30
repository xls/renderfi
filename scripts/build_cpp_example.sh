#!/bin/sh
# Build and run the C++ examples (examples/cpp) against the static C library.
# The header is C++17; hello, board and guide use C++20 designated
# initializers (`ui.renderToImage({.path = out, .width = 560, .height = 180})`).
set -eu
cd "$(dirname "$0")/.."
cargo build -q --release --features rf-capi/cpu-renderer -p rf-capi
mkdir -p out
c++ -std=c++20 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/hello.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/hello_cpp
./out/hello_cpp
# a native widget written in C++ (rf::NativeWidget)
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/scope.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/scope_cpp
./out/scope_cpp
# native widgets that place their children and lay out text
c++ -std=c++20 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/board.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/board_cpp
./out/board_cpp
# a window with widgets and the run loop (here headless and short; run
# ./out/window_cpp to see the window)
c++ -std=c++17 -Wall -Wextra -pedantic -O2 -Iinclude examples/cpp/window.cpp \
   target/release/librenderfi_c.a -lpthread -ldl -lm -o out/window_cpp
RF_PLATFORM=headless RF_AUTOCLOSE_MS=200 ./out/window_cpp
