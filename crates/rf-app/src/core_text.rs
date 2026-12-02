//! Core Text draws the glyphs that no font of the app has (iOS): emoji,
//! whose system font rf-text cannot read (its pictures are `emjc`, a
//! format of Apple's own), and scripts the app's fonts and the system's
//! fonts that rf-text reads do not have. It is the [`Page`] of the cluster
//! fallback in `web_text.rs`, which measures each new cluster once and
//! keeps the drawn pixels, so an idle app makes no call here.
//!
//! Plain C calls of Core Text, Core Graphics and Core Foundation (public
//! API); they are thread-safe, as the renderers ask from any thread.

use crate::web_text::{ClusterText, Page};
use renderfi::rf_text::ClusterStyle;
use std::ffi::c_void;

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFBooleanTrue: Ref;
    fn CFStringCreateWithBytes(alloc: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
    fn CFDictionaryCreate(alloc: Ref, keys: *const Ref, values: *const Ref, n: isize, key_cb: *const u8, value_cb: *const u8) -> Ref;
    fn CFAttributedStringCreate(alloc: Ref, text: Ref, attrs: Ref) -> Ref;
    fn CFRelease(obj: Ref);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: Ref;
    static kCTForegroundColorFromContextAttributeName: Ref;
    fn CTFontCreateWithName(name: Ref, size: f64, matrix: *const c_void) -> Ref;
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Ref) -> Ref;
    fn CTFontCreateCopyWithSymbolicTraits(font: Ref, size: f64, matrix: *const c_void, value: u32, mask: u32) -> Ref;
    fn CTLineCreateWithAttributedString(text: Ref) -> Ref;
    fn CTLineGetTypographicBounds(line: Ref, ascent: *mut f64, descent: *mut f64, leading: *mut f64) -> f64;
    fn CTLineDraw(line: Ref, context: Ref);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGColorSpaceRelease(space: Ref);
    fn CGBitmapContextCreate(data: *mut c_void, width: usize, height: usize, bits: usize, row: usize, space: Ref, info: u32) -> Ref;
    fn CGContextRelease(context: Ref);
    fn CGContextSetRGBFillColor(context: Ref, r: f64, g: f64, b: f64, a: f64);
    fn CGContextSetTextPosition(context: Ref, x: f64, y: f64);
}

const UTF8: u32 = 0x0800_0100;
/// `kCTFontUIFontUserFixedPitch`, `kCTFontUIFontSystem`.
const UI_FONT_MONO: u32 = 1;
const UI_FONT_SYSTEM: u32 = 2;
/// `kCTFontTraitItalic`, `kCTFontTraitBold`.
const TRAIT_ITALIC: u32 = 1 << 0;
const TRAIT_BOLD: u32 = 1 << 1;
/// `kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big`: R, G, B, A bytes.
const RGBA_PREMULTIPLIED: u32 = 1 | (4 << 12);

/// Turn Core Text's glyphs on for `ui`, once per font collection. rf-app
/// calls it at the start of each frame; it is cheap after the first.
pub(crate) fn install(ui: &mut renderfi::Ui) {
    if ui.fonts().cluster_fallback().is_none() {
        ui.fonts_mut().set_cluster_fallback(Some(std::sync::Arc::new(ClusterText::new(CoreText))));
    }
}

struct CoreText;

impl Page for CoreText {
    fn measure(&self, text: &str, style: &ClusterStyle) -> Option<f32> {
        Line::new(text, style, crate::web_text::MEASURE_PX)?.width().map(|(w, _, _)| w as f32)
    }

