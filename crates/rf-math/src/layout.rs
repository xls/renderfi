//! Formula layout: the tree to glyphs and rules at fixed places.
//!
//! The rules are those of MathML Core, which are the rules of TeX
//! (appendix G of the TeXbook) with the numbers taken from the font's
//! `MATH` table: where scripts go, how a fraction is stacked, how big a
//! bracket gets, how a radical is built.
//!
//! Every node becomes a box ([`Bx`]): a width, a height above the baseline
//! and a depth below it. Its glyphs and rules are items in one list, placed
//! with the box's baseline start at (0, 0); a parent moves the items of a
//! child to their place. Nothing is laid out twice.
//!
//! Units: pixels, y down, 0 at the baseline of the formula.

use crate::alphabet::styled;
use crate::opdict::{self, OpInfo};
use crate::tree::{Align, Form, Len, Node, Op, Style, Table, Variant, notation};
use renderfi::rf_text::{Font, FontCollection, FontId, GlyphId, Math, MathConstant as C, MathCorner, OutlineSink};
use std::collections::HashMap;

/// One thing to draw. `color`: None is the text colour of the formula.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    /// A glyph with its origin at (x, y).
    Glyph { font: FontId, glyph: GlyphId, x: f32, y: f32, size: f32, color: Option<u32> },
    /// A filled box: fraction bars, radical and overline rules.
    Rule { x: f32, y: f32, width: f32, height: f32, color: Option<u32> },
    /// A line (strikes of `menclose`).
    Line { x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Option<u32> },
    /// The box of a node while it is laid out ([`layout_edit`]); it moves
    /// with the node's items. Not in [`Layout::items`]: see [`Layout::marks`].
    #[doc(hidden)]
    Mark(Mark),
}

/// Where a node of the tree went ([`layout_edit`]): its box, with `x` at
/// its left edge and `y` at its baseline. `key` is the address of the node
/// in the tree that was laid out (valid while that tree is not changed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub key: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// Height above the baseline.
    pub h: f32,
    /// Depth below the baseline.
    pub d: f32,
}

/// A formula laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub width: f32,
    /// Height above the baseline.
    pub ascent: f32,
    /// Depth below the baseline.
    pub descent: f32,
    /// The math axis above the baseline: where fraction bars and minus signs are.
    pub axis: f32,
    pub items: Vec<Item>,
    /// The box of every node, for an editor ([`layout_edit`] only).
    pub marks: Vec<Mark>,
}

/// The ink boxes of glyphs (xmin, ymin, xmax, ymax in font units), kept
/// between layouts: reading an outline is the costly part of a layout.
#[derive(Default)]
pub struct Metrics {
    bounds: HashMap<(u32, u16), [f32; 4]>,
}

/// Collects the box around an outline (its control points).
struct Ink([f32; 4]);

impl Ink {
    fn add(&mut self, x: f32, y: f32) {
        let b = &mut self.0;
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
}

impl OutlineSink for Ink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.add(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add(cx, cy);
        self.add(x, y);
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.add(c1x, c1y);
        self.add(c2x, c2y);
        self.add(x, y);
    }
    fn close(&mut self) {}
}

impl Metrics {
    fn bounds(&mut self, fonts: &FontCollection, font: FontId, glyph: GlyphId) -> [f32; 4] {
        *self.bounds.entry((font.0, glyph.0)).or_insert_with(|| {
            let mut ink = Ink([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
            match fonts.get(font) {
                Some(f) if f.outline(glyph, &mut ink) => ink.0,
                _ => [0.0; 4],
            }
        })
    }
}

/// The constants used for a font without a `MATH` table: those of Latin
/// Modern Math, for 1000 units per em, in the order of [`C`].
const FALLBACK: [f32; 56] = [
    70.0, 50.0, 1300.0, 1300.0, 154.0, 250.0, 450.0, 664.0, 247.0, 344.0, 200.0, 363.0, 289.0, 108.0, 250.0, 160.0, 344.0, 56.0, 200.0, 111.0, 167.0, 600.0, 444.0, 677.0, 345.0, 686.0, 120.0, 280.0, 111.0, 600.0, 200.0, 167.0, 394.0, 677.0, 345.0, 686.0, 40.0, 120.0, 40.0,
    40.0, 120.0, 350.0, 96.0, 120.0, 40.0, 40.0, 120.0, 40.0, 40.0, 50.0, 148.0, 40.0, 40.0, 278.0, -556.0, 60.0,
];

/// The style a node is laid out in.
#[derive(Clone, Copy, Debug)]
struct Sty {
    /// Display style: big operators, limits above and below, roomy fractions.
    display: bool,
    /// 0: text size, 1: script, 2: script of script.
    level: u8,
    /// Superscripts are raised less (under a root, in a denominator).
    cramped: bool,
    variant: Option<Variant>,
    color: Option<u32>,
    /// `mathsize`: times the font size.
    scale: f32,
}

impl Sty {
    fn script(self) -> Sty {
        Sty { display: false, level: (self.level + 1).min(2), ..self }
    }

    fn cramped(self) -> Sty {
        Sty { cramped: true, ..self }
    }
}

/// A laid-out node.
#[derive(Clone, Copy, Debug, Default)]
struct Bx {
    w: f32,
    /// Height above the baseline.
    h: f32,
    /// Depth below the baseline.
    d: f32,
    /// Italic correction: how far the top right leans past `w`.
    ic: f32,
    /// Where a top accent attaches (x), when the box is one glyph.
    skew: Option<f32>,
    /// The glyph and its size, when the box is one glyph of the math font.
    glyph: Option<(GlyphId, f32)>,
    /// The items of the box.
    start: usize,
    end: usize,
}

/// What a parent asks of an operator it lays out.
#[derive(Clone, Copy, Debug)]
struct Ask {
    /// The form from the operator's place in its row.
    form: Form,
    /// Grow to cover this much above and below the baseline.
    cover: Option<(f32, f32)>,
    /// Grow to this width.
    width: Option<f32>,
}

impl Ask {
    const NONE: Ask = Ask { form: Form::Infix, cover: None, width: None };
}

struct Engine<'a> {
    fonts: &'a FontCollection,
    font: FontId,
    face: &'a Font,
    math: Option<Math<'a>>,
    /// Units per em of the math font.
    upem: f32,
    /// The font size in pixels.
    size: f32,
    metrics: &'a mut Metrics,
    items: Vec<Item>,
    /// For an editor: mark the box of every node, and show an empty row
    /// as a box to type into.
    edit: bool,
}

/// Lay out a formula with the math font `font` of `fonts` at `size` pixels.
/// `display`: display style (a formula on its own line), else inline style.
pub fn layout(node: &Node, fonts: &FontCollection, font: FontId, size: f32, display: bool, metrics: &mut Metrics) -> Layout {
    run(node, fonts, font, size, display, metrics, false)
}

/// [`layout`] for an editor: [`Layout::marks`] has the box of every node,
/// and an empty row is drawn as a small empty box (a place to type into).
pub fn layout_edit(node: &Node, fonts: &FontCollection, font: FontId, size: f32, display: bool, metrics: &mut Metrics) -> Layout {
    run(node, fonts, font, size, display, metrics, true)
}

fn run(node: &Node, fonts: &FontCollection, font: FontId, size: f32, display: bool, metrics: &mut Metrics, edit: bool) -> Layout {
    let Some(face) = fonts.get(font) else { return Layout::default() };
    let mut e = Engine { fonts, font, face, math: face.math(), upem: face.metrics().units_per_em.max(1) as f32, size, metrics, items: Vec::new(), edit };
    let s = Sty { display, level: 0, cramped: false, variant: None, color: None, scale: 1.0 };
    let b = e.node(node, s, Ask::NONE);
    let mut marks = Vec::new();
    if edit {
        e.items.retain(|i| match i {
            Item::Mark(m) => {
                marks.push(*m);
                false
            }
            _ => true,
        });
    }
    Layout { width: b.w, ascent: b.h, descent: b.d, axis: e.c(C::AxisHeight, s), items: e.items, marks }
}

impl Engine<'_> {
    // ---- sizes ----------------------------------------------------------------

