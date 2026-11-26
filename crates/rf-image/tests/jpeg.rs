//! JPEG: arithmetic coding, 12-bit samples and ICC profiles (files made by
//! tests/data/gen_jpeg.py).

mod common;

use common::*;
use rf_image::{ColorMode, DecodeOptions, DeepFormat, ImageBuf};

/// The texture gen_jpeg.py encodes, in 0..maxval.
fn texture(x: u32, y: u32, maxval: u32) -> [u32; 3] {
    let r = (x * 6 + (x * y * 7) % 37).min(255);
    let g = (y * 9 + ((x + 3) * (y + 5) * 13) % 41).min(255);
    let b = ((x * x + 3 * y * y) * 5) % 256;
    [r, g, b].map(|v| v * maxval / 255)
}

/// Mean absolute error of an 8-bit decode against the texture.
fn texture_error(img: &ImageBuf) -> f64 {
    let (w, h) = (img.width(), img.height());
    let mut sum = 0u64;
    for y in 0..h {
        for x in 0..w {
            let p = px(img, x, y);
            let t = texture(x, y, 255);
            sum += (0..3).map(|c| (p[c] as i64 - t[c] as i64).unsigned_abs()).sum::<u64>();
        }
    }
    sum as f64 / (w * h * 3) as f64
}

#[test]
fn arithmetic_coding_gives_the_same_pixels() {
    // jpegtran keeps the coefficients: only the entropy coding differs.
    // (The texture has fine colour detail that 4:2:0 loses: the error to
    // the formula is large, but the decode is within 2 of djpeg.)
    let reference = still(&data("tex.jpg"), "tex.jpg");
    assert!(texture_error(&reference) < 30.0, "{}", texture_error(&reference));
    for name in ["tarith.jpg", "tarithp.jpg"] {
        assert_eq!(still(&data(name), name), reference, "{name}");
    }
}

#[test]
fn twelve_bit_samples() {
    let base = still(&data("t12.jpg"), "t12.jpg");
    assert!(texture_error(&base) < 30.0, "{}", texture_error(&base));
    assert_eq!(still(&data("t12ap.jpg"), "t12ap.jpg"), base, "progressive arithmetic 12-bit");
    // the deep decode keeps the 12 bits
    let d = deep(&data("t12.jpg"), "t12.jpg");
    assert_eq!(d.format(), DeepFormat::Rgba16);
    let (w, h) = (d.width(), d.height());
    let mut sum = 0f64;
    for y in 0..h {
        for x in 0..w {
            let v = d.rgba_f32(x, y);
            let t = texture(x, y, 4095);
            sum += (0..3).map(|c| (v[c] as f64 * 4095.0 - t[c] as f64).abs()).sum::<f64>();
        }
    }
    let err = sum / (w * h * 3) as f64;
    assert!(err < 30.0 * 16.0, "12-bit error {err}");
    // the deep image has steps an 8-bit one cannot have
    assert!(d.samples().iter().any(|&s| s % 257 != 0));
}

#[test]
fn icc_profile_from_app2_chunks() {
    // ticc.jpg is tex.jpg with a Display P3 style profile in three APP2
    // chunks, stored out of order
    let plain = still(&data("tex.jpg"), "tex.jpg");
    let mut raw = DecodeOptions::default();
    raw.color = ColorMode::Raw;
    assert_eq!(still_with(&data("ticc.jpg"), "ticc.jpg", &raw), plain);
    let converted = still(&data("ticc.jpg"), "ticc.jpg");
    assert_ne!(converted, plain);
    // a wider gamut: saturated colours get more saturated in sRGB
    let (mut wider, mut n) = (0, 0);
    for y in 0..plain.height() {
        for x in 0..plain.width() {
            let (a, b) = (px(&plain, x, y), px(&converted, x, y));
            let spread = |p: [u8; 4]| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
            if spread(a) > 60 {
                n += 1;
                wider += (spread(b) >= spread(a)) as u32;
            }
        }
    }
    assert!(wider * 10 >= n * 9, "{wider} of {n}");
}
