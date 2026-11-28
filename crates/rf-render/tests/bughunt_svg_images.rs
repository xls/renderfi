//! Bug hunt: images inside an SVG and the memory they take.

use rf_image::{EncodeOptions, ImageBuf, Registry};
use rf_render::svg::Picture;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Track;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Track {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new > l.size() {
            let live = LIVE.fetch_add(new - l.size(), Ordering::Relaxed) + new - l.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        } else {
            LIVE.fetch_sub(l.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Track = Track;

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { T[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// BUG: one image inside an SVG may have 16 million pixels
/// (`MAX_IMAGE_PIXELS` in rf-render/src/svg.rs), but nothing limits how
/// many images one SVG has or what they take together. `<use>` copies an
/// `<image>` like any shape, each copy counts as one item, and the item
/// limit is 100000. `Picture::new` decodes every copy on its own, on the
/// thread that adds the SVG (the UI thread for `<svg src>`), and keeps all
/// of them.
///
/// Here a text of about 1 KB with one 128 x 128 PNG and three levels of
/// `<use>` makes 2000 images: 131 MB of pixels. With a PNG of 4096 x 4096
/// (a few KB of file, 64 MB of pixels) and 100000 copies the same text
/// asks for 6400 GB. A document's limits `image_pixels` and
/// `decoded_bytes` do not see it either.
#[test]
#[ignore = "bug: an SVG multiplies an embedded image without a memory limit"]
fn use_cannot_multiply_an_embedded_image_without_end() {
    let (w, h) = (128u32, 128u32);
    let img = ImageBuf::new(w, h, vec![0xFF20_4060; (w * h) as usize]).unwrap();
    let png = Registry::standard().encode(&img, "png", &EncodeOptions::default()).unwrap();
    let ten = |id: &str, of: &str, n: usize| format!("<g id=\"{id}\">{}</g>", format!("<use href=\"#{of}\"/>").repeat(n));
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><image id=\"i\" width=\"1\" height=\"1\" href=\"data:image/png;base64,{}\"/>{}{}</defs>{}</svg>",
        base64(&png),
        ten("a", "i", 10),
        ten("b", "a", 10),
        ten("c", "b", 20),
    );
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let picture = Picture::parse(&svg).unwrap();
    let peak = PEAK.load(Ordering::Relaxed) - base;
    let kept = LIVE.load(Ordering::Relaxed) - base;
    drop(picture);
    eprintln!("svg text: {} bytes (the PNG is {} bytes); peak {} MiB, kept {} MiB", svg.len(), png.len(), peak >> 20, kept >> 20);
    // one image inside an SVG may take 64 MiB (16 million pixels); the
    // whole picture of a 1 KB text should not take more than that
    assert!(kept <= 64 << 20, "a {} byte SVG keeps {} MiB of decoded images", svg.len(), kept >> 20);
}
