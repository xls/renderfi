//! Helpers shared by the rf-image tests.
#![allow(dead_code)]

use rf_image::{DecodeOptions, ImageBuf, Registry, Source};

pub fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Decode with the standard registry; `name` gives the extension.
pub fn still(bytes: &[u8], name: &str) -> ImageBuf {
    Registry::standard()
        .decode(&Source::from_bytes(bytes, Some(name.into())), &DecodeOptions::default())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Like [`still`] with other options.
pub fn still_with(bytes: &[u8], name: &str, opts: &DecodeOptions) -> ImageBuf {
    Registry::standard().decode(&Source::from_bytes(bytes, Some(name.into())), opts).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Like [`still`], with HDR values cut at 1.0 instead of tone mapped.
pub fn still_clip(bytes: &[u8], name: &str) -> ImageBuf {
    let mut opts = DecodeOptions::default();
    opts.tone_map = rf_image::ToneMap::Clip;
    still_with(bytes, name, &opts)
}

/// Decode keeping deep samples.
pub fn deep(bytes: &[u8], name: &str) -> rf_image::DeepImage {
    Registry::standard()
        .decode_deep(&Source::from_bytes(bytes, Some(name.into())), &DecodeOptions::default())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Straight-alpha [r, g, b, a] at (x, y).
pub fn px(img: &ImageBuf, x: u32, y: u32) -> [u8; 4] {
    img.rgba(x, y)
}

pub fn assert_near(got: [u8; 4], want: [u8; 4], tol: u8, what: &str) {
    for i in 0..4 {
        assert!(got[i].abs_diff(want[i]) <= tol, "{what}: got {got:?}, want {want:?}");
    }
}

/// CRC-32 (IEEE) as PNG uses it.
pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for part in parts {
        for &b in *part {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
    }
    !crc
}

/// A zlib stream holding `data` in stored deflate blocks.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(65535).collect() };
    for (i, c) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let len = c.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&[0, 0, 0, 0]); // Adler-32 is not checked
    out
}

/// One PNG chunk with length and CRC.
pub fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v.extend_from_slice(&crc32(&[kind, body]).to_be_bytes());
    v
}

/// A PNG file from IHDR fields, extra chunks before IDAT, and filtered
/// scanlines (filter bytes included).
pub fn png_file(w: u32, h: u32, depth: u8, color: u8, extra: &[Vec<u8>], raw: &[u8]) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[depth, color, 0, 0, 0]);
    v.extend(png_chunk(b"IHDR", &ihdr));
    for c in extra {
        v.extend_from_slice(c);
    }
    v.extend(png_chunk(b"IDAT", &zlib_stored(raw)));
    v.extend(png_chunk(b"IEND", &[]));
    v
}

/// A minimal little-endian EXIF block holding only an orientation tag.
pub fn exif_orientation(value: u16) -> Vec<u8> {
    let mut v = b"Exif\0\0II*\0".to_vec();
    v.extend_from_slice(&8u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&274u16.to_le_bytes());
    v.extend_from_slice(&3u16.to_le_bytes());
    v.extend_from_slice(&1u32.to_le_bytes());
    v.extend_from_slice(&value.to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    v
}

/// A JPEG with an APP1 EXIF segment holding `orientation` after SOI.
pub fn jpeg_with_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
    let exif = exif_orientation(orientation);
    let mut v = jpeg[..2].to_vec();
    v.extend_from_slice(&[0xFF, 0xE1]);
    v.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(&exif);
    v.extend_from_slice(&jpeg[2..]);
    v
}

/// A BMP file from a DIB header, palette or mask bytes, and pixel data.
pub fn bmp_file(dib_header: &[u8], between: &[u8], pixels: &[u8]) -> Vec<u8> {
    let offset = 14 + dib_header.len() + between.len();
    let size = offset + pixels.len();
    let mut v = b"BM".to_vec();
    v.extend_from_slice(&(size as u32).to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0]);
    v.extend_from_slice(&(offset as u32).to_le_bytes());
    v.extend_from_slice(dib_header);
    v.extend_from_slice(between);
    v.extend_from_slice(pixels);
    v
}

/// A BITMAPINFOHEADER (40 bytes).
pub fn bmp_info_header(w: i32, h: i32, bpp: u16, compression: u32, colors: u32) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&w.to_le_bytes());
    v.extend_from_slice(&h.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&bpp.to_le_bytes());
    v.extend_from_slice(&compression.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&2835i32.to_le_bytes());
    v.extend_from_slice(&2835i32.to_le_bytes());
    v.extend_from_slice(&colors.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v
}

/// A BMP palette (BGRX entries) from RGB colors.
pub fn bmp_palette(colors: &[[u8; 3]]) -> Vec<u8> {
    colors.iter().flat_map(|c| [c[2], c[1], c[0], 0]).collect()
}

