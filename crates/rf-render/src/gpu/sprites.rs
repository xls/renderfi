//! Sprites: glyphs and vector paths drawn once by fatmap and kept in the atlas.
//!
//! A sprite is a region of an atlas page plus where it sits relative to a
//! whole-pixel origin. Sprites are cached by key:
//! - glyph: see [`GlyphKey`] (font, glyph, size in device pixels, x position
//!   within the pixel, and how it is hinted and smoothed). The pixels come
//!   from `crate::glyph`, which the CPU backend uses too.
//! - path: path id, the 2x2 part of the device transform, the position within
//!   the pixel (4 steps each way) and what is drawn (fill rule, stroke style,
//!   or both paints when one is a gradient).
//!
//! A very large path is not cached. It is cut to the visible area, split into
//! tiles and put in pages that are reused every frame.

use super::atlas::{Atlas, PageFormat, Pool, Region};
use super::{KIND_JOIN_BOTTOM, KIND_JOIN_LEFT, KIND_JOIN_RIGHT, KIND_JOIN_TOP};
use crate::mip;
use crate::color_glyph::{self, ColorGlyphKey};
use crate::cpu::{Path2D, build_path, rasterize_path};
use crate::glyph::{self, GlyphKey, NO_BOUNDS, Smoothing, device_bounds, grow, split_subpixel, subpixel_offset};
use crate::{FillRule, Image, Paint, Path, PathVerb, StrokeStyle, Transform};
use rf_text::{FontCollection, FontId, GlyphId};
use std::hash::{Hash, Hasher};

use rf_util::FastMap;

/// Where a cached drawing is: its atlas region and the offset of its top
/// left corner from the whole-pixel origin. An empty region draws nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    pub region: Region,
    pub offset: [i32; 2],
}

/// A glyph drawn for one transform (rotated or scaled text that stays).
/// Always gray and not hinted: the pixel rows of the text are not those of
/// the screen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransformedGlyphKey {
    pub font: FontId,
    pub glyph: GlyphId,
    /// Bits of the 2x2 part of the device transform times the size in pixels per em.
    pub linear: [u32; 4],
    /// Position within the pixel, x and y.
    pub sub: [u8; 2],
}

type FillPaint = (Paint, FillRule);
type StrokePaint = (Paint, StrokeStyle);

/// What of a path is drawn into one sprite.
#[derive(Clone, PartialEq)]
pub enum PathPart {
    /// Coverage of the fill. The color comes from the instance.
    Fill(FillRule),
    /// Coverage of the stroke. The color comes from the instance.
    Stroke(StrokeStyle),
    /// Fill then stroke in color (used when a paint is a gradient).
    Color(Option<FillPaint>, Option<StrokePaint>),
}

const WHITE: Paint = Paint::Solid(0xFFFF_FFFF);

impl PathPart {
    pub fn format(&self) -> PageFormat {
        match self {
            PathPart::Color(..) => PageFormat::Bgra8,
            _ => PageFormat::A8,
        }
    }

    /// The fill and stroke fatmap draws for this part.
    fn paints(&self) -> (Option<FillPaint>, Option<StrokePaint>) {
        match self {
            PathPart::Fill(rule) => (Some((WHITE, *rule)), None),
            PathPart::Stroke(style) => (None, Some((WHITE, style.clone()))),
            PathPart::Color(fill, stroke) => (fill.clone(), stroke.clone()),
        }
    }

    /// How far the drawing can reach outside the path's bounds (path units).
    fn outset(&self) -> f32 {
        let style = match self {
            PathPart::Fill(_) | PathPart::Color(_, None) => return 0.0,
            PathPart::Stroke(style) | PathPart::Color(_, Some((_, style))) => style,
        };
        // miter joins and square caps reach further than half the width
        style.width.abs() * 0.5 * style.miter_limit.max(1.5)
    }
}

#[derive(Clone, PartialEq)]
struct PathKey {
    id: u64,
    /// Bits of the 2x2 part of the device transform.
    linear: [u32; 4],
    sub: [u8; 2],
    part: PathPart,
}

// Keys with NaN never match and are drawn again each time: slow but harmless.
impl Eq for PathKey {}

impl Hash for PathKey {
    fn hash<H: Hasher>(&self, h: &mut H) {
        // The part is left out: parts of one path rarely collide, and `eq` checks it.
        self.id.hash(h);
        self.linear.hash(h);
        self.sub.hash(h);
    }
}

/// A fatmap path with its bounds (x0, y0, x1, y1) in its own units.
struct Shape {
    path: Path2D,
    bounds: [f32; 4],
}

fn path_bounds(verbs: &[PathVerb]) -> [f32; 4] {
    let mut b = NO_BOUNDS;
    for v in verbs {
        match *v {
            PathVerb::MoveTo(x, y) | PathVerb::LineTo(x, y) => grow(&mut b, x, y),
            PathVerb::QuadTo(cx, cy, x, y) => {
                grow(&mut b, cx, cy);
                grow(&mut b, x, y);
            }
            PathVerb::CubicTo(ax, ay, bx, by, x, y) => {
                grow(&mut b, ax, ay);
                grow(&mut b, bx, by);
                grow(&mut b, x, y);
            }
            PathVerb::Close => {}
        }
    }
    b
}

