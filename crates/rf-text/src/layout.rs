//! Rich text layout: glyph selection, kerning, line breaking, alignment,
//! hit testing and caret positions.
//!
//! Conventions (see also [`crate::TextLayout`]):
//! - Every paragraph (text up to a `\n`, `\r\n`, `\r`, U+2028 or U+2029, or the
//!   end of the text) ends with one invisible, zero-advance *terminator glyph*
//!   (the space glyph of the style at that position). Its cluster is the byte
//!   offset of the line break (or `text_len` for the last paragraph) and its x
//!   is the end-of-line caret position, which makes carets after hanging
//!   whitespace and on empty lines exact.
//! - A grapheme cluster (UAX #29, see [`crate::grapheme`]) is one unit: all
//!   its characters share the cluster of the first one, so there is one
//!   caret place per cluster, and a line never breaks inside one. That
//!   covers a base with combining marks, and emoji sequences (a joined
//!   family, a flag, a skin tone, a keycap).
//! - Emoji: a cluster that shows as emoji (its first character has emoji
//!   presentation, or U+FE0F follows) takes its glyphs from a colour font
//!   when one has them; U+FE0E asks for the text glyph. The font's GSUB
//!   (`ccmp`, and the ligature features) then joins the sequence into one
//!   glyph. Joiners and variation selectors are never drawn.
//! - Ligatures (GSUB `liga`/`clig`/`rlig`) are found per run of characters
//!   with the same span and font and no break opportunity, space, mark or
//!   control character inside. The ligature glyph keeps the first character's
//!   cluster; each later character becomes an invisible *continuation glyph*
//!   (the space glyph) at an even share of the ligature's advance, so carets
//!   inside a ligature still work. Line breaking only looks at characters.
//! - Inline boxes ([`crate::InlineBox`]) are items without a glyph. They take
//!   no text bytes, never kern or join a ligature, and break like a letter:
//!   a line breaks next to a box only where the text there can break (a
//!   space, a hyphen) or when nothing else fits. Carets and hit testing do
//!   not see them.
//! - `LineInfo::end` excludes the line break characters; for soft-wrapped lines
//!   `end` equals the next line's `start`, and that offset belongs to the next line.

use crate::*;

const F_SPACE: u16 = 1;
const F_BREAK_AFTER: u16 = 2;
const F_NO_BREAK_BEFORE: u16 = 4;
const F_CJK: u16 = 8;
const F_MARK: u16 = 16;
const F_TERM: u16 = 32;
const F_DIGIT: u16 = 64;
/// Continuation glyph: a later character of a ligature.
const F_LIG: u16 = 128;
/// Never part of a substitution (tabs, controls).
const F_NOSUB: u16 = 256;
/// An inline box (no glyph). The boxes are in text order, so the n-th such
/// item is the n-th box.
const F_INLINE: u16 = 512;
/// Items that end a substitution run.
/// Most system fonts one layout call can use.
const MAX_SYSTEM_FONTS: usize = 32;
const NOSUB_MASK: u16 = F_SPACE | F_MARK | F_TERM | F_NOSUB;
/// A later character of a grapheme cluster that is not a combining mark
/// (part of an emoji sequence, a Hangul jamo, a spacing mark).
const F_CONT: u16 = 1024;
/// A joiner or variation selector: never drawn.
const F_IGNORABLE: u16 = 2048;
/// With `F_IGNORABLE`: a ligature may form across it (all but U+200C, the
/// non-joiner, which is there to stop that).
const F_SKIP: u16 = 4096;
/// Items that can not start a line or a caret unit.
const INNER_MASK: u16 = F_MARK | F_LIG | F_CONT;

#[derive(Clone, Copy)]
struct Item {
    cluster: usize,
    advance: f32,
    /// Kerning (px) between this item and the next one.
    kern: f32,
    font: u32,
    /// Index into `spans`, or `spans.len()` for the default style.
    style: u32,
    glyph: u16,
    flags: u16,
}

