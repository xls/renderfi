//! Providers of C code: a text provider (`rfAddTextProvider`) is a face
//! whose glyphs, advances, shaping and outlines come from callbacks
//! (rf-text's `TextProvider`); an image provider (`rfAddImageProvider`) is
//! a decoder and an encoder of rf-image's registry. Both belong to the
//! current owner, so a plugin that goes takes them with it.

use crate::generated::*;
use crate::owner::{Reg, track};
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::rf_image::{self, DecodeOptions, DecoderProvider, EncodeOptions, EncoderProvider, ImageBuf, Source};
use renderfi::rf_text::{FaceDesc, FontId, FontMetrics, GlyphId, OutlineSink, TextProvider};
use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};

/// The callbacks of a text provider and their user data.
struct CText {
    user: *mut c_void,
    metrics: FontMetrics,
    glyphs: u16,
    glyph: unsafe extern "C" fn(*mut c_void, u32) -> u32,
    advance: unsafe extern "C" fn(*mut c_void, u32) -> f32,
    kerning: RfTextKerningFn,
    shape: RfTextShapeFn,
    outline: unsafe extern "C" fn(*mut c_void, u32, *mut RfDrawCommand, *mut u32) -> RfResult,
}

// SAFETY: the callbacks are thread=any: the app promises they may run on
// any thread, also at the same time (the doc of RfTextProviderInfo).
unsafe impl Send for CText {}
unsafe impl Sync for CText {}

/// The most commands of one glyph's outline.
const MAX_OUTLINE: u32 = 1 << 16;

impl TextProvider for CText {
    fn metrics(&self) -> FontMetrics {
        self.metrics
    }
    fn glyph_count(&self) -> u16 {
        self.glyphs
    }
    fn glyph(&self, ch: char) -> Option<GlyphId> {
        let g = unsafe { (self.glyph)(self.user, ch as u32) };
        (g != 0 && g < self.glyphs as u32).then_some(GlyphId(g as u16))
    }
    fn advance(&self, glyph: GlyphId) -> f32 {
        let a = unsafe { (self.advance)(self.user, glyph.0 as u32) };
        if a.is_finite() { a } else { 0.0 }
    }
    fn kerning(&self, left: GlyphId, right: GlyphId) -> f32 {
        let k = self.kerning.map_or(0.0, |f| unsafe { f(self.user, left.0 as u32, right.0 as u32) });
        if k.is_finite() { k } else { 0.0 }
    }
    fn has_kerning(&self) -> bool {
        self.kerning.is_some()
    }
    fn shapes(&self) -> bool {
        self.shape.is_some()
    }
    fn shape(&self, glyphs: &mut Vec<(u16, u16)>) {
        let Some(shape) = self.shape else { return };
        let mut run: Vec<RfShapedGlyph> = glyphs.iter().map(|&(g, n)| RfShapedGlyph { glyph: g as u32, count: n as u32 }).collect();
        let mut count = run.len() as u32;
        let r = unsafe { shape(self.user, run.as_mut_ptr(), &mut count) };
        if r < 0 || count as usize > run.len() || run[..count as usize].iter().any(|g| g.glyph >= self.glyphs as u32 || g.count == 0 || g.count > u16::MAX as u32) {
            return; // the run stays as it was
        }
        *glyphs = run[..count as usize].iter().map(|g| (g.glyph as u16, g.count as u16)).collect();
    }
    fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool {
        let mut room = 64u32;
        loop {
            let mut buf = vec![RfDrawCommand { verb: 0, color: 0, v: [0.0; 6] }; room as usize];
            let mut count = room;
            let r = unsafe { (self.outline)(self.user, glyph.0 as u32, buf.as_mut_ptr(), &mut count) };
            if r == RF_INCOMPLETE && count > room && count <= MAX_OUTLINE {
                room = count;
                continue;
            }
            if r != RF_SUCCESS {
                return false;
            }
            let mut drew = false;
            for c in &buf[..count.min(room) as usize] {
                let v = c.v;
                if v.iter().any(|x| !x.is_finite()) {
                    return false;
                }
                match c.verb {
                    RF_DRAW_VERB_MOVE_TO => sink.move_to(v[0], v[1]),
                    RF_DRAW_VERB_LINE_TO => sink.line_to(v[0], v[1]),
                    RF_DRAW_VERB_QUAD_TO => sink.quad_to(v[0], v[1], v[2], v[3]),
                    RF_DRAW_VERB_CUBIC_TO => sink.cubic_to(v[0], v[1], v[2], v[3], v[4], v[5]),
                    RF_DRAW_VERB_CLOSE => sink.close(),
                    _ => continue,
                }
                drew = true;
            }
            return drew;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAddTextProvider(context: RfContext, pInfo: *const RfTextProviderInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_TEXT_PROVIDER_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddTextProvider: sType must be RF_STRUCTURE_TYPE_TEXT_PROVIDER_INFO");
        }
        let Some(family) = (unsafe { str_arg(info.family, info.familyLength) }).map(str::trim).filter(|f| !f.is_empty()) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddTextProvider: pInfo->family is empty or not UTF-8: give the family name font-family picks it by");
        };
        let (Some(glyph), Some(advance), Some(outline)) = (info.glyph, info.advance, info.outline) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddTextProvider: the glyph, advance and outline callbacks must not be NULL");
        };
        if info.glyphCount > u16::MAX as u32 {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfAddTextProvider: glyphCount {} is above 65535", info.glyphCount));
        }
        let upem = if info.unitsPerEm == 0 { 1000 } else { info.unitsPerEm.min(u16::MAX as u32) as u16 };
        let metrics = FontMetrics { units_per_em: upem, ascender: info.ascender, descender: info.descender, line_gap: info.lineGap, ..Default::default() };
        let provider = CText { user: info.userData, metrics, glyphs: info.glyphCount as u16, glyph, advance, kerning: info.kerning, shape: info.shape, outline };
        let weight = if info.weight == 0 { 400 } else { info.weight.clamp(1, 1000) as u16 };
        let desc = FaceDesc { weight: (weight, weight), italic: info.italic != 0, ..FaceDesc::default() };
        let id = ui.fonts_mut().add_provider(Arc::new(provider), family, desc);
        track(c, || Reg::Font(id.0));
        RF_SUCCESS
    })
}

