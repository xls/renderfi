//! Vector images: SVG parsed once into display-list paths, then reused.

use rf_core::style::{ObjectFit, ObjectPlace};
use rf_render::svg::{DrawEnv, Picture};
use rf_render::{DisplayList, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// A parsed SVG, ready to draw at any size.
#[derive(Debug)]
pub struct VectorImage {
    pub width: f32,
    pub height: f32,
    picture: Picture,
}

impl VectorImage {
    pub fn parse(src: &str) -> Result<VectorImage, rf_svg::Error> {
        let picture = Picture::parse(src)?;
        Ok(VectorImage { width: picture.width, height: picture.height, picture })
    }

    /// [`VectorImage::parse`] for an SVG that is not trusted: the
    /// pictures inside it may have `max_pixels` pixels together.
    pub(crate) fn parse_limited(src: &str, max_pixels: u64) -> Result<VectorImage, rf_svg::Error> {
        let picture = Picture::with_pixel_limit(&rf_svg::parse(src)?, max_pixels);
        Ok(VectorImage { width: picture.width, height: picture.height, picture })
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

    /// Lay out the SVG's `text` elements (once; cheap after that).
    pub(crate) fn prepare_text(&self, fonts: &rf_text::FontCollection, set: &crate::FontSet) {
        self.picture.prepare_text(&rf_render::svg::TextFonts { fonts, sans: set.sans, mono: set.mono });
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
