//! The SVG suite (`svg_cases.rs`) on a GPU backend against fatmap: every
//! file must give the same picture. SVG groups are effect layers, so this
//! also checks masks, clips, filters and blend modes as SVG makes them.
//! Skipped (with a note) on machines without a GPU for the backend.

mod common;
mod svg_cases;

use common::{Limits, compare, compare_on, renderer};
use rf_render::svg::{DrawEnv, Picture, TextFonts};
use rf_render::{DisplayList, Rect};
use rf_text::{Font, FontCollection};

#[test]
fn svg_suite_matches_fatmap() {
    let Some(mut gpu) = renderer() else { return };
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let font = fonts.add(Font::from_bytes(data).unwrap());
    let var = |name: &str| (name == "--accent").then(|| "#e0a000".to_string());
    for (name, src) in svg_cases::cases() {
        let picture = Picture::parse(&src).unwrap();
        picture.prepare_text(&TextFonts { fonts: &fonts, sans: font, mono: font });
        let env = DrawEnv { current_color: 0xff20_60c0, opacity: 1.0, var: &var };
        let mut dl = DisplayList::new();
        // a background, so layers blend over something
        dl.rect(Rect::new(0.0, 0.0, 96.0, 96.0), 0.0, rf_render::Fill::Solid(0xffff_ffff));
        picture.draw(&mut dl, Rect::new(0.0, 0.0, 96.0, 96.0), &env);
        // paths are rasterized on the CPU on both sides; blurs and image
        // filtering differ a little at the edges
        let limits = Limits { exact: 4, edge_fraction: 0.06, worst: 96 };
        compare(&mut gpu, &format!("svg-{name}"), &dl, &fonts, 96, 96, 1.0, limits);
    }
}

/// `vector-effect: non-scaling-stroke` in a picture that is drawn smaller
/// than its viewBox (640 units at 64 px, as in a React port): the stroke
/// is 3 px wide on screen, as in Chromium, not 0.3 px. The GPU draws what
/// fatmap draws.
#[test]
fn non_scaling_stroke_keeps_its_width_in_px() {
    let src = r##"<svg viewBox="0 0 640 638" overflow="visible"><path d="M0 0H640V226L276 638V420H0Z" fill="#000" stroke="#fff" stroke-width="3" paint-order="stroke" vector-effect="non-scaling-stroke" stroke-linejoin="miter"/><path d="M100 100H200" stroke="#f00" stroke-width="3"/></svg>"##;
    let picture = Picture::parse(src).unwrap();
    let draw = |size: f32| {
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 80.0, 80.0), 0.0, rf_render::Fill::Solid(0xff22_2222));
        picture.draw(&mut dl, Rect::new(8.0, 8.0, size, size), &DrawEnv::plain(0xffff_ffff, 1.0));
        dl
    };
    // the path is scaled by 0.1, so a stroke of 3 px is 30 units wide; the
    // stroke without the vector effect scales: 3 units, 0.3 px
    let outline = rf_render::svg::outline_of(&draw(64.0));
    assert!(outline.contains("stroke #ffffffff 30"), "{outline}");
    assert!(outline.contains("stroke #ffff0000 3"), "{outline}");
    // at 32 px the line is still 3 px
    assert!(rf_render::svg::outline_of(&draw(32.0)).contains("stroke #ffffffff 60"));
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    for scale in [1.0, 2.0] {
        let size = (80.0 * scale) as u32;
        let limits = Limits { exact: 4, edge_fraction: 0.06, worst: 96 };
        compare(&mut gpu, &format!("svg-non-scaling-{scale}"), &draw(64.0), &fonts, size, size, scale, limits);
    }
}

