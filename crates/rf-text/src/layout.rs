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
//! - Marks (Arabic vowel signs, Hebrew points, combining accents) are put
//!   on their base by the font's GPOS anchors when it has them (`attach_marks`).
//! - Right-to-left and mixed text: see the `bidi` part at the end of this
//!   file. Text that is all left to right skips it: one scan of the text
//!   ([`bidi::has_rtl`]) decides.
//! - `LineInfo::end` excludes the line break characters; for soft-wrapped lines
//!   `end` equals the next line's `start`, and that offset belongs to the next line.

use crate::*;

const F_SPACE: u32 = 1;
const F_BREAK_AFTER: u32 = 2;
const F_NO_BREAK_BEFORE: u32 = 4;
const F_CJK: u32 = 8;
const F_MARK: u32 = 16;
const F_TERM: u32 = 32;
const F_DIGIT: u32 = 64;
/// Continuation glyph: a later character of a ligature.
const F_LIG: u32 = 128;
/// Never part of a substitution (tabs, controls).
const F_NOSUB: u32 = 256;
/// An inline box (no glyph). The boxes are in text order, so the n-th such
/// item is the n-th box.
const F_INLINE: u32 = 512;
/// Items that end a substitution run.
/// Most system fonts one layout call can use.
const MAX_SYSTEM_FONTS: usize = 32;
/// (`F_LIG` is in it for the clusters of the cluster fallback, which are
/// joined before the substitutions.)
const NOSUB_MASK: u32 = F_SPACE | F_MARK | F_TERM | F_NOSUB | F_SMALL | F_LIG;
/// A later character of a grapheme cluster that is not a combining mark
/// (part of an emoji sequence, a Hangul jamo, a spacing mark).
const F_CONT: u32 = 1024;
/// A joiner or variation selector: never drawn.
const F_IGNORABLE: u32 = 2048;
/// With `F_IGNORABLE`: a ligature may form across it (all but U+200C, the
/// non-joiner, which is there to stop that).
const F_SKIP: u32 = 4096;
/// Items that can not start a line or a caret unit.
const INNER_MASK: u32 = F_MARK | F_LIG | F_CONT | F_HYPH;
/// A tab: its advance is the distance of the tab stops, and where it ends
/// is found when its line is placed (`tab_to_stop`).
const F_TAB: u32 = 8192;
/// A capital letter drawn at [`SMALL_CAPS_SCALE`] of the size: a small
/// capital made for a font that has none (`caps_glyph`).
const F_SMALL: u32 = 16384;
/// A place to break inside a word that `hyphens: auto` found: an item
/// with no width and no text of its own after a letter (it has the
/// letter's cluster). A line that breaks after it shows a hyphen, as at a
/// soft hyphen (`hyphenate`).
const F_HYPH: u32 = 32768;
/// A line may break before this item: it is next to an atomic inline box
/// ([`InlineKind::Atomic`], see `atomic_breaks`).
const F_BOX_BREAK: u32 = 1 << 16;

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
    flags: u32,
}

struct FontData<'a> {
    font: Option<&'a Font>,
    /// `size-adjust` / unitsPerEm: font units to em of the font size.
    inv_upem: f32,
    /// `size-adjust` of the face ([`Font::size_adjust`]): its glyphs are
    /// drawn at the font size times this.
    scale: f32,
    /// Ascender / descender (positive) in em.
    asc: f32,
    desc: f32,
    /// The line gap of the font, in em.
    gap: f32,
    kerning: bool,
    /// The font has GSUB lookups for the enabled features.
    gsub: bool,
    /// The font places marks (GPOS).
    marks: bool,
}

impl FontData<'_> {
    fn new<'f>(font: Option<&'f Font>, gsub_mask: u8, extra: &[([u8; 4], u16)]) -> FontData<'f> {
        match font {
            Some(f) => {
                let m = f.metrics();
                // (the metrics are scaled by size-adjust already)
                let inv = 1.0 / m.units_per_em.max(1) as f32;
                FontData {
                    font: Some(f),
                    inv_upem: inv * f.size_adjust(),
                    scale: f.size_adjust(),
                    asc: m.ascender * inv,
                    desc: -m.descender * inv,
                    gap: m.line_gap.max(0.0) * inv,
                    kerning: f.has_kerning(),
                    gsub: f.gsub_features() & (gsub_mask | gsub::FEAT_CCMP | gsub::FEAT_FORMS) != 0 || (!extra.is_empty() && f.gsub_has_extra(extra)),
                    marks: f.has_marks(),
                }
            }
            None => FontData { font: None, inv_upem: 0.0, scale: 1.0, asc: 0.8, desc: 0.2, gap: 0.0, kerning: false, gsub: false, marks: false },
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
fn classify(c: char) -> u32 {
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
        // the iteration marks and the wave dash and double hyphen (UAX #14
        // class NS: no break before them, but with `line-break: loose`)
        '\u{3005}' | '\u{303B}' | '\u{309D}' | '\u{309E}' | '\u{30FD}' | '\u{30FE}' | '\u{301C}' | '\u{30A0}' => F_NO_BREAK_BEFORE | F_CJK,
        _ if is_cjk(c) => F_CJK,
        _ => 0,
    }
}

/// Invisible, zero-advance characters (controls, joiners, BOM, soft hyphen).
#[inline]
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}'..='\u{C}' | '\u{E}'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

/// Small kana and the prolonged sound mark (UAX #14 class CJ): with
/// `line-break: strict` no line starts with them.
#[inline]
fn is_small_kana(c: char) -> bool {
    matches!(
        c,
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ' | 'ー' | '\u{31F0}'..='\u{31FF}' | '\u{FF67}'..='\u{FF70}'
    )
}

/// The flags of character `ch` (`flags` from [`classify`]) with the rules
/// of `line-break` other than normal. Text with the normal rules never
/// gets here.
#[cold]
#[inline(never)]
fn line_break_flags(ch: char, flags: u32, mode: LineBreak) -> u32 {
    match mode {
        // (break-all does the rest: `Rules::all`)
        LineBreak::Anywhere => flags & !F_NO_BREAK_BEFORE,
        LineBreak::Strict if is_small_kana(ch) => flags | F_NO_BREAK_BEFORE,
        LineBreak::Loose if matches!(ch, '\u{3005}' | '\u{303B}' | '\u{309D}' | '\u{309E}' | '\u{30FD}' | '\u{30FE}' | '\u{301C}' | '\u{30A0}') => flags & !F_NO_BREAK_BEFORE,
        _ => flags,
    }
}

/// The breaking rules of a layout, in the form the line breaker reads.
#[derive(Clone, Copy)]
struct Rules {
    /// The flags that allow a break between two items when either has
    /// one: `F_CJK`; none with `keep-all`; every item with `break-all`.
    between: u32,
    /// Every item may be broken before (`break-all`).
    all: bool,
    keep_words: bool,
    break_spaces: bool,
    /// Spaces at the end of a line take room (`pre`).
    end_spaces: bool,
}

impl Rules {
    fn new(options: &LayoutOptions) -> Rules {
        let (between, all) = match options.word_break {
            WordBreak::Normal => (F_CJK, false),
            WordBreak::BreakAll => (0, true),
            WordBreak::KeepAll => (0, false),
        };
        let all = all || options.line_break == LineBreak::Anywhere;
        Rules { between, all, keep_words: options.keep_words, break_spaces: options.break_spaces, end_spaces: options.keep_end_spaces }
    }
}

#[inline]
fn can_break_before(rules: Rules, prev: &Item, cur: &Item) -> bool {
    if cur.flags & (F_SPACE | F_NO_BREAK_BEFORE | F_TERM | INNER_MASK) != 0 {
        // (with `break-spaces` a line may break after every space)
        return rules.break_spaces && prev.flags & F_SPACE != 0 && cur.flags & (F_TERM | INNER_MASK) == 0;
    }
    if (prev.flags & F_SPACE) | (cur.flags & F_BOX_BREAK) != 0 {
        return true;
    }
    if prev.flags & F_BREAK_AFTER != 0 && cur.flags & F_DIGIT == 0 {
        return true;
    }
    (prev.flags | cur.flags) & rules.between != 0 || rules.all
}

struct Ctx<'a> {
    fonts: &'a FontCollection,
    spans: &'a [Span<'a>],
    inlines: &'a [InlineBox],
    fdata: Vec<FontData<'a>>,
    /// System fonts and variable font instances seen in this layout:
    /// (face, data), filled in order.
    system: [std::cell::OnceCell<(u32, FontData<'a>)>; MAX_SYSTEM_FONTS],
    gsub_mask: u8,
    /// The other OpenType features asked for (`Features::extra`).
    extra: FeatureList,
    missing: FontData<'a>,
    default_style: TextStyle,
    /// `LayoutOptions::strut`: the paragraph's own font and line height.
    strut: Option<TextStyle>,
    /// `LayoutOptions`: the first line's indent and the breaking rules.
    indent: f32,
    /// `LayoutOptions::hyphen`: what a line that breaks inside a word ends with.
    hyphen: [char; 4],
    rules: Rules,
    /// A font of the collection has a `size-adjust` (its glyphs are drawn
    /// at another size).
    adjusted: bool,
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
        if face & (FontId::SYSTEM | FontId::INSTANCE) != 0 {
            return self.other_fd(face);
        }
        self.fdata.get(face as usize).unwrap_or(&self.missing)
    }
    /// The data of a system font or of an instance of a variable font: not
    /// in `fdata` (that has the added fonts by number), so kept as they
    /// come up.
    #[cold]
    fn other_fd(&self, face: u32) -> &FontData<'a> {
        for slot in &self.system {
            let (f, fd) = slot.get_or_init(|| (face, FontData::new(self.fonts.get(FontId(face)), self.gsub_mask, self.extra.as_slice())));
            if *f == face {
                return fd;
            }
        }
        &self.missing // more such fonts than slots: draws nothing
    }
    #[inline]
    fn advance_px(&self, font: u32, glyph: u16, size: f32) -> f32 {
        self.advance_em(font, GlyphId(glyph)) * size
    }
    /// The advance of a glyph in em: the font's, and wider for a face drawn
    /// heavier ([`Font::synth_advance`]; glyphs without advance, like
    /// marks, stay at 0).
    #[inline]
    fn advance_em(&self, font: u32, glyph: GlyphId) -> f32 {
        let fd = self.fd(font);
        let Some(f) = fd.font else { return 0.0 };
        let units = f.advance(glyph);
        let em = units * fd.inv_upem;
        if font & (FontId::BOLD | FontId::WEIGHT) == 0 || units == 0.0 { em } else { em + f.synth_advance(FontId(font).synth_weight()) }
    }
    /// Like `advance_em`, for the glyph of `ch`. A face drawn at another
    /// weight takes an advance between its own and that of the real face
    /// it goes towards ([`FontCollection::weight_partner`]), so widths
    /// grow glyph by glyph to those of that face, with no jump where the
    /// face changes.
    #[inline]
    fn advance_char(&self, font: u32, glyph: GlyphId, ch: char) -> f32 {
        if font & (FontId::BOLD | FontId::WEIGHT) == 0 {
            return self.advance_em(font, glyph);
        }
        self.mixed_advance(font, glyph, ch).unwrap_or_else(|| self.advance_em(font, glyph))
    }
    #[cold]
    fn mixed_advance(&self, font: u32, glyph: GlyphId, ch: char) -> Option<f32> {
        let fd = self.fd(font);
        let own = fd.font?.advance(glyph);
        if own == 0.0 {
            return Some(0.0);
        }
        let (partner, t) = self.fonts.weight_partner(FontId(font))?;
        let pf = self.fonts.get(partner)?;
        let theirs = pf.advance(pf.glyph_id(ch)?) * pf.size_adjust() / pf.metrics().units_per_em.max(1) as f32;
        Some(own * fd.inv_upem * (1.0 - t) + theirs * t)
    }
    fn space_glyph(&self, font: FontId) -> (FontId, GlyphId) {
        self.fonts.glyph_for(' ', font)
    }
}

