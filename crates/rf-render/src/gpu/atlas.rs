//! Atlas pages: CPU pixels packed in shelves, plus the region to upload.
//!
//! A page is a square texture. Regions are packed in shelves (rows): a region
//! goes into the first shelf with a close enough height, or into a new shelf.
//! The CPU copy is the truth. A backend can rebuild its textures from it at any
//! time (`Atlas::mark_all_dirty`), which Android needs after a lost surface.
//!
//! # One page of glyphs and paths
//!
//! A draw call reads one page of coverage and one page of color. When the
//! glyphs of a screen are in two pages of coverage, every change from one
//! to the other ends a draw call: a list of text was 101 draw calls where
//! it is 11 with all glyphs in one page. So a page of kept sprites that is
//! full grows (its side doubles, up to twice the page size; the regions
//! stay where they are) while the bytes of glyphs and paths stay inside
//! their budget ([`Atlas::set_kept_limit`]). Only then a second page is
//! made. A page of kept color sprites starts with half the side: most
//! apps have few of them (a gradient icon, an emoji), and the page took
//! 16 MB from the first one on.
//!
//! When a second page was made after all (no growth is left), the sprites
//! of old screens fill the first one. The builder then starts the glyphs
//! and paths over (`Sprites::spread`): the next frame draws what it needs
//! into one page again.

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

/// What the regions of a page are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    /// Sprites kept until the atlas is reset (glyphs, paths).
    Kept,
    /// Sprites that live for one frame only.
    Transient,
    /// Pictures kept while they are drawn: a page that was not drawn for
    /// a while is cleared for new ones (`Sprites::image`).
    Images,
    /// A page that was given up: no pixels, no regions. Its number is
    /// used again for the next new page (of any format and pool).
    Free,
}

pub struct Page {
    format: PageFormat,
    pool: Pool,
    /// The last frame that drew from this page (`Pool::Images`).
    last_used: u64,
    size: u32,
    pixels: Vec<u8>,
    shelves: Vec<Shelf>,
    /// Next free y (below the last shelf).
    y: u32,
    /// Changed texels since the last upload: x0, y0, x1, y1.
    dirty: Option<[u32; 4]>,
    /// The regions written since the last upload, when they are few (else
    /// empty: the box `dirty` is uploaded). Two sprites of one frame can
    /// lie far apart in a page (a glyph in the first row, a path in the
    /// last; the tiles of a picture), and the box around them would
    /// upload all the texels between: up to 16 MB for a page of coverage
    /// that grew.
    parts: Vec<[u32; 4]>,
}

/// Most regions of a page that are uploaded one by one (`Page::dirty_parts`).
const DIRTY_PARTS: usize = 32;

