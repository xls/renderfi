//! Fuzz-style test: valid files of every format are mutated at random
//! (fixed seed, so runs repeat) and decoded. Each decoder must return an
//! image or an error: never panic, hang or read out of bounds. Providers
//! are called directly, without the registry's panic guard.

mod common;

use common::*;
use rf_image::{DecodeOptions, Registry, Source};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// xorshift64*: small, fast and the same everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    match rng.below(10) {
        // cut the file short
        0 => v.truncate(rng.below(v.len())),
        // repeat a slice somewhere else
        1 => {
            let a = rng.below(v.len());
            let n = rng.below(64).min(v.len() - a);
            let at = rng.below(v.len());
            let piece = v[a..a + n].to_vec();
            v.splice(at..at, piece);
        }
        // remove a slice
        2 => {
            let a = rng.below(v.len());
            let n = rng.below(32).min(v.len() - a);
            v.drain(a..a + n);
        }
        // set a header byte to an extreme value
        3 => {
            let i = rng.below(v.len().min(64));
            v[i] = [0, 1, 0x7F, 0x80, 0xFF][rng.below(5)];
        }
        // overwrite a few random bytes
        _ => {
            for _ in 0..1 + rng.below(8) {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
        }
    }
    v
}

/// Seed files: every fixture in tests/data (a new format's fixtures are
/// fuzzed by just adding them) plus small hand-made files of the other formats.
fn seeds() -> Vec<(String, Vec<u8>)> {
    let dir = format!("{}/tests/data", env!("CARGO_MANIFEST_DIR"));
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| ![".py", ".sh", ".md"].iter().any(|e| n.ends_with(e)))
        .map(|n| (n.clone(), data(&n)))
        .collect();
    out.sort();
    let pal = bmp_palette(&[[0, 0, 0], [250, 0, 0], [0, 0, 250]]);
    let rle = [3, 1, 0, 0, 0, 2, 1, 0, 0, 3, 2, 1, 2, 0, 0, 1];
    out.push(("rle.bmp".into(), bmp_file(&bmp_info_header(4, 2, 8, 1, 3), &pal, &rle)));
    let masks: Vec<u8> = [0xF800u32, 0x07E0, 0x001F].iter().flat_map(|m| m.to_le_bytes()).collect();
    out.push(("f.bmp".into(), bmp_file(&bmp_info_header(3, -2, 16, 3, 0), &masks, &[0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0])));
    let mut tga = vec![0u8, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 32, 0x28];
    tga.extend_from_slice(&[0x82, 10, 20, 30, 128, 0x00, 1, 2, 3, 255]);
    out.push(("a.tga".into(), tga));
    let mut qoi = b"qoif".to_vec();
    qoi.extend_from_slice(&3u32.to_be_bytes());
    qoi.extend_from_slice(&2u32.to_be_bytes());
    qoi.extend_from_slice(&[4, 0, 0xFF, 9, 8, 7, 100, 0xC1, 0x55, 0x80 | 36, 0x88, 0x05, 0, 0, 0, 0, 0, 0, 0, 1]);
    out.push(("a.qoi".into(), qoi));
    let mut hdr = b"#?RGBE\n\n+Y 2 +X 8\n".to_vec();
    for row in 0..2u8 {
        hdr.extend_from_slice(&[2, 2, 0, 8, 128 + 8, 64 * (row + 1), 8, 0, 16, 32, 48, 64, 80, 96, 112, 128 + 8, 0, 128 + 8, 129]);
    }
    out.push(("a.hdr".into(), hdr));
    let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\0\x02\0\0\0\x02\0\x08\0\x03".to_vec();
    psd.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    psd.extend_from_slice(&[0, 2, 0, 2, 0, 2, 0, 2, 0, 2, 0, 2, 0xFF, 7, 0xFF, 8, 0xFF, 9, 0xFF, 10, 0xFF, 11, 0xFF, 12]);
    out.push(("a.psd".into(), psd));
    let mut dds = b"DDS ".to_vec();
    let mut h = [0u32; 31];
    (h[0], h[1], h[2], h[3], h[18], h[19], h[20]) = (124, 0x1007, 4, 4, 32, 4, u32::from_le_bytes(*b"DXT5"));
    dds.extend(h.iter().flat_map(|x| x.to_le_bytes()));
    dds.extend_from_slice(&[255, 0, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24, 0x00, 0xF8, 0x1F, 0x00, 0x55, 0, 0xAA, 0]);
    out.push(("a.dds".into(), dds));
    let png = png_file(2, 2, 8, 6, &[], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 4, 1, 1, 1, 1, 2, 2, 2, 2]);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend(png);
    out.push(("a.ico".into(), ico));
    out
}