/// Small per-call cache of ASCII glyph lookups for one preferred font.
struct AsciiCache {
    font: u32,
    family: FamilyList,
    entries: [(u32, u16, f32); 128],
    valid: [bool; 128],
}

/// Direct-mapped cache of pair kerning values (font units). There is one
/// per thread and it is kept from layout to layout: the table (32 KB) is
/// made once, and a pair that one text looked up is there for the next.
struct KernCache {
    entries: Vec<(u64, f32)>,
    /// The fonts the entries are for. A key holds the place of its font in
    /// this list. The fonts' tables are held here, so no other font can
    /// take the place of one in the list.
    fonts: Vec<Arc<crate::font::FontInfo>>,
}

thread_local! {
    static KERN: std::cell::RefCell<KernCache> = const { std::cell::RefCell::new(KernCache { entries: Vec::new(), fonts: Vec::new() }) };
}

impl KernCache {
    const BITS: u32 = 11;
    /// With more fonts than this the cache starts over.
    const MAX_FONTS: usize = 64;

    /// The number of `f` in the keys.
    fn font(&mut self, f: &Font) -> u32 {
        if let Some(i) = self.fonts.iter().position(|x| Arc::ptr_eq(x, &f.info)) {
            return i as u32;
        }
        if self.fonts.len() >= Self::MAX_FONTS {
            self.fonts.clear();
            self.entries.iter_mut().for_each(|e| e.0 = u64::MAX);
        }
        self.fonts.push(f.info.clone());
        self.fonts.len() as u32 - 1
    }

    /// `font`: the number `Self::font` gave for `f`.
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
    let mut ctx = Ctx::new(fonts, spans, inlines, features, Rules::new(options));
    let parts = shape(&ctx, options);
    ctx.set_indent(options, parts.bidi_on);
    lines(&ctx, &parts, options)
}

impl<'a> Ctx<'a> {
    fn new(fonts: &'a FontCollection, spans: &'a [Span<'a>], inlines: &'a [InlineBox], features: &Features, rules: Rules) -> Ctx<'a> {
        let (gsub_mask, extra) = (features.gsub_mask(), features.extra);
        let fdata: Vec<FontData> = (0..fonts.len()).map(|i| FontData::new(fonts.get(FontId(i as u32)), gsub_mask, extra.as_slice())).collect();
        Ctx {
            fonts,
            spans,
            inlines,
            adjusted: fdata.iter().any(|f| f.scale != 1.0),
            fdata,
            system: Default::default(),
            gsub_mask,
            extra,
            missing: FontData::new(None, 0, &[]),
            default_style: TextStyle::default(),
            strut: None,
            indent: 0.0,
            hyphen: ['\0'; 4],
            rules,
        }
    }

    /// The indent of the first line (text with right-to-left parts has
    /// none), the hyphen and the strut.
    fn set_indent(&mut self, options: &LayoutOptions, bidi_on: bool) {
        self.hyphen = options.hyphen;
        self.strut = options.strut;
        self.indent = if options.indent != 0.0 && !bidi_on && options.indent.is_finite() { options.indent } else { 0.0 };
    }
}

/// What shaping makes of a text: its items in text order (the glyphs
/// chosen, joined and kerned) and what the line breaker needs besides
/// them. No width is in it: the same parts give the lines for any width.
struct Parts {
    items: Vec<Item>,
    /// Item index one past each paragraph's terminator.
    para_ends: Vec<usize>,
    bidi: Option<BidiText>,
    /// The marks the font places (see `attach_marks`).
    attached: Vec<Attach>,
    text_len: usize,
    /// A soft hyphen is in the text.
    shy: bool,
    /// Right-to-left or mixed text.
    bidi_on: bool,
}

/// Text that is shaped and not yet broken into lines (see [`crate::shape`]).
pub struct ShapedText {
    parts: Parts,
    /// The style of every span.
    styles: Vec<TextStyle>,
    inlines: Vec<InlineBox>,
    features: Features,
    rules: Rules,
    /// The system fonts and font instances of the text, in the order the
    /// shaping came to them.
    system: Vec<u32>,
}

impl ShapedText {
    /// The lines of the text for `options`: the wrap width, the alignment,
    /// the width to align in and the indent are read from it. The
    /// direction, the breaking rules and `no_hyphens` are the ones the
    /// text was shaped with. The result is the one [`crate::layout_inline_features`]
    /// gives for the same text and options.
    pub fn layout(&self, fonts: &FontCollection, options: &LayoutOptions) -> TextLayout {
        let spans: Vec<Span> = self.styles.iter().map(|&style| Span { text: "", style }).collect();
        let mut ctx = Ctx::new(fonts, &spans, &self.inlines, &self.features, self.rules);
        for &face in &self.system {
            ctx.other_fd(face);
        }
        ctx.set_indent(options, self.parts.bidi_on);
        lines(&ctx, &self.parts, options)
    }

    /// The bytes the shaped text holds outside itself.
    pub fn heap_bytes(&self) -> usize {
        fn bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        let p = &self.parts;
        let bidi = p.bidi.as_ref().map_or(0, |b| bytes(&b.classes) + bytes(&b.levels) + bytes(&b.para) + bytes(&b.forms));
        bytes(&p.items) + bytes(&p.para_ends) + bytes(&p.attached) + bidi + bytes(&self.styles) + bytes(&self.inlines) + bytes(&self.system)
    }
}

/// Shape a text and keep the result, to break it into lines for more than
/// one width.
pub(crate) fn shape_text(fonts: &FontCollection, spans: &[Span], inlines: &[InlineBox], options: &LayoutOptions, features: &Features) -> ShapedText {
    let rules = Rules::new(options);
    let ctx = Ctx::new(fonts, spans, inlines, features, rules);
    let mut parts = shape(&ctx, options);
    parts.items.shrink_to_fit();
    let system = ctx.system.iter().map_while(|s| s.get().map(|s| s.0)).collect();
    ShapedText { parts, styles: spans.iter().map(|s| s.style).collect(), inlines: inlines.to_vec(), features: *features, rules, system }
}

/// Choose, join and kern the glyphs of the text of `ctx`.
fn shape(ctx: &Ctx, options: &LayoutOptions) -> Parts {
    let (fonts, spans, inlines, gsub_mask) = (ctx.fonts, ctx.spans, ctx.inlines, ctx.gsub_mask);
    let text_len: usize = spans.iter().map(|s| s.text.len()).sum();
    let mut items: Vec<Item> = Vec::with_capacity(text_len + 1);
    // Right-to-left or mixed text.
    // Without the `bidi` feature all text is laid out left to right, and
    // Arabic letters keep their isolated forms (the tables are left out).
    let bidi_on = cfg!(feature = "bidi") && (options.direction == Direction::Rtl || spans.iter().any(|s| bidi::has_rtl(s.text)));
    // Some item is a combining mark (see `clusters` for the other marks).
    let mut marks = false;
    // a soft hyphen is in the text
    let mut shy = false;
    // Item index one past each paragraph's terminator.
    let mut para_ends: Vec<usize> = Vec::new();

    let mut cache = AsciiCache { font: u32::MAX, family: FamilyList::default(), entries: [(0, 0, 0.0); 128], valid: [false; 128] };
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
                push_term(&mut items, cluster, si, ctx);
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
                let item = cluster_item(ctx, &mut items, base_ch, ch, si);
                items.push(item);
                clusters = true;
                continue;
            }
            let (font, mut glyph, mut advance, mut flags);
            base_ch = ch;
            if mark {
                marks = true;
                let prev = items[items.len() - 1];
                let pf = FontId(prev.font);
                let (f, g) = match fonts.get(pf).and_then(|f| f.glyph_id(ch)) {
                    Some(g) => (pf, g),
                    None => fonts.glyph_for_list(ch, st.font, st.family),
                };
                font = f.0;
                glyph = g.0;
                advance = ctx.advance_px(font, glyph, st.size);
                flags = F_MARK | F_NO_BREAK_BEFORE | (prev.flags & (F_BREAK_AFTER | F_CJK));
            } else if ch == '\t' {
                let (f, g) = ctx.space_glyph(st.font);
                font = f.0;
                glyph = g.0;
                // (the distance of the tab stops; `tab_to_stop` gives the advance)
                advance = match options.tab_size {
                    TabSize::Spaces(n) => n * (ctx.advance_px(font, glyph, st.size) + st.letter_spacing + st.word_spacing),
                    TabSize::Px(px) => px,
                };
                advance = if advance.is_finite() { advance.max(0.0) } else { 0.0 };
                flags = F_SPACE | F_NOSUB | if advance > 0.0 { F_TAB } else { 0 };
            } else if is_invisible(ch) {
                let (f, g) = ctx.space_glyph(st.font);
                font = f.0;
                glyph = g.0;
                advance = 0.0;
                flags = classify(ch) | F_NOSUB;
                if ch == '\u{AD}' {
                    shy = true;
                    if options.no_hyphens {
                        flags &= !F_BREAK_AFTER;
                    }
                }
            } else {
                let mut small = 0;
                if st.caps != Caps::Normal && ch.is_alphabetic() {
                    let (f, g, made) = caps_glyph(ctx, &st, ch);
                    font = f;
                    glyph = g;
                    advance = ctx.advance_em(font, GlyphId(glyph)) * if made { st.size * SMALL_CAPS_SCALE } else { st.size };
                    small = if made { F_SMALL } else { 0 };
                } else if (ch as u32) < 128 {
                    if cache.font != st.font.0 || cache.family != st.family {
                        (cache.font, cache.family) = (st.font.0, st.family);
                        cache.valid = [false; 128];
                    }
                    let i = ch as usize;
                    if !cache.valid[i] {
                        let (f, g) = fonts.glyph_for_list(ch, st.font, st.family);
                        let units = ctx.advance_char(f.0, g, ch);
                        cache.entries[i] = (f.0, g.0, units);
                        cache.valid[i] = true;
                    }
                    let (f, g, units) = cache.entries[i];
                    font = f;
                    glyph = g;
                    advance = units * st.size;
                    if st.tabular
                        && ch.is_ascii_digit()
                        && let Some(g) = tabular_digit(ctx, font, glyph)
                    {
                        (glyph, advance) = (g, ctx.advance_px(font, g, st.size));
                    }
                } else {
                    // from U+231A on a character can show as emoji by default
                    let emoji = ch >= '\u{231A}' && grapheme::is_emoji_presentation(ch);
                    let (f, g) = if emoji { fonts.glyph_for_emoji(ch, st.font) } else { fonts.glyph_for_list(ch, st.font, st.family) };
                    font = f.0;
                    glyph = g.0;
                    advance = ctx.advance_char(font, g, ch) * st.size;
                }
                advance += st.letter_spacing;
                flags = classify(ch) | small;
                if options.line_break != LineBreak::Normal {
                    flags = line_break_flags(ch, flags, options.line_break);
                }
                if st.word_spacing != 0.0 && flags & F_SPACE != 0 {
                    advance += st.word_spacing;
                }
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
    push_term(&mut items, text_len, end_style, ctx);
    para_ends.push(items.len());
    if inlines.iter().any(|b| b.kind == InlineKind::Atomic) {
        atomic_breaks(spans, inlines, &mut items);
    }
    // `hyphens: auto`: the places to break inside words (text with
    // right-to-left parts is not hyphenated)
    if options.hyphenate && !bidi_on && hyphenate(ctx, spans, &mut items, &mut para_ends) {
        shy = true;
    }

    let bidi_text = if bidi_on { Some(bidi_prepare(ctx, &mut items, &para_ends, options)) } else { None };
    let forms = bidi_text.as_ref().map_or(&[][..], |b| &b.forms[..]);
    // (only a collection with a cluster fallback, the web build's, gets here)
    if fonts.cluster_fallback().is_some() && spans.iter().any(|s| !s.text.is_ascii()) {
        fallback_clusters(ctx, &mut items);
    }
    if clusters || ctx.fdata.iter().any(|fd| fd.gsub) || ctx.system[0].get().is_some() {
        substitute(ctx, &mut items, gsub_mask, forms);
    }
    let attached = if marks || clusters { attach_marks(ctx, &mut items) } else { Vec::new() };
    apply_kerning(ctx, &mut items);
    Parts { items, para_ends, bidi: bidi_text, attached, text_len, shy, bidi_on }
}

