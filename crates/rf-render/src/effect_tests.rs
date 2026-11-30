//! Tests of the effects on the CPU: the functions of `effect_cpu` and the
//! fatmap renderer that uses them.

use crate::effect::*;
use crate::effect_cpu::{self, Edge, Pixels};
use crate::{DisplayList, FatmapRenderer, Fill, FillRule, Paint, Path, PathVerb, Radii, Rect, Spread, Surface, bounds_of};
use rf_text::FontCollection;
use std::sync::Arc;

const WHITE: u32 = 0xFFFF_FFFF;
const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;

fn render_with(dl: &DisplayList, width: u32, height: u32, clear: u32, threads: u32) -> Surface {
    let mut s = Surface::new(width, height);
    FatmapRenderer::new(threads).render(dl, &FontCollection::new(), &mut s, 1.0, clear);
    s
}

fn render(dl: &DisplayList, width: u32, height: u32, clear: u32) -> Surface {
    render_with(dl, width, height, clear, 1)
}

/// The premultiplied pixel (`Surface::pixel` gives straight alpha).
fn px(s: &Surface, x: u32, y: u32) -> u32 {
    let (pixels, stride) = s.pixels();
    pixels[(y * stride + x) as usize]
}

fn channels(p: u32) -> [i32; 4] {
    [(p >> 24) as i32, ((p >> 16) & 0xFF) as i32, ((p >> 8) & 0xFF) as i32, (p & 0xFF) as i32]
}

/// Every channel of the two pixels is within `tolerance`.
#[track_caller]
fn assert_near(got: u32, want: u32, tolerance: i32, what: &str) {
    let (g, w) = (channels(got), channels(want));
    assert!((0..4).all(|i| (g[i] - w[i]).abs() <= tolerance), "{what}: got {got:08X}, want {want:08X}");
}

fn rect(dl: &mut DisplayList, x: f32, y: f32, w: f32, h: f32, color: u32) {
    dl.rect(Rect::new(x, y, w, h), 0.0, Fill::Solid(color));
}

fn layer(bounds: Rect) -> Layer {
    Layer::new(bounds)
}

#[test]
fn group_opacity_fades_overlapping_shapes_as_one_picture() {
    let mut dl = DisplayList::new();
    dl.push_layer(Layer { opacity: 0.5, ..layer(Rect::new(10.0, 10.0, 60.0, 40.0)) });
    rect(&mut dl, 10.0, 10.0, 40.0, 40.0, RED);
    rect(&mut dl, 30.0, 10.0, 40.0, 40.0, BLUE);
    dl.pop_layer();
    let s = render(&dl, 80, 60, WHITE);
    // blue is over red where they overlap: no red shows through
    assert_near(s.pixel(20, 30), 0xFFFF_8080, 1, "red alone");
    assert_near(s.pixel(40, 30), 0xFF80_80FF, 1, "the overlap is blue only");
    assert_near(s.pixel(60, 30), 0xFF80_80FF, 1, "blue alone");
    assert_eq!(s.pixel(75, 30), WHITE);
    // with the opacity on each colour the overlap is a mix
    let mut each = DisplayList::new();
    rect(&mut each, 10.0, 10.0, 40.0, 40.0, crate::with_opacity(RED, 0.5));
    rect(&mut each, 30.0, 10.0, 40.0, 40.0, crate::with_opacity(BLUE, 0.5));
    let e = render(&each, 80, 60, WHITE);
    assert_near(e.pixel(40, 30), 0xFF80_40BF, 2, "per colour: red shows through");
    assert_ne!(e.pixel(40, 30), s.pixel(40, 30));
}

#[test]
fn colour_matrices_give_the_css_values() {
    let on = |m: ColorMatrix, p: u32| effect_cpu::color_matrix_pixel(&m, p);
    assert_near(on(ColorMatrix::grayscale(1.0), RED), 0xFF36_3636, 1, "grayscale");
    assert_eq!(on(ColorMatrix::grayscale(0.0), 0xFF12_3456), 0xFF12_3456);
    assert_eq!(on(ColorMatrix::invert(1.0), RED), 0xFF00_FFFF);
    assert_near(on(ColorMatrix::invert(0.5), RED), 0xFF80_8080, 1, "half inverted");
    assert_near(on(ColorMatrix::brightness(0.5), WHITE), 0xFF80_8080, 1, "brightness");
    assert_eq!(on(ColorMatrix::brightness(2.0), 0xFF80_9020), 0xFFFF_FF40);
    assert_near(on(ColorMatrix::contrast(0.0), 0xFF12_F456), 0xFF80_8080, 1, "contrast 0");
    assert_eq!(on(ColorMatrix::contrast(1.0), 0xFF12_F456), 0xFF12_F456);
    assert_near(on(ColorMatrix::saturate(0.0), RED), 0xFF36_3636, 1, "saturate 0");
    assert_eq!(on(ColorMatrix::saturate(1.0), 0xFF12_F456), 0xFF12_F456);
    assert_near(on(ColorMatrix::hue_rotate(180.0), RED), 0xFF00_6D6D, 1, "hue-rotate");
    assert_near(on(ColorMatrix::hue_rotate(360.0), 0xFF12_F456), 0xFF12_F456, 1, "a full turn");
    assert_near(on(ColorMatrix::sepia(1.0), WHITE), 0xFFFF_FFEF, 1, "sepia");
    assert_eq!(on(ColorMatrix::sepia(0.0), 0xFF12_F456), 0xFF12_F456);
    assert_near(on(ColorMatrix::opacity(0.5), WHITE), 0x8080_8080, 1, "opacity");
    // premultiplied in, premultiplied out: half transparent red, inverted
    assert_near(on(ColorMatrix::invert(1.0), 0x8080_0000), 0x8000_8080, 1, "premultiplied");
    assert_eq!(on(ColorMatrix::invert(1.0), 0), 0, "transparent stays transparent");
    // a chain is the steps one after the other
    let (a, b) = (ColorMatrix::saturate(0.3), ColorMatrix::contrast(1.4));
    for p in [0xFF12_F456u32, 0xFFC0_4080, 0xFF80_8080] {
        assert_near(on(a.then(&b), p), on(b, on(a, p)), 2, "then");
    }
    let f = filter([FilterOp::Color(a), FilterOp::Color(b), FilterOp::Blur(2.0), FilterOp::Color(a)]);
    assert_eq!(f.len(), 3, "neighbour colour steps are one");
    assert_eq!(f[0], FilterOp::Color(a.then(&b)));
}

