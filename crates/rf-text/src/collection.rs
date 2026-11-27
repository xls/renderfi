//! The fonts text is laid out with: fonts the app added, a fallback chain,
//! and (when turned on) the fonts installed on the system.
//!
//! System fonts cost nothing until they are needed. The index of installed
//! fonts is read the first time a character is missing from the app's fonts
//! or a family is asked for by name, and a font file is opened (as a memory
//! map) the first time one of its glyphs is used. Text that the app's fonts
//! cover never touches any of this.

use crate::system::{FontIndex, Want, weight_distance};
use crate::{Fit, Font, FontBytes, FontId, GlyphId, GlyphKind, OutlineSink};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// A face made bold or slanted by drawing (the font has no such face).
const SYNTH: u32 = FontId::BOLD | FontId::OBLIQUE;

/// The installed fonts, shared by the clones of a collection.
struct System {
    index: OnceLock<FontIndex>,
    /// One slot per face of the index. `None` inside: the file did not load.
    fonts: OnceLock<Box<[OnceLock<Option<Font>>]>>,
    /// Fallback picks so far: (character, what was wanted) -> face.
    picks: RwLock<HashMap<(char, u8), Option<u32>>>,
}

impl System {
    fn new(index: Option<FontIndex>) -> System {
        let slot = OnceLock::new();
        if let Some(index) = index {
            let _ = slot.set(index);
        }
        System { index: slot, fonts: OnceLock::new(), picks: RwLock::default() }
    }

    fn index(&self) -> &FontIndex {
        self.index.get_or_init(FontIndex::load)
    }

    fn font(&self, face: u32) -> Option<&Font> {
        let index = self.index();
        let fonts = self.fonts.get_or_init(|| (0..index.faces().len()).map(|_| OnceLock::new()).collect());
        fonts
            .get(face as usize)?
            .get_or_init(|| {
                let info = &index.faces()[face as usize];
                let bytes = FontBytes::open(&info.path).ok()?;
                Font::from_font_bytes(bytes, info.index).ok()
            })
            .as_ref()
    }

    /// The best face for `c`, remembered per character and kind of font.
    fn pick(&self, c: char, want: &Want) -> Option<u32> {
        let key = (c, want_bits(want));
        if let Some(face) = self.picks.read().ok().and_then(|p| p.get(&key).copied()) {
            return face;
        }
        let face = self.index().fallback(c, want).map(|i| i as u32);
        if let Ok(mut picks) = self.picks.write() {
            picks.insert(key, face);
        }
        face
    }
}

fn want_bits(w: &Want) -> u8 {
    (w.weight >= 600) as u8 | (w.italic as u8) << 1 | (w.monospace as u8) << 2 | (w.serif as u8) << 3 | (w.emoji as u8) << 4
}

/// Fonts by id, the fallback chain used for characters the primary font
/// lacks, and optionally the system's fonts behind both.
#[derive(Clone, Default)]
pub struct FontCollection {
    fonts: Vec<Font>,
    /// Lowercase family name of each font.
    names: Vec<String>,
    fallbacks: Vec<FontId>,
    system: Option<Arc<System>>,
    /// Answers of `styled` and `family` so far.
    memo: Arc<RwLock<Memo>>,
}

/// (base font or family key, bold, italic) -> the font to use.
#[derive(Default)]
struct Memo {
    styled: HashMap<(u32, bool, bool), FontId>,
    families: HashMap<(u32, u16, bool), FontId>,
    /// `styled_weight` so far: (font, weight, italic) -> face.
    weighted: HashMap<(u32, u16, bool), FontId>,
}

