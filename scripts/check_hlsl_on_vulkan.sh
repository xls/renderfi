#!/bin/sh
# Check the HLSL shaders (shaders/hlsl) on a machine without Windows.
#
#   scripts/check_hlsl_on_vulkan.sh        compile every variant (syntax check)
#   scripts/check_hlsl_on_vulkan.sh --run  also run the rf-vulkan tests with them
#
# glslang reads HLSL and writes SPIR-V. With --run the SPIR-V made from the
# HLSL takes the place of the checked-in .spv files while the rf-vulkan
# tests run: the HLSL (the UI shaders made by rf-shadergen, the 3D shaders
# translated by hand) must draw the same pictures as fatmap.
# The .spv files are put back afterwards. The define VULKAN_CHECK turns on
# the few lines the HLSL needs for Vulkan (bindings, y down).
#
# This checks the translation, not the Direct3D compiler: fxc is stricter in
# places. The real test is `cargo test -p rf-d3d12` on Windows.
set -eu
cd "$(dirname "$0")/../shaders"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT

# stage, source, output, extra options
compile() {
    glslangValidator -D -V --quiet -S "$1" -e main -DVULKAN_CHECK $4 "hlsl/$2" -o "$out/$3"
    if command -v spirv-val >/dev/null; then
        spirv-val --target-env vulkan1.3 "$out/$3"
    fi
}
# as Direct3D sees them: no VULKAN_CHECK
for variant in "" -DTRANSFORMS -DEFFECTS -DFILTERS -DLCD; do
    glslangValidator -D -V --quiet -S frag -e main $variant hlsl/ui.ps.hlsl -o "$out/d3d.spv"
done
glslangValidator -D -V --quiet -S vert -e main hlsl/ui.vs.hlsl -o "$out/d3d.spv"
glslangValidator -D -V --quiet -S vert -e main hlsl/mesh3d.vs.hlsl -o "$out/d3d.spv"
glslangValidator -D -V --quiet -S frag -e main hlsl/mesh3d.ps.hlsl -o "$out/d3d.spv"
glslangValidator -D -V --quiet -S frag -e main -DTEXTURED hlsl/mesh3d.ps.hlsl -o "$out/d3d.spv"
glslangValidator -D -V --quiet -S vert -e main -DMATERIAL hlsl/mesh3d.vs.hlsl -o "$out/d3d.spv"
glslangValidator -D -V --quiet -S frag -e main hlsl/mesh3d.material.ps.hlsl -o "$out/d3d.spv"

compile vert ui.vs.hlsl ui.vert.spv ""
# rf-vulkan uses one fragment shader for the plain and the LCD pipeline
compile frag ui.ps.hlsl ui.frag.spv -DLCD
compile frag ui.ps.hlsl ui.plain.frag.spv ""
compile frag ui.ps.hlsl ui.transform.frag.spv -DTRANSFORMS
compile frag ui.ps.hlsl ui.effects.frag.spv -DEFFECTS
compile frag ui.ps.hlsl ui.filters.frag.spv -DFILTERS
compile vert mesh3d.vs.hlsl mesh3d.vert.spv ""
compile frag mesh3d.ps.hlsl mesh3d.frag.spv ""
compile frag mesh3d.ps.hlsl mesh3d.textured.frag.spv -DTEXTURED
compile vert mesh3d.vs.hlsl mesh3d.material.vert.spv -DMATERIAL
compile frag mesh3d.material.ps.hlsl mesh3d.material.frag.spv ""
echo "HLSL: all variants compile"

if [ "${1:-}" = "--run" ]; then
    keep="$out/keep"
    mkdir "$keep"
    cp ./*.spv "$keep/"
    trap 'cp "$keep"/*.spv . ; rm -rf "$out"' EXIT
    for f in ui.vert.spv ui.frag.spv ui.transform.frag.spv ui.effects.frag.spv ui.filters.frag.spv mesh3d.vert.spv mesh3d.frag.spv mesh3d.textured.frag.spv mesh3d.material.vert.spv mesh3d.material.frag.spv; do
        cp "$out/$f" "$f"
    done
    (cd .. && cargo test --release -p rf-vulkan)
    echo "HLSL: the rf-vulkan tests pass with the translated shaders"
fi