    /// The font size of a style.
    fn px(&self, s: Sty) -> f32 {
        let percent = match s.level {
            0 => 100.0,
            1 => self.unit(C::ScriptPercentScaleDown),
            _ => self.unit(C::ScriptScriptPercentScaleDown),
        };
        self.size * s.scale * percent / 100.0
    }

    /// A constant as the font has it (font units or percent).
    fn unit(&self, c: C) -> f32 {
        match &self.math {
            Some(m) => m.constant(c),
            None if (c as usize) < 2 || c == C::RadicalDegreeBottomRaisePercent => FALLBACK[c as usize],
            None => FALLBACK[c as usize] * self.upem / 1000.0,
        }
    }

    /// A constant in pixels for a style.
    fn c(&self, c: C, s: Sty) -> f32 {
        self.unit(c) * self.px(s) / self.upem
    }

    fn glyph_of(&self, c: char) -> Option<GlyphId> {
        self.face.glyph_id(c)
    }

    // ---- items ----------------------------------------------------------------

    /// Move the items of `b` right by `dx` and up by `up`.
    fn place(&mut self, b: &Bx, dx: f32, up: f32) {
        for item in &mut self.items[b.start..b.end] {
            match item {
                Item::Glyph { x, y, .. } | Item::Rule { x, y, .. } | Item::Mark(Mark { x, y, .. }) => {
                    *x += dx;
                    *y -= up;
                }
                Item::Line { x0, y0, x1, y1, .. } => {
                    *x0 += dx;
                    *x1 += dx;
                    *y0 -= up;
                    *y1 -= up;
                }
            }
        }
    }

    /// A rule with its top `top` above the baseline.
    fn rule(&mut self, x: f32, top: f32, width: f32, height: f32, s: Sty) {
        self.items.push(Item::Rule { x, y: -top, width, height, color: s.color });
    }

    /// A box from `start` to the items there are now.
    fn close(&self, start: usize, w: f32, h: f32, d: f32) -> Bx {
        Bx { w, h, d, start, end: self.items.len(), ..Bx::default() }
    }

    /// A glyph of the math font as a box: its advance and its ink.
    fn glyph(&mut self, font: FontId, glyph: GlyphId, s: Sty) -> Bx {
        let Some(face) = self.fonts.get(font) else { return Bx::default() };
        let size = self.px(s);
        let k = size / face.metrics().units_per_em.max(1) as f32;
        let ink = self.metrics.bounds(self.fonts, font, glyph);
        let start = self.items.len();
        self.items.push(Item::Glyph { font, glyph, x: 0.0, y: 0.0, size, color: s.color });
        let mut b = self.close(start, face.advance(glyph) * k, (ink[3] * k).max(0.0), (-ink[1] * k).max(0.0));
        if font == self.font {
            b.glyph = Some((glyph, size));
            if let Some(m) = &self.math {
                b.ic = m.italic_correction(glyph) * k;
                b.skew = m.top_accent(glyph).map(|x| x * k);
            }
        }
        b
    }

    /// A glyph placed by its ink: the box is the ink box, with the left
    /// edge of the ink at 0 (accents, whose glyphs sit left of their origin).
    fn ink_glyph(&mut self, glyph: GlyphId, s: Sty) -> Bx {
        let ink = self.metrics.bounds(self.fonts, self.font, glyph);
        let k = self.px(s) / self.upem;
        let mut b = self.glyph(self.font, glyph, s);
        self.place(&b, -ink[0] * k, 0.0);
        b.skew = b.skew.map(|x| x - ink[0] * k);
        b.w = (ink[2] - ink[0]) * k;
        b
    }

