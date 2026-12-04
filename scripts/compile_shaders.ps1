# Compile the shaders (UI and built-in 3D) to SPIR-V, on Windows. The same as
# scripts/compile_shaders.sh. The .spv files are checked in, so the Rust
# build never needs glslc. Run this after changing a file in shaders\, and
# after a change to ui.vert or ui.frag also `cargo run -p rf-shadergen`
# (it makes the HLSL, MSL and WGSL shaders from them).
#
#   powershell -ExecutionPolicy Bypass -File scripts\compile_shaders.ps1
#
# glslc and spirv-val come with the Vulkan SDK: they are taken from PATH,
# else from the SDK's Bin folder (VULKAN_SDK). spirv-val is used when it is
# there. (scripts\compile_shaders_hlsl.ps1 is another script: it compiles
# the HLSL shaders for Direct3D.)
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "win_common.ps1")

$root = Split-Path -Parent $PSScriptRoot

# A program of the Vulkan SDK: on PATH, else in the SDK's Bin folder.
function Find-VulkanTool([string]$Name) {
    $path = Find-Program $Name
    if (-not $path -and $env:VULKAN_SDK) { $path = Find-Program (Join-Path $env:VULKAN_SDK "Bin\$Name") }
    return $path
}
$glslc = Find-VulkanTool "glslc.exe"
if (-not $glslc) {
    Write-Err "compile_shaders: glslc is not installed (it comes with the Vulkan SDK)"
    exit 127
}
$spirv_val = Find-VulkanTool "spirv-val.exe"

# source, output, extra options, target (vulkan1.3 unless given)
function Invoke-Compile([string]$Source, [string]$Output, [string[]]$Options = @(), [string]$Target = "vulkan1.3") {
    Invoke-Tool $glslc (@("-O", "--target-env=$Target") + $Options + @($Source, "-o", $Output))
    if ($spirv_val) {
        Invoke-Tool $spirv_val @("--target-env", $Target, $Output)
    }
}

Push-Location (Join-Path $root "shaders")
try {
    foreach ($shader in "ui.vert", "mesh3d.vert", "mesh3d.frag") {
        Invoke-Compile $shader "$shader.spv"
    }
    # The UI fragment shader always has LCD: rf-vulkan uses one shader for the
    # pipelines with and without dual-source blending (see ui.frag).
    Invoke-Compile "ui.frag" "ui.frag.spv" @("-DLCD")
    # the UI fragment shader for batches with a transform (see ui.frag)
    Invoke-Compile "ui.frag" "ui.transform.frag.spv" @("-DTRANSFORMS", "-DLCD")
    # the UI fragment shader for effect instances: layers and filters (see ui.frag)
    # It uses `discard`. For Vulkan 1.3 glslc turns that into "demote to helper
    # invocation", a feature a device must turn on. For 1.2 it is a plain kill,
    # which every device runs.
    Invoke-Compile "ui.frag" "ui.effects.frag.spv" @("-DEFFECTS", "-DLCD") "vulkan1.2"
    # the UI fragment shader for the steps of SVG filter graphs (see ui.frag)
    Invoke-Compile "ui.frag" "ui.filters.frag.spv" @("-DFILTERS", "-DLCD") "vulkan1.2"
    # the 3D fragment shader for draws with a base color texture (see mesh3d.frag)
    Invoke-Compile "mesh3d.frag" "mesh3d.textured.frag.spv" @("-DTEXTURED")
    # the 3D shaders for draws with a material (see mesh3d.material.frag); the
    # pixel shader uses `discard`, so it is made for Vulkan 1.2 like the effects
    Invoke-Compile "mesh3d.vert" "mesh3d.material.vert.spv" @("-DMATERIAL")
    Invoke-Compile "mesh3d.material.frag" "mesh3d.material.frag.spv" @() "vulkan1.2"
    Get-ChildItem -Filter *.spv | Sort-Object Name | Format-Table Name, Length
} finally {
    Pop-Location
}
exit 0
