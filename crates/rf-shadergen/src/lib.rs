//! rf-shadergen makes the HLSL, MSL and WGSL shaders from the GLSL ones.
//!
//! The UI shader is written once, in GLSL: `shaders/ui.vert` and
//! `shaders/ui.frag`. So is the pixel shader of 3D materials:
//! `shaders/mesh3d.material.frag`. glslc compiles them to SPIR-V for Vulkan
//! (`scripts/compile_shaders.sh`). This crate translates them to the
//! other languages and writes the files the other backends load:
//!
//! | file | backend |
//! |---|---|
//! | `shaders/hlsl/ui.vs.hlsl`, `ui.ps.hlsl` | rf-d3d12 |
//! | `shaders/msl/ui.metal` (both stages) | rf-metal |
//! | `shaders/wgsl/ui.vert.wgsl`, `ui.frag.wgsl` | rf-webgpu |
//! | `shaders/hlsl/mesh3d.material.ps.hlsl` | rf-d3d12 |
//! | `shaders/msl/mesh3d.material.metal` | rf-metal |
//! | `shaders/wgsl/mesh3d.material.frag.wgsl` | rf-webgpu |
//! | `shaders/wgsl/mesh3d.vert.wgsl`, `mesh3d.frag.wgsl` | rf-webgpu |
//!
//! The other 3D shaders (`mesh3d.vert`, `mesh3d.frag`) are translated by
//! hand to HLSL and MSL; only their WGSL is made here. `mat4` is only
//! known for WGSL (`mat4 * vec4`).
//!
//! `cargo run -p rf-shadergen` writes them; `-- --check` only says whether
//! they are current (exit code 1 when not), and so does
//! `cargo test -p rf-shadergen`. The files are checked in.
//!
//! # How it works
//!
//! 1. `lex`: tokens, with the comments and the preprocessor lines.
//! 2. `parse`: declarations, statements and expressions. `#ifdef` blocks
//!    around declarations or statements stay in the tree.
//! 3. `check`: the type of every expression, the rules below, and what each
//!    function reads and writes.
//! 4. `emit`: the text in one language. Each expression keeps its tree and
//!    the parentheses of the source, so every language computes the same
//!    operations in the same order: the pictures stay the same.
//!
//! # The GLSL it reads
//!
//! A part of GLSL 4.50, the part these shaders need:
//!
//! - Types: `bool int uint float`, their vectors, structs, `sampler2D`,
//!   and `mat4` for `mat4 * vec4` (WGSL only). Arrays only as the array of
//!   a storage buffer.
//! - Declarations: constants (a number), structs, global variables of the
//!   invocation, a push constant block, uniform blocks (`layout(set,
//!   binding) uniform Block { ... } name;`), readonly std430 buffers of
//!   structs, `sampler2D` uniforms, `in` and `out` variables with a location
//!   (`flat` or not; outputs may have an `index` for dual-source
//!   blending), functions (no overloads, no recursion; parameters may be
//!   `out`).
//! - Statements: declarations, assignments (also `+=` and the like),
//!   `i++`, calls, `if`/`else` with braces, `for`, `return`, `break`,
//!   `continue`, `discard`.
//! - `#ifdef NAME` / `#ifndef NAME` / `#endif` around whole declarations or
//!   whole statements, and `#define NAME`.
//! - Built-in functions: see `check::builtin_type`. Textures are read with
//!   `texelFetch` (any texture), `textureLod` / `textureGrad` (only a
//!   texture declared at the top: it gets the linear sampler) and
//!   `texture` (only a texture declared at the top: it gets a sampler of
//!   its own, `<name>_sampler`, which the app sets up like Vulkan's combined
//!   image sampler). `dFdx`, `dFdy` and `gl_FrontFacing` are known too.
//! - Comments: `//` only, on their own line or at the end of a line.
//!
//! Rules that keep the translation simple and exact:
//!
//! - No implicit conversions: `float(i)`, not `i` where a float is needed.
//!   A number without `u` may stand for a `uint`.
//! - No assignment to a swizzle of more than one part, no assignment to a
//!   parameter (WGSL parameters cannot change), no local with the name of
//!   a global.
//! - A branch of `?:` calls no function of the shader: WGSL's `select`
//!   computes both branches. Use `if` and `else` for those.
//! - `<` and the like compare numbers; vectors use `lessThan` and the like.
//!   `==` and `!=` of vectors mean all parts equal / any part different, as
//!   in GLSL.
//! - Inputs of the vertex shader, outputs and `gl_*` are only used in main.
//! - No names that a target language reserves (see `reserved`).
//!
//! # What each language gets
//!
//! - HLSL (Direct3D 12, `D3DCompile`, shader model 5.0): variants by
//!   `#ifdef`, as in GLSL. Inputs and outputs are structs with semantics
//!   made from the names (`v_clip_bounds` is `CLIPBOUNDS`). The fragment
//!   inputs are copied into static globals, so functions read them as in
//!   GLSL. Registers: `t<set>` for buffers and textures (or the number
//!   `Config::hlsl_registers` gives), `b0` for the push constants, `s0`
//!   for the linear sampler; a texture read with `texture()` has its
//!   sampler in the `s` register of its number. A uniform block is a
//!   struct inside a `cbuffer`, so it is read as `name.field` as in GLSL;
//!   the fields of the push constants are globals, so no local may have
//!   one of their names. `mix` is `lerp`. A vector made
//!   from one number names every part (`float3(x, x, x)`): Microsoft's
//!   compiler rejects `float3(x)`. Vector `==` / `!=` become `all` / `any`.
//!   Lines in `#ifdef VULKAN_CHECK` are for
//!   `scripts/check_hlsl_on_vulkan.sh`, which compiles the HLSL to SPIR-V
//!   and runs the rf-vulkan tests with it.
//! - MSL (Metal): both stages in one file, entry points `ui_vertex` and
//!   `ui_fragment`. The vertex shader reads the instance buffer itself
//!   ([`ui_config`] says where each input is). Metal has no global
//!   variables, so a function gets the globals it needs (also through the
//!   functions it calls) as parameters: the varyings (`Varyings in`), the
//!   textures, the buffers, the push constants (`constant Push& push`), and
//!   the invocation's globals by reference (`thread float4& inverse`).
//!   `out` parameters are references too. A `vec3` in a uniform block is
//!   a `packed_float3`, so the block has the bytes of GLSL's.
//! - WGSL (WebGPU): no preprocessor, so the parts of the variants
//!   TRANSFORMS, POOL, EFFECTS and FILTERS sit between `// #ifdef X` and `// #endif`
//!   lines that rf-webgpu cuts (`rf_webgpu::shaders::variant`). Parts for
//!   other defines (LCD) are left out. `?:` is `select`, a number where
//!   `min`, `max`, `clamp` or `step` want a vector becomes one, a shift by
//!   an `int` shifts by a `u32`, vector parts are converted one by one.
//! - Clip space: GLSL for Vulkan has y down; after every
//!   `gl_Position = ...` the others turn y around.

