//! Every format decodes to the expected pixels. The TGA, ICO, HDR, PSD,
//! DDS and BMP cases are ported from pandite's tests.

mod common;

use common::*;
use rf_image::{DecodeOptions, DecoderProvider, EncodeOptions, ImageBuf, Orientation, Registry, Source};

// ---- PNG ---------------------------------------------------------------

fn sample16(x: u32, y: u32, ch: u32) -> u32 {
    ((x * 37 + y * 91 + ch * 53) * 2179) % 65536
}

/// The pixel gen.py wrote at (x, y), straight RGBA8.
fn png_expected(color: u8, depth: u32, trns: bool, x: u32, y: u32) -> [u8; 4] {
    let raw = |x, y, ch| sample16(x, y, ch) >> (16 - depth);
    let to8 = |v: u32| match depth {
        16 => (v >> 8) as u8,
        8 => v as u8,
        d => (v * 255 / ((1 << d) - 1)) as u8,
    };
    match color {
        0 => {
            let hit = trns && raw(x, y, 0) == raw(0, 0, 0);
            let g = to8(raw(x, y, 0));
            if hit { [0, 0, 0, 0] } else { [g, g, g, 255] }
        }
        2 => {
            let hit = trns && (0..3).all(|c| raw(x, y, c) == raw(0, 0, c));
            if hit { [0, 0, 0, 0] } else { [to8(raw(x, y, 0)), to8(raw(x, y, 1)), to8(raw(x, y, 2)), 255] }
        }
        3 => {
            let i = (x + y * 13) % (1 << depth);
            [(i * 7 % 256) as u8, (i * 13 % 256) as u8, (i * 29 % 256) as u8, (i * 17 % 256) as u8]
        }
        4 => {
            let g = to8(raw(x, y, 0));
            [g, g, g, to8(raw(x, y, 1))]
        }
        _ => [to8(raw(x, y, 0)), to8(raw(x, y, 1)), to8(raw(x, y, 2)), to8(raw(x, y, 3))],
    }
}

#[test]
fn png_every_colour_type_depth_and_interlace() {
    let mut cases: Vec<(u8, u32)> = [1, 2, 4, 8, 16].iter().map(|&d| (0, d)).collect();
    cases.extend([(2, 8), (2, 16), (4, 8), (4, 16), (6, 8), (6, 16), (3, 1), (3, 2), (3, 4), (3, 8)]);
    let mut count = 0;
    for (color, depth) in cases {
        for interlace in [false, true] {
            let trns = matches!(color, 0 | 2) && depth >= 8 && !interlace;
            let name = format!("c{color}d{depth}{}{}.png", if interlace { "i" } else { "" }, if trns { "t" } else { "" });
            let img = still(&data(&name), &name);
            assert_eq!((img.width(), img.height()), (13, 11), "{name}");
            let want: Vec<u8> = (0..11).flat_map(|y| (0..13).flat_map(move |x| png_expected(color, depth, trns, x, y))).collect();
            assert_pixels(&img, &want, 1, &name);
            count += 1;
        }
    }
    assert_eq!(count, 30);
}

#[test]
fn png_exif_orientation_is_applied() {
    // 2 x 1 RGB, eXIf orientation 3 (rotate 180).
    let raw = [0u8, 1, 2, 3, 4, 5, 6];
    let exif = png_chunk(b"eXIf", &exif_orientation(3)[6..]);
    let img = still(&png_file(2, 1, 8, 2, &[exif], &raw), "o.png");
    assert_eq!(img.pixels(), &[0xFF04_0506, 0xFF01_0203]);
}

#[test]
fn png_probe_reads_the_header_only() {
    let file = data("c6d8.png");
    let meta = Registry::standard().probe(&Source::from_bytes(&file, None)).unwrap();
    assert_eq!((meta.width, meta.height, meta.format, meta.has_alpha), (13, 11, "png", true));
}

// ---- JPEG --------------------------------------------------------------

