//! Making decoded images smaller: for thumbnails and for decoding at the
//! size an image is shown at ([`crate::DecodeOptions::target`]).
//!
//! [`downscale`] first halves the image while it stays at least as large
//! as the wanted size (each new pixel is the mean of 2 x 2 pixels, like a
//! mipmap), then makes the last step with an area filter: each new pixel
//! is the mean of the source pixels it covers, parts of pixels counted by
//! how much they cover. No pixel is skipped, so the result does not
//! flicker or show stairs. Pixels are premultiplied, so the means are
//! right at transparent edges too.

use crate::image::ImageBuf;

/// The size of a `width x height` image scaled to cover a box of
/// `target` pixels: the smallest size, with the same aspect ratio, that is
/// at least as wide and at least as high as the box. A side of 0 in
/// `target` does not count; `(0, 0)` keeps the full size. Never larger
/// than the image, never 0.
pub fn cover_size(width: u32, height: u32, target: (u32, u32)) -> (u32, u32) {
    let (tw, th) = target;
    if width == 0 || height == 0 || (tw == 0 && th == 0) {
        return (width, height);
    }
    let sx = tw as f64 / width as f64;
    let sy = th as f64 / height as f64;
    let s = sx.max(sy);
    if s >= 1.0 {
        return (width, height);
    }
    // the side that sets the scale is exact; the other is rounded up, so
    // the box is always covered
    let side = |n: u32, t: u32, exact: bool| if exact { t.min(n) } else { ((n as f64 * s - 1e-6).ceil() as u32).clamp(1, n.max(1)) };
    (side(width, tw, sx >= sy), side(height, th, sy > sx))
}

/// `image` scaled down to `width x height` (see the module docs). A size
/// that is not smaller on both sides gives a copy; a size of 0 is taken as 1.
pub fn downscale(image: &ImageBuf, width: u32, height: u32) -> ImageBuf {
    let (width, height) = (width.max(1), height.max(1));
    let (w0, h0) = (image.width(), image.height());
    if width >= w0 && height >= h0 {
        return image.clone();
    }
    let (width, height) = (width.min(w0), height.min(h0));
    // halve while the next half is still at least the wanted size
    let mut cur: Option<ImageBuf> = None;
    loop {
        let src = cur.as_ref().unwrap_or(image);
        let (w, h) = (src.width(), src.height());
        if w / 2 < width || h / 2 < height {
            break;
        }
        cur = Some(halve(src));
    }
    let src = cur.as_ref().unwrap_or(image);
    if (src.width(), src.height()) == (width, height) {
        return cur.unwrap_or_else(|| image.clone());
    }
    area(src, width, height)
}

/// Half the size (rounded down): each pixel is the mean of 2 x 2.
fn halve(src: &ImageBuf) -> ImageBuf {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (w, h) = (sw / 2, sh / 2);
    let px = src.pixels();
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let top = &px[2 * y * sw..];
        let bottom = &px[(2 * y + 1) * sw..];
        for x in 0..w {
            let (a, b, c, d) = (top[2 * x], top[2 * x + 1], bottom[2 * x], bottom[2 * x + 1]);
            // two channels at a time: four bytes summed fit in 16 bits
            let field = |p: u32, shift: u32| (p >> shift) & 0x00FF_00FF;
            let mean = |shift: u32| ((field(a, shift) + field(b, shift) + field(c, shift) + field(d, shift) + 0x0002_0002) >> 2) & 0x00FF_00FF;
            out.push(mean(0) | (mean(8) << 8));
        }
    }
    ImageBuf::new(w as u32, h as u32, out).expect("half of a valid image is valid")
}

/// For each output index along one axis: the first source index and the
/// weights of the source pixels it covers (they sum to 1).
fn footprints(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (a, b) = (i as f64 * scale, (i + 1) as f64 * scale);
            let first = a.floor() as usize;
            let last = (b.ceil() as usize).min(from);
            let weights = (first..last).map(|s| ((b.min(s as f64 + 1.0) - a.max(s as f64)) / scale) as f32).collect();
            (first, weights)
        })
        .collect()
}

