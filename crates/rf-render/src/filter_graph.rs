//! SVG filter graphs (`filter: url(#id)`, `backdrop-filter: url(#id)`): a
//! graph of primitives as one step of a filter ([`GraphOp`],
//! `FilterOp::Graph`).
//!
//! # From a graph to passes
//!
//! [`compile`] turns a graph into a [`Plan`] for one picture: a list of
//! [`Step`]s, each one pass that writes a rectangle of a new picture as
//! large as the source. The numbers of a step are in the picture's
//! pixels, so the plan is made once for a filter, a size and a density.
//! [`run`] does the steps on the CPU: it is the definition. The GPU
//! builder (`gpu/graph.rs`) draws the same steps with the shader
//! `shaders/ui.frag` (`FILTERS`), so the two pictures can be compared.
//!
//! - A step reads up to two pictures ([`Read`]): the source or the
//!   results of earlier steps. A read can move the picture by whole
//!   pixels and change its colour space. Outside the rectangle of the
//!   picture it reads, a read gives transparent black (or the nearest
//!   pixel, for the source of a backdrop filter). The source counts
//!   inside the filter region.
//! - Colour spaces: a primitive works on linear colour unless it has
//!   `color-interpolation-filters: sRGB`. Each result knows its space;
//!   a read converts when the reader wants the other one. The last
//!   result is converted to sRGB.
//! - Lengths follow the scale: a standard deviation of 4 px is 8 pixels
//!   at two pixels per px. The kernels of `feConvolveMatrix` and of the
//!   lighting primitives are in device pixels, as in browsers; the
//!   height of the lighting surface follows the scale, so a light looks
//!   the same at every density.
//! - A step that reads nothing of the source (`feTurbulence`, `feImage`,
//!   `feFlood` and what is made from them) is `fixed`: a renderer keeps
//!   its picture from frame to frame.
//!
//! A backdrop filter draws its result over what is behind the box, so a
//! result with holes shows the backdrop there, as browsers do.

use crate::DisplayList;
use crate::effect::BlendMode;
use crate::effect_cpu::{self, Edge, MIN_BLUR, Pixels, blur_levels, blur_reach};
pub use rf_svg::graph::{Blend, Channel, CompositeOp, EdgeMode, FilterDef, FilterGraph, Input, Kind, Light, Primitive, Transfer};
use std::sync::Arc;

/// An SVG filter graph as a step of a filter.
///
/// The coordinates of the graph are px from the top left corner of the
/// layer's bounds (`Layer::bounds`), or of the box of a backdrop
/// (`Cmd::Backdrop::rect`). So a layer that moves keeps its graph.
#[derive(Clone, Debug)]
pub struct GraphOp {
    /// A number for the graph and its pictures: two graphs with the same
    /// id are the same. Renderers keep their work under it.
    pub id: u64,
    pub graph: FilterGraph,
    /// The pictures of the `feImage` primitives: (the index of the
    /// primitive, a drawing in the graph's coordinates, cut to the
    /// primitive's rectangle). A primitive without one is transparent.
    pub images: Vec<(u32, Arc<DisplayList>)>,
}

impl PartialEq for GraphOp {
    fn eq(&self, other: &GraphOp) -> bool {
        std::ptr::eq(self, other) || (self.id == other.id && self.graph == other.graph && self.images.len() == other.images.len() && self.images.iter().zip(&other.images).all(|(a, b)| a.0 == b.0 && (Arc::ptr_eq(&a.1, &b.1) || a.1 == b.1)))
    }
}

impl GraphOp {
    /// The picture of the `feImage` primitive `index`.
    pub fn image(&self, index: u32) -> Option<&Arc<DisplayList>> {
        self.images.iter().find(|(i, _)| *i == index).map(|(_, list)| list)
    }
}

/// Most pixels a morphology radius has.
pub const MAX_MORPH: i32 = 64;
/// Most cells the kernel of `feConvolveMatrix` has.
pub const MAX_KERNEL: usize = 64;
/// Most values a table of `feComponentTransfer` has: a longer one is
/// read at this many places.
pub const MAX_TABLE: usize = 28;
/// Most octaves of `feTurbulence`.
pub const MAX_OCTAVES: u32 = 10;

/// How many device pixels past its input a graph can reach, at `scale`
/// pixels per px: a picture that is cut needs this much around the cut.
pub fn reach(graph: &FilterGraph, scale: f32) -> u32 {
    let px = |v: f32| (v.abs() * scale).ceil().min(1.0e6) as u32;
    graph
        .prims
        .iter()
        .map(|p| match &p.kind {
            Kind::Blur { sigma, .. } => blur_reach(sigma[0].max(sigma[1]) * scale),
            Kind::Offset { dx, dy, .. } => px(*dx).max(px(*dy)),
            Kind::DropShadow { dx, dy, sigma, .. } => blur_reach(sigma[0].max(sigma[1]) * scale).saturating_add(px(*dx).max(px(*dy))),
            Kind::DisplacementMap { scale: k, .. } => px(*k * 0.5) + 1,
            Kind::Morphology { radius, .. } => px(radius[0]).max(px(radius[1])),
            Kind::ConvolveMatrix { order, .. } => order[0].max(order[1]),
            Kind::Lighting { .. } => 1,
            // (a tile repeats what is anywhere in the picture)
            Kind::Tile { .. } => 1 << 20,
            _ => 0,
        })
        .fold(0, u32::saturating_add)
}

/// The most halvings a blur of the graph does (`effect_cpu::filter_levels`).
pub fn levels(graph: &FilterGraph, scale: f32) -> u32 {
    graph
        .prims
        .iter()
        .map(|p| match &p.kind {
            Kind::Blur { sigma, .. } | Kind::DropShadow { sigma, .. } => blur_levels(sigma[0].max(sigma[1]) * scale),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

/// Where a graph is in a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Pixels per px.
    pub scale: f32,
    /// The pixel of the picture where the graph's point (0, 0) is.
    pub origin: [f32; 2],
    /// The picture's size in pixels.
    pub size: [u32; 2],
    /// A backdrop filter: the source repeats its edge, `BackgroundImage`
    /// is the source, and the result is drawn over the source.
    pub backdrop: bool,
}

/// The picture a step reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref {
    Source,
    /// The result of the step with this index.
    Step(u32),
}

/// What a read does with the colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convert {
    None,
    ToLinear,
    ToSrgb,
}

