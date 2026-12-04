//! SVG filters on nodes: `filter: url(#id)` and `backdrop-filter: url(#id)`
//! (also in a list with filter functions, and `url(file.svg#id)`).
//!
//! - The SVG documents that have a `<filter>` element are kept by name
//!   ([`SvgFilters::add_source`]): the inline `<svg>` elements of the
//!   page (also ones that are not shown) and the SVG files that were
//!   loaded or registered.
//! - `url(#id)` is the first `<filter id="id">` of those documents (by
//!   name), `url(file.svg#id)` the one of that file. A `url()` that names
//!   no filter is left out of the list: the node is drawn without it.
//! - A filter is read once ([`rf_render::filter_graph::FilterDef`]) and
//!   made into a graph for a box ([`SvgFilters::op`]): the graph is kept
//!   by the box's size, so a node that does not change makes no new one.
//!   The renderer runs it (`rf_render::filter_graph`).
//! - The pictures of `feImage` primitives are pictures of the page, by
//!   name: a file, or a `data:` URL (an SVG with gradients as a
//!   displacement map). They load like the pictures of CSS `url()`s
//!   ([`urls`]). `href="#id"` draws the element of the filter's own
//!   document in the box's user space, with what it inherits
//!   (`rf_svg::graph::image_element`).

use crate::vectors::Pictures;
use rf_core::deco::Image as CssImage;
use rf_core::effects::{FilterFn, FilterList, FilterUrl};
use rf_core::style::PaintStyle;
use rf_render::filter_graph::{FilterDef, GraphOp, Kind};
use rf_render::svg::{DrawEnv, Picture};
use rf_render::{ColorMatrix, DisplayList, Filter, FilterOp, Rect};
use rf_util::FastMap;
use std::cell::RefCell;
use std::sync::Arc;

/// A `<filter>` element as read.
pub(crate) struct Def {
    def: FilterDef,
    /// A number for the element's text.
    id: u64,
    /// The pictures its `feImage` primitives name (not elements, `#id`).
    pub(crate) images: Vec<String>,
    /// The document it is in (`feImage href="#id"` draws an element of it).
    source: Arc<str>,
}

/// The picture of an element for `feImage href="#id"`. `None`: no such element.
type ElementPicture = Option<Arc<Picture>>;

/// What a graph was made for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GraphKey {
    def: u64,
    /// The box, the viewport and the pixel scale, as bits.
    numbers: [u32; 7],
    color: u32,
    /// The pictures of the `feImage` primitives (their ids and versions).
    pictures: u64,
}

