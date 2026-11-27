#!/bin/sh
# Compile the shaders (UI and built-in 3D) to SPIR-V. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders/.
set -eu
cd "$(dirname "$0")/../shaders"
# source, output, extra options, target (vulkan1.3 unless given)
compile() {
    env="${4:-vulkan1.3}"
    glslc -O --target-env="$env" $3 "$1" -o "$2"
    if command -v spirv-val >/dev/null; then
        spirv-val --target-env "$env" "$2"
    fi
}
for shader in ui.vert ui.frag mesh3d.vert mesh3d.frag; do
    compile "$shader" "$shader.spv" ""
done
# the UI fragment shader for batches with a transform (see ui.frag)
compile ui.frag ui.transform.frag.spv -DTRANSFORMS
# the UI fragment shader for effect instances: layers and filters (see ui.frag)
# It uses `discard`. For Vulkan 1.3 glslc turns that into "demote to helper
# invocation", a feature a device must turn on. For 1.2 it is a plain kill,
# which every device runs.
compile ui.frag ui.effects.frag.spv -DEFFECTS vulkan1.2
# the 3D fragment shader for draws with a base color texture (see mesh3d.frag)
compile mesh3d.frag mesh3d.textured.frag.spv -DTEXTURED
ls -l ./*.spv