    /// Text in a row: letters mapped to the alphabet of `variant`, glyphs
    /// from the math font or, for what it lacks, the fallback fonts.
    fn text(&mut self, text: &str, variant: Option<Variant>, s: Sty) -> Bx {
        let start = self.items.len();
        let mut out = Bx { start, ..Bx::default() };
        let mut last: Option<(FontId, GlyphId)> = None;
        let mut count = 0;
        for c in text.chars() {
            let mapped = variant.map_or(c, |v| styled(c, v));
            // a letter the font has no styled form of stays plain
            let c = if mapped != c && self.glyph_of(mapped).is_none() { c } else { mapped };
            let (font, glyph) = self.fonts.glyph_for(c, self.font);
            if let (Some((lf, lg)), Some(face)) = (last, self.fonts.get(font))
                && lf == font
            {
                out.w += face.kerning(lg, glyph) * self.px(s) / face.metrics().units_per_em.max(1) as f32;
            }
            let b = self.glyph(font, glyph, s);
            self.place(&b, out.w, 0.0);
            out = Bx { w: out.w + b.w, h: out.h.max(b.h), d: out.d.max(b.d), ic: b.ic, skew: b.skew, glyph: b.glyph, ..out };
            last = Some((font, glyph));
            count += 1;
        }
        if count != 1 {
            (out.skew, out.glyph) = (None, None);
        }
        out.end = self.items.len();
        out
    }

    // ---- nodes ----------------------------------------------------------------

    fn node(&mut self, node: &Node, s: Sty, ask: Ask) -> Bx {
        if !self.edit {
            return self.node_inner(node, s, ask);
        }
        let mut b = match node {
            Node::Row(list) if list.is_empty() => self.placeholder(s),
            _ => self.node_inner(node, s, ask),
        };
        // (a box whose items do not end here is not marked: its mark
        // would not move with it)
        if b.end == self.items.len() {
            self.items.push(Item::Mark(Mark { key: node as *const Node as usize, x: 0.0, y: 0.0, w: b.w, h: b.h, d: b.d }));
            b.end = self.items.len();
        }
        b
    }

    /// An empty row in an editor: a small open box, as high as a letter.
    fn placeholder(&mut self, s: Sty) -> Bx {
        let start = self.items.len();
        let px = self.px(s);
        let (w, h, d) = (0.6 * px, 0.68 * px, 0.08 * px);
        let t = (0.05 * px).max(0.5);
        let color = Some(0x9980_8080);
        for (x, y, rw, rh) in [(0.0, -h, w, t), (0.0, d - t, w, t), (0.0, -h, t, h + d), (w - t, -h, t, h + d)] {
            self.items.push(Item::Rule { x: x + 0.05 * px, y, width: rw, height: rh, color });
        }
        self.close(start, w + 0.1 * px, h, d)
    }

    fn node_inner(&mut self, node: &Node, s: Sty, ask: Ask) -> Bx {
        let start = self.items.len();
        match node {
            Node::Row(list) if list.len() == 1 => self.node(&list[0], s, ask),
            Node::Row(list) => self.row(list, s),
            Node::Ident(text) => {
                // one letter is italic unless a style says otherwise
                let single = text.chars().count() == 1;
                self.text(text, s.variant.or(single.then_some(Variant::Italic)), s)
            }
            Node::Number(text) | Node::Text(text) => self.text(text, s.variant, s),
            Node::Op(op) => self.op(op, s, ask),
            Node::Space { width, height, depth } => {
                let size = self.px(s);
                self.close(start, width.at(size), height.at(size), depth.at(size))
            }
            Node::Frac { num, den, thickness } => self.frac(num, den, *thickness, s),
            Node::Sqrt(body) => self.radical(body, None, s),
            Node::Root { base, index } => self.radical(base, Some(index), s),
            Node::Scripts { base, sub, sup } => {
                let pair = [(sub.as_deref(), sup.as_deref())];
                self.scripts(base, &pair, &[], s, ask)
            }
            Node::Multiscripts { base, post, pre } => {
                fn pairs(list: &[(Option<Node>, Option<Node>)]) -> Vec<(Option<&Node>, Option<&Node>)> {
                    list.iter().map(|(a, b)| (a.as_ref(), b.as_ref())).collect()
                }
                self.scripts(base, &pairs(post), &pairs(pre), s, ask)
            }
            Node::UnderOver { base, under, over, accent } => self.under_over(base, under.as_deref(), over.as_deref(), *accent, s, ask),
            Node::Table(t) => self.table(t, s),
            Node::Padded { body, width, height, depth, lspace, voffset } => {
                let size = self.px(s);
                let b = self.node(body, s, ask);
                self.place(&b, lspace.at(size), voffset.at(size));
                let w = width.map_or(b.w + lspace.at(size), |w| w.at(size));
                Bx { w, h: height.map_or(b.h, |h| h.at(size)), d: depth.map_or(b.d, |d| d.at(size)), ..self.close(start, 0.0, 0.0, 0.0) }
            }
            Node::Phantom(body) => {
                let b = self.node(body, s, ask);
                self.items.truncate(start);
                Bx { start, end: start, ..b }
            }
            Node::Style(style, body) => self.node(body, self.styled(s, style), ask),
            Node::Enclose(bits, body) => self.enclose(*bits, body, s),
            Node::Error(body) => {
                let red = Sty { color: Some(0xFFD0_3030), ..s };
                self.enclose(notation::BOX, body, red)
            }
        }
    }

    fn styled(&self, s: Sty, style: &Style) -> Sty {
        let level = match style.level {
            Some((true, by)) => (s.level as i8 + by).clamp(0, 2) as u8,
            Some((false, to)) => to.clamp(0, 2) as u8,
            None => s.level,
        };
        let scale = match style.size {
            // a size in pixels is a multiple of the formula's font size
            Some(len) => len.at(self.size) / self.size.max(1e-3),
            None => s.scale,
        };
        Sty { display: style.display.unwrap_or(s.display), level, cramped: s.cramped, variant: style.variant.or(s.variant), color: style.color.or(s.color), scale }
    }

