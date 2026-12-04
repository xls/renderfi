//! SVG filter graphs for a renderer that runs them pixel for pixel: CSS
//! `filter: url(#id)` and `backdrop-filter: url(#id)` on a box.
//!
//! [`FilterDef::parse`] reads the `<filter>` element once.
//! [`FilterDef::resolve`] makes the graph for one box: every length in px,
//! in the coordinates of the box's user space (the corner of the box is
//! where `bbox` says). The renderer multiplies by its pixel density.
//!
//! All primitives of SVG 1.1 and `feDropShadow` are read. Names of
//! elements and attributes are compared without case, so a filter that
//! went through an HTML parser reads the same.

use crate::color::{Col, parse_color};
use crate::num::{length, parse_number};
use crate::style::{get, parse_opacity, props};
use crate::xml::Element;

/// What a primitive reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// `SourceGraphic`: the picture of the element (for a backdrop filter:
    /// what is behind the box).
    Source,
    /// `SourceAlpha`: the source's alpha, black.
    SourceAlpha,
    /// `BackgroundImage`: what is behind the box. Only a backdrop filter
    /// has it (there it is the source); else it is transparent.
    Background,
    /// `BackgroundAlpha`.
    BackgroundAlpha,
    /// The result of the primitive with this index (an earlier one).
    Result(u32),
    /// Nothing: transparent black (`FillPaint`, `StrokePaint`).
    None,
}

/// One function of `feComponentTransfer`.
#[derive(Clone, Debug, PartialEq)]
pub enum Transfer {
    Identity,
    Table(Vec<f32>),
    Discrete(Vec<f32>),
    Linear { slope: f32, intercept: f32 },
    Gamma { amplitude: f32, exponent: f32, offset: f32 },
}

/// The operator of `feComposite`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompositeOp {
    Over,
    In,
    Out,
    Atop,
    Xor,
    Lighter,
    /// `k1 i1 i2 + k2 i1 + k3 i2 + k4`.
    Arithmetic([f32; 4]),
}

/// The mode of `feBlend`, in the order of CSS `mix-blend-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// A colour channel (`xChannelSelector`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    R,
    G,
    B,
    A,
}

/// `edgeMode` of `feConvolveMatrix`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeMode {
    Duplicate,
    Wrap,
    None,
}

/// A light source. Positions are px in the box's user space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    /// Angles in degrees.
    Distant { azimuth: f32, elevation: f32 },
    Point { at: [f32; 3] },
    Spot { at: [f32; 3], to: [f32; 3], exponent: f32, cone: Option<f32> },
}

/// What a primitive does.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// `feGaussianBlur`: the standard deviations across and down, px.
    Blur { input: Input, sigma: [f32; 2] },
    Offset { input: Input, dx: f32, dy: f32 },
    /// Straight r g b a, 0 to 1, in sRGB.
    Flood { color: [f32; 4] },
    /// A 4 x 5 matrix, row after row, on straight colour.
    ColorMatrix { input: Input, matrix: [f32; 20] },
    /// The functions for r, g, b, a.
    ComponentTransfer { input: Input, funcs: Box<[Transfer; 4]> },
    Composite { input: Input, input2: Input, op: CompositeOp },
    /// `input` is blended onto `input2`.
    Blend { input: Input, input2: Input, mode: Blend },
    /// Bottom first.
    Merge { inputs: Vec<Input> },
    /// `feImage`: the picture `href` (a file name, a `data:` URL, or
    /// `#id` for an element of the document) in the primitive's rectangle.
    /// `align`: `preserveAspectRatio` (see `crate::Image`). `at`: for an
    /// element (`#id`), where its user space starts (the box's corner,
    /// moved by the primitive's `x` and `y` when they are given).
    Image { href: String, align: Option<(f32, f32)>, slice: bool, at: [f32; 2] },
    /// `base`: the base frequencies per px.
    Turbulence { base: [f32; 2], octaves: u32, seed: f32, stitch: bool, fractal: bool },
    /// `scale` in px.
    DisplacementMap { input: Input, map: Input, scale: f32, x: Channel, y: Channel },
    /// The radii in px.
    Morphology { input: Input, dilate: bool, radius: [f32; 2] },
    ConvolveMatrix { input: Input, order: [u32; 2], kernel: Vec<f32>, divisor: f32, bias: f32, target: [u32; 2], edge: EdgeMode, preserve_alpha: bool },
    /// `feDiffuseLighting` and `feSpecularLighting` (`specular`).
    /// `constant`: kd or ks. `color`: straight r g b in sRGB.
    Lighting { input: Input, specular: bool, surface_scale: f32, constant: f32, exponent: f32, color: [f32; 3], light: Light },
    DropShadow { input: Input, dx: f32, dy: f32, sigma: [f32; 2], color: [f32; 4] },
    Tile { input: Input },
}