fn hash(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

const SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// The SVG filters a page can name.
#[derive(Default)]
pub(crate) struct SvgFilters {
    /// The SVG documents with a `<filter>` element, by name.
    sources: FastMap<String, Arc<str>>,
    /// The filters read so far, by the text of the `url()`. `None`: no
    /// such filter.
    defs: RefCell<FastMap<FilterUrl, Option<Arc<Def>>>>,
    graphs: RefCell<FastMap<GraphKey, Arc<GraphOp>>>,
    /// The pictures of elements that `feImage href="#id"` draws, by the
    /// document's number and the id. `None`: no such element.
    elements: RefCell<FastMap<(u64, String), ElementPicture>>,
}

impl SvgFilters {
    /// An SVG document named `name` that has a `<filter>` element. True:
    /// it is new or changed (nodes with a `url()` filter are drawn again).
    pub(crate) fn add_source(&mut self, name: &str, source: &str) -> bool {
        if !rf_render::SVG_FILTERS {
            return false;
        }
        if self.sources.get(name).is_some_and(|s| &**s == source) {
            return false;
        }
        self.sources.insert(name.to_string(), source.into());
        self.defs.get_mut().clear();
        self.graphs.get_mut().clear();
        self.elements.get_mut().clear();
        true
    }

    /// The filter a `url()` names.
    pub(crate) fn def(&self, url: FilterUrl) -> Option<Arc<Def>> {
        // (without the feature `svg-filters` no url() names a filter)
        if !rf_render::SVG_FILTERS {
            return None;
        }
        if let Some(found) = self.defs.borrow().get(&url) {
            return found.clone();
        }
        let text = url.text();
        let found = text.split_once('#').and_then(|(name, id)| {
            let read = |src: &Arc<str>| FilterDef::parse(src, id).map(|def| (def, hash(hash(SEED, src.as_bytes()), id.as_bytes()), src.clone()));
            if name.is_empty() {
                // the documents that have an element with that id, by name
                let mut names: Vec<&String> = self.sources.iter().filter(|(_, src)| src.contains(id)).map(|(name, _)| name).collect();
                names.sort_unstable();
                names.into_iter().find_map(|name| read(&self.sources[name]))
            } else {
                self.sources.get(name).and_then(read)
            }
        });
        let found = found.map(|(def, id, source)| {
            let images = def.images().into_iter().filter(|href| !href.is_empty() && !href.starts_with('#')).map(str::to_string).collect();
            Arc::new(Def { def, id, images, source })
        });
        self.defs.borrow_mut().insert(url, found.clone());
        found
    }

    /// The filter region of `url` for a box of `size`, from the box's
    /// corner: x, y, width, height.
    pub(crate) fn region(&self, url: FilterUrl, size: (f32, f32), viewport: (f32, f32)) -> Option<[f32; 4]> {
        // (kept with the graphs: the same key as a graph with the box at 0,0)
        Some(self.graph(url, [0.0, 0.0, size.0, size.1], viewport, 0, None, 1.0)?.graph.region)
    }

    /// The graph of `url` for the box `bbox` (x, y, width, height, in the
    /// coordinates the renderer gives a graph: from the corner of the
    /// layer's bounds or of the backdrop's box). `current`: the node's
    /// text colour. `images`: the pictures of the page, for `feImage`
    /// (`None`: only the numbers of the graph are wanted).
    pub(crate) fn graph(&self, url: FilterUrl, bbox: [f32; 4], viewport: (f32, f32), current: u32, images: Option<Pictures>, scale: f32) -> Option<Arc<GraphOp>> {
        let def = self.def(url)?;
        let pictures = match images {
            Some(images) => def.images.iter().fold(SEED, |h, name| {
                let (id, version) = images.key(name).unwrap_or((0, 0));
                hash(hash(h, &id.to_le_bytes()), &version.to_le_bytes())
            }),
            None => 0,
        };
        let numbers = [bbox[0], bbox[1], bbox[2], bbox[3], viewport.0, viewport.1, scale].map(f32::to_bits);
        let key = GraphKey { def: def.id, numbers, color: current, pictures };
        if let Some(found) = self.graphs.borrow().get(&key) {
            return Some(found.clone());
        }
        let graph = def.def.resolve(bbox, [viewport.0, viewport.1], current);
        let mut lists = Vec::new();
        if let Some(images) = images {
            for (i, p) in graph.prims.iter().enumerate() {
                let Kind::Image { href, align, slice, at } = &p.kind else { continue };
                let list = match href.strip_prefix('#') {
                    Some(element) => self.element(&def, element).map(|pic| element_list(&pic, p.rect, *at, current)),
                    None => image_list(href, p.rect, *align, *slice, images, scale),
                };
                if let Some(list) = list {
                    lists.push((i as u32, Arc::new(list)));
                }
            }
        }
        let mut id = hash(SEED, &def.id.to_le_bytes());
        for n in numbers {
            id = hash(id, &n.to_le_bytes());
        }
        id = hash(hash(id, &current.to_le_bytes()), &pictures.to_le_bytes());
        let op = Arc::new(GraphOp { id, graph, images: lists });
        let mut graphs = self.graphs.borrow_mut();
        // (a box that changes its size in every frame makes a graph in each)
        if graphs.len() > 256 {
            graphs.clear();
        }
        graphs.insert(key, op.clone());
        Some(op)
    }

    /// The picture of the element `id` of the document of `def`, for
    /// `feImage href="#id"`.
    fn element(&self, def: &Def, id: &str) -> Option<Arc<Picture>> {
        let key = (def.id, id.to_string());
        if let Some(found) = self.elements.borrow().get(&key) {
            return found.clone();
        }
        let doc = rf_svg::graph::image_element(&def.source, id);
        let picture = doc.and_then(|doc| rf_svg::parse(&doc).ok()).map(|svg| Arc::new(Picture::new(&svg)));
        self.elements.borrow_mut().insert(key, picture.clone());
        picture
    }

    /// A CSS filter list as the renderer's filter. `bbox`: the node's
    /// border box in the coordinates of the graphs (see [`SvgFilters::graph`]).
    pub(crate) fn filter(&self, list: &FilterList, bbox: [f32; 4], viewport: (f32, f32), current: u32, images: Pictures, scale: f32) -> Filter {
        rf_render::effect::filter(list.0.iter().filter_map(|f| match *f {
            FilterFn::Url(url) => self.graph(url, bbox, viewport, current, Some(images), scale).map(FilterOp::Graph),
            other => plain(other),
        }))
    }

    /// The box around `bounds` (x0, y0, x1, y1 from the corner of the
    /// node's border box) and the regions of the `url()` filters of
    /// `list`: the bounds of the node's layer.
    pub(crate) fn bounds(&self, list: &FilterList, bounds: [f32; 4], size: (f32, f32), viewport: (f32, f32)) -> [f32; 4] {
        let mut b = bounds;
        for f in &list.0 {
            if let FilterFn::Url(url) = f
                && let Some(r) = self.region(*url, size, viewport)
            {
                b = [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[0] + r[2]), b[3].max(r[1] + r[3])];
            }
        }
        b
    }

}

