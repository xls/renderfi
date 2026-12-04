//! The WGSL shaders (`shaders/wgsl`), which are part of the program. They
//! are made from the GLSL shaders by rf-shadergen (`cargo run -p
//! rf-shadergen`): do not edit them.
//!
//! WGSL has no preprocessor. A shader has lines that only some variants
//! need; they sit between the comment lines `// #ifdef NAME` and
//! `// #endif`, and [`cut`] leaves them out for the variants that do not
//! need them: `TRANSFORMS`, `POOL`, `EFFECTS` and `FILTERS` in the UI fragment shader
//! ([`variant`]), `MATERIAL` in the 3D vertex shader, `TEXTURED` in the 3D
//! pixel shader.

/// `shaders/wgsl/ui.vert.wgsl`.
pub const UI_VERTEX: &str = include_str!("../../../shaders/wgsl/ui.vert.wgsl");
/// `shaders/wgsl/ui.frag.wgsl`, with the lines of every variant.
pub const UI_FRAGMENT: &str = include_str!("../../../shaders/wgsl/ui.frag.wgsl");
/// `shaders/wgsl/mesh3d.vert.wgsl`: the 3D vertex shader (variant `MATERIAL`
/// for draws with a material).
pub const MESH_VERTEX: &str = include_str!("../../../shaders/wgsl/mesh3d.vert.wgsl");
/// `shaders/wgsl/mesh3d.frag.wgsl`: the plain 3D pixel shader (variant
/// `TEXTURED` for draws with a base color texture).
pub const MESH_FRAGMENT: &str = include_str!("../../../shaders/wgsl/mesh3d.frag.wgsl");
/// `shaders/wgsl/mesh3d.material.frag.wgsl`: the pixel shader of draws
/// with a material.
pub const MESH_MATERIAL_FRAGMENT: &str = include_str!("../../../shaders/wgsl/mesh3d.material.frag.wgsl");

/// A variant of the UI fragment shader (the defines of the GLSL one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Nearly every batch.
    Plain = 0,
    /// Batches with an instance inside a transform.
    Transforms,
    /// Batches of effect instances (layers, filters, styled boxes). It has
    /// the lines for transforms too.
    Effects,
    /// The steps of SVG filter graphs. It has the lines for transforms
    /// (the clip table) and for pool textures too.
    Filters,
}

/// The source of one variant of a UI shader: the lines of the parts it needs.
pub fn variant(source: &str, variant: Variant) -> String {
    let defines: &[&str] = match variant {
        Variant::Plain => &[],
        Variant::Transforms => &["TRANSFORMS"],
        Variant::Effects => &["TRANSFORMS", "POOL", "EFFECTS"],
        Variant::Filters => &["TRANSFORMS", "POOL", "FILTERS"],
    };
    cut(source, defines)
}

/// The source of the variant with `defines`: the lines between
/// `// #ifdef NAME` and `// #endif` stay only when NAME is one of them.
/// Comment lines are left out too (the browser has no use for them).
pub fn cut(source: &str, defines: &[&str]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut skip = false;
    for line in source.lines() {
        let text = line.trim();
        if let Some(name) = text.strip_prefix("// #ifdef ") {
            skip = !defines.contains(&name);
        } else if text == "// #endif" {
            skip = false;
        } else if !(skip || text.starts_with("//") || text.is_empty()) {
            // a comment at the end of a line of code goes too
            let code = line.split(" // ").next().unwrap_or(line).trim_end();
            out.push_str(code);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_variant_has_no_transform_code() {
        let plain = variant(UI_FRAGMENT, Variant::Plain);
        let full = variant(UI_FRAGMENT, Variant::Transforms);
        let effects = variant(UI_FRAGMENT, Variant::Effects);
        assert!(!plain.contains("fn transformed(") && !plain.contains("clips"));
        assert!(full.contains("fn transformed(") && full.contains("var<storage, read> clips"));
        assert!(!full.contains("fn effect(") && !full.contains("FLAG_"));
        assert!(effects.contains("fn effect(") && effects.contains("fn transformed(") && effects.contains("out_color = effect(p);"));
        // all have the entry point and the shared functions
        for source in [&plain, &full, &effects] {
            assert!(source.contains("@fragment\nfn main("));
            assert!(source.contains("fn round_coverage("));
            assert!(!source.contains("//"), "comments are left out");
        }
        assert!(effects.len() > full.len() && full.len() > plain.len());
    }

    #[test]
    fn the_3d_variants_cut_their_parts() {
        let plain = cut(MESH_VERTEX, &[]);
        let material = cut(MESH_VERTEX, &["MATERIAL"]);
        assert!(!plain.contains("v_mesh_position") && material.contains("out.v_mesh_position = in.in_position;"));
        assert!(material.contains("@location(3) v_mesh_normal: vec3f,"));
        let flat = cut(MESH_FRAGMENT, &[]);
        let textured = cut(MESH_FRAGMENT, &["TEXTURED"]);
        assert!(!flat.contains("textureSample") && textured.contains("textureSample(base_color, base_color_sampler, v_uv)"));
        assert!(textured.contains("@group(0) @binding(1) var base_color_sampler: sampler;"));
        // the push constants are group 1 in every 3D shader
        for source in [&plain, &material, &cut(MESH_MATERIAL_FRAGMENT, &[])] {
            assert!(source.contains("@group(1) @binding(0) var<uniform> push: Push;"));
        }
    }

    #[test]
    fn braces_and_brackets_match() {
        // a cheap check that works without a WGSL compiler: every variant
        // is balanced (a cut in the wrong place would break this)
        let all = [Variant::Plain, Variant::Transforms, Variant::Effects].map(|v| variant(UI_FRAGMENT, v));
        let meshes = [cut(MESH_VERTEX, &[]), cut(MESH_VERTEX, &["MATERIAL"]), cut(MESH_FRAGMENT, &[]), cut(MESH_FRAGMENT, &["TEXTURED"]), cut(MESH_MATERIAL_FRAGMENT, &[])];
        for source in all.into_iter().chain([variant(UI_VERTEX, Variant::Plain)]).chain(meshes) {
            for (open, close) in [('{', '}'), ('(', ')'), ('[', ']')] {
                let (a, b) = (source.matches(open).count(), source.matches(close).count());
                assert_eq!(a, b, "{open} and {close} do not match");
            }
            assert!(source.contains("fn main("));
        }
    }
}