/// Mark the places to break around atomic inline boxes with `F_BOX_BREAK`
/// (CSS Text 3, 5.1: a soft wrap opportunity before and after an atomic
/// inline; UAX #14 treats it as U+FFFC, class CB). The room at the start
/// of a span goes with what follows it and the room at the end of a span
/// with what is before it, so a break goes before the one and after the
/// other. A line does not break next to characters that hold on to their
/// neighbours: after an opening bracket, a quotation mark or a no-break
/// space; before a closing mark, a hyphen, a quotation mark or a no-break
/// space.
#[cold]
#[inline(never)]
fn atomic_breaks(spans: &[Span], inlines: &[InlineBox], items: &mut [Item]) {
    // the kind of each box item (`None`: text)
    let mut kinds = Vec::with_capacity(items.len());
    let mut next = 0usize;
    for it in items.iter() {
        kinds.push((it.flags & F_INLINE != 0).then(|| {
            next += 1;
            inlines.get(next - 1).map_or(InlineKind::Lead, |b| b.kind)
        }));
    }
    let ch = |at: usize| -> Option<char> {
        let mut base = 0;
        for s in spans {
            if at < base + s.text.len() {
                return s.text.get(at - base..)?.chars().next();
            }
            base += s.text.len();
        }
        None
    };
    let lead = |i: usize| matches!(kinds[i], Some(InlineKind::Lead));
    let trail = |i: usize| matches!(kinds[i], Some(InlineKind::Trail));
    // (opening brackets and quotation marks: UAX #14 classes OP and QU)
    let holds_after = |x: char| matches!(x, '(' | '[' | '{' | '\u{2018}' | '\u{201C}' | '\u{00AB}' | '\u{00BB}' | '"' | '\'') || glue(x);
    // (quotation marks; the closing brackets and marks have F_NO_BREAK_BEFORE)
    let holds_before = |x: char| matches!(x, '"' | '\'' | '\u{2019}' | '\u{201D}' | '\u{00AB}' | '\u{00BB}') || glue(x);
    let n = items.len();
    for k in 0..n {
        if kinds[k] != Some(InlineKind::Atomic) {
            continue;
        }
        // before the box and the room of spans that start with it
        let mut j = k;
        while j > 0 && lead(j - 1) {
            j -= 1;
        }
        let mut q = j;
        while q > 0 && trail(q - 1) {
            q -= 1;
        }
        let before_ok = q > 0 && {
            let p = &items[q - 1];
            p.flags & F_TERM == 0 && (kinds[q - 1].is_some() || ch(p.cluster).is_none_or(|x| !holds_after(x)))
        };
        if j > 0 && before_ok {
            items[j].flags |= F_BOX_BREAK;
        }
        // after the box and the room of spans that end with it
        let mut j = k + 1;
        while j < n && trail(j) {
            j += 1;
        }
        let mut q = j;
        while q < n && lead(q) {
            q += 1;
        }
        let Some(it) = items.get(q) else { continue };
        let after_ok = kinds[q].is_some()
            || (it.flags & (F_SPACE | F_TERM | F_NO_BREAK_BEFORE | F_BREAK_AFTER | INNER_MASK) == 0 && ch(it.cluster).is_none_or(|x| !holds_before(x)));
        if j < n && after_ok {
            items[j].flags |= F_BOX_BREAK;
        }
    }
}

/// No-break spaces and joiners (UAX #14 class GL and WJ): no line break on
/// either side.
#[inline]
fn glue(c: char) -> bool {
    matches!(c, '\u{00A0}' | '\u{202F}' | '\u{2007}' | '\u{2060}' | '\u{FEFF}' | '\u{034F}' | '\u{180E}')
}

/// Break shaped text into lines and place them: the wrap width, the
/// alignment and the indent come in here.
fn lines(ctx: &Ctx, parts: &Parts, options: &LayoutOptions) -> TextLayout {
    let Parts { items, para_ends, bidi: bidi_text, attached, .. } = parts;
    let (text_len, shy, bidi_on) = (parts.text_len, parts.shy, parts.bidi_on);
    let inlines = ctx.inlines;
    // Lines that are not plain left-to-right text are placed by `emit_visual`.
    let mut visual = (bidi_text.is_some() || !attached.is_empty()).then(|| Visual::new(bidi_text.as_ref(), attached));

    let mut out = TextLayout {
        glyphs: Vec::with_capacity(items.len()),
        lines: Vec::new(),
        inlines: Vec::with_capacity(inlines.len()),
        runs: Vec::new(),
        width: 0.0,
        height: 0.0,
        text_len,
        pieces: Vec::new(),
        unclamped: None,
    };
    let max_w = options.max_width;
    let mut ps = 0usize;
    for (pi, &pe) in para_ends.iter().enumerate() {
        if let Some(v) = &mut visual {
            v.para = bidi_text.as_ref().map_or(0, |b| b.para[pi]);
        }
        break_paragraph(ctx, items, ps, pe, max_w, options.pretty, &mut out, &mut visual);
        ps = pe;
    }

    // A line that breaks at a soft hyphen shows a hyphen.
    if shy && max_w.is_some() {
        show_hyphens(ctx, items, &mut out, &options.hyphen);
    }
    // Alignment.
    let width = out.lines.iter().fold(0.0f32, |w, l| w.max(l.width));
    out.width = width;
    let last = options.last_align();
    // (a right-to-left paragraph starts at the right)
    if options.align != TextAlign::Start || last != TextAlign::Start || bidi_on {
        // (a width to align in wins over the wrap width: balanced lines
        // are wrapped narrower than the box they are aligned in)
        let avail = options.align_width.or(max_w).unwrap_or(width);
        // justify: the spaces of the text; the ends of its paragraphs,
        // for their last lines
        let justify = options.align == TextAlign::Justify || last == TextAlign::Justify;
        let spaces: Vec<usize> = if justify { items.iter().filter(|it| it.flags & (F_SPACE | F_TERM) == F_SPACE).map(|it| it.cluster).collect() } else { Vec::new() };
        let ends: Vec<usize> = if justify || last != options.align { items.iter().filter(|it| it.flags & F_TERM != 0).map(|it| it.cluster).collect() } else { Vec::new() };
        align_lines(&mut out, options.align, last, avail, max_w.is_some(), &spaces, &ends);
    }
    if options.trim.start || options.trim.end {
        trim_box(ctx, items, &mut out, &options.trim);
    }
    out
}

/// Cut the space above the first line and below the last line down to
/// the edges `trim` names (CSS `text-box`), measured with the font of the
/// first and of the last item of those lines. Everything moves up by
/// what is cut above. A cut can be negative (an edge outside its line):
/// then room is added.
#[cold]
fn trim_box(ctx: &Ctx, items: &[Item], out: &mut TextLayout, trim: &TextBoxTrim) {
    let (Some(first), Some(last)) = (out.lines.first().copied(), out.lines.last().copied()) else { return };
    // the font and size of the text at a byte offset
    let metrics = |cluster: usize| {
        let it = items.iter().find(|it| it.cluster >= cluster && it.flags & F_INLINE == 0).or(items.last())?;
        let st = ctx.style(it.style);
        let fd = ctx.fd(st.font.0);
        let m = fd.font?.metrics();
        let em = st.size / m.units_per_em.max(1) as f32;
        Some((fd.asc * st.size, fd.desc * st.size, m.cap_height * em, m.x_height * em, st.size))
    };
    let mut top = 0.0;
    if trim.start
        && let Some((asc, _, cap, ex, size)) = metrics(first.start)
    {
        let edge = match trim.over {
            TrimOver::Text => asc,
            // (a font that does not say: 0.7 and 0.5 of the size)
            TrimOver::Cap => if cap > 0.0 { cap } else { size * 0.7 },
            TrimOver::Ex => if ex > 0.0 { ex } else { size * 0.5 },
        };
        top = first.baseline - first.top - edge;
    }
    let mut bottom = 0.0;
    if trim.end
        && let Some((_, desc, ..)) = metrics(last.start)
    {
        let edge = if trim.alphabetic { 0.0 } else { desc };
        bottom = last.top + last.height - last.baseline - edge;
    }
    if !(top.is_finite() && bottom.is_finite()) {
        return;
    }
    if top != 0.0 {
        for g in &mut out.glyphs {
            g.y -= top;
        }
        for l in &mut out.lines {
            l.top -= top;
            l.baseline -= top;
        }
        for b in &mut out.inlines {
            b.y -= top;
        }
    }
    out.height = (out.height - top - bottom).max(0.0);
}

