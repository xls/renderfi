//! CFF outline tests on the system Noto Sans CJK font (CID-keyed CFF in a .ttc).
//! Expected values come from an independent stdlib-only Python CFF reader.
//! The tests skip (with a note) when the font is not installed.

mod common;
use common::*;
use rf_text::*;

const CJK: &str = "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc";

fn cjk() -> Option<Font> {
    match std::fs::read(CJK) {
        Ok(d) => Some(Font::from_collection(d, 0).expect("parse Noto Sans CJK")),
        Err(_) => {
            println!("note: {CJK} not found, skipping CFF test");
            None
        }
    }
}

/// Counts contours and segments; bounding box over all points (control points too).
#[derive(Default)]
struct Stats {
    contours: usize,
    segments: usize,
    cubics: usize,
    open: bool,
    bbox: Option<(f32, f32, f32, f32)>,
}

impl Stats {
    fn pt(&mut self, x: f32, y: f32) {
        let b = self.bbox.get_or_insert((x, y, x, y));
        *b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    }
}

impl OutlineSink for Stats {
    fn move_to(&mut self, x: f32, y: f32) {
        assert!(!self.open, "move_to inside an open contour");
        self.open = true;
        self.contours += 1;
        self.pt(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        assert!(self.open);
        self.segments += 1;
        self.pt(x, y);
    }
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
        panic!("CFF outlines have no quadratic curves");
    }
    fn cubic_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        assert!(self.open);
        self.segments += 1;
        self.cubics += 1;
        self.pt(a, b);
        self.pt(c, d);
        self.pt(x, y);
    }
    fn close(&mut self) {
        assert!(self.open);
        self.open = false;
    }
}

/// head.xMin, yMin, xMax, yMax of face 0.
const FONT_BBOX: (f32, f32, f32, f32) = (-1002.0, -1048.0, 2928.0, 1808.0);

#[test]
fn cjk_glyphs_match_reference() {
    let Some(f) = cjk() else { return };
    assert!(f.is_cff());
    assert_eq!(f.glyph_count(), 65535);
    // (char, glyph id, advance, contours, segments, bbox) from the Python reader.
    let expect = [
        ('中', 9544, 1000.0, 3, 21, (96.0, -79.0, 902.0, 840.0)),
        ('永', 23015, 1000.0, 3, 27, (34.0, -78.0, 965.0, 838.0)),
        ('あ', 1461, 1000.0, 3, 43, (109.0, -50.0, 905.0, 794.0)),
        ('A', 34, 608.0, 2, 12, (4.0, 0.0, 604.0, 733.0)),
        ('g', 72, 564.0, 3, 30, (51.0, -250.0, 550.0, 557.0)),
    ];
    for (ch, gid, adv, contours, segments, bbox) in expect {
        let g = f.glyph_id(ch).unwrap();
        assert_eq!(g, GlyphId(gid), "{ch}");
        assert_eq!(f.advance(g), adv, "{ch}");
        let mut s = Stats::default();
        assert!(f.outline(g, &mut s), "{ch}");
        assert!(!s.open);
        assert_eq!((s.contours, s.segments), (contours, segments), "{ch}");
        assert!(s.cubics > 0 || ch == '中', "{ch}");
        let b = s.bbox.unwrap();
        let d = (b.0 - bbox.0).abs() + (b.1 - bbox.1).abs() + (b.2 - bbox.2).abs() + (b.3 - bbox.3).abs();
        assert!(d < 0.01, "{ch}: {b:?} vs {bbox:?}");
        assert!(b.0 >= FONT_BBOX.0 && b.1 >= FONT_BBOX.1 && b.2 <= FONT_BBOX.2 && b.3 <= FONT_BBOX.3);
    }
    // The space glyph has no outline.
    assert!(!f.outline(f.glyph_id(' ').unwrap(), &mut Stats::default()));
    assert!(!f.outline(GlyphId(65535), &mut Stats::default()));
}

#[test]
fn cjk_many_glyphs_outline_closed_and_in_bounds() {
    let Some(f) = cjk() else { return };
    let mut drawn = 0;
    for g in 0..f.glyph_count() {
        let mut s = Stats::default();
        if f.outline(GlyphId(g), &mut s) {
            drawn += 1;
            assert!(!s.open, "glyph {g}");
            let b = s.bbox.unwrap();
            // Control points may stick out a little past the font box.
            assert!(b.0 >= FONT_BBOX.0 - 50.0 && b.1 >= FONT_BBOX.1 - 50.0, "glyph {g}: {b:?}");
            assert!(b.2 <= FONT_BBOX.2 + 50.0 && b.3 <= FONT_BBOX.3 + 50.0, "glyph {g}: {b:?}");
        }
    }
    // Nearly every glyph has ink.
    assert!(drawn > 60000, "{drawn}");
    let mut r = Recorder::default();
    assert!(f.outline(f.glyph_id('中').unwrap(), &mut r));
    assert_eq!(r.contours, 3);
}

#[test]
fn cjk_layout_uses_cff_font() {
    let Some(f) = cjk() else { return };
    let mut fc = FontCollection::new();
    fc.add(f);
    let style = TextStyle { size: 20.0, ..TextStyle::default() };
    let l = layout(&fc, &[Span { text: "中文 text", style }], &LayoutOptions::default());
    // Ideographs are 1 em wide.
    assert!((l.glyphs[1].x - 20.0).abs() < 1e-3);
    assert!((l.glyphs[2].x - 40.0).abs() < 1e-3);
}