pub mod ast;
pub mod check;
pub mod emit;
pub mod lex;
pub mod out;
pub mod parse;

use ast::{ItemKind, Module, Stage, StmtKind, walk_stmts};
use check::{Checked, check};
use emit::{Config, Emitter, MslInput, Target};
use std::path::Path;

/// The interface of the UI shader that the GLSL does not say.
pub fn ui_config() -> Config {
    Config {
        msl_instance: "\
// rf-render::gpu::Instance, 48 bytes.
struct Instance {
    packed_float4 rect; // x0 y0 x1 y1
    float radius;       // corner radius (glyphs: the coverage exponent; targets: 1 = use mipmaps)
    float border_width;
    uint color0;        // straight alpha 0xAARRGGBB (color sprites and targets: the tint)
    uint color1;
    uint border_color;
    uint clip;          // index into the clip table
    uint kind;
    packed_ushort2 uv;  // top left texel in the atlas page
};",
        msl_inputs: &[
            MslInput { name: "in_rect", whole: "float4(in.rect)", parts: &[] },
            MslInput { name: "in_shape", whole: "float2(in.radius, in.border_width)", parts: &["in.radius", "in.border_width"] },
            // 0xAARRGGBB: the bytes are B G R A
            MslInput { name: "in_color0", whole: "unpack_unorm4x8_to_float(in.color0).zyxw", parts: &[] },
            MslInput { name: "in_color1", whole: "unpack_unorm4x8_to_float(in.color1).zyxw", parts: &[] },
            MslInput { name: "in_border", whole: "unpack_unorm4x8_to_float(in.border_color).zyxw", parts: &[] },
            MslInput { name: "in_clip_kind", whole: "uint2(in.clip, in.kind)", parts: &["in.clip", "in.kind"] },
            MslInput { name: "in_uv", whole: "uint2(ushort2(in.uv))", parts: &[] },
        ],
        msl_buffers: &[("instances", 0), ("clips", 1), ("push", 2)],
        wgsl_push: (0, 1),
        // read as bytes in memory order: not every browser has the vertex
        // format unorm8x4-bgra yet
        wgsl_bgra: &["in_color0", "in_color1", "in_border"],
        wgsl_variants: &["TRANSFORMS", "POOL", "EFFECTS", "FILTERS"],
        hlsl_registers: &[],
        wgsl_sampler_shift: 0,
    }
}

