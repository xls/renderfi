//! Decoding at the size an image is shown at (`DecodeOptions::target`):
//! the size is the cover size, JPEG scales in the inverse DCT and comes
//! close to a full decode scaled down, other formats are scaled after.
//!
//! The sizes and pixel hashes are kept in `tests/golden/decode_at_size.txt`
//! (a golden: on a change the new text goes to `out/`; `RF_BLESS=1`
//! stores it).

mod common;

use common::*;
use rf_image::resize::{cover_size, downscale};
use rf_image::{DecodeOptions, ImageBuf, Registry, Source};

/// A photo-like test picture: soft gradients, a few hard edges and fine
/// detail, made here so no large file is stored.
fn picture(w: u32, h: u32) -> ImageBuf {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            // rings as a triangle wave (no sin: the same bits everywhere)
            let d = ((x - 0.4) * (x - 0.4) + (y - 0.5) * (y - 0.5)).sqrt() * 3.0;
            let ring = (d - d.floor() - 0.5).abs() * 2.0;
            let r = (255.0 * (0.2 + 0.6 * x + 0.2 * ring)) as u32;
            let g = (255.0 * (0.3 + 0.5 * y * ring)) as u32;
            let b = if x > 0.7 && y < 0.3 { 230 } else { (255.0 * (0.6 - 0.4 * y)) as u32 };
            0xFF00_0000 | (r.min(255) << 16) | (g.min(255) << 8) | b.min(255)
        })
        .collect();
    ImageBuf::new(w, h, px).unwrap()
}

fn decode_at(bytes: &[u8], name: &str, target: Option<(u32, u32)>) -> ImageBuf {
    let mut opts = DecodeOptions::default();
    opts.target = target;
    Registry::standard().decode(&Source::from_bytes(bytes, Some(name.into())), &opts).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// FNV-1a over the pixels.
fn hash(img: &ImageBuf) -> u64 {
    img.pixels().iter().flat_map(|p| p.to_le_bytes()).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// Mean absolute difference per channel.
fn mean_error(a: &ImageBuf, b: &ImageBuf) -> f64 {
    assert_eq!((a.width(), a.height()), (b.width(), b.height()));
    let sum: u64 = a.pixels().iter().zip(b.pixels()).map(|(&p, &q)| (0..4).map(|s| ((p >> (s * 8)) & 255).abs_diff((q >> (s * 8)) & 255) as u64).sum::<u64>()).sum();
    sum as f64 / (a.pixels().len() * 4) as f64
}

#[test]
fn decode_at_size_matches_full_decode_scaled_down() {
    let photo = picture(640, 480);
    let files: Vec<(String, Vec<u8>)> = vec![
        ("photo-420.jpg".into(), rf_image::jpeg::encode(&photo, 75).unwrap()),
        ("photo-444.jpg".into(), rf_image::jpeg::encode(&photo, 95).unwrap()),
        ("photo.bmp".into(), {
            let mut out = Vec::new();
            let enc = Registry::standard();
            enc.encoder_by_id("bmp").unwrap().encode(&photo, &Default::default(), &mut out).unwrap();
            out
        }),
        ("g420.jpg".into(), data("g420.jpg")),
        ("g422.jpg".into(), data("g422.jpg")),
        ("g440.jpg".into(), data("g440.jpg")),
        ("ggray.jpg".into(), data("ggray.jpg")),
        ("gprog.jpg".into(), data("gprog.jpg")),
        ("grst.jpg".into(), data("grst.jpg")),
        ("tarith.jpg".into(), data("tarith.jpg")),
        ("c2d8i.png".into(), data("c2d8i.png")),
    ];
    let mut golden = String::new();
    for (name, bytes) in &files {
        let full = decode_at(bytes, name, None);
        let (w, h) = (full.width(), full.height());
        for target in [(w / 2, h / 2), (w / 4, h / 4), (w / 8, h / 8), (w / 3, 0), (0, h / 5), (37, 37), (w * 2, h * 2)] {
            let img = decode_at(bytes, name, Some(target));
            let want = cover_size(w, h, target);
            assert_eq!((img.width(), img.height()), want, "{name} at {target:?}");
            // close to the full decode scaled down (JPEG decodes from
            // fewer frequencies; the rest is the same filter)
            let err = mean_error(&img, &downscale(&full, want.0, want.1));
            // (the small test files hold a texture with colour detail finer
            // than their 4:2:0 chroma: at 1/8 of 48 x 32 pixels the two
            // ways of filtering that chroma differ more)
            let limit = if name.starts_with("photo") { 2.0 } else { 10.0 };
            assert!(err < limit, "{name} at {target:?}: mean error {err:.2}");
            golden += &format!("{name} {}x{} -> {}x{} {:016x}\n", target.0, target.1, want.0, want.1, hash(&img));
        }
    }
    let path = format!("{}/tests/golden/decode_at_size.txt", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("RF_BLESS").is_some() {
        std::fs::write(&path, &golden).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != golden {
        let out = format!("{}/../../out/decode_at_size.txt", env!("CARGO_MANIFEST_DIR"));
        let _ = std::fs::create_dir_all(format!("{}/../../out", env!("CARGO_MANIFEST_DIR")));
        let _ = std::fs::write(&out, &golden);
        let line = golden.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(0);
        panic!("decode_at_size.txt differs at line {}: {:?} (new text in {out}; RF_BLESS=1 stores it)", line + 1, golden.lines().nth(line));
    }
}

#[test]
fn jpeg_scales_in_the_inverse_dct() {
    // a 1/8 decode of a large picture takes far less memory and time than
    // a full one; check it is the DCT path by the size it gives before
    // the registry's last step (the provider itself)
    let file = rf_image::jpeg::encode(&picture(800, 600), 80).unwrap();
    let dec = rf_image::decoders::JpegDecoder;
    let src = Source::from_bytes(&file, None);
    let mut opts = DecodeOptions::default();
    for (target, want) in [((100, 75), (100, 75)), ((101, 75), (200, 150)), ((400, 300), (400, 300)), ((401, 1), (800, 600)), ((0, 0), (800, 600))] {
        opts.target = Some(target);
        let img = rf_image::DecoderProvider::decode(&dec, &src, &opts).unwrap();
        assert_eq!((img.width(), img.height()), want, "{target:?}");
    }
}
