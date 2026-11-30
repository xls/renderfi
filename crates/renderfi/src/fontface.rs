//! `@font-face`: font files that stylesheets name for a family.
//!
//! When the style index is made, every `@font-face` rule that is new starts
//! to load: its `src` places are tried in order. `local(name)` is an
//! installed font (with system fonts on); `url(file)` is a file of the
//! assets or a URL, read through the asset sources (the network never
//! blocks: the font is added when it arrives). TrueType, OpenType and WOFF
//! files are read; WOFF2 is not (a warning says so, and the next place is
//! tried). Until the font is there, text uses the next family of its
//! `font-family` list (as `font-display: swap` does in browsers).
//!
//! A rule is loaded once: the same family, places, weights, style and
//! characters again (a new index, a sheet loaded twice) costs nothing.

use crate::Ui;
use crate::assets::{Got, Waiter, resolve};
use rf_markup::{FontFace, FontSrc};

/// The `@font-face` rules seen so far.
#[derive(Default)]
pub(crate) struct FontFaces {
    loads: Vec<Load>,
}

struct Load {
    face: FontFace,
    /// The next `src` place to try.
    next: usize,
    /// Added to the fonts, or every place failed.
    done: bool,
}

/// Two rules for the same font.
fn same(a: &FontFace, b: &FontFace) -> bool {
    a.family.eq_ignore_ascii_case(&b.family) && a.src == b.src && a.weight == b.weight && a.italic == b.italic && a.ranges == b.ranges && a.base == b.base && a.variation_settings == b.variation_settings && a.stretch == b.stretch && (a.size_adjust, a.ascent_override, a.descent_override, a.line_gap_override) == (b.size_adjust, b.ascent_override, b.descent_override, b.line_gap_override)
}

impl Ui {
    /// Start loading the `@font-face` rules of `sheets` that are new and
    /// whose `@import` conditions hold (`held`, per sheet and rule). A
    /// face that is loaded stays, also when its conditions stop to hold.
    pub(crate) fn load_font_faces(&mut self, sheets: &[&rf_markup::Stylesheet], held: &[Vec<bool>]) {
        for (sheet, held) in sheets.iter().zip(held) {
            // a sandboxed document does not add fonts to the app
            if sheet.scope >= crate::sandbox::DOC_SCOPE_BASE {
                continue;
            }
            for (face, _) in sheet.font_faces.iter().zip(held).filter(|(_, h)| **h) {
                if self.font_faces.loads.iter().any(|l| same(&l.face, face)) {
                    continue;
                }
                self.font_faces.loads.push(Load { face: face.clone(), next: 0, done: false });
                self.try_font_src(self.font_faces.loads.len() - 1);
            }
        }
    }

    /// Try the places of rule `i` from the next one on, until one gives a
    /// font or has to be waited for.
    fn try_font_src(&mut self, i: usize) {
        loop {
            let load = &mut self.font_faces.loads[i];
            if load.done {
                return;
            }
            let Some(src) = load.face.src.get(load.next).cloned() else {
                load.done = true;
                let family = load.face.family.clone();
                self.frame.warn(format!("@font-face '{family}': no src could be loaded; text uses the next family of its font-family list"));
                return;
            };
            load.next += 1;
            let (family, base) = (load.face.family.clone(), load.face.base.clone());
            match src {
                FontSrc::Local(name) => {
                    if let Some(font) = self.local_font(&name) {
                        self.add_font_face(i, font);
                        return;
                    }
                }
                FontSrc::Url { url, format } => {
                    let woff2 = format.as_deref() == Some("woff2") || url.to_ascii_lowercase().split(['?', '#']).next().unwrap_or("").ends_with(".woff2");
                    if woff2 {
                        self.frame.warn(format!("@font-face '{family}': {url}: WOFF2 is not supported; give a .ttf, .otf or .woff file (list it in src too)"));
                        continue;
                    }
                    let path = match resolve(base.as_deref(), &url) {
                        Ok(p) => p,
                        Err(e) => {
                            self.frame.warn(format!("@font-face '{family}': {e}"));
                            continue;
                        }
                    };
                    match self.assets.fetch(&path, Waiter::Font(i)) {
                        Got::Now(bytes) => {
                            if self.font_bytes(i, &path, &bytes) {
                                return;
                            }
                        }
                        Got::Later => return,
                        Got::Err(e) => self.frame.warn(format!("@font-face '{family}': {e}")),
                    }
                }
            }
        }
    }

    /// The file of rule `i` arrived (or failed).
    pub(crate) fn font_face_arrived(&mut self, i: usize, path: &str, result: Result<&[u8], &str>) {
        if self.font_faces.loads.get(i).is_none_or(|l| l.done) {
            return;
        }
        match result {
            Ok(bytes) if self.font_bytes(i, path, bytes) => {
                self.assets.event(crate::assets::AssetEvent::Loaded { path: path.to_string() });
                return;
            }
            Ok(_) => {}
            Err(e) => {
                let family = self.font_faces.loads[i].face.family.clone();
                self.frame.warn(format!("@font-face '{family}': {path}: {e}"));
                self.assets.event(crate::assets::AssetEvent::Failed { path: path.to_string(), error: e.to_string() });
            }
        }
        self.try_font_src(i);
    }

