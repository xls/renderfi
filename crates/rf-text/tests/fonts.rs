//! Font parsing tests. Expected values were cross-checked with an independent
//! Python (stdlib `struct`) reader of the same files.

mod common;
use common::*;
use rf_text::*;

#[test]
fn metrics_and_counts() {
    let f = regular();
    let m = f.metrics();
    assert_eq!(m.units_per_em, 1000);
    // fsSelection has USE_TYPO_METRICS; typo == hhea for Noto Sans.
    assert_eq!((m.ascender, m.descender, m.line_gap), (1069.0, -293.0, 0.0));
    assert_eq!(f.glyph_count(), 3884);
    assert_eq!(mono().glyph_count(), 3920);
    assert!(!f.is_cff());
}

#[test]
fn family_names() {
    assert_eq!(regular().family_name().as_deref(), Some("Noto Sans"));
    assert_eq!(bold().family_name().as_deref(), Some("Noto Sans"));
    assert_eq!(mono().family_name().as_deref(), Some("Noto Sans Mono"));
}

#[test]
fn cmap_lookup() {
    let f = regular();
    assert_eq!(f.glyph_id('A'), Some(GlyphId(36)));
    assert_eq!(f.glyph_id('O'), Some(GlyphId(50)));
    assert_eq!(f.glyph_id('é'), Some(GlyphId(171)));
    assert_eq!(f.glyph_id('Å'), Some(GlyphId(135)));
    assert_eq!(f.glyph_id(' '), Some(GlyphId(3)));
    assert_eq!(f.glyph_id('中'), None);
    assert_eq!(f.glyph_id('\u{1F600}'), None);
    assert_eq!(f.glyph_id('\u{10FFFF}'), None);
    // Supplementary-plane character only reachable through the format 12 subtable.
    assert!(f.glyph_id('\u{10780}').is_some());
    // Every ASCII printable maps.
    for c in ' '..='~' {
        assert!(f.glyph_id(c).is_some(), "{c:?}");
    }
}

#[test]
fn advances() {
    let f = regular();
    assert_eq!(f.advance(GlyphId(36)), 639.0); // 'A'
    assert_eq!(f.advance(GlyphId(3)), 260.0); // space
    assert_eq!(f.advance(GlyphId(171)), 564.0); // 'é'
    assert_eq!(f.advance(GlyphId(60000)), 0.0);
    // Mono: numberOfHMetrics (3890) < numGlyphs (3920); later glyphs reuse the last advance.
    let m = mono();
    assert_eq!(m.advance(GlyphId(3919)), 600.0);
    assert_eq!(m.advance(GlyphId(3895)), 600.0);
    assert_eq!(m.advance(m.glyph_id('i').unwrap()), 600.0);
}

#[test]
fn gpos_kerning() {
    let f = regular();
    assert!(f.has_kerning());
    let k = |a: char, b: char| f.kerning(f.glyph_id(a).unwrap(), f.glyph_id(b).unwrap());
    assert_eq!(k('A', 'V'), -40.0);
    assert_eq!(k('V', 'A'), -40.0);
    assert_eq!(k('T', 'o'), -70.0);
    assert_eq!(k('T', 'y'), -20.0);
    assert_eq!(k('L', 'T'), -20.0);
    assert_eq!(k('Y', 'o'), -50.0);
    assert_eq!(k('A', 'B'), 0.0);
    let b = bold();
    assert!(b.kerning(b.glyph_id('A').unwrap(), b.glyph_id('V').unwrap()) < 0.0);
}

#[test]
fn outline_simple_glyphs() {
    let f = regular();
    let mut r = Recorder::default();
    assert!(f.outline(f.glyph_id('O').unwrap(), &mut r));
    assert_eq!(r.contours, 2);
    assert!(!r.open);
    assert!(r.ops.contains(&'Q'));
    // Bounds sanity: 'O' sits on the baseline, about cap height tall, inside its advance.
    assert!(r.min.1 < 0.0 && r.min.1 > -30.0, "{:?}", r.min);
    assert!(r.max.1 > 700.0 && r.max.1 < 760.0, "{:?}", r.max);
    assert!(r.min.0 > 0.0 && r.max.0 < 781.0);

    let mut r = Recorder::default();
    assert!(f.outline(f.glyph_id('A').unwrap(), &mut r));
    assert_eq!(r.contours, 2);
    let mut r = Recorder::default();
    assert!(f.outline(f.glyph_id('l').unwrap(), &mut r));
    assert_eq!(r.contours, 1);

    // Space has no outline.
    let mut r = Recorder::default();
    assert!(!f.outline(GlyphId(3), &mut r));
    assert!(r.ops.is_empty());
    // Out-of-range glyph.
    assert!(!f.outline(GlyphId(u16::MAX), &mut r));
}