/// Max and mean error of a decoded gradient fixture against its formula.
fn gradient_error(img: &ImageBuf, gray: bool) -> (u32, f64) {
    assert_eq!((img.width(), img.height()), (48, 32));
    let (mut max, mut sum) = (0u32, 0u64);
    for y in 0..32 {
        for x in 0..48 {
            let (r, g, b) = (x * 255 / 47, y * 255 / 31, 160);
            let want = if gray {
                // ImageMagick makes gray with Rec. 709 luma
                let l = ((2126 * r + 7152 * g + 722 * b) as f64 / 10000.0).round() as u32;
                [l, l, l]
            } else {
                [r, g, b]
            };
            let got = img.rgba(x, y);
            for c in 0..3 {
                let e = (got[c] as u32).abs_diff(want[c]);
                max = max.max(e);
                sum += e as u64;
            }
            assert_eq!(got[3], 255);
        }
    }
    (max, sum as f64 / (48.0 * 32.0 * 3.0))
}

#[test]
fn jpeg_subsampling_progressive_restart_gray_cmyk() {
    for (name, gray, max_err) in [
        ("g444.jpg", false, 6),
        ("g422.jpg", false, 8),
        ("g420.jpg", false, 8),
        ("g440.jpg", false, 8),
        ("gprog.jpg", false, 8),
        ("grst.jpg", false, 8),
        ("gprogrst.jpg", false, 8),
        ("ggray.jpg", true, 6),
        ("gcmyk.jpg", false, 12),
    ] {
        let img = still(&data(name), name);
        let (max, mean) = gradient_error(&img, gray);
        assert!(max <= max_err && mean < 2.0, "{name}: max error {max}, mean {mean:.2}");
    }
}

#[test]
fn jpeg_exif_orientation_is_applied() {
    let plain = data("g444.jpg");
    let base = still(&plain, "a.jpg");
    for (o, rotated) in [(1u16, false), (3, false), (6, true), (8, true)] {
        let file = jpeg_with_orientation(&plain, o);
        let img = still(&file, "o.jpg");
        let want = rf_image::apply_orientation(base.clone(), Orientation::from_exif(o)).unwrap();
        assert_eq!(img, want, "orientation {o}");
        assert_eq!(img.width() == 32, rotated);
        let meta = Registry::standard().probe(&Source::from_bytes(&file, None)).unwrap();
        assert_eq!((meta.width, meta.height), (img.width(), img.height()));
        assert_eq!(meta.orientation, Orientation::from_exif(o));
    }
    // Rotated 90 degrees clockwise: the left (dark red) edge becomes the top.
    let img = still(&jpeg_with_orientation(&plain, 6), "o.jpg");
    assert!(img.rgba(16, 0)[0] < 20 && img.rgba(16, 47)[0] > 235);
}

// ---- TGA ---------------------------------------------------------------

fn tga(image_type: u8, bits: u8, desc: u8, w: u16, h: u16, map: Option<(u16, u8, &[u8])>, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0u8, u8::from(map.is_some()), image_type];
    let (first, entry_bits, map_bytes) = map.unwrap_or((0, 0, &[]));
    let entries = if entry_bits > 0 { map_bytes.len() / usize::from(entry_bits / 8) } else { 0 };
    v.extend_from_slice(&first.to_le_bytes());
    v.extend_from_slice(&(entries as u16).to_le_bytes());
    v.push(entry_bits);
    v.extend_from_slice(&[0, 0, 0, 0]);
    v.extend_from_slice(&w.to_le_bytes());
    v.extend_from_slice(&h.to_le_bytes());
    v.push(bits);
    v.push(desc);
    v.extend_from_slice(map_bytes);
    v.extend_from_slice(body);
    v
}