impl Kind {
    /// The inputs the primitive reads.
    pub fn inputs(&self) -> Vec<Input> {
        match self {
            Kind::Blur { input, .. }
            | Kind::Offset { input, .. }
            | Kind::ColorMatrix { input, .. }
            | Kind::ComponentTransfer { input, .. }
            | Kind::Morphology { input, .. }
            | Kind::ConvolveMatrix { input, .. }
            | Kind::Lighting { input, .. }
            | Kind::DropShadow { input, .. }
            | Kind::Tile { input } => vec![*input],
            Kind::Composite { input, input2, .. } | Kind::Blend { input, input2, .. } => vec![*input, *input2],
            Kind::DisplacementMap { input, map, .. } => vec![*input, *map],
            Kind::Merge { inputs } => inputs.clone(),
            Kind::Flood { .. } | Kind::Image { .. } | Kind::Turbulence { .. } => Vec::new(),
        }
    }
}

/// One primitive of a graph.
#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    pub kind: Kind,
    /// The primitive's subregion `[x, y, w, h]` in px, inside the filter
    /// region: outside it the result is transparent.
    pub rect: [f32; 4],
    /// `color-interpolation-filters: linearRGB` (the default): the
    /// primitive works on linear colour. False: on sRGB.
    pub linear: bool,
}

/// A filter for one box: the primitives in document order. The result of
/// the last one is the result of the filter.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterGraph {
    /// The filter region `[x, y, w, h]` in px.
    pub region: [f32; 4],
    /// Where the user space starts: the corner of the box (for a CSS box
    /// its border box). Noise is made in user space.
    pub user: [f32; 2],
    pub prims: Vec<Primitive>,
}

/// One element of a `<filter>` as read: its name in lower case, its
/// attributes and presentation properties (names in lower case), its
/// children.
#[derive(Clone, Debug, PartialEq)]
struct Raw {
    name: String,
    props: Vec<(String, String)>,
    children: Vec<Raw>,
}

impl Raw {
    fn of(el: &Element) -> Raw {
        let props = props(el).into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        Raw { name: el.name.to_ascii_lowercase(), props, children: el.children.iter().filter(|c| c.name != "#text").map(Raw::of).collect() }
    }

    /// The attribute or property `name` (any case).
    fn get(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        get(&self.props, &name).map(str::trim)
    }

    fn num(&self, name: &str) -> Option<f32> {
        self.get(name).and_then(parse_number).map(|v| v as f32)
    }

    fn nums(&self, name: &str) -> Vec<f32> {
        self.get(name).map_or_else(Vec::new, |s| s.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|t| !t.is_empty()).map_while(parse_number).map(|v| v as f32).collect())
    }

    /// One or two numbers (`stdDeviation="2 4"`): the second is the first
    /// when it is missing.
    fn pair(&self, name: &str, default: f32) -> [f32; 2] {
        match self.nums(name).as_slice() {
            [] => [default; 2],
            [a] => [*a; 2],
            [a, b, ..] => [*a, *b],
        }
    }
}

/// A `<filter>` element as read, before it is laid on a box.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterDef {
    root: Raw,
}

/// The element with the id `id` (the first in document order).
fn find<'a>(el: &'a Element, id: &str) -> Option<&'a Element> {
    if el.attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("id") && v == id) {
        return Some(el);
    }
    el.children.iter().find_map(|c| find(c, id))
}

/// A colour property with its opacity as straight r g b a (0 to 1).
fn color(el: &Raw, name: &str, opacity: &str, default: u32, current: u32) -> [f32; 4] {
    let c = match el.get(name).and_then(parse_color) {
        Some(Col::Rgba(c)) => c,
        Some(Col::Current) => current,
        None => default,
    };
    let o = el.get(opacity).and_then(parse_opacity).unwrap_or(1.0) as f32;
    let ch = |s: u32| ((c >> s) & 0xff) as f32 / 255.0;
    [ch(16), ch(8), ch(0), ch(24) * o]
}

/// The units of a filter for one box.
struct Units {
    /// The box: x, y, w, h.
    bbox: [f32; 4],
    viewport: [f32; 2],
    /// `primitiveUnits="objectBoundingBox"`.
    prim_box: bool,
}

impl Units {
    /// A position or a size along axis `axis` (0: x, 1: y). `in_box`:
    /// the value is a part of the box (a number or a percentage).
    fn coord(&self, v: &str, axis: usize, in_box: bool, position: bool) -> Option<f32> {
        if in_box {
            let part = match v.strip_suffix('%') {
                Some(p) => parse_number(p)? / 100.0,
                None => parse_number(v)?,
            };
            // (in f64: 120% of 100 is 120, not 120.00001)
            Some((part * self.bbox[2 + axis] as f64 + if position { self.bbox[axis] as f64 } else { 0.0 }) as f32)
        } else {
            // (the user space of a CSS box starts at its corner)
            length(v, self.viewport[axis] as f64).map(|v| v as f32 + if position { self.bbox[axis] } else { 0.0 })
        }
    }