/// One input of a step: the reader's pixel `p` reads the pixel
/// `p - shift` of `from`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Read {
    pub from: Ref,
    pub convert: Convert,
    /// The pixels of `from` that count (x0, y0, x1, y1).
    pub rect: [i32; 4],
    pub shift: [i32; 2],
    /// Outside `rect`: the nearest pixel inside (else transparent).
    pub clamp: bool,
}

/// A light of a lighting step, in the picture's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightAt {
    /// The direction to the light, one long.
    Distant([f32; 3]),
    Point([f32; 3]),
    /// The position, the direction it points in (one long), the exponent
    /// and the cosine of the cone's angle (-2: no cone).
    Spot { at: [f32; 3], dir: [f32; 3], exponent: f32, cone: f32 },
}

/// What a step does. Colours are premultiplied r g b a, 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// The first input as it is read.
    Copy,
    /// The first input, repeated from the rectangle `from`.
    Tile { from: [i32; 4] },
    Flood { color: [f32; 4] },
    /// A 4 x 5 matrix on the straight colour.
    Matrix { m: [f32; 20] },
    Transfer { funcs: Box<[Transfer; 4]> },
    /// The first input with the second: 0 over, 1 in, 2 out, 3 atop,
    /// 4 xor, 5 lighter, 6 arithmetic with `k`.
    Composite { op: u32, k: [f32; 4] },
    /// The first input blended onto the second.
    Blend { mode: BlendMode },
    /// The first input, read where the second (the map) says: moved by
    /// `scale * (channel - 0.5)` pixels. `x`, `y`: 0 r, 1 g, 2 b, 3 a.
    Displace { scale: f32, x: u32, y: u32 },
    /// Noise. `origin`: the pixel where the noise's point (0, 0) is.
    /// `freq`: the base frequencies per pixel. `stitch`: the wrap values
    /// of the first octave (wrap x, wrap y, width, height).
    Turbulence { origin: [f32; 2], freq: [f32; 2], octaves: u32, seed: i32, fractal: bool, stitch: Option<[f32; 4]> },
    /// The smallest (or with `dilate` the largest) of each channel over
    /// `radius` pixels to each side, across or `down`.
    Morph { dilate: bool, radius: i32, down: bool },
    Convolve { order: [u32; 2], kernel: Vec<f32>, divisor: f32, bias: f32, target: [u32; 2], edge: EdgeMode, preserve_alpha: bool },
    /// Light on the surface the first input's alpha makes. `surface`: the
    /// surface scale in pixels. `color`: straight r g b.
    Light { specular: bool, surface: f32, constant: f32, exponent: f32, color: [f32; 3], light: LightAt },
    /// A Gaussian blur of the first input: the standard deviations across
    /// and down in pixels. The result is not cut to `Step::rect`: readers
    /// cut it.
    Blur { sigma: [f32; 2] },
    /// The drawing of the `feImage` primitive `index` (`GraphOp::image`).
    Image { index: u32 },
}

/// One pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub op: Op,
    pub a: Option<Read>,
    pub b: Option<Read>,
    /// The pixels it writes (x0, y0, x1, y1), inside the picture. The
    /// other pixels of its picture are transparent.
    pub rect: [i32; 4],
    /// It reads nothing of the source: its picture is the same in every frame.
    pub fixed: bool,
}

impl Step {
    pub fn reads(&self) -> impl Iterator<Item = &Read> {
        self.a.iter().chain(self.b.iter())
    }
}

/// The passes of a graph for one picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// The step whose picture is the result. `None`: transparent.
    pub result: Option<u32>,
    pub size: [u32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Space {
    Srgb,
    Linear,
    /// Black or transparent only: the same in both spaces.
    Any,
}

fn space(linear: bool) -> Space {
    if linear { Space::Linear } else { Space::Srgb }
}

/// sRGB to linear, one channel.
pub fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Linear to sRGB, one channel.
pub fn to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

struct Compiler<'a> {
    graph: &'a FilterGraph,
    op: &'a GraphOp,
    place: Place,
    whole: [i32; 4],
    steps: Vec<Step>,
    spaces: Vec<Space>,
    /// For each primitive: its last step.
    outs: Vec<u32>,
    source_alpha: Option<u32>,
    empty: Option<u32>,
}