fn alpha_sum(p: &Pixels) -> u64 {
    p.data.iter().map(|v| (v >> 24) as u64).sum()
}

#[test]
fn blur_keeps_the_energy_and_is_symmetric() {
    assert_eq!((effect_cpu::blur_levels(4.0), effect_cpu::blur_levels(4.1), effect_cpu::blur_levels(16.0), effect_cpu::blur_levels(33.0)), (0, 1, 2, 4));
    let w = effect_cpu::gaussian_weights(2.0);
    assert_eq!(w.len(), 7);
    assert!((w[0] + 2.0 * w[1..].iter().sum::<f32>() - 1.0).abs() < 1e-5);
    // a small blur of a block: no halving
    let mut p = Pixels::new(64, 64);
    for y in 28..36 {
        for x in 28..36 {
            p.data[y * 64 + x] = WHITE;
        }
    }
    let before = alpha_sum(&p);
    let b = effect_cpu::blur(&p, 3.0, Edge::Transparent);
    assert!((alpha_sum(&b) as f64 / before as f64 - 1.0).abs() < 0.02, "energy {} of {before}", alpha_sum(&b));
    for y in 0..64 {
        for x in 0..32 {
            assert_eq!(b.pixel(x, y), b.pixel(63 - x, y), "left and right at {x},{y}");
            assert_near(b.pixel(x, y), b.pixel(y, x), 1, "across and down");
        }
    }
    assert!(b.pixel(32, 32) >> 24 > b.pixel(24, 32) >> 24 && b.pixel(24, 32) >> 24 > b.pixel(18, 32) >> 24);
    assert_eq!(b.pixel(32, 10), 0, "out of reach");
    // a big blur: halved three times first
    let mut p = Pixels::new(256, 256);
    for y in 96..160 {
        for x in 96..160 {
            p.data[y * 256 + x] = WHITE;
        }
    }
    let before = alpha_sum(&p);
    let b = effect_cpu::blur(&p, 20.0, Edge::Transparent);
    assert!((alpha_sum(&b) as f64 / before as f64 - 1.0).abs() < 0.02, "energy {} of {before}", alpha_sum(&b));
    for y in (0..256).step_by(7) {
        for x in 0..128 {
            assert_near(b.pixel(x, y), b.pixel(255 - x, y), 1, "left and right");
        }
    }
    let alpha = |x: u32| b.pixel(x, 128) >> 24;
    assert!(alpha(128) > 150 && alpha(128) > alpha(100) && alpha(100) > alpha(70) && alpha(70) > alpha(40), "falls off from the middle");
    assert!((90..=165).contains(&alpha(96)), "about half at the edge: {}", alpha(96));
    assert_eq!(alpha(10), 0);
    // the reach covers everything the blur changes
    let reach = effect_cpu::blur_reach(20.0);
    assert_eq!(b.pixel(96 - reach - 1, 128), 0);
    // clamp: a picture of one colour stays that colour up to its edge
    let full = Pixels { width: 40, height: 40, data: vec![0xFF20_4060; 1600] };
    assert!(effect_cpu::blur(&full, 12.0, Edge::Clamp).data.iter().all(|p| *p == 0xFF20_4060));
    assert!(effect_cpu::blur(&full, 12.0, Edge::Transparent).pixel(0, 0) >> 24 < 0x90);
}

/// A gray picture of `w x h`: hard edges, thin lines, fine dots and a
/// gradient, moved `shift` pixels to the right.
fn test_picture(w: usize, h: usize, shift: usize) -> Vec<f64> {
    let value = |x: usize, y: usize| {
        let block = if (20..60).contains(&x) && (16..50).contains(&y) { 150.0 } else { 0.0 };
        let line = if x % 11 == 0 || y % 13 == 0 { 70.0 } else { 0.0 };
        let dots = if (x + y) % 2 == 0 && y > 54 { 30.0 } else { 0.0 };
        f64::min(block + line + dots + x as f64 * 0.4, 255.0)
    };
    (0..w * h).map(|i| if i % w < shift { value(0, i / w) } else { value(i % w - shift, i / w) }).collect()
}

/// The gray values as pixels: opaque gray for `Edge::Clamp`, white with the
/// value as alpha for `Edge::Transparent`.
fn gray_pixels(v: &[f64], w: usize, edge: Edge) -> Pixels {
    let data = v.iter().map(|&v| (v.round() as u32) * 0x0101_0101 | if edge == Edge::Clamp { 0xFF00_0000 } else { 0 }).collect();
    Pixels { width: w as u32, height: (v.len() / w) as u32, data }
}