/// Move every line of `out` to its place in `avail` pixels for `align`
/// (the lines start at x 0, or at the indent), and the last line of each
/// paragraph for `last`. `wrapped`: the text has a wrap width, so
/// `Justify` stretches the lines; `spaces` and `ends` are the clusters of
/// the spaces and of the paragraph ends, for that (`ends` is needed when
/// `last` is not `align`).
fn align_lines(out: &mut TextLayout, align: TextAlign, last: TextAlign, avail: f32, wrapped: bool, spaces: &[usize], ends: &[usize]) {
    let mut next_box = 0;
    let mut next_run = 0;
    for (li, line) in out.lines.iter_mut().enumerate() {
        let free = avail - line.width;
        let is_last = !ends.is_empty() && out.glyphs.get(line.glyph_end.saturating_sub(1)).is_some_and(|g| ends.binary_search(&g.cluster).is_ok());
        let align = if is_last { last } else { align };
        let off = match (align, line.rtl) {
            (TextAlign::Justify, _) => {
                if !line.rtl && free > 0.0 && wrapped {
                    justify(&mut out.glyphs[line.glyph_start..line.glyph_end], spaces, line.x + line.width, free);
                    line.width += free;
                }
                if line.rtl { free } else { 0.0 }
            }
            (TextAlign::Start, false) | (TextAlign::End, true) | (TextAlign::Left, _) => 0.0,
            (TextAlign::Center, _) => free * 0.5,
            (TextAlign::End, false) | (TextAlign::Start, true) | (TextAlign::Right, _) => free,
        };
        let off = if off.is_finite() { off.max(0.0) } else { 0.0 };
        if off != 0.0 {
            line.x += off;
            for g in &mut out.glyphs[line.glyph_start..line.glyph_end] {
                g.x += off;
            }
        }
        while let Some(r) = out.runs.get_mut(next_run).filter(|r| r.line == li) {
            r.x += off;
            next_run += 1;
        }
        while let Some(b) = out.inlines.get_mut(next_box).filter(|b| b.line == li) {
            b.x += off;
            next_box += 1;
        }
    }
}

/// See [`TextLayout::aligned`].
pub(crate) fn aligned(l: &TextLayout, align: TextAlign, width: f32) -> Option<TextLayout> {
    let line = l.lines.first()?;
    // (a line that is not as wide as the layout says, with a negative
    // indent, was moved when it was laid out: not known from where)
    if l.lines.len() != 1 || !l.pieces.is_empty() || line.width.to_bits() != l.width.to_bits() {
        return None;
    }
    // (text that starts at the left and has no right-to-left parts is not moved at all)
    if align == TextAlign::Start && !line.rtl && l.runs.is_empty() {
        return Some(l.clone());
    }
    let mut out = l.clone();
    // One line that is not wrapped: `Justify` stretches nothing, so the
    // spaces are not asked for. The text is one paragraph, and it ends
    // where the text ends.
    align_lines(&mut out, align, align, width, false, &[], &[l.text_len]);
    Some(out)
}

/// The lines that end at a soft hyphen (an item that may break after it
/// and has no width) or at a place `hyphens: auto` found get `hyphen`
/// there (CSS `hyphenate-character`; all `'\0'`: a hyphen), in the font
/// of the text. A hyphen of more than one character gets a glyph for
/// each, in lines without right-to-left parts.
#[cold]
fn show_hyphens(ctx: &Ctx, items: &[Item], out: &mut TextLayout, hyphen: &[char; 4]) {
    let soft: Vec<usize> = items.iter().filter(|it| it.flags & F_BREAK_AFTER != 0 && it.advance == 0.0 && it.flags & F_NOSUB != 0).map(|it| it.cluster).collect();
    let chars: &[char] = if hyphen[0] == '\0' { &['-'] } else { &hyphen[..hyphen.iter().position(|c| *c == '\0').unwrap_or(4)] };
    let last = out.lines.len().saturating_sub(1);
    // glyphs put in for the later characters, before line `i`
    let mut added = 0;
    for i in 0..out.lines.len() {
        let line = &mut out.lines[i];
        line.glyph_start += added;
        line.glyph_end += added;
        if i == last || line.glyph_end == line.glyph_start || line.rtl {
            continue;
        }
        let end = line.glyph_end - 1;
        if soft.binary_search(&out.glyphs[end].cluster).is_err() {
            continue;
        }
        let g = out.glyphs[end];
        let mut x = line.x + line.width;
        for (k, &c) in chars.iter().enumerate() {
            if k > 0 && !out.runs.is_empty() {
                break;
            }
            let (f, h) = ctx.fonts.glyph_for(c, g.font.face());
            let w = ctx.advance_px(f.0, h.0, g.size);
            let hg = PositionedGlyph { font: f, glyph: h, x, ..g };
            if k == 0 {
                out.glyphs[end] = hg;
            } else {
                out.glyphs.insert(end + k, hg);
                line.glyph_end += 1;
                added += 1;
            }
            x += w;
            line.width += w;
        }
    }
}

/// `hyphens: auto`: put an item with [`F_HYPH`] after every letter where
/// the hyphenation patterns allow a break, and move the paragraph ends
/// (see `hyphen::breaks` for the words). False when no word has such a
/// place.
#[cold]
#[inline(never)]
fn hyphenate(ctx: &Ctx, spans: &[Span], items: &mut Vec<Item>, para_ends: &mut [usize]) -> bool {
    let text: String = spans.iter().map(|s| s.text).collect();
    // the byte offsets in the text that a break may go before
    let breaks = crate::hyphen::breaks(&text);
    if breaks.is_empty() {
        return false;
    }
    let mut out: Vec<Item> = Vec::with_capacity(items.len() + breaks.len());
    let mut next = 0;
    let mut pe = 0;
    for (k, it) in items.iter().enumerate() {
        while pe < para_ends.len() && para_ends[pe] == k {
            para_ends[pe] = out.len();
            pe += 1;
        }
        // (an item before a break: the letter whose next item starts there)
        while next < breaks.len() && breaks[next] < it.cluster {
            next += 1;
        }
        out.push(*it);
        let starts_break = items.get(k + 1).is_some_and(|n| next < breaks.len() && n.cluster == breaks[next] && n.flags & INNER_MASK == 0);
        if starts_break && it.flags & (F_SPACE | F_TERM | F_INLINE | F_NOSUB) == 0 {
            // (the space glyph: it draws nothing)
            let (f, g) = ctx.space_glyph(ctx.style(it.style).font);
            out.push(Item { advance: 0.0, kern: 0.0, font: f.0, glyph: g.0, flags: F_HYPH | F_BREAK_AFTER | F_NOSUB, ..*it });
        }
    }
    while pe < para_ends.len() {
        para_ends[pe] = out.len();
        pe += 1;
    }
    *items = out;
    true
}

/// A place to break inside a word: a soft hyphen or a place `hyphens:
/// auto` found. A line that breaks there shows a hyphen.
#[inline(always)]
fn is_hyphen_point(it: &Item) -> bool {
    it.flags & (F_BREAK_AFTER | F_NOSUB) == F_BREAK_AFTER | F_NOSUB && it.advance == 0.0
}

/// The width of the hyphen a line that breaks after `it` shows (see
/// `show_hyphens`): a line breaks there only when it fits with it.
#[cold]
#[inline(never)]
fn hyphen_width(ctx: &Ctx, it: &Item) -> f32 {
    let st = ctx.style(it.style);
    let chars: &[char] = if ctx.hyphen[0] == '\0' { &['-'] } else { &ctx.hyphen[..ctx.hyphen.iter().position(|c| *c == '\0').unwrap_or(4)] };
    chars.iter().map(|&c| {
        let (f, g) = ctx.fonts.glyph_for(c, FontId(it.font).face());
        ctx.advance_px(f.0, g.0, st.size)
    }).sum()
}

/// The width of items `s..e` on a line that starts with item `s` at x 0,
/// without the spaces at its end.
fn line_width(ctx: &Ctx, items: &[Item], s: usize, e: usize) -> f32 {
    let (mut x, mut width) = (0.0, 0.0);
    for j in s..e {
        if j > s {
            x += items[j - 1].kern;
        }
        x += advance_at(ctx, &items[j], x);
        if items[j].flags & F_SPACE == 0 {
            width = x;
        }
    }
    width
}

/// How many lines at the end of a paragraph `text-wrap-style: pretty` may
/// move (Chromium's score based line breaker looks at the last four).
const PRETTY_LINES: usize = 4;

/// A last line shorter than this share of the width is short for `pretty`.
const SHORT_LAST: f32 = 0.4;