    /// A row: children side by side, operators spaced by their form, and
    /// stretchy operators grown to the tallest of the others.
    fn row(&mut self, list: &[Node], s: Sty) -> Bx {
        let start = self.items.len();
        let size = self.px(s);
        // the form of an operator comes from its place among the children
        // that are not space-like
        let solid = |n: &Node| !n.is_space_like();
        let first = list.iter().position(solid);
        let last = list.iter().rposition(solid);
        let info: Vec<Option<(OpInfo, &Op)>> = list
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let op = n.core_op()?;
                let form = if first == last {
                    Form::Infix
                } else if Some(i) == first {
                    Form::Prefix
                } else if Some(i) == last {
                    Form::Postfix
                } else {
                    Form::Infix
                };
                Some((opdict::resolve(op, form), op))
            })
            .collect();
        let grows = |i: usize| info[i].is_some_and(|(o, op)| o.stretchy && !o.horizontal && op.text.chars().count() == 1);
        // the children that keep their size first
        let mut boxes = vec![Bx::default(); list.len()];
        let (mut h, mut d) = (0.0f32, 0.0f32);
        for (i, n) in list.iter().enumerate() {
            if !grows(i) {
                let form = info[i].and_then(|(o, _)| o.form).unwrap_or(Form::Infix);
                boxes[i] = self.node(n, s, Ask { form, ..Ask::NONE });
                (h, d) = (h.max(boxes[i].h), d.max(boxes[i].d));
            }
        }
        // then the ones that grow to cover them
        let axis = self.c(C::AxisHeight, s);
        let half = (h - axis).max(d + axis);
        for (i, n) in list.iter().enumerate() {
            if grows(i) {
                let (o, _) = info[i].unwrap();
                let cover = if o.symmetric { (half + axis, half - axis) } else { (h, d) };
                boxes[i] = self.node(n, s, Ask { form: o.form.unwrap_or(Form::Infix), cover: Some(cover), width: None });
            }
        }
        let mut x = 0.0;
        let (mut h, mut d) = (0.0f32, 0.0f32);
        // the space after the child before: two operators in a row share
        // the wider of their spaces (as TeX has one space between atoms)
        let mut pending = 0.0f32;
        for (i, b) in boxes.iter().enumerate() {
            let (before, after) = match info[i] {
                Some((o, op)) => {
                    // in scripts only big operators and what the source asks for keep their space
                    let keep = |dict: f32, asked: Option<Len>| if s.level > 0 && !o.largeop { asked.map_or(0.0, |l| l.at(size)) } else { asked.map_or(dict * size, |l| l.at(size)) };
                    (keep(o.lspace, op.lspace), keep(o.rspace, op.rspace))
                }
                None => (0.0, 0.0),
            };
            x += pending.max(before);
            self.place(b, x, 0.0);
            x += b.w;
            pending = after;
            (h, d) = (h.max(b.h), d.max(b.d));
        }
        let ic = boxes.last().map_or(0.0, |b| b.ic);
        Bx { ic, ..self.close(start, x + pending, h, d) }
    }

    // ---- operators ----------------------------------------------------------

    fn op(&mut self, op: &Op, s: Sty, ask: Ask) -> Bx {
        let info = opdict::resolve(op, ask.form);
        let mut chars = op.text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return self.text(&op.text, s.variant, s) };
        let c = s.variant.map_or(c, |v| styled(c, v));
        let Some(glyph) = self.glyph_of(c) else { return self.text(&op.text, s.variant, s) };
        let size = self.px(s);
        let axis = self.c(C::AxisHeight, s);
        // the middle a symmetric operator is centred on
        let centred = |e: &mut Engine, b: Bx, middle: f32| {
            let up = middle - (b.h - b.d) / 2.0;
            e.place(&b, 0.0, up);
            Bx { h: b.h + up, d: b.d - up, ..b }
        };
        if info.largeop {
            // (the advance of a big operator has its lean in it: a
            // subscript moves back under the lean)
            let b = if s.display { self.grow(glyph, self.c(C::DisplayOperatorMinHeight, s), true, false, s) } else { self.glyph(self.font, glyph, s) };
            return if info.symmetric { centred(self, b, axis) } else { b };
        }
        let fixed = op.minsize.map(|m| m.at(size));
        if info.stretchy && !info.horizontal && (ask.cover.is_some() || fixed.is_some()) {
            let (up, down) = ask.cover.unwrap_or((axis, -axis));
            // as TeX: a delimiter may be a little shorter than what it encloses
            let mut need = ((up + down) * 0.901).max(up + down - 0.5 * size);
            if let Some(min) = fixed {
                need = need.max(min);
            }
            if let Some(max) = op.maxsize {
                need = need.min(max.at(size));
            }
            let b = self.grow(glyph, need, true, false, s);
            return centred(self, b, if info.symmetric { axis } else { (up - down) / 2.0 });
        }
        if info.stretchy && info.horizontal && let Some(width) = ask.width {
            return self.grow(glyph, width, false, false, s);
        }
        self.glyph(self.font, glyph, s)
    }

    /// `glyph` in a bigger form that is at least `need` long (up for
    /// `vertical`, else sideways): a ready-made variant of the font, else
    /// built from parts. `fit`: for a variant, the biggest one that is not
    /// longer than `need` (a wide hat must not be wider than its base).
    fn grow(&mut self, glyph: GlyphId, need: f32, vertical: bool, fit: bool, s: Sty) -> Bx {
        let Some(math) = self.math else { return self.glyph(self.font, glyph, s) };
        let k = self.px(s) / self.upem;
        let natural = self.glyph(self.font, glyph, s);
        let length = |b: &Bx| if vertical { b.h + b.d } else { b.w };
        if length(&natural) >= need {
            return natural;
        }
        self.items.truncate(natural.start);
        let parts = math.assembly(glyph, vertical);
        let mut best = glyph;
        for (g, advance) in math.variants(glyph, vertical) {
            if fit && parts.is_empty() && advance * k > need {
                break;
            }
            best = g;
            if advance * k >= need {
                return self.glyph(self.font, g, s);
            }
        }
        if parts.is_empty() {
            return self.glyph(self.font, best, s);
        }
        // the fewest repeats of the extenders that reach `need` with the
        // least overlap; then more overlap takes up the rest
        let min_overlap = math.min_connector_overlap() * k;
        let sum = |extend: bool| parts.iter().filter(|p| p.extender == extend).map(|p| p.advance * k).sum::<f32>();
        let count = |extend: bool| parts.iter().filter(|p| p.extender == extend).count();
        let (fixed, extender) = (sum(false), sum(true));
        let mut repeats = 0;
        let total = |r: usize| fixed + r as f32 * extender;
        let joints = |r: usize| (count(false) + r * count(true)).saturating_sub(1) as f32;
        while repeats < 400 && extender > 0.0 && total(repeats) - min_overlap * joints(repeats) < need {
            repeats += 1;
        }
        let overlap = if joints(repeats) > 0.0 { ((total(repeats) - need) / joints(repeats)).max(min_overlap) } else { 0.0 };
        let start = self.items.len();
        let (mut at, mut w, mut h, mut d) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut before: Option<f32> = None;
        for p in &parts {
            for _ in 0..if p.extender { repeats } else { 1 } {
                if let Some(end) = before {
                    // never more overlap than both connectors allow
                    at -= overlap.min(end).min(p.start_connector * k).max(min_overlap.min(end));
                }
                let ink = self.metrics.bounds(self.fonts, self.font, p.glyph);
                let b = self.glyph(self.font, p.glyph, s);
                if vertical {
                    self.place(&b, 0.0, at - ink[1] * k);
                    w = w.max(b.w);
                } else {
                    self.place(&b, at, 0.0);
                    (h, d) = (h.max(b.h), d.max(b.d));
                }
                at += p.advance * k;
                before = Some(p.end_connector * k);
            }
        }
        if vertical { self.close(start, w, at, 0.0) } else { self.close(start, at, h, d) }
    }

    // ---- fractions and radicals ---------------------------------------------

    fn frac(&mut self, num: &Node, den: &Node, thickness: Option<Len>, s: Sty) -> Bx {
        let start = self.items.len();
        let size = self.px(s);
        let inner = if s.display { Sty { display: false, ..s } } else { s.script() };
        let num = self.node(num, inner, Ask::NONE);
        let den = self.node(den, inner.cramped(), Ask::NONE);
        let t = thickness.map_or(self.c(C::FractionRuleThickness, s), |t| t.at(size)).max(0.0);
        let axis = self.c(C::AxisHeight, s);
        let pick = |e: &Engine, display: C, text: C| e.c(if s.display { display } else { text }, s);
        let (mut up, mut down);
        if t > 0.0 {
            up = pick(self, C::FractionNumeratorDisplayStyleShiftUp, C::FractionNumeratorShiftUp);
            down = pick(self, C::FractionDenominatorDisplayStyleShiftDown, C::FractionDenominatorShiftDown);
            up = up.max(axis + t / 2.0 + pick(self, C::FractionNumDisplayStyleGapMin, C::FractionNumeratorGapMin) + num.d);
            down = down.max(t / 2.0 - axis + pick(self, C::FractionDenomDisplayStyleGapMin, C::FractionDenominatorGapMin) + den.h);
        } else {
            up = pick(self, C::StackTopDisplayStyleShiftUp, C::StackTopShiftUp);
            down = pick(self, C::StackBottomDisplayStyleShiftDown, C::StackBottomShiftDown);
            let gap = pick(self, C::StackDisplayStyleGapMin, C::StackGapMin);
            let have = (up - num.d) - (den.h - down);
            if have < gap {
                up += (gap - have) / 2.0;
                down += (gap - have) / 2.0;
            }
        }
        // a little room at both ends, as TeX's \nulldelimiterspace
        let pad = 0.12 * size;
        let w = num.w.max(den.w) + 2.0 * pad;
        self.place(&num, (w - num.w) / 2.0, up);
        self.place(&den, (w - den.w) / 2.0, -down);
        if t > 0.0 {
            self.rule(pad, axis + t / 2.0, w - 2.0 * pad, t, s);
        }
        self.close(start, w, up + num.h, down + den.d)
    }

    fn radical(&mut self, body: &Node, index: Option<&Node>, s: Sty) -> Bx {
        let start = self.items.len();
        let body = self.node(body, s.cramped(), Ask::NONE);
        let t = self.c(C::RadicalRuleThickness, s);
        let mut gap = self.c(if s.display { C::RadicalDisplayStyleVerticalGap } else { C::RadicalVerticalGap }, s);
        let need = body.h + body.d + gap + t;
        let sign = match self.glyph_of('√') {
            Some(g) => self.grow(g, need, true, false, s),
            None => self.close(self.items.len(), 0.0, need, 0.0),
        };
        let height = sign.h + sign.d;
        if height > need {
            gap += (height - need) / 2.0;
        }
        // the top of the sign and of the rule over the body
        let top = body.h + gap + t;
        let mut x = 0.0;
        let mut h = top + self.c(C::RadicalExtraAscender, s);
        if let Some(index) = index {
            let small = Sty { display: false, level: 2, ..s };
            let index = self.node(index, small, Ask::NONE);
            let raise = self.unit(C::RadicalDegreeBottomRaisePercent) / 100.0;
            let up = top - height + raise * height + index.d;
            x = self.c(C::RadicalKernBeforeDegree, s).max(0.0);
            self.place(&index, x, up);
            x = (x + index.w + self.c(C::RadicalKernAfterDegree, s)).max(0.0);
            h = h.max(up + index.h);
        }
        self.place(&sign, x, top - sign.h);
        x += sign.w;
        self.rule(x, top, body.w, t, s);
        self.place(&body, x, 0.0);
        self.close(start, x + body.w, h, body.d.max(height - top))
    }

    // ---- scripts and limits ---------------------------------------------------

    /// A base with (sub, sup) pairs after it (`post`) and before it (`pre`).
    fn scripts(&mut self, base: &Node, post: &[(Option<&Node>, Option<&Node>)], pre: &[(Option<&Node>, Option<&Node>)], s: Sty, ask: Ask) -> Bx {
        let start = self.items.len();
        let largeop = base.core_op().is_some_and(|op| opdict::resolve(op, ask.form).largeop);
        let mut b = self.node(base, s, ask);
        // a prime is drawn raised and small by the font: it joins the base
        // at full size (a font's script form of it would be the other way)
        let is_prime = |n: &Node| matches!(n, Node::Op(op) if !op.text.is_empty() && op.text.chars().all(|c| matches!(c, '′' | '″' | '‴' | '⁗')));
        let primed;
        let mut post = post;
        if let [(sub, Some(sup))] = post
            && is_prime(sup)
        {
            let p = self.node(sup, s, Ask::NONE);
            let x = b.w + if largeop { 0.0 } else { b.ic };
            self.place(&p, x, 0.0);
            b = Bx { w: x + p.w, h: b.h.max(p.h), d: b.d.max(p.d), end: p.end, ..Bx { start: b.start, ..Bx::default() } };
            primed = [(*sub, None)];
            post = &primed;
        }
        let (sub_style, sup_style) = (s.script().cramped(), s.script());
        let lay = |e: &mut Engine, list: &[(Option<&Node>, Option<&Node>)]| -> Vec<(Option<Bx>, Option<Bx>)> { list.iter().map(|(sub, sup)| (sub.map(|n| e.node(n, sub_style, Ask::NONE)), sup.map(|n| e.node(n, sup_style, Ask::NONE)))).collect() };
        let (post, pre) = (lay(self, post), lay(self, pre));
        // one shift up and one shift down for all pairs
        let all = || post.iter().chain(&pre);
        let fold = |f: &dyn Fn(&Bx) -> f32, sup: bool| all().filter_map(|p| if sup { p.1 } else { p.0 }).map(|x| f(&x)).fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v))));
        let (sup_d, sub_h) = (fold(&|x| x.d, true), fold(&|x| x.h, false));
        let mut up = 0.0;
        let mut down = 0.0;
        if let Some(d) = sup_d {
            let shift = self.c(if s.cramped { C::SuperscriptShiftUpCramped } else { C::SuperscriptShiftUp }, s);
            up = shift.max(b.h - self.c(C::SuperscriptBaselineDropMax, s)).max(d + self.c(C::SuperscriptBottomMin, s));
        }
        if let Some(h) = sub_h {
            down = self.c(C::SubscriptShiftDown, s).max(b.d + self.c(C::SubscriptBaselineDropMin, s));
            if sup_d.is_none() {
                down = down.max(h - self.c(C::SubscriptTopMax, s));
            }
        }
        if let (Some(d), Some(h)) = (sup_d, sub_h) {
            let gap = (up - d) - (h - down);
            let min = self.c(C::SubSuperscriptGapMin, s);
            if gap < min {
                down += min - gap;
                // move both up while the superscript's bottom is too low
                let lift = (self.c(C::SuperscriptBottomMaxWithSubscript, s) - (up - d)).clamp(0.0, min - gap);
                up += lift;
                down -= lift;
            }
        }
        let after = self.c(C::SpaceAfterScript, s);
        // cut-in kerning of the font, for a base of one glyph
        let kern = |e: &Engine, corner: MathCorner, height: f32| match (b.glyph, &e.math) {
            (Some((g, size)), Some(m)) => m.kern(g, corner, height * e.upem / size) * size / e.upem,
            _ => 0.0,
        };
        // scripts before the base, right-aligned to it
        let mut x = 0.0;
        for (sub, sup) in &pre {
            let w = sub.map_or(0.0, |b| b.w).max(sup.map_or(0.0, |b| b.w));
            if let Some(sub) = sub {
                self.place(sub, x + w - sub.w, -down);
            }
            if let Some(sup) = sup {
                self.place(sup, x + w - sup.w, up);
            }
            x += w + after;
        }
        self.place(&b, x, 0.0);
        x += b.w;
        let (mut h, mut d) = (b.h, b.d);
        for (i, (sub, sup)) in post.iter().enumerate() {
            let first = i == 0;
            let mut w = 0.0f32;
            if let Some(sub) = sub {
                // the subscript of a big operator tucks in under its lean
                let dx = if first { (if largeop { -b.ic } else { 0.0 }) + kern(self, MathCorner::BottomRight, sub.h - down) } else { 0.0 };
                self.place(sub, x + dx, -down);
                w = w.max(dx + sub.w);
            }
            if let Some(sup) = sup {
                let dx = if first { (if largeop { 0.0 } else { b.ic }) + kern(self, MathCorner::TopRight, up - sup.d) } else { 0.0 };
                self.place(sup, x + dx, up);
                w = w.max(dx + sup.w);
            }
            x += w + after;
        }
        for (sub, sup) in all() {
            if let Some(sub) = sub {
                d = d.max(down + sub.d);
            }
            if let Some(sup) = sup {
                h = h.max(up + sup.h);
            }
        }
        self.close(start, x, h, d)
    }

    /// How far the lowest ink of the glyphs of `b` is above the baseline.
    fn ink_bottom(&mut self, b: &Bx) -> f32 {
        let mut bottom = f32::MAX;
        for i in b.start..b.end {
            if let Item::Glyph { font, glyph, y, size, .. } = self.items[i] {
                let upem = self.fonts.get(font).map_or(1000.0, |f| f.metrics().units_per_em.max(1) as f32);
                bottom = bottom.min(-y + self.metrics.bounds(self.fonts, font, glyph)[1] * size / upem);
            }
        }
        if bottom == f32::MAX { 0.0 } else { bottom }
    }

    /// The accent `op` over or under a base `width` wide, as a box placed
    /// by its ink, and whether it is a combining mark (drawn at the height
    /// of an accent over an x; else the box starts at the bottom of the
    /// ink). None: not a single glyph of the font.
    fn accent(&mut self, op: &Op, width: f32, s: Sty) -> Option<(Bx, bool)> {
        let mut chars = op.text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return None };
        // the combining form of an accent written as a plain character
        let c = [('^', '\u{302}'), ('ˆ', '\u{302}'), ('~', '\u{303}'), ('˜', '\u{303}'), ('˙', '\u{307}'), ('¨', '\u{308}'), ('´', '\u{301}'), ('`', '\u{300}'), ('ˇ', '\u{30C}'), ('˘', '\u{306}'), ('˚', '\u{30A}')].iter().find(|m| m.0 == c).map_or(c, |m| m.1);
        let glyph = self.glyph_of(c)?;
        let wide = op.stretchy.unwrap_or(true);
        let mut b = self.ink_glyph(glyph, s);
        if wide && b.w < width {
            self.items.truncate(b.start);
            let grown = self.grow(glyph, width, false, true, s);
            // a variant of a combining accent is placed by its ink too
            b = match self.items[grown.start..] {
                [Item::Glyph { glyph, .. }] => {
                    self.items.truncate(grown.start);
                    self.ink_glyph(glyph, s)
                }
                _ => grown,
            };
        }
        let mark = matches!(c, '\u{300}'..='\u{36F}' | '\u{20D0}'..='\u{20EF}');
        if !mark {
            let bottom = self.ink_bottom(&b);
            self.place(&b, 0.0, -bottom);
            (b.h, b.d) = (b.h - bottom, 0.0);
        }
        Some((b, mark))
    }

    fn under_over(&mut self, base: &Node, under: Option<&Node>, over: Option<&Node>, accent: Option<bool>, s: Sty, ask: Ask) -> Bx {
        let start = self.items.len();
        let base_op = base.core_op().map(|op| opdict::resolve(op, ask.form));
        if base_op.is_some_and(|o| o.movablelimits) && !s.display {
            return self.scripts(base, &[(under, over)], &[], s, ask);
        }
        fn is_accent(script: Option<&Node>, accent: Option<bool>) -> Option<&Op> {
            let op = script?.core_op()?;
            accent.unwrap_or_else(|| opdict::lookup(&op.text, Form::Postfix).accent).then_some(op)
        }
        let (over_accent, under_accent) = (is_accent(over, accent), is_accent(under, accent));
        // a bar is a rule, not a glyph
        let is_bar = |op: Option<&Op>, bars: &[&str]| op.is_some_and(|op| bars.contains(&op.text.as_str()) && op.stretchy != Some(false));
        let (over_bar, under_bar) = (is_bar(over_accent, &["‾", "¯"]), is_bar(under_accent, &["_", "‾", "¯"]));
        let wide_base = base_op.is_some_and(|o| o.stretchy && o.horizontal);
        let script = s.script();
        // a script and whether it is a combining mark
        let lay_script = |e: &mut Engine, node: Option<&Node>, accent: Option<&Op>, bar: bool, width: f32| -> Option<(Bx, bool)> {
            if bar {
                return None;
            }
            let node = node?;
            Some(match accent {
                Some(op) => match e.accent(op, width, s) {
                    Some(found) => found,
                    None => (e.node(node, s, Ask { form: Form::Postfix, cover: None, width: Some(width) }), false),
                },
                None => (e.node(node, script, Ask { form: Form::Infix, cover: None, width: Some(width) }), false),
            })
        };
        let (b, o, u);
        if wide_base {
            // an arrow under text: the arrow is as wide as the text
            o = lay_script(self, over, over_accent, over_bar, 0.0);
            u = lay_script(self, under, under_accent, under_bar, 0.0);
            let width = o.map_or(0.0, |x| x.0.w).max(u.map_or(0.0, |x| x.0.w));
            b = self.node(base, s, Ask { width: Some(width), ..ask });
        } else {
            b = self.node(base, if over_accent.is_some() { s.cramped() } else { s }, ask);
            o = lay_script(self, over, over_accent, over_bar, b.w);
            u = lay_script(self, under, under_accent, under_bar, b.w);
        }
        let big = base_op.is_some_and(|o| o.largeop);
        let w = b.w.max(o.map_or(0.0, |x| x.0.w)).max(u.map_or(0.0, |x| x.0.w));
        let bx = (w - b.w) / 2.0;
        self.place(&b, bx, 0.0);
        let (mut h, mut d) = (b.h, b.d);
        if over_bar {
            let (gap, t) = (self.c(C::OverbarVerticalGap, s), self.c(C::OverbarRuleThickness, s));
            self.rule(bx, b.h + gap + t, b.w, t, s);
            h = b.h + gap + t + self.c(C::OverbarExtraAscender, s);
        } else if let Some((o, mark)) = o {
            let up;
            let mut x = (w - o.w) / 2.0;
            if mark {
                // a combining accent is drawn for a base as high as an x:
                // it moves up by what the base is higher, and sits over
                // the place the base's glyph names
                up = b.h - b.h.min(self.c(C::AccentBaseHeight, s));
                x = bx + b.skew.unwrap_or(b.w / 2.0) - o.skew.unwrap_or(o.w / 2.0);
                h = h.max(up + o.h);
            } else {
                up = if big {
                    b.h + self.c(C::UpperLimitGapMin, s).max(self.c(C::UpperLimitBaselineRiseMin, s) - o.d) + o.d
                } else if wide_base {
                    self.c(C::StretchStackTopShiftUp, s).max(b.h + self.c(C::StretchStackGapAboveMin, s) + o.d)
                } else {
                    b.h + self.c(C::OverbarVerticalGap, s) + o.d
                };
                if big {
                    // limits follow the lean of a big operator: up to the right, down to the left
                    x += b.ic / 2.0;
                }
                h = up + o.h + if big || wide_base { 0.0 } else { self.c(C::OverbarExtraAscender, s) };
            }
            self.place(&o, x, up);
        }
        if under_bar {
            let (gap, t) = (self.c(C::UnderbarVerticalGap, s), self.c(C::UnderbarRuleThickness, s));
            self.rule(bx, -(b.d + gap), b.w, t, s);
            d = b.d + gap + t + self.c(C::UnderbarExtraDescender, s);
        } else if let Some((u, _)) = u {
            let down = if big {
                b.d + self.c(C::LowerLimitGapMin, s).max(self.c(C::LowerLimitBaselineDropMin, s) - u.h) + u.h
            } else if wide_base {
                self.c(C::StretchStackBottomShiftDown, s).max(b.d + self.c(C::StretchStackGapBelowMin, s) + u.h)
            } else {
                b.d + self.c(C::UnderbarVerticalGap, s) + u.h
            };
            let x = (w - u.w) / 2.0 - if big { b.ic / 2.0 } else { 0.0 };
            self.place(&u, x, -down);
            d = down + u.d + if big || wide_base { 0.0 } else { self.c(C::UnderbarExtraDescender, s) };
        }
        // an accent over one letter keeps the letter's lean and accent place
        Bx { ic: b.ic, skew: b.skew.map(|x| x + bx), ..self.close(start, w, h, d) }
    }

    // ---- tables and boxes -----------------------------------------------------

    fn table(&mut self, t: &Table, s: Sty) -> Bx {
        let start = self.items.len();
        let size = self.px(s);
        let cell_style = Sty { display: t.display, ..s };
        let columns = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0.0f32; columns];
        // every row is at least as high as a line of text, as TeX's \strut
        let mut rows: Vec<(f32, f32, Vec<Bx>)> = Vec::with_capacity(t.rows.len());
        for row in &t.rows {
            let (mut h, mut d) = (0.84 * size, 0.36 * size);
            let mut cells = Vec::with_capacity(row.len());
            for (c, cell) in row.iter().enumerate() {
                let b = self.node(cell, cell_style, Ask::NONE);
                widths[c] = widths[c].max(b.w);
                (h, d) = (h.max(b.h), d.max(b.d));
                cells.push(b);
            }
            rows.push((h, d, cells));
        }
        let pick = |list: &[Len], i: usize, default: f32| list.get(i).or(list.last()).map_or(default, |l| l.at(size));
        let row_gap = t.row_gap.at(size);
        let height: f32 = rows.iter().map(|r| r.0 + r.1).sum::<f32>() + row_gap * rows.len().saturating_sub(1) as f32;
        // centred on the math axis
        let axis = self.c(C::AxisHeight, s);
        let mut top = height / 2.0 + axis;
        for (h, d, cells) in &rows {
            let mut x = 0.0;
            for (c, b) in cells.iter().enumerate() {
                let free = widths[c] - b.w;
                let dx = match t.align.get(c).or(t.align.last()).copied().unwrap_or_default() {
                    Align::Left => 0.0,
                    Align::Center => free / 2.0,
                    Align::Right => free,
                };
                self.place(b, x + dx, top - h);
                x += widths[c] + pick(&t.col_gap, c, 0.8 * size);
            }
            top -= h + d + row_gap;
        }
        let width: f32 = widths.iter().sum::<f32>() + (1..columns).map(|c| pick(&t.col_gap, c - 1, 0.8 * size)).sum::<f32>();
        self.close(start, width, height / 2.0 + axis, height / 2.0 - axis)
    }

    fn enclose(&mut self, bits: u16, body: &Node, s: Sty) -> Bx {
        let start = self.items.len();
        let size = self.px(s);
        let t = self.c(C::FractionRuleThickness, s);
        let pad = 0.2 * size + t;
        let b = self.node(body, s, Ask::NONE);
        self.place(&b, pad, 0.0);
        let (w, h, d) = (b.w + 2.0 * pad, b.h + pad, b.d + pad);
        let all = bits & (notation::BOX | notation::ROUNDED) != 0;
        let has = |bit: u16| all || bits & bit != 0;
        if has(notation::TOP) {
            self.rule(0.0, h, w, t, s);
        }
        if has(notation::BOTTOM) {
            self.rule(0.0, -d + t, w, t, s);
        }
        if has(notation::LEFT) {
            self.rule(0.0, h, t, h + d, s);
        }
        if has(notation::RIGHT) {
            self.rule(w - t, h, t, h + d, s);
        }
        if bits & notation::H_STRIKE != 0 {
            self.rule(0.0, (h - d) / 2.0 + t / 2.0, w, t, s);
        }
        if bits & notation::V_STRIKE != 0 {
            self.rule(w / 2.0 - t / 2.0, h, t, h + d, s);
        }
        let mut line = |x0: f32, y0: f32, x1: f32, y1: f32| self.items.push(Item::Line { x0, y0, x1, y1, width: t, color: s.color });
        if bits & notation::UP_STRIKE != 0 {
            line(0.0, d, w, -h);
        }
        if bits & notation::DOWN_STRIKE != 0 {
            line(0.0, -h, w, d);
        }
        self.close(start, w, h, d)
    }
}
