//! `rf_svg` shapes as display list values: path verbs, paints and stroke
//! styles. Shared by SVG images (the UI) and SVG glyphs of colour fonts.

use crate::{FillRule, LineCap, LineJoin, Paint, PathVerb, Spread, StrokeStyle, with_opacity};
use std::sync::Arc;

pub fn verbs(path: &[rf_svg::PathCmd]) -> Vec<PathVerb> {
    path.iter()
        .map(|c| match *c {
            rf_svg::PathCmd::MoveTo(x, y) => PathVerb::MoveTo(x, y),
            rf_svg::PathCmd::LineTo(x, y) => PathVerb::LineTo(x, y),
            rf_svg::PathCmd::QuadTo(a, b, x, y) => PathVerb::QuadTo(a, b, x, y),
            rf_svg::PathCmd::CubicTo(a, b, c, d, x, y) => PathVerb::CubicTo(a, b, c, d, x, y),
            rf_svg::PathCmd::Close => PathVerb::Close,
        })
        .collect()
}

pub fn fill_rule(r: rf_svg::FillRule) -> FillRule {
    match r {
        rf_svg::FillRule::NonZero => FillRule::NonZero,
        rf_svg::FillRule::EvenOdd => FillRule::EvenOdd,
    }
}

fn spread(s: rf_svg::Spread) -> Spread {
    match s {
        rf_svg::Spread::Pad => Spread::Pad,
        rf_svg::Spread::Reflect => Spread::Reflect,
        rf_svg::Spread::Repeat => Spread::Repeat,
    }
}

/// `None`: the paint is `currentColor` (the caller knows that color).
pub fn paint(p: &rf_svg::Paint) -> Option<Paint> {
    let stops = |s: &[rf_svg::Stop]| -> Arc<[(f32, u32)]> { s.iter().map(|s| (s.offset, s.color)).collect() };
    Some(match p {
        rf_svg::Paint::Color(c) => Paint::Solid(*c),
        rf_svg::Paint::CurrentColor => return None,
        rf_svg::Paint::Linear { x1, y1, x2, y2, stops: st, spread: sp, transform } => {
            Paint::Linear { x1: *x1, y1: *y1, x2: *x2, y2: *y2, stops: stops(st), spread: spread(*sp), transform: *transform }
        }
        rf_svg::Paint::Radial { cx, cy, r, fx, fy, stops: st, spread: sp, transform } => {
            Paint::Radial { cx: *cx, cy: *cy, r: *r, fx: *fx, fy: *fy, stops: stops(st), spread: spread(*sp), transform: *transform }
        }
    })
}

pub fn stroke_style(s: &rf_svg::Stroke) -> StrokeStyle {
    StrokeStyle {
        width: s.width,
        cap: match s.cap {
            rf_svg::LineCap::Butt => LineCap::Butt,
            rf_svg::LineCap::Round => LineCap::Round,
            rf_svg::LineCap::Square => LineCap::Square,
        },
        join: match s.join {
            rf_svg::LineJoin::Miter => LineJoin::Miter,
            rf_svg::LineJoin::Round => LineJoin::Round,
            rf_svg::LineJoin::Bevel => LineJoin::Bevel,
        },
        miter_limit: s.miter_limit,
        dash: s.dash.as_slice().into(),
        dash_offset: s.dash_offset,
    }
}

/// `p` with its alpha multiplied by `opacity`.
pub fn fade(p: &Paint, opacity: f32) -> Paint {
    if opacity >= 1.0 {
        return p.clone();
    }
    let f = |s: &Arc<[(f32, u32)]>| -> Arc<[(f32, u32)]> { s.iter().map(|&(o, c)| (o, with_opacity(c, opacity))).collect() };
    match p {
        Paint::Solid(c) => Paint::Solid(with_opacity(*c, opacity)),
        Paint::Linear { x1, y1, x2, y2, stops, spread, transform } => {
            Paint::Linear { x1: *x1, y1: *y1, x2: *x2, y2: *y2, stops: f(stops), spread: *spread, transform: *transform }
        }
        Paint::Radial { cx, cy, r, fx, fy, stops, spread, transform } => {
            Paint::Radial { cx: *cx, cy: *cy, r: *r, fx: *fx, fy: *fy, stops: f(stops), spread: *spread, transform: *transform }
        }
    }
}
