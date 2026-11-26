//! Colour management (ICC profiles, the PNG colour chunks) and deep
//! (16-bit) output.

mod common;

use common::*;
use rf_image::{ColorMode, DecodeOptions, DeepFormat, Profile};

/// A 2 x 1 RGB PNG: a mid green and white, with extra chunks.
fn rgb_png(extra: &[Vec<u8>]) -> Vec<u8> {
    png_file(2, 1, 8, 2, extra, &[0, 100, 180, 100, 255, 255, 255])
}

fn iccp(icc: &[u8]) -> Vec<u8> {
    let mut body = b"profile\0\0".to_vec();
    body.extend(zlib_stored(icc));
    png_chunk(b"iCCP", &body)
}

fn raw() -> DecodeOptions {
    let mut o = DecodeOptions::default();
    o.color = ColorMode::Raw;
    o
}

#[test]
fn icc_profiles_parse() {
    let srgb = Profile::from_icc(&icc_profile(SRGB_D50, None, &srgb_curve_table())).unwrap();
    assert!(srgb.is_srgb());
    let p3 = Profile::from_icc(&icc_profile(P3_D50, None, &srgb_curve_table())).unwrap();
    assert!(!p3.is_srgb());
    let gamma = Profile::from_icc(&icc_profile(SRGB_D50, Some(2.2), &[])).unwrap();
    assert!(!gamma.is_srgb());
    // other colour spaces, and every cut, give None without a panic
    let good = icc_profile(P3_D50, Some(2.2), &[]);
    let mut cmyk = good.clone();
    cmyk[16..20].copy_from_slice(b"CMYK");
    assert!(Profile::from_icc(&cmyk).is_none());
    for cut in 0..good.len() {
        let _ = Profile::from_icc(&good[..cut]);
    }
    // colorants that cannot be inverted
    assert!(Profile::from_icc(&icc_profile([[0.0; 3]; 3], Some(2.2), &[])).is_none());
}

#[test]
fn png_iccp_is_converted_to_srgb() {
    let file = rgb_png(&[iccp(&icc_profile(P3_D50, None, &srgb_curve_table()))]);
    let img = still(&file, "p3.png");
    let [r, g, b, _] = px(&img, 0, 0);
    assert!(r < 100 && g > 180 && b < 100, "P3 green is more saturated in sRGB: {r} {g} {b}");
    assert_eq!(px(&img, 1, 0), [255, 255, 255, 255]);
    // raw values on request
    assert_eq!(px(&still_with(&file, "p3.png", &raw()), 0, 0), [100, 180, 100, 255]);
    // an sRGB profile, and a broken one, leave the pixels alone
    let srgb = rgb_png(&[iccp(&icc_profile(SRGB_D50, None, &srgb_curve_table()))]);
    assert_eq!(px(&still(&srgb, "s.png"), 0, 0), [100, 180, 100, 255]);
    let broken = rgb_png(&[png_chunk(b"iCCP", b"x\0\0garbage")]);
    assert_eq!(px(&still(&broken, "b.png"), 0, 0), [100, 180, 100, 255]);
}

#[test]
fn png_gama_chrm_and_srgb_chunks() {
    let gama = |g: u32| png_chunk(b"gAMA", &g.to_be_bytes());
    // gamma 1.0: stored values are linear, so they get brighter
    let lin = still(&rgb_png(&[gama(100_000)]), "g.png");
    assert_eq!(px(&lin, 0, 0)[0], 168);
    // the sRGB chunk wins over gAMA
    let srgb = rgb_png(&[png_chunk(b"sRGB", &[0]), gama(100_000)]);
    assert_eq!(px(&still(&srgb, "s.png"), 0, 0), [100, 180, 100, 255]);
    // gAMA 1/2.2 (what most files write) is shown as sRGB
    assert_eq!(px(&still(&rgb_png(&[gama(45455)]), "a.png"), 0, 0), [100, 180, 100, 255]);
    // cHRM with sRGB primaries and gamma 1/2.2: no change either
    let chrm = |c: [u32; 8]| png_chunk(b"cHRM", &c.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>());
    let srgb_chrm = chrm([31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000]);
    assert_eq!(px(&still(&rgb_png(&[gama(45455), srgb_chrm]), "c.png"), 0, 0), [100, 180, 100, 255]);
    // Adobe RGB primaries (a wider green): the green gets more saturated
    let adobe = chrm([31270, 32900, 64000, 33000, 21000, 71000, 15000, 6000]);
    let [r, g, b, _] = px(&still(&rgb_png(&[gama(45455), adobe]), "d.png"), 0, 0);
    assert!(r < 100 && g >= 180 && b < 100, "{r} {g} {b}");
    assert_eq!(px(&still_with(&rgb_png(&[gama(100_000)]), "g.png", &raw()), 0, 0)[0], 100);
}

#[test]
fn png_16_bit_deep_output() {
    for (name, color) in [("c0d16i.png", 0), ("c2d16i.png", 2), ("c4d16.png", 4), ("c6d16.png", 6)] {
        let img = deep(&data(name), name);
        assert_eq!(img.format(), DeepFormat::Rgba16, "{name}");
        let (w, h) = (img.width(), img.height());
        for y in 0..h {
            for x in 0..w {
                let s = |ch| sample16(x, y, ch) as u16;
                let want = match color {
                    0 => [s(0), s(0), s(0), 65535],
                    2 => [s(0), s(1), s(2), 65535],
                    4 => [s(0), s(0), s(0), s(1)],
                    _ => [s(0), s(1), s(2), s(3)],
                };
                let i = ((y * w + x) * 4) as usize;
                assert_eq!(img.samples()[i..i + 4], want, "{name} at ({x}, {y})");
            }
        }
    }
    // 8-bit files come back widened
    let img = deep(&data("c2d8i.png"), "c2d8i.png");
    assert_eq!(img.format(), DeepFormat::Rgba16);
    assert_eq!(img.samples()[0] % 257, 0);
}