/// Area filter from `src` to `width x height` (both not larger).
fn area(src: &ImageBuf, width: u32, height: u32) -> ImageBuf {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (w, h) = (width as usize, height as usize);
    let xs = footprints(sw, w);
    let ys = footprints(sh, h);
    let px = src.pixels();
    let unpack = |p: u32| [(p >> 24) as f32, ((p >> 16) & 255) as f32, ((p >> 8) & 255) as f32, (p & 255) as f32];
    // across first: sh rows of w pixels, four channels as f32
    let mut rows = vec![[0f32; 4]; sh * w];
    for y in 0..sh {
        let line = &px[y * sw..(y + 1) * sw];
        for (x, (first, weights)) in xs.iter().enumerate() {
            let mut acc = [0f32; 4];
            for (k, &wt) in weights.iter().enumerate() {
                let c = unpack(line[first + k]);
                for i in 0..4 {
                    acc[i] += c[i] * wt;
                }
            }
            rows[y * w + x] = acc;
        }
    }
    // then down
    let mut out = Vec::with_capacity(w * h);
    for (first, weights) in &ys {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for (k, &wt) in weights.iter().enumerate() {
                let c = rows[(first + k) * w + x];
                for i in 0..4 {
                    acc[i] += c[i] * wt;
                }
            }
            let q = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
            let a = q(acc[0]);
            // premultiplied: no channel above alpha
            out.push((a << 24) | (q(acc[1]).min(a) << 16) | (q(acc[2]).min(a) << 8) | q(acc[3]).min(a));
        }
    }
    ImageBuf::new(width, height, out).expect("a smaller valid size is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_keeps_the_aspect_and_covers_the_box() {
        assert_eq!(cover_size(4000, 3000, (200, 200)), (267, 200));
        assert_eq!(cover_size(3000, 4000, (200, 200)), (200, 267));
        assert_eq!(cover_size(4000, 3000, (200, 0)), (200, 150));
        assert_eq!(cover_size(4000, 3000, (0, 0)), (4000, 3000));
        assert_eq!(cover_size(100, 50, (400, 400)), (100, 50), "never larger");
        assert_eq!(cover_size(1000, 1, (10, 10)), (1000, 1));
        for (w, h, t) in [(641, 479, (100, 77)), (37, 1000, (5, 300)), (999, 333, (128, 0))] {
            let (cw, ch) = cover_size(w, h, t);
            assert!(cw >= t.0.min(w) && ch >= t.1.min(h), "{w}x{h} {t:?} -> {cw}x{ch}");
        }
    }

    #[test]
    fn flat_colours_stay_flat_and_edges_average() {
        let img = ImageBuf::new(10, 6, vec![0x8040_2010; 60]).unwrap();
        let small = downscale(&img, 3, 2);
        assert_eq!((small.width(), small.height()), (3, 2));
        assert!(small.pixels().iter().all(|&p| p == 0x8040_2010));
        // black and white halves give grey in the pixel over the edge
        let px: Vec<u32> = (0..9).map(|i| if i % 3 < 1 { 0xFF00_0000 } else { 0xFFFF_FFFF }).collect();
        let half = downscale(&ImageBuf::new(3, 3, px).unwrap(), 2, 1);
        assert_eq!(half.pixels()[0], 0xFF55_5555);
        assert_eq!(half.pixels()[1], 0xFFFF_FFFF);
    }

    #[test]
    fn halving_steps_then_area() {
        let px: Vec<u32> = (0..64 * 48).map(|i| 0xFF00_0000 | ((i % 64) as u32 * 4) << 16).collect();
        let img = ImageBuf::new(64, 48, px).unwrap();
        let s = downscale(&img, 10, 7);
        assert_eq!((s.width(), s.height()), (10, 7));
        // the red ramp still rises from left to right
        let red = |x: u32| (s.pixels()[x as usize] >> 16) & 255;
        assert!((1..10).all(|x| red(x) > red(x - 1)));
        assert_eq!(downscale(&img, 32, 24).pixels(), halve(&img).pixels());
    }
}
