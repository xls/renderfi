//! SVG filter graphs (`FilterOp::Graph`: CSS `filter: url(#id)` and
//! `backdrop-filter: url(#id)`) on a GPU backend against fatmap, primitive
//! by primitive. The CPU picture is the definition
//! (`rf_render::filter_graph::run`); the GPU draws the same steps with the
//! shader built with `FILTERS`. Skipped (with a note) on machines without
//! a GPU for the backend.
//!
//! Shared by the GPU backends, like `effects.rs`.

mod common;

use common::{Limits, compare, renderer};
use rf_render::effect::{FilterOp, Layer, filter};
use rf_render::filter_graph::{FilterDef, GraphOp};
use rf_render::{DisplayList, Fill, Radii, Rect};
use rf_text::FontCollection;
use std::sync::Arc;

/// The pictures of a graph's `feImage` primitives, by the primitive's index.
type Pictures = dyn Fn(&rf_render::filter_graph::FilterGraph) -> Vec<(u32, Arc<DisplayList>)>;

/// A step works in 32 bit floats on both sides and rounds to 8 bits at its
/// end: flat areas differ by rounding only. A change of colour space
/// (sRGB to linear and back) makes a step of one in the dark colours
/// larger.
const STEPS: Limits = Limits { exact: 3, edge_fraction: 0.002, worst: 8 };

/// A picture read at a place that a map gives (a displacement), or light
/// from a surface: one step of the map moves the place a little, so
/// pixels on hard edges of the picture differ.
const MOVED: Limits = Limits { exact: 4, edge_fraction: 0.03, worst: 255 };

/// Round shapes inside: the CPU and the GPU draw their soft edges a little
/// apart (as `effects.rs` allows for shapes in a layer), and a filter that
/// looks at edges (a threshold, a kernel, a light) makes that larger.
const SHAPES: Limits = Limits { exact: 4, edge_fraction: 0.03, worst: 64 };

/// Linear colour in 8 bits: where a blur fades out, a step of one in the
/// linear colour is some steps of the sRGB colour.
const FADES: Limits = Limits { exact: 3, edge_fraction: 0.02, worst: 16 };

/// Stripes of many colours, some of them not opaque.
fn stripes(dl: &mut DisplayList, r: Rect) {
    let colors = [0xFFE0_3020, 0xFF20_B040, 0xFF30_50E0, 0xFFF0_D020, 0xC0FF_FFFF, 0xFF10_1010, 0x8040_C0F0, 0xFFB0_40C0];
    let w = r.width / colors.len() as f32;
    for (i, c) in colors.iter().enumerate() {
        dl.rect(Rect::new(r.x + (i as f32 * w).round(), r.y, w.ceil(), r.height), 0.0, Fill::Solid(*c));
    }
    dl.rect(Rect::new(r.x, r.y + (r.height * 0.5).round(), r.width, (r.height * 0.25).round()), 0.0, Fill::VerticalGradient(0xFFFF_FFFF, 0x0000_0000));
}

/// A round shape with soft parts: something a light or a morphology shows on.
fn blob(dl: &mut DisplayList, r: Rect) {
    dl.rect(Rect::new(r.x + r.width * 0.1, r.y + r.height * 0.15, r.width * 0.6, r.height * 0.7), r.height * 0.3, Fill::Solid(0xFF30_70D0));
    dl.rect(Rect::new(r.x + r.width * 0.5, r.y + r.height * 0.3, r.width * 0.4, r.height * 0.5), 6.0, Fill::Solid(0xC0E0_9020));
}

