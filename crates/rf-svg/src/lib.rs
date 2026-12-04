//! rf-svg: SVG for icons and illustrations -> a vector scene.
//!
//! Zero dependencies. Output is renderer-neutral: a tree of shapes and
//! groups with absolute path commands and a transform per shape, so fatmap
//! and GPU backends can draw it directly. A group stands for a picture of
//! its own (group opacity, a mask or a clip, a filter, a blend mode).
//!
//! Supported elements: `svg` (also nested), `g`, `a`, `switch`, `path`,
//! `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `defs`,
//! `use`, `symbol`, `linearGradient`, `radialGradient`, `stop`, `pattern`,
//! `clipPath`, `mask`, `marker`, `filter` (see [`FilterOp`] and
//! `filter.rs` for the parts that work), `image` (embedded `data:` URLs
//! only), `text` and `tspan` (as [`Node::Text`]: the caller lays out the
//! glyphs) and `style` (CSS with simple selectors).
//!
//! Skipped without error (children too): `foreignObject`, animation
//! elements and any unknown element. Invalid values are ignored, and
//! `parse` never panics.

mod build;
mod color;
mod css;
mod filter;
pub mod graph;
mod marker;
mod num;
mod paint;
mod path;
mod style;
mod transform;
mod xml;
#[cfg(test)]
mod tests;

/// Absolute path commands (arcs are converted to cubics, H/V/S/T expanded).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub offset: f32,
    /// Straight alpha 0xAARRGGBB (stop-opacity applied).
    pub color: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Spread {
    #[default]
    Pad,
    Reflect,
    Repeat,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    /// `currentColor`: the UI substitutes the node's `color` (icon tinting).
    CurrentColor,
    /// Coordinates in user space (objectBoundingBox already resolved).
    Linear { x1: f32, y1: f32, x2: f32, y2: f32, stops: Vec<Stop>, spread: Spread, transform: [f32; 6] },
    Radial { cx: f32, cy: f32, r: f32, fx: f32, fy: f32, stops: Vec<Stop>, spread: Spread, transform: [f32; 6] },
    /// `var(--name, fallback)` with a custom property the SVG does not set:
    /// the UI looks it up on the node that shows the picture. The value is
    /// a colour (or `currentColor`). Without the property the fallback is
    /// used, and without a fallback nothing is drawn.
    Var { name: String, fallback: Option<Box<Paint>> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub paint: Paint,
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
    /// stroke-opacity (separate from the paint alpha).
    pub opacity: f32,
    /// `vector-effect: non-scaling-stroke`: `width`, `dash` and
    /// `dash_offset` are in units of the SVG viewport, and the scale the
    /// picture is drawn at does not change them either: the line has the
    /// same width in px at any size.
    pub non_scaling: bool,
}

/// One drawable shape. Draw `fill` first, then `stroke` (the other way
/// round when `stroke_first` is set: `paint-order: stroke`).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: Vec<PathCmd>,
    /// Affine a b c d e f (x' = a x + c y + e, y' = b x + d y + f), user space -> SVG viewport.
    pub transform: [f32; 6],
    pub fill: Option<Paint>,
    pub fill_rule: FillRule,
    /// fill-opacity
    pub fill_opacity: f32,
    pub stroke: Option<Stroke>,
    /// The element's own `opacity` when it needs no group (it has one
    /// paint only). Group opacity is on [`Group`].
    pub opacity: f32,
    pub stroke_first: bool,
}

/// CSS `mix-blend-mode`: the separable modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
}

/// One step of a group's filter. Lengths are in viewport units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterOp {
    /// A Gaussian blur with this standard deviation.
    Blur(f32),
    /// A 4 x 5 colour matrix, row after row, on straight colour (0 to 1).
    Matrix([f32; 20]),
    /// `feColorMatrix type="saturate"`: 1 changes nothing, 0 is gray.
    Saturate(f32),
    /// `feColorMatrix type="hueRotate"`, in degrees.
    HueRotate(f32),
    /// The picture's alpha in `color` (straight 0xAARRGGBB), blurred by
    /// `blur` (a standard deviation), moved and drawn under the picture.
    DropShadow { dx: f32, dy: f32, blur: f32, color: u32 },
}