#[test]
fn outline_composite_glyphs() {
    let f = regular();
    let e_acute = f.glyph_id('é').unwrap();
    assert_eq!(f.component_count(e_acute), 2);
    let mut r = Recorder::default();
    assert!(f.outline(e_acute, &mut r));
    assert_eq!(r.contours, 3); // e (2) + acute (1)
    // The acute is placed above the x-height.
    assert!(r.max.1 > 600.0);

    let a_ring = f.glyph_id('Å').unwrap();
    assert_eq!(f.component_count(a_ring), 2);
    let mut r = Recorder::default();
    assert!(f.outline(a_ring, &mut r));
    assert_eq!(r.contours, 4); // A (2) + ring (2)
    assert!(r.max.1 > 750.0);

    assert_eq!(f.component_count(f.glyph_id('A').unwrap()), 0);
}

#[test]
fn every_glyph_outlines_without_panicking() {
    for f in [regular(), bold(), mono()] {
        for g in 0..f.glyph_count() {
            let mut r = Recorder::default();
            f.outline(GlyphId(g), &mut r);
            assert!(!r.open, "glyph {g} left an open contour");
        }
    }
}

/// Wrap faces into a .ttc (table offsets are absolute, so they get patched).
fn make_ttc(faces: &[Vec<u8>]) -> Vec<u8> {
    let header = 12 + 4 * faces.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(faces.len() as u32).to_be_bytes());
    let mut offsets = Vec::new();
    let mut pos = header;
    for f in faces {
        offsets.push(pos);
        pos += f.len().div_ceil(4) * 4;
    }
    for &o in &offsets {
        out.extend_from_slice(&(o as u32).to_be_bytes());
    }
    for (f, &base) in faces.iter().zip(&offsets) {
        let mut f = f.clone();
        let n = u16::from_be_bytes([f[4], f[5]]) as usize;
        for i in 0..n {
            let r = 12 + 16 * i + 8;
            let off = u32::from_be_bytes([f[r], f[r + 1], f[r + 2], f[r + 3]]) + base as u32;
            f[r..r + 4].copy_from_slice(&off.to_be_bytes());
        }
        out.extend_from_slice(&f);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

#[test]
fn ttc_collections() {
    let ttc = make_ttc(&[font_bytes("NotoSans-Regular.ttf"), font_bytes("NotoSansMono-Regular.ttf")]);
    let a = Font::from_collection(ttc.clone(), 0).unwrap();
    let b = Font::from_collection(ttc.clone(), 1).unwrap();
    assert_eq!(a.family_name().as_deref(), Some("Noto Sans"));
    assert_eq!(b.family_name().as_deref(), Some("Noto Sans Mono"));
    assert_eq!(b.advance(b.glyph_id('i').unwrap()), 600.0);
    let mut r = Recorder::default();
    assert!(b.outline(b.glyph_id('O').unwrap(), &mut r));
    assert_eq!(r.contours, 2);
    assert!(matches!(Font::from_collection(ttc, 2), Err(FontError::BadIndex)));
    assert!(matches!(Font::from_collection(font_bytes("NotoSans-Regular.ttf"), 1), Err(FontError::BadIndex)));
}

#[test]
fn cff_flavour_parses_without_outlines() {
    let mut d = font_bytes("NotoSans-Regular.ttf");
    d[0..4].copy_from_slice(b"OTTO");
    let f = Font::from_bytes(d).unwrap();
    assert!(f.is_cff());
    assert_eq!(f.glyph_id('A'), Some(GlyphId(36)));
    assert_eq!(f.advance(GlyphId(36)), 639.0);
    assert_eq!(f.metrics().units_per_em, 1000);
    assert!(!f.outline(GlyphId(36), &mut Recorder::default()));
}

#[test]
fn garbage_is_rejected() {
    assert!(Font::from_bytes(Vec::new()).is_err());
    assert!(Font::from_bytes(b"hello world, not a font".to_vec()).is_err());
    assert!(Font::from_bytes(b"OTTO".to_vec()).is_err());
    assert!(Font::from_bytes(b"ttcf\0\x01\0\0\0\0\0\x05".to_vec()).is_err());
    let mut huge_ttc = b"ttcf\0\x01\0\0\xff\xff\xff\xff".to_vec();
    huge_ttc.extend_from_slice(&[0xff; 8]);
    assert!(Font::from_collection(huge_ttc, 3).is_err());
}

fn exercise(f: &Font) {
    let _ = f.metrics();
    let _ = f.family_name();
    let n = f.glyph_count();
    for c in ['A', 'V', 'é', 'Å', ' ', '中', '\u{10780}'] {
        if let Some(g) = f.glyph_id(c) {
            let _ = f.advance(g);
        }
    }
    let step = (n as usize / 200).max(1);
    for g in (0..n.saturating_add(5)).step_by(step) {
        let _ = f.advance(GlyphId(g));
        let _ = f.kerning(GlyphId(g), GlyphId(g.wrapping_mul(7)));
        f.outline(GlyphId(g), &mut Null);
        let _ = f.component_count(GlyphId(g));
    }
    let a = f.glyph_id('A').unwrap_or_default();
    let v = f.glyph_id('V').unwrap_or_default();
    let _ = f.kerning(a, v);
    let mut fc = FontCollection::new();
    fc.add(f.clone());
    let _ = layout(
        &fc,
        &[Span { text: "AV Ty é\nok office fly ffl", style: TextStyle::default() }],
        &LayoutOptions { max_width: Some(30.0), align: TextAlign::Center, align_width: None, ..Default::default() },
    );
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn malformed_input_never_panics() {
    let full = font_bytes("NotoSans-Regular.ttf");
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    // Truncations at many lengths.
    let mut cut = 0usize;
    while cut < full.len() {
        if let Ok(f) = Font::from_bytes(full[..cut].to_vec()) {
            exercise(&f);
        }
        cut = cut * 3 / 2 + 1 + rng.below(64);
    }
    // Random slices.
    for _ in 0..200 {
        let a = rng.below(full.len());
        let b = a + rng.below(full.len() - a);
        let _ = Font::from_bytes(full[a..b].to_vec()).map(|f| exercise(&f));
    }
    // Random byte corruption of a valid font (header and table data).
    for i in 0..60 {
        let mut d = full.clone();
        let hits = 1 + rng.below(40);
        for _ in 0..hits {
            let pos = if i % 2 == 0 { rng.below(400) } else { rng.below(d.len()) };
            d[pos] = rng.next() as u8;
        }
        if let Ok(f) = Font::from_bytes(d) {
            exercise(&f);
        }
    }
    // Pure noise with a valid-looking header.
    for _ in 0..100 {
        let len = 12 + rng.below(4096);
        let mut d: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        d[0..4].copy_from_slice(&[0, 1, 0, 0]);
        d[4] = 0;
        d[5] = (rng.below(20)) as u8;
        if let Ok(f) = Font::from_bytes(d) {
            exercise(&f);
        }
    }
}

#[test]
fn collection_glyph_for_fallback() {
    let mut fc = FontCollection::new();
    let r = fc.add(regular());
    let m = fc.add(mono());
    // '→' (U+2192) is in Noto Sans Mono but not in Noto Sans.
    assert_eq!(fc.get(r).unwrap().glyph_id('→'), None);
    assert_eq!(fc.glyph_for('→', r), (r, GlyphId(0)));
    fc.set_fallbacks(vec![m]);
    let (fid, g) = fc.glyph_for('→', r);
    assert_eq!(fid, m);
    assert_ne!(g, GlyphId(0));
    assert_eq!(fc.glyph_for('A', r), (r, GlyphId(36)));
    assert_eq!(fc.glyph_for('中', r), (r, GlyphId(0)));
    // Unknown preferred font: fallbacks still apply.
    assert_eq!(fc.glyph_for('A', FontId(99)).0, m);
}