/// A Gaussian of `v` in f64 with taps to 5 sigma: the blur as it should be.
fn exact_gaussian(v: &[f64], w: usize, sigma: f64, edge: Edge) -> Vec<f64> {
    let h = v.len() / w;
    let r = (5.0 * sigma).ceil() as i64 + 1;
    let weights: Vec<f64> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp()).collect();
    let total: f64 = weights.iter().sum();
    let pass = |v: &[f64], down: bool| -> Vec<f64> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                let read = |x: i64, y: i64| match edge {
                    Edge::Transparent if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 => 0.0,
                    _ => v[y.clamp(0, h as i64 - 1) as usize * w + x.clamp(0, w as i64 - 1) as usize],
                };
                (-r..=r).map(|k| weights[(k + r) as usize] * if down { read(x, y + k) } else { read(x + k, y) }).sum::<f64>() / total
            })
            .collect()
    };
    pass(&pass(v, false), true)
}

#[test]
fn blur_is_near_an_exact_gaussian() {
    for edge in [Edge::Transparent, Edge::Clamp] {
        for sigma in [1.5, 4.1, 6.7, 11.3, 20.0] {
            // A layer's picture has transparent room for the reach around it.
            // A backdrop is compared away from its edges (3 sigma): at the
            // edge the halving does not repeat one column without end.
            let reach = effect_cpu::blur_reach(sigma) as usize;
            let (room, (pw, ph)) = if edge == Edge::Transparent { (reach + 16, (96, 80)) } else { (0, (96 + 6 * sigma as usize, 80 + 6 * sigma as usize)) };
            let (w, h) = (pw + 2 * room, ph + 2 * room);
            let inner = test_picture(pw, ph, 0);
            let v: Vec<f64> = (0..w * h).map(|i| if (room..w - room).contains(&(i % w)) && (room..h - room).contains(&(i / w)) { inner[(i / w - room) * pw + i % w - room] } else { 0.0 }).collect();
            let want = exact_gaussian(&v, w, sigma as f64, edge);
            let got = effect_cpu::blur(&gray_pixels(&v, w, edge), sigma, edge);
            let away = if edge == Edge::Clamp { (3.0 * sigma).ceil() as usize } else { 0 };
            let shown = |i: usize| (away..w - away).contains(&(i % w)) && (away..h - away).contains(&(i / w));
            let errors: Vec<f64> = got.data.iter().zip(&want).enumerate().filter(|(i, _)| shown(*i)).map(|(_, (p, w))| ((p & 0xFF) as f64 - w).abs()).collect();
            let worst = errors.iter().copied().fold(0.0, f64::max);
            let rmse = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
            // 8 bits per pass: about half a step of rounding is all
            assert!(worst <= 2.0 && rmse < 0.6, "{edge:?}, sigma {sigma}: worst {worst:.2}, RMSE {rmse:.3}");
        }
    }
}

#[test]
fn a_bright_column_at_the_edge_of_a_backdrop_does_not_shine_into_it() {
    // dark, with one white column at the left edge: an endless band of it
    // would make the edge of the blur half white
    let (w, h) = (120, 40);
    let mut p = Pixels { width: w, height: h, data: vec![0xFF10_1010; (w * h) as usize] };
    for y in 0..h {
        p.data[(y * w) as usize] = WHITE;
    }
    for sigma in [9.0, 20.0, 40.0] {
        let b = effect_cpu::blur(&p, sigma, Edge::Clamp);
        let edge = b.pixel(0, h / 2) & 0xFF;
        assert!(edge < 0x40, "sigma {sigma}: the edge is {edge:#x}");
    }
}

#[test]
fn a_blur_changes_nothing_past_its_reach() {
    for sigma in [2.0, 4.1, 9.0, 20.0, 47.0] {
        let reach = effect_cpu::blur_reach(sigma) as usize;
        for start in [reach + 3, reach + 8] {
            // a bright column of 3 pixels at any place on the grid of the halving
            let w = 2 * start + 3;
            let mut p = Pixels::new(w as u32, w as u32);
            for y in 0..w {
                for x in start..start + 3 {
                    p.data[y * w + x] = WHITE;
                }
            }
            let b = effect_cpu::blur(&p, sigma, Edge::Transparent);
            let lit: Vec<usize> = (0..w).filter(|&x| b.pixel(x as u32, w as u32 / 2) != 0).collect();
            let (first, last) = (lit[0], *lit.last().unwrap());
            assert!(first + reach >= start && last <= start + 2 + reach, "sigma {sigma}: lit {first}..={last}, the column at {start}, reach {reach}");
        }
    }
}

#[test]
fn a_picture_moved_by_one_pixel_under_a_blur_gives_the_blur_moved() {
    // halved 2 and 3 times: the blocks of the halving do not show
    for sigma in [9.0, 20.0] {
        let (w, h) = (160, 80);
        let blurred = |shift| effect_cpu::blur(&gray_pixels(&test_picture(w, h, shift), w, Edge::Clamp), sigma, Edge::Clamp);
        let (a, b) = (blurred(0), blurred(1));
        let room = (2.0 * sigma) as u32;
        for y in room..h as u32 - room {
            for x in room..w as u32 - room - 1 {
                let (p, q) = (a.pixel(x, y) & 0xFF, b.pixel(x + 1, y) & 0xFF);
                assert!(p.abs_diff(q) <= 1, "sigma {sigma}: at {x},{y} {p} moved is {q}");
            }
        }
    }
}

