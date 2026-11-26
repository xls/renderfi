//! BC6H and BC7 textures in DDS files.
//!
//! bc7.dds holds 8 random blocks of each BC7 mode (62 x 15 texels, so the
//! last block column and row are cut). Its hash comes from ImageMagick's
//! decoder. bc6h_u.dds and bc6h_s.dds hold two random blocks of each BC6H
//! mode and the four reserved modes; their hashes come from the independent
//! reference decoder data/bc6h_ref.py.

mod common;

use common::*;
use rf_image::{DeepFormat, f16_to_f32};

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3))
}

#[test]
fn bc7_matches_imagemagick() {
    let img = still(&data("bc7.dds"), "bc7.dds");
    assert_eq!((img.width(), img.height()), (62, 15));
    let hash = fnv(img.pixels().iter().flat_map(|p| p.to_le_bytes()));
    assert_eq!(hash, 0xF3AE_E39E_20A3_B9C0);
    // The first two texels, as ImageMagick gives them.
    assert_eq!(px(&img, 0, 0), [0x94, 0x57, 0x46, 0xFF]);
    assert_eq!(px(&img, 1, 0), [0x58, 0x80, 0xD3, 0xFF]);
}

#[test]
fn bc7_reserved_mode_is_transparent() {
    let mut dds = data("bc7.dds");
    let at = 148;
    dds[at..at + 16].fill(0);
    let img = still(&dds, "a.dds");
    assert_eq!(px(&img, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&img, 3, 3), [0, 0, 0, 0]);
}

#[test]
fn bc6h_matches_reference() {
    for (name, want) in [("bc6h_u.dds", 0xEF81_BA90_84DF_0608u64), ("bc6h_s.dds", 0xA3DE_C769_88C4_589C)] {
        let deep = deep(&data(name), name);
        assert_eq!((deep.width(), deep.height(), deep.format()), (30, 15, DeepFormat::RgbaF16), "{name}");
        assert_eq!(fnv(deep.samples().iter().flat_map(|s| s.to_le_bytes())), want, "{name}");
    }
    // The first texel of each file, from the reference.
    let u = deep(&data("bc6h_u.dds"), "u.dds");
    assert_eq!(&u.samples()[..4], &[12384, 6308, 8478, 0x3C00]);
    let s = deep(&data("bc6h_s.dds"), "s.dds");
    assert_eq!(&s.samples()[..4], &[20439, 23696, 15469, 0x3C00]);
}

#[test]
fn bc6h_goes_through_the_float_path() {
    // 8-bit output is the deep image tone mapped, like other float formats.
    for name in ["bc6h_u.dds", "bc6h_s.dds"] {
        let bytes = data(name);
        let deep = deep(&bytes, name);
        let img = still(&bytes, name);
        assert_eq!(deep.to_image(rf_image::ToneMap::default()).unwrap(), img, "{name}");
        // Signed blocks hold negative values: they show as black.
        let has_negative = deep.samples().iter().any(|&v| f16_to_f32(v) < 0.0);
        assert_eq!(has_negative, name == "bc6h_s.dds");
    }
}