impl Compiler<'_> {
    /// A rectangle of the graph in whole pixels of the picture.
    fn px_rect(&self, r: [f32; 4]) -> [i32; 4] {
        let (s, o) = (self.place.scale, self.place.origin);
        let v = [r[0] * s + o[0], r[1] * s + o[1], (r[0] + r[2]) * s + o[0], (r[1] + r[3]) * s + o[1]].map(|v| v.round().clamp(-1.0e6, 1.0e6) as i32);
        [v[0].max(0), v[1].max(0), v[2].min(self.whole[2]), v[3].min(self.whole[3])]
    }

    fn fixed(&self, r: &Option<Read>) -> bool {
        match r {
            None => true,
            Some(Read { from: Ref::Source, .. }) => false,
            Some(Read { from: Ref::Step(i), .. }) => self.steps[*i as usize].fixed,
        }
    }

    fn push(&mut self, op: Op, a: Option<Read>, b: Option<Read>, rect: [i32; 4], space: Space) -> u32 {
        let fixed = self.fixed(&a) && self.fixed(&b);
        let rect = if rect[0] < rect[2] && rect[1] < rect[3] { rect } else { [0; 4] };
        self.steps.push(Step { op, a, b, rect, fixed });
        self.spaces.push(space);
        self.steps.len() as u32 - 1
    }

    /// A transparent picture.
    fn nothing(&mut self) -> u32 {
        if let Some(i) = self.empty {
            return i;
        }
        let i = self.push(Op::Flood { color: [0.0; 4] }, None, None, [0; 4], Space::Any);
        self.empty = Some(i);
        i
    }

    fn rect_of(&self, r: Ref) -> [i32; 4] {
        match r {
            // (the source counts inside the filter region; behind a
            // backdrop's box there is no more of it than the picture)
            Ref::Source if self.place.backdrop => self.whole,
            Ref::Source => self.px_rect(self.graph.region),
            Ref::Step(i) => self.steps[i as usize].rect,
        }
    }

    /// A read of `r` may repeat its edge: the source of a backdrop
    /// filter, a whole copy of it (in the other colour space) and a blur
    /// of these.
    fn clamps(&self, r: Ref) -> bool {
        match r {
            Ref::Source => self.place.backdrop,
            Ref::Step(i) => {
                let s = &self.steps[i as usize];
                // (a blur of it too: its small picture is read like the source)
                matches!(s.op, Op::Copy | Op::Blur { .. }) && s.rect == self.whole && s.a.is_some_and(|a| a.shift == [0; 2] && self.clamps(a.from))
            }
        }
    }

    /// The pixels of a step's picture outside `rect` are transparent, and
    /// it has the full size.
    fn exact_step(&self, r: Ref) -> bool {
        match r {
            Ref::Source => self.rect_of(r) == self.whole,
            Ref::Step(i) => !matches!(self.steps[i as usize].op, Op::Blur { .. } | Op::Image { .. }),
        }
    }

    fn input(&mut self, i: Input) -> (Ref, Space) {
        match i {
            Input::Source => (Ref::Source, Space::Srgb),
            Input::Background if self.place.backdrop => (Ref::Source, Space::Srgb),
            Input::SourceAlpha | Input::BackgroundAlpha if i == Input::SourceAlpha || self.place.backdrop => {
                let step = match self.source_alpha {
                    Some(s) => s,
                    None => {
                        let mut m = [0.0; 20];
                        m[18] = 1.0;
                        let read = self.plain(Ref::Source);
                        let s = self.push(Op::Matrix { m }, Some(read), None, read.rect, Space::Any);
                        self.source_alpha = Some(s);
                        s
                    }
                };
                (Ref::Step(step), Space::Any)
            }
            Input::Result(n) => match self.outs.get(n as usize) {
                Some(&s) => (Ref::Step(s), self.spaces[s as usize]),
                None => (Ref::Step(self.nothing()), Space::Any),
            },
            _ => (Ref::Step(self.nothing()), Space::Any),
        }
    }

    fn plain(&self, from: Ref) -> Read {
        Read { from, convert: Convert::None, rect: self.rect_of(from), shift: [0; 2], clamp: self.clamps(from) }
    }

    /// A read of `(from, space)` that gives colour in the space `want`
    /// (`None`: as it is).
    fn read(&self, (from, space): (Ref, Space), want: Option<bool>) -> Read {
        let convert = match (space, want) {
            (Space::Srgb, Some(true)) => Convert::ToLinear,
            (Space::Linear, Some(false)) => Convert::ToSrgb,
            _ => Convert::None,
        };
        Read { convert, ..self.plain(from) }
    }

    /// A read for a step that looks at pixels around its own (a blur, a
    /// kernel): the picture must hold the colour as it is wanted, at the
    /// full size, with nothing outside its rectangle. A copy is made
    /// when it does not.
    fn exact(&mut self, input: (Ref, Space), want: Option<bool>) -> Read {
        let read = self.read(input, want);
        if read.convert == Convert::None && self.exact_step(input.0) {
            return read;
        }
        let space = match (input.1, want) {
            (Space::Any, _) | (_, None) => input.1,
            (_, Some(linear)) => space(linear),
        };
        let copy = self.push(Op::Copy, Some(read), None, read.rect, space);
        self.plain(Ref::Step(copy))
    }

    /// A colour of the filter (flood, light) in a primitive's space.
    fn colour(&self, c: [f32; 3], linear: bool) -> [f32; 3] {
        if linear { c.map(to_linear) } else { c }
    }

    fn primitive(&mut self, index: usize) -> u32 {
        let graph = self.graph;
        let p = &graph.prims[index];
        let (s, o) = (self.place.scale, self.place.origin);
        let rect = self.px_rect(p.rect);
        let want = Some(p.linear);
        let mine = space(p.linear);
        let shift_of = |dx: f32, dy: f32| [(dx * s).round().clamp(-1.0e6, 1.0e6) as i32, (dy * s).round().clamp(-1.0e6, 1.0e6) as i32];
        match &p.kind {
            Kind::Blur { input, sigma } => {
                let input = self.input(*input);
                let sigma = sigma.map(|v| v * s);
                if sigma[0] < MIN_BLUR && sigma[1] < MIN_BLUR {
                    let read = self.read(input, None);
                    return self.push(Op::Copy, Some(read), None, rect, input.1);
                }
                let read = self.exact(input, want);
                let out = if input.1 == Space::Any { Space::Any } else { mine };
                self.push(Op::Blur { sigma }, Some(read), None, rect, out)
            }
            Kind::Offset { input, dx, dy } => {
                let input = self.input(*input);
                let read = Read { shift: shift_of(*dx, *dy), ..self.read(input, None) };
                self.push(Op::Copy, Some(read), None, rect, input.1)
            }
            Kind::Flood { color } => {
                let c = self.colour([color[0], color[1], color[2]], p.linear);
                let a = color[3].clamp(0.0, 1.0);
                self.push(Op::Flood { color: [c[0] * a, c[1] * a, c[2] * a, a] }, None, None, rect, if a > 0.0 { mine } else { Space::Any })
            }
            Kind::ColorMatrix { input, matrix } => {
                let input = self.input(*input);
                let read = self.read(input, want);
                self.push(Op::Matrix { m: *matrix }, Some(read), None, rect, mine)
            }
            Kind::ComponentTransfer { input, funcs } => {
                let input = self.input(*input);
                let read = self.read(input, want);
                self.push(Op::Transfer { funcs: Box::new((**funcs).clone().map(short_table)) }, Some(read), None, rect, mine)
            }
            Kind::Composite { input, input2, op } => {
                let (a, b) = (self.input(*input), self.input(*input2));
                let (op, k) = match op {
                    CompositeOp::Over => (0, [0.0; 4]),
                    CompositeOp::In => (1, [0.0; 4]),
                    CompositeOp::Out => (2, [0.0; 4]),
                    CompositeOp::Atop => (3, [0.0; 4]),
                    CompositeOp::Xor => (4, [0.0; 4]),
                    CompositeOp::Lighter => (5, [0.0; 4]),
                    CompositeOp::Arithmetic(k) => (6, *k),
                };
                let out = if a.1 == Space::Any && b.1 == Space::Any && op != 6 { Space::Any } else { mine };
                let (a, b) = (self.read(a, want), self.read(b, want));
                self.push(Op::Composite { op, k }, Some(a), Some(b), rect, out)
            }
            Kind::Blend { input, input2, mode } => {
                let (a, b) = (self.input(*input), self.input(*input2));
                let (a, b) = (self.read(a, want), self.read(b, want));
                self.push(Op::Blend { mode: blend_mode(*mode) }, Some(a), Some(b), rect, mine)
            }
            Kind::Merge { inputs } => match inputs.as_slice() {
                [] => self.nothing(),
                [one] => {
                    let input = self.input(*one);
                    let read = self.read(input, None);
                    self.push(Op::Copy, Some(read), None, rect, input.1)
                }
                [first, rest @ ..] => {
                    let mut below = self.input(*first);
                    let mut last = 0;
                    for i in rest {
                        let top = self.input(*i);
                        let (a, b) = (self.read(top, want), self.read(below, want));
                        last = self.push(Op::Composite { op: 0, k: [0.0; 4] }, Some(a), Some(b), rect, mine);
                        below = (Ref::Step(last), mine);
                    }
                    last
                }
            },
            Kind::Image { .. } => match self.op.image(index as u32) {
                Some(_) => self.push(Op::Image { index: index as u32 }, None, None, rect, Space::Srgb),
                None => self.nothing(),
            },
            Kind::Turbulence { base, octaves, seed, stitch, fractal } => {
                // (the noise is made in px: its point is the pixel less the origin, over the scale)
                let mut freq = *base;
                let stitch = stitch.then(|| {
                    // the frequencies that fit the tile a whole number of times
                    let tile = [p.rect[0] - graph.user[0], p.rect[1] - graph.user[1], p.rect[2], p.rect[3]];
                    for (f, size) in freq.iter_mut().zip([tile[2], tile[3]]) {
                        if *f != 0.0 && size > 0.0 {
                            let lo = (size * *f).floor() / size;
                            let hi = (size * *f).ceil() / size;
                            *f = if lo > 0.0 && *f / lo < hi / *f { lo } else { hi };
                        }
                    }
                    let (w, h) = ((tile[2] * freq[0] + 0.5).floor(), (tile[3] * freq[1] + 0.5).floor());
                    [tile[0] * freq[0] + PERLIN_N + w, tile[1] * freq[1] + PERLIN_N + h, w, h]
                });
                let seed = seed.round().clamp(-2.0e9, 2.0e9) as i32;
                // (the noise's point (0, 0) is where the user space starts)
                let origin = [o[0] + graph.user[0] * s, o[1] + graph.user[1] * s];
                self.push(Op::Turbulence { origin, freq: [freq[0] / s, freq[1] / s], octaves: (*octaves).min(MAX_OCTAVES), seed, fractal: *fractal, stitch }, None, None, rect, mine)
            }
            Kind::DisplacementMap { input, map, scale, x, y } => {
                let (a, b) = (self.input(*input), self.input(*map));
                let out = a.1;
                let (a, b) = (self.read(a, None), self.read(b, want));
                let channel = |c: &Channel| *c as u32;
                self.push(Op::Displace { scale: scale * s, x: channel(x), y: channel(y) }, Some(a), Some(b), rect, out)
            }
            Kind::Morphology { input, dilate, radius } => {
                let input = self.input(*input);
                let r = radius.map(|v| if v.is_finite() { (v * s).floor().clamp(-1.0, MAX_MORPH as f32) as i32 } else { 0 });
                if r[0] < 0 || r[1] < 0 || (r[0] == 0 && r[1] == 0) {
                    let read = self.read(input, None);
                    return self.push(Op::Copy, Some(read), None, rect, input.1);
                }
                let mut read = self.exact(input, None);
                if r[0] > 0 && r[1] > 0 {
                    // across first, for the rows the pass down reads
                    let tall = [rect[0], (rect[1] - r[1]).max(0), rect[2], (rect[3] + r[1]).min(self.whole[3])];
                    let across = self.push(Op::Morph { dilate: *dilate, radius: r[0], down: false }, Some(read), None, tall, input.1);
                    read = self.plain(Ref::Step(across));
                }
                let (radius, down) = if r[1] > 0 { (r[1], true) } else { (r[0], false) };
                self.push(Op::Morph { dilate: *dilate, radius, down }, Some(read), None, rect, input.1)
            }
            Kind::ConvolveMatrix { input, order, kernel, divisor, bias, target, edge, preserve_alpha } => {
                let input = self.input(*input);
                let cells = order[0] as usize * order[1] as usize;
                if cells == 0 || cells > MAX_KERNEL || kernel.len() != cells || target[0] >= order[0] || target[1] >= order[1] {
                    let read = self.read(input, None);
                    return self.push(Op::Copy, Some(read), None, rect, input.1);
                }
                let read = self.exact(input, want);
                self.push(Op::Convolve { order: *order, kernel: kernel.clone(), divisor: *divisor, bias: *bias, target: *target, edge: *edge, preserve_alpha: *preserve_alpha }, Some(read), None, rect, mine)
            }
            Kind::Lighting { input, specular, surface_scale, constant, exponent, color, light } => {
                let input = self.input(*input);
                let read = self.exact(input, None);
                let at = |p: &[f32; 3]| [p[0] * s + o[0], p[1] * s + o[1], p[2] * s];
                let light = match light {
                    Light::Distant { azimuth, elevation } => {
                        let (az, el) = (azimuth.to_radians(), elevation.to_radians());
                        LightAt::Distant([az.cos() * el.cos(), az.sin() * el.cos(), el.sin()])
                    }
                    Light::Point { at: p } => LightAt::Point(at(p)),
                    Light::Spot { at: p, to, exponent, cone } => {
                        let (from, to) = (at(p), at(to));
                        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
                        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                        LightAt::Spot { at: from, dir: d.map(|v| v / len), exponent: *exponent, cone: cone.map_or(-2.0, |c| c.abs().to_radians().cos()) }
                    }
                };
                let color = self.colour(*color, p.linear);
                self.push(Op::Light { specular: *specular, surface: surface_scale * s, constant: *constant, exponent: *exponent, color, light }, Some(read), None, rect, mine)
            }
            Kind::DropShadow { input, dx, dy, sigma, color } => {
                let input = self.input(*input);
                // the input's alpha in the shadow's colour
                let c = self.colour([color[0], color[1], color[2]], p.linear);
                let mut m = [0.0; 20];
                (m[4], m[9], m[14], m[18]) = (c[0], c[1], c[2], color[3]);
                let read = self.read(input, None);
                let mut shadow = self.push(Op::Matrix { m }, Some(read), None, read.rect, mine);
                let sigma = sigma.map(|v| v * s);
                if sigma[0] >= MIN_BLUR || sigma[1] >= MIN_BLUR {
                    let read = self.plain(Ref::Step(shadow));
                    shadow = self.push(Op::Blur { sigma }, Some(read), None, self.whole, mine);
                }
                let under = Read { shift: shift_of(*dx, *dy), ..self.plain(Ref::Step(shadow)) };
                let over = self.read(input, want);
                self.push(Op::Composite { op: 0, k: [0.0; 4] }, Some(over), Some(under), rect, mine)
            }
            Kind::Tile { input } => {
                let from = match input {
                    Input::Result(n) if (*n as usize) < index => self.px_rect(graph.prims[*n as usize].rect),
                    _ => self.px_rect(graph.region),
                };
                let input = self.input(*input);
                if from[0] >= from[2] || from[1] >= from[3] {
                    return self.nothing();
                }
                let read = self.exact(input, None);
                self.push(Op::Tile { from }, Some(read), None, rect, input.1)
            }
        }
    }

    /// A step's picture covers every pixel the source covers.
    fn covers(&self, step: u32) -> bool {
        let s = &self.steps[step as usize];
        let from_source = |r: &Option<Read>| match r {
            Some(Read { from: Ref::Source, shift: [0, 0], .. }) => true,
            Some(Read { from: Ref::Step(i), shift: [0, 0], .. }) => self.covers(*i),
            _ => false,
        };
        s.rect == self.whole
            && match &s.op {
                Op::Copy | Op::Blur { .. } => from_source(&s.a),
                Op::Displace { .. } => s.a.is_some_and(|a| a.from == Ref::Source && a.clamp),
                Op::Matrix { m } => m[15..20] == [0.0, 0.0, 0.0, 1.0, 0.0] && from_source(&s.a),
                _ => false,
            }
    }
}