/// The interface of the 3D material pixel shader (shaders/mesh3d.material.frag)
/// that the GLSL does not say.
///
/// - HLSL: the push constants are b0 (root constants), the material is b1,
///   the five maps are t0 to t4 with their samplers s0 to s4.
/// - MSL: buffer 0 is the push constants, buffer 1 the material; the maps
///   are textures 0 to 4 with samplers 0 to 4.
/// - WGSL: the material and the maps are group 0 (bindings 0 to 5), the
///   samplers of the maps bindings 6 to 10, the push constants group 1.
pub fn material_config() -> Config {
    Config {
        msl_instance: "",
        msl_inputs: &[],
        msl_buffers: &[("push", 0), ("material", 1)],
        wgsl_push: (1, 0),
        wgsl_bgra: &[],
        wgsl_variants: &[],
        hlsl_registers: &[("material", 1), ("base_map", 0), ("metallic_roughness_map", 1), ("normal_map", 2), ("occlusion_map", 3), ("emissive_map", 4)],
        wgsl_sampler_shift: 5,
    }
}

/// The interface of the 3D vertex shader (shaders/mesh3d.vert) and the
/// plain and textured 3D pixel shader (shaders/mesh3d.frag) that the GLSL
/// does not say. Only their WGSL is made here (HLSL and MSL are by hand).
///
/// - The push constants are group 1, binding 0, as for the material pixel
///   shader: every 3D pipeline of rf-webgpu has the same group 1.
/// - The base color texture of `TEXTURED` is group 0, binding 0, its
///   sampler binding 1.
/// - The variants `MATERIAL` (vertex) and `TEXTURED` (pixel) are cut by
///   rf-webgpu (`rf_webgpu::shaders::cut`).
pub fn mesh3d_config() -> Config {
    Config { msl_instance: "", msl_inputs: &[], msl_buffers: &[], wgsl_push: (1, 0), wgsl_bgra: &[], wgsl_variants: &["MATERIAL", "TEXTURED"], hlsl_registers: &[], wgsl_sampler_shift: 1 }
}

