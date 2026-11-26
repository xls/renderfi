//! Atlas pages: CPU pixels packed in shelves, plus the region to upload.
//!
//! A page is a square texture. Regions are packed in shelves (rows): a region
//! goes into the first shelf with a close enough height, or into a new shelf.
//! The CPU copy is the truth. A backend can rebuild its textures from it at any
//! time (`Atlas::mark_all_dirty`), which Android needs after a lost surface.

/// Pixel format of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageFormat {
    /// One byte of coverage per pixel (glyphs, solid path fills and strokes).
    A8,
    /// Premultiplied color, bytes B G R A (paths with gradients).
    Bgra8,
}

impl PageFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            PageFormat::A8 => 1,
            PageFormat::Bgra8 => 4,
        }
    }
}

/// A rectangle of texels in one page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Region {
    pub page: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

struct Shelf {
    y: u32,
    height: u32,
    /// Next free x.
    x: u32,
}

pub struct Page {
    format: PageFormat,
    /// Holds sprites that live for one frame only.
    transient: bool,
    size: u32,
    pixels: Vec<u8>,
    shelves: Vec<Shelf>,
    /// Next free y (below the last shelf).
    y: u32,
    /// Changed texels since the last upload: x0, y0, x1, y1.
    dirty: Option<[u32; 4]>,
}

impl Page {
    fn new(format: PageFormat, transient: bool, size: u32) -> Page {
        let bytes = size as usize * size as usize * format.bytes_per_pixel();
        Page { format, transient, size, pixels: vec![0; bytes], shelves: Vec::new(), y: 0, dirty: None }
    }

    pub fn format(&self) -> PageFormat {
        self.format
    }

    /// Width and height in texels.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// All texels, row by row, `size * bytes_per_pixel` bytes per row.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The texels to upload: x0, y0, x1, y1. `None`: the texture is up to date.
    pub fn dirty(&self) -> Option<[u32; 4]> {
        self.dirty
    }

    /// The bytes of row `y` from texel `x0` to `x1`.
    pub fn row(&self, y: u32, x0: u32, x1: u32) -> &[u8] {
        let bpp = self.format.bytes_per_pixel();
        let start = (y as usize * self.size as usize + x0 as usize) * bpp;
        &self.pixels[start..start + (x1 - x0) as usize * bpp]
    }

    fn alloc(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        // A shelf fits when it wastes at most a quarter of the height.
        let fits = |s: &Shelf| s.height >= height && s.height <= height + height / 4 + 1 && s.x + width <= self.size;
        let shelf = match self.shelves.iter().position(fits) {
            Some(i) => i,
            None => {
                if width > self.size || self.y + height > self.size {
                    return None;
                }
                self.shelves.push(Shelf { y: self.y, height, x: 0 });
                self.y += height;
                self.shelves.len() - 1
            }
        };
        let s = &mut self.shelves[shelf];
        let at = (s.x, s.y);
        s.x += width;
        Some(at)
    }

    fn mark_dirty(&mut self, r: [u32; 4]) {
        self.dirty = Some(match self.dirty {
            Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
            None => r,
        });
    }
}

/// All pages of one renderer. Page indices are stable until `reset`.
pub struct Atlas {
    page_size: u32,
    pages: Vec<Page>,
}

impl Atlas {
    pub fn new(page_size: u32) -> Atlas {
        Atlas { page_size, pages: Vec::new() }
    }

    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// CPU memory used by all pages.
    pub fn bytes(&self) -> usize {
        self.pages.iter().map(|p| p.pixels.len()).sum()
    }

    /// Reserve `width x height` texels (both at most `page_size`). Adds a page
    /// when no page of this kind has room, so it cannot fail. A `transient`
    /// region is only valid until `recycle_transient`.
    pub fn alloc(&mut self, format: PageFormat, width: u32, height: u32, transient: bool) -> Region {
        assert!(width <= self.page_size && height <= self.page_size, "region larger than an atlas page");
        for (i, page) in self.pages.iter_mut().enumerate() {
            if page.format == format
                && page.transient == transient
                && let Some((x, y)) = page.alloc(width, height)
            {
                return Region { page: i as u32, x, y, width, height };
            }
        }
        let mut page = Page::new(format, transient, self.page_size);
        let (x, y) = page.alloc(width, height).expect("an empty page fits one region");
        self.pages.push(page);
        Region { page: self.pages.len() as u32 - 1, x, y, width, height }
    }

