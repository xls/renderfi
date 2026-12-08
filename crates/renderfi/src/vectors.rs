//! Vector images: SVG parsed once into display-list paths, then reused.

use rf_core::style::{ObjectFit, ObjectPlace};
use rf_render::svg::{DrawEnv, Picture};
use rf_render::{DisplayList, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A parsed SVG, ready to draw at any size.
#[derive(Debug)]
pub struct VectorImage {
    pub width: f32,
    pub height: f32,
    picture: Picture,
    /// The SVG text: the picture is made again for the CSS paint values
    /// (`fill`, `stroke` ...) of the nodes that show it.
    source: Arc<str>,
    /// The limit of the pixels of the pictures inside (`parse_limited`).
    max_pixels: u64,
    /// The pictures made for CSS paint values, by the handle of the
    /// values (rf_core::svg_paint), the newest last.
    styled: Mutex<Vec<(u32, Arc<Picture>)>>,
    /// The elements of the SVG, for the page's rules for them
    /// (svg_shapes.rs): read the first time a sheet has such rules.
    shapes: std::sync::OnceLock<Vec<rf_svg::Shape>>,
    /// A number no other parsed SVG has (a mask made with it is kept by it).
    id: u64,
    /// The root's `width` and `height` are given (not in `%`), and it has
    /// a ratio (a `viewBox`, or both sizes): the natural size CSS sees
    /// when the SVG is the image of a `url()` (CSS Images 3).
    natural: (bool, bool, bool),
}

/// Most pictures one SVG keeps for CSS paint values: the states of an
/// icon (normal, hover, active ...). An animation of a value makes one
/// in each frame; the oldest goes.
pub(crate) const MOST_STYLED: usize = 6;

impl VectorImage {
    pub fn parse(src: &str) -> Result<VectorImage, rf_svg::Error> {
        Self::parse_limited(src, u64::MAX)
    }

    /// [`VectorImage::parse`] for an SVG that is not trusted: the
    /// pictures inside it may have `max_pixels` pixels together.
    pub(crate) fn parse_limited(src: &str, max_pixels: u64) -> Result<VectorImage, rf_svg::Error> {
        let picture = Picture::with_pixel_limit(&rf_svg::parse(src)?, max_pixels);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let natural = root_sizes(src);
        Ok(VectorImage { width: picture.width, height: picture.height, picture, source: src.into(), max_pixels, styled: Mutex::default(), shapes: std::sync::OnceLock::new(), id, natural })
    }

    /// The size of the SVG as the image of a CSS `url()` drawn in an area
    /// of `area` px, before `background-size` (CSS Images 3, default
    /// sizing): its `width` and `height`; a side that is not given comes
    /// from the other side and the ratio, else from the area; with no
    /// size at all, the ratio fitted into the area; with no ratio either,
    /// the area.
    pub(crate) fn css_size(&self, area: (f32, f32)) -> (f32, f32) {
        let (w, h, ratio) = self.natural;
        let (aw, ah) = area;
        match (w, h) {
            (true, true) => (self.width, self.height),
            (true, false) => (self.width, if ratio { self.height } else { ah }),
            (false, true) => (if ratio { self.width } else { aw }, self.height),
            (false, false) if ratio && self.width > 0.0 && self.height > 0.0 => {
                let k = (aw / self.width).min(ah / self.height);
                (self.width * k, self.height * k)
            }
            (false, false) => area,
        }
    }

    /// Draw as the image of a CSS `url()`: the picture fitted and centred
    /// in an image of `size` px (`preserveAspectRatio` as `meet`), and
    /// that image stretched over `rect`. `currentColor` is black, as in an
    /// SVG that browsers show as an image. The paths are drawn at the
    /// screen's scale, so the edges stay sharp at every scale.
    pub(crate) fn draw_css(&self, dl: &mut DisplayList, rect: Rect, size: (f32, f32), opacity: f32) {
        let (sw, sh) = size;
        if self.width <= 0.0 || self.height <= 0.0 || sw <= 0.0 || sh <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 || opacity <= 0.0 {
            return;
        }
        let s = (sw / self.width).min(sh / self.height);
        let (kx, ky) = (rect.width / sw, rect.height / sh);
        let (x, y) = ((sw - self.width * s) / 2.0, (sh - self.height * s) / 2.0);
        let place = [s * kx, 0.0, 0.0, s * ky, rect.x + x * kx, rect.y + y * ky];
        self.picture.draw_with(dl, &place, &DrawEnv::plain(0xFF00_0000, opacity));
    }

    /// The picture for the CSS paint values of handle `svg`
    /// (rf_core::svg_paint): the plain picture for 0. `fonts`: lay out
    /// the text of a new picture; without them, a picture with text that
    /// was not made before is the plain one.
    fn styled(&self, svg: u32, fonts: Option<(&rf_text::FontCollection, &crate::FontSet)>) -> Option<Arc<Picture>> {
        if svg == 0 {
            return None;
        }
        let mut styled = self.styled.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = styled.iter().position(|(h, _)| *h == svg) {
            let hit = styled.remove(i);
            let picture = hit.1.clone();
            styled.push(hit);
            return Some(picture);
        }
        if self.picture.has_text() && fonts.is_none() {
            return None;
        }
        let picture = Picture::with_pixel_limit(&rf_svg::parse_hosted(&self.source, &host_of(svg)).ok()?, self.max_pixels);
        if let Some((fonts, set)) = fonts {
            picture.prepare_text(&rf_render::svg::TextFonts { fonts, sans: set.sans, mono: set.mono });
        }
        let picture = Arc::new(picture);
        if styled.len() >= MOST_STYLED {
            styled.remove(0);
        }
        styled.push((svg, picture.clone()));
        Some(picture)
    }

    /// The elements of the SVG that are drawn, with their boxes, for a
    /// dump of the tree: (number in [`VectorImage::shapes`], `[x, y, w,
    /// h]`) in the coordinates of `rect`, the box the picture is drawn in
    /// (fitted and centered, as `Picture::place` does), with the CSS paint
    /// values of handle `svg`. Every element but the root is listed; one
    /// that is not drawn (`display: none` on it or around it, inside
    /// `defs`, a `clipPath`, a `mask`, a gradient ...) has `None`. `fonts`:
    /// measure the `text` elements as they are drawn (else a rough guess).
    /// It builds the picture again: only for tools.
    pub(crate) fn element_boxes(&self, rect: Rect, svg: u32, fonts: Option<(&rf_text::FontCollection, &crate::FontSet)>) -> Vec<(usize, Option<[f32; 4]>)> {
        let tf = fonts.map(|(fonts, set)| rf_render::svg::TextFonts { fonts, sans: set.sans, mono: set.mono });
        let measure = |t: &rf_svg::Text| rf_render::svg::text_box(t, tf.as_ref()?);
        let measure: Option<&rf_svg::TextMeasure> = if tf.is_some() { Some(&measure) } else { None };
        let Ok((pic, boxes, _)) = rf_svg::element_boxes(&self.source, &host_of(svg), measure) else { return Vec::new() };
        if pic.width <= 0.0 || pic.height <= 0.0 {
            return Vec::new();
        }
        let s = (rect.width / pic.width).min(rect.height / pic.height);
        let (x, y) = (rect.x + (rect.width - pic.width * s) / 2.0, rect.y + (rect.height - pic.height * s) / 2.0);
        boxes.into_iter().enumerate().skip(1).map(|(i, b)| (i, b.map(|b| [x + b[0] * s, y + b[1] * s, b[2] * s, b[3] * s]))).collect()
    }

    /// The elements of the SVG in document order (svg_shapes.rs).
    pub(crate) fn shapes(&self) -> &[rf_svg::Shape] {
        self.shapes.get_or_init(|| rf_svg::shapes(&self.source).unwrap_or_default())
    }

    /// About the bytes the picture holds (paths and pixels).
    pub(crate) fn memory_bytes(&self) -> u64 {
        self.picture.memory_bytes()
    }

    /// Draw into `dl`, fitted and centered in `rect`. `current_color` is the
    /// SVG's `currentColor`.
    pub fn draw(&self, dl: &mut DisplayList, rect: Rect, current_color: u32, opacity: f32) {
        self.picture.draw(dl, rect, &DrawEnv::plain(current_color, opacity));
    }

    /// [`VectorImage::draw`] with the node's custom properties (for
    /// `var()` paints) and fonts (for `text`).
    pub fn draw_env(&self, dl: &mut DisplayList, rect: Rect, env: &DrawEnv) {
        self.picture.draw(dl, rect, env);
    }

    /// [`VectorImage::draw_env`] with the CSS paint values of handle
    /// `svg` (rf_core::svg_paint; 0: none).
    pub(crate) fn draw_styled(&self, dl: &mut DisplayList, rect: Rect, env: &DrawEnv, svg: u32) {
        match self.styled(svg, None) {
            Some(p) => p.draw(dl, rect, env),
            None => self.picture.draw(dl, rect, env),
        }
    }

    /// Lay out the SVG's `text` elements (once; cheap after that), also
    /// in the picture for the CSS paint values `svg` (0: none).
    pub(crate) fn prepare_text(&self, fonts: &rf_text::FontCollection, set: &crate::FontSet, svg: u32) {
        self.picture.prepare_text(&rf_render::svg::TextFonts { fonts, sans: set.sans, mono: set.mono });
        if self.picture.has_text() {
            self.styled(svg, Some((fonts, set)));
        }
    }

    /// How many pictures for CSS paint values the SVG keeps (for tests).
    #[cfg(test)]
    pub(crate) fn styled_count(&self) -> usize {
        self.styled.lock().map_or(0, |s| s.len())
    }
}

/// The CSS of the page for a picture: the paint values of handle `svg`
/// (rf_core::svg_paint; 0: none).
fn host_of(svg: u32) -> rf_svg::Host {
    if svg == 0 {
        return rf_svg::Host::default();
    }
    let p = rf_core::svg_paint::SvgPaint::of(svg);
    rf_svg::Host { inherited: p.declarations(p.set & !p.own), own: p.declarations(p.own), shapes: p.shape_declarations() }
}

/// Which of `width`, `height` and `viewBox` the root `<svg>` tag of
/// `src` has (a size in `%` is no size), and whether that gives a ratio.
fn root_sizes(src: &str) -> (bool, bool, bool) {
    let Some(start) = src.find("<svg") else { return (false, false, false) };
    let tag = &src[start + 4..];
    let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
    let (mut w, mut h, mut view) = (false, false, false);
    let mut rest = tag;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].trim_end().rsplit(char::is_whitespace).next().unwrap_or("");
        let after = rest[eq + 1..].trim_start();
        let (value, next) = match after.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let body = &after[1..];
                let end = body.find(q).unwrap_or(body.len());
                (&body[..end], &body[(end + 1).min(body.len())..])
            }
            _ => {
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                (&after[..end], &after[end..])
            }
        };
        let value = value.trim();
        match name {
            "width" => w = !value.is_empty() && !value.ends_with('%'),
            "height" => h = !value.is_empty() && !value.ends_with('%'),
            "viewBox" => view = !value.is_empty(),
            _ => {}
        }
        rest = next;
    }
    (w, h, view || (w && h))
}