/// Luminance masks whose picture has shapes over shapes (a black hole in
/// a white rect), on groups with transforms and with a clip path: the
/// mask's picture is drawn in a layer whose filter turns luminance into
/// alpha, inside the mask of the group's layer.
#[test]
fn svg_masks_with_holes_match_fatmap() {
    let Some(mut gpu) = renderer() else { return };
    let fonts = FontCollection::new();
    let ring = r##"<svg viewBox="0 0 100 100"><defs><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><circle cx="50" cy="50" r="20" fill="#000"/></mask></defs><rect width="100" height="100" fill="#c33"/><g mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>"##;
    let placed = r##"<svg viewBox="0 0 100 100"><defs><mask id="m" maskUnits="userSpaceOnUse" x="-10" y="-10" width="120" height="120"><rect x="-10" y="-10" width="120" height="120" fill="#fff"/><g fill="#000" transform="translate(50 50) rotate(30) scale(20)"><circle r="1" transform="translate(.3 0)"/></g></mask></defs><g mask="url(#m)"><circle r="1" fill="#36c" transform="translate(50 50) scale(40)"/></g></svg>"##;
    let clipped = r##"<svg viewBox="0 0 100 100"><defs><clipPath id="a"><rect x="-0.5" y="-0.5" width="1" height="1" transform="translate(50 50) scale(70 90)"/></clipPath><mask id="m"><rect width="100" height="100" fill="#888"/><circle cx="50" cy="50" r="20" fill="#000"/></mask></defs><rect width="100" height="100" fill="red"/><g clip-path="url(#a)" mask="url(#m)"><circle cx="50" cy="50" r="40" fill="#fff"/></g></svg>"##;
    let var = |_: &str| None;
    for (name, src) in [("ring", ring), ("placed", placed), ("clipped", clipped)] {
        let picture = Picture::parse(src).unwrap();
        let env = DrawEnv { current_color: 0xff00_0000, opacity: 1.0, var: &var };
        let mut dl = DisplayList::new();
        dl.rect(Rect::new(0.0, 0.0, 96.0, 96.0), 0.0, rf_render::Fill::Solid(0xff44_4444));
        picture.draw(&mut dl, Rect::new(0.0, 0.0, 96.0, 96.0), &env);
        let limits = Limits { exact: 4, edge_fraction: 0.06, worst: 96 };
        compare(&mut gpu, &format!("svg-mask-{name}"), &dl, &fonts, 96, 96, 1.0, limits);
    }
}