/// `text-wrap-style: pretty`, as Chromium does it: the greedy breaks stay
/// but for the last lines of the paragraph (at most [`PRETTY_LINES`], the
/// same number of lines). Those get the breaks with the lowest cost: the
/// sum of the squares of the room that each line but the last leaves, and a
/// penalty for a last line that is shorter than two fifths of the width (a
/// short last line, often one word). The greedy breaks win a tie, and when
/// the lines hold a break that is not between words (a hyphen, a word cut
/// to fit).
#[cold]
fn pretty_breaks(ctx: &Ctx, items: &[Item], ps: usize, pe: usize, max_w: f32, indent: f32, breaks: &mut [usize]) {
    let rules = ctx.rules;
    let n = breaks.len() + 1;
    let k = n.min(PRETTY_LINES);
    if k < 2 {
        return;
    }
    // a break after a space starts a word
    let word = |i: usize| items[i - 1].flags & F_SPACE != 0 && can_break_before(rules, &items[i - 1], &items[i]);
    let first = n - k;
    let from = if first == 0 { ps } else { breaks[first - 1] };
    let greedy = &breaks[first..];
    if greedy.iter().any(|&b| !word(b)) {
        return;
    }
    let width = |a: usize, b: usize| line_width(ctx, items, a, b) + if a == ps { indent } else { 0.0 };
    // the cost of a line that runs from `a` to `b`
    let cost = |a: usize, b: usize, last: bool| -> Option<f32> {
        let w = width(a, b);
        if w > max_w + 1e-3 {
            return None;
        }
        Some(if last {
            if w < max_w * SHORT_LAST { max_w * max_w * 0.15 } else { 0.0 }
        } else {
            (max_w - w) * (max_w - w)
        })
    };
    let mut total = 0.0;
    let mut a = from;
    for (m, &b) in greedy.iter().chain(std::iter::once(&pe)).enumerate() {
        match cost(a, b, m == k - 1) {
            Some(c) => total += c,
            // (a line that does not fit the width: a long word)
            None => return,
        }
        a = b;
    }
    // the places a line can end, after the one that starts the lines
    let spots: Vec<usize> = (from + 1..pe).filter(|&i| word(i)).collect();
    // best[m][t]: the lowest cost of m + 1 lines that end before spots[t]
    let mut best: Vec<Vec<Option<(f32, usize)>>> = vec![vec![None; spots.len()]; k - 1];
    // (each break moves one word at most from where the greedy lines put it)
    let near: Vec<usize> = greedy[..k - 1].iter().map(|b| spots.iter().position(|s| s == b).unwrap_or(0)).collect();
    let allowed = |m: usize, t: usize| t + 1 >= near[m] && t <= near[m] + 1;
    for (t, &b) in spots.iter().enumerate().filter(|(t, _)| allowed(0, *t)) {
        best[0][t] = cost(from, b, false).map(|c| (c, usize::MAX));
    }
    for m in 1..k - 1 {
        for t in (0..spots.len()).filter(|&t| allowed(m, t)) {
            let mut at: Option<(f32, usize)> = None;
            for u in 0..t {
                if let (Some((c0, _)), Some(c1)) = (best[m - 1][u], cost(spots[u], spots[t], false))
                    && at.is_none_or(|(c, _)| c0 + c1 < c)
                {
                    at = Some((c0 + c1, u));
                }
            }
            best[m][t] = at;
        }
    }
    let mut found: Option<(f32, usize)> = None;
    for t in 0..spots.len() {
        if let (Some((c0, _)), Some(c1)) = (best[k - 2][t], cost(spots[t], pe, true))
            && found.is_none_or(|(c, _)| c0 + c1 < c)
        {
            found = Some((c0 + c1, t));
        }
    }
    let Some((c, mut t)) = found else { return };
    if c >= total - 1e-3 {
        return;
    }
    // (only a short last line is worth moving the lines for, and only when
    // the new last line is not short any more)
    let short = |a: usize| width(a, pe) < max_w * SHORT_LAST;
    if !short(greedy[k - 2]) || short(spots[t]) {
        return;
    }
    for m in (0..k - 1).rev() {
        breaks[first + m] = spots[t];
        if m > 0 {
            t = best[m][t].map_or(0, |b| b.1);
        }
    }
}

/// Share `free` pixels over the spaces of a line (`spaces`: the clusters
/// of all spaces, sorted) that come before `end` (the spaces at the end
/// hang and stay as they are).
fn justify(glyphs: &mut [PositionedGlyph], spaces: &[usize], end: f32, free: f32) {
    let is_space = |g: &PositionedGlyph| spaces.binary_search(&g.cluster).is_ok();
    let n = glyphs.iter().filter(|g| g.x < end && is_space(g)).count();
    if n == 0 {
        return;
    }
    let each = free / n as f32;
    let mut add = 0.0;
    for g in glyphs.iter_mut() {
        g.x += add;
        if g.x - add < end && is_space(g) {
            add += each;
        }
    }
}

/// The glyph of a digit with tabular numbers: the font's `tnum` form.
/// `None`: the font has none, and the digit stays as it is (browsers do
/// not make tabular digits a font lacks).
#[cold]
#[inline(never)]
fn tabular_digit(ctx: &Ctx, font: u32, glyph: u16) -> Option<u16> {
    ctx.fd(font).font.and_then(|f| f.gsub_single(gsub::TNUM, glyph))
}

/// The glyph of letter `ch` in the capital forms of `st.caps`: (font,
/// glyph, made small). The font's OpenType forms when it has one for the
/// letter; else, for the forms that are small capitals, the capital
/// letter, to be drawn at [`SMALL_CAPS_SCALE`] of the size (as browsers
/// make them). Kept out of the character loop: text without caps never
/// gets here.
#[cold]
#[inline(never)]
fn caps_glyph(ctx: &Ctx, st: &TextStyle, ch: char) -> (u32, u16, bool) {
    use gsub::{C2PC, C2SC, PCAP, SMCP, TITL, UNIC};
    let (lower, upper) = (ch.is_lowercase(), ch.is_uppercase());
    let (f, g) = ctx.fonts.glyph_for_list(ch, st.font, st.family);
    // the features to try for this letter, in order
    let tries: &[usize] = match st.caps {
        Caps::SmallCaps if lower => &[SMCP],
        Caps::AllSmallCaps if lower => &[SMCP],
        Caps::AllSmallCaps if upper => &[C2SC],
        Caps::PetiteCaps | Caps::AllPetiteCaps if lower => &[PCAP, SMCP],
        Caps::AllPetiteCaps if upper => &[C2PC, C2SC],
        Caps::Unicase => &[UNIC],
        Caps::TitlingCaps => &[TITL],
        _ => &[],
    };
    if let Some(font) = ctx.fd(f.0).font {
        for &k in tries {
            if let Some(n) = font.gsub_single(k, g.0) {
                return (f.0, n, false);
            }
        }
    }
    let made = !st.no_caps_synthesis && match st.caps {
        Caps::SmallCaps | Caps::PetiteCaps => lower,
        Caps::AllSmallCaps | Caps::AllPetiteCaps => lower || upper,
        // (the capital letters are made small; the small ones stay)
        Caps::Unicase => upper,
        Caps::TitlingCaps | Caps::Normal => false,
    };
    if made {
        let mut up = ch.to_uppercase();
        // (a letter whose capital is two letters, like ß, stays as it is)
        if let (Some(u), None) = (up.next(), up.next()) {
            let (uf, ug) = ctx.fonts.glyph_for_list(u, st.font, st.family);
            return (uf.0, ug.0, true);
        }
    }
    (f.0, g.0, false)
}

/// The advance of tab item `it` that starts at `x` (pixels from the start
/// of the line box): on to the next tab stop. A stop nearer than half a
/// space is passed (as CSS says). `it.advance` is the distance of the stops.
#[cold]
#[inline(never)]
fn tab_to_stop(ctx: &Ctx, it: &Item, x: f32) -> f32 {
    let step = it.advance;
    let half = (ctx.advance_px(it.font, it.glyph, ctx.style(it.style).size) * 0.5).max(step * 1e-3);
    let stop = ((x + half) / step).ceil() * step;
    if stop.is_finite() { (stop - x).max(0.0) } else { step }
}

/// The advance of item `it` at `x` on its line: its own, or for a tab the
/// way to the next tab stop.
#[inline(always)]
fn advance_at(ctx: &Ctx, it: &Item, x: f32) -> f32 {
    if it.flags & F_TAB == 0 { it.advance } else { tab_to_stop(ctx, it, x) }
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
            let (f, g) = ctx.fonts.glyph_for_list(ch, st.font, st.family);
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
    let (f, g) = if emoji { ctx.fonts.glyph_for_emoji(base_ch, st.font) } else { ctx.fonts.glyph_for_list(base_ch, st.font, st.family) };
    if color_font(f.0) != emoji {
        return; // no font shows it the other way
    }
    base.font = f.0;
    base.glyph = g.0;
    base.advance = ctx.advance_px(f.0, g.0, st.size) + st.letter_spacing;
}

