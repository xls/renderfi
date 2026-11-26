//! Animated images: GIF and APNG frames, compositing, delays and loop
//! counts.

mod common;

use common::*;
use rf_image::{AnimatedImage, DecodeOptions, ImageBuf, Registry, Source};

fn animated(bytes: &[u8], name: &str) -> AnimatedImage {
    Registry::standard()
        .decode_animated(&Source::from_bytes(bytes, Some(name.into())), &DecodeOptions::default())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Compare frames with a reference strip (frames stacked top to bottom).
/// Fully transparent pixels compare equal whatever their colour.
fn assert_frames(anim: &AnimatedImage, strip: &ImageBuf, what: &str) {
    let (w, h) = (anim.width, anim.height);
    assert_eq!(strip.height(), h * anim.frames.len() as u32, "{what}: frame count");
    for (i, f) in anim.frames.iter().enumerate() {
        for y in 0..h {
            for x in 0..w {
                let (got, want) = (px(&f.image, x, y), px(strip, x, y + i as u32 * h));
                if got[3] == 0 && want[3] == 0 {
                    continue;
                }
                assert_eq!(got, want, "{what}: frame {i} at ({x}, {y})");
            }
        }
    }
}

#[test]
fn gif_frames_match_imagemagick() {
    // 20 x 16, 4 interlaced frames: transparency, offsets, and the disposal
    // methods none, background, previous, none. Made by gen_anim.sh.
    let file = data("anim.gif");
    let anim = animated(&file, "anim.gif");
    assert_eq!((anim.width, anim.height, anim.frames.len()), (20, 16, 4));
    assert_eq!(anim.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 200, 300, 50]);
    // NETSCAPE2.0 stores 2 repeats (magick -loop 3): 3 plays in all
    assert_eq!(anim.loop_count, 3);
    assert_frames(&anim, &still(&data("anim_gif_ref.png"), "ref.png"), "gif");
    // a plain decode gives the first frame
    assert_eq!(still(&file, "anim.gif"), anim.frames[0].image);
}

#[test]
fn apng_from_ffmpeg_matches_the_gif() {
    // ffmpeg turned anim.gif into a palette APNG with its own frame
    // rectangles and the dispose ops none, clear and previous, blend over
    let anim = animated(&data("anim.png"), "anim.png");
    assert_eq!((anim.width, anim.height, anim.frames.len(), anim.loop_count), (20, 16, 4, 3));
    assert_frames(&anim, &still(&data("anim_gif_ref.png"), "ref.png"), "apng");
}

/// An fcTL chunk body.
#[allow(clippy::too_many_arguments)]
fn fctl(seq: u32, w: u32, h: u32, x: u32, y: u32, delay: (u16, u16), dispose: u8, blend: u8) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [seq, w, h, x, y] {
        b.extend_from_slice(&v.to_be_bytes());
    }
    b.extend_from_slice(&delay.0.to_be_bytes());
    b.extend_from_slice(&delay.1.to_be_bytes());
    b.extend_from_slice(&[dispose, blend]);
    png_chunk(b"fcTL", &b)
}

/// An fdAT chunk: sequence number and RGBA8 rows (filter 0 added).
fn fdat(seq: u32, w: usize, rgba: &[u8]) -> Vec<u8> {
    let raw: Vec<u8> = rgba.chunks(w * 4).flat_map(|row| std::iter::once(0).chain(row.iter().copied())).collect();
    let mut b = seq.to_be_bytes().to_vec();
    b.extend(zlib_stored(&raw));
    png_chunk(b"fdAT", &b)
}

fn actl(frames: u32, plays: u32) -> Vec<u8> {
    let mut b = frames.to_be_bytes().to_vec();
    b.extend_from_slice(&plays.to_be_bytes());
    png_chunk(b"acTL", &b)
}

const RED: [u8; 4] = [255, 0, 0, 255];

/// 4 x 2 RGBA rows of one colour, filter bytes included.
fn red_rows() -> Vec<u8> {
    (0..2).flat_map(|_| std::iter::once(0).chain(RED.repeat(4))).collect()
}

#[test]
fn apng_blend_and_dispose_ops() {
    // frame 0 is the default image (fcTL before IDAT): all red
    // frame 1: 2 x 1 at (1, 0), blend over, dispose previous
    // frame 2: 1 x 1 at (3, 1), blend source (a clear pixel), dispose clear
    let extra = vec![actl(3, 2), fctl(0, 4, 2, 0, 0, (1, 10), 0, 0)];
    let mut file = png_file(4, 2, 8, 6, &extra, &red_rows());
    let iend = file.split_off(file.len() - 12);
    file.extend(fctl(1, 2, 1, 1, 0, (0, 0), 2, 1));
    file.extend(fdat(2, 2, &[0, 255, 0, 128, 9, 9, 9, 0]));
    file.extend(fctl(3, 1, 1, 3, 1, (25, 100), 1, 0));
    file.extend(fdat(4, 1, &[0, 0, 0, 0]));
    file.extend(iend);

    let anim = animated(&file, "a.png");
    assert_eq!((anim.width, anim.height, anim.loop_count), (4, 2, 2));
    assert_eq!(anim.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 0, 250]);
    let f = |i: usize, x, y| px(&anim.frames[i].image, x, y);
    assert!((0..8).all(|i| f(0, i % 4, i / 4) == RED));
    assert_near(f(1, 1, 0), [127, 128, 0, 255], 1, "half green over red");
    assert_eq!(f(1, 2, 0), RED, "a clear pixel blended over changes nothing");
    // frame 1 is put back ("previous") before frame 2 is drawn
    assert_eq!((f(2, 1, 0), f(2, 2, 0), f(2, 3, 1)), (RED, RED, [0, 0, 0, 0]));
    // decoders that know no animation show the default image
    assert_eq!(still(&file, "a.png"), anim.frames[0].image);

    // rewind starts over
    let reg = Registry::standard();
    let src = Source::from_bytes(&file, None);
    let mut dec = reg.animation(&src, &DecodeOptions::default()).unwrap();
    let first = dec.next_frame().unwrap().unwrap();
    while dec.next_frame().unwrap().is_some() {}
    dec.rewind().unwrap();
    assert_eq!(dec.next_frame().unwrap().unwrap(), first);
}