#[test]
fn drop_shadow_is_drawn_under_the_picture_and_outside_the_bounds() {
    let bounds = Rect::new(40.0, 40.0, 20.0, 20.0);
    let shadow = |blur: f32| {
        let mut dl = DisplayList::new();
        dl.push_layer(Layer { filter: Some(filter([FilterOp::DropShadow { dx: 10.0, dy: 10.0, blur, color: 0xFF00_0000 }])), ..layer(bounds) });
        rect(&mut dl, 40.0, 40.0, 20.0, 20.0, RED);
        dl.pop_layer();
        render(&dl, 100, 100, WHITE)
    };
    let s = shadow(0.0);
    assert_eq!(s.pixel(45, 45), RED, "the picture is over its shadow");
    assert_eq!(s.pixel(55, 55), RED);
    assert_eq!(s.pixel(65, 65), 0xFF00_0000, "the shadow, moved by 10");
    assert_eq!(s.pixel(69, 69), 0xFF00_0000);
    assert_eq!(s.pixel(71, 65), WHITE);
    assert_eq!(s.pixel(45, 65), WHITE, "left of the shadow");
    let s = shadow(3.0);
    assert_eq!(s.pixel(45, 45), RED);
    assert_near(s.pixel(63, 63), 0xFF10_1010, 0x20, "dark in the middle of the shadow");
    let edge = channels(s.pixel(70, 60))[1];
    assert!((90..=165).contains(&edge), "about half at the shadow's edge: {edge}");
    assert_eq!(s.pixel(85, 60), WHITE, "out of reach");
}

#[test]
fn blend_modes_follow_the_w3c_formulas() {
    use BlendMode::*;
    let modes = [Normal, Multiply, Screen, Overlay, Darken, Lighten, ColorDodge, ColorBurn, HardLight, SoftLight, Difference, Exclusion, Hue, Saturation, Color, Luminosity, PlusLighter, SourceIn, SourceOut, Xor];
    // the formula on single channels
    let b = effect_cpu::blend_channel;
    assert_eq!((b(Multiply, 0.5, 0.5), b(Screen, 0.5, 0.5), b(Darken, 0.2, 0.7), b(Lighten, 0.2, 0.7)), (0.25, 0.75, 0.2, 0.7));
    assert_eq!((b(Difference, 0.2, 0.7), b(Exclusion, 0.5, 0.5), b(Overlay, 0.25, 0.5), b(HardLight, 0.5, 0.25)), (0.5, 0.5, 0.25, 0.25));
    assert_eq!((b(ColorDodge, 0.0, 1.0), b(ColorDodge, 0.25, 0.5), b(ColorBurn, 1.0, 0.0), b(ColorBurn, 0.75, 0.5)), (0.0, 0.5, 1.0, 0.5));
    assert!((b(SoftLight, 0.25, 0.75) - (0.25 + 0.5 * (0.5 - 0.25))).abs() < 1e-6 && (b(SoftLight, 0.5, 0.25) - 0.375).abs() < 1e-6);
    // the modes on whole colours: red at the luminosity of mid gray is cut
    // back along the line to its gray; gray takes no hue
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    let c = effect_cpu::blend_color;
    assert!(near(c(Luminosity, [1.0, 0.0, 0.0], [0.5, 0.5, 0.5]), [1.0, 0.2857, 0.2857]));
    assert!(near(c(Color, [0.5, 0.5, 0.5], [1.0, 0.0, 0.0]), [1.0, 0.2857, 0.2857]));
    assert!(near(c(Hue, [0.5, 0.5, 0.5], [1.0, 0.0, 0.0]), [0.5, 0.5, 0.5]));
    assert!(near(c(Saturation, [0.2, 0.4, 0.6], [0.5, 0.5, 0.5]), [0.362, 0.362, 0.362]));
    // the operators: half transparent black below
    let d = 0x8000_0000;
    assert_eq!(effect_cpu::blend(SourceIn, 0xFF00_00FF, d), 0x8000_0080);
    assert_eq!(effect_cpu::blend(SourceOut, 0xFF00_00FF, d), 0x7F00_007F);
    assert_eq!(effect_cpu::blend(Xor, 0xFF00_00FF, d), 0x7F00_007F);
    assert_eq!(effect_cpu::blend(PlusLighter, 0x8000_0080, d), 0xFF00_0080);
    // the renderer against the formula: an opaque and a half transparent
    // source over an opaque and a half transparent backdrop
    for mode in modes {
        for (src, below, clear) in [(0xFF40_C060u32, 0xFF80_40C0u32, WHITE), (0x8040_C060, 0xFF80_40C0, WHITE), (0xFFE0_2090, 0x8080_40C0, 0), (0xC0E0_2090, 0xFF30_D050, 0)] {
            let mut dl = DisplayList::new();
            rect(&mut dl, 0.0, 0.0, 40.0, 40.0, below);
            dl.push_layer(Layer { blend: mode, ..layer(Rect::new(10.0, 10.0, 20.0, 20.0)) });
            rect(&mut dl, 10.0, 10.0, 20.0, 20.0, src);
            dl.pop_layer();
            let s = render(&dl, 40, 40, clear);
            let premultiplied = |c: u32| effect_cpu::color_matrix_pixel(&ColorMatrix::opacity((c >> 24) as f32 / 255.0), c | 0xFF00_0000);
            let backdrop = effect_cpu::over(premultiplied(below), clear);
            assert_near(px(&s, 5, 5), backdrop, 1, "the backdrop");
            assert_near(px(&s, 20, 20), effect_cpu::blend(mode, premultiplied(src), backdrop), 2, &format!("{mode:?} {src:08X} on {below:08X}"));
        }
    }
    // normal is plain source-over
    assert_eq!(effect_cpu::blend(Normal, 0x8000_0080, 0xFFFF_FFFF), effect_cpu::over(0x8000_0080, 0xFFFF_FFFF));
}