/// Apply GSUB substitutions to runs of items (see the module docs).
/// `forms`: the Arabic joining form of every item (see `bidi_prepare`), or
/// empty when the text has none.
fn substitute(ctx: &Ctx, items: &mut [Item], mask: u8, forms: &[u8]) {
    let mut buf: Vec<(u16, u16)> = Vec::new();
    // other features: their glyphs are not in the coverage bitset
    let extra = !ctx.extra.is_empty();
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
                || can_break_before(ctx.rules, &items[e - 1], c)
            {
                break;
            }
            hit |= font.gsub_may_cover(c.glyph);
            cluster |= c.flags & F_CONT != 0;
            e += 1;
        }
        if !forms.is_empty() {
            join_run(ctx, font, &mut items[s..e], &forms[s..e]);
        }
        if cluster {
            substitute_run(ctx, font, &mut items[s..e], mask | gsub::FEAT_CCMP, true, &mut buf);
            items[s..e].iter_mut().for_each(|it| hide_ignorable(ctx, it));
        } else if (hit || extra) && (mask != 0 || extra) {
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

/// Give the Arabic letters of a run their joining form (`forms`: one per
/// item). This comes before the ligatures: lam-alef is made from the forms.
#[cold]
fn join_run(ctx: &Ctx, font: &Font, run: &mut [Item], forms: &[u8]) {
    let st = ctx.style(run[0].style);
    for (it, &form) in run.iter_mut().zip(forms) {
        if form != 0 {
            let g = font.gsub_form(form, it.glyph);
            if g != it.glyph {
                it.glyph = g;
                it.advance = ctx.advance_px(it.font, g, st.size) + st.letter_spacing;
            }
        }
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
    if ctx.extra.is_empty() {
        font.gsub_apply(mask, buf);
    } else {
        font.gsub_apply_extra(mask, ctx.extra.as_slice(), buf);
    }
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

/// Give the clusters that no face draws to the collection's cluster
/// fallback ([`FontCollection::set_cluster_fallback`]): a cluster with a
/// character that no face has, or an emoji cluster that no colour face
/// has, becomes one glyph of the fallback. Clusters of letters that sit
/// next to each other with no break between them (an Arabic word) become
/// one glyph, so the fallback can join them; carets still stop between
/// them, as in a ligature. Emoji and text with letter spacing go one
/// cluster at a time. Runs before the substitutions: the fallback face has
/// none, and the later items of its glyphs are continuation items
/// (`F_LIG`), which no substitution run takes.
#[cold]
#[inline(never)]
fn fallback_clusters(ctx: &Ctx, items: &mut [Item]) {
    let chars = item_chars(ctx, items);
    let n = items.len();
    // the end of the cluster that starts at `s`
    let cluster_end = |items: &[Item], s: usize| {
        let mut e = s + 1;
        while e < n && items[e].cluster == items[s].cluster && items[e].flags & (F_TERM | F_INLINE) == 0 {
            e += 1;
        }
        e
    };
    // Some(emoji): the cluster at s..e goes to the fallback
    let wanted = |items: &[Item], s: usize, e: usize, text: &mut String| -> Option<bool> {
        let base = &items[s];
        if base.flags & (F_TERM | F_INLINE | F_SPACE | F_NOSUB | F_LIG) != 0 {
            return None;
        }
        text.clear();
        text.extend(&chars[s..e]);
        let missing = items[s..e].iter().any(|it| it.glyph == 0 && it.flags & F_IGNORABLE == 0);
        let emoji = grapheme::is_emoji_cluster(text);
        let colored = || FontId(base.font).is_color() || ctx.fonts.get(FontId(base.font)).is_some_and(Font::has_color);
        (missing || (emoji && !colored())).then_some(emoji)
    };
    let mut text = String::new();
    let mut s = 0;
    while s < n {
        let mut e = cluster_end(items, s);
        let Some(emoji) = wanted(items, s, e, &mut text) else {
            s = e;
            continue;
        };
        let st = *ctx.style(items[s].style);
        // more clusters of the same word that no face has
        if !emoji && st.letter_spacing == 0.0 {
            let mut word = text.clone();
            while e < n && items[e].style == items[s].style && !can_break_before(ctx.rules, &items[e - 1], &items[e]) {
                let next = cluster_end(items, e);
                if wanted(items, e, next, &mut text) != Some(false) {
                    break;
                }
                word.push_str(&text);
                e = next;
            }
            text = word;
        }
        let Some((font, glyph)) = ctx.fonts.cluster_glyph(&text, st.font, emoji) else {
            s = e;
            continue;
        };
        // one caret place per cluster, each with an even share of the advance
        let places = 1 + items[s..e].windows(2).filter(|w| w[0].cluster != w[1].cluster).count();
        let part = ctx.advance_px(font.0, glyph.0, st.size) / places as f32;
        let (sf, sg) = ctx.space_glyph(st.font);
        let base = &mut items[s];
        base.font = font.0;
        base.glyph = glyph.0;
        base.advance = part + st.letter_spacing;
        base.flags &= !(F_MARK | F_CONT | F_IGNORABLE | F_SKIP);
        let mut cluster = base.cluster;
        for it in &mut items[s + 1..e] {
            it.font = sf.0;
            it.glyph = sg.0;
            it.advance = if it.cluster != cluster { part } else { 0.0 };
            cluster = it.cluster;
            it.flags = (it.flags & !(F_MARK | F_IGNORABLE | F_SKIP)) | F_LIG;
        }
        s = e;
    }
}

/// Pair kerning between neighbours with the same font and size. Marks and
/// paragraph terminators do not kern; a ligature kerns with its glyph (the
/// value goes on its last continuation item, just before the next glyph).
fn apply_kerning(ctx: &Ctx, items: &mut [Item]) {
    KERN.with_borrow_mut(|cache| kern_items(ctx, items, cache));
}

fn kern_items(ctx: &Ctx, items: &mut [Item], cache: &mut KernCache) {
    let mut left: Option<usize> = None;
    // the font looked up last: (its id in this layout, its number in the cache)
    let mut known = (u32::MAX, 0u32);
    for i in 0..items.len() {
        let cur = items[i];
        if cur.flags & (F_LIG | F_HYPH) != 0 {
            continue;
        }
        if cur.flags & F_MARK == 0
            && let Some(li) = left
        {
            let l = items[li];
            let fd = ctx.fd(cur.font);
            if l.font == cur.font
                && l.flags & (F_MARK | F_TERM) == 0
                && (l.flags ^ cur.flags) & F_SMALL == 0
                && fd.kerning
                && let Some(f) = fd.font
            {
                let (st, lst) = (ctx.style(cur.style), ctx.style(l.style));
                let size = st.size;
                if lst.size == size && st.kerning && lst.kerning {
                    let size = if cur.flags & F_SMALL != 0 { size * SMALL_CAPS_SCALE } else { size };
                    if known.0 != cur.font {
                        known = (cur.font, cache.font(f));
                    }
                    let k = cache.get(f, known.1, l.glyph, cur.glyph);
                    if k != 0.0 {
                        items[i - 1].kern = k * fd.inv_upem * size;
                    }
                }
            }
        }
        left = Some(i);
    }
}

#[allow(clippy::too_many_arguments)]
fn break_paragraph(ctx: &Ctx, items: &[Item], ps: usize, pe: usize, max_w: Option<f32>, pretty: bool, out: &mut TextLayout, visual: &mut Option<Visual>) {
    if let (true, Some(mw)) = (pretty, max_w) {
        // the breaks first, then the lines
        let mut breaks = Vec::new();
        find_breaks(ctx, items, ps, pe, max_w, ctx_indent(ctx, out), |_, brk| breaks.push(brk));
        if !breaks.is_empty() {
            pretty_breaks(ctx, items, ps, pe, mw, ctx_indent(ctx, out), &mut breaks);
        }
        let mut ls = ps;
        for brk in breaks {
            emit_line(ctx, items, ls, brk, pe, out, visual);
            ls = brk;
        }
        emit_line(ctx, items, ls, pe, pe, out, visual);
        return;
    }
    let mut ls = ps;
    find_breaks(ctx, items, ps, pe, max_w, ctx_indent(ctx, out), |from, brk| {
        emit_line(ctx, items, from, brk, pe, out, visual);
        ls = brk;
    });
    emit_line(ctx, items, ls, pe, pe, out, visual);
}

/// The x the first line of a paragraph starts at: the indent for the
/// first line of the text.
#[inline]
fn ctx_indent(ctx: &Ctx, out: &TextLayout) -> f32 {
    if out.lines.is_empty() { ctx.indent } else { 0.0 }
}

/// Find where the lines of the paragraph `ps..pe` break for the width
/// `max_w`: `line(start, end)` is called for every line but the last one
/// (that one runs from the end of the one before to `pe`). The first line
/// starts at `first_x`.
#[inline(always)]
fn find_breaks(ctx: &Ctx, items: &[Item], ps: usize, pe: usize, max_w: Option<f32>, first_x: f32, mut line: impl FnMut(usize, usize)) {
    let rules = ctx.rules;
    let mut ls = ps;
    let mut last_brk = 0usize;
    // (the first line of the text starts further in)
    let mut x = first_x;
    let mut i = ps;
    while i < pe {
        let it = &items[i];
        if i > ls && can_break_before(rules, &items[i - 1], it) && !(is_hyphen_point(&items[i - 1]) && max_w.is_some_and(|mw| x + hyphen_width(ctx, &items[i - 1]) > mw + 1e-3)) {
            last_brk = i;
        }
        let kern = if i > ls { items[i - 1].kern } else { 0.0 };
        let nx = x + kern + advance_at(ctx, it, x + kern);
        if let Some(mw) = max_w
            && i > ls && (it.flags & F_SPACE == 0 || (rules.break_spaces && it.flags & F_TERM == 0)) && nx > mw + 1e-3 {
                let brk = if last_brk > ls {
                    last_brk
                } else if rules.keep_words {
                    ls // the word stays whole and sticks out
                } else {
                    // Emergency break at a character (unit) boundary.
                    let mut b = i;
                    while b > ls && items[b].flags & INNER_MASK != 0 {
                        b -= 1;
                    }
                    b
                };
                if brk > ls {
                    line(ls, brk);
                    ls = brk;
                    last_brk = 0;
                    x = 0.0;
                    for j in brk..i {
                        if j > brk {
                            x += items[j - 1].kern;
                        }
                        x += advance_at(ctx, &items[j], x);
                    }
                    continue;
                }
            }
        x = nx;
        i += 1;
    }
}

/// The height of a line while its items are placed: how far it reaches
/// above and below the baseline.
struct LineBox {
    max_top: f32,
    max_bottom: f32,
    /// Tallest boxes that hang from the line top / stand on the line bottom.
    top_h: f32,
    bottom_h: f32,
    /// The tallest box in the middle of the line.
    middle_h: f32,
    /// The style of the item measured last.
    last_metrics: u32,
    /// The line is only a paragraph terminator.
    only_term: bool,
    /// Text with `line_top` is on the line: its letters are placed from
    /// the top of the line (see [`LineBox::finish`]).
    tops: bool,
    /// Text on the baseline is on the line: the strut counts.
    text: bool,
    glyph_start: usize,
    inline_start: usize,
}

impl LineBox {
    fn new(out: &TextLayout, only_term: bool) -> LineBox {
        LineBox {
            max_top: f32::NEG_INFINITY,
            max_bottom: f32::NEG_INFINITY,
            top_h: 0.0,
            bottom_h: 0.0,
            middle_h: 0.0,
            last_metrics: u32::MAX,
            only_term,
            tops: false,
            text: false,
            glyph_start: out.glyphs.len(),
            inline_start: out.inlines.len(),
        }
    }

    /// Make room for an inline box `b` (item `it`). A box on the baseline
    /// brings the height of the text it stands in with it, as CSS's strut
    /// does: a line with only such a box is as high as a line of text at
    /// least, and the part of the font below the baseline stays under the
    /// box (an icon alone in a line).
    fn inline(&mut self, ctx: &Ctx, it: &Item, b: &InlineBox) {
        let h = b.height.max(0.0);
        match b.align {
            InlineAlign::Baseline(up) => {
                self.max_top = self.max_top.max(up);
                self.max_bottom = self.max_bottom.max(h - up);
                if (it.style as usize) < ctx.spans.len() {
                    self.text(ctx, it, ctx.style(it.style));
                }
            }
            InlineAlign::Top => self.top_h = self.top_h.max(h),
            InlineAlign::Bottom => self.bottom_h = self.bottom_h.max(h),
            InlineAlign::Middle => self.middle_h = self.middle_h.max(h),
        }
    }

    /// Make room for the text of an item.
    #[inline(always)]
    fn text(&mut self, ctx: &Ctx, it: &Item, st: &TextStyle) {
        // The line box comes from the fonts the text asked for. A fallback
        // font (emoji, another script) never changes a line's height.
        if (it.flags & (F_TERM | F_LIG) == 0 || self.only_term) && self.last_metrics != it.style {
            self.last_metrics = it.style;
            let (above, below) = line_metrics(ctx, st);
            if st.line_top {
                // (it hangs from the top of the line: the line is as high as its line)
                self.tops = true;
                self.top_h = self.top_h.max(above + below);
                return;
            }
            self.max_top = self.max_top.max(above + st.rise);
            self.max_bottom = self.max_bottom.max(below - st.rise);
            self.text = true;
        }
    }

    /// The line is placed: give its glyphs and boxes their y and add it to
    /// `out`. A glyph's y is its offset from the baseline until now.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn finish(mut self, ctx: &Ctx, items: &[Item], ls: usize, le: usize, pe: usize, out: &mut TextLayout, width: f32, rtl: bool) {
        // a line with text is as high as the strut at least: the
        // paragraph's own font and line height, on the same baseline (a
        // line of small spans only, in a paragraph with a larger font)
        if self.text
            && let Some(st) = &ctx.strut
        {
            let (above, below) = line_metrics(ctx, st);
            self.max_top = self.max_top.max(above);
            self.max_bottom = self.max_bottom.max(below);
        }
        if !self.max_top.is_finite() || !self.max_bottom.is_finite() {
            self.max_top = 0.0;
            self.max_bottom = 0.0;
        }
        // a box taller than the line makes the line grow away from its edge
        self.max_bottom += (self.top_h - (self.max_top + self.max_bottom)).max(0.0);
        self.max_top += (self.bottom_h - (self.max_top + self.max_bottom)).max(0.0);
        // (and one in the middle grows it on both sides alike)
        let half = ((self.middle_h - (self.max_top + self.max_bottom)) / 2.0).max(0.0);
        (self.max_top, self.max_bottom) = (self.max_top + half, self.max_bottom + half);
        let top = out.height;
        let baseline = top + self.max_top;
        let height = (self.max_top + self.max_bottom).max(0.0);
        for g in &mut out.glyphs[self.glyph_start..] {
            g.y += baseline;
        }
        if self.tops {
            // the letters of `line_top` text: on the baseline of their own
            // line, which hangs from the top of this one (a glyph's item is
            // found by its cluster: items are in text order)
            let line = &items[ls..le];
            for g in &mut out.glyphs[self.glyph_start..] {
                let at = line.partition_point(|it| it.cluster <= g.cluster).saturating_sub(1);
                let Some(it) = line.get(at).filter(|it| it.flags & F_INLINE == 0) else { continue };
                let st = ctx.style(it.style);
                if st.line_top {
                    let (above, _) = line_metrics(ctx, st);
                    g.y += top + above - baseline;
                }
            }
        }
        for (pos, b) in out.inlines[self.inline_start..].iter_mut().zip(&ctx.inlines[self.inline_start..]) {
            pos.y = match b.align {
                InlineAlign::Baseline(up) => baseline - up,
                InlineAlign::Top => top,
                InlineAlign::Bottom => top + height - b.height.max(0.0),
                InlineAlign::Middle => top + (height - b.height.max(0.0)) / 2.0,
            };
        }
        let start = items[ls].cluster;
        let end = if le < pe { items[le].cluster } else { items[pe - 1].cluster };
        let glyph_start = self.glyph_start;
        out.lines.push(LineInfo { top, baseline, height, width, start, end, glyph_start, glyph_end: out.glyphs.len(), x: 0.0, rtl });
        out.height += height;
    }
}

/// How far the line box of text in style `st` reaches above and below its
/// baseline: the ascent and the descent with the leading (what the line
/// height adds to them) shared out. As in Blink: the ascent and the
/// descent are rounded to whole pixels (SimpleFontData), `line-height:
/// normal` is those plus the rounded line gap, and the part of the leading
/// above the text is half of it rounded down to a whole pixel
/// (`CalculateLeadingSpace`), the rest goes below. So the baseline is a
/// whole number of pixels under the top of the line box, as in Chrome.
fn line_metrics(ctx: &Ctx, st: &TextStyle) -> (f32, f32) {
    let fd = ctx.fd(st.font.0);
    let (a, d) = ((fd.asc * st.size).round(), (fd.desc * st.size).round());
    let height = if st.line_height > 0.0 { st.size * st.line_height } else { a + d + (fd.gap * st.size).round() };
    let leading = height - (a + d);
    let above = (leading * 0.5).floor();
    (a + above, d + leading - above)
}

#[inline]
fn glyph_of(ctx: &Ctx, it: &Item, st: &TextStyle, x: f32) -> PositionedGlyph {
    let mut size = if it.flags & F_SMALL == 0 { st.size } else { st.size * SMALL_CAPS_SCALE };
    if ctx.adjusted {
        size *= ctx.fd(it.font).scale;
    }
    PositionedGlyph { font: FontId(it.font), glyph: GlyphId(it.glyph), x, y: -st.rise, size, color: st.color, cluster: it.cluster }
}

fn emit_line(ctx: &Ctx, items: &[Item], ls: usize, le: usize, pe: usize, out: &mut TextLayout, visual: &mut Option<Visual>) {
    let mut lb = LineBox::new(out, le - ls == 1);
    if let Some(v) = visual.as_mut() {
        return emit_visual(ctx, items, ls, le, pe, out, v, lb);
    }
    let mut x = if out.lines.is_empty() { ctx.indent } else { 0.0 };
    let mut width = 0.0f32;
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
            lb.inline(ctx, it, b);
            continue;
        }
        let st = ctx.style(it.style);
        out.glyphs.push(glyph_of(ctx, it, st, x));
        x += advance_at(ctx, it, x);
        if it.flags & F_SPACE == 0 || (ctx.rules.end_spaces && it.flags & F_TERM == 0) {
            width = x;
        }
        lb.text(ctx, it, st);
    }
    lb.finish(ctx, items, ls, le, pe, out, width, false);
}