/// A table of `feComponentTransfer` with at most [`MAX_TABLE`] values.
fn short_table(t: Transfer) -> Transfer {
    let resample = |v: &[f32], smooth: bool| -> Vec<f32> {
        (0..MAX_TABLE)
            .map(|i| {
                if smooth {
                    let pos = i as f32 / (MAX_TABLE - 1) as f32 * (v.len() - 1) as f32;
                    let k = (pos.floor() as usize).min(v.len() - 2);
                    v[k] + (v[k + 1] - v[k]) * (pos - k as f32)
                } else {
                    v[((i as f32 + 0.5) / MAX_TABLE as f32 * v.len() as f32) as usize]
                }
            })
            .collect()
    };
    match t {
        Transfer::Table(v) if v.len() == 1 => Transfer::Linear { slope: 0.0, intercept: v[0] },
        Transfer::Table(v) if v.len() > MAX_TABLE => Transfer::Table(resample(&v, true)),
        Transfer::Discrete(v) if v.len() > MAX_TABLE => Transfer::Discrete(resample(&v, false)),
        other => other,
    }
}

fn blend_mode(b: Blend) -> BlendMode {
    match b {
        Blend::Normal => BlendMode::Normal,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::Overlay => BlendMode::Overlay,
        Blend::Darken => BlendMode::Darken,
        Blend::Lighten => BlendMode::Lighten,
        Blend::ColorDodge => BlendMode::ColorDodge,
        Blend::ColorBurn => BlendMode::ColorBurn,
        Blend::HardLight => BlendMode::HardLight,
        Blend::SoftLight => BlendMode::SoftLight,
        Blend::Difference => BlendMode::Difference,
        Blend::Exclusion => BlendMode::Exclusion,
        Blend::Hue => BlendMode::Hue,
        Blend::Saturation => BlendMode::Saturation,
        Blend::Color => BlendMode::Color,
        Blend::Luminosity => BlendMode::Luminosity,
    }
}