/// Names each language reserves, or that the generated code uses itself.
pub fn reserved(t: Target) -> &'static [&'static str] {
    match t {
        Target::Hlsl => &[
            "input", "output", "step", "round", "lerp", "frac", "saturate", "sample", "point", "line", "triangle", "linear", "centroid", "precise", "shared", "groupshared", "static", "uniform", "vector", "matrix", "string", "texture", "register", "packoffset", "cbuffer", "tbuffer", "inout", "nointerpolation", "noperspective", "half", "double", "dword", "min16float", "snorm", "unorm", "volatile", "extern", "inline", "typedef", "namespace", "class", "interface", "technique", "pass", "compile", "sampler", "SamplerState", "Texture2D", "u_linear", "PsIn", "PsOut", "VsIn", "VsOut",
        ],
        Target::Msl => &[
            "in", "out", "step", "half", "char", "short", "long", "this", "new", "delete", "default", "template", "typename", "operator", "private", "public", "protected", "class", "union", "register", "auto", "signed", "unsigned", "volatile", "friend", "virtual", "explicit", "export", "namespace", "using", "static", "extern", "inline", "constexpr", "sizeof", "typedef", "enum", "goto", "try", "catch", "throw", "mutable", "and", "or", "not", "xor", "kernel", "vertex", "fragment", "device", "constant", "thread", "threadgroup", "sampler", "texture", "metal", "access", "level", "gradient2d", "bias", "instances", "instance_id", "vertex_id", "Instance", "Varyings", "FragmentOut", "u_linear",
        ],
        Target::Wgsl => &[
            "in", "out", "step", "from", "box", "mod", "module", "match", "type", "self", "set", "target", "filter", "meta", "pass", "ref", "use", "with", "where", "yield", "as", "async", "await", "become", "const_assert", "demote", "do", "enum", "final", "get", "impl", "import", "let", "var", "fn", "loop", "override", "alias", "enable", "requires", "diagnostic", "texture", "sampler", "ptr", "array", "atomic", "select", "private", "storage", "uniform", "workgroup", "function", "read", "write", "read_write", "f16", "f32", "i32", "u32", "vertex_index", "Instance", "Varyings", "u_linear",
        ],
    }
}

/// Every name the source declares.
fn declared_names(m: &Module) -> Vec<String> {
    let mut names = Vec::new();
    for (item, _) in m.flat_items() {
        match &item.kind {
            ItemKind::Const { name, .. } | ItemKind::Private { name, .. } | ItemKind::Texture { name, .. } | ItemKind::Input { name, .. } | ItemKind::Output { name, .. } => names.push(name.clone()),
            ItemKind::Struct { name, fields } => {
                names.push(name.clone());
                names.extend(fields.iter().map(|f| f.name.clone()));
            }
            ItemKind::Push { block, name, fields } | ItemKind::Uniform { block, name, fields, .. } => {
                names.push(block.clone());
                names.push(name.clone());
                names.extend(fields.iter().map(|f| f.name.clone()));
            }
            ItemKind::Storage { block, name, .. } => {
                names.push(block.clone());
                names.push(name.clone());
            }
            ItemKind::Function { name, params, body, .. } => {
                if name != "main" {
                    names.push(name.clone());
                }
                names.extend(params.iter().map(|p| p.name.clone()));
                walk_stmts(&body.stmts, &mut |s| {
                    if let StmtKind::Decl { name, .. } = &s.kind {
                        names.push(name.clone());
                    }
                });
            }
            ItemKind::Cond { .. } | ItemKind::Define(_) => {}
        }
    }
    names
}

fn check_names(c: &Checked, t: Target) -> Result<(), String> {
    if t == Target::Hlsl {
        // the fields of the push constants are globals in HLSL: a local or a
        // parameter of the same name would hide them
        let push: Vec<&str> = c.module.flat_items().into_iter().filter_map(|(item, _)| if let ItemKind::Push { fields, .. } = &item.kind { Some(fields) } else { None }).flatten().map(|f| f.name.as_str()).collect();
        for (name, _, params, body) in c.module.functions() {
            let mut locals: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
            walk_stmts(&body.stmts, &mut |s| {
                if let StmtKind::Decl { name, .. } = &s.kind {
                    locals.push(name.clone());
                }
            });
            if let Some(l) = locals.iter().find(|l| push.contains(&l.as_str())) {
                return Err(format!("{}: in {name}: `{l}` is a field of the push constants, a global in HLSL: use another name", c.module.path));
            }
        }
    }
    for name in declared_names(&c.module) {
        if reserved(t).contains(&name.as_str()) {
            return Err(format!("{}: the name `{name}` cannot be used: {t:?} reserves it (or the generated code uses it)", c.module.path));
        }
    }
    Ok(())
}