/// First glyph x of the caret unit at or before `offset` within the line.
pub(crate) fn caret(l: &TextLayout, offset: usize) -> (f32, f32, f32) {
    if l.lines.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let offset = offset.min(l.text_len);
    let li = l.lines.partition_point(|ln| ln.start <= offset).saturating_sub(1);
    let line = &l.lines[li];
    (caret_on(l, li, offset), line.top, line.height)
}

/// The x of the caret unit at or before `offset` on line `li` (text that
/// is all left to right).
pub(crate) fn caret_on(l: &TextLayout, li: usize, offset: usize) -> f32 {
    let line = &l.lines[li];
    let gl = l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
    if gl.is_empty() {
        return 0.0;
    }
    let k = gl.partition_point(|g| g.cluster <= offset);
    if k == 0 {
        gl[0].x
    } else {
        let c = gl[k - 1].cluster;
        let first = gl.partition_point(|g| g.cluster < c);
        gl[first.min(k - 1)].x
    }
}

pub(crate) fn hit_test(l: &TextLayout, x: f32, y: f32) -> usize {
    if l.lines.is_empty() {
        return 0;
    }
    let li = l.line_at(x, y);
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

// ---------------------------------------------------------------------------
// Right-to-left and mixed text, and marks placed by the font.
//
// Items stay in text order through shaping and line breaking. Only when a
// line is placed are its items put in visual order (UAX #9 rules L1 and L2).
// ---------------------------------------------------------------------------

/// What the bidi algorithm found for the items of a layout.
struct BidiText {
    /// The bidi class of every item, before the rules changed any.
    classes: Vec<u8>,
    /// The embedding level of every item.
    levels: Vec<u8>,
    /// The level of every paragraph (0 or 1).
    para: Vec<u8>,
    /// The Arabic joining form of every item: 0, or one of `gsub::FEAT_ISOL`,
    /// `FEAT_INIT`, `FEAT_MEDI`, `FEAT_FINA`. Empty when no letter joins.
    forms: Vec<u8>,
}

/// The character of every item. The items are in text order, one per
/// character, but: an inline box has none (it counts as U+FFFC), a line
/// break of two characters (CR LF) is one item, and the last item is the
/// end of the text. Text that is all left to right never needs this, so
/// the characters are not kept while the items are made.
fn item_chars(ctx: &Ctx, items: &[Item]) -> Vec<char> {
    let mut text = ctx.spans.iter().flat_map(|s| s.text.chars());
    let mut skip_lf = false;
    items
        .iter()
        .map(|it| {
            if it.flags & F_INLINE != 0 {
                return bidi::OBJECT;
            }
            loop {
                match text.next() {
                    Some('\n') if skip_lf => skip_lf = false,
                    Some(ch) => {
                        skip_lf = ch == '\r';
                        return ch;
                    }
                    None => return '\u{2029}',
                }
            }
        })
        .collect()
}

/// Find the levels and the joining forms of all items, and give the
/// characters that run right to left their mirrored glyph (rule L4).
#[cold]
#[inline(never)]
fn bidi_prepare(ctx: &Ctx, items: &mut [Item], para_ends: &[usize], options: &LayoutOptions) -> BidiText {
    let n = items.len();
    let chars = item_chars(ctx, items);
    let chars = &chars[..];
    let mut classes: Vec<u8> = Vec::with_capacity(n);
    let mut brackets: Vec<u32> = Vec::with_capacity(n);
    for (it, &ch) in items.iter().zip(chars) {
        let (class, bracket) = if it.flags & F_TERM != 0 {
            (bidi::B, 0)
        } else if it.flags & F_INLINE != 0 {
            (bidi::ON, 0)
        } else {
            (bidi::class(ch), bidi::bracket(ch))
        };
        classes.push(class);
        brackets.push(bracket);
    }
    let mut out = BidiText { classes, levels: Vec::with_capacity(n), para: Vec::with_capacity(para_ends.len()), forms: Vec::new() };
    let mut resolver = bidi::Bidi::new();
    let mut forced: Vec<u8> = Vec::new();
    let mut ps = 0;
    for &pe in para_ends {
        let classes = &out.classes[ps..pe];
        let para = match options.direction {
            Direction::Ltr => 0,
            Direction::Rtl => 1,
            Direction::Auto => bidi::first_strong(classes).unwrap_or(0),
        };
        if options.bidi_override {
            // as if the paragraph were wrapped in an override control
            let dir = if para == 1 { bidi::R } else { bidi::L };
            forced.clear();
            forced.extend(classes.iter().map(|&c| if matches!(c, bidi::B | bidi::BN) { c } else { dir }));
            resolver.resolve_at(&forced, &[], para);
        } else {
            resolver.resolve_at(classes, &brackets[ps..pe], para);
        }
        out.para.push(para);
        out.levels.extend_from_slice(&resolver.levels);
        ps = pe;
    }
    // a caret unit never splits: marks, ligature parts and the later
    // characters of a cluster go with the first one
    for (i, it) in items.iter().enumerate().skip(1) {
        if it.flags & INNER_MASK != 0 {
            out.levels[i] = out.levels[i - 1];
        }
    }
    // L4: a bracket that runs right to left shows its mirror image
    for i in 0..n {
        if out.levels[i] & 1 == 1
            && items[i].flags & (F_TERM | F_INLINE | INNER_MASK) == 0
            && let Some(m) = bidi::mirror(chars[i])
        {
            let st = ctx.style(items[i].style);
            let (f, g) = ctx.fonts.glyph_for_list(m, st.font, st.family);
            items[i].font = f.0;
            items[i].glyph = g.0;
            items[i].advance = ctx.advance_px(f.0, g.0, st.size) + st.letter_spacing;
        }
    }
    out.forms = joining_forms(items, chars);
    out
}

/// The joining form of every item: how an Arabic letter joins the letters
/// next to it (the joining rules of the Unicode standard, section 9.2).
/// Empty when no character of the text joins.
fn joining_forms(items: &[Item], chars: &[char]) -> Vec<u8> {
    use bidi::Joining as J;
    let mut forms: Vec<u8> = Vec::new();
    // the item before that can join the next letter
    let mut prev: Option<usize> = None;
    for (i, (it, &ch)) in items.iter().zip(chars).enumerate() {
        if it.flags & (F_TERM | F_INLINE) != 0 || (ch as u32) < 0x600 {
            prev = None;
            continue;
        }
        let jt = bidi::joining(ch);
        match jt {
            J::Transparent => continue,
            J::None => {
                prev = None;
                continue;
            }
            _ => {}
        }
        if forms.is_empty() {
            forms.resize(items.len(), 0);
        }
        let has_forms = matches!(jt, J::Dual | J::Right | J::Left);
        match prev {
            Some(p) if matches!(jt, J::Dual | J::Right | J::Causing) => {
                forms[p] = match forms[p] {
                    gsub::FEAT_ISOL => gsub::FEAT_INIT,
                    gsub::FEAT_FINA => gsub::FEAT_MEDI,
                    f => f,
                };
                forms[i] = if matches!(jt, J::Dual | J::Right) { gsub::FEAT_FINA } else { 0 };
            }
            _ => forms[i] = if has_forms { gsub::FEAT_ISOL } else { 0 },
        }
        prev = matches!(jt, J::Dual | J::Left | J::Causing).then_some(i);
    }
    forms
}

/// A mark that the font puts on another glyph.
#[derive(Clone, Copy)]
struct Attach {
    /// The item of the mark.
    item: u32,
    /// The item of the glyph the mark is placed from (never a mark).
    base: u32,
    /// From the base's origin to the mark's origin (pixels, y up).
    dx: f32,
    dy: f32,
}

/// Find where the font wants its marks (GPOS mark-to-base, mark-to-ligature
/// and mark-to-mark). An attached mark takes no room. The result is sorted
/// by item.
#[cold]
#[inline(never)]
fn attach_marks(ctx: &Ctx, items: &mut [Item]) -> Vec<Attach> {
    use crate::mark::On;
    let mut out: Vec<Attach> = Vec::new();
    for i in 1..items.len() {
        let it = items[i];
        if it.flags & (F_MARK | F_CONT) == 0 || it.flags & (F_LIG | F_IGNORABLE | F_TERM) != 0 {
            continue;
        }
        let fd = ctx.fd(it.font);
        let Some(font) = fd.font.filter(|_| fd.marks) else { continue };
        let face = FontId(it.font).face();
        let scale = fd.inv_upem * ctx.style(it.style).size;
        let mark = GlyphId(it.glyph);
        // the glyph before it (joiners and selectors are not drawn)
        let mut p = i - 1;
        while p > 0 && items[p].flags & (F_IGNORABLE | F_LIG) == F_IGNORABLE {
            p -= 1;
        }
        let mut found = None;
        // on the mark before it, when that one is placed
        if let Some(last) = out.last().filter(|a| a.item as usize == p && FontId(items[p].font).face() == face)
            && let Some((dx, dy)) = font.mark_attach(GlyphId(items[p].glyph), mark, On::Mark)
        {
            found = Some(Attach { item: i as u32, base: last.base, dx: last.dx + dx as f32 * scale, dy: last.dy + dy as f32 * scale });
        }
        if found.is_none() {
            // back over the marks to the base
            let mut b = p;
            while b > 0 && items[b].flags & (F_MARK | F_CONT) != 0 && items[b].flags & F_LIG == 0 {
                b -= 1;
            }
            // a ligature: the mark sits on the part it comes after
            let mut head = b;
            let mut part = 0;
            while head > 0 && items[head].flags & F_LIG != 0 {
                if items[head].cluster != items[head - 1].cluster {
                    part += 1;
                }
                head -= 1;
            }
            let under = items[head];
            if FontId(under.font).face() == face && under.flags & (F_TERM | F_INLINE) == 0 {
                let on = if head == b { On::Base } else { On::Ligature(part) };
                if let Some((dx, dy)) = font.mark_attach(GlyphId(under.glyph), mark, on) {
                    found = Some(Attach { item: i as u32, base: head as u32, dx: dx as f32 * scale, dy: dy as f32 * scale });
                }
            }
        }
        if let Some(a) = found {
            items[i].advance = 0.0;
            out.push(a);
        }
    }
    out
}

/// What `emit_visual` needs: the bidi result, the placed marks, and
/// buffers that are reused from line to line.
struct Visual<'a> {
    bidi: Option<&'a BidiText>,
    attached: &'a [Attach],
    /// The level of the paragraph of the line.
    para: u8,
    levels: Vec<u8>,
    runs: Vec<(usize, usize, u8)>,
    /// The pen x of every item of the line.
    pos: Vec<f32>,
    /// Marks of a right-to-left unit that wait for their base.
    waiting: Vec<(PositionedGlyph, Attach)>,
}