/// The passes of `op` for a picture (see the module text). Steps that the
/// result does not need are left out.
pub fn compile(op: &GraphOp, place: Place) -> Plan {
    let whole = [0, 0, place.size[0] as i32, place.size[1] as i32];
    let mut c = Compiler { graph: &op.graph, op, place, whole, steps: Vec::new(), spaces: Vec::new(), outs: Vec::new(), source_alpha: None, empty: None };
    for index in 0..op.graph.prims.len() {
        let out = c.primitive(index);
        c.outs.push(out);
    }
    let mut result = c.outs.last().copied();
    if let Some(last) = result {
        let from = (Ref::Step(last), c.spaces[last as usize]);
        if place.backdrop && !c.covers(last) {
            // over what is behind the box
            let (a, b) = (c.read(from, Some(false)), c.plain(Ref::Source));
            result = Some(c.push(Op::Composite { op: 0, k: [0.0; 4] }, Some(a), Some(b), whole, Space::Srgb));
        } else if from.1 == Space::Linear || !c.exact_step(from.0) {
            let read = c.read(from, Some(false));
            result = Some(c.push(Op::Copy, Some(read), None, read.rect, Space::Srgb));
        }
    }
    // leave out what the result does not read
    let mut needed = vec![false; c.steps.len()];
    if let Some(r) = result {
        needed[r as usize] = true;
    }
    for i in (0..c.steps.len()).rev() {
        if needed[i] {
            for read in c.steps[i].reads() {
                if let Ref::Step(n) = read.from {
                    needed[n as usize] = true;
                }
            }
        }
    }
    let mut renumber = vec![0u32; c.steps.len()];
    let mut steps = Vec::new();
    for (i, mut step) in c.steps.into_iter().enumerate() {
        if !needed[i] {
            continue;
        }
        for read in step.a.iter_mut().chain(step.b.iter_mut()) {
            if let Ref::Step(n) = &mut read.from {
                *n = renumber[*n as usize];
            }
        }
        renumber[i] = steps.len() as u32;
        steps.push(step);
    }
    Plan { steps, result: result.map(|r| renumber[r as usize]), size: place.size }
}