#[test]
fn decode_tga() {
    // Uncompressed 24-bit, bottom-up: the first stored row is the bottom row.
    let body = [1, 2, 3, 4, 5, 6, /* top row */ 7, 8, 9, 10, 11, 12];
    let img = still(&tga(2, 24, 0, 2, 2, None, &body), "a.tga");
    assert_eq!(px(&img, 0, 0), [9, 8, 7, 255]);
    assert_eq!(px(&img, 1, 1), [6, 5, 4, 255]);

    // RLE 32-bit top-down with alpha; the run crosses into the second row.
    let body = [0x82, 10, 20, 30, 128, /* raw */ 0x00, 1, 2, 3, 255];
    let img = still(&tga(10, 32, 0x28, 2, 2, None, &body), "b.tga");
    assert_near(px(&img, 0, 0), [30, 20, 10, 128], 1, "rle");
    assert_near(px(&img, 0, 1), [30, 20, 10, 128], 1, "run continues on the next row");
    assert_eq!(px(&img, 1, 1), [3, 2, 1, 255]);

    // Color-mapped 8-bit with a map starting at index 5, right-to-left.
    let map = [0u8, 0, 255, 0, 255, 0];
    let img = still(&tga(1, 8, 0x30, 2, 1, Some((5, 24, &map)), &[5, 6]), "c.tga");
    assert_eq!(px(&img, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&img, 1, 0), [255, 0, 0, 255]);

    // RLE grayscale and 16-bit 5-5-5 with the attribute bit as alpha.
    let img = still(&tga(11, 8, 0x20, 3, 1, None, &[0x82, 77]), "d.tga");
    assert_eq!(px(&img, 2, 0), [77, 77, 77, 255]);
    let mut body = Vec::new();
    body.extend_from_slice(&(0x8000u16 | (31 << 10)).to_le_bytes());
    body.extend_from_slice(&31u16.to_le_bytes());
    let img = still(&tga(2, 16, 0x21, 2, 1, None, &body), "e.tga");
    assert_eq!(px(&img, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&img, 1, 0), [0, 0, 0, 0], "attribute bit clear is transparent");
}

// ---- ICO ---------------------------------------------------------------