    /// A length of a primitive along `axis` (a standard deviation, an
    /// offset, a radius).
    fn len(&self, v: f32, axis: usize) -> f32 {
        if self.prim_box { v * self.bbox[2 + axis] } else { v }
    }

    /// A length with no direction (the scale of a displacement, a z).
    fn len_any(&self, v: f32) -> f32 {
        if self.prim_box { v * ((self.bbox[2] * self.bbox[2] + self.bbox[3] * self.bbox[3]) / 2.0).sqrt() } else { v }
    }

    /// A point of a light source.
    fn point(&self, el: &Raw, names: [&str; 3]) -> [f32; 3] {
        let v = names.map(|n| el.num(n).unwrap_or(0.0));
        if self.prim_box { [self.bbox[0] + v[0] * self.bbox[2], self.bbox[1] + v[1] * self.bbox[3], self.len_any(v[2])] } else { [self.bbox[0] + v[0], self.bbox[1] + v[1], v[2]] }
    }
}

fn channel(v: Option<&str>) -> Channel {
    match v {
        Some("R") | Some("r") => Channel::R,
        Some("G") | Some("g") => Channel::G,
        Some("B") | Some("b") => Channel::B,
        _ => Channel::A,
    }
}

fn transfer(el: Option<&Raw>) -> Transfer {
    let Some(el) = el else { return Transfer::Identity };
    match el.get("type") {
        Some("table") => match el.nums("tableValues") {
            v if v.is_empty() => Transfer::Identity,
            v => Transfer::Table(v),
        },
        Some("discrete") => match el.nums("tableValues") {
            v if v.is_empty() => Transfer::Identity,
            v => Transfer::Discrete(v),
        },
        Some("linear") => Transfer::Linear { slope: el.num("slope").unwrap_or(1.0), intercept: el.num("intercept").unwrap_or(0.0) },
        Some("gamma") => Transfer::Gamma { amplitude: el.num("amplitude").unwrap_or(1.0), exponent: el.num("exponent").unwrap_or(1.0), offset: el.num("offset").unwrap_or(0.0) },
        _ => Transfer::Identity,
    }
}

const IDENTITY: [f32; 20] = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// The matrix of a `feColorMatrix`.
fn color_matrix(el: &Raw) -> [f32; 20] {
    let values = el.nums("values");
    let rgb = |m: [f32; 9]| {
        let mut out = IDENTITY;
        for row in 0..3 {
            out[row * 5..row * 5 + 3].copy_from_slice(&m[row * 3..row * 3 + 3]);
        }
        out
    };
    match el.get("type").unwrap_or("matrix") {
        "saturate" => {
            let s = values.first().copied().unwrap_or(1.0);
            rgb([0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s])
        }
        t if t.eq_ignore_ascii_case("hueRotate") => {
            let (s, c) = values.first().copied().unwrap_or(0.0).to_radians().sin_cos();
            rgb([
                0.213 + c * 0.787 - s * 0.213,
                0.715 - c * 0.715 - s * 0.715,
                0.072 - c * 0.072 + s * 0.928,
                0.213 - c * 0.213 + s * 0.143,
                0.715 + c * 0.285 + s * 0.140,
                0.072 - c * 0.072 - s * 0.283,
                0.213 - c * 0.213 - s * 0.787,
                0.715 - c * 0.715 + s * 0.715,
                0.072 + c * 0.928 + s * 0.072,
            ])
        }
        t if t.eq_ignore_ascii_case("luminanceToAlpha") => {
            let mut m = [0.0; 20];
            (m[15], m[16], m[17]) = (0.2125, 0.7154, 0.0721);
            m
        }
        _ => match <[f32; 20]>::try_from(values.as_slice()) {
            Ok(m) => m,
            Err(_) => IDENTITY,
        },
    }
}

fn blend(v: Option<&str>) -> Blend {
    match v.unwrap_or("normal") {
        "multiply" => Blend::Multiply,
        "screen" => Blend::Screen,
        "overlay" => Blend::Overlay,
        "darken" => Blend::Darken,
        "lighten" => Blend::Lighten,
        "color-dodge" => Blend::ColorDodge,
        "color-burn" => Blend::ColorBurn,
        "hard-light" => Blend::HardLight,
        "soft-light" => Blend::SoftLight,
        "difference" => Blend::Difference,
        "exclusion" => Blend::Exclusion,
        "hue" => Blend::Hue,
        "saturation" => Blend::Saturation,
        "color" => Blend::Color,
        "luminosity" => Blend::Luminosity,
        _ => Blend::Normal,
    }
}