#[test]
fn apng_default_image_outside_the_animation() {
    // fcTL after IDAT: the default image is not a frame
    let mut file = png_file(4, 2, 8, 6, &[actl(1, 0)], &red_rows());
    let iend = file.split_off(file.len() - 12);
    file.extend(fctl(0, 4, 2, 0, 0, (1, 2), 0, 0));
    file.extend(fdat(1, 4, &[0, 0, 255, 255].repeat(8)));
    file.extend(iend);
    // one frame only: the registry gives it as a still animation
    let anim = animated(&file, "b.png");
    assert_eq!((anim.frames.len(), anim.loop_count), (1, 0));
    assert_eq!(px(&anim.frames[0].image, 0, 0), [0, 0, 255, 255]);
    assert_eq!(anim.frames[0].delay_ms, 500);
    assert_eq!(px(&still(&file, "b.png"), 0, 0), RED);
    // a frame outside the canvas drops the animation: the default image shows
    let bad = png_file(4, 2, 8, 6, &[actl(1, 0), fctl(0, 4, 2, 1, 0, (1, 2), 0, 0)], &red_rows());
    let anim = animated(&bad, "c.png");
    assert_eq!((anim.frames.len(), px(&anim.frames[0].image, 0, 0)), (1, RED));
}

/// A GIF LZW encoder for tests: codes grow to 12 bits; `reset` sends a
/// clear code when the table is full (otherwise it stays full: "deferred
/// clear").
fn lzw_encode(min: u8, data: &[u8], reset: bool) -> Vec<u8> {
    let clear = 1u32 << min;
    let mut dict = std::collections::HashMap::new();
    let (mut size, mut next) = (min as u32 + 1, clear + 2);
    let (mut out, mut bits, mut n) = (Vec::new(), 0u64, 0u32);
    let mut emit = |code: u32, size: u32| {
        bits |= (code as u64) << n;
        n += size;
        while n >= 8 {
            out.push(bits as u8);
            bits >>= 8;
            n -= 8;
        }
    };
    emit(clear, size);
    let mut cur = data[0] as u32;
    for &b in &data[1..] {
        if let Some(&c) = dict.get(&(cur, b)) {
            cur = c;
            continue;
        }
        emit(cur, size);
        if next < 4096 {
            dict.insert((cur, b), next);
            next += 1;
            if next > 1 << size && size < 12 {
                size += 1;
            }
        } else if reset {
            emit(clear, size);
            dict.clear();
            (size, next) = (min as u32 + 1, clear + 2);
        }
        cur = b as u32;
    }
    emit(cur, size);
    emit(clear + 1, size);
    if n > 0 {
        out.push(bits as u8);
    }
    out
}

/// A one-frame GIF with a 256-colour gray palette.
fn gray_gif(w: u16, h: u16, indices: &[u8], reset: bool) -> Vec<u8> {
    let mut f = b"GIF89a".to_vec();
    f.extend_from_slice(&w.to_le_bytes());
    f.extend_from_slice(&h.to_le_bytes());
    f.extend_from_slice(&[0xF7, 0, 0]);
    (0..=255u8).for_each(|i| f.extend_from_slice(&[i, i, i]));
    f.push(0x2C);
    f.extend_from_slice(&[0, 0, 0, 0]);
    f.extend_from_slice(&w.to_le_bytes());
    f.extend_from_slice(&h.to_le_bytes());
    f.extend_from_slice(&[0, 8]);
    for block in lzw_encode(8, indices, reset).chunks(255) {
        f.push(block.len() as u8);
        f.extend_from_slice(block);
    }
    f.extend_from_slice(&[0, 0x3B]);
    f
}

fn gray(v: u8) -> u32 {
    0xFF00_0000 | (v as u32 * 0x01_0101)
}

#[test]
fn gif_lzw_grows_to_12_bits_with_and_without_clear() {
    // noise fills the code table many times; runs make long strings
    let mut seed = 0x1234_5678u32;
    let indices: Vec<u8> = (0..300 * 200)
        .map(|i| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (i / 300) % 3 == 0 { (i % 7) as u8 } else { (seed >> 24) as u8 }
        })
        .collect();
    for reset in [true, false] {
        let img = still(&gray_gif(300, 200, &indices, reset), "n.gif");        for (i, (&p, &want)) in img.pixels().iter().zip(&indices).enumerate() {
            assert_eq!(p, gray(want), "reset {reset}: pixel {i}");
        }
    }
}

#[test]
fn gif_broken_data_keeps_what_was_decoded() {
    let indices: Vec<u8> = (0..64 * 64).map(|i| (i % 251) as u8).collect();
    let file = gray_gif(64, 64, &indices, true);
    // cut in the middle of the image data: the top rows are still there
    let img = still(&file[..file.len() / 2], "cut.gif");
    let want: Vec<u32> = indices[..64].iter().map(|&v| gray(v)).collect();
    assert_eq!(img.pixels()[..64], want[..]);
    assert_eq!(*img.pixels().last().unwrap(), gray(0), "rows not decoded show palette entry 0");
}