struct FontData<'a> {
    font: Option<&'a Font>,
    /// 1 / unitsPerEm.
    inv_upem: f32,
    /// Ascender / descender (positive) in em.
    asc: f32,
    desc: f32,
    kerning: bool,
    /// The font has GSUB lookups for the enabled features.
    gsub: bool,
}

impl FontData<'_> {
    fn new(font: Option<&Font>, gsub_mask: u8) -> FontData<'_> {
        match font {
            Some(f) => {
                let m = f.metrics();
                let inv = 1.0 / m.units_per_em.max(1) as f32;
                FontData {
                    font: Some(f),
                    inv_upem: inv,
                    asc: m.ascender * inv,
                    desc: -m.descender * inv,
                    kerning: f.has_kerning(),
                    gsub: f.gsub_features() & (gsub_mask | gsub::FEAT_CCMP) != 0,
                }
            }
            None => FontData { font: None, inv_upem: 0.0, asc: 0.8, desc: 0.2, kerning: false, gsub: false },
        }
    }
}

#[inline]
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

#[inline]
fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}')
}

#[inline]
fn classify(c: char) -> u16 {
    if c.is_ascii_alphabetic() {
        return 0;
    }
    match c {
        ' ' | '\t' | '\u{1680}' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200B}' | '\u{205F}' | '\u{3000}' => {
            F_SPACE
        }
        '-' | '\u{2010}' | '\u{00AD}' => F_BREAK_AFTER,
        '0'..='9' => F_DIGIT,
        ',' | '.' | ')' | ']' | '}' | '!' | '?' | ':' | ';' | '%' | '\u{2019}' | '\u{201D}' | '\u{3001}'
        | '\u{3002}' | '\u{3009}' | '\u{300B}' | '\u{300D}' | '\u{300F}' | '\u{3011}' | '\u{FF01}' | '\u{FF09}'
        | '\u{FF0C}' | '\u{FF0E}' | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}' => F_NO_BREAK_BEFORE,
        _ if is_cjk(c) => F_CJK,
        _ => 0,
    }
}

/// Invisible, zero-advance characters (controls, joiners, BOM, soft hyphen).
#[inline]
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}'..='\u{C}' | '\u{E}'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

#[inline]
fn can_break_before(prev: &Item, cur: &Item) -> bool {
    if cur.flags & (F_SPACE | F_NO_BREAK_BEFORE | F_TERM | INNER_MASK) != 0 {
        return false;
    }
    if prev.flags & F_SPACE != 0 {
        return true;
    }
    if prev.flags & F_BREAK_AFTER != 0 && cur.flags & F_DIGIT == 0 {
        return true;
    }
    (prev.flags | cur.flags) & F_CJK != 0
}

struct Ctx<'a> {
    fonts: &'a FontCollection,
    spans: &'a [Span<'a>],
    inlines: &'a [InlineBox],
    fdata: Vec<FontData<'a>>,
    /// System fonts seen in this layout: (face, data), filled in order.
    system: [std::cell::OnceCell<(u32, FontData<'a>)>; MAX_SYSTEM_FONTS],
    gsub_mask: u8,
    missing: FontData<'a>,
    default_style: TextStyle,
}

impl<'a> Ctx<'a> {
    #[inline]
    fn style(&self, idx: u32) -> &TextStyle {
        self.spans.get(idx as usize).map(|s| &s.style).unwrap_or(&self.default_style)
    }
    /// The data of a font id (its drawing flags do not matter).
    #[inline]
    fn fd(&self, id: u32) -> &FontData<'a> {
        let face = id & !FontId::STYLE;
        if face & FontId::SYSTEM != 0 {
            return self.system_fd(face);
        }
        self.fdata.get(face as usize).unwrap_or(&self.missing)
    }
    #[cold]
    fn system_fd(&self, face: u32) -> &FontData<'a> {
        for slot in &self.system {
            let (f, fd) = slot.get_or_init(|| (face, FontData::new(self.fonts.get(FontId(face)), self.gsub_mask)));
            if *f == face {
                return fd;
            }
        }
        &self.missing // more system fonts than slots: draws nothing
    }
    #[inline]
    fn advance_px(&self, font: u32, glyph: u16, size: f32) -> f32 {
        let fd = self.fd(font);
        match fd.font {
            Some(f) => f.advance(GlyphId(glyph)) * fd.inv_upem * size,
            None => 0.0,
        }
    }
    fn space_glyph(&self, font: FontId) -> (FontId, GlyphId) {
        self.fonts.glyph_for(' ', font)
    }
}