fn light(el: &Raw, units: &Units) -> Option<Light> {
    el.children.iter().find_map(|c| match c.name.as_str() {
        "fedistantlight" => Some(Light::Distant { azimuth: c.num("azimuth").unwrap_or(0.0), elevation: c.num("elevation").unwrap_or(0.0) }),
        "fepointlight" => Some(Light::Point { at: units.point(c, ["x", "y", "z"]) }),
        "fespotlight" => Some(Light::Spot {
            at: units.point(c, ["x", "y", "z"]),
            to: units.point(c, ["pointsAtX", "pointsAtY", "pointsAtZ"]),
            exponent: c.num("specularExponent").unwrap_or(1.0),
            cone: c.num("limitingConeAngle"),
        }),
        _ => None,
    })
}

impl FilterDef {
    /// The `<filter>` with the id `id` in the SVG document `src`. `None`:
    /// there is none, or the document does not parse.
    pub fn parse(src: &str, id: &str) -> Option<FilterDef> {
        let mut root = crate::xml::parse(src).ok()?;
        crate::css::apply_style_sheets(&mut root);
        let el = find(&root, id).filter(|e| e.name.eq_ignore_ascii_case("filter"))?;
        Some(FilterDef { root: Raw::of(el) })
    }

    /// The names of the pictures the filter's `feImage` primitives show.
    pub fn images(&self) -> Vec<&str> {
        self.root.children.iter().filter(|c| c.name == "feimage").filter_map(|c| c.get("href").or_else(|| c.get("xlink:href"))).collect()
    }