/// Places of pictures kept before old ones are dropped (`Sprites::places`).
const PLACES: usize = 4096;
/// Frames a place of a picture is kept (a minute at 60 frames a second).
const PLACE_FRAMES: u64 = 3600;
/// A picture drawn in the last frames (a second at 60 frames a second)
/// never waits for its upload (`Sprites::shown`).
const SHOWN_FRAMES: u64 = 60;
/// A page of pictures that is over the budget and was not drawn for this
/// many frames (ten seconds) is given up (`Sprites::begin_frame`).
const SPARE_PAGE_FRAMES: u64 = 600;
/// The glyphs and paths are started over for being in two pages
/// (`Sprites::spread`) no sooner than this many frames after they were
/// started over the last time.
const SPREAD_FRAMES: u64 = 600;

/// Where a picture is drawn: what tells a picture that takes the place of
/// another one (a new `src`) from a picture that is new on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// The thing that shows it (`Cmd::Image::key`, a node of a UI): the
    /// same while the thing scrolls or moves.
    Key(u64),
    /// No key: x, y, width and height in the frame, in pixels.
    At([i32; 4]),
}

/// What the atlas did with pictures, counted from the start
/// (`BuildStats::pictures`): shows a budget that is too small.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PictureCounts {
    /// Pictures made: scaled and copied into the atlas for the upload.
    pub made: u64,
    /// Pictures made again: the atlas had them before and dropped them.
    pub made_again: u64,
    /// Pages cleared for new pictures (the picture budget was full) or
    /// given up, their bytes, and the pictures that went with them.
    pub pages_cleared: u64,
    pub bytes_cleared: u64,
    pub dropped: u64,
    /// Times a new picture was left out of a frame (over the upload
    /// budget) and its place showed nothing.
    pub waited: u64,
    /// Times a new picture was left out of a frame and a kept copy at
    /// another size was drawn in its place.
    pub stood_in: u64,
    /// Pictures that came at once though the frame's upload time was
    /// used up, because a frame a moment ago showed them or their place.
    pub rushed: u64,
}

impl PictureCounts {
    /// What happened since `before`.
    pub fn since(&self, before: &PictureCounts) -> PictureCounts {
        PictureCounts {
            made: self.made - before.made,
            made_again: self.made_again - before.made_again,
            pages_cleared: self.pages_cleared - before.pages_cleared,
            bytes_cleared: self.bytes_cleared - before.bytes_cleared,
            dropped: self.dropped - before.dropped,
            waited: self.waited - before.waited,
            stood_in: self.stood_in - before.stood_in,
            rushed: self.rushed - before.rushed,
        }
    }
}

/// (image id, version, device width, device height)
/// Id, version, width, height, and the nearest pixel (`Sampling::Nearest`).
type ImageKey = (u64, u64, u32, u32, bool);

/// One tile of an image in the atlas. An image no larger than a page is one tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub region: Region,
    /// Offset of the tile from the image's top left corner.
    pub at: [i32; 2],
    /// `KIND_JOIN_*` flags: the edges the tile shares with another tile.
    /// The atlas holds one texel of that tile past each such edge.
    pub joined: u32,
}

/// The sprite cache and the atlas it draws into.
pub struct Sprites {
    atlas: Atlas,
    glyphs: FastMap<GlyphKey, Sprite>,
    transformed_glyphs: FastMap<TransformedGlyphKey, Sprite>,
    color_glyphs: FastMap<ColorGlyphKey, Sprite>,
    paths: FastMap<PathKey, Sprite>,
    /// Converted vector paths by `Path::id`. Only needed to draw a new sprite.
    shapes: FastMap<u64, Shape>,
    /// The volatile paths (as their keys) drawn into the atlas in this
    /// frame and in the frame before. A volatile path that comes again
    /// the same (a grid of a live chart, a canvas drawing that was set
    /// again but did not change here) is kept like any other path.
    volatile_now: rf_util::FastSet<PathKey>,
    volatile_before: rf_util::FastSet<PathKey>,
    /// Sprites drawn since the last `take_drawn`.
    drawn: usize,
    /// Glyph sprites drawn since the last `take_glyphs_drawn`, and the time it took.
    glyphs_drawn: (usize, std::time::Duration),
    /// Images kept in the atlas: (id, version, device width, height) -> tiles.
    images: FastMap<ImageKey, Vec<Tile>>,
    /// The version of each image seen in the last frame. An image that did
    /// not change since then is stored for good; one that changes every
    /// frame (a live 3D view) goes to pages that are reused each frame.
    image_versions: FastMap<u64, u64>,
    /// The images with a tile on each page of `Pool::Images`.
    page_images: FastMap<u32, Vec<ImageKey>>,
    /// The last kept copy of each image (by id): what a frame draws in
    /// its place while a new copy (another size) waits for its turn.
    latest: FastMap<u64, ImageKey>,
    /// The places where pictures were drawn: the last frame that drew one
    /// there, and the picture (its id). A new picture at a place that
    /// showed another picture in an earlier frame (a new `src`) never
    /// waits: the place would show nothing for a frame. (A picture in a
    /// kept layer is not drawn again in each frame: its place is
    /// remembered for a while, see `begin_frame`.)
    places: FastMap<Place, (u64, u64)>,
    /// The last frame that drew each picture (by id). A picture that was
    /// on screen a moment ago never waits for its upload, whatever took
    /// its copy from the atlas: it would show nothing for a frame.
    shown: FastMap<u64, u64>,
    /// The pictures (by id) the atlas dropped, to count the ones made again.
    dropped: rf_util::FastSet<u64>,
    counts: PictureCounts,
    /// Bytes the image pages may take before the least recently drawn
    /// page is cleared for new pictures.
    image_budget: usize,
    /// Frames begun (`begin_frame`).
    frame: u64,
    /// The time new pictures may take per frame (`set_upload_budget`).
    upload_budget: Option<std::time::Duration>,
    /// The time new pictures took in this frame.
    upload_spent: std::time::Duration,
    /// New pictures left out of this frame: over the budget.
    waiting: usize,
    /// Counts the sprites that hold for one frame only (in pages that are
    /// used again in the next frame) and the pictures left out: instances
    /// made from them cannot be used again (`keep.rs`).
    passing: u32,
    /// Counts the times regions of the atlas were given up: the sprites
    /// handed out before may be gone.
    generation: u64,
    /// The frame before which the glyphs and paths were started over the
    /// last time (0: never), and the pages of one format that the frame
    /// right after it needed (0: not known yet). See `spread`.
    started: u64,
    fresh_pages: usize,
}

