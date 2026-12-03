//! The fonts text is laid out with: fonts the app added, a fallback chain,
//! and (when turned on) the fonts installed on the system.
//!
//! System fonts cost nothing until they are needed. The index of installed
//! fonts is read the first time a character is missing from the app's fonts
//! or a family is asked for by name, and a font file is opened (as a memory
//! map) the first time one of its glyphs is used. Text that the app's fonts
//! cover never touches any of this.

use crate::system::{FontIndex, Want, weight_distance};
use crate::{FamilyList, Fit, Font, FontBytes, FontId, GlyphId, GlyphKind, OutlineSink};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// A face made bolder, lighter or slanted by drawing (the font has no such face).
const SYNTH: u32 = FontId::BOLD | FontId::OBLIQUE | FontId::WEIGHT;

/// How much of `id` is made by drawing: (slanted, how far the weight is
/// from the face's own). Less is better.
fn made(id: FontId) -> (bool, u32) {
    (id.synth_oblique(), id.synth_weight().unsigned_abs())
}

/// A `font-weight` rounded to [`crate::WEIGHT_STEP`] (1 to 1000): the
/// weights that are made by drawing come in these steps, so an animated
/// weight finds few different faces.
pub fn quantize_weight(weight: u16) -> u16 {
    let step = crate::WEIGHT_STEP as u16;
    ((weight.saturating_add(step / 2) / step) * step).clamp(1, 1000)
}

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
    /// What the app said about each font when it added it as a face of a
    /// family (`@font-face`); `None`: read from the font.
    faces: Vec<Option<Arc<FaceDesc>>>,
    /// Variable font instances, shared by the clones.
    instances: Arc<Instances>,
    fallbacks: Vec<FontId>,
    system: Option<Arc<System>>,
    /// Answers of `styled` and `family` so far.
    memo: Arc<RwLock<Memo>>,
    /// The face of [`FontCollection::set_cluster_fallback`].
    pub(crate) cluster_fallback: Option<FontId>,
}

/// (base font or family key, bold, italic) -> the font to use.
#[derive(Default)]
struct Memo {
    styled: HashMap<(u32, bool, bool), FontId>,
    families: HashMap<(u32, u16, bool), FontId>,
    /// `styled_weight` so far: (font, weight, italic) -> face.
    weighted: HashMap<(u32, u16, bool), FontId>,
    /// `weight_partner` so far.
    partners: HashMap<u32, Option<(FontId, f32)>>,
    /// `char_of` so far: per face, the character of each glyph (0: none).
    chars: HashMap<u32, Arc<[u32]>>,
    /// `stretched` so far: (font, width bits) -> face.
    stretched: HashMap<(u32, u32), FontId>,
    /// The fonts of the families after the one `family` found, per list:
    /// (key, weight, italic) -> fonts.
    chains: HashMap<(u32, u16, bool), Arc<[FontId]>>,
}

/// What `@font-face` says about a face ([`FontCollection::add_face`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceDesc {
    /// `font-weight`: the weights the face is for (one weight: both the same).
    pub weight: (u16, u16),
    /// `font-style`: italic or oblique.
    pub italic: bool,
    /// `unicode-range`: the characters the face is used for (inclusive
    /// ranges); empty: all it has.
    pub ranges: Vec<(u32, u32)>,
    /// `font-variation-settings` of the face: axis values always applied.
    pub settings: Vec<([u8; 4], f32)>,
    /// `font-stretch` (or `font-width`): the widths the face is for, as
    /// percentages (100 is normal). `None`: read from the font (its `wdth`
    /// axis, else its width class).
    pub stretch: Option<(f32, f32)>,
    /// `size-adjust` and the metric overrides ([`crate::FaceAdjust`]).
    pub adjust: crate::FaceAdjust,
}

impl Default for FaceDesc {
    fn default() -> Self {
        FaceDesc { weight: (400, 400), italic: false, ranges: Vec::new(), settings: Vec::new(), stretch: None, adjust: crate::FaceAdjust::NONE }
    }
}

/// CSS font matching by width: how far a face for the widths `lo..=hi`
/// (percentages) is from the width `want` (lower is better). For a width
/// of 100 or less the narrower faces come first, nearest first, then the
/// wider ones; for a wider width the other way round.
pub fn width_distance(lo: f32, hi: f32, want: f32) -> u32 {
    let d = |v: f32| (v * 10.0).round() as u32;
    if (lo..=hi).contains(&want) {
        0
    } else if want <= 100.0 {
        if hi < want { d(want - hi) } else { 100_000 + d(lo - want) }
    } else if lo > want {
        d(lo - want)
    } else {
        100_000 + d(want - hi)
    }
}

