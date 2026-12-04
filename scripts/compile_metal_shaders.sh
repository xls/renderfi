#!/bin/sh
# Compile the Metal shaders (shaders/msl/*.metal) to .metallib files.
# Run this on a Mac with Xcode (or its command line tools) after changing a
# file in shaders/msl/. (ui.metal is made from the GLSL UI shaders by
# `cargo run -p rf-shadergen`.)
#
# This step is optional. Without the .metallib files rf-metal compiles the
# MSL sources when the renderer starts. With all six files present the next
# `cargo build` puts them into the program instead (crates/rf-metal/build.rs)
# and nothing is compiled at run time. Delete them to go back.
#
# A .metallib is made for one system. The default is macOS; for iOS run
#   SDK=iphoneos scripts/compile_metal_shaders.sh
# (and for the simulator SDK=iphonesimulator). Build each system's program
# with its own files.
set -eu
cd "$(dirname "$0")/../shaders/msl"
SDK="${SDK:-macosx}"
# source, output, extra options
compile() {
    xcrun -sdk "$SDK" metal -c $3 "$1" -o "$2.air"
    xcrun -sdk "$SDK" metallib "$2.air" -o "$2"
    rm "$2.air"
}
compile ui.metal ui.metallib ""
# the variants of the UI shaders (see the head of ui.metal)
compile ui.metal ui.transform.metallib -DTRANSFORMS
compile ui.metal ui.effects.metallib -DEFFECTS
compile ui.metal ui.filters.metallib -DFILTERS
compile ui.metal ui.lcd.metallib -DLCD
compile mesh3d.metal mesh3d.metallib ""
# the pixel shader of 3D materials (made by rf-shadergen)
compile mesh3d.material.metal mesh3d.material.metallib ""
ls -l ./*.metallib