impl Sprites {
    pub fn new(page_size: u32) -> Sprites {
        Sprites {
            atlas: Atlas::new(page_size),
            glyphs: FastMap::default(),
            transformed_glyphs: FastMap::default(),
            color_glyphs: FastMap::default(),
            paths: FastMap::default(),
            shapes: FastMap::default(),
            volatile_now: rf_util::FastSet::default(),
            volatile_before: rf_util::FastSet::default(),
            drawn: 0,
            glyphs_drawn: (0, std::time::Duration::ZERO),
            images: FastMap::default(),
            image_versions: FastMap::default(),
            page_images: FastMap::default(),
            latest: FastMap::default(),
            places: FastMap::default(),
            shown: FastMap::default(),
            dropped: rf_util::FastSet::default(),
            counts: PictureCounts::default(),
            image_budget: usize::MAX,
            frame: 0,
            upload_budget: None,
            upload_spent: std::time::Duration::ZERO,
            waiting: 0,
            passing: 0,
            generation: 0,
            started: 0,
            fresh_pages: 0,
        }
    }

    /// True when the kept glyphs and paths should be started over
    /// (`reset_sprites`) because they are in two pages of one format: a
    /// draw call reads one page of each format, so text whose glyphs are
    /// in two pages is a draw call for each change of page (`atlas.rs`,
    /// "One page of glyphs and paths"). Only when the frame right after
    /// the last start needed one page (else one screen needs two, and a
    /// new start gains nothing), and not more often than every
    /// [`SPREAD_FRAMES`] frames. Call it before `begin_frame`.
    pub fn spread(&mut self) -> bool {
        let pages = self.atlas.kept_pages();
        // (the first frame after a start has just been built)
        if self.frame == self.started + 1 {
            self.fresh_pages = pages;
        }
        pages > 1 && self.fresh_pages == 1 && self.frame >= self.started + SPREAD_FRAMES
    }

    /// For memory reports: (glyph sprites, path sprites, image tiles) and
    /// about the bytes of their tables.
    pub fn memory(&self) -> ((usize, usize), (usize, usize)) {
        use rf_util::mem::map_bytes;
        let glyphs = self.glyphs.len() + self.transformed_glyphs.len() + self.color_glyphs.len();
        let glyph_bytes = map_bytes(&self.glyphs) + map_bytes(&self.transformed_glyphs) + map_bytes(&self.color_glyphs);
        let other = self.paths.len() + self.images.len() + self.shapes.len();
        let other_bytes = map_bytes(&self.paths) + map_bytes(&self.images) + map_bytes(&self.shapes) + map_bytes(&self.image_versions);
        ((glyph_bytes, glyphs), (other_bytes, other))
    }

    /// The bytes of atlas pages pictures may use. Over it, a new picture
    /// goes into the page drawn least recently, whose pictures are
    /// forgotten (drawn again from their pixels if they show again). A
    /// grid of thousands of photos scrolls through a few pages. A page
    /// that this frame or the frame before drew from is never taken: when
    /// the pictures on screen need more than the budget, the pages grow
    /// past it (and are given up again when they were not drawn for a while).
    pub fn set_image_budget(&mut self, bytes: usize) {
        self.image_budget = bytes;
    }

    pub fn image_budget(&self) -> usize {
        self.image_budget
    }

    /// The pictures of these atlas pages count as drawn in this frame (a
    /// layer shown from its kept texture, `layers.rs`).
    pub fn touch_pages(&mut self, pages: &[u32]) {
        for &page in pages {
            self.atlas.touch(page, self.frame);
        }
    }

    /// See [`PictureCounts`].
    pub fn picture_counts(&self) -> PictureCounts {
        self.counts
    }

    /// The time new still pictures may take per frame: scaling them and
    /// copying them into the atlas (which the backend then uploads). A
    /// picture that comes after the time is used up is left out of the
    /// frame ([`Sprites::take_waiting`]) and comes in a later one, so many
    /// pictures that arrive at once (a grid of photos that scrolls) are
    /// spread over frames and no frame takes long. The first new picture
    /// of a frame always comes. `None` (the default): no limit, as for
    /// pictures rendered offscreen.
    pub fn set_upload_budget(&mut self, budget: Option<std::time::Duration>) {
        self.upload_budget = budget;
    }