    fn draw(&self, text: &str, style: &ClusterStyle, size: f32, color: u32) -> Option<(Vec<u8>, u32, u32, [i32; 2])> {
        let line = Line::new(text, style, size)?;
        let (width, ascent, descent) = line.width()?;
        // room for what draws outside the line's box (emoji, accents)
        let pad = (size as f64 * 0.15).ceil() + 1.0;
        let (w, h) = ((width.ceil() + 2.0 * pad) as usize, ((ascent + descent).ceil() + 2.0 * pad) as usize);
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut rgba = vec![0u8; w * h * 4];
        // SAFETY: the buffer holds w * h RGBA pixels and outlives the
        // context; every object made here is released here.
        unsafe {
            let space = CGColorSpaceCreateDeviceRGB();
            let cx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, space, RGBA_PREMULTIPLIED);
            CGColorSpaceRelease(space);
            if cx.is_null() {
                return None;
            }
            let c = |shift: u32| ((color >> shift) & 0xFF) as f64 / 255.0;
            CGContextSetRGBFillColor(cx, c(16), c(8), c(0), 1.0);
            // Core Graphics counts from the bottom: the baseline is `descent`
            // above the bottom padding; the rows in memory go top-down
            CGContextSetTextPosition(cx, pad, pad + descent);
            CTLineDraw(line.0, cx);
            CGContextRelease(cx);
        }
        unpremultiply(&mut rgba);
        // the top-left pixel, from the pen on the baseline (y down)
        let offset = [-(pad as i32), -((ascent + pad).ceil() as i32)];
        Some((rgba, w as u32, h as u32, offset))
    }
}

/// Premultiplied RGBA bytes to straight ones (what [`Page::draw`] gives).
fn unpremultiply(rgba: &mut [u8]) {
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// A `CTLine` of one cluster in the cluster's style (owned).
struct Line(Ref);

impl Line {
    fn new(text: &str, style: &ClusterStyle, size: f32) -> Option<Line> {
        // SAFETY: Core Foundation and Core Text calls with live objects;
        // what is made here is released here (the line keeps what it needs).
        unsafe {
            let font = font(style, size as f64);
            if font.is_null() {
                return None;
            }
            let string = CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0);
            if string.is_null() {
                CFRelease(font);
                return None;
            }
            let keys = [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName];
            let values = [font, kCFBooleanTrue];
            let attrs = CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
            let attributed = CFAttributedStringCreate(std::ptr::null(), string, attrs);
            let line = if attributed.is_null() { std::ptr::null() } else { CTLineCreateWithAttributedString(attributed) };
            for obj in [attributed, attrs, string, font] {
                if !obj.is_null() {
                    CFRelease(obj);
                }
            }
            (!line.is_null()).then_some(Line(line))
        }
    }

    /// Width, ascent and descent in pixels.
    fn width(&self) -> Option<(f64, f64, f64)> {
        let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
        // SAFETY: a live line; the three values are ours.
        let width = unsafe { CTLineGetTypographicBounds(self.0, &mut ascent, &mut descent, &mut leading) };
        (width.is_finite() && width > 0.0).then_some((width, ascent, descent))
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        // SAFETY: we own the line.
        unsafe { CFRelease(self.0) }
    }
}

/// The font of a cluster style: Apple Color Emoji for emoji, else the
/// system font (Core Text falls back for other scripts by itself), bold
/// and italic as asked. Owned.
unsafe fn font(style: &ClusterStyle, size: f64) -> Ref {
    // SAFETY: Core Text calls with live objects.
    unsafe {
        if style.emoji {
            let name = CFStringCreateWithBytes(std::ptr::null(), b"AppleColorEmoji".as_ptr(), 15, UTF8, 0);
            let font = CTFontCreateWithName(name, size, std::ptr::null());
            CFRelease(name);
            return font;
        }
        let base = CTFontCreateUIFontForLanguage(if style.monospace { UI_FONT_MONO } else { UI_FONT_SYSTEM }, size, std::ptr::null());
        let traits = if style.weight >= 600 { TRAIT_BOLD } else { 0 } | if style.italic { TRAIT_ITALIC } else { 0 };
        if traits == 0 || base.is_null() {
            return base;
        }
        let styled = CTFontCreateCopyWithSymbolicTraits(base, size, std::ptr::null(), traits, TRAIT_BOLD | TRAIT_ITALIC);
        if styled.is_null() {
            base
        } else {
            CFRelease(base);
            styled
        }
    }
}