/// A mask of a group. A clip path is a mask of white shapes.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// Drawn in the same coordinates as the group's children.
    pub nodes: Vec<Node>,
    /// The mask's value is the luminance of its pixels (SVG `mask`), not
    /// their alpha. The drawer turns each paint's colour into an alpha.
    pub luminance: bool,
}

impl Mask {
    /// The rectangle `[x, y, w, h]` (viewport coordinates) when the mask
    /// is one axis-aligned white rectangle: a plain clip.
    pub fn as_rect(&self) -> Option<[f32; 4]> {
        let [Node::Shape(it)] = self.nodes.as_slice() else { return None };
        let t = it.transform;
        if it.stroke.is_some() || it.opacity < 1.0 || it.fill_opacity < 1.0 || t[1] != 0.0 || t[2] != 0.0 {
            return None;
        }
        match it.fill {
            Some(Paint::Color(0xffff_ffff)) => {}
            Some(Paint::Color(c)) if !self.luminance && c >> 24 == 0xff => {}
            _ => return None,
        }
        let r = build::axis_rect(&it.path)?;
        let (x0, y0) = (t[0] * r[0] + t[4], t[3] * r[1] + t[5]);
        let (x1, y1) = (t[0] * (r[0] + r[2]) + t[4], t[3] * (r[1] + r[3]) + t[5]);
        Some([x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()])
    }
}

/// Children drawn into a picture of their own, then put down with the
/// effects in this order: filter, mask, opacity, blend.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub opacity: f32,
    pub blend: BlendMode,
    pub mask: Option<Mask>,
    pub filter: Vec<FilterOp>,
    /// `[x, y, w, h]` in viewport coordinates: everything the children can
    /// touch (the reach of a blur or a shadow is not included).
    pub bounds: [f32; 4],
    pub children: Vec<Node>,
}

/// An embedded picture (`<image href="data:...">`).
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// The encoded file (PNG, JPEG, ...). The copies of one `<image>`
    /// that `<use>` makes share it: compare with `Arc::ptr_eq` to decode
    /// each file once.
    pub data: std::sync::Arc<[u8]>,
    /// The image's box `[x, y, w, h]` in its user space.
    pub rect: [f32; 4],
    pub transform: [f32; 6],
    /// `preserveAspectRatio`: where the picture goes in `rect` (0, 0.5 or
    /// 1 on each axis), or `None` to stretch it. `slice`: cover the box
    /// (and cut what is outside) instead of fitting into it.
    pub align: Option<(f32, f32)>,
    pub slice: bool,
    pub opacity: f32,
}

/// `text-anchor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Start,
    Middle,
    End,
}

/// One run of text with one style.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    pub text: String,
    /// Where the run starts on the baseline, in the text's user space.
    /// `None`: right after the run before it.
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// Moves after `x` and `y`.
    pub dx: f32,
    pub dy: f32,
    pub font_size: f32,
    /// The `font-family` list as written.
    pub family: String,
    /// 100 to 900.
    pub weight: u16,
    pub italic: bool,
    /// `letter-spacing`: space after each letter, in user units.
    pub letter_spacing: f32,
    pub fill: Option<Paint>,
    pub fill_opacity: f32,
    pub stroke: Option<Stroke>,
}

/// A `text` element. Spans follow each other. `anchor` places each chunk:
/// the spans from one with an `x` to the next one with an `x`.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub spans: Vec<TextSpan>,
    pub anchor: Anchor,
    pub transform: [f32; 6],
    pub opacity: f32,
}

