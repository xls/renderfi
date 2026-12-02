//! What the macOS and the iOS backend share: Core Foundation, Core
//! Graphics and Core Animation names, CPU frames as `CGImage`s, the
//! timing of a `CADisplayLink`, and the pasteboard type names. Both
//! backends talk to the system through `rf-objc`; this file holds the
//! parts that are the same on both, so they are written once.
//!
//! Everything here is public API from Apple's SDK headers.

#![allow(non_upper_case_globals)]

use std::ffi::c_void;
use std::time::Duration;

use rf_objc::{CGFloat, Id, YES, class, msg};
use rf_util::time::Instant;

use crate::mime;

#[link(name = "Foundation", kind = "framework")]
#[cfg_attr(target_os = "ios", allow(dead_code))]
unsafe extern "C" {
    pub static NSDefaultRunLoopMode: Id;
    /// The default mode and the modes of the system's own loops (a window
    /// is resized, a menu is open, a scroll view tracks a finger).
    pub static NSRunLoopCommonModes: Id;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    pub static kCAGravityTopLeft: Id;
    /// The clock of `CADisplayLink` times, in seconds.
    pub fn CACurrentMediaTime() -> f64;
}

/// `CAFrameRateRange` (QuartzCore, macOS 14, iOS 15): the frame rates a
/// display link asks for, in frames per second. Passed by value.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CAFrameRateRange {
    pub minimum: f32,
    pub maximum: f32,
    pub preferred: f32,
}

/// `CFRunLoopSourceContext` (version 0): a run loop source that another
/// thread signals. Only `info` and `perform` are used.
#[repr(C)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub struct CFRunLoopSourceContext {
    pub version: isize,
    pub info: *mut c_void,
    pub retain: *const c_void,
    pub release: *const c_void,
    pub copy_description: *const c_void,
    pub equal: *const c_void,
    pub hash: *const c_void,
    pub schedule: *const c_void,
    pub cancel: *const c_void,
    pub perform: Option<unsafe extern "C" fn(info: *const c_void)>,
}

// (the run loop calls after `CFRunLoopStop` drive the iOS backend's wait)
#[link(name = "CoreFoundation", kind = "framework")]
#[cfg_attr(target_os = "macos", allow(dead_code))]
unsafe extern "C" {
    pub static kCFRunLoopDefaultMode: *const c_void;
    pub static kCFRunLoopCommonModes: *const c_void;
    pub fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    pub fn CFRelease(obj: *const c_void);
    /// The run loop of the calling thread (not retained).
    pub fn CFRunLoopGetCurrent() -> *const c_void;
    /// The run loop of the main thread (not retained).
    pub fn CFRunLoopGetMain() -> *const c_void;
    /// Makes the innermost run of `run_loop` return.
    pub fn CFRunLoopStop(run_loop: *const c_void);
    /// Runs the run loop of this thread in `mode` for at most `seconds`.
    /// With `return_after_source_handled` it returns after one source
    /// was handled.
    pub fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source_handled: u8) -> i32;
    pub fn CFRunLoopWakeUp(run_loop: *const c_void);
    pub fn CFRunLoopSourceCreate(allocator: *const c_void, order: isize, context: *mut CFRunLoopSourceContext) -> *const c_void;
    pub fn CFRunLoopAddSource(run_loop: *const c_void, source: *const c_void, mode: *const c_void);
    pub fn CFRunLoopSourceSignal(source: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub static kCGColorSpaceSRGB: *const c_void;
    pub fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    pub fn CGColorSpaceRelease(space: *const c_void);
    pub fn CGDataProviderCreateWithCFData(data: *const c_void) -> *const c_void;
    pub fn CGDataProviderRelease(provider: *const c_void);
    pub fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
        provider: *const c_void,
        decode: *const CGFloat,
        should_interpolate: bool,
        intent: i32,
    ) -> *const c_void;
    pub fn CGImageRelease(image: *const c_void);
}

