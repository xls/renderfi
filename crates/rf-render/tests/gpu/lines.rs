//! Strokes of volatile paths drawn as line pieces (`KIND_LINE`,
//! `rf_render::lines`) on a GPU backend: against the CPU reference of the same math (`draw_reference`),
//! which they must match up to rounding, and against fatmap, which draws
//! the exact area of the stroke. Joins, caps, widths, curves, a
//! translucent chart line, at the scales 1, 1.25 and 1.5. Also: a line
//! that changes in every frame draws no sprite and uploads nothing to the
//! atlas. Skipped (with a note) on machines without a GPU for the backend.

mod common;

use common::{CLEAR, Limits, compare, compare_surfaces, renderer};
use rf_render::lines::{LineStyle, Piece, Polylines, draw_reference};
use rf_render::{DisplayList, LineCap, LineJoin, Paint, Path, PathVerb, StrokeStyle, Surface};
use rf_text::FontCollection;
use std::sync::Arc;

/// The GPU and the reference compute the same formula in floats: only
/// rounding differs (and the order of a few operations).
const REFERENCE: Limits = Limits { exact: 2, edge_fraction: 0.002, worst: 12 };

/// fatmap covers the exact area of each pixel; the shader covers it from
/// the distance to the edge. Edge pixels differ, flat parts do not.
const FATMAP: Limits = Limits { exact: 3, edge_fraction: 0.03, worst: 110 };

struct Stroke {
    verbs: Vec<PathVerb>,
    color: u32,
    width: f32,
    join: LineJoin,
    cap: LineCap,
}

fn style(s: &Stroke) -> StrokeStyle {
    StrokeStyle { width: s.width, cap: s.cap, join: s.join, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 }
}

fn polyline(points: &[(f32, f32)]) -> Vec<PathVerb> {
    points.iter().enumerate().map(|(i, &(x, y))| if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) }).collect()
}

/// Strokes of every kind on a 360 x 260 area.
fn strokes() -> Vec<Stroke> {
    let mut out = Vec::new();
    let corner = |x: f32, y: f32| polyline(&[(x, y + 40.0), (x + 30.0, y + 40.0), (x + 30.0, y + 10.0), (x + 50.0, y + 30.0), (x + 60.0, y)]);
    let joins = [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel];
    let caps = [LineCap::Butt, LineCap::Round, LineCap::Square];
    for (i, join) in joins.iter().enumerate() {
        for (k, cap) in caps.iter().enumerate() {
            let width = [1.0, 3.0, 8.0][(i + k) % 3];
            out.push(Stroke { verbs: corner(15.0 + k as f32 * 115.0, 10.0 + i as f32 * 55.0), color: 0xFFE0_A030, width, join: *join, cap: *cap });
        }
    }
    // a live chart line: 200 samples, translucent (it runs one way in x)
    let chart: Vec<(f32, f32)> = (0..200).map(|n| (10.0 + n as f32 * 1.7, 225.0 - 25.0 * ((n as f32 * 0.21).sin() + 0.4 * (n as f32 * 0.9).sin()))).collect();
    out.push(Stroke { verbs: polyline(&chart), color: 0xC04A_8CFF, width: 2.0, join: LineJoin::Round, cap: LineCap::Round });
    // hairlines and a closed shape
    out.push(Stroke { verbs: polyline(&[(10.0, 175.0), (350.0, 181.0)]), color: 0xFFFF_FFFF, width: 0.5, join: LineJoin::Round, cap: LineCap::Butt });
    out.push(Stroke { verbs: polyline(&[(10.0, 185.5), (350.0, 185.5)]), color: 0xFFFF_FFFF, width: 1.0, join: LineJoin::Round, cap: LineCap::Butt });
    let mut tri = polyline(&[(300.0, 20.0), (350.0, 60.0), (290.0, 70.0)]);
    tri.push(PathVerb::Close);
    out.push(Stroke { verbs: tri, color: 0xFF30_D090, width: 4.0, join: LineJoin::Miter, cap: LineCap::Butt });
    // a curve (a node graph wire)
    out.push(Stroke {
        verbs: vec![PathVerb::MoveTo(20.0, 250.0), PathVerb::CubicTo(120.0, 250.0, 220.0, 150.0, 340.0, 160.0)],
        color: 0xFFF0_6080,
        width: 2.5,
        join: LineJoin::Round,
        cap: LineCap::Round,
    });
    out
}

fn list(strokes: &[Stroke]) -> DisplayList {
    let mut dl = DisplayList::new();
    for s in strokes {
        // volatile: a path that changes often is drawn as line pieces
        let mut path = Path::new(s.verbs.clone());
        path.set_volatile(true);
        dl.path(Arc::new(path), rf_render::IDENTITY, None, Some((Paint::Solid(s.color), style(s))));
    }
    dl
}

/// The reference picture: the strokes as the builder cuts them, drawn
/// with the shader's math on the CPU.
fn reference(strokes: &[Stroke], width: u32, height: u32, scale: f32) -> Surface {
    let mut pixels = vec![CLEAR; (width * height) as usize];
    for s in strokes {
        let mut poly = Polylines::default();
        assert!(poly.from_path(&s.verbs, &[scale, 0.0, 0.0, scale, 0.0, 0.0]));
        let line = LineStyle::new(s.width * scale, s.join, s.cap, 4.0);
        let mut pieces: Vec<Piece> = Vec::new();
        poly.each_piece(&line, |p| pieces.push(p));
        draw_reference(&mut pixels, width, &pieces, &line, s.color);
    }
    let mut out = Surface::new(width, height);
    let (dst, stride) = out.pixels_mut();
    for (row, src) in dst.chunks_mut(stride as usize).zip(pixels.chunks(width as usize)) {
        row[..width as usize].copy_from_slice(src);
    }
    out
}

