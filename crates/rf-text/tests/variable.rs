//! Variable fonts: a test font made from Noto Sans with a `wght` axis
//! (`fvar`), advances that change (`HVAR`) and one glyph that moves
//! (`gvar`), built here so that no font file is added. At the default
//! axis values everything is the font's own; at other values the numbers
//! follow the tables; damaged tables never give garbage.

use rf_text::{Font, FontCollection, LayoutOptions, OutlineSink, Span, TextStyle, layout};

fn asset() -> Vec<u8> {
    std::fs::read(format!("{}/../../assets/fonts/NotoSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn u16_at(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([d[o], d[o + 1]])
}
fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn be16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn be32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

/// The tables of a font file: (tag, bytes).
fn tables(data: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    (0..u16_at(data, 4) as usize)
        .map(|i| {
            let r = 12 + 16 * i;
            let (off, len) = (u32_at(data, r + 8) as usize, u32_at(data, r + 12) as usize);
            (data[r..r + 4].try_into().unwrap(), data[off..off + len].to_vec())
        })
        .collect()
}

/// A font file of these tables (sorted by tag; checksums are not read).
fn sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let mut out = Vec::new();
    be32(&mut out, 0x0001_0000);
    be16(&mut out, tables.len() as u16);
    out.extend_from_slice(&[0; 6]);
    let mut off = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        out.extend_from_slice(tag);
        be32(&mut out, 0);
        be32(&mut out, off as u32);
        be32(&mut out, t.len() as u32);
        off += t.len().div_ceil(4) * 4;
    }
    for (_, t) in &tables {
        out.extend_from_slice(t);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    out
}

/// How many points the simple glyph `gid` has (from `glyf` and `loca`).
fn point_count(t: &[([u8; 4], Vec<u8>)], gid: u16) -> usize {
    let get = |tag: &[u8; 4]| &t.iter().find(|x| &x.0 == tag).unwrap().1;
    let long = u16_at(get(b"head"), 50) == 1;
    let loca = get(b"loca");
    let start = if long { u32_at(loca, 4 * gid as usize) as usize } else { u16_at(loca, 2 * gid as usize) as usize * 2 };
    let g = &get(b"glyf")[start..];
    let contours = u16_at(g, 0) as usize;
    u16_at(g, 10 + 2 * (contours - 1)) as usize + 1
}

/// Each glyph's advance grows by this much at `wght` 900.
const GROW: i8 = 50;
/// The glyph of 'l' moves this far right at `wght` 900.
const MOVE: u8 = 20;

/// Noto Sans with a `wght` axis 100..400..900.
fn variable_font() -> Vec<u8> {
    let base = Font::from_bytes(asset()).unwrap();
    let glyphs = base.glyph_count();
    let l = base.glyph_id('l').unwrap().0;
    let mut t = tables(&asset());
    t.retain(|x| !matches!(&x.0, b"fvar" | b"HVAR" | b"gvar" | b"avar" | b"DSIG"));

    // fvar: one axis, no named instances
    let mut fvar = Vec::new();
    for v in [1u16, 0, 16, 2, 1, 20, 0, 0] {
        be16(&mut fvar, v);
    }
    fvar.extend_from_slice(b"wght");
    for v in [100.0f32, 400.0, 900.0] {
        be32(&mut fvar, (v * 65536.0) as i32 as u32);
    }
    be16(&mut fvar, 0);
    be16(&mut fvar, 256);
    t.push((*b"fvar", fvar));

    // HVAR: an item variation store with one region (wght peak 1) and one
    // byte delta per glyph; no index map (glyph id = row)
    let mut hvar = Vec::new();
    for v in [1u16, 0] {
        be16(&mut hvar, v);
    }
    be32(&mut hvar, 20); // store
    for _ in 0..3 {
        be32(&mut hvar, 0); // no maps
    }
    let store = hvar.len();
    be16(&mut hvar, 1); // format
    be32(&mut hvar, 12); // region list (from the store)
    be16(&mut hvar, 1); // one item variation data
    be32(&mut hvar, 12 + 4 + 6); // its offset
    // region list: 1 axis, 1 region: (0, 1, 1)
    be16(&mut hvar, 1);
    be16(&mut hvar, 1);
    for v in [0u16, 0x4000, 0x4000] {
        be16(&mut hvar, v);
    }
    assert_eq!(hvar.len() - store, 12 + 4 + 6);
    be16(&mut hvar, glyphs); // items
    be16(&mut hvar, 0); // no word deltas
    be16(&mut hvar, 1); // one region
    be16(&mut hvar, 0); // region 0
    hvar.extend(std::iter::repeat_n(GROW as u8, glyphs as usize));
    t.push((*b"HVAR", hvar));

    // gvar: only 'l' has a variation: every point (and the phantom
    // points) moves MOVE right at wght 1.0
    let points = point_count(&t, l) + 4;
    let mut data = Vec::new();
    be16(&mut data, 1); // one tuple, no shared points
    be16(&mut data, 10); // the serialized data after the headers
    let size_at = data.len();
    be16(&mut data, 0); // size (below)
    be16(&mut data, 0x8000 | 0x2000); // embedded peak, own points
    be16(&mut data, 0x4000); // peak 1.0
    assert_eq!(data.len(), 10);
    let serial = data.len();
    data.push(0); // all points
    let mut left = points;
    while left > 0 {
        let run = left.min(64);
        data.push((run - 1) as u8);
        data.extend(std::iter::repeat_n(MOVE, run));
        left -= run;
    }
    let mut left = points;
    while left > 0 {
        let run = left.min(64);
        data.push(0x80 | (run - 1) as u8);
        left -= run;
    }
    let size = (data.len() - serial) as u16;
    data[size_at..size_at + 2].copy_from_slice(&size.to_be_bytes());
    data.resize(data.len().div_ceil(2) * 2, 0);
    let mut gvar = Vec::new();
    for v in [1u16, 0, 1, 0] {
        be16(&mut gvar, v);
    }
    be32(&mut gvar, 0); // shared tuples (none)
    be16(&mut gvar, glyphs);
    be16(&mut gvar, 0); // short offsets
    let array = 20 + 2 * (glyphs as usize + 1);
    be32(&mut gvar, array as u32);
    for g in 0..=glyphs {
        be16(&mut gvar, if g <= l { 0 } else { (data.len() / 2) as u16 });
    }
    gvar.extend_from_slice(&data);
    t.push((*b"gvar", gvar));
    sfnt(t)
}

#[derive(Default)]
struct Points(Vec<(f32, f32)>);

impl OutlineSink for Points {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push((x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push((x, y));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.extend([(cx, cy), (x, y)]);
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.0.extend([(c1x, c1y), (c2x, c2y), (x, y)]);
    }
    fn close(&mut self) {}
}

fn outline(f: &Font, ch: char) -> Vec<(f32, f32)> {
    let mut p = Points::default();
    f.outline(f.glyph_id(ch).unwrap(), &mut p);
    p.0
}

#[test]
fn the_default_instance_is_the_font_itself() {
    let plain = Font::from_bytes(asset()).unwrap();
    let f = Font::from_bytes(variable_font()).unwrap();
    assert_eq!(f.axes().len(), 1);
    let default = f.with_variations(&[(*b"wght", 400.0)]);
    for ch in "Hamburgefonstiv l".chars() {
        let g = f.glyph_id(ch).unwrap();
        assert_eq!(default.advance(g), plain.advance(g), "{ch}");
        assert_eq!(outline(&default, ch), outline(&plain, ch), "{ch}");
    }
}

#[test]
fn advances_and_outlines_follow_the_axis() {
    let plain = Font::from_bytes(asset()).unwrap();
    let f = Font::from_bytes(variable_font()).unwrap();
    for (wght, part) in [(900.0, 1.0), (650.0, 0.5), (100.0, 0.0)] {
        let v = f.with_variations(&[(*b"wght", wght)]);
        for ch in "Hamburgefonstiv".chars() {
            let g = f.glyph_id(ch).unwrap();
            assert!((v.advance(g) - plain.advance(g) - GROW as f32 * part).abs() < 0.01, "{ch} at {wght}");
        }
        let moved: Vec<(f32, f32)> = outline(&plain, 'l').iter().map(|p| (p.0 + MOVE as f32 * part, p.1)).collect();
        let got = outline(&v, 'l');
        assert_eq!(got.len(), moved.len());
        assert!(got.iter().zip(&moved).all(|(a, b)| (a.0 - b.0).abs() < 0.01 && a.1 == b.1), "l at {wght}: {got:?}");
        assert_eq!(outline(&v, 'o'), outline(&plain, 'o'), "no variation for o");
    }
}

#[test]
fn a_line_in_an_instance_has_the_advances_of_the_instance() {
    // An instance has an id of its own (FontId::INSTANCE): layout must find
    // its advances, not take it for a missing font (all glyphs on one spot)
    let mut fc = FontCollection::new();
    let id = fc.add(Font::from_bytes(variable_font()).unwrap());
    let size = 20.0;
    let width = |settings: &[([u8; 4], f32)]| {
        let style = TextStyle { font: fc.instance(id, settings), size, ..TextStyle::default() };
        let l = layout(&fc, &[Span { text: "Hamburg", style }], &LayoutOptions::default());
        // every glyph to the right of the one before
        assert!(l.glyphs.windows(2).all(|w| w[1].x > w[0].x || w[1].cluster == w[0].cluster), "{settings:?}: {:?}", l.glyphs);
        l.width
    };
    let default = width(&[]);
    assert_eq!(width(&[(*b"wght", 400.0)]), default);
    let upem = fc.get(id).unwrap().metrics().units_per_em as f32;
    let heavy = width(&[(*b"wght", 900.0)]);
    assert!(fc.instance(id, &[(*b"wght", 900.0)]) != id);
    let want = default + 7.0 * GROW as f32 * size / upem;
    assert!((heavy - want).abs() < 0.05, "{heavy} (want {want})");
}

#[test]
fn an_animated_axis_makes_few_instances_and_goes_on_varying() {
    // `font-variation-settings` in an animation: a new wght in every frame.
    // Each value once made an instance of its own (new shapes and glyphs in
    // every frame), and after the last free instance the font showed no
    // axis at all: the weight snapped back to the default.
    let mut fc = FontCollection::new();
    let id = fc.add(Font::from_bytes(variable_font()).unwrap());
    let mut ids = std::collections::BTreeSet::new();
    let mut last = id;
    for frame in 0..6000u32 {
        // up and down, with values that do not repeat from pass to pass
        let p = (frame as f32 * 0.0137 + (frame / 100) as f32 * 0.001).sin() * 0.5 + 0.5;
        last = fc.instance(id, &[(*b"wght", 100.0 + 800.0 * p)]);
        ids.insert(last.0);
    }
    assert!(ids.len() <= 161, "{} instances", ids.len());
    assert!(ids.len() > 100, "the steps are fine: {} instances", ids.len());
    // still an instance at the end; the values a style names stay exact
    assert_ne!(last, id);
    let h = fc.get(id).unwrap().glyph_id('H').unwrap();
    let plain = fc.get(id).unwrap().advance(h);
    let half = fc.get(fc.instance(id, &[(*b"wght", 650.0)])).unwrap().advance(h);
    assert!((half - plain - GROW as f32 * 0.5).abs() < 0.01, "{half}");
    assert_eq!(fc.instance(id, &[(*b"wght", 400.0)]), id, "the default is the font itself");
}

#[test]
fn damaged_variation_tables_never_give_garbage() {
    let good = variable_font();
    let dir = tables(&good);
    let spans: Vec<(usize, usize)> = (0..u16_at(&good, 4) as usize)
        .filter(|&i| matches!(&good[12 + 16 * i..16 + 16 * i], b"fvar" | b"HVAR" | b"gvar"))
        .map(|i| (u32_at(&good, 12 + 16 * i + 8) as usize, u32_at(&good, 12 + 16 * i + 12) as usize))
        .collect();
    assert_eq!(spans.len(), 3, "{:?}", dir.iter().map(|t| t.0).collect::<Vec<_>>());
    let plain = Font::from_bytes(asset()).unwrap();
    let mut seed = 0x2545_F491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..600 {
        let mut d = good.clone();
        // damage a few bytes of one table, often in its header
        let (off, len) = spans[round % 3];
        for _ in 0..1 + next() % 4 {
            let at = off + if next() % 2 == 0 { next() as usize % len.min(64) } else { next() as usize % len };
            d[at] = next() as u8;
        }
        let Ok(f) = Font::from_bytes(d) else { continue };
        for wght in [900.0, 250.0] {
            let v = f.with_variations(&[(*b"wght", wght)]);
            for ch in "Hamburg l".chars() {
                let g = plain.glyph_id(ch).unwrap();
                let a = v.advance(g);
                assert!(a.is_finite() && a >= 0.0, "round {round}: advance {a} of {ch}");
                // no advance far past what any real font has
                assert!(a <= 4.0 * plain.advance(g).max(1000.0), "round {round}: advance {a} of {ch}");
                let p = outline(&v, ch);
                assert!(p.iter().all(|q| q.0.is_finite() && q.1.is_finite()), "round {round}: {ch}");
            }
        }
    }
}