/// The icons of the showcase's "Icons styled by CSS" (lucide-style:
/// `stroke="currentColor"`, round caps and joins): `stroke-width`,
/// `fill` and `stroke-dasharray` from CSS, a `stroke-width` transition
/// and a `stroke-dashoffset` animation. At 1, 1.25, 1.5 and 2 device
/// pixels per layout pixel, at rest and in the middle of the motion:
///
/// - the GPU draws what fatmap draws;
/// - each icon is smooth: its edges have pixels of part coverage (an
///   aliased picture has none: each pixel is the stroke or the background);
/// - an icon whose CSS value is the one in its file has the pixels of the
///   same icon without CSS.
#[test]
fn css_styled_icons_are_smooth_and_match_fatmap() {
    let mut gpu = renderer();
    let bell = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4z M10 20a2 2 0 0 0 4 0"/></svg>"#;
    let heart = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 14c1.5-1.5 3-3.2 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.8 0-3 .5-4.5 2-1.5-1.5-2.7-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4 3 5.5l7 7Z"/></svg>"#;
    let check = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M8 12.5l2.8 2.8L16.5 9"/></svg>"#;
    // (cells 40 layout pixels apart: whole device pixels at every scale here,
    // so two icons in two cells sit on the pixel grid the same way)
    let css = ".row { flex-direction: row; padding: 3.3 0 0 5.6; background-color: #1f2125; color: #c0caf5 }
        .cell { width: 40; height: 40; justify-content: center; align-items: center }
        .cell > svg { width: 22; height: 22 }
        .same { stroke-width: 2 }
        .thin { stroke-width: 1.5 }
        .wide { stroke-width: 3 }
        .cell > svg.big { width: 34; height: 34; stroke-width: 1 }
        .filled { fill: currentColor; color: #f7768e }
        .grow { stroke-width: 1.5; transition: stroke-width 200ms linear }
        .grow.on { stroke-width: 2.5 }
        .drawn { stroke-width: 2.5; stroke-dasharray: 60; animation: draw 1s linear both }
        @keyframes draw { from { stroke-dashoffset: 60 } to { stroke-dashoffset: 0 } }";
    let cells = [("plain", "", bell), ("same", "same", bell), ("thin", "thin", bell), ("wide", "wide", bell), ("big", "big", bell), ("filled", "filled", heart), ("grow", "grow", bell), ("drawn", "drawn", check)];
    let mut markup = String::from(r#"<box class="row">"#);
    for (id, class, src) in cells {
        markup.push_str(&format!(r#"<box class="cell"><svg id="{id}" class="{class}" src='{src}'/></box>"#));
    }
    markup.push_str("</box>");
    let (w, h) = (cells.len() as f32 * 40.0 + 12.0, 48.0);
    let mut ui = renderfi::Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet("icons", css).unwrap();
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(w, h);
    assert!(ui.take_warnings().is_empty());
    let grow = ui.find("grow").unwrap();
    // (at rest; the transition at its start, the dash half way; the
    // transition half way; both done)
    for (time, moving) in [(0.0, false), (0.5, true), (0.6, true), (2.0, false)] {
        if time == 0.5 {
            ui.set_class(grow, "on", true).unwrap();
        }
        ui.set_time(time);
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            ui.set_pixel_scale(scale);
            let boxes: Vec<(&str, Rect)> = cells.iter().map(|c| (c.0, ui.screen_rect(ui.find(c.0).unwrap()).unwrap())).collect();
            let (dl, fonts) = ui.prepare_frame(w, h);
            let (pw, ph) = ((w * scale).round() as u32, (h * scale).round() as u32);
            let name = format!("svg-css-icons-{time}-{scale}");
            let mut cpu = rf_render::Surface::new(pw, ph);
            rf_render::FatmapRenderer::new(0).render(dl, fonts, &mut cpu, scale, 0xFF00_0000);
            let got = gpu.as_mut().map(|g| {
                // paths are drawn by fatmap on both sides, placed at a quarter of a pixel on the GPU
                let limits = Limits { exact: 4, edge_fraction: 0.06, worst: 96 };
                compare_on(g, &name, dl, fonts, pw, ph, scale, 0xFF00_0000, limits).1
            });
            for (id, r) in &boxes {
                for (side, s) in std::iter::once(("cpu", &cpu)).chain(got.as_ref().map(|g| ("gpu", g))) {
                    let (edge, part) = edges(s, r, scale);
                    // (a dash at the start of its animation draws nothing)
                    if edge == 0 && *id == "drawn" && time == 0.0 {
                        continue;
                    }
                    assert!(edge > 20, "{name} {side} {id}: the icon shows ({edge} pixels at its edge)");
                    assert!(part as f32 > 0.4 * edge as f32, "{name} {side} {id}: edges are smooth ({part} of {edge} pixels in between)");
                }
            }
            // the CSS value that the file has: the same pixels as without CSS
            if !moving {
                let at = |id: &str| boxes.iter().find(|b| b.0 == id).unwrap().1;
                for (side, s) in std::iter::once(("cpu", &cpu)).chain(got.as_ref().map(|g| ("gpu", g))) {
                    let (a, b) = (crop(s, &at("plain"), scale), crop(s, &at("same"), scale));
                    // (the two cells are 40 layout pixels apart: in floats
                    // their fractions of a pixel may differ in the last bit)
                    let channel = |p: u32, q: u32| (0..4).map(|c| ((p >> (c * 8)) & 0xFF).abs_diff((q >> (c * 8)) & 0xFF)).max().unwrap();
                    let worst = a.iter().zip(&b).map(|(&p, &q)| channel(p, q)).max().unwrap_or(0);
                    assert!(a.len() == b.len() && worst <= 4, "{name} {side}: stroke-width from CSS = from the file (worst difference {worst})");
                }
            }
        }
    }
}

/// The pixels of `r` (layout pixels), one pixel larger on each side.
fn crop(s: &rf_render::Surface, r: &Rect, scale: f32) -> Vec<u32> {
    let (x0, y0) = (((r.x * scale).floor() as u32).saturating_sub(1), ((r.y * scale).floor() as u32).saturating_sub(1));
    let (x1, y1) = (((r.x + r.width) * scale).ceil() as u32 + 1, ((r.y + r.height) * scale).ceil() as u32 + 1);
    (y0..y1.min(s.height())).flat_map(|y| (x0..x1.min(s.width())).map(move |x| s.pixel(x, y))).collect()
}

/// In the box `r`: the pixels at the edge of the icon (they differ from
/// the background, its top left corner, and a pixel next to them does
/// not), and those of them that are part of the way to the icon's colour
/// (under 90% of the largest difference). An aliased picture has no such
/// pixels: each one is the icon or the background.
fn edges(s: &rf_render::Surface, r: &Rect, scale: f32) -> (usize, usize) {
    let (x0, y0) = ((r.x * scale).floor() as i64 - 1, (r.y * scale).floor() as i64 - 1);
    let (x1, y1) = (((r.x + r.width) * scale).ceil() as i64 + 1, ((r.y + r.height) * scale).ceil() as i64 + 1);
    let bg = s.pixel(x0 as u32, y0 as u32);
    let diff = |x: i64, y: i64| {
        let p = s.pixel(x.clamp(x0, x1 - 1) as u32, y.clamp(y0, y1 - 1) as u32);
        (0..3).map(|c| ((p >> (c * 8)) & 0xFF).abs_diff((bg >> (c * 8)) & 0xFF)).max().unwrap()
    };
    let most = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| diff(x, y)).max().unwrap_or(0);
    let lit = |x: i64, y: i64| diff(x, y) * 10 > most;
    let (mut edge, mut part) = (0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            if lit(x, y) && !(lit(x - 1, y) && lit(x + 1, y) && lit(x, y - 1) && lit(x, y + 1)) {
                edge += 1;
                part += (diff(x, y) * 10 < most * 9) as usize;
            }
        }
    }
    (edge, part)
}