impl FaceDesc {
    fn covers(&self, ch: char) -> bool {
        self.ranges.is_empty() || self.ranges.iter().any(|&(a, b)| (a..=b).contains(&(ch as u32)))
    }
}

/// Most variable font instances one collection keeps.
const MAX_INSTANCES: usize = 4096;

/// How many steps an axis of a variable font has, from its smallest to
/// its largest value (see [`snap_axis`]).
const AXIS_STEPS: f32 = 160.0;

/// `value` of the axis `tag` of `font`, rounded to one of [`AXIS_STEPS`]
/// steps of the axis (`wght` 100 to 900: steps of 5). An animated axis
/// (`font-variation-settings` in a transition) takes a new value in every
/// frame: without the steps each frame made a new instance, shaped and
/// drew its glyphs again, and after [`MAX_INSTANCES`] the font showed no
/// axis values at all. A step is far below a pixel.
fn snap_axis(font: &Font, tag: [u8; 4], value: f32) -> f32 {
    let Some(a) = font.axes().iter().find(|a| a.tag == tag) else { return value };
    let step = (a.max - a.min) / AXIS_STEPS;
    if step.is_nan() || step <= 0.0 {
        return value;
    }
    let v = value.clamp(a.min, a.max);
    // (the default stays exact: the font's own outlines)
    if v == a.default { v } else { a.min + ((v - a.min) / step).round() * step }
}

/// A real face of a family and the weights it is for (lowest, highest).
type WeightFace = (FontId, i32, i32);

/// Where an instance came from: the font and its axis settings.
type Origin = (FontId, Vec<([u8; 4], f32)>);

/// (font, settings as bits) -> slot; and per slot, where it came from.
type Known = (HashMap<(u32, Vec<(u32, u32)>), u32>, Vec<Origin>);

/// Variable font instances: made once, never moved (ids point at them).
#[derive(Default)]
struct Instances {
    /// (made on first use)
    slots: OnceLock<Box<[OnceLock<Font>]>>,
    known: std::sync::Mutex<Known>,
}

impl Instances {
    fn font(&self, slot: u32) -> Option<&Font> {
        self.slots.get()?.get(slot as usize)?.get()
    }

    /// The font and the settings of an instance id.
    fn origin(&self, id: FontId) -> Option<Origin> {
        if id.0 & FontId::INSTANCE == 0 {
            return None;
        }
        let known = self.known.lock().ok()?;
        known.1.get((id.0 & !FontId::INSTANCE) as usize).cloned()
    }

    /// The slot of `root` with `settings`, made with `make` the first time.
    /// `None`: no room left (the font is used without the settings).
    fn get(&self, root: FontId, settings: &[([u8; 4], f32)], make: impl FnOnce() -> Font) -> Option<u32> {
        let key = (root.0, settings.iter().map(|s| (u32::from_be_bytes(s.0), s.1.to_bits())).collect());
        let mut known = self.known.lock().ok()?;
        if let Some(&slot) = known.0.get(&key) {
            return Some(slot);
        }
        let slot = known.1.len();
        if slot >= MAX_INSTANCES {
            return None;
        }
        let slots = self.slots.get_or_init(|| (0..MAX_INSTANCES).map(|_| OnceLock::new()).collect());
        let _ = slots[slot].set(make());
        known.0.insert(key, slot as u32);
        known.1.push((root, settings.to_vec()));
        Some(slot as u32)
    }
}

