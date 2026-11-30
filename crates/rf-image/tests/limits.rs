//! Decompression bombs: tiny files whose headers claim huge images. With
//! `DecodeOptions::max_pixels` they fail before memory is taken.

use rf_image::{DecodeOptions, Error, Registry, Source};
use std::path::PathBuf;
use rf_util::time::Instant;

fn limited() -> DecodeOptions {
    let mut o = DecodeOptions::default();
    o.max_pixels = Some(1 << 20);
    o
}

/// Every way a player opens a file: all must refuse it, fast.
fn refused(name: &str, bytes: &[u8]) {
    let reg = Registry::standard();
    let src = Source::from_bytes(bytes, Some(PathBuf::from(name)));
    let t = Instant::now();
    let still = reg.decode(&src, &limited());
    assert!(matches!(still, Err(Error::TooLarge { .. })), "{name}: decode gave {:?}", still.map(|i| (i.width(), i.height())));
    assert!(reg.load(&src, &limited()).is_err(), "{name}: load");
    assert!(reg.decode_animated(&src, &limited()).is_err(), "{name}: decode_animated");
    assert!(t.elapsed().as_millis() < 500, "{name}: refused without the work ({:?})", t.elapsed());
}

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}
fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

#[test]
fn bmp_rle_claims_a_billion_pixels() {
    let mut f = b"BM".to_vec();
    f.extend(le32(60));
    f.extend([0; 4]);
    f.extend(le32(58)); // where the pixels start
    f.extend(le32(40));
    f.extend(le32(65535)); // width
    f.extend(le32(16384)); // height
    f.extend(le16(1));
    f.extend(le16(8));
    f.extend(le32(1)); // RLE8
    f.extend([0; 12]);
    f.extend(le32(1)); // one color
    f.extend(le32(0));
    f.extend([0, 0, 0, 0]); // the palette
    f.extend([0, 1]); // end of bitmap
    refused("bomb.bmp", &f);
}

#[test]
fn tga_header_only() {
    let mut f = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    f.extend(le16(65535));
    f.extend(le16(16384));
    f.extend([24, 0]);
    refused("bomb.tga", &f);
}

#[test]
fn psd_header_only() {
    let mut f = b"8BPS".to_vec();
    f.extend([0, 1]);
    f.extend([0; 6]);
    f.extend([0, 3]); // channels
    f.extend(16384u32.to_be_bytes());
    f.extend(65535u32.to_be_bytes());
    f.extend([0, 8, 0, 3]); // depth 8, RGB
    f.extend([0; 12]); // three empty sections
    f.extend([0, 0]); // raw
    refused("bomb.psd", &f);
}

#[test]
fn animated_webp_canvas() {
    let mut body = b"WEBPVP8X".to_vec();
    body.extend(le32(10));
    body.extend([0x02, 0, 0, 0]); // animation
    body.extend(&le32(65534)[..3]); // canvas width - 1
    body.extend(&le32(16383)[..3]); // canvas height - 1
    body.extend(b"ANMF");
    body.extend(le32(0));
    let mut f = b"RIFF".to_vec();
    f.extend(le32(body.len() as u32));
    f.extend(body);
    let reg = Registry::standard();
    let src = Source::from_bytes(&f, None);
    let t = Instant::now();
    assert!(reg.load(&src, &limited()).is_err());
    assert!(reg.decode(&src, &limited()).is_err());
    assert!(reg.animation(&src, &limited()).is_err());
    assert!(t.elapsed().as_millis() < 500, "refused without a 4 GiB canvas ({:?})", t.elapsed());
}

#[test]
fn tiff_tile_far_larger_than_the_image() {
    // a 1 x 1 image with one 65536 x 65536 tile: no limit is needed to refuse it
    let entry = |tag: u16, ty: u16, value: u32| {
        let mut e = Vec::new();
        e.extend(le16(tag));
        e.extend(le16(ty));
        e.extend(le32(1));
        e.extend(le32(value));
        e
    };
    let mut f = b"II*\0".to_vec();
    f.extend(le32(8));
    let entries = [
        entry(256, 4, 1),     // width
        entry(257, 4, 1),     // height
        entry(258, 3, 8),     // bits per sample
        entry(259, 3, 1),     // no compression
        entry(262, 3, 1),     // black is zero
        entry(277, 3, 1),     // samples per pixel
        entry(322, 4, 65536), // tile width
        entry(323, 4, 65536), // tile height
        entry(324, 4, 134),   // tile offset: the last byte
        entry(325, 4, 1),     // tile byte count
    ];
    f.extend(le16(entries.len() as u16));
    for e in &entries {
        f.extend(e);
    }
    f.extend(le32(0));
    f.push(7);
    assert_eq!(f.len(), 135);
    let t = Instant::now();
    let r = Registry::standard().decode(&Source::from_bytes(&f, None), &DecodeOptions::default());
    match r {
        Err(e) => assert!(e.to_string().contains("tile size"), "{e}"),
        Ok(_) => panic!("the file was decoded"),
    }
    assert!(t.elapsed().as_millis() < 500);
}

#[test]
fn the_limit_is_per_call() {
    // a real small image decodes with and without the limit, on one thread
    let mut qoi = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    qoi.extend_from_slice(&[0xFE, 9, 9, 9, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    let reg = Registry::standard();
    let src = Source::from_bytes(&qoi, None);
    let mut tiny = DecodeOptions::default();
    tiny.max_pixels = Some(5);
    assert!(matches!(reg.decode(&src, &tiny), Err(Error::TooLarge { width: 3, height: 2 })));
    assert!(reg.decode(&src, &DecodeOptions::default()).is_ok(), "the limit of one call does not stay");
    tiny.max_pixels = Some(6);
    assert!(reg.decode(&src, &tiny).is_ok());
}