#[test]
fn strokes_match_the_reference_and_fatmap() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    let all = strokes();
    let dl = list(&all);
    for scale in [1.0, 1.25, 1.5] {
        let (w, h) = ((360.0 * scale) as u32, (260.0 * scale) as u32);
        let got = gpu.render_to_surface(&dl, &fonts, w, h, scale, CLEAR).expect("the GPU renders");
        let stats = gpu.stats();
        assert_eq!((stats.build.sprites_drawn, stats.atlas_bytes), (0, 0), "no stroke went to the atlas");
        compare_surfaces(&format!("lines-reference-{scale}"), &reference(&all, w, h, scale), &got, REFERENCE);
        compare(&mut gpu, &format!("lines-fatmap-{scale}"), &dl, &fonts, w, h, scale, FATMAP);
    }
}

#[test]
fn a_line_that_changes_every_frame_uses_no_atlas() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    // the grid: the same path in every frame (a sprite, drawn once); the
    // line: a new volatile one in every frame (line pieces)
    let grid = Arc::new(Path::new(polyline(&[(0.0, 50.0), (400.0, 50.0)])));
    for frame in 0..5 {
        let points: Vec<(f32, f32)> = (0..200).map(|n| (n as f32 * 2.0, 100.0 + 40.0 * ((n + frame) as f32 * 0.3).sin())).collect();
        let mut dl = DisplayList::new();
        let s = StrokeStyle { width: 1.0, cap: LineCap::Butt, join: LineJoin::Miter, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 };
        dl.path(grid.clone(), rf_render::IDENTITY, None, Some((Paint::Solid(0xFF3A_3D44), s.clone())));
        let mut line = Path::new(polyline(&points));
        line.set_volatile(true);
        dl.path(Arc::new(line), rf_render::IDENTITY, None, Some((Paint::Solid(0xFF4A_8CFF), StrokeStyle { width: 2.0, ..s })));
        gpu.draw_offscreen(&dl, &fonts, 400, 200, 1.0, CLEAR, false).expect("the GPU draws");
        let stats = gpu.stats();
        if frame > 0 {
            assert_eq!((stats.build.sprites_drawn, stats.atlas_bytes), (0, 0), "frame {frame}");
        }
        assert_eq!(stats.build.instances, 1 + 199, "one instance per piece");
    }
}

/// A small chart in a big window: a frame that adds a sample draws only
/// the chart's area again, and shows the pixels of a frame drawn in full.
#[test]
fn a_new_sample_damages_only_the_chart() {
    let (Some(mut kept), Some(mut full)) = (renderer(), renderer()) else { return };
    kept.set_keep(true);
    full.set_keep(false);
    let fonts = FontCollection::new();
    let s = StrokeStyle { width: 2.0, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 };
    let grid = Arc::new(Path::new(polyline(&[(0.0, 50.0), (300.0, 50.0)])));
    let (w, h) = (800u32, 600u32);
    for scale in [1.0, 1.25, 1.5] {
        for frame in 0..6 {
            let mut dl = DisplayList::new();
            dl.rect(rf_render::Rect::new(0.0, 0.0, 800.0, 600.0), 0.0, rf_render::Fill::Solid(0xFF26_282D));
            dl.rect(rf_render::Rect::new(400.0, 300.0, 200.0, 100.0), 8.0, rf_render::Fill::Solid(0xFF4A_8CFF));
            // the chart: 300 x 100 at (20, 20), clipped
            let mut chart = DisplayList::new();
            chart.path(grid.clone(), rf_render::IDENTITY, None, Some((Paint::Solid(0xFF3A_3D44), StrokeStyle { width: 1.0, ..s.clone() })));
            let points: Vec<(f32, f32)> = (0..100).map(|n| (n as f32 * 3.0, 50.0 + 40.0 * ((n + frame) as f32 * 0.37).sin())).collect();
            let mut line = Path::new(polyline(&points));
            line.set_volatile(true);
            chart.path(Arc::new(line), rf_render::IDENTITY, None, Some((Paint::Solid(0xFF4A_8CFF), s.clone())));
            dl.push_clip(rf_render::Rect::new(20.0, 20.0, 300.0, 100.0), 0.0);
            dl.list(Arc::new(chart), (20.0, 20.0));
            dl.pop_clip();
            let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
            let a = kept.render_to_surface(&dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let drawn = kept.stats().drawn_pixels;
            let b = full.render_to_surface(&dl, &fonts, pw, ph, scale, CLEAR).unwrap();
            let same = a.rows().zip(b.rows()).all(|(x, y)| x == y);
            assert!(same, "scale {scale}, frame {frame}: the kept picture differs from a full one");
            if frame > 0 {
                // the chart with its soft edges, not the window
                let chart = ((300.0 + 8.0) * scale * (100.0 + 8.0) * scale) as u64;
                assert!(drawn > 0 && drawn <= chart, "scale {scale}, frame {frame}: {drawn} pixels drawn, the chart has {chart}");
                assert_eq!((kept.stats().build.sprites_drawn, kept.stats().atlas_bytes), (0, 0));
            }
        }
    }
}
