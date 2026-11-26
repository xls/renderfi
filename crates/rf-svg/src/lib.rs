//! rf-svg: an SVG subset (icons and simple illustrations) -> a flat vector scene.
//!
//! Zero dependencies. Output is renderer-neutral: absolute path commands with
//! a transform per item, so fatmap and GPU backends can draw it directly.
//!
//! Supported elements: `svg` (also nested), `g`, `a`, `path`, `rect`, `circle`,
//! `ellipse`, `line`, `polyline`, `polygon`, `defs`, `use`, `symbol` (only via
//! `use`), `linearGradient`, `radialGradient` and `stop`.
//!
//! Skipped without error (children too): `text`, `tspan`, `filter`, `mask`,
//! `clipPath`, `image`, `pattern`, `marker`, `style`, `switch`, `foreignObject`
//! and any unknown element. There is no clipping, so `slice` in
//! `preserveAspectRatio` does not cut the content.
//!
//! Properties come from attributes and the `style` attribute. CSS rules from a
//! `<style>` element are not supported. Invalid values are ignored, and
//! `parse` never panics.

mod build;
mod color;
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
}

/// One drawable shape. Draw `fill` first, then `stroke`.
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
    /// Product of the element's and its ancestors' `opacity`.
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Svg {
    /// Intrinsic size (width/height attributes, else the viewBox size, else 100x100).
    pub width: f32,
    pub height: f32,
    /// Items in painting order, viewBox mapping already applied to `transform`.
    pub items: Vec<Item>,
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
    let root = xml::parse(src)?;
    build::build(&root, src)
}

/// Parse SVG path data (`d` attribute) into absolute commands.
pub fn parse_path(d: &str) -> Result<Vec<PathCmd>, Error> {
    match path::parse(d) {
        (cmds, None) => Ok(cmds),
        (_, Some((pos, msg))) => Err(error_at(d, pos, msg)),
    }
}