impl<'a> Visual<'a> {
    fn new(bidi: Option<&'a BidiText>, attached: &'a [Attach]) -> Visual<'a> {
        Visual { bidi, attached, para: 0, levels: Vec::new(), runs: Vec::new(), pos: Vec::new(), waiting: Vec::new() }
    }

    /// Where the mark of item `i` goes, when the font places it.
    #[inline]
    fn attach(&self, i: usize) -> Option<Attach> {
        if self.attached.is_empty() {
            return None;
        }
        self.attached.binary_search_by_key(&(i as u32), |a| a.item).ok().map(|k| self.attached[k])
    }
}

/// Place the items `ls..le` of a line in visual order: by direction runs
/// from left to right, a right-to-left run from its last item to its first.
///
/// The glyphs of a caret unit (one cluster) stay together, and the first
/// glyph of a unit is at the unit's left edge (`visual.rs` relies on it).
/// A ligature in a right-to-left run is therefore drawn from its last
/// character, which is its leftmost.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn emit_visual(ctx: &Ctx, items: &[Item], ls: usize, le: usize, pe: usize, out: &mut TextLayout, v: &mut Visual, mut lb: LineBox) {
    let n = le - ls;
    let rtl = v.para == 1;
    v.runs.clear();
    match v.bidi {
        Some(b) => {
            v.levels.clear();
            v.levels.extend_from_slice(&b.levels[ls..le]);
            bidi::line_levels(&b.classes[ls..le], &mut v.levels, v.para);
            let mut runs = std::mem::take(&mut v.runs);
            bidi::visual_runs(&v.levels, &mut runs);
            v.runs = runs;
        }
        None => v.runs.push((0, n, 0)),
    }
    // White space at the end of the line hangs out of it: in a
    // right-to-left paragraph to the left of x = 0 (only the terminator
    // with `pre`, where spaces take room).
    let hang: f32 = items[ls..le].iter().rev().take_while(|it| it.flags & F_SPACE != 0 && (!ctx.rules.end_spaces || it.flags & F_TERM != 0)).map(|it| it.advance).sum();
    let mut x = if rtl { -hang } else { 0.0 };
    let line = out.lines.len();
    // the boxes of the line, in text order
    let boxes = if ctx.inlines.is_empty() { 0 } else { items[ls..le].iter().filter(|it| it.flags & F_INLINE != 0).count() };
    out.inlines.resize(lb.inline_start + boxes, InlinePos { x: 0.0, y: 0.0, line });
    v.pos.clear();
    v.pos.resize(n, 0.0);

    for ri in 0..v.runs.len() {
        let (s, e, level) = v.runs[ri];
        let run_rtl = level & 1 == 1;
        let (glyph_start, run_x) = (out.glyphs.len(), x);
        // the ligature drawn last in this run: (its first item, its x)
        let mut ligature = (usize::MAX, 0.0f32);
        // the glyph the first item of a ligature gives up (see below)
        let mut swapped: Option<(u32, u16)> = None;
        for step in 0..e - s {
            let j = if run_rtl { e - 1 - step } else { s + step };
            let it = &items[ls + j];
            v.pos[j] = x;
            if it.flags & F_INLINE != 0 {
                let bi = lb.inline_start + items[ls..ls + j].iter().filter(|it| it.flags & F_INLINE != 0).count();
                out.inlines[bi].x = x;
                lb.inline(ctx, it, &ctx.inlines[bi]);
            } else {
                let st = ctx.style(it.style);
                let mut g = glyph_of(ctx, it, st, x);
                if run_rtl {
                    // A ligature's glyph is on its first item. Here that is
                    // the rightmost one, so the glyph moves to the last item.
                    let lig = it.flags & F_LIG != 0;
                    if lig && (j + 1 == e || items[ls + j + 1].flags & F_LIG == 0) {
                        let mut h = j;
                        while h > s && items[ls + h].flags & F_LIG != 0 {
                            h -= 1;
                        }
                        if items[ls + h].flags & F_LIG == 0 {
                            swapped = Some((it.font, it.glyph));
                            (g.font, g.glyph) = (FontId(items[ls + h].font), GlyphId(items[ls + h].glyph));
                            ligature = (h, x);
                        }
                    } else if !lig && let Some((font, glyph)) = swapped.take() {
                        (g.font, g.glyph) = (FontId(font), GlyphId(glyph));
                    }
                }
                match v.attach(ls + j) {
                    // the base of a right-to-left unit comes after its marks
                    Some(a) if run_rtl => v.waiting.push((g, a)),
                    Some(a) => {
                        place_mark(&mut g, &a, v.pos[(a.base as usize).saturating_sub(ls).min(n - 1)]);
                        out.glyphs.push(g);
                    }
                    None => out.glyphs.push(g),
                }
                lb.text(ctx, it, st);
            }
            x += it.advance;
            if run_rtl {
                if j > s {
                    x += items[ls + j - 1].kern;
                }
                // the unit is complete: its marks follow
                if !v.waiting.is_empty() && (j == s || items[ls + j - 1].cluster != it.cluster) {
                    for (mut g, a) in v.waiting.drain(..) {
                        let base = (a.base as usize).saturating_sub(ls).min(n - 1);
                        place_mark(&mut g, &a, if base == ligature.0 { ligature.1 } else { v.pos[base] });
                        out.glyphs.push(g);
                    }
                }
            } else if j + 1 < e {
                x += it.kern;
            }
        }
        if v.bidi.is_some() {
            let start = items[ls + s].cluster;
            let end = match ls + e {
                k if k < le => items[k].cluster,
                _ if le < pe => items[le].cluster,
                _ => usize::MAX,
            };
            out.runs.push(BidiRun { line, glyph_start, glyph_end: out.glyphs.len(), start, end, level, x: run_x, width: x - run_x });
        }
    }
    let width = x - if rtl { 0.0 } else { hang };
    lb.finish(ctx, items, ls, le, pe, out, width, rtl);
}

/// Move a mark's glyph to its place: `origin` is the x of the glyph it is
/// placed from. Its y stays an offset from the baseline.
#[inline]
fn place_mark(g: &mut PositionedGlyph, a: &Attach, origin: f32) {
    g.x = origin + a.dx;
    g.y = -a.dy;
}