impl FontCollection {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, font: Font) -> FontId {
        self.names.push(font.family_name().unwrap_or_default().to_lowercase());
        self.fonts.push(font);
        self.faces.push(None);
        self.forget();
        FontId(self.fonts.len() as u32 - 1)
    }

    /// Add a font as a face of `family` (CSS `@font-face`): the family
    /// name, weights, style and characters come from `desc`, not from the
    /// font. A variable font with a `wght` axis takes every weight of
    /// `desc.weight`.
    pub fn add_face(&mut self, font: Font, family: &str, desc: FaceDesc) -> FontId {
        let font = if desc.adjust == crate::FaceAdjust::NONE { font } else { font.adjusted(desc.adjust) };
        let id = self.add(font);
        self.names[id.0 as usize] = family.to_lowercase();
        self.faces[id.0 as usize] = Some(Arc::new(desc));
        id
    }

    /// Put `font` in the place of the added font `id`, with no family name
    /// (a provider face that is taken out).
    pub(crate) fn replace_face(&mut self, id: FontId, font: Font) {
        let i = id.face().0 as usize;
        if id.0 & (FontId::SYSTEM | FontId::INSTANCE) == 0 && i < self.fonts.len() {
            self.fonts[i] = font;
            self.names[i].clear();
            self.faces[i] = None;
            self.forget();
        }
    }

    /// `base` at a place of its design space ([`Font::with_variations`]),
    /// as an id of its own. The same settings give the same id. A font
    /// without axes, or settings that are all the default, give `base`.
    /// The drawing flags of `base` stay.
    pub fn instance(&self, base: FontId, settings: &[([u8; 4], f32)]) -> FontId {
        let Some(font) = self.get(base) else { return base };
        if font.axes().is_empty() || settings.is_empty() {
            return base;
        }
        let is_default = |s: &([u8; 4], f32)| font.axes().iter().find(|a| a.tag == s.0).is_none_or(|a| a.default == s.1.clamp(a.min, a.max.max(a.min)));
        if base.0 & FontId::INSTANCE == 0 && settings.iter().all(is_default) {
            return base;
        }
        // (an instance of an instance is one of the font it came from)
        let (root, mut all) = match self.instances.origin(base.face()) {
            Some((root, own)) => (root, own),
            None => (base.face(), Vec::new()),
        };
        for s in settings {
            all.retain(|o: &([u8; 4], f32)| o.0 != s.0);
            all.push((s.0, snap_axis(font, s.0, s.1)));
        }
        rf_util::sort::sort_by_key(&mut all, |s| s.0);
        let flags = base.0 & FontId::STYLE;
        let Some(root_font) = self.get(root) else { return base };
        let id = self.instances.get(root, &all, || root_font.with_variations(&all));
        FontId(id.map_or(root.0, |slot| FontId::INSTANCE | slot) | flags)
    }
    /// The font of `id` (its drawing flags are ignored). A system font is
    /// opened on first use.
    #[inline]
    pub fn get(&self, id: FontId) -> Option<&Font> {
        if id.0 & FontId::INSTANCE != 0 {
            return self.instances.font(id.face().0 & !FontId::INSTANCE);
        }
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
        if self.get(base).is_some_and(|f| f.has_axis(*b"wght")) {
            return self.styled_weight(base, if bold { 700 } else { self.traits(base).weight }, italic);
        }
        let traits = self.traits(base);
        let weight = if bold { traits.weight.max(700) } else { traits.weight };
        // (bold: 300 heavier than the face)
        let heavier = if bold && traits.weight < 600 { 300 } else { 0 };
        let own = base.with_synth_weight(base.synth_weight() + heavier).with(if italic && !traits.italic { FontId::OBLIQUE } else { 0 });
        let id = match self.names.get(base.face().0 as usize).filter(|n| !n.is_empty() && base.0 & FontId::SYSTEM == 0) {
            // a real face of the family, when that needs less making up
            Some(name) => self.match_family(name, weight, italic || traits.italic).filter(|id| made(*id) < made(own)).unwrap_or(own),
            None => own,
        };
        let id = self.rebase(id, weight);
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
        let weight = quantize_weight(weight);
        let key = (base.0, weight, italic);
        if let Some(id) = self.memo.read().ok().and_then(|m| m.weighted.get(&key).copied()) {
            return id;
        }
        let face = FontId(base.0 & !SYNTH);
        // a variable font with a weight axis makes every weight itself
        if let Some(font) = self.get(face)
            && font.has_axis(*b"wght")
        {
            let slant = font.has_axis(*b"ital") || font.has_axis(*b"slnt");
            let id = self.vary(face, weight, italic).with(if italic && !slant && !font.traits().italic { FontId::OBLIQUE } else { 0 });
            if let Ok(mut m) = self.memo.write() {
                m.weighted.insert(key, id);
            }
            return id;
        }
        let traits = self.get(face).map(Font::traits).unwrap_or_default();
        // the base itself, drawn at the weight and slanted as far as it must be
        let own = face.with_synth_weight(weight as i32 - traits.weight as i32).with(if italic && !traits.italic { FontId::OBLIQUE } else { 0 });
        let named = self.names.get(face.face().0 as usize).filter(|n| !n.is_empty() && base.0 & FontId::SYSTEM == 0);
        let id = match named.and_then(|name| self.match_family(name, weight, italic)) {
            // another face of the family: when it is nearer to the wanted weight, or needs less making up
            Some(other) => {
                let other_weight = self.get(other).map_or(400, |f| f.traits().weight);
                let nearer = weight_distance(other_weight, weight) < weight_distance(traits.weight, weight);
                if nearer || made(other) < made(own) { other } else { own }
            }
            None => own,
        };
        let id = self.rebase(id, weight);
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
        let weight = quantize_weight(weight);
        let k = (key, weight, italic);
        if let Some(id) = self.memo.read().ok().and_then(|m| m.families.get(&k).copied()) {
            return Some(id);
        }
        let (list, sans, mono) = list()?;
        // each family of the list that exists, in order: the first is the
        // font; the others are looked in for the characters it lacks
        let generic = |name: &str| match name {
            "sans" | "sans-serif" | "system-ui" | "ui-sans-serif" => Some(sans),
            "mono" | "monospace" | "ui-monospace" => Some(mono),
            _ => None,
        };
        let mut found: Vec<FontId> = Vec::new();
        for name in list.split(',') {
            let name = name.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if name.is_empty() {
                continue;
            }
            let id = match generic(&name.to_ascii_lowercase()) {
                Some(base) if matches!(weight, 400 | 700) => Some(self.styled(base, weight == 700, italic)),
                Some(base) => Some(self.styled_weight(base, weight, italic)),
                None => self.match_family(name, weight, italic),
            };
            if let Some(id) = id.filter(|id| !found.contains(id)) {
                found.push(id);
            }
        }
        let id = match found.first() {
            Some(&id) => id,
            None if matches!(weight, 400 | 700) => self.styled(sans, weight == 700, italic),
            None => self.styled_weight(sans, weight, italic),
        };
        if let Ok(mut m) = self.memo.write() {
            m.families.insert(k, id);
            if found.len() > 1 {
                m.chains.insert(k, found[1..].into());
            }
        }
        Some(id)
    }

    /// The fonts of the families after the first in `list` (see
    /// [`FontCollection::family`]), once `family` was asked for it.
    fn chain(&self, list: FamilyList) -> Option<Arc<[FontId]>> {
        if list.key == 0 {
            return None;
        }
        let k = (list.key, quantize_weight(list.weight), list.italic);
        self.memo.read().ok()?.chains.get(&k).cloned()
    }

    /// Glyph for `ch` in text of family list `list` (whose first family
    /// is `preferred`): `preferred` first, then the other families of the
    /// list in order (each only for the characters its `unicode-range`
    /// covers), then what [`FontCollection::glyph_for`] tries after
    /// `preferred`. As CSS does: a character the first family lacks comes
    /// from the next family that has it.
    pub fn glyph_for_list(&self, ch: char, preferred: FontId, list: FamilyList) -> (FontId, GlyphId) {
        let Some(chain) = self.chain(list) else { return self.glyph_for(ch, preferred) };
        let first = self.face_for(ch, preferred);
        if let Some(font) = self.get(first)
            && let Some(g) = font.glyph_id(ch)
        {
            return (Self::tagged(font, first, g), g);
        }
        for &id in chain.iter() {
            let id = self.face_for(ch, id);
            if !self.covers(id, ch) {
                continue;
            }
            if let Some(font) = self.get(id)
                && let Some(g) = font.glyph_id(ch)
            {
                return (Self::tagged(font, id, g), g);
            }
        }
        self.glyph_for(ch, preferred)
    }

    /// Does the `unicode-range` of the face of `id` (if it has one) hold `ch`?
    fn covers(&self, id: FontId, ch: char) -> bool {
        let root = self.instances.origin(id.face()).map_or(id.face(), |o| o.0);
        if root.0 & FontId::SYSTEM != 0 {
            return true;
        }
        self.faces.get(root.0 as usize).and_then(|d| d.as_ref()).is_none_or(|d| d.covers(ch))
    }

    /// The index of installed fonts, when system fonts are on. The first
    /// call reads it (from its cache file when that is up to date).
    pub fn system_index(&self) -> Option<&FontIndex> {
        self.system().map(|s| s.index())
    }

    /// The outline of a glyph as `id` asks for it: fitted to the pixel grid
    /// (see [`Fit`]; `Fit::default()` for the plain outline), and bolder or
    /// slanted when `id` has [`FontId::BOLD`] or [`FontId::OBLIQUE`].
    ///
    /// A weight between two real faces of the family is a blend of both
    /// ([`Font::outline_between`], with the face of
    /// [`FontCollection::weight_partner`]): the shape changes evenly from
    /// one face to the next and has no jump where the nearest face
    /// changes. A weight past the lightest or the heaviest face is made
    /// from that face with wider or thinner strokes
    /// ([`Font::outline_styled`]).
    pub fn outline(&self, id: FontId, glyph: GlyphId, fit: &Fit, sink: &mut dyn OutlineSink) -> bool {
        let Some(font) = self.get(id) else { return false };
        if id.0 & SYNTH == 0 {
            return font.outline_fitted(glyph, fit, sink);
        }
        if id.synth_weight() != 0
            && let Some((partner, t)) = self.weight_partner(id)
            && let Some(other) = self.get(partner)
            && let Some(theirs) = self.same_glyph(id, font, other, glyph)
            && font.outline_between(glyph, other, theirs, t, fit, id.synth_oblique(), sink)
        {
            return true;
        }
        font.outline_styled(glyph, fit, id.synth_weight(), id.synth_oblique(), sink)
    }

    /// The glyph of `other` that draws what `glyph` of `font` (the face
    /// of `id`) draws: the glyph of the same character; for a glyph with
    /// no character (a ligature, another form), the same number when both
    /// fonts have as many glyphs.
    fn same_glyph(&self, id: FontId, font: &Font, other: &Font, glyph: GlyphId) -> Option<GlyphId> {
        match self.char_of(id, font, glyph) {
            Some(ch) => other.glyph_id(ch),
            None => (font.glyph_count() == other.glyph_count()).then_some(glyph),
        }
    }

    /// The character that `glyph` of `font` (the face of `id`) stands
    /// for: the lowest one of the Basic Multilingual Plane. The table of a
    /// font is made at the first call and kept.
    fn char_of(&self, id: FontId, font: &Font, glyph: GlyphId) -> Option<char> {
        let key = id.face().0;
        let known = self.memo.read().ok().and_then(|m| m.chars.get(&key).cloned());
        let table = match known {
            Some(t) => t,
            None => {
                let mut t = vec![0u32; font.glyph_count() as usize];
                for c in (1..=0xFFFFu32).rev() {
                    if let Some(g) = char::from_u32(c).and_then(|ch| font.glyph_id(ch))
                        && let Some(slot) = t.get_mut(g.0 as usize)
                    {
                        *slot = c;
                    }
                }
                let t: Arc<[u32]> = t.into();
                if let Ok(mut m) = self.memo.write() {
                    m.chars.insert(key, t.clone());
                }
                t
            }
        };
        table.get(glyph.0 as usize).copied().filter(|&c| c != 0).and_then(char::from_u32)
    }

    /// For a face drawn at another weight ([`FontId::synth_weight`]): the
    /// real face of its family on the way to that weight (the bold face
    /// for a regular face drawn heavier), and how far the weight is
    /// towards it (0 to 1). Layout mixes the advances of both faces by
    /// that much and [`FontCollection::outline`] blends their outlines,
    /// so the width of a line and the shapes change evenly and have no
    /// jump where the nearest face changes. The face is an added font of
    /// the family or an installed one (the same slant and width), the
    /// nearest in weight on that side. `None`: no such face (a font
    /// without family, an instance of a variable font, or no face on that
    /// side). Remembered, so cheap to call often.
    pub fn weight_partner(&self, id: FontId) -> Option<(FontId, f32)> {
        let delta = id.synth_weight();
        if delta == 0 || id.0 & FontId::INSTANCE != 0 {
            return None;
        }
        if let Some(p) = self.memo.read().ok().and_then(|m| m.partners.get(&id.0).copied()) {
            return p;
        }
        let found = self.find_partner(id.face(), delta);
        if let Ok(mut m) = self.memo.write() {
            m.partners.insert(id.0, found);
        }
        found
    }

    /// The real faces of the family of `face`, with its slant and width:
    /// the added fonts of the family (no variable ones), then the
    /// installed faces (no colour ones), each with the weights it is for
    /// (lowest, highest). Also the weights of `face` itself. `None`: the
    /// face has no family.
    fn weight_faces(&self, face: FontId) -> Option<(Vec<WeightFace>, (i32, i32))> {
        let system = face.0 & FontId::SYSTEM != 0;
        let (family, italic, width, own) = if system {
            let info = self.system_index()?.faces().get((face.0 & !FontId::SYSTEM) as usize)?;
            (info.family.to_lowercase(), info.italic, info.width, (info.weight as i32, info.weight as i32))
        } else {
            let i = face.0 as usize;
            let name = self.names.get(i).filter(|n| !n.is_empty())?;
            let (italic, lo, hi) = self.face_style(i);
            // (the usual width: the added fonts say nothing else)
            (name.clone(), italic, 5, (lo as i32, hi as i32))
        };
        let mut out = Vec::new();
        for k in 0..self.fonts.len() {
            if self.names[k] == family && !self.fonts[k].has_axis(*b"wght") {
                let (it, lo, hi) = self.face_style(k);
                if it == italic {
                    out.push((FontId(k as u32), lo as i32, hi as i32));
                }
            }
        }
        if let Some(index) = self.system_index() {
            for &f in index.family_faces(&family) {
                let info = &index.faces()[f as usize];
                if info.italic == italic && info.width == width && !info.color {
                    out.push((FontId(FontId::SYSTEM | f), info.weight as i32, info.weight as i32));
                }
            }
        }
        Some((out, own))
    }

    /// `weight_partner` for `face` drawn `delta` heavier.
    fn find_partner(&self, face: FontId, delta: i32) -> Option<(FontId, f32)> {
        let (faces, (lo, hi)) = self.weight_faces(face)?;
        // the weight of the face on the side of `delta`
        let own = if delta > 0 { hi } else { lo };
        // the nearest real face on that side; an added font before an
        // installed one of the same weight
        let mut best: Option<(FontId, i32)> = None;
        for (k, klo, khi) in faces {
            let w = if delta > 0 { klo } else { khi };
            if k != face && (w - own) * delta.signum() > 0 && best.is_none_or(|(_, b)| (w - own).abs() < (b - own).abs()) {
                best = Some((k, w));
            }
        }
        let (k, w) = best?;
        // (an installed variable font draws every weight itself: nothing to blend with)
        if k.0 & FontId::SYSTEM != 0 && self.get(k).is_none_or(|f| f.has_axis(*b"wght")) {
            return None;
        }
        Some((k, (delta as f32 / (w - own) as f32).clamp(0.0, 1.0)))
    }

    /// `id`, a face for the weight `want`, as the face of its family (the
    /// same slant and width) that is nearest to `want` by the CSS rule
    /// ([`weight_distance`]), drawn at `want` when it is not that weight.
    /// The weights of a face are those `@font-face` gives, else the font's. The face comes from the family and `want` only, not from
    /// the face `id` started from, and it is one of the two faces around
    /// `want`. So an animated weight blends between the faces around it
    /// ([`FontCollection::weight_partner`]) in every frame. Before, a
    /// weight could start from a face farther away (the added regular
    /// face for 250 next to installed Thin and Light faces): its blend
    /// stopped at the next face, so the text jumped to it and back.
    fn rebase(&self, id: FontId, want: u16) -> FontId {
        if id.0 & (FontId::INSTANCE | FontId::COLOR) != 0 {
            return id;
        }
        let Some((faces, _)) = self.weight_faces(id.face()) else { return id };
        let want = want as i32;
        // (distance, the face, how much heavier it is drawn)
        let mut best: Option<(u32, FontId, i32)> = None;
        for (k, lo, hi) in faces {
            let near = want.clamp(lo, hi.max(lo));
            let c = (weight_distance(near as u16, want as u16), k, want - near);
            if best.is_none_or(|b| c.0 < b.0) {
                best = Some(c);
            }
        }
        let Some((_, face, more)) = best else { return id };
        // (an installed variable font is not made heavier by drawing)
        if more != 0 && face.0 & FontId::SYSTEM != 0 && self.get(face).is_none_or(|f| f.has_axis(*b"wght")) {
            return id;
        }
        FontId(face.0 | (id.0 & FontId::OBLIQUE)).with_synth_weight(more)
    }

    /// What kind of face `id` stands for: the font's own weight and style,
    /// made bold or italic by the drawing flags of `id`.
    pub fn traits(&self, id: FontId) -> Want {
        let mut want = self.get(id).map(Font::traits).unwrap_or_default();
        want.weight = (want.weight as i32 + id.synth_weight()).clamp(1, 1000) as u16;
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
            id = id.with_synth_weight(want.weight as i32 - info.weight as i32);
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

    /// The face of `preferred`'s family for `ch`: `preferred`, unless its
    /// `unicode-range` leaves `ch` out and another face of the family
    /// (same slant, nearest weight) covers it.
    fn face_for(&self, ch: char, preferred: FontId) -> FontId {
        if self.faces.iter().all(Option::is_none) {
            return preferred;
        }
        let root = self.instances.origin(preferred.face()).map_or(preferred.face(), |o| o.0);
        let Some(Some(desc)) = (root.0 & FontId::SYSTEM == 0).then(|| self.faces.get(root.0 as usize)).flatten() else { return preferred };
        if desc.covers(ch) {
            return preferred;
        }
        let name = &self.names[root.0 as usize];
        let weight = self.get(preferred).and_then(|f| f.variations().iter().find(|s| &s.0 == b"wght").map(|s| s.1 as u16)).unwrap_or(desc.weight.0);
        let other = (0..self.fonts.len())
            .filter(|&i| &self.names[i] == name && self.faces[i].as_ref().is_some_and(|d| d.covers(ch) && d.italic == desc.italic))
            .min_by_key(|&i| weight_distance(self.face_style(i).1, weight));
        match other {
            Some(i) => self.vary(FontId(i as u32 | (preferred.0 & SYNTH)), weight, desc.italic),
            None => preferred,
        }
    }

    /// Glyph for `ch`: `preferred` first, then the fallback chain, then the
    /// best system font (when they are on), else the notdef glyph (0) of
    /// `preferred`. The id that comes back says how to draw the glyph (see
    /// [`FontId`]).
    pub fn glyph_for(&self, ch: char, preferred: FontId) -> (FontId, GlyphId) {
        let preferred = self.face_for(ch, preferred);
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

    /// The style of added font `i`: italic, and the lowest and highest
    /// weight it is for (from `@font-face`, else from the font).
    fn face_style(&self, i: usize) -> (bool, u16, u16) {
        match &self.faces[i] {
            Some(d) => (d.italic, d.weight.0, d.weight.1),
            None => {
                let t = self.fonts[i].traits();
                let wght = self.fonts[i].axes().iter().find(|a| &a.tag == b"wght");
                match wght {
                    // a variable font is every weight of its axis
                    Some(a) => (t.italic, a.min.max(1.0) as u16, a.max.min(1000.0) as u16),
                    None => (t.italic, t.weight, t.weight),
                }
            }
        }
    }

    /// The widths an added font is for: (narrowest, widest), as `font-stretch`
    /// percentages.
    fn face_width(&self, i: usize) -> (f32, f32) {
        if let Some(Some(range)) = self.faces[i].as_ref().map(|d| d.stretch) {
            return range;
        }
        let font = &self.fonts[i];
        match font.axes().iter().find(|a| &a.tag == b"wdth") {
            Some(a) => (a.min, a.max.max(a.min)),
            None => (font.width(), font.width()),
        }
    }

    /// The face of `id`'s family for a CSS `font-stretch` (a percentage,
    /// 100 is normal), with the weight and slant of `id`. A variable font
    /// with a `wdth` axis takes the width on that axis. Else the face of
    /// the family (an added font or an installed one) with the nearest
    /// width by the CSS rule ([`width_distance`]), then the same slant,
    /// then the nearest weight; a weight it lacks is made by drawing.
    /// `id` itself when no face is nearer. Remembered, so cheap to call often.
    pub fn stretched(&self, id: FontId, stretch: f32) -> FontId {
        let Some(font) = self.get(id) else { return id };
        if !stretch.is_finite() {
            return id;
        }
        if font.has_axis(*b"wdth") {
            return self.instance(id, &[(*b"wdth", stretch)]);
        }
        let key = (id.0, stretch.to_bits());
        if let Some(found) = self.memo.read().ok().and_then(|m| m.stretched.get(&key).copied()) {
            return found;
        }
        let found = self.find_stretched(id, stretch).unwrap_or(id);
        if let Ok(mut m) = self.memo.write() {
            m.stretched.insert(key, found);
        }
        found
    }

    fn find_stretched(&self, id: FontId, stretch: f32) -> Option<FontId> {
        let want = self.traits(id);
        let face = id.face();
        let system = face.0 & FontId::SYSTEM != 0;
        let index = self.system_index();
        let (family, own) = if system {
            let info = index?.faces().get((face.0 & !FontId::SYSTEM) as usize)?;
            let w = crate::width_percent(info.width);
            (info.family.to_lowercase(), (w, w))
        } else if face.0 & FontId::INSTANCE == 0 {
            (self.names.get(face.0 as usize).filter(|n| !n.is_empty())?.clone(), self.face_width(face.0 as usize))
        } else {
            return None;
        };
        let rank = |(lo, hi): (f32, f32), italic: bool, weight: (u16, u16)| {
            let w = if (weight.0..=weight.1).contains(&want.weight) { 0 } else { weight_distance(if want.weight < weight.0 { weight.0 } else { weight.1 }, want.weight) };
            (width_distance(lo, hi, stretch), italic != want.italic, w)
        };
        let mut best: Option<((u32, bool, u32), FontId)> = None;
        let mut take = |r: (u32, bool, u32), k: FontId| {
            if best.is_none_or(|(b, _)| r < b) {
                best = Some((r, k));
            }
        };
        for k in (0..self.fonts.len()).filter(|&k| self.names[k] == family) {
            let (it, lo, hi) = self.face_style(k);
            take(rank(self.face_width(k), it, (lo, hi)), FontId(k as u32));
        }
        if let Some(index) = index {
            for &f in index.family_faces(&family) {
                let info = &index.faces()[f as usize];
                if !info.color {
                    let w = crate::width_percent(info.width);
                    take(rank((w, w), info.italic, (info.weight, info.weight)), FontId(FontId::SYSTEM | f));
                }
            }
        }
        let (r, k) = best?;
        if r.0 >= width_distance(own.0, own.1, stretch) || k == face {
            return None;
        }
        // the face at the weight and slant of `id`
        let font = self.get(k)?;
        let (it, lo, hi) = if system || k.0 & FontId::SYSTEM != 0 {
            let info = index?.faces().get((k.0 & !FontId::SYSTEM) as usize)?;
            (info.italic, info.weight, info.weight)
        } else {
            self.face_style(k.0 as usize)
        };
        let mut out = k;
        if !font.has_axis(*b"wght") {
            out = out.with_synth_weight(want.weight as i32 - want.weight.clamp(lo, hi.max(lo)) as i32);
        }
        if want.italic && !it && !font.has_axis(*b"ital") && !font.has_axis(*b"slnt") {
            out.0 |= FontId::OBLIQUE;
        }
        Some(self.vary(out, want.weight, want.italic))
    }

    /// `id` for a weight and slant, through the axes of a variable font:
    /// `wght` takes the weight (within what the face is for), `ital` or
    /// else `slnt` the slant; the axis values of `@font-face` come first.
    /// The same `id` for a font without axes.
    pub fn vary(&self, id: FontId, weight: u16, italic: bool) -> FontId {
        let Some(font) = self.get(id) else { return id };
        if font.axes().is_empty() {
            return id;
        }
        let desc = (id.0 & (FontId::SYSTEM | FontId::INSTANCE) == 0).then(|| self.faces.get(id.face().0 as usize).cloned().flatten()).flatten();
        let mut settings: Vec<([u8; 4], f32)> = desc.as_ref().map(|d| d.settings.clone()).unwrap_or_default();
        if font.has_axis(*b"wght") {
            let w = match &desc {
                Some(d) => weight.clamp(d.weight.0, d.weight.1.max(d.weight.0)),
                None => weight,
            };
            settings.push((*b"wght", w as f32));
        }
        if italic {
            if font.has_axis(*b"ital") {
                settings.push((*b"ital", 1.0));
            } else if font.has_axis(*b"slnt") {
                // (CSS oblique leans 14 degrees; slnt counts to the left)
                settings.push((*b"slnt", -14.0));
            }
        }
        self.instance(id, &settings)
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
        // (a provider face wins over a font of the same style: it was added to replace it)
        let own = (0..self.fonts.len()).filter(|&i| self.names[i] == name).min_by_key(|&i| {
            let (it, lo, hi) = self.face_style(i);
            let (wlo, whi) = self.face_width(i);
            (width_distance(wlo, whi, 100.0), it != italic, if (lo..=hi).contains(&weight) { 0 } else { weight_distance(if weight < lo { lo } else { hi }, weight) }, self.fonts[i].provider().is_none())
        });
        let own = own.map(|i| {
            let (it, lo, hi) = self.face_style(i);
            let font = &self.fonts[i];
            let mut id = FontId(i as u32);
            if !font.has_axis(*b"wght") {
                id = id.with_synth_weight(weight as i32 - weight.clamp(lo, hi.max(lo)) as i32);
            }
            if italic && !it && !font.has_axis(*b"ital") && !font.has_axis(*b"slnt") {
                id.0 |= FontId::OBLIQUE;
            }
            self.vary(id, weight, italic)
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
            if !self.get(id).is_some_and(|f| f.has_axis(*b"wght")) {
                id = id.with_synth_weight(weight as i32 - index.faces()[m.face].weight as i32);
            }
            if m.synth_oblique {
                id.0 |= FontId::OBLIQUE;
            }
            Some(self.vary(id, weight, italic))
        });
        let id = match (own, installed) {
            (Some(own), Some(sys)) => Some(if made(sys) < made(own) { sys } else { own }),
            (own, sys) => own.or(sys),
        };
        id.map(|id| self.rebase(id, weight))
    }
}
