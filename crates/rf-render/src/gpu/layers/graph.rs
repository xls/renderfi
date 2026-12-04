//! SVG filter graphs in the GPU builder (`FilterOp::Graph`): the steps of
//! a `filter_graph::Plan` as passes.
//!
//! - Each step is one pass into a new pool texture as large as the
//!   source picture: one `KIND_FILTER` instance over the step's
//!   rectangle, drawn with the fragment shader built with `FILTERS` and
//!   the blend off ([`Effect::Filter`]). Its numbers are a clip table
//!   entry (the layout is at the head of that part of `shaders/ui.frag`).
//! - A blur is the passes of the CSS blur (halve, across, down). With a
//!   deviation per axis each axis is halved by itself.
//! - An `feImage` is its display list drawn into a pool texture, like a
//!   layer's mask.
//! - The plan of a graph is made once for a picture size and kept
//!   ([`Graphs::plan`]).
//! - The picture of a step that reads nothing of the source
//!   (`Step::fixed`: noise, an image, a flood and what is made of them)
//!   is kept from frame to frame when a step that reads the source uses
//!   it: a displacement map is drawn once, however often what is behind
//!   the glass changes. A step whose kept picture is there does not run,
//!   and the steps only it reads do not run either.
//!
//! The steps do what `filter_graph::run` does, so the GPU picture can be
//! compared with the CPU one.

use super::{Batch, Builder, CACHE_FRAMES, EVERYTHING, Effect, FLAG_CLAMP, FLAG_DOWN, Instance, KIND_BLUR, KIND_LAYER, NO_PAGE, Pic, Pool, UNTINTED, page};
use crate::effect_cpu::{MIN_BLUR, blur_levels};
use crate::filter_graph::{self, Convert, EdgeMode, GraphOp, Lattice, LightAt, Op, Place, Plan, Read, Ref, Step as PlanStep, Transfer};
use crate::gpu::Clip;
use rf_text::FontCollection;
use std::sync::Arc;

/// A step of an SVG filter graph: `uv[0]` is the clip table entry with its
/// numbers, `uv[1]` the step (`STEP_*`) and its flags.
pub const KIND_FILTER: u32 = 14;

pub const STEP_COPY: u16 = 0;
pub const STEP_TILE: u16 = 1;
pub const STEP_FLOOD: u16 = 2;
pub const STEP_MATRIX: u16 = 3;
pub const STEP_TRANSFER: u16 = 4;
pub const STEP_COMPOSITE: u16 = 5;
pub const STEP_BLEND: u16 = 6;
pub const STEP_DISPLACE: u16 = 7;
pub const STEP_TURBULENCE: u16 = 8;
pub const STEP_MORPH: u16 = 9;
pub const STEP_CONVOLVE: u16 = 10;
pub const STEP_LIGHT: u16 = 11;
/// The first input: sRGB to linear, linear to sRGB.
const IN0_LINEAR: u16 = 0x10;
const IN0_SRGB: u16 = 0x20;
const IN1_LINEAR: u16 = 0x40;
const IN1_SRGB: u16 = 0x80;
/// Outside the pixels of an input that count: the nearest one.
const IN0_CLAMP: u16 = 0x100;
const IN1_CLAMP: u16 = 0x200;
/// Morphology: dilate. Turbulence: fractal noise. Kernel: keep the alpha.
/// Light: specular.
const STEP_A: u16 = 0x400;
/// Morphology: down. Turbulence: stitch the tiles.
const STEP_B: u16 = 0x800;

/// Most plans kept.
const PLANS: usize = 32;
/// A plan is forgotten after this many frames without use.
const PLAN_FRAMES: u64 = 600;
/// Most pictures of fixed steps kept.
const FIXED: usize = 32;

struct KeptPlan {
    id: u64,
    place: Place,
    plan: Arc<Plan>,
    used: u64,
}

/// The picture of a fixed step, kept from frame to frame.
struct KeptFixed {
    id: u64,
    place: Place,
    step: u32,
    slot: u32,
    used: u64,
}