#[test]
fn masks_multiply_the_layer_by_their_alpha() {
    let square = |x: f32, y: f32, w: f32, h: f32| Arc::new(Path::new(vec![PathVerb::MoveTo(x, y), PathVerb::LineTo(x + w, y), PathVerb::LineTo(x + w, y + h), PathVerb::LineTo(x, y + h), PathVerb::Close]));
    // a gradient from opaque (left) to transparent (right)
    let mut mask = DisplayList::new();
    let stops: Arc<[(f32, u32)]> = Arc::new([(0.0, 0xFF00_0000), (1.0, 0x0000_0000)]);
    let paint = Paint::Linear { x1: 10.0, y1: 0.0, x2: 110.0, y2: 0.0, stops, spread: Spread::Pad, transform: crate::IDENTITY };
    mask.path(square(10.0, 10.0, 100.0, 40.0), crate::IDENTITY, Some((paint, FillRule::NonZero)), None);
    let mut dl = DisplayList::new();
    dl.push_layer(Layer { mask: Some(Arc::new(mask)), ..layer(Rect::new(10.0, 10.0, 100.0, 40.0)) });
    rect(&mut dl, 10.0, 10.0, 100.0, 40.0, RED);
    dl.pop_layer();
    let s = render(&dl, 120, 60, WHITE);
    let green = |x: u32| channels(s.pixel(x, 30))[2];
    assert!(green(12) < 12 && (115..=140).contains(&green(60)) && green(107) > 240, "{} {} {}", green(12), green(60), green(107));
    assert!(s.pixel(60, 30) >> 16 == 0xFFFF, "red stays red, over white");
    assert_eq!(s.pixel(60, 5), WHITE);
    // a path (a triangle): inside the layer shows, outside it does not
    let mut mask = DisplayList::new();
    let triangle = Arc::new(Path::new(vec![PathVerb::MoveTo(10.0, 10.0), PathVerb::LineTo(110.0, 10.0), PathVerb::LineTo(10.0, 50.0), PathVerb::Close]));
    mask.path(triangle, crate::IDENTITY, Some((Paint::Solid(0xFF00_0000), FillRule::NonZero)), None);
    let mut dl = DisplayList::new();
    dl.push_layer(Layer { mask: Some(Arc::new(mask)), opacity: 0.5, ..layer(Rect::new(10.0, 10.0, 100.0, 40.0)) });
    rect(&mut dl, 10.0, 10.0, 100.0, 40.0, RED);
    dl.pop_layer();
    let s = render(&dl, 120, 60, WHITE);
    assert_near(s.pixel(20, 20), 0xFFFF_8080, 1, "inside the triangle, half opacity");
    assert_eq!(s.pixel(100, 45), WHITE, "outside the triangle");
}

#[test]
fn backdrop_filters_what_is_behind_the_rounded_box_only() {
    let scene = |filter: Filter, r: Rect, radius: f32| {
        let mut dl = DisplayList::new();
        rect(&mut dl, 100.0, 0.0, 100.0, 100.0, 0xFF00_0000);
        dl.backdrop(r, Radii::uniform(radius), filter, None);
        render(&dl, 200, 100, WHITE)
    };
    let s = scene(filter([FilterOp::Blur(4.0)]), Rect::new(50.0, 20.0, 100.0, 60.0), 16.0);
    let gray = |x: u32, y: u32| channels(s.pixel(x, y))[1];
    assert!((100..=155).contains(&gray(99, 50)) && (100..=155).contains(&gray(100, 50)), "the edge is soft inside the box: {} {}", gray(99, 50), gray(100, 50));
    assert!(gray(92, 50) > gray(99, 50) && gray(99, 50) > gray(107, 50));
    assert_eq!((s.pixel(99, 10), s.pixel(100, 10)), (WHITE, 0xFF00_0000), "sharp above the box");
    assert_eq!((s.pixel(60, 50), s.pixel(140, 50)), (WHITE, 0xFF00_0000), "far from the edge nothing changes");
    assert_eq!(s.pixel(151, 50), 0xFF00_0000);
    // the edge of the box repeats: no dark or light rim at its border
    let s = scene(filter([FilterOp::Blur(6.0)]), Rect::new(10.0, 20.0, 60.0, 60.0), 0.0);
    assert_eq!((s.pixel(10, 20), s.pixel(40, 50), s.pixel(69, 79)), (WHITE, WHITE, WHITE));
    // a colour filter, a rounded corner, and half a pixel at the box's edge
    let s = scene(filter([FilterOp::Color(ColorMatrix::invert(1.0))]), Rect::new(10.5, 20.0, 60.0, 60.0), 16.0);
    assert_eq!(s.pixel(40, 50), 0xFF00_0000, "white turned black");
    assert_eq!(s.pixel(11, 21), WHITE, "outside the round corner");
    assert_near(s.pixel(10, 50), 0xFF80_8080, 3, "half covered: half of each");
    assert_eq!(s.pixel(9, 50), WHITE);
    // on a transparent target the filtered pixels replace what was there
    let mut dl = DisplayList::new();
    rect(&mut dl, 0.0, 0.0, 40.0, 40.0, 0x80FF_0000);
    dl.backdrop(Rect::new(10.0, 10.0, 20.0, 20.0), Radii::uniform(0.0), filter([FilterOp::Color(ColorMatrix::opacity(0.5))]), None);
    let s = render(&dl, 40, 40, 0);
    assert_near(px(&s, 5, 5), 0x8080_0000, 1, "outside");
    assert_near(px(&s, 20, 20), 0x4040_0000, 1, "less opaque inside");
}