// ---- turbulence -----------------------------------------------------------------

/// The number the noise adds to a coordinate so it is positive.
pub const PERLIN_N: f32 = 4096.0;

/// The tables of the noise for a seed (the reference code of SVG 1.1):
/// the lattice (256 numbers 0 to 255) and, for each colour channel, 256
/// gradients one long.
pub struct Lattice {
    pub selector: [u8; 256],
    pub gradient: [[[f32; 2]; 256]; 4],
}

impl Lattice {
    pub fn new(seed: i32) -> Lattice {
        const M: i64 = 2_147_483_647;
        const A: i64 = 16807;
        const Q: i64 = 127_773;
        const R: i64 = 2836;
        let mut seed = seed as i64;
        if seed <= 0 {
            seed = -(seed % (M - 1)) + 1;
        }
        if seed > M - 1 {
            seed = M - 1;
        }
        let mut random = || {
            let mut result = A * (seed % Q) - R * (seed / Q);
            if result <= 0 {
                result += M;
            }
            seed = result;
            result
        };
        let mut selector = [0u8; 256];
        let mut gradient = [[[0.0f32; 2]; 256]; 4];
        for channel in &mut gradient {
            for g in channel.iter_mut() {
                let x = ((random() % 512) - 256) as f32 / 256.0;
                let y = ((random() % 512) - 256) as f32 / 256.0;
                let len = (x * x + y * y).sqrt();
                *g = if len > 0.0 { [x / len, y / len] } else { [0.0, 0.0] };
            }
        }
        for (i, s) in selector.iter_mut().enumerate() {
            *s = i as u8;
        }
        for i in (1..256).rev() {
            let j = (random() % 256) as usize;
            selector.swap(i, j);
        }
        Lattice { selector, gradient }
    }

    /// The noise of the four channels at `v` (one octave). `stitch`: wrap
    /// x, wrap y, width, height.
    fn noise(&self, v: [f32; 2], stitch: Option<[f32; 4]>) -> [f32; 4] {
        let t = [v[0] + PERLIN_N, v[1] + PERLIN_N];
        let fl = [t[0].floor(), t[1].floor()];
        let mut b0 = [fl[0] as i32, fl[1] as i32];
        let mut b1 = [b0[0] + 1, b0[1] + 1];
        let r0 = [t[0] - fl[0], t[1] - fl[1]];
        let r1 = [r0[0] - 1.0, r0[1] - 1.0];
        if let Some(st) = stitch {
            for axis in 0..2 {
                let (wrap, size) = (st[axis] as i32, st[axis + 2] as i32);
                if b0[axis] >= wrap {
                    b0[axis] -= size;
                }
                if b1[axis] >= wrap {
                    b1[axis] -= size;
                }
            }
        }
        let at = |v: i32| self.selector[(v & 255) as usize] as i32;
        let (i, j) = (at(b0[0]), at(b1[0]));
        let corners = [at(i + b0[1]), at(j + b0[1]), at(i + b1[1]), at(j + b1[1])];
        let curve = |t: f32| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (curve(r0[0]), curve(r0[1]));
        std::array::from_fn(|channel| {
            let g = |corner: usize, x: f32, y: f32| {
                let q = self.gradient[channel][corners[corner] as usize];
                x * q[0] + y * q[1]
            };
            let a = mix(g(0, r0[0], r0[1]), g(1, r1[0], r0[1]), sx);
            let b = mix(g(2, r0[0], r1[1]), g(3, r1[0], r1[1]), sx);
            mix(a, b, sy)
        })
    }

