//! WebP tests. The files and their reference images (libwebp output, via
//! magick and ffmpeg) are made by tests/data/gen_webp.py.

mod common;

use common::*;
use rf_image::{DecodeOptions, ImageBuf, Registry, Source};
use std::panic::{AssertUnwindSafe, catch_unwind};

const FILES: [&str; 9] = [
    "ll_photo.webp",
    "ll_alpha.webp",
    "ll_pal2.webp",
    "ll_pal4.webp",
    "ll_pal16.webp",
    "lossy.webp",
    "lossy_alpha.webp",
    "anim_ll.webp",
    "anim_lossy.webp",
];

/// Every channel of the premultiplied pixels within `tol`; returns the
/// largest difference.
fn compare(got: &ImageBuf, want: &ImageBuf, tol: u32, what: &str) -> u32 {
    assert_eq!((got.width(), got.height()), (want.width(), want.height()), "{what}: size");
    let mut worst = 0;
    for (i, (&g, &w)) in got.pixels().iter().zip(want.pixels()).enumerate() {
        for s in [0, 8, 16, 24] {
            let d = ((g >> s) & 255).abs_diff((w >> s) & 255);
            worst = worst.max(d);
            assert!(d <= tol, "{what}: pixel ({}, {}): got {g:08X}, want {w:08X}", i as u32 % want.width(), i as u32 / want.width());
        }
    }
    worst
}

fn reference(name: &str) -> ImageBuf {
    let png = name.replace(".webp", "_ref.png");
    still(&data(&png), &png)
}

#[test]
fn lossless_matches_libwebp_exactly() {
    for name in ["ll_photo.webp", "ll_alpha.webp", "ll_pal2.webp", "ll_pal4.webp", "ll_pal16.webp"] {
        let img = still(&data(name), name);
        compare(&img, &reference(name), 0, name);
    }
}

#[test]
fn lossy_matches_libwebp() {
    for name in ["lossy.webp", "lossy_alpha.webp"] {
        let img = still(&data(name), name);
        let worst = compare(&img, &reference(name), 2, name);
        eprintln!("{name}: largest difference {worst}");
    }
}

#[test]
fn animations_match_libwebp() {
    let reg = Registry::standard();
    // libwebp blends frames with straight alpha and an approximate
    // division; our canvas blends premultiplied pixels exactly, so blended
    // pixels may differ by 1.
    for (name, tol) in [("anim_ll.webp", 1), ("anim_lossy.webp", 2)] {
        let bytes = data(name);
        let src = Source::from_bytes(&bytes, Some(name.into()));
        let opts = DecodeOptions::default();
        let anim = reg.decode_animated(&src, &opts).unwrap();
        assert_eq!((anim.width, anim.height, anim.frames.len()), (24, 20, 4), "{name}");
        assert_eq!(anim.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 50, 0, 70]);
        assert_eq!(anim.loop_count, if name == "anim_ll.webp" { 3 } else { 0 });
        let strip = reference(name);
        for (i, f) in anim.frames.iter().enumerate() {
            let px = strip.pixels()[i * 24 * 20..(i + 1) * 24 * 20].to_vec();
            compare(&f.image, &ImageBuf::new(24, 20, px).unwrap(), tol, &format!("{name} frame {i}"));
        }
        // A still decode gives the first frame; rewinding starts again.
        assert_eq!(still(&bytes, name), anim.frames[0].image);
        let mut dec = reg.animation(&src, &opts).unwrap();
        assert_eq!(dec.frame_count(), 4);
        for _ in 0..3 {
            dec.next_frame().unwrap();
        }
        dec.rewind().unwrap();
        assert_eq!(dec.next_frame().unwrap().unwrap().image, anim.frames[0].image);
    }
}

#[test]
fn probe_reads_the_header() {
    let reg = Registry::standard();
    for (name, w, h, alpha) in [("ll_photo.webp", 32, 24, false), ("ll_alpha.webp", 24, 24, true), ("lossy.webp", 40, 30, false), ("lossy_alpha.webp", 36, 26, true), ("anim_ll.webp", 24, 20, true)] {
        let bytes = data(name);
        let m = reg.probe(&Source::from_bytes(&bytes, None)).unwrap();
        assert_eq!((m.width, m.height, m.format, m.has_alpha), (w, h, "webp", alpha), "{name}");
    }
}

#[test]
fn still_files_are_one_frame_animations() {
    let bytes = data("ll_photo.webp");
    let anim = Registry::standard().decode_animated(&Source::from_bytes(&bytes, None), &DecodeOptions::default()).unwrap();
    assert_eq!(anim.frames.len(), 1);
}

#[test]
fn exif_orientation_is_applied() {
    // Wrap the lossless image in a VP8X file with an EXIF chunk.
    let file = data("ll_photo.webp");
    let vp8l = &file[12..];
    let exif = exif_orientation(6);
    let mut body = b"VP8X".to_vec();
    body.extend_from_slice(&10u32.to_le_bytes());
    body.extend_from_slice(&[0x08, 0, 0, 0, 31, 0, 0, 23, 0, 0]);
    body.extend_from_slice(vp8l);
    body.extend_from_slice(b"EXIF");
    body.extend_from_slice(&(exif.len() as u32).to_le_bytes());
    body.extend_from_slice(&exif);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend(body);
    let upright = still(&file, "a.webp");
    let turned = still(&out, "b.webp");
    assert_eq!((turned.width(), turned.height()), (24, 32));
    // Rotated 90 degrees clockwise: the top-left pixel comes from the
    // bottom-left of the stored image.
    assert_eq!(turned.pixels()[0], upright.pixels()[23 * 32]);
}

#[test]
fn every_prefix_fails_cleanly() {
    let reg = Registry::standard();
    let p = reg.decoder_by_id("webp").unwrap();
    for name in FILES {
        let file = data(name);
        for cut in 0..file.len() {
            let src = Source::from_bytes(&file[..cut], Some(name.into()));
            let r = catch_unwind(AssertUnwindSafe(|| p.decode(&src, &DecodeOptions::default())));
            assert!(r.expect("no panic").is_err(), "{name} cut at {cut} decoded");
        }
    }
}

#[test]
fn cancel_stops_the_decode() {
    let opts = DecodeOptions::default();
    opts.cancel.cancel();
    let bytes = data("ll_photo.webp");
    let p = rf_image::decoders::WebpDecoder;
    use rf_image::DecoderProvider;
    assert!(matches!(p.decode(&Source::from_bytes(&bytes, None), &opts), Err(rf_image::Error::Cancelled)));
}
