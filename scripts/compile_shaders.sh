#!/bin/sh
# Compile the UI shaders to SPIR-V. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders/.
set -eu
cd "$(dirname "$0")/../shaders"
for stage in vert frag; do
    glslc -O --target-env=vulkan1.3 "ui.$stage" -o "ui.$stage.spv"
    if command -v spirv-val >/dev/null; then
        spirv-val --target-env vulkan1.3 "ui.$stage.spv"
    fi
done
ls -l ./*.spv