    /// New pictures left out of the frame since the last call (over the
    /// upload budget): draw another frame for them.
    pub fn take_waiting(&mut self) -> usize {
        std::mem::take(&mut self.waiting)
    }

    /// The number of the frame being built.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// See the field `passing`.
    pub fn passing(&self) -> u32 {
        self.passing
    }

    /// See the field `generation`.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    pub fn atlas_mut(&mut self) -> &mut Atlas {
        &mut self.atlas
    }

    pub fn take_drawn(&mut self) -> usize {
        std::mem::take(&mut self.drawn)
    }

    /// Glyphs drawn since the last call, and the microseconds that took.
    pub fn take_glyphs_drawn(&mut self) -> (usize, u128) {
        let (n, time) = std::mem::take(&mut self.glyphs_drawn);
        (n, time.as_micros())
    }

    /// Start a frame: the pages for uncached sprites are free again.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        self.upload_spent = std::time::Duration::ZERO;
        self.atlas.recycle_transient();
        std::mem::swap(&mut self.volatile_now, &mut self.volatile_before);
        self.volatile_now.clear();
        if self.frame.is_multiple_of(64) {
            let frame = self.frame;
            // places not drawn for a minute go, when there are many
            if self.places.len() > PLACES {
                self.places.retain(|_, f| f.0 + PLACE_FRAMES > frame);
            }
            if self.shown.len() > PLACES {
                self.shown.retain(|_, f| *f + SHOWN_FRAMES > frame);
            }
            if self.dropped.len() > 4 * PLACES {
                self.dropped.clear();
            }
            self.free_spare_pages();
        }
        if self.shapes.len() > 256 {
            self.shapes.clear();
        }
    }

    /// Forget every sprite and free the atlas.
    #[cfg(test)]
    pub fn reset(&mut self) {
        self.forget_sprites();
        for keys in std::mem::take(&mut self.page_images).into_values() {
            self.dropped.extend(keys.iter().map(|k| k.0));
        }
        self.counts.dropped += self.images.len() as u64;
        self.images.clear();
        self.latest.clear();
        self.atlas.reset();
    }

    /// Forget the glyphs and paths and free their pages (the atlas of
    /// glyphs and paths grew past its budget). The pictures stay: a
    /// picture is large, and a frame that makes all pictures on screen
    /// again takes long.
    pub fn reset_sprites(&mut self) {
        self.forget_sprites();
        self.atlas.free_all_but(Pool::Images);
        (self.started, self.fresh_pages) = (self.frame, 0);
    }

    fn forget_sprites(&mut self) {
        self.glyphs.clear();
        self.transformed_glyphs.clear();
        self.color_glyphs.clear();
        self.paths.clear();
        self.volatile_now.clear();
        self.volatile_before.clear();
        self.generation += 1;
    }

    /// Bytes of the pages of glyphs and paths (all but the pictures).
    pub fn sprite_bytes(&self) -> usize {
        self.atlas.bytes() - self.atlas.pool_bytes(Pool::Images)
    }

    /// Give up the picture pages over the budget that were not drawn for a
    /// while (the pages grew for a screen full of pictures, see
    /// `set_image_budget`).
    fn free_spare_pages(&mut self) {
        while self.atlas.pool_bytes(Pool::Images) > self.image_budget
            && let Some(page) = self.atlas.least_used(Pool::Images, self.frame.saturating_sub(SPARE_PAGE_FRAMES))
        {
            self.drop_page(page);
            self.atlas.free_page(page);
            self.counts.pages_cleared += 1;
            self.counts.bytes_cleared += (self.atlas.page_size() as u64).pow(2) * 4;
        }
    }

    /// Forget the pictures of a page.
    fn drop_page(&mut self, page: u32) {
        let last_used = self.atlas.last_used(page);
        for key in self.page_images.remove(&page).unwrap_or_default() {
            // (a large picture has tiles on more pages: it goes once)
            if self.images.remove(&key).is_none() {
                continue;
            }
            if self.latest.get(&key.0) == Some(&key) {
                self.latest.remove(&key.0);
            }
            // a kept piece or a kept layer may have drawn it after its last `image`
            let shown = self.shown.entry(key.0).or_insert(0);
            *shown = (*shown).max(last_used);
            self.dropped.insert(key.0);
            self.counts.dropped += 1;
        }
        self.generation += 1;
    }

    /// Forget everything made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.reset_sprites();
    }

    /// The tiles that show `image` at `width x height` device pixels, added
    /// to `out`. Scaling is done once on the CPU and cached: bilinear, from
    /// the smaller copy that fits when the image is shown much smaller
    /// (`crate::mip`). An image the size of its box (a 3D view rendered at
    /// its display size) is copied as is.
    ///
    /// `place` is where the picture is drawn. Over the upload budget a new
    /// picture waits for a later frame; then the tiles of a kept copy of
    /// the same image at another size stand in, and the result is that
    /// copy's size (draw it scaled to the box). A picture that has no such
    /// copy shows nothing while it waits. It never waits when a frame a
    /// moment ago showed it, or showed another picture at its place: the
    /// place would show nothing for a frame.
    pub fn image(&mut self, image: &Image, place: Place, width: u32, height: u32, nearest: bool, out: &mut Vec<Tile>) -> Option<(u32, u32)> {
        if width == 0 || height == 0 || image.width == 0 || image.height == 0 {
            return None;
        }
        let before = out.len();
        let size = self.image_tiles(image, place, width, height, nearest, out);
        // (a place counts once a picture is drawn there)
        if out.len() > before {
            if self.upload_budget.is_some() {
                self.places.insert(place, (self.frame, image.id()));
            }
            self.shown.insert(image.id(), self.frame);
        }
        size
    }

    /// A frame a moment ago showed this picture, or an earlier frame
    /// showed another picture at its place: it must not wait.
    ///
    /// A place without a key is pixels of the frame. In a list that
    /// scrolls, other pictures pass over the same pixels all the time, so
    /// only the frame right before counts there.
    fn shown_before(&self, id: u64, place: Place) -> bool {
        let frame = self.frame;
        self.shown.get(&id).is_some_and(|&f| f + SHOWN_FRAMES >= frame)
            || self.places.get(&place).is_some_and(|&(f, picture)| {
                picture != id
                    && match place {
                        Place::Key(_) => f != frame,
                        Place::At(_) => f + 1 == frame,
                    }
            })
    }

    /// `image` without the note of its place.
    fn image_tiles(&mut self, image: &Image, place: Place, width: u32, height: u32, nearest: bool, out: &mut Vec<Tile>) -> Option<(u32, u32)> {
        let key = (image.id(), image.version(), width, height, nearest);
        if let Some(tiles) = self.images.get(&key) {
            for t in tiles {
                self.atlas.touch(t.region.page, self.frame);
            }
            out.extend_from_slice(tiles);
            return None;
        }
        // A box that moves by a part of a pixel may come one pixel larger
        // or smaller (its edges are put on pixels one by one). The kept
        // copy is drawn for it, scaled by that pixel: nothing is made.
        // (Not when this frame drew the picture already: two boxes of one
        // frame that differ by a pixel each get their own copy.)
        if let Some(k) = self.latest.get(&image.id()).copied()
            && k != key
            && self.shown.get(&image.id()) != Some(&self.frame)
            && (k.1, k.4) == (key.1, key.4)
            && k.2.abs_diff(width) <= 1
            && k.3.abs_diff(height) <= 1
            && let Some(tiles) = self.images.get(&k)
        {
            for t in tiles {
                self.atlas.touch(t.region.page, self.frame);
            }
            out.extend_from_slice(tiles);
            return Some((k.2, k.3));
        }
        rf_trace::zone!("gpu.image.new");
        // a new image (version 1) is most likely a still picture: keep it;
        // after that, keep an image only when its version did not change
        let last = self.image_versions.insert(image.id(), image.version());
        let steady = last == Some(image.version()) || (last.is_none() && image.version() == 1);
        // (only still pictures wait: a picture that changes every frame, a
        // video or a 3D view, is drawn each time)
        let timed = self.upload_budget.filter(|_| steady);
        if let Some(budget) = timed
            && self.upload_spent > budget
        {
            // a kept copy at another size stands in while this one waits
            let stand_in = self.latest.get(&image.id()).and_then(|k| Some((*k, self.images.get(k)?)));
            if let Some((k, tiles)) = stand_in {
                self.waiting += 1;
                self.passing += 1;
                self.counts.stood_in += 1;
                for t in tiles {
                    self.atlas.touch(t.region.page, self.frame);
                }
                out.extend_from_slice(tiles);
                return Some((k.2, k.3));
            }
            if !self.shown_before(image.id(), place) {
                self.waiting += 1;
                self.passing += 1;
                self.counts.waited += 1;
                return None;
            }
            self.counts.rushed += 1;
        }
        if !steady {
            self.passing += 1;
        }
        let started = timed.map(|_| rf_util::time::Instant::now());
        let (small, scaled);
        let level = mip::level_for(image.width, image.height, width as f32, height as f32);
        let (source_width, source_height, source): (u32, u32, &[u32]) = if level == 0 {
            (image.width, image.height, &image.pixels)
        } else {
            small = mip::level(image.width, image.height, &image.pixels, level);
            (small.width, small.height, &small.pixels)
        };
        let pixels: &[u32] = if (width, height) == (source_width, source_height) {
            source
        } else if nearest {
            scaled = resample_nearest(source, source_width, source_height, width, height);
            &scaled
        } else {
            scaled = resample(source, source_width, source_height, width, height);
            &scaled
        };
        // Tiles no larger than a page. A tile also holds one texel of each
        // tile next to it, so a filter can read across the shared edge.
        let page = self.atlas.page_size();
        let step = |size: u32| if size <= page { size } else { page - 2 };
        let (step_x, step_y) = (step(width), step(height));
        let mut tiles = Vec::new();
        for ty in (0..height).step_by(step_y as usize) {
            for tx in (0..width).step_by(step_x as usize) {
                let (tw, th) = ((width - tx).min(step_x), (height - ty).min(step_y));
                let (left, top, right, bottom) = ((tx > 0) as u32, (ty > 0) as u32, (tx + tw < width) as u32, (ty + th < height) as u32);
                let (ow, oh) = (tw + left + right, th + top + bottom);
                let outer = if steady { self.alloc_image(ow, oh) } else { self.atlas.alloc(PageFormat::Bgra8, ow, oh, true) };
                let start = ((ty - top) * width + tx - left) as usize;
                self.atlas.write(outer, &pixels[start..], width as usize);
                let region = Region { x: outer.x + left, y: outer.y + top, width: tw, height: th, ..outer };
                let joined = (left * KIND_JOIN_LEFT) | (top * KIND_JOIN_TOP) | (right * KIND_JOIN_RIGHT) | (bottom * KIND_JOIN_BOTTOM);
                tiles.push(Tile { region, at: [tx as i32, ty as i32], joined });
            }
        }
        self.drawn += 1;
        if steady {
            self.counts.made += 1;
            self.counts.made_again += self.dropped.contains(&image.id()) as u64;
        }
        if let Some(t) = started {
            self.upload_spent += t.elapsed();
        }
        out.extend_from_slice(&tiles);
        if steady {
            for t in &tiles {
                self.atlas.touch(t.region.page, self.frame);
                let on_page = self.page_images.entry(t.region.page).or_default();
                if on_page.last() != Some(&key) {
                    on_page.push(key);
                }
            }
            self.images.insert(key, tiles);
            self.latest.insert(image.id(), key);
        }
        None
    }

    /// A region for a kept picture: in an image page with room; over the
    /// budget, in the page drawn least recently (its pictures are dropped);
    /// else in a new page.
    ///
    /// A page that this frame or the frame before drew from is never
    /// taken. A picture of the frame before most likely comes again later
    /// in this frame: without its page it would be made again, in the
    /// place of the next page, and so on through all pictures on screen,
    /// in every frame that brings a new picture (a scroll).
    fn alloc_image(&mut self, width: u32, height: u32) -> Region {
        if let Some(r) = self.atlas.try_alloc(PageFormat::Bgra8, width, height, Pool::Images) {
            return r;
        }
        let page_bytes = self.atlas.page_size() as usize * self.atlas.page_size() as usize * 4;
        if self.atlas.pool_bytes(Pool::Images) + page_bytes > self.image_budget
            && let Some(page) = self.atlas.least_used(Pool::Images, self.frame.saturating_sub(1))
        {
            self.drop_page(page);
            self.atlas.clear_page(page);
            self.counts.pages_cleared += 1;
            self.counts.bytes_cleared += page_bytes as u64;
            if let Some(r) = self.atlas.try_alloc(PageFormat::Bgra8, width, height, Pool::Images) {
                return r;
            }
        }
        self.atlas.alloc_in(PageFormat::Bgra8, width, height, Pool::Images)
    }

    /// The sprite of a glyph. The origin is the pen position, snapped.
    #[inline]
    pub fn glyph(&mut self, key: GlyphKey, fonts: &FontCollection) -> Sprite {
        if let Some(s) = self.glyphs.get(&key) {
            return *s;
        }
        let t0 = rf_util::time::Instant::now();
        let mask = glyph::rasterize(fonts, &key, self.atlas.page_size());
        let format = if matches!(key.mode.smoothing(), Smoothing::Lcd(_)) { PageFormat::Bgra8 } else { PageFormat::A8 };
        let sprite = self.store_glyph(mask, format);
        self.glyphs_drawn.0 += 1;
        self.glyphs_drawn.1 += t0.elapsed();
        self.glyphs.insert(key, sprite);
        sprite
    }

    /// The sprite of a colour glyph (an emoji), in the colour pages.
    #[inline(never)]
    pub fn color_glyph(&mut self, key: ColorGlyphKey, fonts: &FontCollection) -> Sprite {
        if let Some(s) = self.color_glyphs.get(&key) {
            return *s;
        }
        let t0 = rf_util::time::Instant::now();
        let mask = color_glyph::rasterize(fonts, &key, self.atlas.page_size());
        let sprite = self.store_glyph(mask, PageFormat::Bgra8);
        self.glyphs_drawn.0 += 1;
        self.glyphs_drawn.1 += t0.elapsed();
        self.color_glyphs.insert(key, sprite);
        sprite
    }

    /// The sprite of a glyph seen through a transform. The origin is where
    /// the pen position lands, snapped.
    pub fn transformed_glyph(&mut self, key: TransformedGlyphKey, fonts: &FontCollection) -> Sprite {
        if let Some(s) = self.transformed_glyphs.get(&key) {
            return *s;
        }
        let mask = glyph::rasterize_transformed(fonts, key.font, key.glyph, key.linear.map(f32::from_bits), key.sub, self.atlas.page_size());
        let sprite = self.store_glyph(mask, PageFormat::A8);
        self.transformed_glyphs.insert(key, sprite);
        sprite
    }

    /// Put the pixels of a glyph into the atlas. No pixels: an empty sprite.
    fn store_glyph(&mut self, mask: Option<glyph::GlyphMask>, format: PageFormat) -> Sprite {
        let Some(mask) = mask else { return Sprite::default() };
        self.drawn += 1;
        let region = self.atlas.alloc(format, mask.width, mask.height, false);
        self.atlas.write(region, &mask.pixels, mask.width as usize);
        Sprite { region, offset: mask.offset }
    }

    /// Sprites that draw one part of `path`, added to `out` with the device
    /// position of their top left corner.
    ///
    /// `device` maps path units to device pixels. `visible` is the part of the
    /// target that can show (x0, y0, x1, y1); only a very large path is cut to it.
    pub fn path(&mut self, path: &Path, device: &Transform, part: PathPart, visible: &[f32; 4], out: &mut Vec<(Region, [i32; 2])>) {
        let ((ix, sub_x), (iy, sub_y)) = (split_subpixel(device[4]), split_subpixel(device[5]));
        let key = PathKey { id: path.id(), linear: [device[0], device[1], device[2], device[3]].map(f32::to_bits), sub: [sub_x, sub_y], part };
        if let Some(s) = self.paths.get(&key) {
            if s.region.width > 0 {
                out.push((s.region, [ix + s.offset[0], iy + s.offset[1]]));
            }
            return;
        }
        let shape = self.shapes.entry(key.id).or_insert_with(|| Shape { path: build_path(&path.verbs), bounds: path_bounds(&path.verbs) });
        let pad = key.part.outset();
        let bounds = [shape.bounds[0] - pad, shape.bounds[1] - pad, shape.bounds[2] + pad, shape.bounds[3] + pad];
        // the transform relative to the whole-pixel origin
        let local = [device[0], device[1], device[2], device[3], subpixel_offset(sub_x), subpixel_offset(sub_y)];
        let (fill, stroke) = key.part.paints();
        let format = key.part.format();
        let page = self.atlas.page_size() as i32;
        let (atlas, drawn) = (&mut self.atlas, &mut self.drawn);
        let mut draw = |transient: bool, b: [i32; 4]| {
            *drawn += 1;
            store(atlas, format, transient, b, &shape.path, &local, fill.as_ref(), stroke.as_ref())
        };

        let Some(b) = device_bounds(&bounds, &local) else {
            self.paths.insert(key, Sprite::default());
            return;
        };
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        // a path squashed to nothing (a scale of 0 in an animation) draws nothing
        if w <= 0 || h <= 0 {
            self.paths.insert(key, Sprite::default());
            return;
        }
        // a volatile path is kept once it came the same in two frames
        let keep = !path.is_volatile() || self.volatile_before.contains(&key) || {
            self.volatile_now.insert(key.clone());
            false
        };
        if w <= page && h <= page && w as i64 * h as i64 <= page as i64 * page as i64 / 4 && keep {
            let sprite = draw(false, b);
            out.push((sprite.region, [ix + b[0], iy + b[1]]));
            self.paths.insert(key, sprite);
            return;
        }
        // Too large to keep: draw only what can show, in tiles, into pages reused next frame.
        self.passing += 1;
        let x0 = b[0].max(visible[0].floor() as i32 - ix);
        let y0 = b[1].max(visible[1].floor() as i32 - iy);
        let x1 = b[2].min(visible[2].ceil() as i32 - ix);
        let y1 = b[3].min(visible[3].ceil() as i32 - iy);
        for ty in (y0..y1).step_by(page as usize) {
            for tx in (x0..x1).step_by(page as usize) {
                let sprite = draw(true, [tx, ty, (tx + page).min(x1), (ty + page).min(y1)]);
                out.push((sprite.region, [ix + tx, iy + ty]));
            }
        }
    }
}