fn ico(kind: u16, images: &[(u8, u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (w, h, bits, data) in images {
        v.extend_from_slice(&[*w, *h, 0, 0]);
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, _, _, data) in images {
        v.extend_from_slice(data);
    }
    v
}

#[test]
fn decode_ico() {
    // A 2 x 2 24-bit DIB with an AND mask hiding the top-left pixel.
    let mut dib = bmp_info_header(2, 4, 24, 0, 0);
    dib.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
    dib.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
    dib.extend_from_slice(&[0, 0, 0, 0]);
    dib.extend_from_slice(&[0x80, 0, 0, 0]);
    // A 32 x 32 PNG entry, larger, so it is chosen.
    let big = pattern(32, 32, true);
    let raw: Vec<u8> = big.chunks(32 * 4).flat_map(|row| std::iter::once(0).chain(row.iter().copied())).collect();
    let png = png_file(32, 32, 8, 6, &[], &raw);
    let file = ico(1, &[(2, 2, 24, dib.clone()), (32, 32, 32, png)]);
    let img = still(&file, "a.ico");
    assert_eq!((img.width(), img.height()), (32, 32));
    assert_pixels(&img, &big, 1, "png entry");

    // The DIB alone (as a cursor) uses its mask.
    let img = still(&ico(2, &[(2, 2, 24, dib)]), "a.cur");
    assert_eq!(px(&img, 0, 0)[3], 0, "masked pixel is transparent");
    assert_eq!(px(&img, 1, 0), [255, 255, 255, 255]);
    assert_eq!(px(&img, 0, 1), [255, 0, 0, 255]);
    assert_eq!(px(&img, 1, 1), [0, 255, 0, 255]);

    // 32-bit DIB with real alpha ignores the mask.
    let mut dib = bmp_info_header(1, 2, 32, 0, 0);
    dib.extend_from_slice(&[10, 20, 30, 40]);
    dib.extend_from_slice(&[0x80, 0, 0, 0]);
    let img = still(&ico(1, &[(1, 1, 32, dib)]), "b.ico");
    assert_near(px(&img, 0, 0), [30, 20, 10, 40], 4, "32-bit dib");
}

// ---- HDR ---------------------------------------------------------------

#[test]
fn decode_hdr() {
    // Flat RGBE, 3 x 2: values 1.0 gray, 2.0 red, 0, then 0.5 blue.
    let mut f = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nEXPOSURE=1.0\n\n-Y 2 +X 3\n".to_vec();
    f.extend_from_slice(&[128, 128, 128, 129, 128, 0, 0, 130, 0, 0, 0, 0]);
    f.extend_from_slice(&[0, 0, 128, 128, 64, 64, 64, 129, 255, 255, 255, 136]);
    // Values above 1.0 are tone mapped by default, kept in a deep decode.
    let toned = still(&f, "a.hdr");
    assert!(px(&toned, 1, 0)[0] < 255 && px(&toned, 1, 0)[0] > px(&toned, 0, 0)[0]);
    let d = deep(&f, "a.hdr");
    assert_eq!((d.format(), d.rgba_f32(1, 0), d.rgba_f32(0, 1)), (rf_image::DeepFormat::RgbaF16, [2.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.5, 1.0]));
    let img = still_clip(&f, "a.hdr");
    // Clip: linear values are clamped to 0..1 and encoded as sRGB.
    assert_eq!(px(&img, 0, 0), [255, 255, 255, 255]);
    assert_eq!(px(&img, 1, 0), [255, 0, 0, 255]);
    assert_eq!(px(&img, 2, 0), [0, 0, 0, 255]);
    assert_near(px(&img, 0, 1), [0, 0, 188, 255], 1, "0.5 blue");
    assert_near(px(&img, 1, 1), [188, 188, 188, 255], 1, "0.5 gray");

    // Adaptive RLE scanlines, 8 wide, stored bottom-up (+Y).
    let mut f = b"#?RGBE\n\n+Y 2 +X 8\n".to_vec();
    for row in 0..2u8 {
        f.extend_from_slice(&[2, 2, 0, 8]);
        f.extend_from_slice(&[128 + 8, 64 * (row + 1)]);
        f.push(8);
        f.extend_from_slice(&[0, 16, 32, 48, 64, 80, 96, 112]);
        f.extend_from_slice(&[128 + 8, 0]);
        f.extend_from_slice(&[128 + 8, 129]);
    }
    let img = still_clip(&f, "b.hdr");
    assert_eq!((img.width(), img.height()), (8, 2));
    assert_eq!(px(&img, 0, 0)[0], 255);
    assert_near(px(&img, 0, 1), [188, 0, 0, 255], 1, "0.5 red");
    assert_near(px(&img, 3, 0), [255, 165, 0, 255], 1, "0.375 green");
}

// ---- PSD ---------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn psd(channels: u16, w: u32, h: u32, depth: u16, mode: u16, layer_count: Option<i16>, compression: u16, data: &[u8]) -> Vec<u8> {
    let mut v = b"8BPS".to_vec();
    v.extend_from_slice(&1u16.to_be_bytes());
    v.extend_from_slice(&[0; 6]);
    v.extend_from_slice(&channels.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&depth.to_be_bytes());
    v.extend_from_slice(&mode.to_be_bytes());
    v.extend_from_slice(&0u32.to_be_bytes());
    v.extend_from_slice(&0u32.to_be_bytes());
    match layer_count {
        Some(n) => {
            let mut info = (n as u16).to_be_bytes().to_vec();
            info.extend_from_slice(&[0, 0]);
            let mut section = (info.len() as u32).to_be_bytes().to_vec();
            section.extend(info);
            section.extend_from_slice(&0u32.to_be_bytes());
            v.extend_from_slice(&(section.len() as u32).to_be_bytes());
            v.extend(section);
        }
        None => v.extend_from_slice(&0u32.to_be_bytes()),
    }
    v.extend_from_slice(&compression.to_be_bytes());
    v.extend_from_slice(data);
    v
}

#[test]
fn decode_psd() {
    // RGB 8-bit raw, planar: R plane, G plane, B plane (2 x 1).
    let img = still(&psd(3, 2, 1, 8, 3, None, 0, &[10, 20, 30, 40, 50, 60]), "a.psd");
    assert_eq!(px(&img, 0, 0), [10, 30, 50, 255]);
    assert_eq!(px(&img, 1, 0), [20, 40, 60, 255]);

    // RGBA with merged transparency (negative layer count), RLE compressed.
    let mut data = Vec::new();
    for _ in 0..4 {
        data.extend_from_slice(&2u16.to_be_bytes());
    }
    for v in [200u8, 100, 50, 128] {
        data.extend_from_slice(&[0xFF, v]);
    }
    let img = still(&psd(4, 2, 1, 8, 3, Some(-1), 1, &data), "b.psd");
    assert_near(px(&img, 1, 0), [200, 100, 50, 128], 1, "rgba");
    // Without merged transparency channel 4 is ignored.
    assert_eq!(px(&still(&psd(4, 2, 1, 8, 3, Some(1), 1, &data), "c.psd"), 0, 0), [200, 100, 50, 255]);

    // ZIP compressed (our inflate), 16-bit gray reduced to 8, CMYK.
    let zip = zlib_stored(&[10, 20, 30, 40, 50, 60]);
    let img = still(&psd(3, 2, 1, 8, 3, None, 2, &zip), "z.psd");
    assert_eq!(px(&img, 1, 0), [20, 40, 60, 255]);
    assert_eq!(px(&still(&psd(1, 1, 1, 16, 1, None, 0, &[0x12, 0x34]), "d.psd"), 0, 0), [18, 18, 18, 255]);
    assert_eq!(px(&still(&psd(4, 1, 1, 8, 4, None, 0, &[0, 255, 255, 255]), "e.psd"), 0, 0), [0, 255, 255, 255], "full cyan");

    // 32-bit RGB is linear float: encoded as sRGB.
    let mut data = Vec::new();
    for v in [1.5f32, 0.25, 0.0] {
        data.extend_from_slice(&v.to_be_bytes());
    }
    assert_near(px(&still_clip(&psd(3, 1, 1, 32, 3, None, 0, &data), "f.psd"), 0, 0), [255, 137, 0, 255], 1, "float");
}

// ---- DDS ---------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn dds(w: u32, h: u32, pf_flags: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4], dx10: Option<u32>, data: &[u8]) -> Vec<u8> {
    let mut v = b"DDS ".to_vec();
    let mut hdr = [0u32; 31];
    hdr[0] = 124;
    hdr[1] = 0x1007;
    hdr[2] = h;
    hdr[3] = w;
    hdr[18] = 32;
    hdr[19] = pf_flags;
    hdr[20] = u32::from_le_bytes(*fourcc);
    hdr[21] = bits;
    hdr[22..26].copy_from_slice(&masks);
    hdr[26] = 0x1000;
    for x in hdr {
        v.extend_from_slice(&x.to_le_bytes());
    }
    if let Some(fmt) = dx10 {
        for x in [fmt, 3, 0, 1, 0] {
            v.extend_from_slice(&x.to_le_bytes());
        }
    }
    v.extend_from_slice(data);
    v
}