/// The first lines of every generated file.
fn generated_header(sources: &[&str], what: &str) -> String {
    let list = sources.join(" and ");
    format!(
        "// GENERATED from {list} by rf-shadergen: do not edit this file.\n\
         // To change the shader, change {list} and run\n\
         //   cargo run -p rf-shadergen\n\
         // `cargo run -p rf-shadergen -- --check` and `cargo test -p rf-shadergen`\n\
         // fail when this file is not current. How the translation works:\n\
         // crates/rf-shadergen/src/lib.rs.\n\
         //\n\
         // {what}\n"
    )
}

fn head(out: &mut String, m: &Module) {
    for line in &m.head {
        out.push_str(&format!("//{line}\n"));
    }
}

/// The function table of an HLSL file (crates/rf-d3d12/tests/shader_sync.rs
/// reads it).
fn hlsl_table(c: &Checked) -> String {
    let file = Path::new(&c.module.path).file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let mut out = format!("//\n// The functions:\n//\n//   {:<24}HLSL (this file)\n", format!("GLSL ({file})"));
    for (item, conds) in c.module.flat_items() {
        if let ItemKind::Function { name, .. } = &item.kind {
            let note = match conds.last() {
                Some((n, false)) => format!("(only with {n})"),
                Some((n, true)) => format!("(only without {n})"),
                None => String::new(),
            };
            out.push_str(format!("//   {name:<24}{name:<24}{note}").trim_end());
            out.push('\n');
        }
    }
    out.push_str("//\n");
    out
}

const HLSL_VARIANTS: &str = "\
// Variants (defines):
//   (none)       the plain shader: nearly every batch
//   TRANSFORMS   batches with an instance inside a transform
//   EFFECTS      batches of effect instances (layers, filters, styled boxes,
//                box shadows); it includes TRANSFORMS and POOL
//   FILTERS      the steps of SVG filter graphs; it includes TRANSFORMS and
//                POOL (the code that reads pool textures and blends colors)
//   LCD          batches with LCD text: a second output for dual-source
//                blending. The plain shader has no LCD code at all.
//
// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only: it compiles this file for Vulkan to
// test it on a Linux machine. Direct3D never sees them.
";

const MSL_NOTES: &str = "\
// Variants (a `#define` put in front of the source, or `-D` for a metallib):
//   (none)      the plain fragment shader
//   TRANSFORMS  for batches with an instance inside a transform
//   EFFECTS     for batches of effect instances (layers, filters); it
//               includes TRANSFORMS and POOL
//   FILTERS     for the steps of SVG filter graphs; it includes TRANSFORMS
//               and POOL (the code that reads pool textures)
//   LCD         for batches with LCD text: a second output for the blend
//               per color channel (dual-source blending)
//
// Buffers: 0 = instances (vertex), 1 = the clip table (vertex; fragment
// with TRANSFORMS), 2 = the push constants: the viewport size (vertex).
// Textures: 0 = the mask page (R8), 1 = the color page or a render target.
// For an effect instance both can be pool textures (BGRA8).
";

const WGSL_FRAGMENT_NOTES: &str = "\
// Variants: WGSL has no preprocessor, so rf-webgpu cuts the source itself
// (`rf_webgpu::shaders::variant`). There are four, as in the GLSL:
//   - plain: nearly every batch.
//   - TRANSFORMS: the lines between `// #ifdef TRANSFORMS` and `// #endif`
//     are only in this variant and the next two.
//   - EFFECTS: the lines between `// #ifdef EFFECTS` and `// #endif` are
//     only in this variant. It has the TRANSFORMS and the POOL lines too.
//   - FILTERS (the steps of SVG filter graphs): the lines between
//     `// #ifdef FILTERS` and `// #endif`, with the TRANSFORMS and the POOL
//     lines.
// The LCD parts of the GLSL are not here: LCD text needs dual-source
// blending, which is an optional feature of WebGPU, and a browser does not
// tell the layout of the screen's stripes. rf-webgpu never asks for LCD text.
";

fn emit_one(t: Target, c: &Checked, cfg: &Config, stem: &str) -> Result<String, String> {
    check_names(c, t)?;
    let mut e = Emitter::new(t, c, cfg, stem);
    e.module().map_err(|err| format!("{} ({t:?}): {err}", c.module.path))?;
    Ok(e.out.text.replace(emit::KEEP, ""))
}

