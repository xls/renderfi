//! Mipmaps on the CPU: smaller copies of an image, each half the size of
//! the one before. An image shown much smaller than it is must be read from
//! such a copy; reading a few of its pixels directly skips most of them and
//! the picture flickers when it moves.
//!
//! Both renderers use this: fatmap draws the copy that fits, and the GPU
//! builder scales that copy into the atlas. (Render targets live on the
//! GPU; their copies are made there.)

/// Premultiplied 0xAARRGGBB pixels, `width * height` of them, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

/// How many times an image `width x height` is halved before it is shown
/// at `shown_width x shown_height`: the last copy is still at least as
/// large as what is shown, so no pixel is skipped and nothing is blurred
/// more than needed. 0: use the image itself.
pub fn level_for(width: u32, height: u32, shown_width: f32, shown_height: f32) -> u32 {
    let (mut w, mut h, mut level) = (width, height, 0);
    while w >= 2 && h >= 2 && (w / 2) as f32 >= shown_width && (h / 2) as f32 >= shown_height {
        (w, h, level) = (w / 2, h / 2, level + 1);
    }
    level
}

/// How many levels a `width x height` texture has down to one pixel
/// (what a GPU calls the mip level count).
pub fn level_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// Size of level `level` of a `width x height` image (level 0 is the image).
pub fn level_size(width: u32, height: u32, level: u32) -> (u32, u32) {
    ((width >> level).max(1), (height >> level).max(1))
}

/// The image at half the size (rounded down, at least one pixel): each new
/// pixel is the mean of the 2x2 pixels it covers.
pub fn halve(width: u32, height: u32, pixels: &[u32]) -> Level {
    let (w, h) = level_size(width, height, 1);
    // an image one pixel wide or high has only one pixel to read there
    let (step_x, step_y) = ((width >= 2) as usize, (height >= 2) as usize);
    let mut out = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h as usize {
        let top = &pixels[2 * y * step_y * width as usize..];
        let bottom = &pixels[(2 * y * step_y + step_y) * width as usize..];
        for x in 0..w as usize {
            let (x0, x1) = (2 * x * step_x, 2 * x * step_x + step_x);
            let (a, b, c, d) = (top[x0], top[x1], bottom[x0], bottom[x1]);
            // two channels at a time: the sums of four bytes fit with room
            let field = |p: u32, shift: u32| (p >> shift) & 0x00FF_00FF;
            let mean = |shift: u32| ((field(a, shift) + field(b, shift) + field(c, shift) + field(d, shift) + 0x0002_0002) >> 2) & 0x00FF_00FF;
            out.push(mean(0) | mean(8) << 8);
        }
    }
    Level { width: w, height: h, pixels: out }
}

/// The image halved `level` times (`level` must not be 0).
pub fn level(width: u32, height: u32, pixels: &[u32], level: u32) -> Level {
    let mut l = halve(width, height, pixels);
    for _ in 1..level {
        l = halve(l.width, l.height, &l.pixels);
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_is_the_mean_of_four_pixels() {
        let l = halve(4, 2, &[0xFF00_0000, 0xFF00_0004, 0x0000_0000, 0x8010_2030, 0xFF00_0008, 0xFF00_0004, 0x0000_0000, 0x8030_2010]);
        assert_eq!((l.width, l.height), (2, 1));
        assert_eq!(l.pixels, [0xFF00_0004, 0x4010_1010]);
        // odd sizes drop the last row and column; one pixel stays one pixel
        let l = halve(3, 1, &[0xFF00_0010, 0xFF00_0020, 0xFFFF_FFFF]);
        assert_eq!((l.width, l.height, l.pixels), (1, 1, vec![0xFF00_0018]));
    }

    #[test]
    fn the_level_is_the_last_one_not_smaller_than_what_is_shown() {
        assert_eq!(level_for(256, 256, 256.0, 256.0), 0);
        assert_eq!(level_for(256, 256, 129.0, 129.0), 0);
        assert_eq!(level_for(256, 256, 128.0, 128.0), 1);
        assert_eq!(level_for(256, 256, 40.0, 100.0), 1, "the less scaled side decides");
        assert_eq!(level_for(256, 64, 20.0, 5.0), 3);
        assert_eq!(level_for(4, 4, 0.1, 0.1), 2);
        assert_eq!((level_count(256, 64), level_count(1, 1), level_count(5, 3)), (9, 1, 3));
        let l = level(8, 8, &[0xFF40_4040; 64], 3);
        assert_eq!((l.width, l.height, l.pixels), (1, 1, vec![0xFF40_4040]));
    }
}
