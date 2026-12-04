//! The HLSL shaders (`shaders/hlsl`) and how they become bytecode.
//!
//! The sources are part of the program (`include_str!`). A shader is
//! compiled the first time a pipeline needs it:
//!
//! 1. **The shader cache.** `%LOCALAPPDATA%\renderfi\shader-cache` holds
//!    the bytecode of every shader compiled before, named by a hash of the
//!    source and its defines. A hit costs one small file read.
//! 2. **The compiler.** `D3DCompile` of `d3dcompiler_47.dll`, which is part
//!    of Windows 10 and later. The DLL is loaded only now. The result goes
//!    into the cache.
//!
//! What this costs: the first start of a program on a machine compiles the
//! UI vertex shader and the plain UI pixel shader. Expect some tens of
//! milliseconds, most of it loading the compiler (not measured yet: the
//! zone `d3d12.shader` shows it in the profiler). Every later start reads
//! them from the cache: two small files. The variants for transforms and
//! LCD text and the two 3D shaders are compiled (or read) only when a
//! frame first needs them.
//!
//! `RF_D3D12_SHADER_CACHE=0` turns the cache off (every start compiles).
//!
//! With the cargo feature `precompiled-shaders` nothing of this happens:
//! the bytecode made by `scripts/compile_shaders_hlsl.ps1`
//! (`shaders/hlsl/*.cso`) is part of the program instead.

use crate::device::Error;
use std::ffi::CStr;

/// One compiled form of a shader source.
pub struct Shader {
    /// Name of the bytecode: `<name>.cso` in the cache and from the script.
    pub name: &'static str,
    /// File name of the source, for error messages.
    pub file: &'static CStr,
    pub source: &'static str,
    /// The compiler's target profile.
    pub target: &'static CStr,
    /// The variant: names that are defined (`TRANSFORMS`, `EFFECTS`, `FILTERS`, `LCD`).
    pub defines: &'static [&'static CStr],
    #[cfg(feature = "precompiled-shaders")]
    bytecode: &'static [u8],
}

macro_rules! shader {
    ($name:literal, $file:literal, $target:literal, [$($define:literal),*]) => {
        Shader {
            name: $name,
            file: match CStr::from_bytes_with_nul(concat!($file, "\0").as_bytes()) {
                Ok(name) => name,
                Err(_) => panic!("a file name with a NUL"),
            },
            source: include_str!(concat!("../../../shaders/hlsl/", $file)),
            target: $target,
            defines: &[$($define),*],
            #[cfg(feature = "precompiled-shaders")]
            bytecode: include_bytes!(concat!("../../../shaders/hlsl/", $name, ".cso")),
        }
    };
}

// scripts/compile_shaders_hlsl.ps1 has the same list.
pub static UI_VERTEX: Shader = shader!("ui.vs", "ui.vs.hlsl", c"vs_5_0", []);
pub static UI_PIXEL: Shader = shader!("ui.ps", "ui.ps.hlsl", c"ps_5_0", []);
/// For batches with a transform (`PipelineKind::Transforms`).
pub static UI_PIXEL_TRANSFORMS: Shader = shader!("ui.transforms.ps", "ui.ps.hlsl", c"ps_5_0", [c"TRANSFORMS"]);
/// For batches of effect instances (`PipelineKind::Effects` and `Replace`).
pub static UI_PIXEL_EFFECTS: Shader = shader!("ui.effects.ps", "ui.ps.hlsl", c"ps_5_0", [c"EFFECTS"]);
/// For the steps of SVG filter graphs (`PipelineKind::Filter`).
pub static UI_PIXEL_FILTERS: Shader = shader!("ui.filters.ps", "ui.ps.hlsl", c"ps_5_0", [c"FILTERS"]);
/// For batches with LCD text (`PipelineKind::Lcd`).
pub static UI_PIXEL_LCD: Shader = shader!("ui.lcd.ps", "ui.ps.hlsl", c"ps_5_0", [c"LCD"]);
pub static MESH_VERTEX: Shader = shader!("mesh3d.vs", "mesh3d.vs.hlsl", c"vs_5_0", []);
pub static MESH_PIXEL: Shader = shader!("mesh3d.ps", "mesh3d.ps.hlsl", c"ps_5_0", []);
/// For draws with a base color texture (`Draw3d::texture`).
pub static MESH_PIXEL_TEXTURED: Shader = shader!("mesh3d.textured.ps", "mesh3d.ps.hlsl", c"ps_5_0", [c"TEXTURED"]);
/// For draws with a material (`Draw3d::material`): the vertex shader gives
/// the mesh's position and normal too, the pixel shader is made by
/// rf-shadergen from shaders/mesh3d.material.frag.
pub static MESH_VERTEX_MATERIAL: Shader = shader!("mesh3d.material.vs", "mesh3d.vs.hlsl", c"vs_5_0", [c"MATERIAL"]);
pub static MESH_PIXEL_MATERIAL: Shader = shader!("mesh3d.material.ps", "mesh3d.material.ps.hlsl", c"ps_5_0", []);