/// Take a text provider out (its owner goes).
pub(crate) fn remove_font(ui: &mut renderfi::Ui, id: u32) {
    ui.fonts_mut().remove_provider(FontId(id));
}

/// The strings of image providers live as long as the process: the
/// registry wants `&'static str`. Each distinct string is kept once.
fn keep(s: &str) -> &'static str {
    static KEPT: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let set = kept.get_or_insert_with(HashSet::new);
    if let Some(k) = set.get(s) {
        return k;
    }
    let k: &'static str = Box::leak(s.to_string().into_boxed_str());
    set.insert(k);
    k
}

/// A list of strings that lives as long as the process (kept once per list).
fn keep_list(words: &[&str]) -> &'static [&'static str] {
    static KEPT: Mutex<Vec<&'static [&'static str]>> = Mutex::new(Vec::new());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = kept.iter().find(|k| k.len() == words.len() && k.iter().zip(words).all(|(a, b)| a == b)) {
        return k;
    }
    let k: &'static [&'static str] = Box::leak(words.iter().map(|w| keep(w)).collect::<Vec<_>>().into_boxed_slice());
    kept.push(k);
    k
}

/// The callbacks of an image provider and their user data.
struct CImage {
    id: &'static str,
    name: &'static str,
    extensions: &'static [&'static str],
    user: *mut c_void,
    sniff: RfImageSniffFn,
    decode: RfImageDecodeFn,
    encode: RfImageEncodeFn,
    release: RfImageReleaseFn,
}

// SAFETY: the callbacks are thread=any (the doc of RfImageProviderInfo).
unsafe impl Send for CImage {}
unsafe impl Sync for CImage {}

/// Straight alpha to premultiplied.
fn premultiply(p: u32) -> u32 {
    let a = p >> 24;
    if a == 255 {
        return p;
    }
    let mul = |c: u32| (c * a + 127) / 255;
    (a << 24) | (mul((p >> 16) & 255) << 16) | (mul((p >> 8) & 255) << 8) | mul(p & 255)
}

/// Premultiplied to straight alpha.
fn unpremultiply(p: u32) -> u32 {
    let a = p >> 24;
    if a == 255 || a == 0 {
        return if a == 0 { 0 } else { p };
    }
    let div = |c: u32| ((c * 255 + a / 2) / a).min(255);
    (a << 24) | (div((p >> 16) & 255) << 16) | (div((p >> 8) & 255) << 8) | div(p & 255)
}