/// Small per-call cache of ASCII glyph lookups for one preferred font.
struct AsciiCache {
    font: u32,
    entries: [(u32, u16, f32); 128],
    valid: [bool; 128],
}

/// Per-call direct-mapped cache of pair kerning values (font units).
struct KernCache {
    entries: Vec<(u64, f32)>,
}

impl KernCache {
    const BITS: u32 = 11;

    #[inline]
    fn get(&mut self, f: &Font, font: u32, left: u16, right: u16) -> f32 {
        if self.entries.is_empty() {
            self.entries = vec![(u64::MAX, 0.0); 1 << Self::BITS];
        }
        let key = ((font as u64) << 32) | ((left as u64) << 16) | right as u64;
        let slot = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - Self::BITS)) as usize;
        let e = &mut self.entries[slot];
        if e.0 != key {
            *e = (key, f.kerning(GlyphId(left), GlyphId(right)));
        }
        e.1
    }
}

pub(crate) fn layout(
    fonts: &FontCollection,
    spans: &[Span],
    inlines: &[InlineBox],
    options: &LayoutOptions,
    features: &Features,
) -> TextLayout {
    let gsub_mask = features.gsub_mask();
    let ctx = Ctx {
        fonts,
        spans,
        inlines,
        fdata: (0..fonts.len()).map(|i| FontData::new(fonts.get(FontId(i as u32)), gsub_mask)).collect(),
        system: Default::default(),
        gsub_mask,
        missing: FontData::new(None, 0),
        default_style: TextStyle::default(),
    };
    let text_len: usize = spans.iter().map(|s| s.text.len()).sum();
    let mut items: Vec<Item> = Vec::with_capacity(text_len + 1);
    // Item index one past each paragraph's terminator.
    let mut para_ends: Vec<usize> = Vec::new();

    let mut kern_cache = KernCache { entries: Vec::new() };
    let mut cache = AsciiCache { font: u32::MAX, entries: [(0, 0, 0.0); 128], valid: [false; 128] };
    let mut para_start = 0usize;
    let mut skip_lf = false;
    let mut base = 0usize;
    // Style for the final terminator: the span holding the last character.
    let mut last_style: u32 = 0;

    let push_term = |items: &mut Vec<Item>, cluster: usize, style_idx: u32, ctx: &Ctx| {
        let st = *ctx.style(style_idx);
        let (f, g) = ctx.space_glyph(st.font);
        items.push(Item {
            cluster,
            advance: 0.0,
            kern: 0.0,
            font: f.0,
            style: style_idx,
            glyph: g.0,
            flags: F_TERM | F_SPACE,
        });
    };

    // Inline boxes that sit at or before `upto` and are not placed yet.
    let mut next_inline = 0usize;
    let mut push_inlines = |items: &mut Vec<Item>, upto: usize, style: u32| {
        while let Some(b) = inlines.get(next_inline).filter(|b| b.offset <= upto) {
            // no font: it never kerns; F_NOSUB: it ends ligature runs
            let flags = F_INLINE | F_NOSUB;
            items.push(Item { cluster: upto.min(text_len), advance: b.width.max(0.0), kern: 0.0, font: u32::MAX, style, glyph: 0, flags });
            next_inline += 1;
        }
    };

    let mut breaker = grapheme::Breaker::new();
    // Some cluster has more than one character (other than combining marks).
    let mut clusters = false;
    // The first character of the cluster being read.
    let mut base_ch = ' ';
    // The character before was ASCII (then it is `base_ch`).
    let mut prev_ascii = true;
    for (si, span) in spans.iter().enumerate() {
        let si = si as u32;
        let st = span.style;
        if !span.text.is_empty() {
            last_style = si;
        }
        for (bi, ch) in span.text.char_indices() {
            let cluster = base + bi;
            if !inlines.is_empty() {
                push_inlines(&mut items, cluster, si);
            }
            if ch == '\n' && skip_lf {
                skip_lf = false;
                continue;
            }
            skip_lf = false;
            if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}' | '\u{85}') {
                push_term(&mut items, cluster, si, &ctx);
                para_ends.push(items.len());
                para_start = items.len();
                skip_lf = ch == '\r';
                (base_ch, prev_ascii) = (' ', true);
                continue;
            }

            // Cluster edges. Between two ASCII characters there is always
            // one (CR LF never gets here), so the breaker only sees text
            // around other characters.
            let ascii = (ch as u32) < 128;
            let inner = if ascii && prev_ascii {
                false
            } else {
                if prev_ascii {
                    breaker.reset();
                    breaker.push(base_ch);
                }
                !breaker.push(ch) && items.len() > para_start
            };
            prev_ascii = ascii;
            // (the keycap mark joins its digit through the emoji font's GSUB)
            let mark = !ascii && is_mark(ch) && ch != '\u{20E3}' && items.len() > para_start;
            if inner && !mark {
                let item = cluster_item(&ctx, &mut items, base_ch, ch, si);
                items.push(item);
                clusters = true;
                continue;
            }
            let (font, glyph, mut advance, flags);
            base_ch = ch;
            if mark {
                let prev = items[items.len() - 1];
                let pf = FontId(prev.font);
                let (f, g) = match fonts.get(pf).and_then(|f| f.glyph_id(ch)) {
                    Some(g) => (pf, g),
                    None => fonts.glyph_for(ch, st.font),
                };
                font = f.0;
                glyph = g.0;
                advance = ctx.advance_px(font, glyph, st.size);
                flags = F_MARK | F_NO_BREAK_BEFORE | (prev.flags & (F_BREAK_AFTER | F_CJK));
            } else if ch == '\t' {
                let (f, g) = ctx.space_glyph(st.font);
                font = f.0;
                glyph = g.0;
                advance = 4.0 * ctx.advance_px(font, glyph, st.size) + st.letter_spacing;
                flags = F_SPACE | F_NOSUB;
            } else if is_invisible(ch) {
                let (f, g) = ctx.space_glyph(st.font);
                font = f.0;
                glyph = g.0;
                advance = 0.0;
                flags = classify(ch) | F_NOSUB;
            } else {
                if (ch as u32) < 128 {
                    if cache.font != st.font.0 {
                        cache.font = st.font.0;
                        cache.valid = [false; 128];
                    }
                    let i = ch as usize;
                    if !cache.valid[i] {
                        let (f, g) = fonts.glyph_for(ch, st.font);
                        let fd = ctx.fd(f.0);
                        let units = fd.font.map_or(0.0, |ff| ff.advance(g) * fd.inv_upem);
                        cache.entries[i] = (f.0, g.0, units);
                        cache.valid[i] = true;
                    }
                    let (f, g, units) = cache.entries[i];
                    font = f;
                    glyph = g;
                    advance = units * st.size;
                } else {
                    // from U+231A on a character can show as emoji by default
                    let emoji = ch >= '\u{231A}' && grapheme::is_emoji_presentation(ch);
                    let (f, g) = if emoji { fonts.glyph_for_emoji(ch, st.font) } else { fonts.glyph_for(ch, st.font) };
                    font = f.0;
                    glyph = g.0;
                    advance = ctx.advance_px(font, glyph, st.size);
                }
                advance += st.letter_spacing;
                flags = classify(ch);
            }
            if mark {
                // Marks never get letter spacing; they join their base's cluster.
                advance = advance.max(0.0);
            }
            let cluster = if mark { items[items.len() - 1].cluster } else { cluster };

            items.push(Item { cluster, advance, kern: 0.0, font, style: si, glyph, flags });
        }
        base += span.text.len();
    }
    let end_style = if spans.is_empty() { spans.len() as u32 } else { last_style };
    push_inlines(&mut items, usize::MAX, end_style);
    push_term(&mut items, text_len, end_style, &ctx);
    para_ends.push(items.len());

    if clusters || ctx.fdata.iter().any(|fd| fd.gsub) || ctx.system[0].get().is_some() {
        substitute(&ctx, &mut items, gsub_mask);
    }
    apply_kerning(&ctx, &mut items, &mut kern_cache);

    let mut out = TextLayout {
        glyphs: Vec::with_capacity(items.len()),
        lines: Vec::new(),
        inlines: Vec::with_capacity(inlines.len()),
        width: 0.0,
        height: 0.0,
        text_len,
    };
    let max_w = options.max_width;
    let mut ps = 0usize;
    for &pe in &para_ends {
        break_paragraph(&ctx, &items, ps, pe, max_w, &mut out);
        ps = pe;
    }

    // Alignment.
    let width = out.lines.iter().fold(0.0f32, |w, l| w.max(l.width));
    out.width = width;
    if options.align != TextAlign::Start {
        let avail = max_w.or(options.align_width).unwrap_or(width);
        let mut next_box = 0;
        for (li, line) in out.lines.iter().enumerate() {
            let free = avail - line.width;
            let off = match options.align {
                TextAlign::Start => 0.0,
                TextAlign::Center => free * 0.5,
                TextAlign::End => free,
            };
            let off = if off.is_finite() { off.max(0.0) } else { 0.0 };
            if off != 0.0 {
                for g in &mut out.glyphs[line.glyph_start..line.glyph_end] {
                    g.x += off;
                }
            }
            while let Some(b) = out.inlines.get_mut(next_box).filter(|b| b.line == li) {
                b.x += off;
                next_box += 1;
            }
        }
    }
    out
}