/// What the builder keeps for filter graphs.
#[derive(Default)]
pub(super) struct Graphs {
    plans: Vec<KeptPlan>,
    fixed: Vec<KeptFixed>,
    /// A graph of this frame drew an `feImage` whose pictures were not
    /// all there yet: what was made from it is not kept.
    pub(super) incomplete: bool,
}

impl Graphs {
    pub(super) fn begin_frame(&mut self, frame: u64, pool: &mut Pool) {
        self.plans.retain(|p| frame - p.used <= PLAN_FRAMES);
        self.fixed.retain(|k| {
            let keep = frame - k.used <= CACHE_FRAMES;
            if !keep {
                pool.forget(k.slot);
            }
            keep
        });
        self.incomplete = false;
    }

    /// The GPU textures are gone.
    pub(super) fn textures_lost(&mut self, pool: &mut Pool) {
        for k in self.fixed.drain(..) {
            pool.forget(k.slot);
        }
    }

    /// The plan of `op` for a picture: made once, then kept.
    fn plan(&mut self, op: &GraphOp, place: Place, frame: u64) -> Arc<Plan> {
        if let Some(p) = self.plans.iter_mut().find(|p| p.id == op.id && p.place == place) {
            p.used = frame;
            return p.plan.clone();
        }
        if self.plans.len() >= PLANS
            && let Some(oldest) = (0..self.plans.len()).min_by_key(|&i| self.plans[i].used)
        {
            self.plans.swap_remove(oldest);
        }
        let plan = Arc::new(filter_graph::compile(op, place));
        self.plans.push(KeptPlan { id: op.id, place, plan: plan.clone(), used: frame });
        plan
    }

    fn kept(&mut self, id: u64, place: Place, step: u32, frame: u64) -> Option<u32> {
        let k = self.fixed.iter_mut().find(|k| k.id == id && k.step == step && k.place == place)?;
        k.used = frame;
        Some(k.slot)
    }

    /// Keep the picture in `slot` for the fixed step `step`.
    fn keep(&mut self, id: u64, place: Place, step: u32, slot: u32, frame: u64, pool: &mut Pool) {
        if self.fixed.len() >= FIXED {
            // the one used longest ago goes, never one of this frame
            let Some(oldest) = (0..self.fixed.len()).filter(|&i| self.fixed[i].used < frame).min_by_key(|&i| self.fixed[i].used) else { return };
            pool.forget(self.fixed.swap_remove(oldest).slot);
        }
        pool.keep(slot);
        self.fixed.push(KeptFixed { id, place, step, slot, used: frame });
    }
}

/// A clip table entry from its 32 numbers (eight `vec4` in the shader).
fn entry(v: &[f32; 32]) -> Clip {
    let four = |i: usize| [v[i], v[i + 1], v[i + 2], v[i + 3]];
    Clip {
        bounds: four(0),
        round: four(4),
        local: four(8),
        transform: four(12),
        offset: [v[16], v[17]],
        radius: v[18],
        transformed: v[19],
        round_space: four(20),
        round_offset: [v[24], v[25]],
        perspective: [v[26], v[27]],
        cut: four(28),
    }
}

/// Lists of numbers as clip table entries, 32 numbers in each.
fn entries(numbers: &[f32]) -> Vec<[f32; 32]> {
    numbers
        .chunks(32)
        .map(|c| {
            let mut e = [0.0; 32];
            e[..c.len()].copy_from_slice(c);
            e
        })
        .collect()
}

/// A picture with a texture of its own, at the full size.
fn whole(slot: u32, size: [u32; 2]) -> Pic {
    Pic { slot, width: size[0], height: size[1], levels: 0, full: size, at: [0; 2], part: [0; 2] }
}

/// The numbers of one input of a step: from a pixel to its texel (scale
/// and offset), the texels of its picture, and the pixels that count.
fn input_numbers(input: &Option<(Read, Pic)>) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let Some((read, pic)) = input else { return ([0.0; 4], [0.0, 0.0, 1.0, 1.0], [0.0; 4]) };
    let f = pic.factor();
    let [sx, sy] = read.shift.map(|v| v as f32);
    let r = read.rect.map(|v| v as f32);
    let counts = if r[0] < r[2] && r[1] < r[3] { [r[0] + sx, r[1] + sy, r[2] + sx, r[3] + sy] } else { [0.0; 4] };
    ([f, f, -sx * f, -sy * f], pic.texels(), counts)
}