/// A test pattern, straight RGBA8.
pub fn pattern(w: u32, h: u32, with_alpha: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = (x * 255 / w.max(2).saturating_sub(1).max(1)) as u8;
            let g = (y * 255 / h.max(2).saturating_sub(1).max(1)) as u8;
            let b = ((x * 7 + y * 13) % 256) as u8;
            let a = if with_alpha { ((x * 31 + y * 17) % 256) as u8 } else { 255 };
            v.extend_from_slice(&[r, g, b, a]);
        }
    }
    v
}

/// Premultiply straight RGBA8 into 0xAARRGGBB the way the decoders do.
pub fn premul(p: [u8; 4]) -> u32 {
    let a = p[3] as u32;
    let m = |c: u8| (c as u32 * a + 127) / 255;
    a << 24 | m(p[0]) << 16 | m(p[1]) << 8 | m(p[2])
}

/// Premultiplied pixels must be within `tol` of `want` (straight RGBA8).
pub fn assert_pixels(img: &rf_image::ImageBuf, want: &[u8], tol: u32, what: &str) {
    assert_eq!(img.pixels().len() * 4, want.len(), "{what}: size");
    for (i, (&got, w)) in img.pixels().iter().zip(want.as_chunks::<4>().0).enumerate() {
        let w = premul([w[0], w[1], w[2], w[3]]);
        for s in [0, 8, 16, 24] {
            let (g, e) = ((got >> s) & 255, (w >> s) & 255);
            assert!(g.abs_diff(e) <= tol, "{what}: pixel {i}: got {got:08X}, want {w:08X}");
        }
    }
}

/// The 16-bit sample gen.py wrote at (x, y) for channel `ch`.
pub fn sample16(x: u32, y: u32, ch: u32) -> u32 {
    ((x * 37 + y * 91 + ch * 53) * 2179) % 65536
}

/// Display P3 colorants adapted to D50, as an ICC file stores them (one
/// XYZ per primary).
pub const P3_D50: [[f64; 3]; 3] = [[0.515_1, 0.241_2, -0.001_1], [0.292_0, 0.692_2, 0.041_9], [0.157_0, 0.066_6, 0.784_1]];
/// The sRGB colorants adapted to D50.
pub const SRGB_D50: [[f64; 3]; 3] = [[0.436_1, 0.222_5, 0.013_9], [0.385_1, 0.716_9, 0.097_1], [0.143_1, 0.060_6, 0.714_2]];

/// The sRGB transfer curve as a 1024-entry ICC `curv` table.
pub fn srgb_curve_table() -> Vec<u16> {
    (0..1024)
        .map(|i| {
            let x = i as f64 / 1023.0;
            let v = if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
            (v * 65535.0).round() as u16
        })
        .collect()
}

/// A matrix/TRC ICC profile with these colorants and one curve for all
/// channels: a `para` gamma when `gamma` is given, else a `curv` table.
pub fn icc_profile(cols: [[f64; 3]; 3], gamma: Option<f64>, table: &[u16]) -> Vec<u8> {
    let fx = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
    let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for (sig, c) in [(*b"rXYZ", cols[0]), (*b"gXYZ", cols[1]), (*b"bXYZ", cols[2])] {
        let mut b = b"XYZ \0\0\0\0".to_vec();
        c.iter().for_each(|&v| b.extend_from_slice(&fx(v)));
        tags.push((sig, b));
    }
    let curve = match gamma {
        Some(g) => {
            let mut b = b"para\0\0\0\0\0\0\0\0".to_vec();
            b.extend_from_slice(&fx(g));
            b
        }
        None => {
            let mut b = b"curv\0\0\0\0".to_vec();
            b.extend_from_slice(&(table.len() as u32).to_be_bytes());
            table.iter().for_each(|v| b.extend_from_slice(&v.to_be_bytes()));
            b
        }
    };
    for sig in [*b"rTRC", *b"gTRC", *b"bTRC"] {
        tags.push((sig, curve.clone()));
    }
    let mut out = vec![0u8; 128];
    out[12..16].copy_from_slice(b"mntr");
    out[16..20].copy_from_slice(b"RGB ");
    out[20..24].copy_from_slice(b"XYZ ");
    out[36..40].copy_from_slice(b"acsp");
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    let mut body = Vec::new();
    let base = 132 + 12 * tags.len();
    for (sig, b) in &tags {
        out.extend_from_slice(sig);
        out.extend_from_slice(&((base + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(b.len() as u32).to_be_bytes());
        body.extend_from_slice(b);
        body.resize(body.len().div_ceil(4) * 4, 0);
    }
    out.extend(body);
    let n = out.len() as u32;
    out[..4].copy_from_slice(&n.to_be_bytes());
    out
}
