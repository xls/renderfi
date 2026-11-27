//! The SVG suite: small files, one per feature
//! (`crates/rf-render/tests/gpu/svg_cases.rs`), drawn with fatmap. Each
//! one has a golden text (the parsed picture and the display list) and a
//! pixel hash in `tests/golden/svg/`. The GPU backends draw the same files
//! and compare with fatmap (`crates/rf-render/tests/gpu/svg.rs`).
//!
//! Run with `RF_BLESS=1` to accept new output (see `rf_testkit::Golden`).

#[path = "../../rf-render/tests/gpu/svg_cases.rs"]
mod cases;

use renderfi::{DisplayList, FatmapRenderer, FontCollection, Rect, Surface};
use rf_render::svg::{DrawEnv, Picture, TextFonts};
use rf_testkit::Golden;
use std::fmt::Write;
use std::path::PathBuf;

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden/svg"), here.join("../../out/golden/svg"))
}

fn fonts() -> (FontCollection, renderfi::FontId) {
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let id = fonts.add(renderfi::Font::from_bytes(data).unwrap());
    (fonts, id)
}

fn n(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { "0".into() } else { format!("{r}") }
}

fn paint(p: &rf_svg::Paint) -> String {
    match p {
        rf_svg::Paint::Color(c) => format!("#{c:08x}"),
        rf_svg::Paint::CurrentColor => "currentColor".into(),
        rf_svg::Paint::Linear { stops, .. } => format!("linear({} stops)", stops.len()),
        rf_svg::Paint::Radial { stops, .. } => format!("radial({} stops)", stops.len()),
        rf_svg::Paint::Var { name, fallback } => format!("var({name}{})", fallback.as_deref().map(|f| format!(", {}", paint(f))).unwrap_or_default()),
    }
}

/// The picture as indented lines: what each node is and its main values.
fn dump(nodes: &[rf_svg::Node], depth: usize, out: &mut String) {
    for node in nodes {
        let pad = "  ".repeat(depth);
        match node {
            rf_svg::Node::Shape(it) => {
                let t = it.transform.map(n).join(" ");
                let _ = write!(out, "{pad}shape {} cmds [{t}]", it.path.len());
                if let Some(f) = &it.fill {
                    let _ = write!(out, " fill {}", paint(f));
                }
                if let Some(s) = &it.stroke {
                    let _ = write!(out, " stroke {} {}", paint(&s.paint), n(s.width));
                }
                if it.opacity < 1.0 {
                    let _ = write!(out, " opacity {}", n(it.opacity));
                }
                if it.stroke_first {
                    out.push_str(" stroke-first");
                }
                out.push('\n');
            }
            rf_svg::Node::Group(g) => {
                let b = g.bounds.map(n).join(" ");
                let _ = write!(out, "{pad}group [{b}] opacity {}", n(g.opacity));
                if g.blend != rf_svg::BlendMode::Normal {
                    let _ = write!(out, " {:?}", g.blend);
                }
                if !g.filter.is_empty() {
                    let _ = write!(out, " filter {:?}", g.filter);
                }
                out.push('\n');
                if let Some(m) = &g.mask {
                    let _ = writeln!(out, "{pad}  mask{}{}", if m.luminance { " luminance" } else { "" }, m.as_rect().map(|r| format!(" rect [{}]", r.map(n).join(" "))).unwrap_or_default());
                    dump(&m.nodes, depth + 2, out);
                }
                dump(&g.children, depth + 1, out);
            }
            rf_svg::Node::Image(i) => {
                let _ = writeln!(out, "{pad}image {} bytes [{}] align {:?} slice {}", i.data.len(), i.rect.map(n).join(" "), i.align, i.slice);
            }
            rf_svg::Node::Text(t) => {
                let _ = writeln!(out, "{pad}text {:?}", t.anchor);
                for s in &t.spans {
                    let _ = writeln!(out, "{pad}  {:?} at {:?},{:?} size {} weight {}", s.text, s.x, s.y, n(s.font_size), s.weight);
                }
            }
        }
    }
}

/// Draw a case 2 x as large as its 48 units, on white.
fn draw(src: &str, fonts: &FontCollection, font: renderfi::FontId) -> (String, DisplayList, Surface) {
    let svg = rf_svg::parse(src).unwrap();
    let mut text = String::new();
    dump(&svg.nodes, 0, &mut text);
    let picture = Picture::new(&svg);
    picture.prepare_text(&TextFonts { fonts, sans: font, mono: font });
    let var = |name: &str| (name == "--accent").then(|| "#e0a000".to_string());
    let env = DrawEnv { current_color: 0xff20_60c0, opacity: 1.0, var: &var };
    let mut dl = DisplayList::new();
    picture.draw(&mut dl, Rect::new(0.0, 0.0, 96.0, 96.0), &env);
    text.push_str("--- display list\n");
    text.push_str(&rf_render::svg::outline_of(&dl));
    let mut surface = Surface::new(96, 96);
    FatmapRenderer::new(1).render(&dl, fonts, &mut surface, 1.0, 0xffff_ffff);
    (text, dl, surface)
}

#[test]
fn every_case_matches_its_golden() {
    let (fonts, font) = fonts();
    let g = golden();
    let mut failed = Vec::new();
    for (name, src) in cases::cases() {
        let (text, _, surface) = draw(&src, &fonts, font);
        let check = g.check(name).text("txt", &text).hash(&surface);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check.finish())).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "these SVG goldens differ: {failed:?}");
}

/// The features draw something: no case is blank.
#[test]
fn every_case_draws_something() {
    let (fonts, font) = fonts();
    for (name, src) in cases::cases() {
        let (_, _, surface) = draw(&src, &fonts, font);
        let blank = surface.rows().all(|r| r.iter().all(|&p| p == 0xffff_ffff));
        assert!(!blank, "{name} draws nothing");
    }
}

/// The host's custom property reaches a `var()` paint, and the fallback
/// is used without it.
#[test]
fn css_variables_come_from_the_host() {
    let src = r#"<svg viewBox="0 0 2 1"><rect width="1" height="1" style="fill: var(--accent, #0000ff)"/><rect x="1" width="1" height="1" style="fill: var(--nothing, #00ff00)"/></svg>"#;
    let picture = Picture::parse(src).unwrap();
    let colors = |var: &dyn Fn(&str) -> Option<String>| {
        let env = DrawEnv { current_color: 0xff00_0000, opacity: 1.0, var };
        let mut dl = DisplayList::new();
        picture.draw(&mut dl, Rect::new(0.0, 0.0, 20.0, 10.0), &env);
        let mut s = Surface::new(20, 10);
        FatmapRenderer::new(1).render(&dl, &FontCollection::new(), &mut s, 1.0, 0);
        (s.pixel(5, 5), s.pixel(15, 5))
    };
    assert_eq!(colors(&|_| None), (0xff00_00ff, 0xff00_ff00));
    assert_eq!(colors(&|n| (n == "--accent").then(|| "#ff0000".into())), (0xffff_0000, 0xff00_ff00));
    assert_eq!(colors(&|n| (n == "--accent").then(|| "currentColor".into())), (0xff00_0000, 0xff00_ff00));
}