#[test]
fn a_backdrop_has_a_radius_for_each_corner() {
    // white turns black inside the shape: a wide ellipse top left, a
    // square corner top right, a circle bottom right
    let mut dl = DisplayList::new();
    let radii = Radii([[40.0, 20.0], [0.0, 0.0], [20.0, 20.0], [0.0, 0.0]]);
    dl.backdrop(Rect::new(10.0, 10.0, 100.0, 60.0), radii, filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    let s = render(&dl, 120, 80, WHITE);
    let black = 0xFF00_0000;
    assert_eq!((s.pixel(60, 40), s.pixel(108, 11), s.pixel(11, 68)), (black, black, black), "the middle and the square corners");
    // the ellipse: 20 pixels in from the left it is still far above its edge at the top
    assert_eq!((s.pixel(11, 11), s.pixel(22, 12), s.pixel(13, 16)), (WHITE, WHITE, WHITE), "outside the wide corner");
    assert_eq!((s.pixel(49, 12), s.pixel(11, 29), s.pixel(30, 20)), (black, black, black), "where the wide corner ends, and inside it");
    // the circle: its edge goes through (104.1, 64.1)
    assert_eq!((s.pixel(108, 68), s.pixel(101, 61)), (WHITE, black));
    // radii too large for the box get smaller by one factor, as for a styled box
    let mut dl = DisplayList::new();
    dl.backdrop(Rect::new(10.0, 10.0, 100.0, 60.0), Radii([[300.0, 300.0], [100.0, 100.0], [0.0, 0.0], [0.0, 0.0]]), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    let s = render(&dl, 120, 80, WHITE);
    // the left side has room for 60 of the 300: all radii times 0.2, so 60 and 20
    assert_eq!((s.pixel(85, 10), s.pixel(12, 30), s.pixel(108, 12), s.pixel(60, 69)), (black, WHITE, WHITE, black));
}

#[test]
fn layers_nest_and_work_inside_clips() {
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(0.0, 0.0, 50.0, 100.0), 0.0);
    dl.push_layer(Layer { opacity: 0.5, ..layer(Rect::new(10.0, 10.0, 80.0, 80.0)) });
    dl.push_layer(Layer { opacity: 0.5, ..layer(Rect::new(10.0, 10.0, 80.0, 40.0)) });
    rect(&mut dl, 10.0, 10.0, 80.0, 40.0, RED);
    dl.pop_layer();
    rect(&mut dl, 10.0, 50.0, 80.0, 40.0, RED);
    dl.pop_layer();
    dl.pop_clip();
    let s = render(&dl, 100, 100, WHITE);
    assert_near(s.pixel(30, 30), 0xFFFF_BFBF, 2, "a quarter");
    assert_near(s.pixel(30, 70), 0xFFFF_8080, 1, "a half");
    assert_eq!((s.pixel(60, 30), s.pixel(60, 70)), (WHITE, WHITE), "the clip cuts the layers");
    // a blurred layer cut by a clip is the same inside the clip as not cut
    let blurred = |clip: bool| {
        let mut dl = DisplayList::new();
        if clip {
            dl.push_clip(Rect::new(30.0, 0.0, 37.0, 100.0), 0.0);
        }
        dl.push_layer(Layer { filter: Some(filter([FilterOp::Blur(9.0)])), ..layer(Rect::new(13.0, 13.0, 70.0, 70.0)) });
        rect(&mut dl, 13.0, 13.0, 70.0, 70.0, BLUE);
        dl.pop_layer();
        render(&dl, 100, 100, WHITE)
    };
    let (cut, whole) = (blurred(true), blurred(false));
    for y in 0..100 {
        for x in 30..67 {
            assert_eq!(cut.pixel(x, y), whole.pixel(x, y), "at {x},{y}");
        }
    }
    assert_eq!(cut.pixel(20, 50), WHITE);
    assert_ne!(whole.pixel(20, 50), WHITE);
    // more threads, the same picture
    let threaded = render_with(&dl, 100, 100, WHITE, 0);
    assert_eq!(threaded.hash(), s.hash());
}

#[test]
fn a_layer_inside_a_rotation_turns_with_it() {
    let mut dl = DisplayList::new();
    // a quarter turn around (50, 50)
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 100.0, 0.0], false);
    dl.push_layer(Layer { opacity: 0.5, ..layer(Rect::new(20.0, 40.0, 60.0, 20.0)) });
    rect(&mut dl, 20.0, 40.0, 40.0, 20.0, RED);
    rect(&mut dl, 40.0, 40.0, 40.0, 20.0, BLUE);
    dl.pop_layer();
    dl.pop_transform();
    let s = render(&dl, 100, 100, WHITE);
    // the bar now runs down the middle: red on top, blue below
    assert_near(s.pixel(50, 30), 0xFFFF_8080, 2, "red");
    assert_near(s.pixel(50, 50), 0xFF80_80FF, 2, "the overlap is blue only");
    assert_near(s.pixel(50, 70), 0xFF80_80FF, 2, "blue");
    assert_eq!((s.pixel(30, 50), s.pixel(70, 50), s.pixel(50, 10)), (WHITE, WHITE, WHITE));
    // a transform inside a layer
    let mut dl = DisplayList::new();
    dl.push_layer(Layer { opacity: 0.5, ..layer(Rect::new(0.0, 0.0, 100.0, 100.0)) });
    dl.push_transform([0.0, 1.0, -1.0, 0.0, 100.0, 0.0], false);
    rect(&mut dl, 20.0, 40.0, 60.0, 20.0, RED);
    dl.pop_transform();
    dl.pop_layer();
    let s = render(&dl, 100, 100, WHITE);
    assert_near(s.pixel(50, 30), 0xFFFF_8080, 2, "turned inside the layer");
    assert_eq!(s.pixel(30, 50), WHITE);
}

/// The matrix of a card turned around the y axis through (100, 100), seen
/// from 300 pixels away.
fn card(degrees: f32) -> Matrix3d {
    mul3d(&translate3d(100.0, 100.0, 0.0), &mul3d(&perspective3d(300.0), &mul3d(&rotate3d(0.0, 1.0, 0.0, degrees), &translate3d(-100.0, -100.0, 0.0))))
}