/// `kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little`: the
/// bytes B, G, R, A, which is 0xAARRGGBB on a little-endian CPU.
#[cfg_attr(target_os = "ios", allow(dead_code))]
pub const BITMAP_BGRA_PREMULTIPLIED: u32 = 2 | (2 << 12);
/// `kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little`: the same
/// bytes with alpha ignored (window frames are opaque).
pub const BITMAP_BGRX: u32 = 6 | (2 << 12);

/// Runs layer changes without Core Animation's implicit animations (a
/// resized layer would fade and slide otherwise).
///
/// # Safety
/// Main thread.
pub unsafe fn without_animation(f: impl FnOnce()) {
    // SAFETY: CATransaction class methods; begin and commit pair up.
    unsafe {
        msg![(); class!("CATransaction"), "begin"];
        msg![(); class!("CATransaction"), "setDisableActions:", YES];
        f();
        msg![(); class!("CATransaction"), "commit"];
    }
}

/// A `CGImage` (owned; release with `CGImageRelease`) of tightly packed
/// 0xAARRGGBB pixels. The pixels are copied. `bitmap_info` says how alpha
/// is read.
///
/// # Safety
/// `pixels` holds at least `width * height` pixels.
pub unsafe fn cg_image(pixels: &[u32], width: u32, height: u32, bitmap_info: u32) -> *const c_void {
    debug_assert!(pixels.len() >= width as usize * height as usize);
    let bytes = width as usize * height as usize * 4;
    // SAFETY: `pixels` holds `bytes` bytes; CoreFoundation copies them. The
    // image retains the provider, the provider retains the data.
    unsafe {
        let data = CFDataCreate(std::ptr::null(), pixels.as_ptr().cast(), bytes as isize);
        let provider = CGDataProviderCreateWithCFData(data);
        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        let image = CGImageCreate(width as usize, height as usize, 8, 32, width as usize * 4, space, bitmap_info, provider, std::ptr::null(), false, 0);
        CGColorSpaceRelease(space);
        CGDataProviderRelease(provider);
        CFRelease(data);
        image
    }
}

/// Packs the rows of a frame with a `stride` larger than its `width`, as
/// CoreGraphics wants them. A tight frame is given back as it is.
pub fn tight_rows(pixels: &[u32], width: u32, height: u32, stride: u32) -> std::borrow::Cow<'_, [u32]> {
    if stride == width {
        std::borrow::Cow::Borrowed(&pixels[..width as usize * height as usize])
    } else {
        std::borrow::Cow::Owned(pixels.chunks(stride as usize).take(height as usize).flat_map(|row| &row[..width as usize]).copied().collect())
    }
}

/// The frame rates to ask a display link for: the screen's own rate
/// (`screen_fps`, 0: not known, then up to 120), at most `max_fps`
/// (`RF_MAX_FPS`). The minimum is 80 where the screen can do more (a
/// ProMotion screen then does not drop to 60 or lower), else the maximum.
pub fn rate_range(screen_fps: u32, max_fps: Option<u32>) -> CAFrameRateRange {
    let screen = if screen_fps > 0 { screen_fps } else { 120 };
    let max = max_fps.map_or(screen, |cap| cap.min(screen)) as f32;
    CAFrameRateRange { minimum: max.min(80.0), maximum: max, preferred: max }
}

/// What a display link callback tells: when the frame it starts will be on
/// the screen (as an `Instant`), the link's interval when it is known,
/// and how far ahead of now that is in seconds (for the log).
///
/// # Safety
/// `link` is the live `CADisplayLink` of the callback; main thread.
pub unsafe fn link_times(link: Id, now: Instant) -> (Instant, Option<Duration>, f64, f64) {
    // SAFETY: the system gives the live link. The times are seconds of the
    // clock that `CACurrentMediaTime` reads.
    let (target, duration, media_now) = unsafe { (msg![f64; link, "targetTimestamp"], msg![f64; link, "duration"], CACurrentMediaTime()) };
    let ahead = target - media_now;
    let shown = if ahead >= 0.0 { now + Duration::from_secs_f64(ahead.min(1.0)) } else { now.checked_sub(Duration::from_secs_f64((-ahead).min(1.0))).unwrap_or(now) };
    let known = duration.is_finite() && duration > 0.0;
    (shown, known.then(|| Duration::from_secs_f64(duration.min(1.0))), duration, ahead)
}