    /// The graph for a box: `bbox` is the box `[x, y, w, h]` in px (the
    /// object bounding box: for a CSS box its border box), `viewport` the
    /// size that percentages of `userSpaceOnUse` lengths are parts of, and
    /// `current` the colour `currentColor` stands for (straight 0xAARRGGBB).
    pub fn resolve(&self, bbox: [f32; 4], viewport: [f32; 2], current: u32) -> FilterGraph {
        let f = &self.root;
        let obb = |name: &str, default: bool| match f.get(name) {
            Some(v) if v.eq_ignore_ascii_case("userSpaceOnUse") => false,
            Some(v) if v.eq_ignore_ascii_case("objectBoundingBox") => true,
            _ => default,
        };
        let filter_box = obb("filterUnits", true);
        let units = Units { bbox, viewport, prim_box: obb("primitiveUnits", false) };
        let defaults = ["-10%", "-10%", "120%", "120%"];
        let names = ["x", "y", "width", "height"];
        let region: [f32; 4] = std::array::from_fn(|i| {
            let read = |v: &str| units.coord(v, i % 2, filter_box, i < 2);
            f.get(names[i]).and_then(read).or_else(|| read(defaults[i])).unwrap_or(0.0)
        });
        let region = [region[0], region[1], region[2].max(0.0), region[3].max(0.0)];
        let linear_of = |el: &Raw, default: bool| match el.get("color-interpolation-filters") {
            Some(v) if v.eq_ignore_ascii_case("sRGB") => false,
            Some(v) if v.eq_ignore_ascii_case("linearRGB") => true,
            _ => default,
        };
        let filter_linear = linear_of(f, true);

        let mut prims: Vec<Primitive> = Vec::new();
        let mut named: Vec<(String, u32)> = Vec::new();
        for el in f.children.iter().filter(|c| c.name.starts_with("fe")) {
            let last = if prims.is_empty() { Input::Source } else { Input::Result(prims.len() as u32 - 1) };
            let input = |name: &str| match el.get(name) {
                None | Some("") => last,
                Some("SourceGraphic") => Input::Source,
                Some("SourceAlpha") => Input::SourceAlpha,
                Some("BackgroundImage") => Input::Background,
                Some("BackgroundAlpha") => Input::BackgroundAlpha,
                Some("FillPaint") | Some("StrokePaint") => Input::None,
                Some(n) => named.iter().rev().find(|(k, _)| k == n).map_or(last, |(_, i)| Input::Result(*i)),
            };
            let sigma = |name: &str| {
                let [x, y] = el.pair(name, 0.0);
                [units.len(x, 0).max(0.0), units.len(y, 1).max(0.0)]
            };
            let offset = || (units.len(el.num("dx").unwrap_or(0.0), 0), units.len(el.num("dy").unwrap_or(0.0), 1));
            let kind = match el.name.as_str() {
                "fegaussianblur" => Kind::Blur { input: input("in"), sigma: sigma("stdDeviation") },
                "feoffset" => {
                    let (dx, dy) = offset();
                    Kind::Offset { input: input("in"), dx, dy }
                }
                "feflood" => Kind::Flood { color: color(el, "flood-color", "flood-opacity", 0xff00_0000, current) },
                "fecolormatrix" => Kind::ColorMatrix { input: input("in"), matrix: color_matrix(el) },
                "fecomponenttransfer" => {
                    let func = |name: &str| transfer(el.children.iter().rev().find(|c| c.name == name));
                    Kind::ComponentTransfer { input: input("in"), funcs: Box::new([func("fefuncr"), func("fefuncg"), func("fefuncb"), func("fefunca")]) }
                }
                "fecomposite" => {
                    let op = match el.get("operator").unwrap_or("over") {
                        "in" => CompositeOp::In,
                        "out" => CompositeOp::Out,
                        "atop" => CompositeOp::Atop,
                        "xor" => CompositeOp::Xor,
                        "lighter" => CompositeOp::Lighter,
                        "arithmetic" => CompositeOp::Arithmetic(["k1", "k2", "k3", "k4"].map(|k| el.num(k).unwrap_or(0.0))),
                        _ => CompositeOp::Over,
                    };
                    Kind::Composite { input: input("in"), input2: input("in2"), op }
                }
                "feblend" => Kind::Blend { input: input("in"), input2: input("in2"), mode: blend(el.get("mode")) },
                "femerge" => Kind::Merge {
                    inputs: el
                        .children
                        .iter()
                        .filter(|c| c.name == "femergenode")
                        .map(|c| match c.get("in") {
                            None | Some("") => last,
                            Some("SourceGraphic") => Input::Source,
                            Some("SourceAlpha") => Input::SourceAlpha,
                            Some("BackgroundImage") => Input::Background,
                            Some("BackgroundAlpha") => Input::BackgroundAlpha,
                            Some("FillPaint") | Some("StrokePaint") => Input::None,
                            Some(n) => named.iter().rev().find(|(k, _)| k == n).map_or(last, |(_, i)| Input::Result(*i)),
                        })
                        .collect(),
                },
                "feimage" => {
                    let (align, slice) = crate::build::parse_par(el.get("preserveAspectRatio"));
                    Kind::Image { href: el.get("href").or_else(|| el.get("xlink:href")).unwrap_or("").to_string(), align: align.map(|(x, y)| (x as f32, y as f32)), slice, at: [bbox[0], bbox[1]] }
                }
                "feturbulence" => Kind::Turbulence {
                    base: el.pair("baseFrequency", 0.0).map(|v| v.max(0.0)),
                    octaves: el.num("numOctaves").map_or(1, |v| v.clamp(0.0, 16.0) as u32),
                    seed: el.num("seed").unwrap_or(0.0),
                    stitch: el.get("stitchTiles") == Some("stitch"),
                    fractal: el.get("type").is_some_and(|t| t.eq_ignore_ascii_case("fractalNoise")),
                },
                "fedisplacementmap" => Kind::DisplacementMap {
                    input: input("in"),
                    map: input("in2"),
                    scale: units.len_any(el.num("scale").unwrap_or(0.0)),
                    x: channel(el.get("xChannelSelector")),
                    y: channel(el.get("yChannelSelector")),
                },
                "femorphology" => {
                    let [rx, ry] = el.pair("radius", 0.0);
                    Kind::Morphology { input: input("in"), dilate: el.get("operator") == Some("dilate"), radius: [units.len(rx, 0), units.len(ry, 1)] }
                }
                "feconvolvematrix" => {
                    let order = el.pair("order", 3.0).map(|v| v.max(0.0) as u32);
                    let kernel = el.nums("kernelMatrix");
                    let sum: f32 = kernel.iter().sum();
                    let divisor = el.num("divisor").filter(|d| *d != 0.0).unwrap_or(if sum != 0.0 { sum } else { 1.0 });
                    let target = [el.num("targetX").map_or(order[0] / 2, |v| v.max(0.0) as u32), el.num("targetY").map_or(order[1] / 2, |v| v.max(0.0) as u32)];
                    let edge = match el.get("edgeMode") {
                        Some("wrap") => EdgeMode::Wrap,
                        Some("none") => EdgeMode::None,
                        _ => EdgeMode::Duplicate,
                    };
                    Kind::ConvolveMatrix { input: input("in"), order, kernel, divisor, bias: el.num("bias").unwrap_or(0.0), target, edge, preserve_alpha: el.get("preserveAlpha") == Some("true") }
                }
                "fediffuselighting" | "fespecularlighting" => {
                    let specular = el.name == "fespecularlighting";
                    let c = color(el, "lighting-color", "", 0xffff_ffff, current);
                    Kind::Lighting {
                        input: input("in"),
                        specular,
                        surface_scale: el.num("surfaceScale").unwrap_or(1.0),
                        constant: el.num(if specular { "specularConstant" } else { "diffuseConstant" }).unwrap_or(1.0).max(0.0),
                        exponent: el.num("specularExponent").unwrap_or(1.0).clamp(1.0, 128.0),
                        color: [c[0], c[1], c[2]],
                        light: light(el, &units).unwrap_or(Light::Distant { azimuth: 0.0, elevation: 0.0 }),
                    }
                }
                "fedropshadow" => {
                    let (dx, dy) = (units.len(el.num("dx").unwrap_or(2.0), 0), units.len(el.num("dy").unwrap_or(2.0), 1));
                    let [sx, sy] = el.pair("stdDeviation", 2.0);
                    Kind::DropShadow { input: input("in"), dx, dy, sigma: [units.len(sx, 0).max(0.0), units.len(sy, 1).max(0.0)], color: color(el, "flood-color", "flood-opacity", 0xff00_0000, current) }
                }
                "fetile" => Kind::Tile { input: input("in") },
                // (an element that is no primitive: fe*Light, feFunc*, feMergeNode outside their parents)
                _ => continue,
            };
            // The subregion: what is given, else the union of the inputs'
            // subregions; the filter region for a primitive with no input
            // from another primitive, and for feTile.
            let mut default = None;
            if !matches!(kind, Kind::Tile { .. }) {
                for i in kind.inputs() {
                    let r = match i {
                        Input::Result(n) => prims[n as usize].rect,
                        _ => region,
                    };
                    default = Some(match default {
                        None => r,
                        Some(d) => union(d, r),
                    });
                }
            }
            let default = default.unwrap_or(region);
            let own: [Option<f32>; 4] = std::array::from_fn(|i| el.get(names[i]).and_then(|v| units.coord(v, i % 2, units.prim_box, i < 2)));
            let rect = [own[0].unwrap_or(default[0]), own[1].unwrap_or(default[1]), own[2].unwrap_or(default[2]).max(0.0), own[3].unwrap_or(default[3]).max(0.0)];
            let mut kind = kind;
            if let Kind::Image { at, .. } = &mut kind {
                *at = [own[0].unwrap_or(at[0]), own[1].unwrap_or(at[1])];
            }
            let rect = intersect(rect, region);
            if let Some(name) = el.get("result").filter(|n| !n.is_empty()) {
                named.push((name.to_string(), prims.len() as u32));
            }
            prims.push(Primitive { kind, rect, linear: linear_of(el, filter_linear) });
        }
        FilterGraph { region, user: [bbox[0], bbox[1]], prims }
    }
}