fn id_of(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

/// The filter `<filter id='f' ATTRS>BODY</filter>` for a box of `size`:
/// the bounds of the layer (from the box's corner) and the graph, in
/// coordinates from the corner of those bounds.
fn graph_for(attrs: &str, body: &str, size: [f32; 2], images: &Pictures) -> (Rect, FilterOp) {
    let src = format!("<svg xmlns='http://www.w3.org/2000/svg'><filter id='f' {attrs}>{body}</filter></svg>");
    let def = FilterDef::parse(&src, "f").expect("the filter parses");
    let region = def.resolve([0.0, 0.0, size[0], size[1]], [800.0, 600.0], 0xFF00_0000).region;
    let graph = def.resolve([-region[0], -region[1], size[0], size[1]], [800.0, 600.0], 0xFF00_0000);
    let images = images(&graph);
    let op = FilterOp::Graph(Arc::new(GraphOp { id: id_of(&src) ^ ((size[0] as u64) << 32 | size[1] as u64), graph, images }));
    (Rect::new(region[0], region[1], region[2], region[3]), op)
}

/// A layer with the filter around `content`, which draws the box `r`.
fn filtered(dl: &mut DisplayList, r: Rect, attrs: &str, body: &str, content: impl FnOnce(&mut DisplayList, Rect)) {
    let (bounds, op) = graph_for(attrs, body, [r.width, r.height], &|_| Vec::new());
    dl.push_layer(Layer { filter: Some(filter([op])), ..Layer::new(Rect::new(r.x + bounds.x, r.y + bounds.y, bounds.width, bounds.height)) });
    content(dl, r);
    dl.pop_layer();
}

fn page(width: f32, height: f32) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, width, height), 0.0, Fill::VerticalGradient(0xFF28_3038, 0xFF70_6858));
    dl
}

/// The boxes of a test: `n` in a row, `w` wide and `h` high.
fn cell(i: usize, per_row: usize, w: f32, h: f32) -> Rect {
    Rect::new(16.0 + (i % per_row) as f32 * (w + 24.0), 16.0 + (i / per_row) as f32 * (h + 24.0), w, h)
}

#[allow(clippy::too_many_arguments)]
fn grid(name: &str, bodies: &[(&str, &str)], per_row: usize, w: f32, h: f32, scale: f32, limits: Limits, content: fn(&mut DisplayList, Rect)) {
    let Some(mut gpu) = renderer() else { return };
    let rows = bodies.len().div_ceil(per_row);
    let (width, height) = (16.0 + per_row as f32 * (w + 24.0), 16.0 + rows as f32 * (h + 24.0));
    let mut dl = page(width, height);
    for (i, (attrs, body)) in bodies.iter().enumerate() {
        filtered(&mut dl, cell(i, per_row, w, h), attrs, body, content);
    }
    compare(&mut gpu, name, &dl, &FontCollection::new(), (width * scale) as u32, (height * scale) as u32, scale, limits);
}

#[test]
fn offset_flood_merge_and_tile_match() {
    grid(
        "fg-basic",
        &[
            ("", "<feOffset dx='6' dy='-4'/>"),
            ("", "<feFlood flood-color='#3080ff' flood-opacity='0.6' x='10' y='10' width='40' height='30'/>"),
            ("", "<feFlood flood-color='#ffcc00' result='f'/><feOffset in='SourceGraphic' dx='8' dy='8' result='o'/><feMerge><feMergeNode in='f'/><feMergeNode in='o'/><feMergeNode in='SourceGraphic'/></feMerge>"),
            ("x='0' y='0' width='1' height='1'", "<feOffset x='10' y='8' width='24' height='18' result='t'/><feTile in='t'/>"),
            ("color-interpolation-filters='sRGB'", "<feFlood flood-color='#000' flood-opacity='.5' result='f'/><feComposite in='f' in2='SourceAlpha' operator='in'/><feOffset dx='5' dy='5'/><feMerge><feMergeNode/><feMergeNode in='SourceGraphic'/></feMerge>"),
            ("", "<feOffset in='SourceAlpha' dx='-6' dy='6'/>"),
        ],
        3,
        96.0,
        64.0,
        1.0,
        STEPS,
        stripes,
    );
}

#[test]
fn every_composite_operator_matches() {
    let ops = ["over", "in", "out", "atop", "xor", "lighter"];
    let mut bodies: Vec<(String, String)> = ops.iter().map(|op| (String::new(), format!("<feFlood flood-color='#20c0a0' flood-opacity='.7' x='20' y='10' width='60' height='40' result='f'/><feComposite in='SourceGraphic' in2='f' operator='{op}'/>"))).collect();
    bodies.push((String::new(), "<feFlood flood-color='#20c0a0' flood-opacity='.7' result='f'/><feComposite in='SourceGraphic' in2='f' operator='arithmetic' k1='0.5' k2='0.6' k3='0.3' k4='0.05'/>".into()));
    bodies.push(("color-interpolation-filters='sRGB'".into(), "<feFlood flood-color='#ff4000' result='f'/><feComposite in='f' in2='SourceGraphic' operator='arithmetic' k1='1' k2='0' k3='0' k4='0'/>".into()));
    let bodies: Vec<(&str, &str)> = bodies.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    grid("fg-composite", &bodies, 4, 96.0, 64.0, 1.0, STEPS, stripes);
}