fn convert_flags(read: &Option<(Read, Pic)>, to_linear: u16, to_srgb: u16, clamp: u16) -> u16 {
    let Some((read, _)) = read else { return 0 };
    let convert = match read.convert {
        Convert::None => 0,
        Convert::ToLinear => to_linear,
        Convert::ToSrgb => to_srgb,
    };
    convert | if read.clamp { clamp } else { 0 }
}

impl Builder {
    /// One pass of a filter graph: `instance` drawn into the cleared pool
    /// texture `target` with the blend off.
    fn filter_pass(&mut self, target: u32, instance: Option<Instance>, color_page: u32, mask_page: u32) {
        let clip = self.effect_clip();
        let first = self.fx.done.len() as u32;
        if let Some(instance) = instance {
            self.fx.done.push(Batch { first: self.instances.len() as u32, count: 1, mask_page, color_page, transformed: false, lcd: false, effect: Effect::Filter, bounds: EVERYTHING });
            self.instances.push(Instance { clip, ..instance });
        }
        let size = self.fx.pool.size(target);
        self.fx.effect_passes += 1;
        self.fx.filter_passes += 1;
        self.fx.effect_texels += size[0] as u64 * size[1] as u64;
        self.fx.steps.push(super::Step::Draw { target: Some(target), first, count: self.fx.done.len() as u32 - first, clear: super::Clear::Transparent, size });
    }

    /// Add the entry of a step's numbers and the entries after it to the
    /// clip table. `None`: the table is full.
    fn step_entries(&mut self, a: &Option<(Read, Pic)>, b: &Option<(Read, Pic)>, numbers: [f32; 8], more: &[[f32; 32]]) -> Option<u16> {
        let index = self.clips.len();
        if index + 1 + more.len() > u16::MAX as usize {
            return None;
        }
        let (a_place, a_texels, a_counts) = input_numbers(a);
        let (b_place, b_texels, b_counts) = input_numbers(b);
        let mut v = [0.0; 32];
        for (i, four) in [a_place, a_texels, b_place, b_texels, a_counts, b_counts].iter().enumerate() {
            v[i * 4..i * 4 + 4].copy_from_slice(four);
        }
        v[24..32].copy_from_slice(&numbers);
        self.clips.push(entry(&v));
        self.clips.extend(more.iter().map(entry));
        Some(index as u16)
    }