/// One BC1 block: endpoints red and blue; the first row uses index 1
/// (blue), the others index 0 (red).
fn bc1_block() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0xF800u16.to_le_bytes());
    b.extend_from_slice(&0x001Fu16.to_le_bytes());
    b.extend_from_slice(&[0b0101_0101, 0, 0, 0]);
    b
}

#[test]
fn decode_dds() {
    let file = dds(2, 1, 0x41, b"\0\0\0\0", 32, [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000], None, &[1, 2, 3, 4, 5, 6, 7, 8]);
    let img = still(&file, "a.dds");
    assert_near(px(&img, 0, 0), [3, 2, 1, 4], 32, "bgra");
    assert_eq!(img.pixels()[0], premul([3, 2, 1, 4]));

    let img = still(&dds(4, 4, 0x4, b"DXT1", 0, [0; 4], None, &bc1_block()), "b.dds");
    assert_eq!(px(&img, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&img, 3, 3), [255, 0, 0, 255]);

    // A size that is not a multiple of 4 is clipped.
    let img = still(&dds(3, 2, 0x4, b"DXT1", 0, [0; 4], None, &bc1_block()), "c.dds");
    assert_eq!((img.width(), img.height()), (3, 2));
    assert_eq!(px(&img, 2, 1), [255, 0, 0, 255]);

    // DXT2 (BC2 with premultiplied colour): alpha 136, stored red 132.
    let mut block = vec![0x88u8; 8];
    block.extend_from_slice(&[0x00, 0x80, 0, 0, 0, 0, 0, 0]);
    let img = still(&dds(4, 4, 0x4, b"DXT2", 0, [0; 4], None, &block), "p.dds");
    assert_eq!(img.pixels()[5], 0x8884_0000);

    // DXT5 (BC3): interpolated alpha.
    let mut block = vec![255u8, 0, 0, 0, 0, 0, 0, 0]; // all alpha index 0 = 255
    block.extend_from_slice(&bc1_block());
    let img = still(&dds(4, 4, 0x4, b"DXT5", 0, [0; 4], None, &block), "x.dds");
    assert_eq!(px(&img, 0, 0), [0, 0, 255, 255]);

    // DX10 R8G8B8A8_UNORM and R32G32B32A32_FLOAT.
    let img = still(&dds(1, 1, 0x4, b"DX10", 0, [0; 4], Some(28), &[9, 8, 7, 255]), "d.dds");
    assert_eq!(px(&img, 0, 0), [9, 8, 7, 255]);
    let mut f32s = Vec::new();
    for v in [4.0f32, 0.5, 0.125, 1.0] {
        f32s.extend_from_slice(&v.to_le_bytes());
    }
    let file = dds(1, 1, 0x4, b"DX10", 0, [0; 4], Some(2), &f32s);
    assert_near(px(&still_clip(&file, "e.dds"), 0, 0), [255, 188, 99, 255], 1, "float");
    assert!(px(&still(&file, "e.dds"), 0, 0)[0] < 255, "tone mapped");
    assert_eq!(deep(&file, "e.dds").rgba_f32(0, 0), [4.0, 0.5, 0.125, 1.0]);
}

