//! TIFF decoding. The files in data/tiff_*.tif were made with ImageMagick
//! from data/tiff_big.png (20 x 18) and data/tiff_small.png (10 x 7); each
//! must decode to exactly the pixels ImageMagick wrote. 16-bit results are
//! checked against hashes of ImageMagick's own 16-bit decoding.

mod common;

use common::*;
use rf_image::{DeepFormat, Error, Orientation, Registry, Source};

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3))
}

fn tif(name: &str) -> rf_image::ImageBuf {
    still(&data(name), name)
}

/// `img` must have exactly the pixels of the reference PNG.
fn same_as(img: &rf_image::ImageBuf, png: &str) {
    let want = tif(png);
    assert_eq!((img.width(), img.height()), (want.width(), want.height()), "{png}");
    for y in 0..img.height() {
        for x in 0..img.width() {
            assert_eq!(px(img, x, y), px(&want, x, y), "{png} at ({x}, {y})");
        }
    }
    assert_eq!(img.pixels(), want.pixels(), "{png}");
}

#[test]
fn rgb_and_rgba_match_imagemagick() {
    // 8-bit RGBA, unassociated alpha, 16 x 16 tiles, Deflate + predictor
    same_as(&tif("tiff_tile_rgba8.tif"), "tiff_big.png");
    // 16-bit tiles and planar 16-bit data reduce to the same 8-bit pixels
    same_as(&tif("tiff_tile_rgba16.tif"), "tiff_big.png");
    same_as(&tif("tiff_planar16.tif"), "tiff_small.png");
}

#[test]
fn palette_and_gray() {
    same_as(&tif("tiff_pal4.tif"), "tiff_pal.png"); // 4-bit palette, PackBits
    // 8-bit RGB of the same pixels: big endian, strips of 3 rows, LZW + predictor
    same_as(&tif("tiff_rgb8_lzw_be.tif"), "tiff_pal.png");
    // 2-bit WhiteIsZero. ImageMagick reads this file inverted (0 as black);
    // the reference comes from libvips (libtiff), which follows the spec.
    same_as(&tif("tiff_gray2.tif"), "tiff_gray2.png");
    same_as(&tif("tiff_mono.tif"), "tiff_mono.png"); // 1-bit, PackBits
}

#[test]
fn orientation_tag_is_applied() {
    // Orientation 6 (right-top): shown turned 90 degrees clockwise, as
    // ImageMagick's -auto-orient does.
    let img = tif("tiff_orient.tif");
    let upright = rf_image::apply_orientation(tif("tiff_rgb8_lzw_be.tif"), Orientation::Rotate90).unwrap();
    assert_eq!((img.width(), img.height()), (7, 10));
    assert_eq!(img, upright);
    let meta = Registry::standard().probe(&Source::from_bytes(&data("tiff_orient.tif"), None)).unwrap();
    assert_eq!((meta.width, meta.height, meta.orientation, meta.format), (7, 10, Orientation::Rotate90, "tiff"));
}

#[test]
fn sixteen_bit_deep_output() {
    for (name, want) in [("tiff_tile_rgba16.tif", 0x4AB5_0FE2_249E_6859u64), ("tiff_planar16.tif", 0x7589_B40B_9242_D4DC)] {
        let img = deep(&data(name), name);
        assert_eq!(img.format(), DeepFormat::Rgba16, "{name}");
        assert_eq!(fnv(img.samples().iter().flat_map(|s| s.to_le_bytes())), want, "{name}");
    }
    // 8-bit files have no deep data: the registry widens the 8-bit image.
    let img = deep(&data("tiff_rgb8_lzw_be.tif"), "a.tif");
    assert_eq!(img.samples()[3], 65535);
}

#[test]
fn float_with_float_predictor() {
    // The same values as the 16-bit file, stored as 32-bit floats.
    let f = deep(&data("tiff_float32.tif"), "f.tif");
    let i = deep(&data("tiff_planar16.tif"), "i.tif");
    assert_eq!(f.format(), DeepFormat::RgbaF16);
    for (k, (a, b)) in f.samples().iter().zip(i.samples()).enumerate() {
        let want = if k % 4 == 3 { 0x3C00 } else { rf_image::f32_to_f16(*b as f32 / 65535.0) };
        assert!(a.abs_diff(want) <= 1, "sample {k}: {a:04X} {want:04X}");
    }
    // 8-bit output goes through the float path (values in 0..1: no tone map).
    let img = tif("tiff_float32.tif");
    assert_eq!(img, f.to_image(rf_image::ToneMap::default()).unwrap());
}