impl Shader {
    /// The bytecode: from the program, from the cache, or compiled now.
    /// `verbose`: print the compiler's warnings (the debug layer is on).
    #[cfg(feature = "precompiled-shaders")]
    pub fn bytecode(&self, _verbose: bool) -> Result<Vec<u8>, Error> {
        Ok(self.bytecode.to_vec())
    }

    /// The bytecode: from the program, from the cache, or compiled now.
    /// `verbose`: print the compiler's warnings (the debug layer is on).
    #[cfg(not(feature = "precompiled-shaders"))]
    pub fn bytecode(&self, verbose: bool) -> Result<Vec<u8>, Error> {
        rf_trace::zone!("d3d12.shader");
        let cached = cache::path(self);
        if let Some(code) = cached.as_ref().and_then(|p| std::fs::read(p).ok()).filter(|c| c.starts_with(b"DXBC")) {
            return Ok(code);
        }
        let code = compile::compile(self, verbose)?;
        if let Some(path) = &cached {
            cache::store(path, &code);
        }
        Ok(code)
    }
}

#[cfg(not(feature = "precompiled-shaders"))]
mod compile {
    use super::Shader;
    use crate::device::Error;
    use crate::loader::CompilerDll;
    use crate::sys::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 0x8000;

    /// The bytes of a blob as text (compiler messages).
    fn text(blob: &Com<ID3DBlob>) -> String {
        // SAFETY: a blob is `GetBufferSize` bytes at `GetBufferPointer`.
        let bytes = unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) };
        String::from_utf8_lossy(bytes).trim_end_matches('\0').trim_end().to_string()
    }

    pub fn compile(shader: &Shader, verbose: bool) -> Result<Vec<u8>, Error> {
        let compiler = CompilerDll::get().map_err(Error::NoLibrary)?;
        // the list of defines ends with a null entry
        let mut defines: Vec<D3D_SHADER_MACRO> = shader.defines.iter().map(|d| D3D_SHADER_MACRO { Name: d.as_ptr(), Definition: c"1".as_ptr() }).collect();
        defines.push(D3D_SHADER_MACRO { Name: null(), Definition: null() });
        let (mut code, mut errors) = (null_mut(), null_mut());
        let hr = unsafe {
            (compiler.D3DCompile)(
                shader.source.as_ptr() as *const c_void,
                shader.source.len(),
                shader.file.as_ptr(),
                defines.as_ptr(),
                null_mut(),
                c"main".as_ptr(),
                shader.target.as_ptr(),
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &mut code,
                &mut errors,
            )
        };
        // SAFETY: the compiler wrote null or an owned blob into each.
        let (code, errors) = unsafe { (Com::<ID3DBlob>::from_raw(code), Com::<ID3DBlob>::from_raw(errors)) };
        let messages = errors.as_ref().map(text).unwrap_or_default();
        match code {
            Some(code) if succeeded(hr) => {
                if verbose && !messages.is_empty() {
                    eprintln!("[d3d12] {}: {messages}", shader.name);
                }
                // SAFETY: a blob is `GetBufferSize` bytes at `GetBufferPointer`.
                Ok(unsafe { std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()) }.to_vec())
            }
            _ => Err(Error::Shader(format!("{} did not compile (HRESULT 0x{:08X}):\n{messages}", shader.name, hr as u32))),
        }
    }
}

#[cfg(not(feature = "precompiled-shaders"))]
mod cache {
    use super::Shader;
    use std::path::{Path, PathBuf};

    /// FNV-1a, 64 bit: a name for the cache file, not a secret.
    fn hash(parts: &[&[u8]]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for part in parts {
            // the length keeps ("ab", "c") and ("a", "bc") apart
            for byte in (part.len() as u64).to_le_bytes().iter().chain(part.iter()) {
                h = (h ^ *byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        h
    }

    /// Where the bytecode of `shader` is kept, or `None` when the cache is
    /// off or this user has no local app data folder.
    pub fn path(shader: &Shader) -> Option<PathBuf> {
        if rf_util::env::flag("RF_D3D12_SHADER_CACHE") == Some(false) {
            return None;
        }
        let base = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
        let mut parts: Vec<&[u8]> = vec![shader.source.as_bytes(), shader.target.to_bytes()];
        parts.extend(shader.defines.iter().map(|d| d.to_bytes()));
        let name = format!("{}-{:016x}.cso", shader.name, hash(&parts));
        Some(PathBuf::from(base).join("renderfi").join("shader-cache").join(name))
    }

    /// Keep `code` at `path`. A failure only means the next start compiles again.
    pub fn store(path: &Path, code: &[u8]) {
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        // write then rename: another process never reads half a file
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&temporary, code).is_ok() && std::fs::rename(&temporary, path).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
    }
}
