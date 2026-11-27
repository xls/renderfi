//! A probe for text quality: small text in a few sizes and styles, light on
//! dark and dark on light, drawn by the CPU backend.
//!
//! `cargo run --release -p rf-render --example text_probe -- out.png [scale] [mode] [zoom x y w h]`
//! writes `out.png` and `out.3x.png` (3x zoom, no smoothing). With the last
//! five numbers the zoomed image is that part of the picture at that zoom.
//!
//! Modes: `gray` (default: hinted, gray smoothing), `lcd`, `bgr`, `vrgb`
//! (LCD stripe orders), `none` (on/off pixels), `unhinted` (gray, no
//! hinting) and `plain` (no hinting, no contrast: the outlines as they are).

use rf_render::{DisplayList, FatmapRenderer, Fill, GlyphInstance, Rect, Smoothing, SubpixelOrder, Surface, TextRender};
use rf_text::{Font, FontCollection, FontId, LayoutOptions, Span, TextStyle};
use std::path::Path;

const LINES: [&str; 3] = [
    "The quick brown fox jumps over the lazy dog 0123456789",
    "Extrude Bevel Inset Loop Cut — Viewport Shading: Solid",
    "HEIGHT minimum illegal fjord wxyz {}[]() #&@ e=mc²",
];

/// The part `[x, y, w, h]` of `s`, every pixel `k` times as large.
fn zoom(s: &Surface, k: u32, part: [u32; 4]) -> Surface {
    let [x0, y0, w, h] = part;
    let (w, h) = (w.min(s.width() - x0), h.min(s.height() - y0));
    let mut out = Surface::new(w * k, h * k);
    let rows: Vec<Vec<u32>> = s.rows().map(<[u32]>::to_vec).collect();
    let (pixels, stride) = out.pixels_mut();
    for (y, row) in pixels.chunks_mut(stride as usize).enumerate() {
        for (x, p) in row.iter_mut().take((w * k) as usize).enumerate() {
            *p = rows[(y0 + y as u32 / k) as usize][(x0 + x as u32 / k) as usize];
        }
    }
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "text_probe.png".into());
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let base = TextRender::default();
    let lcd = |order| TextRender { smoothing: Smoothing::Lcd(order), ..base };
    let render = match args.next().as_deref().unwrap_or("gray") {
        "gray" => base,
        "lcd" => lcd(SubpixelOrder::Rgb),
        "bgr" => lcd(SubpixelOrder::Bgr),
        "vrgb" => lcd(SubpixelOrder::VRgb),
        "none" => TextRender { smoothing: Smoothing::None, ..base },
        "unhinted" => TextRender { hint: false, ..base },
        "plain" => TextRender { hint: false, contrast: 0.0, ..base },
        other => panic!("unknown mode {other}"),
    };
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/");
    let mut fonts = FontCollection::new();
    let mut load = |name: &str| fonts.add(Font::from_bytes(std::fs::read(format!("{dir}{name}")).unwrap()).unwrap());
    let faces: [FontId; 3] = [load("NotoSans-Regular.ttf"), load("NotoSans-Bold.ttf"), load("NotoSansMono-Regular.ttf")];

    let (w, block) = (330.0, 190.0);
    let mut dl = DisplayList::new();
    for (half, (bg, fg)) in [(0xFF1E_1F22u32, 0xFFE6_E6E6u32), (0xFFF4_F4F4, 0xFF1A_1A1A)].into_iter().enumerate() {
        let top = half as f32 * block;
        dl.rect(Rect::new(0.0, top, w, block), 0.0, Fill::Solid(bg));
        let mut y = top + 6.0;
        for font in faces {
            for (i, size) in [11.0f32, 12.0, 13.0].into_iter().enumerate() {
                let style = TextStyle { font, size, line_height: 1.4, letter_spacing: 0.0, color: fg, ..TextStyle::default() };
                let t = rf_text::layout(&fonts, &[Span { text: LINES[i], style }], &LayoutOptions::default());
                // odd offsets: text in a real UI does not start on whole pixels
                let (ox, oy) = (8.0 + 0.3 * i as f32, y + 0.4 * i as f32);
                let glyphs = t.glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: ox + g.x, y: oy + g.y, size: g.size });
                dl.glyphs_with(fg, glyphs.collect(), render);
                y += t.height + 2.0;
            }
        }
    }
    let (dw, dh) = ((w * scale).ceil() as u32, (2.0 * block * scale).ceil() as u32);
    let mut surface = Surface::new(dw, dh);
    FatmapRenderer::new(1).render(&dl, &fonts, &mut surface, scale, 0xFF00_0000);
    surface.write_png(Path::new(&out)).unwrap();
    let numbers: Vec<u32> = args.filter_map(|s| s.parse().ok()).collect();
    let (k, part) = match numbers[..] {
        [k, x, y, w, h] => (k, [x, y, w, h]),
        _ => (3, [0, 0, dw, dh]),
    };
    let big = Path::new(&out).with_extension(format!("{k}x.png"));
    zoom(&surface, k, part).write_png(&big).unwrap();
    println!("wrote {out} and {}", big.display());
}