#[test]
fn every_blend_mode_of_a_graph_matches() {
    let modes = ["normal", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"];
    let bodies: Vec<String> = modes.iter().map(|m| format!("<feFlood flood-color='#c06030' flood-opacity='.8' x='16' y='8' width='64' height='48' result='f'/><feBlend in='f' in2='SourceGraphic' mode='{m}'/>")).collect();
    let bodies: Vec<(&str, &str)> = bodies.iter().map(|b| ("color-interpolation-filters='sRGB'", b.as_str())).collect();
    grid("fg-blend", &bodies, 4, 96.0, 64.0, 1.0, STEPS, stripes);
    // in linear colour (the default)
    let linear: Vec<(&str, &str)> = bodies.iter().take(4).map(|(_, b)| ("", *b)).collect();
    grid("fg-blend-linear", &linear, 4, 96.0, 64.0, 1.0, STEPS, stripes);
}

#[test]
fn colour_matrices_and_component_transfers_match() {
    grid(
        "fg-colour",
        &[
            ("", "<feColorMatrix type='saturate' values='0.2'/>"),
            ("", "<feColorMatrix type='hueRotate' values='120'/>"),
            ("", "<feColorMatrix type='luminanceToAlpha'/>"),
            ("", "<feColorMatrix values='0 0 0 0 1  0 0 0 0 0.4  0 0 0 0 0.1  0.3 0.6 0.1 0 0'/>"),
            ("color-interpolation-filters='sRGB'", "<feColorMatrix type='matrix' values='.33 .33 .33 0 0 .33 .33 .33 0 0 .33 .33 .33 0 0 0 0 0 1 0'/><feComponentTransfer><feFuncR type='table' tableValues='0.1 0.9'/><feFuncG type='table' tableValues='0.0 0.5'/><feFuncB type='table' tableValues='0.4 0.2'/></feComponentTransfer>"),
            ("", "<feComponentTransfer><feFuncR type='discrete' tableValues='0 0.5 1'/><feFuncG type='linear' slope='1.5' intercept='-0.1'/><feFuncB type='gamma' amplitude='1.2' exponent='2.2' offset='0.05'/><feFuncA type='table' tableValues='0 1 1'/></feComponentTransfer>"),
            ("color-interpolation-filters='sRGB'", "<feComponentTransfer><feFuncR type='table' tableValues='1 0'/><feFuncG type='table' tableValues='1 0'/><feFuncB type='table' tableValues='1 0'/></feComponentTransfer>"),
            ("", "<feColorMatrix type='hueRotate' values='-60'/><feColorMatrix type='saturate' values='2'/>"),
        ],
        4,
        96.0,
        64.0,
        1.0,
        STEPS,
        stripes,
    );
    // the "gooey" threshold: the alpha of a blur times 18 less 7, which
    // makes a step of one in the blur 18 steps at the new edge
    let goo = [("color-interpolation-filters='sRGB'", "<feGaussianBlur stdDeviation='4'/><feColorMatrix values='1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 18 -7'/>")];
    grid("fg-goo", &goo, 1, 128.0, 80.0, 1.0, SHAPES, blob);
    grid("fg-goo-2x", &goo, 1, 128.0, 80.0, 2.0, SHAPES, blob);
}

#[test]
fn blurs_and_drop_shadows_of_a_graph_match() {
    let bodies = [
        ("", "<feGaussianBlur stdDeviation='3'/>"),
        ("", "<feGaussianBlur stdDeviation='9'/>"),
        ("", "<feGaussianBlur stdDeviation='12 0'/>"),
        ("", "<feGaussianBlur stdDeviation='1.5 7'/>"),
        ("color-interpolation-filters='sRGB'", "<feGaussianBlur in='SourceAlpha' stdDeviation='4'/><feOffset dx='4' dy='6' result='s'/><feMerge><feMergeNode in='s'/><feMergeNode in='SourceGraphic'/></feMerge>"),
        ("", "<feDropShadow dx='5' dy='5' stdDeviation='3' flood-color='#102080' flood-opacity='0.8'/>"),
        ("x='-20%' y='-20%' width='140%' height='140%'", "<feDropShadow dx='-6' dy='4' stdDeviation='0' flood-color='#c02020'/>"),
        ("", "<feGaussianBlur stdDeviation='5' x='20' y='10' width='50' height='40'/>"),
    ];
    grid("fg-blur-stripes", &bodies, 4, 96.0, 64.0, 1.0, FADES, stripes);
    // more pixels per px: the deviations follow
    grid("fg-blur-stripes-2x", &bodies[..4], 4, 96.0, 64.0, 2.0, FADES, stripes);
    grid("fg-blur", &bodies, 4, 96.0, 64.0, 1.0, SHAPES, blob);
    grid("fg-blur-2x", &bodies[..4], 4, 96.0, 64.0, 2.0, SHAPES, blob);
}

#[test]
fn turbulence_matches() {
    let bodies = [
        ("", "<feTurbulence type='fractalNoise' baseFrequency='0.04' numOctaves='3' seed='2'/>"),
        ("", "<feTurbulence type='turbulence' baseFrequency='0.03 0.08' numOctaves='2' seed='11'/>"),
        ("x='0' y='0' width='1' height='1'", "<feTurbulence type='fractalNoise' baseFrequency='0.09' numOctaves='2' stitchTiles='stitch' x='0' y='0' width='48' height='32' result='t'/><feTile in='t'/>"),
        ("color-interpolation-filters='sRGB'", "<feTurbulence type='turbulence' baseFrequency='0.05' numOctaves='4' seed='-3'/><feColorMatrix type='saturate' values='0'/>"),
        ("", "<feTurbulence baseFrequency='0.02' numOctaves='1'/><feComposite in2='SourceGraphic' operator='in'/>"),
        ("", "<feTurbulence type='fractalNoise' baseFrequency='0.6' numOctaves='1' seed='40'/>"),
    ];
    // The lattice is found from a float: a pixel that sits on a lattice
    // line can take the other cell. Such pixels are few.
    let noise = Limits { exact: 3, edge_fraction: 0.004, worst: 255 };
    grid("fg-turbulence", &bodies, 3, 128.0, 80.0, 1.0, noise, stripes);
    grid("fg-turbulence-2x", &bodies[..3], 3, 128.0, 80.0, 2.0, noise, stripes);
}

#[test]
fn displacement_maps_match() {
    let bodies = [
        ("", "<feTurbulence type='fractalNoise' baseFrequency='0.03' numOctaves='2' seed='5' result='n'/><feDisplacementMap in='SourceGraphic' in2='n' scale='24' xChannelSelector='R' yChannelSelector='G'/>"),
        ("color-interpolation-filters='sRGB'", "<feTurbulence type='turbulence' baseFrequency='0.02' numOctaves='1' seed='9' result='n'/><feDisplacementMap in='SourceGraphic' in2='n' scale='40' xChannelSelector='B' yChannelSelector='A'/>"),
        // the picture moves itself
        ("", "<feDisplacementMap in='SourceGraphic' in2='SourceGraphic' scale='12' xChannelSelector='R' yChannelSelector='B'/>"),
        ("", "<feFlood flood-color='#ff8000' result='f'/><feDisplacementMap in='SourceGraphic' in2='f' scale='20' xChannelSelector='R' yChannelSelector='G'/>"),
    ];
    grid("fg-displace", &bodies, 2, 160.0, 100.0, 1.0, MOVED, stripes);
    grid("fg-displace-2x", &bodies[..2], 2, 160.0, 100.0, 2.0, MOVED, stripes);
}

#[test]
fn morphology_and_kernels_match() {
    let bodies = [
            ("", "<feMorphology operator='erode' radius='3'/>"),
            ("", "<feMorphology operator='dilate' radius='4 1'/>"),
            ("", "<feMorphology operator='dilate' radius='0 5'/>"),
            ("color-interpolation-filters='sRGB'", "<feConvolveMatrix order='3' kernelMatrix='0 -1 0 -1 5 -1 0 -1 0' preserveAlpha='true'/>"),
            ("", "<feConvolveMatrix order='3 3' kernelMatrix='1 2 1 2 4 2 1 2 1' edgeMode='none'/>"),
            ("", "<feConvolveMatrix order='5 1' kernelMatrix='1 1 1 1 1' edgeMode='wrap' targetX='0'/>"),
            ("color-interpolation-filters='sRGB'", "<feConvolveMatrix order='3' kernelMatrix='-1 -1 -1 -1 8 -1 -1 -1 -1' divisor='1' bias='0.5' preserveAlpha='true'/>"),
            ("", "<feMorphology operator='erode' radius='2' x='10' y='10' width='60' height='40'/>"),
    ];
    // (a kernel makes a step of one in its input larger: the sum of its
    // weights without their signs, 9 and 16 here)
    let kernels = Limits { exact: 3, edge_fraction: 0.01, worst: 20 };
    grid("fg-morph-stripes", &bodies, 4, 96.0, 64.0, 1.0, kernels, stripes);
    grid("fg-morph-stripes-2x", &bodies, 4, 96.0, 64.0, 2.0, kernels, stripes);
    // (round shapes: only the morphology, a kernel that finds edges makes their soft edges hard)
    grid("fg-morph", &[bodies[0], bodies[1], bodies[2], bodies[7]], 4, 96.0, 64.0, 1.0, SHAPES, blob);
}

#[test]
fn lights_match() {
    let bodies = [
        ("", "<feGaussianBlur in='SourceAlpha' stdDeviation='3' result='b'/><feDiffuseLighting in='b' surfaceScale='6' diffuseConstant='1.1' lighting-color='#ffe0b0'><feDistantLight azimuth='225' elevation='40'/></feDiffuseLighting>"),
        ("", "<feGaussianBlur in='SourceAlpha' stdDeviation='3' result='b'/><feSpecularLighting in='b' surfaceScale='5' specularConstant='0.9' specularExponent='20' lighting-color='#ffffff' result='s'><fePointLight x='30' y='10' z='60'/></feSpecularLighting><feComposite in='s' in2='SourceAlpha' operator='in' result='s2'/><feComposite in='SourceGraphic' in2='s2' operator='arithmetic' k1='0' k2='1' k3='1' k4='0'/>"),
        ("", "<feGaussianBlur in='SourceAlpha' stdDeviation='2' result='b'/><feDiffuseLighting in='b' surfaceScale='4' lighting-color='#80c0ff'><feSpotLight x='20' y='0' z='50' pointsAtX='70' pointsAtY='50' pointsAtZ='0' specularExponent='6' limitingConeAngle='35'/></feDiffuseLighting>"),
        ("color-interpolation-filters='sRGB'", "<feGaussianBlur in='SourceAlpha' stdDeviation='4' result='b'/><feSpecularLighting in='b' surfaceScale='8' specularConstant='1.4' specularExponent='35' lighting-color='#fff'><feDistantLight azimuth='45' elevation='55'/></feSpecularLighting>"),
    ];
    // (the normal comes from differences of the blurred alpha: one step
    // of it turns the normal a little)
    let lit = Limits { exact: 6, edge_fraction: 0.02, worst: 60 };
    grid("fg-light", &bodies, 2, 128.0, 96.0, 1.0, lit, blob);
    grid("fg-light-2x", &bodies[..2], 2, 128.0, 96.0, 2.0, lit, blob);
}

/// A drawing for an `feImage`: a gradient from red (left) to green
/// (bottom), as displacement maps are made.
fn map_picture(rect: [f32; 4]) -> Arc<DisplayList> {
    let mut dl = DisplayList::new();
    let r = Rect::new(rect[0], rect[1], rect[2], rect[3]);
    dl.push_clip(r, 0.0);
    let n = 16;
    for i in 0..n {
        let k = i as f32 / (n - 1) as f32;
        let red = (k * 255.0) as u32;
        dl.rect(Rect::new(r.x + r.width * i as f32 / n as f32, r.y, r.width / n as f32 + 1.0, r.height), 0.0, Fill::VerticalGradient(0xFF00_0080 | red << 16, 0xFF00_FF80 | red << 16));
    }
    dl.pop_clip();
    Arc::new(dl)
}

#[test]
fn images_of_a_graph_match() {
    let Some(mut gpu) = renderer() else { return };
    for scale in [1.0, 1.5] {
        let mut dl = page(420.0, 150.0);
        let bodies = [
            "<feImage href='map' x='10' y='10' width='100' height='60'/>",
            "<feImage href='map' result='m'/><feDisplacementMap in='SourceGraphic' in2='m' scale='30' xChannelSelector='R' yChannelSelector='G'/>",
            "<feImage href='map' x='0' y='0' width='60' height='40' result='m'/><feGaussianBlur in='m' stdDeviation='3' result='b'/><feComposite in='SourceGraphic' in2='b' operator='atop'/>",
        ];
        for (i, body) in bodies.iter().enumerate() {
            let r = cell(i, 3, 110.0, 90.0);
            let (bounds, op) = graph_for("color-interpolation-filters='sRGB'", body, [r.width, r.height], &|graph| vec![(0, map_picture(graph.prims[0].rect))]);
            dl.push_layer(Layer { filter: Some(filter([op])), ..Layer::new(Rect::new(r.x + bounds.x, r.y + bounds.y, bounds.width, bounds.height)) });
            stripes(&mut dl, r);
            dl.pop_layer();
        }
        compare(&mut gpu, &format!("fg-image-{scale}"), &dl, &FontCollection::new(), (420.0 * scale) as u32, (150.0 * scale) as u32, scale, MOVED);
    }
}

#[test]
fn a_graph_is_cut_by_a_clip_like_the_whole_picture() {
    let Some(mut gpu) = renderer() else { return };
    let mut dl = page(260.0, 140.0);
    dl.push_clip(Rect::new(60.0, 30.0, 120.0, 70.0), 0.0);
    filtered(&mut dl, Rect::new(20.0, 16.0, 200.0, 100.0), "", "<feGaussianBlur stdDeviation='4' result='b'/><feOffset dx='10' dy='6'/><feMerge><feMergeNode/><feMergeNode in='SourceGraphic'/></feMerge>", stripes);
    dl.pop_clip();
    compare(&mut gpu, "fg-clipped", &dl, &FontCollection::new(), 260, 140, 1.0, STEPS);
    // a graph in a list with CSS functions after it
    let mut dl = page(260.0, 140.0);
    let r = Rect::new(30.0, 20.0, 180.0, 90.0);
    let (bounds, op) = graph_for("", "<feColorMatrix type='hueRotate' values='90'/>", [r.width, r.height], &|_| Vec::new());
    dl.push_layer(Layer { filter: Some(filter([op, FilterOp::Blur(3.0), FilterOp::Color(rf_render::ColorMatrix::saturate(1.6))])), ..Layer::new(Rect::new(r.x + bounds.x, r.y + bounds.y, bounds.width, bounds.height)) });
    stripes(&mut dl, r);
    dl.pop_layer();
    compare(&mut gpu, "fg-list", &dl, &FontCollection::new(), 260, 140, 1.0, STEPS);
}

/// A page with stripes behind a box of glass: `body` is the backdrop's
/// graph, `more` the CSS functions after it.
fn glass(body: &str, more: &[FilterOp], key: Option<u64>, shift: f32) -> DisplayList {
    let mut dl = page(320.0, 200.0);
    stripes(&mut dl, Rect::new(10.0 + shift, 10.0, 300.0, 180.0));
    let r = Rect::new(60.0, 40.0, 200.0, 120.0);
    let src = format!("<svg xmlns='http://www.w3.org/2000/svg'><filter id='f' x='0' y='0' width='1' height='1' color-interpolation-filters='sRGB'>{body}</filter></svg>");
    let def = FilterDef::parse(&src, "f").unwrap();
    let graph = def.resolve([0.0, 0.0, r.width, r.height], [320.0, 200.0], 0xFF00_0000);
    let images = if body.contains("feImage") { vec![(0, map_picture(graph.prims[0].rect))] } else { Vec::new() };
    let mut ops = vec![FilterOp::Graph(Arc::new(GraphOp { id: id_of(&src), graph, images }))];
    ops.extend(more.iter().cloned());
    dl.backdrop(r, Radii::uniform(24.0), filter(ops), key);
    dl.rect(r, 24.0, Fill::Solid(0x20FF_FFFF));
    dl
}

#[test]
fn backdrop_graphs_match() {
    let Some(mut gpu) = renderer() else { return };
    let liquid = "<feImage href='map' result='m'/><feDisplacementMap in='SourceGraphic' in2='m' scale='36' xChannelSelector='R' yChannelSelector='G' result='d'/>\
                  <feGaussianBlur in='SourceAlpha' stdDeviation='2' result='a'/><feSpecularLighting in='a' surfaceScale='3' specularConstant='0.8' specularExponent='24' lighting-color='#fff' result='s'><fePointLight x='40' y='-20' z='80'/></feSpecularLighting>\
                  <feComposite in='s' in2='d' operator='arithmetic' k1='0' k2='1' k3='1' k4='0'/>";
    for (name, body, more) in [
        ("fg-backdrop-liquid", liquid, vec![]),
        ("fg-backdrop-noise", "<feTurbulence type='fractalNoise' baseFrequency='0.02 0.05' numOctaves='2' seed='3' result='n'/><feDisplacementMap in='SourceGraphic' in2='n' scale='30' xChannelSelector='R' yChannelSelector='B'/>", vec![FilterOp::Blur(2.0), FilterOp::Color(rf_render::ColorMatrix::saturate(1.4))]),
        // a result with holes shows what is behind the box
        ("fg-backdrop-holes", "<feOffset dx='30' dy='20' result='o'/><feFlood flood-color='#ff0' flood-opacity='.5' x='20' y='20' width='50' height='30'/><feMerge><feMergeNode in='o'/><feMergeNode/></feMerge>", vec![]),
        ("fg-backdrop-background", "<feGaussianBlur in='BackgroundImage' stdDeviation='5'/>", vec![]),
    ] {
        for scale in [1.0, 2.0] {
            let dl = glass(body, &more, None, 0.0);
            compare(&mut gpu, &format!("{name}-{scale}"), &dl, &FontCollection::new(), (320.0 * scale) as u32, (200.0 * scale) as u32, scale, MOVED);
        }
    }
}

#[test]
fn the_steps_that_do_not_read_the_source_run_once() {
    let Some(mut gpu) = renderer() else { return };
    let body = "<feTurbulence type='fractalNoise' baseFrequency='0.03' numOctaves='2' result='n'/><feGaussianBlur in='n' stdDeviation='2' result='b'/><feDisplacementMap in='SourceGraphic' in2='b' scale='30' xChannelSelector='R' yChannelSelector='G'/>";
    let fonts = FontCollection::new();
    // what is behind the glass moves in every frame
    let mut passes = Vec::new();
    for frame in 0..4 {
        let dl = glass(body, &[], Some(7), frame as f32 * 3.0);
        compare(&mut gpu, &format!("fg-fixed-{frame}"), &dl, &fonts, 320, 200, 1.0, MOVED);
        passes.push(gpu.stats().build.filter_passes);
    }
    // the first frame: the noise, a copy of it for the blur's full size,
    // and the displacement; (the blur's own passes are effect passes).
    // Later frames: only the displacement.
    assert!(passes[0] >= 2, "{passes:?}");
    assert_eq!(passes[1..], [1, 1, 1], "{passes:?}");
    // nothing behind it changes: the backdrop's picture is kept, no step runs
    let dl = glass(body, &[], Some(7), 9.0);
    gpu.render_to_surface(&dl, &fonts, 320, 200, 1.0, common::CLEAR).unwrap();
    gpu.render_to_surface(&dl, &fonts, 320, 200, 1.0, common::CLEAR).unwrap();
    assert_eq!(gpu.stats().build.filter_passes, 0);
    assert_eq!(gpu.render_stats().filter_passes, 0);
}

#[test]
fn a_kept_layer_runs_its_graph_once() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    let list = |x: f32| {
        let mut dl = page(260.0, 140.0);
        let r = Rect::new(30.0 + x, 20.0, 180.0, 90.0);
        let (bounds, op) = graph_for("", "<feTurbulence baseFrequency='0.05' result='n'/><feDisplacementMap in='SourceGraphic' in2='n' scale='10'/><feGaussianBlur stdDeviation='1'/>", [r.width, r.height], &|_| Vec::new());
        let mut layer = Layer::new(Rect::new(r.x + bounds.x, r.y + bounds.y, bounds.width, bounds.height));
        (layer.filter, layer.cache) = (Some(filter([op])), Some((11, 1)));
        dl.push_layer(layer);
        stripes(&mut dl, r);
        dl.pop_layer();
        dl
    };
    compare(&mut gpu, "fg-kept-0", &list(0.0), &fonts, 260, 140, 1.0, MOVED);
    assert!(gpu.stats().build.filter_passes >= 2);
    // the same layer, and the layer moved by whole pixels: its picture is put down again
    for x in [0.0, 12.0] {
        compare(&mut gpu, &format!("fg-kept-{x}"), &list(x), &fonts, 260, 140, 1.0, MOVED);
        assert_eq!((gpu.stats().build.filter_passes, gpu.stats().build.layers_reused), (0, 1), "moved by {x}");
    }
}