#[test]
fn mutated_files_never_panic() {
    let reg = Registry::standard();
    // RF_FUZZ_ITERS and RF_FUZZ_SEED run a longer or different fuzz locally.
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("RF_FUZZ_ITERS").unwrap_or(400);
    let mut rng = Rng(env("RF_FUZZ_SEED").unwrap_or(0x5EED_1234_ABCD_0001) | 1);
    let opts = DecodeOptions::default();
    let mut decoded = 0;
    let mut runs = 0;
    for (name, seed) in seeds() {
        // The seed itself must decode.
        let src = Source::from_bytes(&seed, Some(name.clone().into()));
        let p = reg.decoder_for(&src).unwrap_or_else(|| panic!("{name}: no decoder"));
        p.decode(&src, &opts).unwrap_or_else(|e| panic!("{name}: seed does not decode: {e}"));
        for i in 0..iters {
            let bytes = mutate(&mut rng, &seed);
            let src = Source::from_bytes(&bytes, Some(name.clone().into()));
            // Every decoder that would be asked for this file.
            for p in reg.candidates(&src) {
                runs += 1;
                let r = catch_unwind(AssertUnwindSafe(|| p.decode(&src, &opts)));
                match r {
                    Ok(Ok(img)) => {
                        assert_eq!(img.pixels().len(), (img.width() * img.height()) as usize);
                        decoded += 1;
                    }
                    Ok(Err(_)) => {}
                    Err(_) => panic!("{name}: mutation {i} panicked in {}: {bytes:02X?}", p.id()),
                }
                // the deep and animated paths of the same file
                let r = catch_unwind(AssertUnwindSafe(|| {
                    if let Ok(Some(img)) = p.decode_deep(&src, &opts) {
                        assert_eq!(img.samples().len(), (img.width() * img.height() * 4) as usize);
                    }
                    if let Ok(Some(mut anim)) = p.decode_animation(&src, &opts) {
                        for _ in 0..64 {
                            match anim.next_frame() {
                                Ok(Some(f)) => assert_eq!((f.image.width(), f.image.height()), (anim.width(), anim.height())),
                                _ => break,
                            }
                        }
                    }
                }));
                assert!(r.is_ok(), "{name}: mutation {i} panicked in {} (deep or animation): {bytes:02X?}", p.id());
            }
        }
    }
    // Most mutations of image data still decode (to wrong pixels).
    assert!(decoded > runs / 10, "decoded {decoded} of {runs}");
}

#[test]
fn every_prefix_fails_cleanly() {
    // All truncations of a few files, including the empty file.
    let reg = Registry::standard();
    for name in ["g420.jpg", "gprog.jpg", "c3d4i.png", "c6d16.png", "anim.gif", "anim.png"] {
        let file = data(name);
        for cut in 0..file.len() {
            let src = Source::from_bytes(&file[..cut], Some(name.into()));
            for p in reg.decoders() {
                let r = catch_unwind(AssertUnwindSafe(|| p.decode(&src, &DecodeOptions::default())));
                assert!(r.is_ok(), "{name} cut at {cut} panicked in {}", p.id());
            }
        }
    }
}