/// Bilinear resampling of premultiplied pixels (`source_width x
/// source_height`) to `width x height`.
///
/// Done in two steps: each source row that is needed is scaled along x
/// once, into a row of `f32` channels; an output row is then the mix of
/// two such rows. A scaled row is kept for the next output row, which
/// often needs it again. The sums are the ones a pixel by pixel filter
/// makes, in the same order, so the result is the same to the bit
/// (`resample_matches_the_plain_filter`). Nothing here calls into libm.
/// Scale with the nearest source pixel for each output pixel (CSS
/// `image-rendering: pixelated`): pixel art stays sharp.
fn resample_nearest(pixels: &[u32], source_width: u32, source_height: u32, width: u32, height: u32) -> Vec<u32> {
    let pick = |i: u32, size: u32, source: u32| (((i as u64 * 2 + 1) * source as u64 / (size as u64 * 2)) as usize).min(source as usize - 1);
    let columns: Vec<usize> = (0..width).map(|x| pick(x, width, source_width)).collect();
    let mut out = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        let row = pick(y, height, source_height) * source_width as usize;
        out.extend(columns.iter().map(|&x| pixels[row + x]));
    }
    out
}

fn resample(pixels: &[u32], source_width: u32, source_height: u32, width: u32, height: u32) -> Vec<u32> {
    let (sw, sh) = (source_width as f32, source_height as f32);
    // where an output pixel reads: (first source pixel, the next one, how
    // much of the next one). `at` is never below -0.5.
    let place = |at: f32, last: i64| {
        let floor = if at < 0.0 { -1.0 } else { at as i64 as f32 };
        let first = floor as i64;
        (first.clamp(0, last) as usize, (first + 1).clamp(0, last) as usize, at - floor)
    };
    let (last_x, last_y) = (sw as i64 - 1, sh as i64 - 1);
    let columns: Vec<(u32, u32, f32)> = (0..width)
        .map(|x| {
            let (a, b, t) = place((x as f32 + 0.5) * sw / width as f32 - 0.5, last_x);
            (a as u32, b as u32, t)
        })
        .collect();
    let stride = source_width as usize;
    // one source row scaled along x
    let scale_row = |row: usize, out: &mut [[f32; 4]]| {
        let source = &pixels[row * stride..(row + 1) * stride];
        for (o, &(a, b, t)) in out.iter_mut().zip(&columns) {
            let (a, b) = (source[a as usize].to_le_bytes(), source[b as usize].to_le_bytes());
            for k in 0..4 {
                let (a, b) = (a[k] as f32, b[k] as f32);
                o[k] = a + (b - a) * t;
            }
        }
    };
    let mut out = vec![0u32; width as usize * height as usize];
    // the two scaled rows of the output row before, and which rows they are
    let mut rows = [vec![[0f32; 4]; width as usize], vec![[0f32; 4]; width as usize]];
    let mut held = [usize::MAX; 2];
    for (y, line) in out.chunks_exact_mut(width as usize).enumerate() {
        let (r0, r1, ty) = place((y as f32 + 0.5) * sh / height as f32 - 0.5, last_y);
        // (going down the picture, the lower row of the last line is most
        // often the upper row of this one)
        if held[0] != r0 && held[1] == r0 {
            rows.swap(0, 1);
            held.swap(0, 1);
        }
        for (k, r) in [r0, r1].into_iter().enumerate() {
            if held[k] != r {
                if k == 1 && r == r0 {
                    let (top, bottom) = rows.split_at_mut(1);
                    bottom[0].copy_from_slice(&top[0]);
                } else {
                    scale_row(r, &mut rows[k]);
                }
                held[k] = r;
            }
        }
        for (o, (top, bottom)) in line.iter_mut().zip(rows[0].iter().zip(&rows[1])) {
            let mut bytes = [0u8; 4];
            for k in 0..4 {
                let v = top[k] + (bottom[k] - top[k]) * ty;
                // round to nearest, halves away from zero (v is 0 to 255)
                let whole = v as i32;
                bytes[k] = (whole + ((v - whole as f32) >= 0.5) as i32).clamp(0, 255) as u8;
            }
            *o = u32::from_le_bytes(bytes);
        }
    }
    out
}

