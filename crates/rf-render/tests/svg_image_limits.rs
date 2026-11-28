//! The pictures inside an SVG (`<image href="data:...">`) and the memory
//! they take: each file is decoded once, and all of them together have a
//! pixel limit (docs/security.md).

use rf_image::{EncodeOptions, ImageBuf, Registry};
use rf_render::svg::Picture;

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

fn png(w: u32, h: u32, color: u32) -> Vec<u8> {
    let img = ImageBuf::new(w, h, vec![color; (w * h) as usize]).unwrap();
    Registry::standard().encode(&img, "png", &EncodeOptions::default()).unwrap()
}

const ONE_IMAGE: u64 = 64 * 64 * 4;

/// The pictures inside one SVG have a pixel limit together, not only each
/// one alone: a picture that would pass it is left out, the others show.
#[test]
fn the_images_of_one_svg_share_a_pixel_limit() {
    let (a, b) = (png(64, 64, 0xFF20_4060), png(64, 64, 0xFF60_4020));
    let text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><image width=\"1\" height=\"1\" href=\"data:image/png;base64,{}\"/><image width=\"1\" height=\"1\" href=\"data:image/png;base64,{}\"/></svg>",
        base64(&a),
        base64(&b)
    );
    let svg = rf_svg::parse(&text).unwrap();
    let all = Picture::new(&svg).memory_bytes();
    assert!(all >= 2 * ONE_IMAGE, "{all}");
    // room for one of the two
    let limited = Picture::with_pixel_limit(&svg, 64 * 64 + 100).memory_bytes();
    assert!((ONE_IMAGE..2 * ONE_IMAGE).contains(&limited), "{limited}");
    // room for none
    let none = Picture::with_pixel_limit(&svg, 100).memory_bytes();
    assert!(none < ONE_IMAGE, "{none}");
}

/// The copies of one image that `<use>` makes are decoded once and count
/// once in `memory_bytes`.
#[test]
fn memory_bytes_counts_a_shared_image_once() {
    let file = png(64, 64, 0xFF20_4060);
    let text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><image id=\"i\" width=\"1\" height=\"1\" href=\"data:image/png;base64,{}\"/></defs>{}</svg>",
        base64(&file),
        "<use href=\"#i\"/>".repeat(50)
    );
    let bytes = Picture::parse(&text).unwrap().memory_bytes();
    assert!((ONE_IMAGE..2 * ONE_IMAGE).contains(&bytes), "{bytes}");
}

/// A picture that cannot be decoded is left out; the rest of the SVG shows.
#[test]
fn a_broken_image_inside_an_svg_is_left_out() {
    let text = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><image id=\"i\" width=\"1\" height=\"1\" href=\"data:image/png;base64,iVBORw==\"/><use href=\"#i\"/><rect width=\"5\" height=\"5\"/></svg>";
    let picture = Picture::parse(text).unwrap();
    assert!(picture.memory_bytes() < ONE_IMAGE);
}