/// Every generated file: (path from the repository root, text).
pub fn generate(root: &Path) -> Result<Vec<(String, String)>, String> {
    let read = |rel: &str, stage: Stage| -> Result<Checked, String> {
        let text = std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        check(parse::parse(&text, rel, stage)?)
    };
    let vert = read("shaders/ui.vert", Stage::Vertex)?;
    let frag = read("shaders/ui.frag", Stage::Fragment)?;
    let cfg = ui_config();
    let mut files = Vec::new();

    // HLSL
    for (c, path, what) in [(&vert, "shaders/hlsl/ui.vs.hlsl", "The UI vertex shader for Direct3D 12 (rf-d3d12)."), (&frag, "shaders/hlsl/ui.ps.hlsl", "The UI pixel shader for Direct3D 12 (rf-d3d12).")] {
        let mut text = generated_header(&[&c.module.path], what);
        text.push_str(&hlsl_table(c));
        if c.module.stage == Stage::Fragment {
            text.push_str(HLSL_VARIANTS);
        } else {
            text.push_str("// The lines inside `#ifdef VULKAN_CHECK` are for\n// scripts/check_hlsl_on_vulkan.sh only. Direct3D never sees them.\n");
        }
        text.push_str("//\n");
        head(&mut text, &c.module);
        text.push('\n');
        text.push_str(&emit_one(Target::Hlsl, c, &cfg, "ui")?);
        files.push((path.to_string(), text));
    }

    // MSL: one file, both stages
    {
        let mut text = generated_header(&[&vert.module.path, &frag.module.path], "The UI shaders for Metal (rf-metal): entry points ui_vertex and ui_fragment.");
        text.push_str("//\n");
        text.push_str(MSL_NOTES);
        text.push_str("\n#include <metal_stdlib>\nusing namespace metal;\n\n");
        check_names(&vert, Target::Msl)?;
        check_names(&frag, Target::Msl)?;
        let mut e = Emitter::new(Target::Msl, &vert, &cfg, "ui");
        e.out.line("// ---- ui.vert -------------------------------------------------------------------");
        head(&mut e.out.text, &vert.module);
        e.out.blank();
        e.module().map_err(|err| format!("{} (Msl): {err}", vert.module.path))?;
        e.next(&frag);
        e.out.blank();
        e.out.line("// ---- ui.frag -------------------------------------------------------------------");
        head(&mut e.out.text, &frag.module);
        e.out.blank();
        e.module().map_err(|err| format!("{} (Msl): {err}", frag.module.path))?;
        text.push_str(&e.out.text.replace(emit::KEEP, ""));
        files.push(("shaders/msl/ui.metal".to_string(), text));
    }

    // WGSL
    for (c, path, what) in [(&vert, "shaders/wgsl/ui.vert.wgsl", "The UI vertex shader for WebGPU (rf-webgpu)."), (&frag, "shaders/wgsl/ui.frag.wgsl", "The UI fragment shader for WebGPU (rf-webgpu).")] {
        let mut text = generated_header(&[&c.module.path], what);
        if c.module.stage == Stage::Fragment {
            text.push_str("//\n");
            text.push_str(WGSL_FRAGMENT_NOTES);
        }
        text.push_str("//\n");
        head(&mut text, &c.module);
        text.push('\n');
        text.push_str(&emit_one(Target::Wgsl, c, &cfg, "ui")?);
        files.push((path.to_string(), text));
    }

    // the pixel shader of 3D materials, in all three languages
    let material = read("shaders/mesh3d.material.frag", Stage::Fragment)?;
    let cfg = material_config();
    {
        let mut text = generated_header(&[&material.module.path], "The pixel shader of 3D materials for Direct3D 12 (rf-d3d12).");
        text.push_str(&hlsl_table(&material));
        text.push_str(MATERIAL_HLSL_NOTES);
        text.push_str("//\n");
        head(&mut text, &material.module);
        text.push('\n');
        text.push_str(&emit_one(Target::Hlsl, &material, &cfg, "mesh3d_material")?);
        files.push(("shaders/hlsl/mesh3d.material.ps.hlsl".to_string(), text));
    }
    {
        let mut text = generated_header(&[&material.module.path], "The pixel shader of 3D materials for Metal (rf-metal): entry point mesh3d_material_fragment.");
        text.push_str("//\n");
        text.push_str(MATERIAL_MSL_NOTES);
        text.push_str("//\n");
        head(&mut text, &material.module);
        text.push_str("\n#include <metal_stdlib>\nusing namespace metal;\n\n");
        text.push_str(&emit_one(Target::Msl, &material, &cfg, "mesh3d_material")?);
        files.push(("shaders/msl/mesh3d.material.metal".to_string(), text));
    }
    {
        let mut text = generated_header(&[&material.module.path], "The pixel shader of 3D materials for WebGPU.");
        text.push_str("//\n");
        text.push_str(MATERIAL_WGSL_NOTES);
        text.push_str("//\n");
        head(&mut text, &material.module);
        text.push('\n');
        text.push_str(&emit_one(Target::Wgsl, &material, &cfg, "mesh3d_material")?);
        files.push(("shaders/wgsl/mesh3d.material.frag.wgsl".to_string(), text));
    }

    // the other 3D shaders: only WGSL (HLSL and MSL are by hand, see above)
    let cfg = mesh3d_config();
    for (rel, stage, path, what) in [
        ("shaders/mesh3d.vert", Stage::Vertex, "shaders/wgsl/mesh3d.vert.wgsl", "The 3D vertex shader for WebGPU (rf-webgpu)."),
        ("shaders/mesh3d.frag", Stage::Fragment, "shaders/wgsl/mesh3d.frag.wgsl", "The plain and textured 3D pixel shader for WebGPU (rf-webgpu)."),
    ] {
        let c = read(rel, stage)?;
        let mut text = generated_header(&[&c.module.path], what);
        text.push_str("//\n");
        text.push_str(MESH3D_WGSL_NOTES);
        text.push_str("//\n");
        head(&mut text, &c.module);
        text.push('\n');
        text.push_str(&emit_one(Target::Wgsl, &c, &cfg, "mesh3d")?);
        files.push((path.to_string(), text));
    }
    Ok(files)
}