/// The pictures a CSS `url()` can name: app pixels (`Ui::set_image`, a
/// loaded image file) and SVGs (`Ui::add_svg`, a loaded SVG file). The
/// pixels win when a name has both.
#[derive(Clone, Copy)]
pub(crate) struct Pictures<'a> {
    pub pixels: &'a HashMap<String, Arc<rf_render::Image>>,
    pub vectors: &'a VectorStore,
}

impl<'a> Pictures<'a> {
    /// The pixels of `name`.
    pub(crate) fn get(&self, name: &str) -> Option<&'a Arc<rf_render::Image>> {
        self.pixels.get(name)
    }

    /// Is there a picture of `name`?
    pub(crate) fn has(&self, name: &str) -> bool {
        self.pixels.contains_key(name) || self.vectors.named.contains_key(name)
    }

    /// The SVG of `name`, when it has no pixels.
    pub(crate) fn vector(&self, name: &str) -> Option<&'a Arc<VectorImage>> {
        if self.pixels.contains_key(name) {
            return None;
        }
        self.vectors.named.get(name)
    }

    /// The size in px of the picture `name` of resolution `density` (a
    /// `2x` picture of `image-set()` is half as large) drawn in an area
    /// of `area`, before `background-size`. `None`: no such picture.
    pub(crate) fn size(&self, name: &str, density: f32, area: (f32, f32)) -> Option<(f32, f32)> {
        if let Some(p) = self.pixels.get(name) {
            let (w, h) = p.natural_size();
            return Some((w as f32 / density, h as f32 / density));
        }
        let v = self.vectors.named.get(name)?;
        let (w, h) = v.css_size(area);
        let (sw, sh, _) = v.natural;
        Some((if sw { w / density } else { w }, if sh { h / density } else { h }))
    }

    /// What a mask made with the picture `name` is kept by: the id and
    /// the version of its pixels, or the id of its SVG.
    pub(crate) fn key(&self, name: &str) -> Option<(u64, u64)> {
        match self.pixels.get(name) {
            Some(i) => Some((i.id(), i.version())),
            None => self.vectors.named.get(name).map(|v| (v.id, u64::MAX)),
        }
    }
}

