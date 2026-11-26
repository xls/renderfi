//! Prints the glyphs a text is laid out into: font, glyph, cluster, x.
//!
//!   cargo run -p rf-text --example shape_probe -- "text" font.ttf [more fonts]
//!
//! The first font is the text font; the others are the fallback chain.
//! With `--system` the installed fonts are used too.

use rf_text::{Font, FontCollection, FontId, LayoutOptions, Span, TextStyle, layout};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let system = args.iter().position(|a| a == "--system").map(|i| args.remove(i)).is_some();
    if args.len() < 2 {
        eprintln!("usage: shape_probe \"text\" font.ttf [fallback fonts] [--system]");
        std::process::exit(2);
    }
    let mut fonts = FontCollection::new();
    let ids: Vec<FontId> = args[1..].iter().map(|p| fonts.add(Font::from_bytes(std::fs::read(p).expect("read")).expect("parse"))).collect();
    fonts.set_fallbacks(ids);
    if system {
        fonts.enable_system_fonts();
    }
    let l = layout(&fonts, &[Span { text: &args[0], style: TextStyle { size: 20.0, ..Default::default() } }], &LayoutOptions::default());
    for g in &l.glyphs {
        let name = fonts.get(g.font).and_then(|f| f.family_name()).unwrap_or_default();
        let flag = |bit: u32, s: &'static str| if g.font.0 & bit != 0 { s } else { "" };
        println!(
            "cluster {:3}  x {:7.2}  glyph {:5}  {name}{}{}{}{}",
            g.cluster,
            g.x,
            g.glyph.0,
            flag(FontId::COLOR, " [colour]"),
            flag(FontId::SYSTEM, " [system]"),
            flag(FontId::BOLD, " [bold]"),
            flag(FontId::OBLIQUE, " [oblique]"),
        );
    }
    println!("width {:.2}, height {:.2}, {} lines", l.width, l.height, l.lines.len());
}
