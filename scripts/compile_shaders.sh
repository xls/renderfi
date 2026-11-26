#!/bin/sh
# Compile the shaders (UI and built-in 3D) to SPIR-V. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders/.
set -eu
cd "$(dirname "$0")/../shaders"
for shader in ui.vert ui.frag mesh3d.vert mesh3d.frag; do
    glslc -O --target-env=vulkan1.3 "$shader" -o "$shader.spv"
    if command -v spirv-val >/dev/null; then
        spirv-val --target-env vulkan1.3 "$shader.spv"
    fi
done
ls -l ./*.spv
