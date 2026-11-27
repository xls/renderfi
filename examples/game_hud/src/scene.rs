//! The game's own picture under the HUD: a night sky with stars, a dark
//! ridge, a glow on the horizon and a grid floor that moves toward the
//! viewer. One display list of about 150 commands, made again each frame
//! for the render target `scene`. Coordinates are logical pixels.

use renderfi::{DisplayList, Fill, FillRule, Paint, Path, PathVerb, Rect};
use std::sync::Arc;

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const STARS: usize = 140;
/// World units between two grid lines, and how fast the floor moves.
const CELL: f32 = 1.0;
const SPEED: f32 = 1.6;

/// The picture at `time` seconds, with the view turned to `heading`
/// degrees (the stars, the ridge and the grid move sideways with it).
pub fn scene(w: f32, h: f32, time: f64, heading: f64) -> DisplayList {
    let mut list = DisplayList::new();
    let horizon = (h * 0.56).round();
    let turn = (heading / 360.0) as f32;
    list.rect(Rect::new(0.0, 0.0, w, horizon), 0.0, Fill::VerticalGradient(0xFF04060D, 0xFF16163A));
    list.rect(Rect::new(0.0, horizon, w, h - horizon), 0.0, Fill::VerticalGradient(0xFF0C0B20, 0xFF020308));
    stars(&mut list, w, horizon, time, turn);
    glow(&mut list, w, h, horizon);
    ridge(&mut list, w, horizon, turn);
    grid(&mut list, w, h, horizon, time, turn);
    list
}

/// Small dots that twinkle; they move with the view, a full turn being
/// two screen widths.
fn stars(list: &mut DisplayList, w: f32, horizon: f32, time: f64, turn: f32) {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    let span = w * 2.0;
    for _ in 0..STARS {
        let (x, y, size, phase) = (random() * span, random() * horizon * 0.92, 1.0 + random() * 1.2, random() * 6.3);
        let x = (x - turn * span).rem_euclid(span);
        if x > w {
            continue;
        }
        // brighter higher up, and each twinkles at its own phase
        let fade = 1.0 - y / horizon;
        let twinkle = 0.65 + 0.35 * ((time as f32) * 1.7 + phase).sin();
        let alpha = (fade * twinkle * 220.0) as u32;
        list.rect(Rect::new(x, y, size, size), size / 2.0, Fill::Solid((alpha << 24) | 0x00D8E6FF));
    }
}

/// A wide soft light along the horizon: a radial gradient squashed flat.
fn glow(list: &mut DisplayList, w: f32, h: f32, horizon: f32) {
    let (cx, r, squash) = (w * 0.5, w * 0.62, 0.32);
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, 0x705A48E0), (0.45, 0x262A2A80), (1.0, 0x00101030)]);
    let paint = Paint::Radial { cx, cy: horizon, r, fx: cx, fy: horizon, stops, spread: Default::default(), transform: [1.0, 0.0, 0.0, squash, 0.0, horizon * (1.0 - squash)] };
    list.path(rect_path(0.0, horizon - h * 0.3, w, h * 0.3 + (h - horizon)), IDENTITY, Some((paint, FillRule::NonZero)), None);
}

/// A far, dark line of hills just above the horizon.
fn ridge(list: &mut DisplayList, w: f32, horizon: f32, turn: f32) {
    let span = w * 2.0;
    let shift = (turn * span).rem_euclid(span);
    let height = |x: f32| {
        let u = (x + shift) / span * std::f32::consts::TAU;
        (0.5 + 0.3 * (u * 3.0).sin() + 0.2 * (u * 7.0 + 1.3).sin() + 0.12 * (u * 17.0).sin()).max(0.0) * horizon * 0.07
    };
    let steps = 64;
    let mut verbs = Vec::with_capacity(steps + 4);
    verbs.push(PathVerb::MoveTo(0.0, horizon + 1.0));
    for i in 0..=steps {
        let x = w * i as f32 / steps as f32;
        verbs.push(PathVerb::LineTo(x, horizon - height(x)));
    }
    verbs.push(PathVerb::LineTo(w, horizon + 1.0));
    verbs.push(PathVerb::Close);
    list.path(Arc::new(Path::new(verbs)), IDENTITY, Some((Paint::Solid(0xFF080A18), FillRule::NonZero)), None);
}

/// The floor: lines across that come closer with time, and lines that
/// run to the middle of the horizon. All in one path, painted with a
/// gradient that fades them out toward the horizon.
fn grid(list: &mut DisplayList, w: f32, h: f32, horizon: f32, time: f64, turn: f32) {
    let (cx, depth) = (w * 0.5, h - horizon);
    let mut verbs = Vec::with_capacity(256);
    // across: the screen row of a line at distance z is horizon + depth / z
    let scroll = (time as f32 * SPEED).rem_euclid(CELL);
    for i in 0..24 {
        let z = 1.0 + i as f32 * CELL - scroll;
        if z < 0.6 {
            continue;
        }
        let y = horizon + depth / z;
        if y < h + 2.0 {
            quad(&mut verbs, 0.0, y, w, y, 1.0);
        }
    }
    // to the middle: world x at distance 1 is x screen pixels from the middle
    let step = w * 0.12;
    let side = (turn * 16.0).rem_euclid(1.0) * step;
    for i in -14..=14 {
        let x = i as f32 * step - side;
        let (x0, y0, x1, y1) = (cx, horizon, cx + x * 1.6, h + depth * 0.6);
        quad(&mut verbs, x0, y0, x1, y1, 1.0);
    }
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, 0x005CE1E6), (0.35, 0x205CE1E6), (1.0, 0x585CE1E6)]);
    let paint = Paint::Linear { x1: 0.0, y1: horizon, x2: 0.0, y2: h, stops, spread: Default::default(), transform: IDENTITY };
    list.push_clip(Rect::new(0.0, horizon, w, depth), 0.0);
    list.path(Arc::new(Path::new(verbs)), IDENTITY, Some((paint, FillRule::NonZero)), None);
    list.pop_clip();
}

/// A thin line from (x0, y0) to (x1, y1) as a filled four-sided shape.
fn quad(verbs: &mut Vec<PathVerb>, x0: f32, y0: f32, x1: f32, y1: f32, width: f32) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (nx, ny) = (-dy / len * width * 0.5, dx / len * width * 0.5);
    verbs.extend([PathVerb::MoveTo(x0 + nx, y0 + ny), PathVerb::LineTo(x1 + nx, y1 + ny), PathVerb::LineTo(x1 - nx, y1 - ny), PathVerb::LineTo(x0 - nx, y0 - ny), PathVerb::Close]);
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Arc<Path> {
    Arc::new(Path::new(vec![PathVerb::MoveTo(x, y), PathVerb::LineTo(x + w, y), PathVerb::LineTo(x + w, y + h), PathVerb::LineTo(x, y + h), PathVerb::Close]))
}