/// The item of a later character of a cluster: it shares the cluster of the
/// item before it, and its font when that font has the character. Kept out
/// of the character loop: plain text never gets here.
#[inline(never)]
fn cluster_item(ctx: &Ctx, items: &mut [Item], base_ch: char, ch: char, style: u32) -> Item {
    let n = items.len() - 1;
    restyle_base(ctx, &mut items[n], base_ch, ch);
    let prev = items[n];
    let st = ctx.style(style);
    let ignorable = is_ignorable(ch);
    let (font, glyph) = match ctx.fonts.get(FontId(prev.font)).and_then(|f| f.glyph_id(ch)) {
        Some(g) => (prev.font, g.0),
        // not in the font: a ligature can still skip it
        None if ignorable => (prev.font, NO_GLYPH),
        None => {
            let (f, g) = ctx.fonts.glyph_for(ch, st.font);
            (f.0, g.0)
        }
    };
    let advance = if ignorable { 0.0 } else { ctx.advance_px(font, glyph, st.size) };
    let hidden = match ch {
        _ if !ignorable => 0,
        '\u{200C}' => F_IGNORABLE,
        _ => F_IGNORABLE | F_SKIP,
    };
    let flags = F_CONT | hidden | (prev.flags & (F_BREAK_AFTER | F_CJK));
    Item { cluster: prev.cluster, advance, kern: 0.0, font, style, glyph, flags }
}