/// The first and last row of column `x` that is not white.
fn column(s: &Surface, x: u32) -> Option<(u32, u32)> {
    let rows: Vec<u32> = (0..s.height()).filter(|y| s.pixel(x, *y) != WHITE).collect();
    Some((*rows.first()?, *rows.last()?))
}

#[test]
fn a_card_turned_in_perspective_is_smaller_on_its_far_side() {
    let m = card(50.0);
    let mut dl = DisplayList::new();
    dl.push_transform3d(m, true, false, false);
    rect(&mut dl, 50.0, 50.0, 100.0, 100.0, RED);
    dl.pop_transform();
    let s = render(&dl, 200, 200, WHITE);
    let h = homography(&m);
    let at = |x: f32, y: f32| map_point3d(&h, x, y).expect("in front of the eye");
    let (top_left, bottom_left, top_right, bottom_right) = (at(50.0, 50.0), at(50.0, 150.0), at(150.0, 50.0), at(150.0, 150.0));
    // the right side went away from the eye: it is shorter and nearer the middle
    assert!(bottom_left.1 - top_left.1 > 100.0 && bottom_right.1 - top_right.1 < 95.0, "{top_left:?} {bottom_left:?} {top_right:?} {bottom_right:?}");
    assert!(top_right.0 - top_left.0 < 70.0);
    let (left, right) = (column(&s, top_left.0 as u32 + 3).expect("left side"), column(&s, top_right.0 as u32 - 3).expect("right side"));
    assert!((left.0 as f32 - top_left.1).abs() < 3.0 && (left.1 as f32 - bottom_left.1).abs() < 3.0, "left {left:?}");
    assert!((right.0 as f32 - top_right.1).abs() < 3.0 && (right.1 as f32 - bottom_right.1).abs() < 3.0, "right {right:?}");
    assert!(left.1 - left.0 > right.1 - right.0 + 10);
    assert_eq!(column(&s, top_left.0 as u32 - 3), None);
    assert_eq!(column(&s, top_right.0 as u32 + 3), None);
    assert_eq!(s.pixel(100, 100), RED, "solid in the middle");
    // the matrix helpers agree with each other
    let back = invert_homography(&h).expect("not flat");
    let (x, y, w) = homography_point(&back, top_right.0, top_right.1);
    assert!((x / w - 150.0).abs() < 0.01 && (y / w - 50.0).abs() < 0.01);
    let inverse = invert3d(&m).expect("not flat");
    let product = mul3d(&m, &inverse);
    assert!(product.iter().zip(IDENTITY3D).all(|(a, b)| (a - b).abs() < 1e-4), "{product:?}");
    assert_eq!(to_2d(&from_2d(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0])), Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert!(!is_2d(&m) && is_2d(&translate3d(3.0, 4.0, 0.0)) && !is_2d(&translate3d(0.0, 0.0, 1.0)));
    // a matrix without perspective takes the sharp 2D way: the same picture
    // as the 2D transform
    let turn = [0.0, 1.0, -1.0, 0.0, 200.0, 0.0];
    let (mut a, mut b) = (DisplayList::new(), DisplayList::new());
    a.push_transform3d(from_2d(&turn), true, false, false);
    b.push_transform(turn, false);
    for dl in [&mut a, &mut b] {
        rect(dl, 50.0, 80.0, 100.0, 40.0, RED);
        dl.pop_transform();
    }
    assert_eq!(render(&a, 200, 200, WHITE).hash(), render(&b, 200, 200, WHITE).hash());
}

#[test]
fn a_hidden_backface_is_not_drawn() {
    let draw = |degrees: f32, hidden: bool| {
        let mut dl = DisplayList::new();
        dl.push_transform3d(card(degrees), true, hidden, false);
        rect(&mut dl, 50.0, 50.0, 60.0, 100.0, RED);
        rect(&mut dl, 110.0, 50.0, 40.0, 100.0, BLUE);
        dl.pop_transform();
        render(&dl, 200, 200, WHITE)
    };
    assert_eq!(draw(40.0, true).hash(), draw(40.0, false).hash(), "the front shows either way");
    for degrees in [120.0, 180.0, 240.0] {
        let hidden = draw(degrees, true);
        assert!(hidden.rows().all(|row| row.iter().all(|p| *p == WHITE)), "the back at {degrees} degrees is hidden");
    }
    // not hidden, the back shows mirrored: blue is on the left now
    let back = draw(180.0, false);
    assert_eq!((back.pixel(70, 100), back.pixel(130, 100)), (BLUE, RED));
    let back = draw(140.0, false);
    assert_eq!(channels(back.pixel(80, 100))[3], 0xFF, "blue on the left: {:08X}", back.pixel(80, 100));
    assert!(faces_away(&homography(&card(120.0))) && !faces_away(&homography(&card(60.0))));
}