    /// A Gaussian blur with a standard deviation per axis (pixels), as
    /// `effect_cpu::blur_xy` does it: each axis is halved by itself,
    /// blurred, and the picture is read back at the full size. `pic` has
    /// the full size and a texture of its own; its slot stays.
    fn blur_axes(&mut self, pic: Pic, sigma: [f32; 2], clamp: bool) -> Option<Pic> {
        let levels = sigma.map(|s| if s < MIN_BLUR { 0 } else { blur_levels(s) });
        let edge = if clamp { FLAG_CLAMP } else { 0 };
        let (mut slot, mut w, mut h) = (pic.slot, pic.width, pic.height);
        let texels = |w: u32, h: u32| [0.0, 0.0, w as f32, h as f32];
        // one pass into a new texture that reads the one before
        let pass = |b: &mut Builder, slot: &mut u32, size: [u32; 2], instance: Instance| -> Option<()> {
            let out = b.fx.pool.acquire(size[0], size[1])?;
            b.effect_step(out, &[(instance, page(*slot), NO_PAGE)]);
            if *slot != pic.slot {
                b.fx.pool.release(*slot);
            }
            *slot = out;
            Some(())
        };
        for (axis, &n) in levels.iter().enumerate() {
            for _ in 0..n {
                let (nw, nh, scale) = if axis == 0 { (w.div_ceil(2), h, [2.0, 1.0]) } else { (w, h.div_ceil(2), [1.0, 2.0]) };
                let param = self.params([scale[0], scale[1], 0.0, 0.0], texels(w, h), [0.0; 4], [0.0; 4], None)?;
                pass(self, &mut slot, [nw, nh], Instance { rect: texels(nw, nh), color0: UNTINTED, kind: KIND_LAYER, uv: [param, edge], ..Instance::default() })?;
                (w, h) = (nw, nh);
            }
        }
        for axis in 0..2 {
            if sigma[axis] >= MIN_BLUR {
                let param = self.params([0.0; 4], texels(w, h), [0.0; 4], [0.0; 4], None)?;
                let param = self.sized(param, slot);
                let radius = sigma[axis] / (1u32 << levels[axis]) as f32;
                let down = if axis == 1 { FLAG_DOWN } else { 0 };
                pass(self, &mut slot, [w, h], Instance { rect: texels(w, h), radius, color0: UNTINTED, kind: KIND_BLUR, uv: [param, edge | down], ..Instance::default() })?;
            }
        }
        if levels != [0, 0] {
            let f = levels.map(|n| 1.0 / (1u32 << n) as f32);
            let param = self.params([f[0], f[1], 0.0, 0.0], texels(w, h), [0.0; 4], [0.0; 4], None)?;
            pass(self, &mut slot, pic.full, Instance { rect: texels(pic.full[0], pic.full[1]), color0: UNTINTED, kind: KIND_LAYER, uv: [param, edge], ..Instance::default() })?;
        }
        Some(whole(slot, pic.full))
    }