/// The properties an element gets from the elements above it, which an
/// `feImage` of the element keeps (as Chromium does).
const INHERITED: [&str; 22] = [
    "fill", "fill-opacity", "fill-rule", "stroke", "stroke-width", "stroke-opacity", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset", "color", "visibility", "paint-order",
    "font-family", "font-size", "font-weight", "font-style", "text-anchor", "letter-spacing", "word-spacing", "shape-rendering",
];

/// The elements from `el` down to the element with the id `id`.
fn path_to<'a>(el: &'a Element, id: &str, path: &mut Vec<&'a Element>) -> bool {
    path.push(el);
    if el.attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("id") && v == id) || el.children.iter().any(|c| path_to(c, id, path)) {
        return true;
    }
    path.pop();
    false
}

/// An SVG document that draws only the element `id` of the document
/// `src`, in its user space, for `feImage href="#id"`: as a `<use>` of it,
/// with the properties it inherits from the elements above it. `None`:
/// there is no such element (or it is a `<filter>` or the root).
pub fn image_element(src: &str, id: &str) -> Option<String> {
    let mut root = crate::xml::parse(src).ok()?;
    crate::css::apply_style_sheets(&mut root);
    let mut path = Vec::new();
    if id.is_empty() || !path_to(&root, id, &mut path) || path.len() < 2 || path.last()?.name.eq_ignore_ascii_case("filter") {
        return None;
    }
    let escape = |v: &str| v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    let mut style = String::new();
    for el in &path[..path.len() - 1] {
        let props = props(el);
        for name in INHERITED {
            if let Some(v) = get(&props, name) {
                style.push_str(&format!("{name}:{};", escape(v.trim())));
            }
        }
    }
    // (the document goes into <defs>: only the <use> draws; an XML
    // declaration or a doctype cannot stand there)
    let body = src.trim_start();
    let body = match body.find("<svg").or_else(|| body.find("<SVG")) {
        Some(i) => &body[i..],
        None => body,
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" overflow="visible"><g style="{style}"><use href="{}"/></g><defs>{body}</defs></svg>"#,
        escape(&format!("#{id}"))
    ))
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
    [x0, y0, x1 - x0, y1 - y0]
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(filter: &str, bbox: [f32; 4]) -> FilterGraph {
        let src = format!("<svg xmlns='http://www.w3.org/2000/svg'><defs>{filter}</defs></svg>");
        FilterDef::parse(&src, "f").expect("the filter is found").resolve(bbox, [800.0, 600.0], 0xff00_0000)
    }

    #[test]
    fn the_region_and_the_subregions_follow_the_units() {
        let g = graph("<filter id='f'><feGaussianBlur stdDeviation='4'/></filter>", [10.0, 20.0, 100.0, 50.0]);
        assert_eq!(g.region, [0.0, 15.0, 120.0, 60.0]);
        assert_eq!(g.prims[0].rect, g.region);
        assert!(g.prims[0].linear);
        assert_eq!(g.prims[0].kind, Kind::Blur { input: Input::Source, sigma: [4.0, 4.0] });

        let g = graph("<filter id='f' x='0' y='0' width='1' height='1' primitiveUnits='objectBoundingBox' color-interpolation-filters='sRGB'><feOffset dx='0.1' dy='0.2' x='0.5' width='25%'/></filter>", [10.0, 20.0, 100.0, 50.0]);
        assert_eq!(g.region, [10.0, 20.0, 100.0, 50.0]);
        assert_eq!(g.prims[0].rect, [60.0, 20.0, 25.0, 50.0]);
        assert_eq!(g.prims[0].kind, Kind::Offset { input: Input::Source, dx: 10.0, dy: 10.0 });
        assert!(!g.prims[0].linear);

        let g = graph("<filter id='f' filterUnits='userSpaceOnUse' x='5' y='6' width='50%' height='40'><feFlood flood-color='#ff0000' flood-opacity='0.5'/></filter>", [10.0, 20.0, 100.0, 50.0]);
        // (the user space of the box starts at its corner)
        assert_eq!(g.region, [15.0, 26.0, 400.0, 40.0]);
        assert_eq!(g.user, [10.0, 20.0]);
        assert_eq!(g.prims[0].kind, Kind::Flood { color: [1.0, 0.0, 0.0, 0.5] });
    }

    #[test]
    fn inputs_name_results_and_default_to_the_one_before() {
        let g = graph(
            "<filter id='f'><feGaussianBlur in='SourceAlpha' stdDeviation='2 3' result='blur'/><feOffset dx='1'/><feFlood/>\
             <feComposite in='SourceGraphic' in2='blur' operator='arithmetic' k1='1' k2='2' k3='3' k4='4'/>\
             <feMerge><feMergeNode in='blur'/><feMergeNode in='SourceGraphic'/><feMergeNode/></feMerge></filter>",
            [0.0, 0.0, 100.0, 100.0],
        );
        assert_eq!(g.prims[0].kind, Kind::Blur { input: Input::SourceAlpha, sigma: [2.0, 3.0] });
        assert_eq!(g.prims[1].kind, Kind::Offset { input: Input::Result(0), dx: 1.0, dy: 0.0 });
        assert_eq!(g.prims[3].kind, Kind::Composite { input: Input::Source, input2: Input::Result(0), op: CompositeOp::Arithmetic([1.0, 2.0, 3.0, 4.0]) });
        assert_eq!(g.prims[4].kind, Kind::Merge { inputs: vec![Input::Result(0), Input::Source, Input::Result(3)] });
    }

    #[test]
    fn every_primitive_is_read() {
        let g = graph(
            "<filter id='f'>\
             <feTurbulence type='fractalNoise' baseFrequency='0.01 0.02' numOctaves='3' seed='7' stitchTiles='stitch' result='n'/>\
             <feDisplacementMap in='SourceGraphic' in2='n' scale='30' xChannelSelector='R' yChannelSelector='G'/>\
             <feColorMatrix type='saturate' values='0'/>\
             <feColorMatrix type='luminanceToAlpha'/>\
             <feComponentTransfer><feFuncR type='table' tableValues='0 1'/><feFuncG type='discrete' tableValues='0 .5 1'/><feFuncB type='linear' slope='2' intercept='0.1'/><feFuncA type='gamma' amplitude='2' exponent='3' offset='0.5'/></feComponentTransfer>\
             <feBlend mode='color-dodge' in2='SourceGraphic'/>\
             <feImage href='map.png' preserveAspectRatio='none' x='10' y='10' width='20' height='20'/>\
             <feMorphology operator='dilate' radius='2 3'/>\
             <feConvolveMatrix order='3' kernelMatrix='0 1 0 1 -4 1 0 1 0' preserveAlpha='true' edgeMode='wrap'/>\
             <feSpecularLighting surfaceScale='5' specularConstant='0.75' specularExponent='20' lighting-color='#ffffff'><fePointLight x='50' y='60' z='70'/></feSpecularLighting>\
             <feDiffuseLighting><feSpotLight x='1' y='2' z='3' pointsAtX='4' pointsAtY='5' pointsAtZ='6' specularExponent='8' limitingConeAngle='30'/></feDiffuseLighting>\
             <feDiffuseLighting><feDistantLight azimuth='45' elevation='60'/></feDiffuseLighting>\
             <feDropShadow dx='3' dy='4' stdDeviation='5' flood-color='rgb(0,0,255)' flood-opacity='.5'/>\
             <feTile/>\
             </filter>",
            [0.0, 0.0, 100.0, 100.0],
        );
        let k: Vec<&Kind> = g.prims.iter().map(|p| &p.kind).collect();
        assert_eq!(*k[0], Kind::Turbulence { base: [0.01, 0.02], octaves: 3, seed: 7.0, stitch: true, fractal: true });
        assert_eq!(*k[1], Kind::DisplacementMap { input: Input::Source, map: Input::Result(0), scale: 30.0, x: Channel::R, y: Channel::G });
        assert!(matches!(k[2], Kind::ColorMatrix { matrix, .. } if (matrix[0] - 0.213).abs() < 1e-6 && matrix[18] == 1.0));
        assert!(matches!(k[3], Kind::ColorMatrix { matrix, .. } if matrix[15] == 0.2125 && matrix[0] == 0.0));
        let Kind::ComponentTransfer { funcs, .. } = k[4] else { panic!() };
        assert_eq!(**funcs, [Transfer::Table(vec![0.0, 1.0]), Transfer::Discrete(vec![0.0, 0.5, 1.0]), Transfer::Linear { slope: 2.0, intercept: 0.1 }, Transfer::Gamma { amplitude: 2.0, exponent: 3.0, offset: 0.5 }]);
        assert_eq!(*k[5], Kind::Blend { input: Input::Result(4), input2: Input::Source, mode: Blend::ColorDodge });
        assert!(matches!(k[6], Kind::Image { href, align: None, slice: false, .. } if href == "map.png"));
        assert_eq!(g.prims[6].rect, [10.0, 10.0, 20.0, 20.0]);
        assert_eq!(*k[7], Kind::Morphology { input: Input::Result(6), dilate: true, radius: [2.0, 3.0] });
        assert!(matches!(k[8], Kind::ConvolveMatrix { order: [3, 3], divisor, target: [1, 1], edge: EdgeMode::Wrap, preserve_alpha: true, .. } if *divisor == 1.0));
        assert_eq!(*k[9], Kind::Lighting { input: Input::Result(8), specular: true, surface_scale: 5.0, constant: 0.75, exponent: 20.0, color: [1.0; 3], light: Light::Point { at: [50.0, 60.0, 70.0] } });
        assert!(matches!(k[10], Kind::Lighting { specular: false, light: Light::Spot { at: [1.0, 2.0, 3.0], to: [4.0, 5.0, 6.0], exponent, cone: Some(c) }, .. } if *exponent == 8.0 && *c == 30.0));
        assert!(matches!(k[11], Kind::Lighting { light: Light::Distant { azimuth, elevation }, .. } if *azimuth == 45.0 && *elevation == 60.0));
        assert_eq!(*k[12], Kind::DropShadow { input: Input::Result(11), dx: 3.0, dy: 4.0, sigma: [5.0, 5.0], color: [0.0, 0.0, 1.0, 0.5] });
        assert_eq!(*k[13], Kind::Tile { input: Input::Result(12) });
        // feTile's own subregion is the filter region; the image's is as given
        assert_eq!(g.prims[13].rect, g.region);
        assert_eq!(FilterDef::parse("<svg><filter id='f'><feImage xlink:href='a.png'/><feImage href='#b'/></filter></svg>", "f").unwrap().images(), ["a.png", "#b"]);
    }

    #[test]
    fn names_are_read_without_case_and_a_missing_filter_is_none() {
        // (as an HTML parser gives them: all lower case)
        let src = "<svg><filter id='f'><fegaussianblur stddeviation='3'></fegaussianblur></filter><g id='g'/></svg>";
        let g = FilterDef::parse(src, "f").unwrap().resolve([0.0, 0.0, 10.0, 10.0], [100.0, 100.0], 0);
        assert_eq!(g.prims[0].kind, Kind::Blur { input: Input::Source, sigma: [3.0, 3.0] });
        assert!(FilterDef::parse(src, "nope").is_none());
        assert!(FilterDef::parse(src, "g").is_none());
        assert!(FilterDef::parse("<svg", "f").is_none());
    }

    #[test]
    fn an_fe_image_of_an_element() {
        let src = r##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"><g fill="#ff0000" stroke-width="2" transform="scale(3)"><circle id="dot" cx="5" cy="5" r="4"/></g>
            <filter id="f" x="0" y="0" width="1" height="1"><feImage href="#dot"/><feImage href="#dot" x="10" y="20"/></filter></svg>"##;
        // the element in its user space: the box's corner, moved by x and y when they are given
        let g = FilterDef::parse(src, "f").unwrap().resolve([5.0, 6.0, 100.0, 50.0], [800.0, 600.0], 0xff00_0000);
        assert!(matches!(g.prims[0].kind, Kind::Image { at: [5.0, 6.0], .. }), "{:?}", g.prims[0].kind);
        assert!(matches!(g.prims[1].kind, Kind::Image { at: [15.0, 26.0], .. }), "{:?}", g.prims[1].kind);
        // a document that draws only the element, with what it inherits (not the transform)
        let doc = image_element(src, "dot").unwrap();
        assert!(doc.contains(r##"<g style="fill:#ff0000;stroke-width:2;"><use href="#dot"/></g>"##), "{doc}");
        let items = crate::parse(&doc).unwrap().flat_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].fill, Some(crate::Paint::Color(0xffff_0000)));
        assert_eq!(items[0].transform, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert!(image_element(src, "nope").is_none());
        assert!(image_element(src, "f").is_none());
    }
}