/// The glyph of a character its font has no glyph for, when that does not
/// matter (a joiner, a variation selector).
const NO_GLYPH: u16 = 0xFFFF;

/// Joiners and variation selectors: part of a cluster, never drawn.
#[inline]
fn is_ignorable(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// A character after the first one of a cluster can change how the first
/// one shows: U+FE0F (and the keycap mark U+20E3) ask for the emoji glyph,
/// U+FE0E for the text glyph. `base` is the cluster's first item.
fn restyle_base(ctx: &Ctx, base: &mut Item, base_ch: char, next: char) {
    let emoji = match next {
        '\u{FE0F}' => grapheme::is_emoji(base_ch),
        '\u{20E3}' => matches!(base_ch, '0'..='9' | '#' | '*'),
        '\u{FE0E}' => false,
        _ => return,
    };
    // in a colour font now?
    let color_font = |id: u32| ctx.fonts.get(FontId(id)).is_some_and(Font::has_color);
    if emoji == color_font(base.font) || base.flags & (F_CONT | F_MARK) != 0 {
        return;
    }
    let st = ctx.style(base.style);
    let (f, g) = if emoji { ctx.fonts.glyph_for_emoji(base_ch, st.font) } else { ctx.fonts.glyph_for(base_ch, st.font) };
    if color_font(f.0) != emoji {
        return; // no font shows it the other way
    }
    base.font = f.0;
    base.glyph = g.0;
    base.advance = ctx.advance_px(f.0, g.0, st.size) + st.letter_spacing;
}

/// Apply GSUB substitutions to runs of items (see the module docs).
fn substitute(ctx: &Ctx, items: &mut [Item], mask: u8) {
    let mut buf: Vec<(u16, u16)> = Vec::new();
    let n = items.len();
    let mut s = 0;
    while s < n {
        let first = items[s];
        let fd = ctx.fd(first.font);
        let font = match fd.font {
            Some(f) if fd.gsub && first.flags & NOSUB_MASK == 0 => f,
            _ => {
                hide_ignorable(ctx, &mut items[s]);
                s += 1;
                continue;
            }
        };
        let mut hit = font.gsub_may_cover(first.glyph);
        // the run holds a cluster of several characters: glyph composition applies
        let mut cluster = first.flags & F_CONT != 0;
        let mut e = s + 1;
        while e < n {
            let c = &items[e];
            if c.font != first.font
                || c.style != first.style
                || c.flags & NOSUB_MASK != 0
                || can_break_before(&items[e - 1], c)
            {
                break;
            }
            hit |= font.gsub_may_cover(c.glyph);
            cluster |= c.flags & F_CONT != 0;
            e += 1;
        }
        if cluster {
            substitute_run(ctx, font, &mut items[s..e], mask | gsub::FEAT_CCMP, true, &mut buf);
            items[s..e].iter_mut().for_each(|it| hide_ignorable(ctx, it));
        } else if hit && mask != 0 {
            substitute_run(ctx, font, &mut items[s..e], mask, false, &mut buf);
        }
        s = e;
    }
}

/// A joiner or variation selector that no ligature took in draws nothing.
#[inline]
fn hide_ignorable(ctx: &Ctx, it: &mut Item) {
    if it.flags & (F_IGNORABLE | F_LIG) == F_IGNORABLE {
        let (f, g) = ctx.space_glyph(ctx.style(it.style).font);
        it.font = f.0;
        it.glyph = g.0;
        it.advance = 0.0;
    }
}

/// `clusters`: some cluster of the run has several characters.
fn substitute_run(ctx: &Ctx, font: &Font, run: &mut [Item], mask: u8, clusters: bool, buf: &mut Vec<(u16, u16)>) {
    let st = *ctx.style(run[0].style);
    // Like browsers: no ligatures with letter spacing (single substitutions
    // still apply). The characters of one cluster always join.
    let lig_ok = st.letter_spacing == 0.0;
    buf.clear();
    if clusters {
        buf.extend(run.iter().map(|it| (it.glyph, if it.flags & F_SKIP != 0 { 1 | gsub::IGNORABLE } else { 1 })));
    } else {
        buf.extend(run.iter().map(|it| (it.glyph, 1u16)));
    }
    font.gsub_apply(mask, buf);
    let fid = run[0].font;
    let mut p = 0usize;
    for &(g, count) in buf.iter() {
        let count = ((count & !gsub::IGNORABLE) as usize).max(1);
        if p + count > run.len() {
            break; // never happens with consistent counts; keep the rest as it is
        }
        if count == 1 {
            if run[p].glyph != g {
                run[p].glyph = g;
                run[p].advance = ctx.advance_px(fid, g, st.size) + st.letter_spacing;
            }
            p += 1;
            continue;
        }
        // caret places inside the ligature: one per cluster it joins
        let places = if clusters { 1 + run[p..p + count].windows(2).filter(|w| w[0].cluster != w[1].cluster).count() } else { count };
        if places > 1 && !lig_ok {
            break;
        }
        let part = ctx.advance_px(fid, g, st.size) / places as f32;
        let (sf, sg) = ctx.space_glyph(st.font);
        // a colour glyph is marked as such by its font id
        if font.has_color() {
            let face = FontId(fid).face().0;
            run[p].font = if font.glyph_kind(GlyphId(g)) != GlyphKind::Outline { face | FontId::COLOR } else { face };
        }
        run[p].glyph = g;
        run[p].advance = part;
        let mut cluster = run[p].cluster;
        for it in &mut run[p + 1..p + count] {
            it.font = sf.0;
            it.glyph = sg.0;
            it.advance = if it.cluster != cluster { part } else { 0.0 };
            cluster = it.cluster;
            it.flags |= F_LIG;
        }
        p += count;
    }
}

/// Pair kerning between neighbours with the same font and size. Marks and
/// paragraph terminators do not kern; a ligature kerns with its glyph (the
/// value goes on its last continuation item, just before the next glyph).
fn apply_kerning(ctx: &Ctx, items: &mut [Item], cache: &mut KernCache) {
    let mut left: Option<usize> = None;
    for i in 0..items.len() {
        let cur = items[i];
        if cur.flags & F_LIG != 0 {
            continue;
        }
        if cur.flags & F_MARK == 0
            && let Some(li) = left
        {
            let l = items[li];
            let fd = ctx.fd(cur.font);
            if l.font == cur.font
                && l.flags & (F_MARK | F_TERM) == 0
                && fd.kerning
                && let Some(f) = fd.font
            {
                let size = ctx.style(cur.style).size;
                if ctx.style(l.style).size == size {
                    let k = cache.get(f, cur.font, l.glyph, cur.glyph);
                    if k != 0.0 {
                        items[i - 1].kern = k * fd.inv_upem * size;
                    }
                }
            }
        }
        left = Some(i);
    }
}

fn break_paragraph(ctx: &Ctx, items: &[Item], ps: usize, pe: usize, max_w: Option<f32>, out: &mut TextLayout) {
    let mut ls = ps;
    let mut last_brk = 0usize;
    let mut x = 0.0f32;
    let mut i = ps;
    while i < pe {
        let it = &items[i];
        if i > ls && can_break_before(&items[i - 1], it) {
            last_brk = i;
        }
        let kern = if i > ls { items[i - 1].kern } else { 0.0 };
        let nx = x + kern + it.advance;
        if let Some(mw) = max_w
            && i > ls && it.flags & F_SPACE == 0 && nx > mw + 1e-3 {
                let brk = if last_brk > ls {
                    last_brk
                } else {
                    // Emergency break at a character (unit) boundary.
                    let mut b = i;
                    while b > ls && items[b].flags & INNER_MASK != 0 {
                        b -= 1;
                    }
                    b
                };
                if brk > ls {
                    emit_line(ctx, items, ls, brk, pe, out);
                    ls = brk;
                    last_brk = 0;
                    x = 0.0;
                    for j in brk..i {
                        if j > brk {
                            x += items[j - 1].kern;
                        }
                        x += items[j].advance;
                    }
                    continue;
                }
            }
        x = nx;
        i += 1;
    }
    emit_line(ctx, items, ls, pe, pe, out);
}

fn emit_line(ctx: &Ctx, items: &[Item], ls: usize, le: usize, pe: usize, out: &mut TextLayout) {
    let glyph_start = out.glyphs.len();
    let mut x = 0.0f32;
    let mut width = 0.0f32;
    let mut max_top = f32::NEG_INFINITY;
    let mut max_bottom = f32::NEG_INFINITY;
    let only_term = le - ls == 1;
    let mut last_metrics = u32::MAX;
    let inline_start = out.inlines.len();
    // Tallest boxes that hang from the line top / stand on the line bottom.
    let (mut top_h, mut bottom_h) = (0.0f32, 0.0f32);
    for j in ls..le {
        let it = &items[j];
        if j > ls {
            x += items[j - 1].kern;
        }
        if it.flags & F_INLINE != 0 {
            let b = &ctx.inlines[out.inlines.len()];
            out.inlines.push(InlinePos { x, y: 0.0, line: out.lines.len() });
            x += it.advance;
            width = x;
            let h = b.height.max(0.0);
            match b.align {
                InlineAlign::Baseline(up) => {
                    max_top = max_top.max(up);
                    max_bottom = max_bottom.max(h - up);
                }
                InlineAlign::Top => top_h = top_h.max(h),
                InlineAlign::Bottom => bottom_h = bottom_h.max(h),
            }
            continue;
        }
        let st = ctx.style(it.style);
        out.glyphs.push(PositionedGlyph {
            font: FontId(it.font),
            glyph: GlyphId(it.glyph),
            x,
            y: 0.0,
            size: st.size,
            color: st.color,
            cluster: it.cluster,
        });
        x += it.advance;
        if it.flags & F_SPACE == 0 {
            width = x;
        }
        // The line box comes from the fonts the text asked for. A fallback
        // font (emoji, another script) never changes a line's height.
        if (it.flags & (F_TERM | F_LIG) == 0 || only_term)
            && last_metrics != it.style {
                last_metrics = it.style;
                let fd = ctx.fd(st.font.0);
                let a = fd.asc * st.size;
                let d = fd.desc * st.size;
                let hl = (st.size * st.line_height - (a + d)) * 0.5;
                max_top = max_top.max(hl + a);
                max_bottom = max_bottom.max(hl + d);
            }
    }
    if !max_top.is_finite() || !max_bottom.is_finite() {
        max_top = 0.0;
        max_bottom = 0.0;
    }
    // a box taller than the line makes the line grow away from its edge
    max_bottom += (top_h - (max_top + max_bottom)).max(0.0);
    max_top += (bottom_h - (max_top + max_bottom)).max(0.0);
    let top = out.height;
    let baseline = top + max_top;
    let height = (max_top + max_bottom).max(0.0);
    for g in &mut out.glyphs[glyph_start..] {
        g.y = baseline;
    }
    for (pos, b) in out.inlines[inline_start..].iter_mut().zip(&ctx.inlines[inline_start..]) {
        pos.y = match b.align {
            InlineAlign::Baseline(up) => baseline - up,
            InlineAlign::Top => top,
            InlineAlign::Bottom => top + height - b.height.max(0.0),
        };
    }
    let start = items[ls].cluster;
    let end = if le < pe { items[le].cluster } else { items[pe - 1].cluster };
    out.lines.push(LineInfo { top, baseline, height, width, start, end, glyph_start, glyph_end: out.glyphs.len() });
    out.height += height;
}

/// First glyph x of the caret unit at or before `offset` within the line.
pub(crate) fn caret(l: &TextLayout, offset: usize) -> (f32, f32, f32) {
    if l.lines.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let offset = offset.min(l.text_len);
    let li = l.lines.partition_point(|ln| ln.start <= offset).saturating_sub(1);
    let line = &l.lines[li];
    let gl = l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
    if gl.is_empty() {
        return (0.0, line.top, line.height);
    }
    let k = gl.partition_point(|g| g.cluster <= offset);
    let x = if k == 0 {
        gl[0].x
    } else {
        let c = gl[k - 1].cluster;
        let first = gl.partition_point(|g| g.cluster < c);
        gl[first.min(k - 1)].x
    };
    (x, line.top, line.height)
}

pub(crate) fn hit_test(l: &TextLayout, x: f32, y: f32) -> usize {
    if l.lines.is_empty() {
        return 0;
    }
    let li = l.lines.partition_point(|ln| ln.top + ln.height <= y).min(l.lines.len() - 1);
    let line = &l.lines[li];
    let gl = l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
    let mut best = line.start;
    let mut best_d = f32::INFINITY;
    let mut prev_cluster = usize::MAX;
    for g in gl {
        if g.cluster == prev_cluster {
            continue;
        }
        prev_cluster = g.cluster;
        let d = (g.x - x).abs();
        if d < best_d {
            best_d = d;
            best = g.cluster;
        }
    }
    best
}