/// When a wait must end at the latest while the app waits for a frame
/// event of a display link: just after the link's next callback. The
/// callback ends the wait by itself; this deadline is for the case that
/// it does not, so that a frame event never waits in the queue for the
/// callback after (that halves the frame rate). `last`: when the last
/// callback came and the link's interval.
pub fn link_due(last: (Instant, Duration), now: Instant) -> Instant {
    let (last, interval) = last;
    // A little after the expected callback (callbacks come a little
    // early or late). While a callback is late, look every millisecond
    // for half an interval; then wait for the one after.
    let margin = Duration::from_micros(1500);
    let step = Duration::from_millis(1);
    let n = (now.saturating_duration_since(last).as_nanos() / interval.as_nanos().max(1)).clamp(1, u32::MAX as u128) as u32;
    for k in [n, n + 1] {
        let expected = last + interval * k;
        if now < expected + margin {
            return expected + margin;
        }
        if now < expected + interval / 2 {
            return now + step;
        }
    }
    now + interval
}

/// The MIME type for a pasteboard type (a UTI). `None` for types we do
/// not read. The same names on macOS (`NSPasteboard`) and iOS
/// (`UIPasteboard`).
pub fn mime_for(pasteboard_type: &str) -> Option<&str> {
    Some(match pasteboard_type {
        "public.utf8-plain-text" | "public.plain-text" | "public.text" => mime::TEXT,
        "public.html" => mime::HTML,
        // Most Mac apps copy images as TIFF; we hand them out as PNG.
        "public.png" | "public.tiff" => mime::PNG,
        "public.file-url" | "public.url" => mime::URI_LIST,
        // A MIME type written by a renderfi app.
        other if other.contains('/') => other,
        _ => return None,
    })
}

/// The pasteboard type (a UTI) for a MIME type. Other MIME types are used
/// as they are, so two renderfi apps can exchange their own formats.
pub fn uti_for(mime_type: &str) -> &str {
    use crate::same_mime;
    if same_mime(mime_type, mime::TEXT) {
        "public.utf8-plain-text"
    } else if same_mime(mime_type, mime::HTML) {
        "public.html"
    } else if same_mime(mime_type, mime::PNG) {
        "public.png"
    } else if same_mime(mime_type, mime::URI_LIST) {
        "public.file-url"
    } else {
        mime_type
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_and_uti_go_both_ways() {
        for m in [mime::TEXT, mime::HTML, mime::PNG, mime::URI_LIST, "application/x-mine"] {
            assert_eq!(mime_for(uti_for(m)), Some(m));
        }
        assert_eq!(mime_for("public.tiff"), Some(mime::PNG));
        assert_eq!(mime_for("com.apple.something"), None);
    }

    #[test]
    fn the_rate_range_follows_the_screen_and_the_cap() {
        assert_eq!(rate_range(120, None), CAFrameRateRange { minimum: 80.0, maximum: 120.0, preferred: 120.0 });
        assert_eq!(rate_range(60, None), CAFrameRateRange { minimum: 60.0, maximum: 60.0, preferred: 60.0 });
        assert_eq!(rate_range(0, Some(30)), CAFrameRateRange { minimum: 30.0, maximum: 30.0, preferred: 30.0 });
    }

    #[test]
    fn the_link_deadline_is_just_after_the_next_callback() {
        let t0 = Instant::now();
        let iv = Duration::from_millis(10);
        // right after a callback: the next one, plus the margin
        assert_eq!(link_due((t0, iv), t0 + Duration::from_millis(1)), t0 + iv + Duration::from_micros(1500));
        // a callback is a little late: look again in a millisecond
        assert_eq!(link_due((t0, iv), t0 + Duration::from_millis(12)), t0 + Duration::from_millis(13));
    }

    #[test]
    fn tight_rows_drop_the_padding() {
        let px = [1, 2, 9, 3, 4, 9];
        assert_eq!(&*tight_rows(&px, 2, 2, 3), &[1, 2, 3, 4]);
        assert_eq!(&*tight_rows(&px[..4], 2, 2, 2), &[1, 2, 9, 3]);
    }
}