/// One part of the picture.
// Shapes are most nodes: they stay unboxed (one allocation less each).
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Shape(Item),
    Group(Box<Group>),
    Image(Box<Image>),
    Text(Box<Text>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Svg {
    /// Intrinsic size (width/height attributes, else the viewBox size, else 100x100).
    pub width: f32,
    pub height: f32,
    /// The picture in painting order, the viewBox mapping already applied.
    pub nodes: Vec<Node>,
}

impl Svg {
    /// Every shape in painting order without the groups: their opacity is
    /// multiplied into the shapes; masks, filters, images and text are
    /// left out. For simple drawers (and tests).
    pub fn flat_items(&self) -> Vec<Item> {
        fn walk(nodes: &[Node], op: f32, out: &mut Vec<Item>) {
            for n in nodes {
                match n {
                    Node::Shape(it) => {
                        let mut it = it.clone();
                        it.opacity *= op;
                        out.push(it);
                    }
                    Node::Group(g) => walk(&g.children, op * g.opacity, out),
                    Node::Image(_) | Node::Text(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.nodes, 1.0, &mut out);
        out
    }
}

/// A CSS colour (`#rgb`, `rgb()`, `hsl()`, a name) as straight 0xAARRGGBB.
/// `currentColor` and invalid text give `None`.
pub fn parse_color(s: &str) -> Option<u32> {
    match color::parse_color(s)? {
        color::Col::Rgba(c) => Some(c),
        color::Col::Current => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

/// Make an error with a 1-based line and column for a byte offset.
pub(crate) fn error_at(src: &str, pos: usize, msg: impl Into<String>) -> Error {
    let mut pos = pos.min(src.len());
    while !src.is_char_boundary(pos) {
        pos -= 1;
    }
    let before = &src[..pos];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    Error { line: line as u32, col: col as u32, message: msg.into() }
}

/// Parse an SVG document.
pub fn parse(src: &str) -> Result<Svg, Error> {
    parse_hosted(src, &Host::default())
}

/// CSS of the page that shows an SVG, as for an inline `<svg>`: values
/// of the properties `fill`, `stroke`, `stroke-width` and the other
/// presentation properties, as (name, value) text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Host {
    /// What the root element inherits from the page: its presentation
    /// attributes win over these.
    pub inherited: Vec<(String, String)>,
    /// What the page's CSS sets on the root element itself: these win
    /// over its presentation attributes (CSS beats them, as on the web).
    pub own: Vec<(String, String)>,
    /// What the page's CSS rules give the elements inside (`.icon circle
    /// { fill: red }`): (the element's number in [`shapes`], its
    /// declarations in cascade order). They win over the presentation
    /// attributes and the `<style>` rules of the picture and lose to its
    /// `style` attributes, as on the web. A name with a `!` in front
    /// (`!opacity`: an `!important` rule, a value that moves) wins over
    /// the `style` attribute too. A name with an `@` in front (`@id`,
    /// `@href`: an attribute the page binds to data) is an attribute of
    /// the element, in place of the written one.
    pub shapes: Vec<(u32, Vec<(String, String)>)>,
}

impl Host {
    pub fn is_empty(&self) -> bool {
        self.inherited.is_empty() && self.own.is_empty() && self.shapes.is_empty()
    }
}

/// One element of an SVG document, for the selectors of the page that
/// shows it (see [`shapes`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// The local name: `path`, `circle`, `g` ...
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// The number of the parent element; `None` for the root.
    pub parent: Option<u32>,
}

impl Shape {
    /// The value of attribute `name`.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// The elements of the SVG document `src` in document order (the root
/// first; text is left out). [`Host::shapes`] names them by their number
/// in this list.
pub fn shapes(src: &str) -> Result<Vec<Shape>, Error> {
    fn walk(el: &xml::Element, parent: Option<u32>, out: &mut Vec<Shape>) {
        if el.name == "#text" {
            return;
        }
        let me = out.len() as u32;
        out.push(Shape { name: el.name.clone(), attrs: el.attrs.clone(), parent });
        for c in &el.children {
            walk(c, Some(me), out);
        }
    }
    let root = xml::parse(src)?;
    let mut out = Vec::new();
    walk(&root, None, &mut out);
    Ok(out)
}

/// The box of a laid out `text` for [`element_boxes`]: `[x, y, w, h]` in
/// the text's user space (before [`Text::transform`]), as
/// `getBoundingClientRect` gives it: the advance of the glyphs, placed by
/// `text-anchor`, the font's ascent above the baseline and its descent
/// below. None: the text cannot be measured (a rough guess is used).
pub type TextMeasure<'a> = dyn Fn(&Text) -> Option<[f32; 4]> + 'a;

/// The boxes of [`element_boxes`]: one per element, by its number in [`shapes`].
pub type ElementBoxes = Vec<Option<[f32; 4]>>;

/// The box `[x, y, w, h]` of each element of the SVG document `src`, by
/// its number in [`shapes`], for tools (a dump of the tree): the box of
/// its geometry (no stroke, as `getBoundingClientRect`), in the coordinates of the
/// picture ([`Svg::width`] x [`Svg::height`], with the viewBox and the
/// transforms worked out). `None`: the element is not drawn (the root, an
/// element in `defs`, `display: none`, an element that is not a shape).
/// The third list says which elements `display: none` hides (on them or
/// on an element around them). The box of a `text` comes from `measure`
/// (the caller has the fonts); without it, it is a rough guess (the font
/// size high, 0.6 of it wide per letter). It builds the picture again: do
/// not call it per frame.
pub fn element_boxes(src: &str, host: &Host, measure: Option<&TextMeasure>) -> Result<(Svg, ElementBoxes, Vec<bool>), Error> {
    fn walk(el: &xml::Element, boxes: &build::Boxes, hidden: bool, out: &mut Vec<Option<[f32; 4]>>, gone: &mut Vec<bool>) {
        if el.name == "#text" {
            return;
        }
        // (the root is the picture itself)
        let b = if out.is_empty() { None } else { boxes.get(&(el as *const xml::Element)) };
        let hidden = hidden || b.is_some_and(|b| b[0].is_nan());
        out.push(b.filter(|b| !b[0].is_nan()).map(|b| b.map(|v| v as f32)));
        gone.push(hidden);
        for c in &el.children {
            walk(c, boxes, hidden, out, gone);
        }
    }
    let mut root = xml::parse(src)?;
    css::apply_style_sheets(&mut root);
    if !host.shapes.is_empty() {
        css::apply_host_shapes(&mut root, &host.shapes);
    }
    let (svg, boxes) = build::build_boxes(&root, src, host, measure)?;
    let (mut out, mut gone) = (Vec::new(), Vec::new());
    walk(&root, &boxes, false, &mut out, &mut gone);
    Ok((svg, out, gone))
}

/// [`parse`] with the CSS of the page that shows the picture.
pub fn parse_hosted(src: &str, host: &Host) -> Result<Svg, Error> {
    let mut root = xml::parse(src)?;
    css::apply_style_sheets(&mut root);
    if !host.shapes.is_empty() {
        css::apply_host_shapes(&mut root, &host.shapes);
    }
    build::build(&root, src, host)
}

/// The shapes of the `clipPath` with the id `id` in the SVG document
/// `src`, for a CSS `clip-path: url(#id)` on a box: each a path in the
/// coordinates of the box (its corner at 0,0) and its fill rule (true:
/// `evenodd`). `bbox` (x, y, width, height) is the box, for
/// `clipPathUnits="objectBoundingBox"`. `None`: the document has no such
/// `clipPath`, or does not parse.
pub fn clip_path(src: &str, id: &str, bbox: [f32; 4]) -> Option<Vec<(Vec<PathCmd>, bool)>> {
    let mut root = xml::parse(src).ok()?;
    css::apply_style_sheets(&mut root);
    build::clip_shapes(&root, id, bbox.map(f64::from))
}

/// Parse SVG path data (`d` attribute) into absolute commands.
pub fn parse_path(d: &str) -> Result<Vec<PathCmd>, Error> {
    match path::parse(d) {
        (cmds, None) => Ok(cmds),
        (_, Some((pos, msg))) => Err(error_at(d, pos, msg)),
    }
}