    /// The pass (or passes) of one step. `a`, `b`: its inputs with their pictures.
    #[allow(clippy::too_many_arguments)]
    fn graph_step(&mut self, step: &PlanStep, a: Option<(Read, Pic)>, b: Option<(Read, Pic)>, op: &GraphOp, place: &Place, fonts: &FontCollection) -> Option<Pic> {
        let size = place.size;
        let rect = step.rect.map(|v| v as f32);
        // (code, flags, numbers, two numbers of the instance, entries after the step's)
        let (code, bits, numbers, shape, more): (u16, u16, [f32; 8], [f32; 2], Vec<[f32; 32]>) = match &step.op {
            Op::Copy => (STEP_COPY, 0, [0.0; 8], [0.0; 2], Vec::new()),
            Op::Tile { from } => {
                let f = from.map(|v| v as f32);
                (STEP_TILE, 0, [f[0], f[1], f[2], f[3], 0.0, 0.0, 0.0, 0.0], [0.0; 2], Vec::new())
            }
            Op::Flood { color } => (STEP_FLOOD, 0, [color[0], color[1], color[2], color[3], 0.0, 0.0, 0.0, 0.0], [0.0; 2], Vec::new()),
            Op::Matrix { m } => {
                // four rows of factors, then the four constants (`color_matrix` in the shader)
                let mut e = [0.0; 32];
                for row in 0..4 {
                    e[row * 4..row * 4 + 4].copy_from_slice(&m[row * 5..row * 5 + 4]);
                    e[16 + row] = m[row * 5 + 4];
                }
                (STEP_MATRIX, 0, [0.0; 8], [0.0; 2], vec![e])
            }
            Op::Transfer { funcs } => {
                let more = funcs
                    .iter()
                    .map(|f| {
                        let mut e = [0.0; 32];
                        match f {
                            Transfer::Identity => {}
                            Transfer::Table(v) | Transfer::Discrete(v) => {
                                e[0] = if matches!(f, Transfer::Table(_)) { 1.0 } else { 2.0 };
                                e[1] = v.len() as f32;
                                e[4..4 + v.len()].copy_from_slice(v);
                            }
                            Transfer::Linear { slope, intercept } => (e[0], e[1], e[2]) = (3.0, *slope, *intercept),
                            Transfer::Gamma { amplitude, exponent, offset } => (e[0], e[1], e[2], e[3]) = (4.0, *amplitude, *exponent, *offset),
                        }
                        e
                    })
                    .collect();
                (STEP_TRANSFER, 0, [0.0; 8], [0.0; 2], more)
            }
            Op::Composite { op, k } => (STEP_COMPOSITE, 0, [k[0], k[1], k[2], k[3], 0.0, 0.0, 0.0, 0.0], [*op as f32, 0.0], Vec::new()),
            Op::Blend { mode } => (STEP_BLEND, 0, [0.0; 8], [*mode as u32 as f32, 0.0], Vec::new()),
            Op::Displace { scale, x, y } => (STEP_DISPLACE, 0, [*scale, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [(*x + 4 * *y) as f32, 0.0], Vec::new()),
            Op::Turbulence { origin, freq, octaves, seed, fractal, stitch } => {
                let lattice = Lattice::new(*seed);
                // 256 lattice numbers, then for each lattice point the gradients of the four channels
                let mut numbers: Vec<f32> = lattice.selector.iter().map(|v| *v as f32).collect();
                for point in 0..256 {
                    for channel in 0..4 {
                        numbers.extend(lattice.gradient[channel][point]);
                    }
                }
                let s = stitch.unwrap_or([0.0; 4]);
                let bits = if *fractal { STEP_A } else { 0 } | if stitch.is_some() { STEP_B } else { 0 };
                (STEP_TURBULENCE, bits, [origin[0], origin[1], freq[0], freq[1], s[0], s[1], s[2], s[3]], [*octaves as f32, 0.0], entries(&numbers))
            }
            Op::Morph { dilate, radius, down } => {
                let bits = if *dilate { STEP_A } else { 0 } | if *down { STEP_B } else { 0 };
                (STEP_MORPH, bits, [*radius as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [0.0; 2], Vec::new())
            }
            Op::Convolve { order, kernel, divisor, bias, target, edge, preserve_alpha } => {
                let edge = match edge {
                    EdgeMode::Duplicate => 0.0,
                    EdgeMode::Wrap => 1.0,
                    EdgeMode::None => 2.0,
                };
                let numbers = [order[0] as f32, order[1] as f32, target[0] as f32, target[1] as f32, *divisor, *bias, edge, 0.0];
                (STEP_CONVOLVE, if *preserve_alpha { STEP_A } else { 0 }, numbers, [0.0; 2], entries(kernel))
            }
            Op::Light { specular, surface, constant, exponent, color, light } => {
                let mut e = [0.0; 32];
                e[..3].copy_from_slice(&[*surface, *constant, *exponent]);
                e[4..7].copy_from_slice(color);
                match light {
                    LightAt::Distant(dir) => e[8..11].copy_from_slice(dir),
                    LightAt::Point(at) => {
                        e[3] = 1.0;
                        e[8..11].copy_from_slice(at);
                    }
                    LightAt::Spot { at, dir, exponent, cone } => {
                        (e[3], e[7], e[11]) = (2.0, *exponent, *cone);
                        e[8..11].copy_from_slice(at);
                        e[12..15].copy_from_slice(dir);
                    }
                }
                (STEP_LIGHT, if *specular { STEP_A } else { 0 }, [0.0; 8], [0.0; 2], vec![e])
            }
            Op::Blur { sigma } => {
                let (read, pic) = a?;
                return if sigma[0] == sigma[1] { self.blur(pic, sigma[0], read.clamp, Some(pic.slot)) } else { self.blur_axes(pic, *sigma, read.clamp) };
            }
            Op::Image { index } => {
                let list = op.image(*index)?.clone();
                let slot = self.fx.pool.acquire(size[0], size[1])?;
                let passing = self.sprites.passing();
                self.open_pass(slot);
                self.walk_inside(&list.cmds, (place.origin[0] / place.scale, place.origin[1] / place.scale), (0.0, 0.0), [0; 2], size, fonts, place.scale);
                self.close_pass();
                // a picture inside waits for its upload: a later frame draws it again
                if self.sprites.passing() != passing {
                    self.fx.graphs.incomplete = true;
                }
                return Some(whole(slot, size));
            }
        };
        let out = self.fx.pool.acquire(size[0], size[1])?;
        let param = self.step_entries(&a, &b, numbers, &more)?;
        let flags = code | bits | convert_flags(&a, IN0_LINEAR, IN0_SRGB, IN0_CLAMP) | convert_flags(&b, IN1_LINEAR, IN1_SRGB, IN1_CLAMP);
        let instance = (rect[0] < rect[2] && rect[1] < rect[3]).then_some(Instance { rect, radius: shape[0], border_width: shape[1], color0: UNTINTED, kind: KIND_FILTER, uv: [param, flags], ..Instance::default() });
        self.filter_pass(out, instance, a.map_or(NO_PAGE, |(_, p)| page(p.slot)), b.map_or(NO_PAGE, |(_, p)| page(p.slot)));
        Some(whole(out, size))
    }

    /// The passes of the graph `op` on `source`. `s`: pixels of the
    /// picture per px. `origin`: the pixel of the picture where the
    /// graph's coordinates start. `backdrop`: a backdrop filter. `keep`:
    /// a slot that must stay as it is. `None`: no pool texture was left
    /// (or no room in the clip table).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn graph(&mut self, source: Pic, op: &GraphOp, s: f32, origin: [f32; 2], backdrop: bool, keep: Option<u32>, fonts: &FontCollection) -> Option<Pic> {
        let source = self.full_size(source, backdrop, keep)?;
        let size = source.full;
        let place = Place { scale: s, origin, size, backdrop };
        let frame = self.fx.pool.frame;
        let plan = self.fx.graphs.plan(op, place, frame);
        let Some(result) = plan.result.map(|r| r as usize) else {
            // no primitive: transparent
            let out = self.fx.pool.acquire(size[0], size[1])?;
            self.filter_pass(out, None, NO_PAGE, NO_PAGE);
            self.done_with(source.slot, keep);
            return Some(whole(out, size));
        };
        let n = plan.steps.len();
        // A fixed step that a step with the source reads: its picture is kept.
        let frontier: Vec<bool> = (0..n).map(|i| plan.steps[i].fixed && i != result && plan.steps[i + 1..].iter().any(|later| !later.fixed && later.reads().any(|r| r.from == Ref::Step(i as u32)))).collect();
        let mut pics: Vec<Option<Pic>> = vec![None; n];
        // which steps run: the result and what it reads, up to kept pictures
        let mut runs = vec![false; n];
        let mut uses = vec![0u32; n];
        (runs[result], uses[result]) = (true, 1);
        for i in (0..n).rev() {
            if !runs[i] {
                continue;
            }
            if frontier[i]
                && let Some(slot) = self.fx.graphs.kept(op.id, place, i as u32, frame)
            {
                (pics[i], runs[i]) = (Some(whole(slot, size)), false);
                continue;
            }
            for read in plan.steps[i].reads() {
                if let Ref::Step(j) = read.from {
                    runs[j as usize] = true;
                    uses[j as usize] += 1;
                }
            }
        }
        for i in 0..n {
            if !runs[i] {
                continue;
            }
            let step = &plan.steps[i];
            let input = |r: &Option<Read>| -> Option<Option<(Read, Pic)>> {
                match r {
                    None => Some(None),
                    Some(read) => Some(Some((
                        *read,
                        match read.from {
                            Ref::Source => source,
                            Ref::Step(j) => pics[j as usize]?,
                        },
                    ))),
                }
            };
            let (a, b) = (input(&step.a)?, input(&step.b)?);
            let pic = self.graph_step(step, a, b, op, &place, fonts)?;
            pics[i] = Some(pic);
            if frontier[i] && !self.fx.graphs.incomplete {
                self.fx.graphs.keep(op.id, place, i as u32, pic.slot, frame, &mut self.fx.pool);
            }
            // (a kept picture stays: `release` frees only what this frame made)
            for read in step.reads() {
                if let Ref::Step(j) = read.from {
                    uses[j as usize] -= 1;
                    if uses[j as usize] == 0
                        && let Some(done) = pics[j as usize]
                    {
                        self.fx.pool.release(done.slot);
                    }
                }
            }
        }
        self.done_with(source.slot, keep);
        pics[result]
    }
}