const MESH3D_WGSL_NOTES: &str = "\
// Group 1: the push constants (binding 0), as in the material pixel shader.
// Group 0 (TEXTURED): the base color texture (binding 0) and its sampler
// (binding 1). Variants: the lines between `// #ifdef MATERIAL` (or
// TEXTURED) and `// #endif` are only in that variant; rf-webgpu cuts them
// (`rf_webgpu::shaders::cut`).
";

const MATERIAL_HLSL_NOTES: &str = "\
// Registers: b0 = the push constants (root constants of mesh3d.vs.hlsl),
// b1 = the material, t0 to t4 = the maps, s0 to s4 = their samplers.
// The vertex shader is shaders/hlsl/mesh3d.vs.hlsl compiled with MATERIAL.
//
// The lines inside `#ifdef VULKAN_CHECK` are for
// scripts/check_hlsl_on_vulkan.sh only: it compiles this file for Vulkan to
// test it on a Linux machine. Direct3D never sees them.
";

const MATERIAL_MSL_NOTES: &str = "\
// Buffers: 0 = the push constants, 1 = the material. Textures 0 to 4 are
// the maps, samplers 0 to 4 their samplers. The vertex function is
// mesh3d_vertex_material in shaders/msl/mesh3d.metal: its output struct
// has the members of `Varyings` (Metal links them by name).
";

const MATERIAL_WGSL_NOTES: &str = "\
// Group 0: the material (binding 0), the maps (bindings 1 to 5) and their
// samplers (bindings 6 to 10). Group 1: the push constants (binding 0).
// The vertex shader is shaders/wgsl/mesh3d.vert.wgsl with MATERIAL.
";

/// The files of `generate` whose checked-in text differs.
pub fn stale(root: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (path, text) in generate(root)? {
        if std::fs::read_to_string(root.join(&path)).ok().as_deref() != Some(text.as_str()) {
            out.push(path);
        }
    }
    Ok(out)
}