    /// The colour of the noise at `point` (already times the base
    /// frequencies): straight r g b a, 0 to 1.
    pub fn turbulence(&self, point: [f32; 2], octaves: u32, fractal: bool, mut stitch: Option<[f32; 4]>) -> [f32; 4] {
        let mut sum = [0.0f32; 4];
        let (mut v, mut ratio) = (point, 1.0f32);
        for _ in 0..octaves {
            let n = self.noise(v, stitch);
            for (s, n) in sum.iter_mut().zip(n) {
                *s += if fractal { n } else { n.abs() } / ratio;
            }
            v = [v[0] * 2.0, v[1] * 2.0];
            ratio *= 2.0;
            if let Some(st) = &mut stitch {
                *st = [2.0 * st[0] - PERLIN_N, 2.0 * st[1] - PERLIN_N, st[2] * 2.0, st[3] * 2.0];
            }
        }
        sum.map(|s| if fractal { (s + 1.0) * 0.5 } else { s }.clamp(0.0, 1.0))
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---- the steps on the CPU ---------------------------------------------------------

type Rgba = [f32; 4];

/// A pixel as premultiplied r g b a, 0 to 1.
fn load(p: u32) -> Rgba {
    [((p >> 16) & 0xFF) as f32 / 255.0, ((p >> 8) & 0xFF) as f32 / 255.0, (p & 0xFF) as f32 / 255.0, (p >> 24) as f32 / 255.0]
}

fn store(c: Rgba) -> u32 {
    let q = |v: f32| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    (q(c[3]) << 24) | (q(c[0]) << 16) | (q(c[1]) << 8) | q(c[2])
}

fn straight(c: Rgba) -> Rgba {
    if c[3] > 0.0 { [(c[0] / c[3]).min(1.0), (c[1] / c[3]).min(1.0), (c[2] / c[3]).min(1.0), c[3]] } else { [0.0; 4] }
}

fn premultiplied(c: Rgba) -> Rgba {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

fn convert(c: Rgba, how: Convert) -> Rgba {
    if how == Convert::None || c[3] <= 0.0 {
        return c;
    }
    let s = straight(c);
    let f = if how == Convert::ToLinear { to_linear } else { to_srgb };
    premultiplied([f(s[0]), f(s[1]), f(s[2]), s[3]])
}

/// An input of a step on the CPU.
struct In<'a> {
    pic: &'a Pixels,
    read: Read,
}

impl In<'_> {
    /// The texel that the reader's pixel (x, y) reads, not converted.
    fn texel(&self, x: i32, y: i32, clamp: bool) -> Rgba {
        let r = self.read.rect;
        let (mut x, mut y) = (x - self.read.shift[0], y - self.read.shift[1]);
        if x < r[0] || y < r[1] || x >= r[2] || y >= r[3] {
            if !clamp || r[0] >= r[2] || r[1] >= r[3] {
                return [0.0; 4];
            }
            (x, y) = (x.clamp(r[0], r[2] - 1), y.clamp(r[1], r[3] - 1));
        }
        load(self.pic.data[(y as u32 * self.pic.width + x as u32) as usize])
    }

    /// The input at the point (x, y) of the reader (pixel centers are at
    /// .5), with bilinear filtering, converted.
    fn at(&self, x: f32, y: f32) -> Rgba {
        let r = self.read.rect.map(|v| v as f32);
        let (mut x, mut y) = (x - self.read.shift[0] as f32, y - self.read.shift[1] as f32);
        if self.read.clamp {
            (x, y) = (x.clamp(r[0] + 0.5, (r[2] - 0.5).max(r[0] + 0.5)), y.clamp(r[1] + 0.5, (r[3] - 0.5).max(r[1] + 0.5)));
        } else if x < r[0] || y < r[1] || x >= r[2] || y >= r[3] {
            return [0.0; 4];
        }
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (wx, wy) = (fx - x0, fy - y0);
        let (w, h) = (self.pic.width as i32, self.pic.height as i32);
        let texel = |x: i32, y: i32| {
            if self.read.clamp {
                load(self.pic.data[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize])
            } else if x < 0 || y < 0 || x >= w || y >= h {
                [0.0; 4]
            } else {
                load(self.pic.data[(y * w + x) as usize])
            }
        };
        let (x0, y0) = (x0 as i32, y0 as i32);
        let (a, b, c, d) = (texel(x0, y0), texel(x0 + 1, y0), texel(x0, y0 + 1), texel(x0 + 1, y0 + 1));
        convert(std::array::from_fn(|i| mix(mix(a[i], b[i], wx), mix(c[i], d[i], wx), wy)), self.read.convert)
    }
}

/// One function of a component transfer on a straight channel.
fn transfer(t: &Transfer, c: f32) -> f32 {
    match t {
        Transfer::Identity => c,
        Transfer::Table(v) => {
            let n = v.len() as f32;
            let pos = c * (n - 1.0);
            let k = pos.floor().min(n - 2.0).max(0.0);
            mix(v[k as usize], v[k as usize + 1], pos - k)
        }
        Transfer::Discrete(v) => v[(c * v.len() as f32).floor().min(v.len() as f32 - 1.0).max(0.0) as usize],
        Transfer::Linear { slope, intercept } => slope * c + intercept,
        Transfer::Gamma { amplitude, exponent, offset } => amplitude * c.powf(*exponent) + offset,
    }
}

fn matrix(m: &[f32; 20], c: Rgba) -> Rgba {
    let s = straight(c);
    premultiplied(std::array::from_fn(|row| (m[row * 5] * s[0] + m[row * 5 + 1] * s[1] + m[row * 5 + 2] * s[2] + m[row * 5 + 3] * s[3] + m[row * 5 + 4]).clamp(0.0, 1.0)))
}

fn composite(op: u32, k: &[f32; 4], a: Rgba, b: Rgba) -> Rgba {
    std::array::from_fn(|i| match op {
        0 => a[i] + b[i] * (1.0 - a[3]),
        1 => a[i] * b[3],
        2 => a[i] * (1.0 - b[3]),
        3 => a[i] * b[3] + b[i] * (1.0 - a[3]),
        4 => a[i] * (1.0 - b[3]) + b[i] * (1.0 - a[3]),
        5 => (a[i] + b[i]).min(1.0),
        _ => (k[0] * a[i] * b[i] + k[1] * a[i] + k[2] * b[i] + k[3]).clamp(0.0, 1.0),
    })
}

/// `src` blended onto `dst` (see `effect_cpu::blend`).
fn blend(mode: BlendMode, s: Rgba, d: Rgba) -> Rgba {
    let (cs, cb) = (straight(s), straight(d));
    let b = effect_cpu::blend_color(mode, [cb[0], cb[1], cb[2]], [cs[0], cs[1], cs[2]]);
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[i] = s[i] * (1.0 - d[3]) + d[i] * (1.0 - s[3]) + s[3] * d[3] * b[i];
    }
    out[3] = s[3] + d[3] - s[3] * d[3];
    out
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 { v.map(|c| c / len) } else { v }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The light on the pixel (x, y) of a lighting step.
#[allow(clippy::too_many_arguments)]
fn light_pixel(input: &In, x: i32, y: i32, specular: bool, surface: f32, constant: f32, exponent: f32, color: [f32; 3], light: &LightAt) -> Rgba {
    let a = |dx: i32, dy: i32| input.texel(x + dx, y + dy, true)[3];
    let nx = (a(1, -1) + 2.0 * a(1, 0) + a(1, 1)) - (a(-1, -1) + 2.0 * a(-1, 0) + a(-1, 1));
    let ny = (a(-1, 1) + 2.0 * a(0, 1) + a(1, 1)) - (a(-1, -1) + 2.0 * a(0, -1) + a(1, -1));
    let n = normalize([-surface * nx * 0.25, -surface * ny * 0.25, 1.0]);
    let here = [x as f32 + 0.5, y as f32 + 0.5, surface * a(0, 0)];
    let to_light = |at: &[f32; 3]| normalize([at[0] - here[0], at[1] - here[1], at[2] - here[2]]);
    let (l, color) = match light {
        LightAt::Distant(d) => (*d, color),
        LightAt::Point(at) => (to_light(at), color),
        LightAt::Spot { at, dir, exponent, cone } => {
            let l = to_light(at);
            let d = -dot(l, *dir);
            let k = if d <= 0.0 || d < *cone { 0.0 } else { d.powf(*exponent) };
            (l, color.map(|c| c * k))
        }
    };
    if specular {
        let h = normalize([l[0], l[1], l[2] + 1.0]);
        let k = constant * dot(n, h).max(0.0).powf(exponent);
        let c = color.map(|c| (c * k).clamp(0.0, 1.0));
        [c[0], c[1], c[2], c[0].max(c[1]).max(c[2])]
    } else {
        let k = constant * dot(n, l).max(0.0);
        let c = color.map(|c| (c * k).clamp(0.0, 1.0));
        [c[0], c[1], c[2], 1.0]
    }
}

/// Do the steps of `plan` on `source` (as large as the plan's picture)
/// and give the result. `image`: the picture of an `feImage` primitive,
/// drawn at the plan's size.
pub fn run(plan: &Plan, source: &Pixels, image: &mut dyn FnMut(u32) -> Option<Pixels>) -> Pixels {
    let (w, h) = (source.width, source.height);
    let mut done: Vec<Pixels> = Vec::with_capacity(plan.steps.len());
    for step in &plan.steps {
        let input = |r: &Option<Read>| {
            r.map(|read| In {
                pic: match read.from {
                    Ref::Source => source,
                    Ref::Step(i) => &done[i as usize],
                },
                read,
            })
        };
        let (a, b) = (input(&step.a), input(&step.b));
        let mut out = Pixels::new(w, h);
        let [x0, y0, x1, y1] = step.rect;
        let mut each = |f: &mut dyn FnMut(i32, i32) -> Rgba| {
            for y in y0..y1 {
                for x in x0..x1 {
                    out.data[(y as u32 * w + x as u32) as usize] = store(f(x, y));
                }
            }
        };
        let center = |x: i32, y: i32| (x as f32 + 0.5, y as f32 + 0.5);
        let first = |x: i32, y: i32| {
            let (px, py) = center(x, y);
            a.as_ref().map_or([0.0; 4], |a| a.at(px, py))
        };
        let second = |x: i32, y: i32| {
            let (px, py) = center(x, y);
            b.as_ref().map_or([0.0; 4], |b| b.at(px, py))
        };
        match &step.op {
            Op::Copy => each(&mut |x, y| first(x, y)),
            Op::Tile { from } => {
                let (tw, th) = (from[2] - from[0], from[3] - from[1]);
                each(&mut |x, y| first(from[0] + (x - from[0]).rem_euclid(tw), from[1] + (y - from[1]).rem_euclid(th)))
            }
            Op::Flood { color } => each(&mut |_, _| *color),
            Op::Matrix { m } => each(&mut |x, y| matrix(m, first(x, y))),
            Op::Transfer { funcs } => each(&mut |x, y| {
                let s = straight(first(x, y));
                premultiplied(std::array::from_fn(|i| transfer(&funcs[i], s[i]).clamp(0.0, 1.0)))
            }),
            Op::Composite { op, k } => each(&mut |x, y| {
                let c = composite(*op, k, first(x, y), second(x, y));
                // (a premultiplied colour is never above its alpha)
                if *op == 6 { [c[0].min(c[3]), c[1].min(c[3]), c[2].min(c[3]), c[3]] } else { c }
            }),
            Op::Blend { mode } => each(&mut |x, y| blend(*mode, first(x, y), second(x, y))),
            Op::Displace { scale, x: cx, y: cy } => each(&mut |x, y| {
                let m = straight(second(x, y));
                let (px, py) = center(x, y);
                a.as_ref().map_or([0.0; 4], |a| a.at(px + scale * (m[*cx as usize] - 0.5), py + scale * (m[*cy as usize] - 0.5)))
            }),
            Op::Turbulence { origin, freq, octaves, seed, fractal, stitch } => {
                let lattice = Lattice::new(*seed);
                each(&mut |x, y| {
                    let (px, py) = center(x, y);
                    premultiplied(lattice.turbulence([(px - origin[0]) * freq[0], (py - origin[1]) * freq[1]], *octaves, *fractal, *stitch))
                })
            }
            Op::Morph { dilate, radius, down } => {
                let Some(a) = &a else { unreachable!("the step has an input") };
                each(&mut |x, y| {
                    let mut v = if *dilate { [0.0f32; 4] } else { [1.0f32; 4] };
                    for i in -radius..=*radius {
                        let t = if *down { a.texel(x, y + i, false) } else { a.texel(x + i, y, false) };
                        v = std::array::from_fn(|c| if *dilate { v[c].max(t[c]) } else { v[c].min(t[c]) });
                    }
                    v
                })
            }
            Op::Convolve { order, kernel, divisor, bias, target, edge, preserve_alpha } => {
                let Some(a) = &a else { unreachable!("the step has an input") };
                let r = a.read.rect;
                let (rw, rh) = ((r[2] - r[0]).max(1), (r[3] - r[1]).max(1));
                each(&mut |x, y| {
                    let mut sum = [0.0f32; 4];
                    for j in 0..order[1] as i32 {
                        for i in 0..order[0] as i32 {
                            let (mut tx, mut ty) = (x + i - target[0] as i32, y + j - target[1] as i32);
                            if *edge == EdgeMode::Wrap {
                                (tx, ty) = (r[0] + (tx - r[0]).rem_euclid(rw), r[1] + (ty - r[1]).rem_euclid(rh));
                            }
                            let mut t = a.texel(tx, ty, *edge == EdgeMode::Duplicate);
                            if *preserve_alpha {
                                t = straight(t);
                            }
                            let k = kernel[((order[1] as i32 - 1 - j) * order[0] as i32 + (order[0] as i32 - 1 - i)) as usize];
                            sum = std::array::from_fn(|c| sum[c] + t[c] * k);
                        }
                    }
                    let c = sum.map(|v| (v / divisor + bias).clamp(0.0, 1.0));
                    if *preserve_alpha {
                        let alpha = a.texel(x, y, false)[3];
                        premultiplied([c[0], c[1], c[2], alpha])
                    } else {
                        [c[0].min(c[3]), c[1].min(c[3]), c[2].min(c[3]), c[3]]
                    }
                })
            }
            Op::Light { specular, surface, constant, exponent, color, light } => {
                let Some(a) = &a else { unreachable!("the step has an input") };
                each(&mut |x, y| light_pixel(a, x, y, *specular, *surface, *constant, *exponent, *color, light))
            }
            Op::Blur { sigma } => {
                let Some(a) = &a else { unreachable!("the step has an input") };
                // (the input is the picture as it is: `Compiler::exact`)
                out = effect_cpu::blur_xy(a.pic, *sigma, if a.read.clamp { Edge::Clamp } else { Edge::Transparent });
            }
            Op::Image { index } => {
                if let Some(p) = image(*index).filter(|p| (p.width, p.height) == (w, h)) {
                    out = p;
                }
            }
        }
        done.push(out);
    }
    match plan.result {
        Some(r) => done.swap_remove(r as usize),
        None => Pixels::new(w, h),
    }
}