/// Something with a natural size drawn into a box: an SVG or app pixels.
#[derive(Clone, Debug)]
pub enum Graphic {
    Vector(Arc<VectorImage>),
    Pixels(Arc<rf_render::Image>),
}

impl Graphic {
    pub fn natural_size(&self) -> (f32, f32) {
        match self {
            Graphic::Vector(v) => (v.width, v.height),
            Graphic::Pixels(p) => {
                let (w, h) = p.natural_size();
                (w as f32, h as f32)
            }
        }
    }

    /// [`Graphic::size_for`], where an SVG with a ratio but no natural
    /// size (only a `viewBox`) and no side given fills `room`, the width
    /// offered (CSS 2 10.3.2, as browsers do).
    pub fn size_in(&self, width: Option<f32>, height: Option<f32>, room: Option<f32>) -> (f32, f32) {
        if let (Graphic::Vector(v), None, None, Some(room)) = (self, width, height, room)
            && v.natural == (false, false, true)
            && v.width > 0.0
            && v.height > 0.0
        {
            return (room, room * v.height / v.width);
        }
        self.size_for(width, height)
    }

    /// Size for a layout box: the natural size, or one side given and the
    /// other from the aspect ratio.
    pub fn size_for(&self, width: Option<f32>, height: Option<f32>) -> (f32, f32) {
        let (nw, nh) = self.natural_size();
        let aspect = if nh > 0.0 { nw / nh } else { 1.0 };
        match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, if aspect > 0.0 { w / aspect } else { 0.0 }),
            (None, Some(h)) => (h * aspect, h),
            (None, None) => (nw, nh),
        }
    }
}

