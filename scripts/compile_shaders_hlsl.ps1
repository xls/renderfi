# Compile the HLSL shaders (shaders/hlsl) to bytecode, on Windows.
#
#   powershell -ExecutionPolicy Bypass -File scripts\compile_shaders_hlsl.ps1
#
# rf-d3d12 compiles its shaders at run time by default and keeps the result
# in a cache, so nobody has to run this. Run it to ship a program that never
# loads the shader compiler: it writes shaders\hlsl\*.cso, and
#
#   cargo build -p rf-d3d12 --features precompiled-shaders
#
# puts those files into the program. Run it again after every change of a
# file in shaders\hlsl.
#
# It needs fxc.exe from the Windows SDK (it comes with Visual Studio's
# "Desktop development with C++"). The list below is the list in
# crates\rf-d3d12\src\shaders.rs: keep the two the same.

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$dir = Join-Path $PSScriptRoot "..\shaders\hlsl"

# Find fxc.exe: on the PATH, or the newest one of the Windows SDK.
$fxc = $null
$found = @(Get-Command fxc.exe -CommandType Application -ErrorAction SilentlyContinue)
if ($found.Count -gt 0) { $fxc = $found[0].Path }
if (-not $fxc) {
    $kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    $fxc = Get-ChildItem -Path $kits -Recurse -Filter fxc.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "\\x64\\" } |
        Sort-Object FullName -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (-not $fxc) {
    throw "fxc.exe not found. Install the Windows SDK or put fxc.exe on the PATH."
}
Write-Host "using $fxc"

# name of the .cso, source, profile, defines
$shaders = @(
    @("ui.vs",            "ui.vs.hlsl",     "vs_5_0", @()),
    @("ui.ps",            "ui.ps.hlsl",     "ps_5_0", @()),
    @("ui.transforms.ps", "ui.ps.hlsl",     "ps_5_0", @("TRANSFORMS")),
    @("ui.effects.ps",    "ui.ps.hlsl",     "ps_5_0", @("EFFECTS")),
    @("ui.filters.ps",    "ui.ps.hlsl",     "ps_5_0", @("FILTERS")),
    @("ui.lcd.ps",        "ui.ps.hlsl",     "ps_5_0", @("LCD")),
    @("mesh3d.vs",        "mesh3d.vs.hlsl", "vs_5_0", @()),
    @("mesh3d.ps",        "mesh3d.ps.hlsl", "ps_5_0", @()),
    @("mesh3d.textured.ps", "mesh3d.ps.hlsl", "ps_5_0", @("TEXTURED")),
    @("mesh3d.material.vs", "mesh3d.vs.hlsl", "vs_5_0", @("MATERIAL")),
    @("mesh3d.material.ps", "mesh3d.material.ps.hlsl", "ps_5_0", @())
)

foreach ($shader in $shaders) {
    $name, $source, $profile, $defines = $shader
    $out = Join-Path $dir "$name.cso"
    $arguments = @("/nologo", "/T", $profile, "/E", "main", "/O3", "/Fo", $out)
    foreach ($define in $defines) {
        $arguments += @("/D", "$define=1")
    }
    $arguments += (Join-Path $dir $source)
    & $fxc @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$name did not compile"
    }
}
Get-ChildItem -Path $dir -Filter *.cso | Format-Table Name, Length