    /// Read the bytes of a font file for rule `i` and add it. False (with
    /// a warning) when they are not a font.
    fn font_bytes(&mut self, i: usize, path: &str, bytes: &[u8]) -> bool {
        let family = self.font_faces.loads[i].face.family.clone();
        let data = if bytes.starts_with(b"wOFF") {
            match woff_to_sfnt(bytes) {
                Ok(d) => d,
                Err(e) => {
                    self.frame.warn(format!("@font-face '{family}': {path}: {e}"));
                    return false;
                }
            }
        } else if bytes.starts_with(b"wOF2") {
            self.frame.warn(format!("@font-face '{family}': {path}: WOFF2 is not supported; give a .ttf, .otf or .woff file"));
            return false;
        } else {
            bytes.to_vec()
        };
        match rf_text::Font::from_bytes(data) {
            Ok(font) => {
                self.add_font_face(i, font);
                true
            }
            Err(e) => {
                self.frame.warn(format!("@font-face '{family}': {path}: not a font ({e:?})"));
                false
            }
        }
    }

    fn add_font_face(&mut self, i: usize, font: rf_text::Font) {
        let load = &mut self.font_faces.loads[i];
        load.done = true;
        let f = &load.face;
        let settings = rf_core::style::parse_tag_settings(&f.variation_settings).unwrap_or_default();
        let adjust = rf_text::FaceAdjust { size: f.size_adjust.unwrap_or(1.0), ascent: f.ascent_override, descent: f.descent_override, line_gap: f.line_gap_override };
        let desc = rf_text::FaceDesc { weight: f.weight, italic: f.italic, ranges: f.ranges.clone(), settings, stretch: f.stretch, adjust };
        let family = f.family.clone();
        self.fonts_mut().add_face(font, &family, desc);
        // the text of every node may use the family now
        self.frame.invalidate_style();
    }

    /// `local(name)`: an installed face whose family (or family and style
    /// words, like "Inter Bold") is `name`.
    fn local_font(&self, name: &str) -> Option<rf_text::Font> {
        let fonts = &self.fonts;
        if !fonts.has_system_fonts() {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        let bold = lower.contains("bold");
        let italic = lower.contains("italic") || lower.contains("oblique");
        let words = ["bold", "italic", "oblique", "regular"];
        let family: String = lower.split_whitespace().filter(|w| !words.contains(w)).collect::<Vec<_>>().join(" ");
        let id = fonts.match_family(&lower, 400, false).or_else(|| fonts.match_family(&family, if bold { 700 } else { 400 }, italic))?;
        // (a face made by drawing is not the face asked for)
        if id.synth_weight() != 0 || id.synth_oblique() {
            return None;
        }
        fonts.get(id).cloned()
    }
}

/// A WOFF 1 file as the font file inside it.
pub(crate) fn woff_to_sfnt(w: &[u8]) -> Result<Vec<u8>, String> {
    let u16_at = |o: usize| w.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let u32_at = |o: usize| w.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let bad = || "a damaged WOFF file".to_string();
    let flavor = u32_at(4).ok_or_else(bad)?;
    let n = u16_at(12).ok_or_else(bad)? as usize;
    let total = u32_at(16).ok_or_else(bad)? as usize;
    if n == 0 || n > 4096 || total > 64 << 20 {
        return Err(bad());
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    let pow = 1usize << (usize::BITS - 1 - n.leading_zeros());
    out.extend_from_slice(&((pow * 16) as u16).to_be_bytes());
    out.extend_from_slice(&(pow.trailing_zeros() as u16).to_be_bytes());
    out.extend_from_slice(&((n * 16 - pow * 16) as u16).to_be_bytes());
    let mut offset = 12 + 16 * n;
    let mut tables = Vec::with_capacity(n);
    for t in 0..n {
        let e = 44 + 20 * t;
        let tag = w.get(e..e + 4).ok_or_else(bad)?;
        let (off, comp, orig, sum) = (u32_at(e + 4).ok_or_else(bad)? as usize, u32_at(e + 8).ok_or_else(bad)? as usize, u32_at(e + 12).ok_or_else(bad)? as usize, u32_at(e + 16).ok_or_else(bad)?);
        let src = w.get(off..off.checked_add(comp).ok_or_else(bad)?).ok_or_else(bad)?;
        let data = if comp < orig { rf_image::inflate::zlib(src, orig, orig).map_err(|_| bad())? } else { src.to_vec() };
        if data.len() != orig {
            return Err(bad());
        }
        out.extend_from_slice(tag);
        out.extend_from_slice(&sum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(orig as u32).to_be_bytes());
        offset += orig.div_ceil(4) * 4;
        tables.push(data);
    }
    for t in tables {
        let pad = t.len().div_ceil(4) * 4 - t.len();
        out.extend_from_slice(&t);
        out.extend(std::iter::repeat_n(0, pad));
    }
    Ok(out)
}