// ---- BMP ---------------------------------------------------------------

#[test]
fn decode_bmp() {
    // The BMP encoder: 24-bit opaque and 32-bit with alpha.
    let reg = Registry::standard();
    let enc = reg.encoder_for_extension("BMP").expect("bmp encoder");
    for (w, h, alpha) in [(7, 5, false), (6, 3, true)] {
        let data = pattern(w, h, alpha);
        let img = ImageBuf::new(w, h, data.as_chunks::<4>().0.iter().map(|&p| premul(p)).collect()).unwrap();
        let mut file = Vec::new();
        enc.encode(&img, &EncodeOptions::default(), &mut file).unwrap();
        assert_pixels(&still(&file, "a.bmp"), &data, 1, "bmp round trip");
    }

    // 8-bit palette, bottom-up, width 3 (rows padded to 4 bytes).
    let pal = bmp_palette(&[[10, 20, 30], [200, 100, 50]]);
    let file = bmp_file(&bmp_info_header(3, 2, 8, 0, 2), &pal, &[1, 0, 1, 0, 0, 0, 1, 0]);
    let img = still(&file, "p.bmp");
    assert_eq!(px(&img, 0, 0), [10, 20, 30, 255], "top row is stored last");
    assert_eq!(px(&img, 2, 0), [200, 100, 50, 255]);
    assert_eq!(px(&img, 0, 1), [200, 100, 50, 255]);

    // 1-bit, top-down.
    let pal = bmp_palette(&[[0, 0, 0], [255, 255, 255]]);
    let img = still(&bmp_file(&bmp_info_header(3, -1, 1, 0, 0), &pal, &[0b1010_0000, 0, 0, 0]), "m.bmp");
    assert_eq!([px(&img, 0, 0)[0], px(&img, 1, 0)[0], px(&img, 2, 0)[0]], [255, 0, 255]);

    // 16-bit 5-6-5 bit fields, top-down.
    let masks: Vec<u8> = [0xF800u32, 0x07E0, 0x001F].iter().flat_map(|m| m.to_le_bytes()).collect();
    let pixels = [0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00, 0x00, 0x00];
    let img = still(&bmp_file(&bmp_info_header(3, -1, 16, 3, 0), &masks, &pixels), "f.bmp");
    assert_eq!(px(&img, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&img, 1, 0), [0, 255, 0, 255]);
    assert_eq!(px(&img, 2, 0), [0, 0, 255, 255]);

    // RLE8 with a delta: skipped pixels stay transparent.
    let pal = bmp_palette(&[[0, 0, 0], [250, 0, 0], [0, 0, 250]]);
    let rle = [3, 1, 0, 0, 0, 2, 1, 0, 0, 3, 2, 1, 2, 0, 0, 1];
    let img = still(&bmp_file(&bmp_info_header(4, 2, 8, 1, 3), &pal, &rle), "r.bmp");
    assert_eq!(px(&img, 0, 1), [250, 0, 0, 255]);
    assert_eq!(px(&img, 3, 1), [0, 0, 0, 0], "not covered by the run");
    assert_eq!(px(&img, 0, 0), [0, 0, 0, 0], "skipped by the delta");
    assert_eq!(px(&img, 1, 0), [0, 0, 250, 255]);
    assert_eq!(px(&img, 2, 0), [250, 0, 0, 255]);
    assert_eq!(px(&img, 3, 0), [0, 0, 250, 255]);

    // RLE4: an encoded run alternates nibbles.
    let pal = bmp_palette(&[[0, 0, 0], [255, 255, 0], [0, 255, 255]]);
    let img = still(&bmp_file(&bmp_info_header(4, 1, 4, 2, 3), &pal, &[4, 0x12, 0, 1]), "r4.bmp");
    assert_eq!(px(&img, 0, 0), [255, 255, 0, 255]);
    assert_eq!(px(&img, 1, 0), [0, 255, 255, 255]);
    assert_eq!(px(&img, 2, 0), [255, 255, 0, 255]);

    // OS/2 1.x core header, 24-bit.
    let mut core = Vec::new();
    core.extend_from_slice(&12u32.to_le_bytes());
    for v in [2u16, 1, 1, 24] {
        core.extend_from_slice(&v.to_le_bytes());
    }
    let img = still(&bmp_file(&core, &[], &[1, 2, 3, 4, 5, 6, 0, 0]), "o.bmp");
    assert_eq!(img.pixels(), &[0xFF03_0201, 0xFF06_0504]);

    // 32-bit BI_RGB whose fourth byte is zero everywhere is opaque.
    let img = still(&bmp_file(&bmp_info_header(1, 1, 32, 0, 0), &[], &[7, 8, 9, 0]), "x.bmp");
    assert_eq!(img.pixels(), &[0xFF09_0807]);

    // Embedded PNG payload.
    let png = png_file(1, 1, 8, 2, &[], &[0, 1, 2, 3]);
    let img = still(&bmp_file(&bmp_info_header(1, 1, 0, 5, 0), &[], &png), "e.bmp");
    assert_eq!(img.pixels(), &[0xFF01_0203]);
}

