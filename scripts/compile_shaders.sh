#!/bin/sh
# Compile the shaders (UI and built-in 3D) to SPIR-V. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders/, and
# after a change to ui.vert or ui.frag also `cargo run -p rf-shadergen`
# (it makes the HLSL, MSL and WGSL shaders from them).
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
for shader in ui.vert mesh3d.vert mesh3d.frag; do
    compile "$shader" "$shader.spv" ""
done
# The UI fragment shader always has LCD: rf-vulkan uses one shader for the
# pipelines with and without dual-source blending (see ui.frag).
compile ui.frag ui.frag.spv -DLCD
# the UI fragment shader for batches with a transform (see ui.frag)
compile ui.frag ui.transform.frag.spv "-DTRANSFORMS -DLCD"
# the UI fragment shader for effect instances: layers and filters (see ui.frag)
# It uses `discard`. For Vulkan 1.3 glslc turns that into "demote to helper
# invocation", a feature a device must turn on. For 1.2 it is a plain kill,
# which every device runs.
compile ui.frag ui.effects.frag.spv "-DEFFECTS -DLCD" vulkan1.2
# the UI fragment shader for the steps of SVG filter graphs (see ui.frag)
compile ui.frag ui.filters.frag.spv "-DFILTERS -DLCD" vulkan1.2
# the 3D fragment shader for draws with a base color texture (see mesh3d.frag)
compile mesh3d.frag mesh3d.textured.frag.spv -DTEXTURED
# the 3D shaders for draws with a material (see mesh3d.material.frag); the
# pixel shader uses `discard`, so it is made for Vulkan 1.2 like the effects
compile mesh3d.vert mesh3d.material.vert.spv -DMATERIAL
compile mesh3d.material.frag mesh3d.material.frag.spv "" vulkan1.2
ls -l ./*.spv