/// Where a picture of the natural size `nw x nh` goes in `box_`, by CSS
/// `object-fit` and `object-position`.
pub fn fit_rect(box_: Rect, nw: f32, nh: f32, fit: ObjectFit, place: &ObjectPlace) -> Rect {
    if nw <= 0.0 || nh <= 0.0 {
        return box_;
    }
    let (w, h) = fit.size((nw, nh), (box_.width, box_.height));
    let (x, y) = place.place((w, h), [box_.x, box_.y, box_.width, box_.height]);
    Rect::new(x, y, w, h)
}

/// The `object-fit` of a node: CSS when it sets one, else the `fit`
/// attribute of an image (its markup spelling; default `contain`).
pub(crate) fn object_fit(ctx: &rf_core::Context, id: rf_core::NodeId, place: Option<&ObjectPlace>) -> ObjectFit {
    if let Some(fit) = place.and_then(|p| p.fit) {
        return fit;
    }
    match ctx.get(id, rf_core::atoms::FIT) {
        Ok(rf_core::Value::Atom(a)) => ctx.atom_name(a).and_then(|s| ObjectFit::parse(&s)).unwrap_or(ObjectFit::Contain),
        _ => ObjectFit::Contain,
    }
}

/// Named images plus a cache of inline sources (parsed once).
#[derive(Default)]
pub(crate) struct VectorStore {
    named: HashMap<String, Arc<VectorImage>>,
    inline: RefCell<HashMap<String, Option<Arc<VectorImage>>>>,
}

impl VectorStore {
    /// For memory reports: (name, bytes) of every named image, then the
    /// inline ones under the name "inline".
    pub(crate) fn memory(&self) -> Vec<(String, usize)> {
        let size = |v: &VectorImage| size_of::<VectorImage>() + v.picture.heap_bytes();
        let mut out: Vec<(String, usize)> = self.named.iter().map(|(name, v)| (name.clone(), size(v) + name.capacity())).collect();
        let inline = self.inline.borrow();
        let bytes: usize = inline.iter().map(|(src, v)| src.capacity() + v.as_ref().map_or(0, |v| size(v))).sum();
        if !inline.is_empty() {
            out.push(("inline".to_string(), bytes + rf_util::mem::map_bytes(&inline)));
        }
        out
    }

    pub fn add(&mut self, name: &str, image: VectorImage) {
        self.named.insert(name.to_string(), Arc::new(image));
    }

    /// Forget a registered picture.
    pub(crate) fn remove(&mut self, name: &str) {
        self.named.remove(name);
    }

    /// A registered picture (not inline source).
    pub(crate) fn named(&self, name: &str) -> Option<Arc<VectorImage>> {
        self.named.get(name).cloned()
    }

    /// Is a picture registered under `name`?
    pub(crate) fn has(&self, name: &str) -> bool {
        self.named.contains_key(name)
    }

    /// Resolve a `src` value: inline source or a registered name.
    pub fn get(&self, src: &str) -> Result<Arc<VectorImage>, String> {
        let s = src.trim_start();
        if !s.starts_with('<') {
            return self.named.get(src).cloned().ok_or_else(|| format!("svg: no image named '{src}' (register it with Ui::add_svg)"));
        }
        if let Some(hit) = self.inline.borrow().get(src) {
            return hit.clone().ok_or_else(|| "svg: invalid inline source".into());
        }
        let parsed = VectorImage::parse(src);
        let err = parsed.as_ref().err().map(|e| format!("svg: {}:{}: {}", e.line, e.col, e.message));
        self.inline.borrow_mut().insert(src.to_string(), parsed.ok().map(Arc::new));
        match err {
            Some(e) => Err(e),
            None => Ok(self.inline.borrow()[src].clone().unwrap()),
        }
    }
}
