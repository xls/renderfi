//! Apply an EXIF orientation so an image comes out upright.

use crate::deep::DeepImage;
use crate::image::{ImageBuf, Orientation, Result};

/// Return `image` turned so that it shows upright.
pub fn apply_orientation(image: ImageBuf, orientation: Orientation) -> Result<ImageBuf> {
    if orientation == Orientation::Normal {
        return Ok(image);
    }
    let (w, h, src) = image.into_parts();
    let out = turn(&src, w, h, orientation)?;
    let (ow, oh) = orientation.oriented(w, h);
    ImageBuf::new(ow, oh, out)
}

/// [`apply_orientation`] for a deep image.
pub(crate) fn orient_deep(image: DeepImage, orientation: Orientation) -> Result<DeepImage> {
    if orientation == Orientation::Normal {
        return Ok(image);
    }
    let (w, h) = (image.width(), image.height());
    let out = turn(image.samples().as_chunks::<4>().0, w, h, orientation)?;
    let (ow, oh) = orientation.oriented(w, h);
    DeepImage::new(ow, oh, image.format(), out.into_iter().flatten().collect())
}

/// Move the pixels of a `w x h` raster to their upright places.
fn turn<T: Copy + Default>(src: &[T], w: u32, h: u32, orientation: Orientation) -> Result<Vec<T>> {
    let (wi, hi) = (w as i64, h as i64);
    let dw = if orientation.swaps_axes() { hi } else { wi };
    // destination (dx, dy) = (a*x + b*y + c, d*x + e*y + f) for source (x, y)
    let (a, b, c, d, e, f) = match orientation {
        Orientation::FlipH => (-1, 0, wi - 1, 0, 1, 0),
        Orientation::Rotate180 => (-1, 0, wi - 1, 0, -1, hi - 1),
        Orientation::FlipV => (1, 0, 0, 0, -1, hi - 1),
        Orientation::Transpose => (0, 1, 0, 1, 0, 0),
        Orientation::Rotate90 => (0, -1, hi - 1, 1, 0, 0),
        Orientation::Transverse => (0, -1, hi - 1, -1, 0, wi - 1),
        Orientation::Rotate270 => (0, 1, 0, -1, 0, wi - 1),
        Orientation::Normal => (1, 0, 0, 0, 1, 0),
    };
    let (sx, sy, base) = (a + d * dw, b + e * dw, c + f * dw);
    let mut out = crate::util::alloc::<T>(src.len(), w, h)?;
    for (y, row) in src.chunks_exact(w as usize).enumerate() {
        let mut i = base + sy * y as i64;
        for &p in row {
            out[i as usize] = p;
            i += sx;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 x 2 image whose pixels hold their index: row 0 = 0 1 2, row 1 = 3 4 5.
    fn sample() -> ImageBuf {
        ImageBuf::new(3, 2, (0..6).collect()).unwrap()
    }

    #[test]
    fn every_orientation_maps_pixels() {
        let cases: [(Orientation, (u32, u32), [u32; 6]); 8] = [
            (Orientation::Normal, (3, 2), [0, 1, 2, 3, 4, 5]),
            (Orientation::FlipH, (3, 2), [2, 1, 0, 5, 4, 3]),
            (Orientation::Rotate180, (3, 2), [5, 4, 3, 2, 1, 0]),
            (Orientation::FlipV, (3, 2), [3, 4, 5, 0, 1, 2]),
            (Orientation::Transpose, (2, 3), [0, 3, 1, 4, 2, 5]),
            // Rotate 90 degrees clockwise: the left column becomes the top row.
            (Orientation::Rotate90, (2, 3), [3, 0, 4, 1, 5, 2]),
            (Orientation::Transverse, (2, 3), [5, 2, 4, 1, 3, 0]),
            (Orientation::Rotate270, (2, 3), [2, 5, 1, 4, 0, 3]),
        ];
        for (o, dims, expected) in cases {
            let out = apply_orientation(sample(), o).unwrap();
            assert_eq!((out.width(), out.height()), dims, "{o:?}");
            assert_eq!(out.pixels(), expected, "{o:?}");
        }
    }
}