impl FontCollection {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, font: Font) -> FontId {
        self.names.push(font.family_name().unwrap_or_default().to_lowercase());
        self.fonts.push(font);
        self.forget();
        FontId(self.fonts.len() as u32 - 1)
    }
    /// The font of `id` (its drawing flags are ignored). A system font is
    /// opened on first use.
    #[inline]
    pub fn get(&self, id: FontId) -> Option<&Font> {
        if id.0 & FontId::SYSTEM != 0 {
            return self.system()?.font(id.face().0 & !FontId::SYSTEM);
        }
        self.fonts.get(id.face().0 as usize)
    }
    /// Number of fonts added with [`FontCollection::add`].
    pub fn len(&self) -> usize {
        self.fonts.len()
    }
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }
    /// Fonts tried, in order, when a span's font has no glyph for a character.
    pub fn set_fallbacks(&mut self, chain: Vec<FontId>) {
        self.fallbacks = chain;
    }
    pub fn fallbacks(&self) -> &[FontId] {
        &self.fallbacks
    }

    /// Use the fonts installed on this system: for characters the added
    /// fonts lack, and for families asked for by name
    /// ([`FontCollection::match_family`]). Cheap: nothing is read until it
    /// is needed. Without the `system-fonts` feature this does nothing:
    /// only the fonts added by the app are used.
    pub fn enable_system_fonts(&mut self) {
        if cfg!(feature = "system-fonts") && self.system.is_none() {
            self.system = Some(Arc::new(System::new(None)));
            self.forget();
        }
    }
    /// Like [`FontCollection::enable_system_fonts`] with a given index (a
    /// scan of chosen folders: tests, or fonts an app ships as files).
    pub fn set_system_fonts(&mut self, index: FontIndex) {
        if cfg!(feature = "system-fonts") {
            self.system = Some(Arc::new(System::new(Some(index))));
        }
        self.forget();
    }
    /// The system fonts, when they are on. Without the `system-fonts`
    /// feature always `None`, so the code that reads them is left out.
    #[inline]
    fn system(&self) -> Option<&Arc<System>> {
        if cfg!(feature = "system-fonts") { self.system.as_ref() } else { None }
    }

    /// For memory reports: (heap bytes, mapped bytes, fonts) of the added
    /// fonts and of the system fonts opened so far.
    pub fn memory(&self) -> (usize, usize, usize) {
        let mut out = (0, 0, 0);
        let mut add = |f: &Font| {
            let (heap, mapped) = f.memory();
            out = (out.0 + heap, out.1 + mapped, out.2 + 1);
        };
        self.fonts.iter().for_each(&mut add);
        if let Some(fonts) = self.system().and_then(|s| s.fonts.get()) {
            fonts.iter().filter_map(|f| f.get()?.as_ref()).for_each(&mut add);
        }
        out
    }

    /// True after [`FontCollection::enable_system_fonts`].
    pub fn has_system_fonts(&self) -> bool {
        self.system().is_some()
    }
    /// True when `other` is a clone of this collection (or the other way
    /// round) and neither changed since: they give the same font for
    /// every id. Cheap. A render thread uses it to keep one clone for many
    /// frames.
    pub fn same_as(&self, other: &FontCollection) -> bool {
        Arc::ptr_eq(&self.memo, &other.memo) && self.fonts.len() == other.fonts.len() && self.fallbacks == other.fallbacks
    }

    /// Drop the remembered answers (the fonts changed). Clones made before
    /// keep theirs.
    fn forget(&mut self) {
        self.memo = Arc::default();
    }

    /// The bold and/or italic face that goes with `base`: a real face of the
    /// same family (an added font, else an installed one), else `base` with
    /// the drawing flags that make it. Remembered, so cheap to call often.
    pub fn styled(&self, base: FontId, bold: bool, italic: bool) -> FontId {
        if !bold && !italic {
            return base;
        }
        let key = (base.0, bold, italic);
        if let Some(id) = self.memo.read().ok().and_then(|m| m.styled.get(&key).copied()) {
            return id;
        }
        let traits = self.traits(base);
        let weight = if bold { traits.weight.max(700) } else { traits.weight };
        let flags = if bold && traits.weight < 600 { FontId::BOLD } else { 0 } | if italic && !traits.italic { FontId::OBLIQUE } else { 0 };
        let made = base.with(flags);
        let id = match self.names.get(base.face().0 as usize).filter(|n| !n.is_empty() && base.0 & FontId::SYSTEM == 0) {
            // a real face of the family, when that needs less making up
            Some(name) => self.match_family(name, weight, italic || traits.italic).filter(|id| (id.0 & SYNTH).count_ones() < flags.count_ones()).unwrap_or(made),
            None => made,
        };
        if let Ok(mut m) = self.memo.write() {
            m.styled.insert(key, id);
        }
        id
    }

    /// The face of `base`'s family for a CSS `font-weight` (100 to 900) and
    /// style. The family's face with the nearest weight by the CSS rule
    /// ([`weight_distance`]) is used: an added font, else an installed one.
    /// When 600 or more is wanted and the nearest face is lighter than 600,
    /// the face is made bold by drawing ([`FontId::BOLD`]), as browsers do;
    /// italic likewise ([`FontId::OBLIQUE`]). Lighter weights that a family
    /// lacks are not made: the nearest face is used as it is. A variable
    /// font counts as one face with its default weight (its `wght` axis is
    /// not read). Remembered, so cheap to call often.
    pub fn styled_weight(&self, base: FontId, weight: u16, italic: bool) -> FontId {
        let key = (base.0, weight, italic);
        if let Some(id) = self.memo.read().ok().and_then(|m| m.weighted.get(&key).copied()) {
            return id;
        }
        let face = FontId(base.0 & !SYNTH);
        let traits = self.get(face).map(Font::traits).unwrap_or_default();
        // the base itself, made bold or slanted as far as it must be
        let flags = if weight >= 600 && traits.weight < 600 { FontId::BOLD } else { 0 } | if italic && !traits.italic { FontId::OBLIQUE } else { 0 };
        let made = face.with(flags);
        let named = self.names.get(face.face().0 as usize).filter(|n| !n.is_empty() && base.0 & FontId::SYSTEM == 0);
        let id = match named.and_then(|name| self.match_family(name, weight, italic)) {
            // another face of the family: when it is nearer to the wanted weight, or needs less making up
            Some(other) => {
                let other_weight = self.get(other).map_or(400, |f| f.traits().weight);
                let nearer = weight_distance(other_weight, weight) < weight_distance(traits.weight, weight);
                let less_made = (other.0 & SYNTH).count_ones() < flags.count_ones();
                if nearer || less_made { other } else { made }
            }
            None => made,
        };
        if let Ok(mut m) = self.memo.write() {
            m.weighted.insert(key, id);
        }
        id
    }

    /// [`FontCollection::match_css`] for a CSS `font-weight` (100 to 900).
    pub fn match_css_weight(&self, list: &str, weight: u16, italic: bool, sans: FontId, mono: FontId) -> FontId {
        for name in list.split(',') {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            match name.to_ascii_lowercase().as_str() {
                "" => {}
                "sans" | "sans-serif" | "system-ui" | "ui-sans-serif" => return self.styled_weight(sans, weight, italic),
                "mono" | "monospace" | "ui-monospace" => return self.styled_weight(mono, weight, italic),
                _ => {
                    if let Some(id) = self.match_family(name, weight, italic) {
                        return id;
                    }
                }
            }
        }
        self.styled_weight(sans, weight, italic)
    }

    /// The font for a CSS `font-family` list (`"Noto Sans", sans-serif`),
    /// bold and/or italic. The first family that exists wins: an added
    /// font, an installed family or a CSS generic family. `sans` and `mono`
    /// are the app's own fonts for the generic names `sans-serif` and
    /// `monospace` (also `sans`, `mono`, `system-ui`, `ui-sans-serif`,
    /// `ui-monospace`); nothing found: `sans`.
    pub fn match_css(&self, list: &str, bold: bool, italic: bool, sans: FontId, mono: FontId) -> FontId {
        let weight = if bold { 700 } else { 400 };
        for name in list.split(',') {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            match name.to_ascii_lowercase().as_str() {
                "" => {}
                "sans" | "sans-serif" | "system-ui" | "ui-sans-serif" => return self.styled(sans, bold, italic),
                "mono" | "monospace" | "ui-monospace" => return self.styled(mono, bold, italic),
                _ => {
                    if let Some(id) = self.match_family(name, weight, italic) {
                        return id;
                    }
                }
            }
        }
        self.styled(sans, bold, italic)
    }

    /// [`FontCollection::match_css`] for a CSS weight (400 is not bold, 700
    /// is bold, other weights go through
    /// [`FontCollection::match_css_weight`]), remembered under `key` (a
    /// number the caller picks for the list, like the id of an interned string).
    pub fn family(&self, key: u32, weight: u16, italic: bool, list: impl FnOnce() -> Option<(String, FontId, FontId)>) -> Option<FontId> {
        let k = (key, weight, italic);
        if let Some(id) = self.memo.read().ok().and_then(|m| m.families.get(&k).copied()) {
            return Some(id);
        }
        let (list, sans, mono) = list()?;
        let id = match weight {
            400 | 700 => self.match_css(&list, weight == 700, italic, sans, mono),
            _ => self.match_css_weight(&list, weight, italic, sans, mono),
        };
        if let Ok(mut m) = self.memo.write() {
            m.families.insert(k, id);
        }
        Some(id)
    }

    /// The index of installed fonts, when system fonts are on. The first
    /// call reads it (from its cache file when that is up to date).
    pub fn system_index(&self) -> Option<&FontIndex> {
        self.system().map(|s| s.index())
    }

    /// The outline of a glyph as `id` asks for it: fitted to the pixel grid
    /// (see [`Fit`]; `Fit::default()` for the plain outline), and bolder or
    /// slanted when `id` has [`FontId::BOLD`] or [`FontId::OBLIQUE`].
    pub fn outline(&self, id: FontId, glyph: GlyphId, fit: &Fit, sink: &mut dyn OutlineSink) -> bool {
        let Some(font) = self.get(id) else { return false };
        if id.0 & SYNTH == 0 {
            return font.outline_fitted(glyph, fit, sink);
        }
        font.outline_styled(glyph, fit, id.synth_bold(), id.synth_oblique(), sink)
    }

    /// What kind of face `id` stands for: the font's own weight and style,
    /// made bold or italic by the drawing flags of `id`.
    pub fn traits(&self, id: FontId) -> Want {
        let mut want = self.get(id).map(Font::traits).unwrap_or_default();
        if id.synth_bold() {
            want.weight = want.weight.max(700);
        }
        want.italic |= id.synth_oblique();
        want
    }

    /// `id` with [`FontId::COLOR`] when `glyph` is a colour glyph.
    #[inline]
    fn tagged(font: &Font, id: FontId, glyph: GlyphId) -> FontId {
        if font.has_color() && font.glyph_kind(glyph) != GlyphKind::Outline { FontId(id.face().0 | FontId::COLOR) } else { id }
    }

    /// The system face `face` as an id for text that wants `want`: bold and
    /// oblique are made by drawing when the face is not.
    fn system_id(&self, face: u32, want: &Want) -> FontId {
        let mut id = FontId(FontId::SYSTEM | face);
        if let Some(info) = self.system_index().and_then(|i| i.faces().get(face as usize))
            && !info.color
        {
            if want.weight >= 600 && info.weight < 600 {
                id.0 |= FontId::BOLD;
            }
            if want.italic && !info.italic {
                id.0 |= FontId::OBLIQUE;
            }
        }
        id
    }

    /// The glyph of `ch` in the best system font for text that wants `want`.
    fn system_glyph(&self, ch: char, want: &Want) -> Option<(FontId, GlyphId)> {
        let system = self.system()?;
        let face = system.pick(ch, want)?;
        let font = system.font(face)?;
        let glyph = font.glyph_id(ch)?;
        Some((Self::tagged(font, self.system_id(face, want), glyph), glyph))
    }

    /// Glyph for `ch`: `preferred` first, then the fallback chain, then the
    /// best system font (when they are on), else the notdef glyph (0) of
    /// `preferred`. The id that comes back says how to draw the glyph (see
    /// [`FontId`]).
    pub fn glyph_for(&self, ch: char, preferred: FontId) -> (FontId, GlyphId) {
        if let Some(font) = self.get(preferred)
            && let Some(g) = font.glyph_id(ch)
        {
            return (Self::tagged(font, preferred, g), g);
        }
        for &id in &self.fallbacks {
            if id == preferred.face() {
                continue;
            }
            if let Some(font) = self.get(id)
                && let Some(g) = font.glyph_id(ch)
            {
                return (Self::tagged(font, id.with(preferred.0 & SYNTH), g), g);
            }
        }
        if self.system().is_some()
            && let Some(found) = self.system_glyph(ch, &self.traits(preferred))
        {
            return found;
        }
        (preferred, GlyphId(0))
    }

    /// Glyph for a character that should show as emoji: from a colour font
    /// (`preferred`, the chain, then the system's emoji font), else what
    /// [`FontCollection::glyph_for`] gives. A colour glyph is taken first;
    /// a plain glyph of a colour font is next (the digit of a keycap, which
    /// the font then joins with the keycap mark).
    pub fn glyph_for_emoji(&self, ch: char, preferred: FontId) -> (FontId, GlyphId) {
        let own = |id: FontId, plain: bool| {
            let font = self.get(id).filter(|f| f.has_color())?;
            let g = font.glyph_id(ch)?;
            let id = Self::tagged(font, id.face(), g);
            (plain || id.is_color()).then_some((id, g))
        };
        let chain = |plain: bool| own(preferred, plain).or_else(|| self.fallbacks.iter().find_map(|&id| own(id, plain)));
        if let Some(found) = chain(false) {
            return found;
        }
        if self.system().is_some()
            && let Some(found) = self.system_glyph(ch, &Want { emoji: true, ..self.traits(preferred) })
            && self.get(found.0).is_some_and(Font::has_color)
        {
            return found;
        }
        chain(true).unwrap_or_else(|| self.glyph_for(ch, preferred))
    }

    /// The font for a family name, for a weight (400 regular, 700 bold) and
    /// style: an added font of that family, else an installed one (when
    /// system fonts are on). The name is a family ("Noto Sans", any case) or
    /// a CSS generic family ("serif", "monospace", "emoji", ...; system
    /// fonts only). A face the family lacks is made by drawing: the id then
    /// has [`FontId::BOLD`] or [`FontId::OBLIQUE`].
    pub fn match_family(&self, family: &str, weight: u16, italic: bool) -> Option<FontId> {
        let want = Want { weight, italic, ..Want::default() };
        let name = family.to_lowercase();
        // an added font: the wanted slant first, then the nearest weight by the CSS rule
        let own = (0..self.fonts.len()).filter(|&i| self.names[i] == name).min_by_key(|&i| {
            let t = self.fonts[i].traits();
            (t.italic != italic, weight_distance(t.weight, weight))
        });
        let own = own.map(|i| {
            let t = self.fonts[i].traits();
            let mut id = FontId(i as u32);
            if weight >= 600 && t.weight < 600 {
                id.0 |= FontId::BOLD;
            }
            if italic && !t.italic {
                id.0 |= FontId::OBLIQUE;
            }
            id
        });
        if let Some(id) = own
            && id.0 & SYNTH == 0
        {
            return Some(id);
        }
        // an installed face of the family; a real face beats a made one
        let installed = self.system_index().and_then(|index| {
            let m = index.match_family(&name, &want).or_else(|| if own.is_none() { index.match_generic(&name, &want) } else { None })?;
            let mut id = FontId(FontId::SYSTEM | m.face as u32);
            if m.synth_bold {
                id.0 |= FontId::BOLD;
            }
            if m.synth_oblique {
                id.0 |= FontId::OBLIQUE;
            }
            Some(id)
        });
        match (own, installed) {
            (Some(own), Some(sys)) => Some(if (sys.0 & SYNTH).count_ones() < (own.0 & SYNTH).count_ones() { sys } else { own }),
            (own, sys) => own.or(sys),
        }
    }
}