/// Draw a shape with fatmap and put the pixels into the atlas. `bounds` is the
/// part to draw (x0, y0, x1, y1) in the space `t` maps to.
#[allow(clippy::too_many_arguments)]
fn store(
    atlas: &mut Atlas,
    format: PageFormat,
    transient: bool,
    bounds: [i32; 4],
    path: &Path2D,
    t: &Transform,
    fill: Option<&FillPaint>,
    stroke: Option<&StrokePaint>,
) -> Sprite {
    let (width, height) = ((bounds[2] - bounds[0]).max(0) as u32, (bounds[3] - bounds[1]).max(0) as u32);
    if width == 0 || height == 0 {
        return Sprite::default();
    }
    let t = [t[0], t[1], t[2], t[3], t[4] - bounds[0] as f32, t[5] - bounds[1] as f32];
    let surface = rasterize_path(width, height, path, &t, fill, stroke);
    let region = atlas.alloc(format, width, height, transient);
    let (pixels, stride) = surface.pixels();
    atlas.write(region, pixels, stride as usize);
    Sprite { region, offset: [bounds[0], bounds[1]] }
}

#[cfg(test)]
mod resample_tests {
    use super::resample;

    /// The filter written pixel by pixel: what `resample` must be equal to.
    fn plain(pixels: &[u32], source_width: u32, source_height: u32, width: u32, height: u32) -> Vec<u32> {
        let (sw, sh) = (source_width as f32, source_height as f32);
        let mut out = Vec::with_capacity(width as usize * height as usize);
        let px = |x: i64, y: i64| pixels[(y.clamp(0, sh as i64 - 1) * source_width as i64 + x.clamp(0, sw as i64 - 1)) as usize];
        for y in 0..height {
            let fy = (y as f32 + 0.5) * sh / height as f32 - 0.5;
            let (y0, ty) = (fy.floor() as i64, fy - fy.floor());
            for x in 0..width {
                let fx = (x as f32 + 0.5) * sw / width as f32 - 0.5;
                let (x0, tx) = (fx.floor() as i64, fx - fx.floor());
                let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
                let mut v = 0u32;
                for shift in [0, 8, 16, 24] {
                    let ch = |p: u32| ((p >> shift) & 0xFF) as f32;
                    let top = ch(a) + (ch(b) - ch(a)) * tx;
                    let bottom = ch(c) + (ch(d) - ch(c)) * tx;
                    v |= ((top + (bottom - top) * ty).round().clamp(0.0, 255.0) as u32) << shift;
                }
                out.push(v);
            }
        }
        out
    }

    #[test]
    fn resample_matches_the_plain_filter() {
        // pictures with noise, with flat parts and with hard edges
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let sizes = [(1, 1), (2, 3), (7, 5), (16, 16), (33, 20), (64, 47), (129, 97)];
        let targets = [(1, 1), (3, 2), (5, 9), (16, 16), (31, 33), (64, 64), (100, 77), (200, 150), (257, 3)];
        for (kind, &(sw, sh)) in sizes.iter().enumerate() {
            let pixels: Vec<u32> = (0..sw * sh)
                .map(|i| match kind % 3 {
                    0 => next() as u32,
                    1 => [0, 0xFFFF_FFFF, 0xFF00_00FF, 0x8040_2010][(i / 3 % 4) as usize],
                    _ => (next() as u32) & 0x0F0F_0F0F | if i % sw < sw / 2 { 0xF000_00F0 } else { 0 },
                })
                .collect();
            for &(w, h) in &targets {
                assert!(resample(&pixels, sw, sh, w, h) == plain(&pixels, sw, sh, w, h), "{sw}x{sh} to {w}x{h}");
            }
        }
    }
}