impl DecoderProvider for CImage {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }
    fn sniff(&self, header: &[u8]) -> bool {
        self.sniff.is_some_and(|f| unsafe { f(self.user, header.as_ptr(), header.len()) } != 0)
    }
    fn decode(&self, source: &Source<'_>, _options: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let Some(decode) = self.decode else { return Err(rf_image::Error::Unsupported(format!("'{}' has no decoder", self.id))) };
        let bytes = source.bytes();
        let mut out = RfImageData { width: 0, height: 0, pPixels: std::ptr::null(), pixelCount: 0 };
        let r = unsafe { decode(self.user, bytes.as_ptr(), bytes.len(), &mut out) };
        if r < 0 {
            return Err(rf_image::Error::Corrupt(format!("the '{}' decoder failed ({r})", self.id)));
        }
        let n = (out.width as usize).checked_mul(out.height as usize);
        let image = match n {
            Some(n) if n > 0 && n == out.pixelCount && !out.pPixels.is_null() => {
                let px = unsafe { std::slice::from_raw_parts(out.pPixels, n) };
                ImageBuf::new(out.width, out.height, px.iter().map(|&p| premultiply(p)).collect())
            }
            _ => Err(rf_image::Error::Corrupt(format!("the '{}' decoder gave {} pixels for {} x {}", self.id, out.pixelCount, out.width, out.height))),
        };
        if let (Some(release), false) = (self.release, out.pPixels.is_null()) {
            unsafe { release(self.user, out.pPixels as *const c_void) };
        }
        image
    }
}

impl EncoderProvider for CImage {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }
    fn supports_alpha(&self) -> bool {
        true
    }
    fn has_quality(&self) -> bool {
        true
    }
    fn encode(&self, image: &ImageBuf, options: &EncodeOptions, out: &mut dyn std::io::Write) -> rf_image::Result<()> {
        let Some(encode) = self.encode else { return Err(rf_image::Error::Unsupported(format!("'{}' has no encoder", self.id))) };
        let px: Vec<u32> = image.pixels().iter().map(|&p| unpremultiply(p)).collect();
        let data = RfImageData { width: image.width(), height: image.height(), pPixels: px.as_ptr(), pixelCount: px.len() };
        let (mut bytes, mut size): (*const u8, usize) = (std::ptr::null(), 0);
        let r = unsafe { encode(self.user, &data, options.quality.clamp(1, 100) as u32, &mut bytes, &mut size) };
        let written = if r < 0 {
            Err(rf_image::Error::Invalid(format!("the '{}' encoder failed ({r})", self.id)))
        } else if bytes.is_null() && size > 0 {
            Err(rf_image::Error::Invalid(format!("the '{}' encoder gave no bytes", self.id)))
        } else {
            let slice = if size == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(bytes, size) } };
            out.write_all(slice).map_err(rf_image::Error::Io)
        };
        if let (Some(release), false) = (self.release, bytes.is_null()) {
            unsafe { release(self.user, bytes as *const c_void) };
        }
        written
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAddImageProvider(context: RfContext, pInfo: *const RfImageProviderInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_IMAGE_PROVIDER_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddImageProvider: sType must be RF_STRUCTURE_TYPE_IMAGE_PROVIDER_INFO");
        }
        let text = |p, n| unsafe { str_arg(p, n) };
        let (Some(id), Some(name), Some(exts)) = (text(info.id, info.idLength), text(info.name, info.nameLength), text(info.extensions, info.extensionsLength)) else {
            return crate::bad_text("pInfo->id, name or extensions");
        };
        let id = id.trim().to_ascii_lowercase();
        let exts: Vec<String> = exts.split_whitespace().map(|e| e.trim_start_matches('.').to_ascii_lowercase()).collect();
        if id.is_empty() || exts.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddImageProvider: give an id ('pgm') and at least one file extension ('pgm pnm')");
        }
        if info.decode.is_none() && info.encode.is_none() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAddImageProvider: decode and encode are both NULL: give one of them");
        }
        let words: Vec<&str> = exts.iter().map(String::as_str).collect();
        let codec = Arc::new(CImage {
            id: keep(&id),
            name: keep(if name.is_empty() { &id } else { name }),
            extensions: keep_list(&words),
            user: info.userData,
            sniff: info.sniff,
            decode: info.decode,
            encode: info.encode,
            release: info.release,
        });
        let registry = ui.image_codecs_mut();
        if info.decode.is_some() {
            if info.flags & RF_IMAGE_PROVIDER_FIRST_BIT != 0 {
                registry.add_decoder_first(codec.clone());
            } else {
                registry.add_decoder(codec.clone());
            }
        }
        if info.encode.is_some() {
            registry.add_encoder(codec);
        }
        track(c, || Reg::Codec(id));
        RF_SUCCESS
    })
}

/// Take an image provider out (its owner goes), and bring back the
/// built-in decoder and encoder with the same id.
pub(crate) fn remove_codec(ui: &mut renderfi::Ui, id: &str) {
    let registry = ui.image_codecs_mut();
    registry.remove_decoder(id);
    registry.remove_encoder(id);
    let standard = rf_image::Registry::standard();
    if let Some(d) = standard.decoder_by_id(id) {
        registry.add_decoder(d.clone());
    }
    if let Some(e) = standard.encoder_by_id(id) {
        registry.add_encoder(e.clone());
    }
}