// ---- QOI ---------------------------------------------------------------

#[test]
fn decode_qoi_by_signature() {
    // A 2 x 1 file: RGB op then a run; named .bin so only the signature matches.
    let mut f = b"qoif".to_vec();
    f.extend_from_slice(&2u32.to_be_bytes());
    f.extend_from_slice(&1u32.to_be_bytes());
    f.extend_from_slice(&[3, 0, 0xFE, 9, 8, 7, 0xC0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(still(&f, "x.bin").pixels(), &[0xFF09_0807, 0xFF09_0807]);
}

// ---- registry ----------------------------------------------------------

struct Fake {
    id: &'static str,
    magic: &'static [u8],
    unsupported: bool,
}

impl DecoderProvider for Fake {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        "fake"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["fake"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(self.magic)
    }
    fn decode(&self, _: &Source<'_>, _: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        if self.unsupported {
            return Err(rf_image::Error::Unsupported("fake: variant".into()));
        }
        ImageBuf::new(1, 1, vec![0xFF12_3456])
    }
}

#[test]
fn registry_signature_first_then_extension_and_fallback() {
    let mut reg = Registry::standard();
    let png = data("c2d8t.png");
    // A PNG named .jpg still opens (signature wins).
    assert_eq!(reg.decoder_for(&Source::from_bytes(&png, Some("x.jpg".into()))).unwrap().id(), "png");
    // TGA has no signature: matched by extension only.
    assert_eq!(reg.decoder_for(&Source::from_bytes(&[0; 20], Some("x.TGA".into()))).unwrap().id(), "tga");
    assert!(reg.decoder_for(&Source::from_bytes(&[0; 20], Some("x.zzz".into()))).is_none());
    assert!(matches!(reg.decode(&Source::from_bytes(&[0; 20], None), &DecodeOptions::default()), Err(rf_image::Error::Unsupported(_))));

    // An app decoder put first replaces the built-in one for its files...
    reg.add_decoder_first(std::sync::Arc::new(Fake { id: "fastpng", magic: b"\x89PNG", unsupported: false }));
    assert_eq!(reg.decode(&Source::from_bytes(&png, None), &DecodeOptions::default()).unwrap().pixels(), &[0xFF12_3456]);
    // ...and when it says Unsupported, the built-in decoder takes over.
    reg.add_decoder_first(std::sync::Arc::new(Fake { id: "fastpng", magic: b"\x89PNG", unsupported: true }));
    assert_eq!(reg.decoders().iter().filter(|d| d.id() == "fastpng").count(), 1, "same id replaces");
    assert_eq!(reg.decode(&Source::from_bytes(&png, None), &DecodeOptions::default()).unwrap().width(), 13);

    // Same id replaces in place; the default probe decodes.
    reg.add_decoder(std::sync::Arc::new(Fake { id: "png", magic: b"\x89PNG", unsupported: false }));
    let meta = reg.decoder_by_id("png").unwrap().probe(&Source::from_bytes(&png, None)).unwrap();
    assert_eq!((meta.width, meta.format), (1, "png"));
    assert!(reg.decodable_extensions().contains(&"jpeg"));
    assert!(reg.can_open_path("A/B.QOI".as_ref()));
}

#[test]
fn cancel_stops_a_decode() {
    let opts = DecodeOptions::default();
    opts.cancel.cancel();
    let png = data("c6d8.png");
    let r = Registry::standard().decode(&Source::from_bytes(&png, None), &opts);
    assert!(matches!(r, Err(rf_image::Error::Cancelled)));
}

#[test]
fn oversized_headers_are_refused_before_allocating() {
    // A PNG claiming 65535 x 65535 RGBA16 with no real data.
    let file = png_file(65535, 65535, 16, 6, &[], &[0]);
    assert!(rf_image::decode(&file).is_err());
    let file = png_file(70000, 1, 8, 2, &[], &[0]);
    assert!(matches!(rf_image::decode(&file), Err(rf_image::Error::TooLarge { .. })));
    // A JPEG frame of 65535 x 65535 with no scan data.
    let mut j = data("g444.jpg");
    let sof = j.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    j[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    let t = std::time::Instant::now();
    let _ = rf_image::decode(&j);
    assert!(t.elapsed().as_secs() < 5);
}
