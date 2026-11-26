//! Draws colour glyphs of a font at several sizes, straight from the colour
//! glyph rasterizer: a quick look at one font file.
//!
//!   cargo run --release -p rf-render --example emoji_probe -- font.ttf out.png [text]

use rf_render::color_glyph::{ColorGlyphKey, rasterize};
use rf_render::Surface;
use rf_text::{Font, FontCollection};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(path), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: emoji_probe font.ttf out.png [text]");
        std::process::exit(2);
    };
    let text = args.next().unwrap_or_else(|| "\u{1F600}\u{2764}\u{1F44D}\u{1F308}\u{1F1E9}1".into());
    let mut fonts = FontCollection::new();
    let font = fonts.add(Font::from_bytes(std::fs::read(&path).expect("read the font")).expect("parse the font"));
    let f = fonts.get(font).unwrap();
    let sizes = [12.0f32, 16.0, 24.0, 48.0, 109.0, 160.0];
    let (w, h) = (text.chars().count() as u32 * 170 + 20, sizes.iter().map(|s| *s as u32 + 16).sum::<u32>() + 20);
    let mut target = Surface::new(w, h);
    target.clear(0xFF30_3438);
    let mut y = 10;
    for size in sizes {
        let base = y + size as i32;
        let mut x = 10;
        for ch in text.chars() {
            let Some(glyph) = f.glyph_id(ch) else { continue };
            let key = ColorGlyphKey { font, glyph, size: size.to_bits(), color: 0xFFFF_FFFF };
            if let Some(m) = rasterize(&fonts, &key, 4096) {
                let (pixels, stride) = target.pixels_mut();
                for my in 0..m.height as i32 {
                    for mx in 0..m.width as i32 {
                        let (tx, ty) = (x + m.offset[0] + mx, base + m.offset[1] + my);
                        if tx < 0 || ty < 0 || tx >= w as i32 || ty >= h as i32 {
                            continue;
                        }
                        let src = m.pixels[(my * m.width as i32 + mx) as usize];
                        let dst = &mut pixels[(ty as u32 * stride + tx as u32) as usize];
                        let keep = 255 - (src >> 24);
                        let over = |shift: u32| ((src >> shift) & 0xFF) + ((*dst >> shift) & 0xFF) * keep / 255;
                        *dst = over(24) << 24 | over(16) << 16 | over(8) << 8 | over(0);
                    }
                }
            } else {
                println!("size {size}: no colour glyph for U+{:X} ({:?})", ch as u32, f.glyph_kind(glyph));
            }
            x += (size * 1.3) as i32 + 4;
        }
        y += size as i32 + 16;
    }
    target.write_png(std::path::Path::new(&out)).expect("write the png");
    println!("wrote {out}");
}