/// Does the SVG document `source` have a `<filter>` element? (Any case:
/// an HTML parser gives names in lower case.)
pub(crate) fn has_filter(source: &str) -> bool {
    if !rf_render::SVG_FILTERS {
        return false;
    }
    source.match_indices('<').any(|(i, _)| source.get(i + 1..i + 7).is_some_and(|name| name.eq_ignore_ascii_case("filter")))
}

/// A filter function that is no `url()` as the renderer's step.
fn plain(f: FilterFn) -> Option<FilterOp> {
    Some(match f {
        FilterFn::Url(_) => return None,
        FilterFn::Blur(sigma) => FilterOp::Blur(sigma),
        FilterFn::Brightness(v) => FilterOp::Color(ColorMatrix::brightness(v)),
        FilterFn::Contrast(v) => FilterOp::Color(ColorMatrix::contrast(v)),
        FilterFn::Grayscale(v) => FilterOp::Color(ColorMatrix::grayscale(v)),
        FilterFn::Sepia(v) => FilterOp::Color(ColorMatrix::sepia(v)),
        FilterFn::Saturate(v) => FilterOp::Color(ColorMatrix::saturate(v)),
        FilterFn::HueRotate(degrees) => FilterOp::Color(ColorMatrix::hue_rotate(degrees)),
        FilterFn::Invert(v) => FilterOp::Color(ColorMatrix::invert(v)),
        FilterFn::Opacity(v) => FilterOp::Color(ColorMatrix::opacity(v)),
        FilterFn::DropShadow { dx, dy, blur, color } => FilterOp::DropShadow { dx, dy, blur, color },
    })
}

/// A CSS filter list without `url()` as the renderer's filter (neighbour
/// colour functions become one matrix).
pub(crate) fn plain_filter(list: &FilterList) -> Filter {
    rf_render::effect::filter(list.0.iter().filter_map(|f| plain(*f)))
}

/// The drawing of an `feImage`: the picture `href` in the primitive's
/// rectangle `rect` (x, y, width, height), placed by `preserveAspectRatio`
/// and cut to the rectangle. `None`: the picture is not there (yet).
fn image_list(href: &str, rect: [f32; 4], align: Option<(f32, f32)>, slice: bool, images: Pictures, scale: f32) -> Option<DisplayList> {
    if href.is_empty() || href.starts_with('#') || rect[2] <= 0.0 || rect[3] <= 0.0 {
        return None;
    }
    let (nw, nh) = images.size(href, 1.0, (rect[2], rect[3])).filter(|(w, h)| *w > 0.0 && *h > 0.0)?;
    let place = match align {
        None => Rect::new(rect[0], rect[1], rect[2], rect[3]),
        Some((ax, ay)) => {
            let (kx, ky) = (rect[2] / nw, rect[3] / nh);
            let k = if slice { kx.max(ky) } else { kx.min(ky) };
            let (w, h) = (nw * k, nh * k);
            Rect::new(rect[0] + (rect[2] - w) * ax, rect[1] + (rect[3] - h) * ay, w, h)
        }
    };
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(rect[0], rect[1], rect[2], rect[3]), 0.0);
    match images.vector(href) {
        // (an SVG fills `place` as a whole: with `preserveAspectRatio="none"`
        // it is stretched, as in browsers, not fitted into it)
        Some(v) => v.draw_css(&mut dl, place, (nw, nh), 1.0),
        None => crate::deco::draw_image(&mut dl, &CssImage::Url(href.into()), place, 1.0, images, scale),
    }
    dl.pop_clip();
    Some(dl)
}

/// The drawing of an `feImage` of an element: its picture with its user
/// space at `at`, cut to the primitive's rectangle `rect`. `current`: the
/// colour of `currentColor`.
fn element_list(picture: &Picture, rect: [f32; 4], at: [f32; 2], current: u32) -> DisplayList {
    let mut dl = DisplayList::new();
    dl.push_clip(Rect::new(rect[0], rect[1], rect[2], rect[3]), 0.0);
    picture.draw_with(&mut dl, &[1.0, 0.0, 0.0, 1.0, at[0], at[1]], &DrawEnv::plain(current, 1.0));
    dl.pop_clip();
    dl
}

/// Call `f` with each picture name that the `url()` filters of `ps` need:
/// the SVG file of `url(file.svg#id)` and the pictures of the filters'
/// `feImage` primitives. They load like the pictures of other CSS
/// `url()`s (`crate::deco::css_urls`).
pub(crate) fn urls(ps: &PaintStyle, filters: &SvgFilters, f: &mut impl FnMut(&str)) {
    let Some(e) = ps.effects.as_deref() else { return };
    for function in e.filter.0.iter().chain(&e.backdrop.0) {
        let FilterFn::Url(url) = function else { continue };
        let text = url.text();
        if let Some((file, _)) = text.split_once('#')
            && !file.is_empty()
        {
            f(file);
        }
        if let Some(def) = filters.def(*url) {
            def.images.iter().for_each(|name| f(name));
        }
    }
}