    /// Copy pixels into a region and mark it for upload. `src` holds one `u32`
    /// per pixel (premultiplied 0xAARRGGBB), `stride` pixels per row. An A8
    /// page keeps the alpha byte; a color page keeps the pixel as it is.
    pub fn write(&mut self, r: Region, src: &[u32], stride: usize) {
        let page = &mut self.pages[r.page as usize];
        let bpp = page.format.bytes_per_pixel();
        for row in 0..r.height as usize {
            let from = &src[row * stride..row * stride + r.width as usize];
            let start = ((r.y as usize + row) * page.size as usize + r.x as usize) * bpp;
            let to = &mut page.pixels[start..start + r.width as usize * bpp];
            match page.format {
                PageFormat::A8 => to.iter_mut().zip(from).for_each(|(t, s)| *t = (s >> 24) as u8),
                PageFormat::Bgra8 => to.as_chunks_mut::<4>().0.iter_mut().zip(from).for_each(|(t, s)| t.copy_from_slice(&s.to_le_bytes())),
            }
        }
        page.mark_dirty([r.x, r.y, r.x + r.width, r.y + r.height]);
    }

    /// The backend calls this after it uploaded every dirty region.
    pub fn clear_dirty(&mut self) {
        self.pages.iter_mut().for_each(|p| p.dirty = None);
    }

    /// Ask for a full upload of the used part of every page. Call it when the
    /// GPU textures were lost or made new.
    pub fn mark_all_dirty(&mut self) {
        for p in &mut self.pages {
            if p.y > 0 {
                p.dirty = Some([0, 0, p.size, p.y]);
            }
        }
    }

    /// Free all transient regions (call once per frame, before any alloc).
    pub fn recycle_transient(&mut self) {
        for p in self.pages.iter_mut().filter(|p| p.transient) {
            p.shelves.clear();
            p.y = 0;
        }
    }

    /// Drop every page. All regions handed out before are invalid after this.
    pub fn reset(&mut self) {
        self.pages.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_pack_without_overlap() {
        let mut a = Atlas::new(64);
        let mut seen = vec![false; 64 * 64];
        for i in 0..40u32 {
            let (w, h) = (3 + i % 7, 5 + i % 4);
            let r = a.alloc(PageFormat::A8, w, h, false);
            assert_eq!(r.page, 0, "all fit in one page");
            assert!(r.x + w <= 64 && r.y + h <= 64);
            for y in r.y..r.y + h {
                for x in r.x..r.x + w {
                    let cell = &mut seen[(y * 64 + x) as usize];
                    assert!(!*cell, "regions overlap at {x},{y}");
                    *cell = true;
                }
            }
        }
        // similar heights share shelves: far fewer shelves than regions
        assert!(a.pages[0].shelves.len() <= 6, "{} shelves", a.pages[0].shelves.len());
    }

    #[test]
    fn a_full_page_opens_a_new_one_per_format() {
        let mut a = Atlas::new(32);
        assert_eq!(a.alloc(PageFormat::A8, 32, 20, false).page, 0);
        assert_eq!(a.alloc(PageFormat::A8, 32, 20, false).page, 1, "no room left in page 0");
        assert_eq!(a.alloc(PageFormat::Bgra8, 4, 4, false).page, 2, "color has its own page");
        assert_eq!(a.alloc(PageFormat::A8, 8, 8, false).page, 0, "page 0 still has 12 rows");
        assert_eq!(a.bytes(), 2 * 32 * 32 + 4 * 32 * 32);
    }

    #[test]
    fn write_keeps_alpha_or_color_and_tracks_dirty() {
        let mut a = Atlas::new(16);
        let m = a.alloc(PageFormat::A8, 2, 2, false);
        a.write(m, &[0x1100_0000, 0x2200_0000, 0xDEAD, 0x3300_0000, 0x4400_0000, 0xBEEF], 3);
        assert_eq!(a.pages()[0].row(0, 0, 2), &[0x11, 0x22]);
        assert_eq!(a.pages()[0].row(1, 0, 2), &[0x33, 0x44]);
        let m2 = a.alloc(PageFormat::A8, 3, 2, false);
        a.write(m2, &[0; 6], 3);
        assert_eq!(a.pages()[0].dirty(), Some([0, 0, 5, 2]), "union of both regions");

        let c = a.alloc(PageFormat::Bgra8, 1, 1, false);
        a.write(c, &[0x8040_2010], 1);
        assert_eq!(a.pages()[1].row(0, 0, 1), &[0x10, 0x20, 0x40, 0x80], "bytes B G R A");

        a.clear_dirty();
        assert!(a.pages().iter().all(|p| p.dirty().is_none()));
        a.mark_all_dirty();
        assert_eq!(a.pages()[0].dirty(), Some([0, 0, 16, 2]));
        a.reset();
        assert!(a.pages().is_empty());
    }

    #[test]
    fn transient_pages_are_reused_each_frame() {
        let mut a = Atlas::new(32);
        let kept = a.alloc(PageFormat::A8, 8, 8, false);
        let t1 = a.alloc(PageFormat::A8, 30, 30, true);
        assert_ne!(kept.page, t1.page, "transient regions have their own page");
        a.recycle_transient();
        assert_eq!(a.alloc(PageFormat::A8, 30, 30, true), t1, "same place next frame");
        assert_eq!(a.alloc(PageFormat::A8, 8, 8, false), Region { page: kept.page, x: 8, y: 0, width: 8, height: 8 });
        assert_eq!(a.pages().len(), 2);
    }
}
