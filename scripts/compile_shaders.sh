#!/bin/sh
# Compile the shaders (UI and built-in 3D) to SPIR-V. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders/.
set -eu
cd "$(dirname "$0")/../shaders"
# source, output, extra options
compile() {
    glslc -O --target-env=vulkan1.3 $3 "$1" -o "$2"
    if command -v spirv-val >/dev/null; then
        spirv-val --target-env vulkan1.3 "$2"
    fi
}
for shader in ui.vert ui.frag mesh3d.vert mesh3d.frag; do
    compile "$shader" "$shader.spv" ""
done
# the UI fragment shader for batches with a transform (see ui.frag)
compile ui.frag ui.transform.frag.spv -DTRANSFORMS
# the 3D fragment shader for draws with a base color texture (see mesh3d.frag)
compile mesh3d.frag mesh3d.textured.frag.spv -DTEXTURED
ls -l ./*.spv