impl Page {
    fn new(format: PageFormat, pool: Pool, size: u32) -> Page {
        let bytes = size as usize * size as usize * format.bytes_per_pixel();
        Page { format, pool, last_used: 0, size, pixels: vec![0; bytes], shelves: Vec::new(), y: 0, dirty: None, parts: Vec::new() }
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

    /// The regions to upload (each x0, y0, x1, y1): the regions written
    /// since the last upload when they are few (regions next to each
    /// other in a row are one), else the one box of [`Page::dirty`].
    /// Empty: the texture is up to date.
    pub fn dirty_parts(&self) -> &[[u32; 4]] {
        match &self.dirty {
            None => &[],
            Some(_) if !self.parts.is_empty() => &self.parts,
            Some(all) => std::slice::from_ref(all),
        }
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

    /// Make the page `size x size` texels (more than it is). The regions
    /// stay where they are: the shelves get room to the right and below.
    /// All texels in use are uploaded again (the texture is made new).
    fn grow(&mut self, size: u32) {
        let bytes = self.format.bytes_per_pixel();
        let (old, new) = (self.size as usize * bytes, size as usize * bytes);
        let mut pixels = vec![0; size as usize * new];
        for (to, from) in pixels.chunks_exact_mut(new).zip(self.pixels.chunks_exact(old)).take(self.y as usize) {
            to[..old].copy_from_slice(from);
        }
        self.dirty = (self.y > 0).then_some([0, 0, self.size, self.y]);
        self.parts.clear();
        (self.pixels, self.size) = (pixels, size);
    }

    fn mark_dirty(&mut self, r: [u32; 4]) {
        // (the regions are kept while they are few; a region right of the
        // last one, in the same row of the page, joins it)
        if self.dirty.is_none() || !self.parts.is_empty() {
            let count = self.parts.len();
            match self.parts.last_mut() {
                Some(last) if (last[1], last[2]) == (r[1], r[0]) => (last[2], last[3]) = (r[2], last[3].max(r[3])),
                _ if count < DIRTY_PARTS => self.parts.push(r),
                _ => self.parts.clear(),
            }
        }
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
    /// The picture pages touched while a note is open (`note_pages`), in
    /// order, with repeats.
    noted: Vec<u32>,
    /// Open notes.
    notes: u32,
    /// The bytes all pages but the pictures' may take when a page grows
    /// (`set_kept_limit`). 0: pages do not grow.
    kept_limit: usize,
    /// The side of a new page of pictures (`set_picture_page`).
    picture_page: u32,
}

impl Atlas {
    pub fn new(page_size: u32) -> Atlas {
        Atlas { page_size, pages: Vec::new(), noted: Vec::new(), notes: 0, kept_limit: 0, picture_page: page_size }
    }

    /// The side of the pages of pictures ([`Pool::Images`]) made from now
    /// on: at most the page size. Smaller pages are cleared and uploaded
    /// in smaller steps.
    pub fn set_picture_page(&mut self, size: u32) {
        self.picture_page = size.clamp(1, self.page_size);
    }

    pub fn picture_page(&self) -> u32 {
        self.picture_page
    }

    /// Let the pages of kept sprites grow (see the module text) while all
    /// pages but the pictures' take at most `bytes`. 0 (the default): no
    /// page grows, and every page has the page size.
    pub fn set_kept_limit(&mut self, bytes: usize) {
        self.kept_limit = bytes;
    }

    /// The page of kept sprites of `format` that can grow, grown, with a
    /// region of `width x height` in it. `None`: there is none, or the
    /// limit does not allow it.
    fn grow_kept(&mut self, format: PageFormat, width: u32, height: u32) -> Option<Region> {
        let i = self.pages.iter().rposition(|p| p.pool == Pool::Kept && p.format == format && p.size < 2 * self.page_size)?;
        let (old, size) = (self.pages[i].size as usize, self.pages[i].size * 2);
        let more = (size as usize * size as usize - old * old) * format.bytes_per_pixel();
        if self.bytes() - self.pool_bytes(Pool::Images) + more > self.kept_limit {
            return None;
        }
        self.pages[i].grow(size);
        let (x, y) = self.pages[i].alloc(width, height)?;
        Some(Region { page: i as u32, x, y, width, height })
    }

    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    /// What the regions of page `page` are for (`None`: no such page).
    pub fn pool(&self, page: u32) -> Option<Pool> {
        self.pages.get(page as usize).map(|p| p.pool)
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
        self.alloc_in(format, width, height, if transient { Pool::Transient } else { Pool::Kept })
    }

    /// `alloc` in the pages of `pool`.
    pub fn alloc_in(&mut self, format: PageFormat, width: u32, height: u32, pool: Pool) -> Region {
        if let Some(r) = self.try_alloc(format, width, height, pool) {
            return r;
        }
        // (see "One page of glyphs and paths" in the module text)
        let grows = self.kept_limit > 0 && pool == Pool::Kept;
        if grows && let Some(r) = self.grow_kept(format, width, height) {
            return r;
        }
        let small = grows && format == PageFormat::Bgra8 && width.max(height) <= self.page_size / 2;
        let size = match pool {
            Pool::Images if width.max(height) <= self.picture_page => self.picture_page,
            _ if small => self.page_size / 2,
            _ => self.page_size,
        };
        let mut page = Page::new(format, pool, size);
        let (x, y) = page.alloc(width, height).expect("an empty page fits one region");
        // (the number of a page that was given up first)
        let index = match self.pages.iter().position(|p| p.pool == Pool::Free) {
            Some(i) => {
                self.pages[i] = page;
                i
            }
            None => {
                self.pages.push(page);
                self.pages.len() - 1
            }
        };
        Region { page: index as u32, x, y, width, height }
    }

    /// Reserve a region in a page of `pool` that has room, without adding a page.
    pub fn try_alloc(&mut self, format: PageFormat, width: u32, height: u32, pool: Pool) -> Option<Region> {
        assert!(width <= self.page_size && height <= self.page_size, "region larger than an atlas page");
        for (i, page) in self.pages.iter_mut().enumerate() {
            if page.format == format
                && page.pool == pool
                && width <= page.size
                && let Some((x, y)) = page.alloc(width, height)
            {
                return Some(Region { page: i as u32, x, y, width, height });
            }
        }
        None
    }

    /// The most pages of kept sprites that one format has (see "One page
    /// of glyphs and paths" in the module text).
    pub fn kept_pages(&self) -> usize {
        let count = |format: PageFormat| self.pages.iter().filter(|p| p.pool == Pool::Kept && p.format == format).count();
        count(PageFormat::A8).max(count(PageFormat::Bgra8))
    }

    /// CPU bytes of the pages of `pool`.
    pub fn pool_bytes(&self, pool: Pool) -> usize {
        self.pages.iter().filter(|p| p.pool == pool).map(|p| p.pixels.len()).sum()
    }

    /// Note that `frame` draws from page `page`.
    pub fn touch(&mut self, page: u32, frame: u64) {
        if let Some(p) = self.pages.get_mut(page as usize) {
            p.last_used = frame;
            if self.notes > 0 && p.pool == Pool::Images {
                self.noted.push(page);
            }
        }
    }

    /// The last frame that drew from page `page`.
    pub fn last_used(&self, page: u32) -> u64 {
        self.pages.get(page as usize).map_or(0, |p| p.last_used)
    }

    /// The page of `pool` drawn from least recently, before `frame`.
    pub fn least_used(&self, pool: Pool, frame: u64) -> Option<u32> {
        self.pages.iter().enumerate().filter(|(_, p)| p.pool == pool && p.last_used < frame).min_by_key(|(_, p)| p.last_used).map(|(i, _)| i as u32)
    }

    /// Start to note the picture pages that are touched (a layer that is
    /// kept as a texture wants to know the pages its content reads).
    /// Give the result to [`Atlas::noted_pages`]. Notes can nest.
    pub fn note_pages(&mut self) -> usize {
        self.notes += 1;
        self.noted.len()
    }

    /// The picture pages touched since `mark` (from `note_pages`), each once.
    pub fn noted_pages(&mut self, mark: usize) -> Vec<u32> {
        let mut pages = self.noted[mark.min(self.noted.len())..].to_vec();
        rf_util::sort::sort(&mut pages);
        pages.dedup();
        self.notes = self.notes.saturating_sub(1);
        if self.notes == 0 {
            self.noted.clear();
        }
        pages
    }

    /// Give up page `page`: its pixels are freed, and its number is used
    /// again for the next new page. The backend keeps the texture for then.
    pub fn free_page(&mut self, page: u32) {
        if let Some(p) = self.pages.get_mut(page as usize) {
            *p = Page { format: p.format, pool: Pool::Free, last_used: 0, size: p.size, pixels: Vec::new(), shelves: Vec::new(), y: 0, dirty: None, parts: Vec::new() };
        }
    }

    /// Give up every page that is not of `pool`.
    pub fn free_all_but(&mut self, pool: Pool) {
        for i in 0..self.pages.len() as u32 {
            if self.pages[i as usize].pool != pool {
                self.free_page(i);
            }
        }
        // (no numbers are in use past the last page that stays)
        while self.pages.last().is_some_and(|p| p.pool == Pool::Free) {
            self.pages.pop();
        }
    }

    /// Free every region of one page: they may be handed out again (the
    /// page and its texture stay).
    pub fn clear_page(&mut self, page: u32) {
        if let Some(p) = self.pages.get_mut(page as usize) {
            p.shelves.clear();
            p.y = 0;
        }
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
        for p in &mut self.pages {
            p.dirty = None;
            p.parts.clear();
        }
    }

    /// Ask for a full upload of the used part of every page. Call it when the
    /// GPU textures were lost or made new.
    pub fn mark_all_dirty(&mut self) {
        for p in &mut self.pages {
            p.parts.clear();
            if p.y > 0 {
                p.dirty = Some([0, 0, p.size, p.y]);
            }
        }
    }

    /// Free all transient regions (call once per frame, before any alloc).
    pub fn recycle_transient(&mut self) {
        for p in self.pages.iter_mut().filter(|p| p.pool == Pool::Transient) {
            p.shelves.clear();
            p.y = 0;
        }
    }

    /// Drop every page. All regions handed out before are invalid after this.
    pub fn reset(&mut self) {
        self.pages.clear();
        self.noted.clear();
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
    fn a_full_page_of_kept_sprites_grows_inside_the_limit() {
        // room for an A8 page of 64 x 64 and a color page of 32 x 32
        let mut a = Atlas::new(32);
        a.set_kept_limit(64 * 64 + 32 * 32 * 4);
        let first = a.alloc(PageFormat::A8, 30, 20, false);
        a.write(first, &[0x7700_0000; 600], 30);
        a.clear_dirty();
        assert_eq!(a.pages()[0].size(), 32);
        // no room in the page: it grows, and the region stays where it is
        let second = a.alloc(PageFormat::A8, 30, 20, false);
        assert_eq!((second.page, a.pages().len(), a.pages()[0].size()), (0, 1, 64));
        assert_eq!(a.pages()[0].row(first.y + 19, first.x, first.x + 30), &[0x77; 30]);
        // all texels in use go up again: the texture is new
        assert_eq!(a.pages()[0].dirty(), Some([0, 0, 32, 20]));
        // a page of kept color sprites starts with half the side
        let color = a.alloc(PageFormat::Bgra8, 8, 8, false);
        assert_eq!((color.page, a.pages()[1].size()), (1, 16));
        // a sprite larger than that: the page grows to the page size (all the limit allows)
        let large = a.alloc(PageFormat::Bgra8, 20, 20, false);
        assert_eq!((large.page, a.pages()[1].size()), (1, 32));
        assert_eq!(a.alloc(PageFormat::Bgra8, 30, 30, false).page, 2, "the limit is reached: a second page");
        // the A8 page has room for four more; at twice the page size it does not grow again
        for _ in 0..5 {
            a.alloc(PageFormat::A8, 30, 20, false);
        }
        assert_eq!((a.pages()[0].size(), a.pages().len(), a.pages()[3].size()), (64, 4, 32));
        // transient pages and pages of pictures never grow
        assert_eq!(a.alloc(PageFormat::A8, 30, 30, true).page, 4);
        assert_eq!(a.alloc(PageFormat::A8, 30, 30, true).page, 5);
        // without a limit nothing grows (the default)
        let mut plain = Atlas::new(32);
        plain.alloc(PageFormat::A8, 30, 20, false);
        assert_eq!((plain.alloc(PageFormat::A8, 30, 20, false).page, plain.pages()[0].size()), (1, 32));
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

    #[test]
    fn a_page_given_up_is_used_again_and_picture_pages_stay() {
        let mut a = Atlas::new(32);
        let glyph = a.alloc(PageFormat::A8, 8, 8, false);
        let picture = a.alloc_in(PageFormat::Bgra8, 30, 30, Pool::Images);
        let path = a.alloc(PageFormat::Bgra8, 8, 8, false);
        assert_eq!((glyph.page, picture.page, path.page), (0, 1, 2));
        a.write(picture, &[0xFF11_2233; 900], 30);
        a.free_all_but(Pool::Images);
        assert_eq!(a.pages().len(), 2, "the last page went, page 0 is free");
        assert_eq!((a.pool(0), a.pool(1)), (Some(Pool::Free), Some(Pool::Images)));
        assert_eq!(a.bytes(), 32 * 32 * 4, "only the picture page has pixels");
        assert_eq!(a.pages()[1].row(picture.y, picture.x, picture.x + 1), &[0x33, 0x22, 0x11, 0xFF]);
        // the free number first, with the new format
        let color = a.alloc(PageFormat::Bgra8, 8, 8, false);
        assert_eq!((color.page, a.pages()[0].format()), (0, PageFormat::Bgra8));
        assert_eq!(a.alloc(PageFormat::A8, 8, 8, false).page, 2);
        // notes: the picture pages touched, each once
        let mark = a.note_pages();
        a.touch(1, 7);
        a.touch(0, 7);
        a.touch(1, 7);
        assert_eq!(a.noted_pages(mark), [1]);
        assert_eq!(a.last_used(1), 7);
    }
}