#[test]
fn a_child_that_keeps_3d_is_not_made_flat_first() {
    let draw = |flatten: bool| {
        let mut dl = DisplayList::new();
        let parent = mul3d(&translate3d(100.0, 100.0, 0.0), &mul3d(&perspective3d(400.0), &rotate3d(0.0, 1.0, 0.0, 60.0)));
        dl.push_transform3d(parent, true, false, false);
        rect(&mut dl, -60.0, -60.0, 120.0, 10.0, BLUE);
        dl.push_transform3d(rotate3d(0.0, 1.0, 0.0, -60.0), flatten, false, false);
        rect(&mut dl, -40.0, -40.0, 80.0, 80.0, RED);
        dl.pop_transform();
        dl.pop_transform();
        render(&dl, 200, 200, WHITE)
    };
    // The child turns back by what the parent turned. Keeping 3D, the two
    // turns cancel: the child faces the eye at its full size.
    let kept = draw(false);
    assert_eq!((kept.pixel(63, 100), kept.pixel(137, 100), kept.pixel(100, 63), kept.pixel(100, 137)), (RED, RED, RED, RED));
    assert_eq!((kept.pixel(57, 100), kept.pixel(143, 100)), (WHITE, WHITE));
    // Made flat first, the child is squashed in the parent's plane and
    // then turned with it: much narrower.
    let flat = draw(true);
    assert_eq!(flat.pixel(100, 100), RED);
    assert_eq!((flat.pixel(75, 100), flat.pixel(125, 100)), (WHITE, WHITE));
    // the parent's own content is drawn in both, in the parent's plane
    assert_eq!(kept.pixel(100, 44), flat.pixel(100, 44));
    assert_ne!(kept.pixel(100, 44), WHITE);
}

#[test]
fn nested_lists_with_effects_draw_like_their_commands_copied_and_moved() {
    let mut inner = DisplayList::new();
    rect(&mut inner, 0.0, 0.0, 60.0, 60.0, 0xFF20_8040);
    inner.backdrop(Rect::new(10.0, 10.0, 30.0, 30.0), Radii::uniform(6.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    let mut mask = DisplayList::new();
    mask.rect(Rect::new(5.0, 5.0, 30.0, 50.0), 8.0, Fill::Solid(0xFF00_0000));
    inner.push_layer(Layer { opacity: 0.7, filter: Some(filter([FilterOp::Blur(2.0)])), mask: Some(Arc::new(mask)), blend: BlendMode::Multiply, ..layer(Rect::new(5.0, 5.0, 50.0, 50.0)) });
    rect(&mut inner, 5.0, 5.0, 50.0, 25.0, RED);
    rect(&mut inner, 5.0, 30.0, 50.0, 25.0, BLUE);
    inner.pop_layer();
    inner.push_transform3d(mul3d(&translate3d(30.0, 30.0, 0.0), &mul3d(&perspective3d(200.0), &mul3d(&rotate3d(1.0, 0.0, 0.0, 40.0), &translate3d(-30.0, -30.0, 0.0)))), true, false, false);
    rect(&mut inner, 40.0, 10.0, 15.0, 40.0, 0xFFFF_FF00);
    inner.pop_transform();
    let inner = Arc::new(inner);
    let mut dl = DisplayList::new();
    dl.list(inner.clone(), (20.0, 30.0));
    // and inside a transform, where the offset is a transform of its own
    dl.push_transform([0.5, 0.0, 0.0, 0.5, 100.0, 10.0], false);
    dl.list(inner, (8.0, 4.0));
    dl.pop_transform();
    let flat = dl.flatten();
    assert!(flat.cmds.iter().all(|c| !matches!(c, crate::Cmd::List { .. })));
    assert_eq!(flat.total_len(), dl.total_len() + 2, "one push and pop for the list inside the transform");
    let (a, b) = (render(&dl, 160, 100, WHITE), render(&flat, 160, 100, WHITE));
    for y in 0..100 {
        for x in 0..160 {
            assert_near(a.pixel(x, y), b.pixel(x, y), 1, &format!("at {x},{y}"));
        }
    }
    assert_ne!(a.pixel(50, 50), WHITE);
    // the box around everything a list draws
    let b = bounds_of(&dl.cmds).expect("it draws");
    assert!(b[0] <= 20.0 && b[1] <= 30.0 && b[2] >= 80.0 && b[3] >= 90.0, "{b:?}");
    assert_eq!(bounds_of(&[]), None);
}

#[test]
fn the_new_commands_do_not_make_a_command_larger() {
    // the path command is the largest one, before and after
    assert_eq!(size_of::<crate::Cmd>(), size_of::<(Arc<Path>, crate::Transform, Option<(Paint, FillRule)>, Option<(Paint, crate::StrokeStyle)>)>().next_multiple_of(8));
    assert!(size_of::<Layer>() <= 80 && size_of::<Matrix3d>() + 8 < size_of::<crate::Cmd>());
}

/// A wide blur near a small clip: the picture holds the bounds and the
/// clip with a little room, not the bounds grown by the whole reach; a
/// picture over the limit keeps the part around the clip.
#[test]
fn a_layer_picture_covers_what_can_show() {
    let blur = [FilterOp::Blur(2000.0)];
    let (bounds, cut) = ([10.0, 10.0, 50.0, 30.0], Some([0.0, 0.0, 64.0, 48.0]));
    let wide = effect_cpu::layer_rect(bounds, &blur, 1.0, cut).unwrap();
    let shown = effect_cpu::layer_rect_shown(bounds, &blur, 1.0, cut).unwrap();
    let area = |r: [i32; 4]| (r[2] - r[0]) as i64 * (r[3] - r[1]) as i64;
    assert!(area(shown) * 4 < area(wide), "{shown:?} against {wide:?}");
    assert!(shown[0] <= 0 && shown[1] <= 0 && shown[2] >= 64 && shown[3] >= 48, "the clip is inside: {shown:?}");
    // a huge box: at most 8192 pixels, with the clip inside
    let huge = effect_cpu::layer_rect_shown([-1e7, -1e7, 1e7, 1e7], &blur, 1.0, Some([0.0, 0.0, 128.0, 96.0])).unwrap();
    assert!(huge[2] - huge[0] <= 8192 && huge[3] - huge[1] <= 8192, "{huge:?}");
    assert!(huge[0] <= 0 && huge[1] <= 0 && huge[2] >= 128 && huge[3] >= 96, "{huge:?}");
}