/// A little-endian TIFF: one strip of `data` with the given entries
/// (tag, type, values) after the image data.
fn make_tiff(entries: &[(u16, u16, Vec<u32>)], data: &[u8]) -> Vec<u8> {
    let mut v = b"II*\0".to_vec();
    let ifd_at = 8 + data.len() as u32;
    v.extend_from_slice(&ifd_at.to_le_bytes());
    v.extend_from_slice(data);
    let mut extra = Vec::new();
    let extra_at = ifd_at + 2 + 12 * entries.len() as u32 + 4;
    let mut ifd = (entries.len() as u16).to_le_bytes().to_vec();
    for (tag, typ, vals) in entries {
        let bytes: Vec<u8> = vals.iter().flat_map(|&x| if *typ == 3 { (x as u16).to_le_bytes().to_vec() } else { x.to_le_bytes().to_vec() }).collect();
        ifd.extend_from_slice(&tag.to_le_bytes());
        ifd.extend_from_slice(&typ.to_le_bytes());
        ifd.extend_from_slice(&(vals.len() as u32).to_le_bytes());
        if bytes.len() <= 4 {
            let mut b = bytes.clone();
            b.resize(4, 0);
            ifd.extend_from_slice(&b);
        } else {
            ifd.extend_from_slice(&(extra_at + extra.len() as u32).to_le_bytes());
            extra.extend_from_slice(&bytes);
        }
    }
    ifd.extend_from_slice(&0u32.to_le_bytes());
    v.extend(ifd);
    v.extend(extra);
    v
}

fn basic(w: u32, h: u32, bits: u32, spp: u32, photometric: u32, len: u32) -> Vec<(u16, u16, Vec<u32>)> {
    vec![
        (256, 4, vec![w]),
        (257, 4, vec![h]),
        (258, 3, vec![bits; spp as usize]),
        (259, 3, vec![1]),
        (262, 3, vec![photometric]),
        (273, 4, vec![8]),
        (277, 3, vec![spp]),
        (279, 4, vec![len]),
    ]
}

#[test]
fn cmyk() {
    let px = [0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 0, 128, 255, 0];
    let file = make_tiff(&basic(4, 1, 8, 4, 5, 16), &px);
    let img = still(&file, "c.tif");
    assert_eq!(img.rgba(0, 0), [255, 255, 255, 255]);
    assert_eq!(img.rgba(1, 0), [0, 255, 255, 255]);
    assert_eq!(img.rgba(2, 0), [0, 0, 0, 255]);
    assert_eq!(img.rgba(3, 0), [255, 127, 0, 255]);
}

#[test]
fn associated_alpha() {
    // ExtraSamples = 1: the colour is stored premultiplied.
    let mut e = basic(2, 1, 8, 4, 2, 8);
    e.push((338, 3, vec![1]));
    let file = make_tiff(&e, &[100, 50, 0, 200, 0, 0, 0, 0]);
    let img = still(&file, "a.tif");
    assert_eq!(img.pixels(), &[0xC864_3200, 0]);
    // The 16-bit copy (made from the 8-bit image) and real 16-bit data
    // come out with straight alpha.
    let mut e = basic(1, 1, 16, 4, 2, 8);
    e.push((338, 3, vec![1]));
    let px16: Vec<u8> = [25700u16, 12850, 0, 51400].iter().flat_map(|v| v.to_le_bytes()).collect();
    let d = deep(&make_tiff(&e, &px16), "a.tif");
    assert_eq!(d.samples(), &[32768, 16384, 0, 51400]);
}

#[test]
fn hostile_files_fail_cleanly() {
    let reg = Registry::standard();
    let decode = |b: &[u8]| reg.decode(&Source::from_bytes(b, Some("x.tif".into())), &Default::default());
    // Huge size with almost no data: refused before allocating.
    let file = make_tiff(&basic(60000, 60000, 16, 4, 2, 4), &[0; 4]);
    assert!(decode(&file).is_err());
    // Strip outside the file.
    let mut e = basic(2, 2, 8, 1, 1, 4);
    e[5].2 = vec![1 << 30];
    assert!(decode(&make_tiff(&e, &[0; 4])).is_err());
    // Unknown compression (JPEG) and BigTIFF say Unsupported.
    let mut e = basic(2, 2, 8, 1, 1, 4);
    e[3].2 = vec![7];
    assert!(matches!(decode(&make_tiff(&e, &[0; 4])), Err(Error::Unsupported(_))));
    assert!(matches!(decode(b"II+\0\x08\0\0\0\0\0\0\0\0\0\0\0"), Err(Error::Unsupported(_))));
    // A good file decodes; all its prefixes fail without panicking.
    let good = make_tiff(&basic(2, 2, 8, 1, 1, 4), &[0, 85, 170, 255]);
    assert_eq!(decode(&good).unwrap().rgba(1, 1), [255, 255, 255, 255]);
}

#[test]
fn every_prefix_of_every_tiff_fails_cleanly() {
    let reg = Registry::standard();
    let dir = format!("{}/tests/data", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> =
        std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tif")).collect();
    names.sort();
    assert!(names.len() >= 9);
    for name in names {
        let file = data(&name);
        for cut in 0..file.len() {
            let src = Source::from_bytes(&file[..cut], Some(name.clone().into()));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reg.decoder_by_id("tiff").unwrap().decode(&src, &Default::default())));
            assert!(r.is_ok(), "{name} cut at {cut} panicked");
        }
    }
}
