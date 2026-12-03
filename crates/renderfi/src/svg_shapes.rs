//! Page CSS for the elements inside an SVG picture: `.icon circle { fill:
//! currentColor }`, `svg:hover path { stroke: red }`, `.m .hid { display:
//! none }`, `.mood--mirror .mood-face { transform: scaleX(-1) }`.
//!
//! The elements of a picture are not nodes. When the sheets have such
//! rules (`StyleIndex::has_shape_rules`), an svg node that is styled
//! matches them against the elements of its picture, whose parents lead
//! to the svg node itself (the root `<svg>` element is the node) and on
//! up the tree. The declarations go into the node's SVG paint values
//! (`SvgPaint::shapes`), so the picture is made again only when they
//! change, and kept for each state (`vectors.rs`). Nothing runs per
//! frame, and an app without such rules pays one test per svg node that
//! is styled. A transition or a keyframe animation of an element
//! (animate/shapes.rs) styles the node again in each frame while it moves.
//!
//! The cascade is the one of the web: the presentation attributes of an
//! element, then the picture's own `<style>` rules, then the page's rules,
//! then the element's `style` attribute, then the page's `!important`
//! rules. Custom properties come from the svg node and the nodes above it,
//! and from the rules and `style` attributes of the element and the
//! elements around it. An element of a picture has no states of its own:
//! `:hover` matches on the svg node and the nodes above it (`svg:hover
//! path`), not on one shape (`svg path:hover`).

use crate::frame::El;
use rf_core::style::{TransformFn, TransformList};
use rf_markup::{Element, Vars};
use std::borrow::Cow;
use std::sync::Arc;

/// An element of a picture: the svg node itself for the root element
/// (number 0), else the element with that number of `shapes`.
#[derive(Clone, Copy)]
pub(crate) struct ShapeEl<'a, 'e> {
    shapes: &'a [rf_svg::Shape],
    i: usize,
    /// The svg node, or a node above it (then `i` is not used).
    node: El<'e>,
    /// True while the element is a node of the tree (the svg node or one
    /// above it).
    outside: bool,
    /// Attributes of the elements that are bound to data (`class={..}`):
    /// (element number, name, value), by element number.
    over: &'a [(u32, String, String)],
}

impl<'a, 'e> ShapeEl<'a, 'e> {
    fn shape(&self) -> &'a rf_svg::Shape {
        &self.shapes[self.i]
    }

    /// The attribute `name` of the element: bound to data, else written.
    fn own_attr(&self, name: &str) -> Option<&'a str> {
        let i = self.i as u32;
        let from = self.over.partition_point(|o| o.0 < i);
        match self.over[from..].iter().take_while(|o| o.0 == i).find(|o| o.1 == name) {
            Some(o) => Some(o.2.as_str()),
            None => self.shape().attr(name),
        }
    }

    /// The elements of the same parent, in order.
    fn siblings(&self) -> impl Iterator<Item = usize> + '_ {
        let parent = self.shape().parent;
        (1..self.shapes.len()).filter(move |&k| self.shapes[k].parent == parent)
    }

    fn at(&self, i: usize) -> Self {
        ShapeEl { i, ..*self }
    }
}

impl Element for ShapeEl<'_, '_> {
    fn tag(&self) -> &str {
        if self.outside { self.node.tag() } else { &self.shape().name }
    }
    fn id(&self) -> Option<&str> {
        if self.outside { self.node.id() } else { self.own_attr("id").map(str::trim) }
    }
    fn has_class(&self, class: &str) -> bool {
        if self.outside {
            return self.node.has_class(class);
        }
        self.own_attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
    }
    fn attr(&self, name: &str) -> Option<&str> {
        if self.outside { self.node.attr(name) } else { self.own_attr(name) }
    }
    fn parent(&self) -> Option<Self> {
        if self.outside {
            return self.node.parent().map(|node| ShapeEl { node, ..*self });
        }
        match self.shape().parent {
            // (the root element is the svg node)
            Some(0) | None => Some(ShapeEl { outside: true, ..*self }),
            Some(p) => Some(self.at(p as usize)),
        }
    }
    fn sibling_position(&self) -> (usize, usize) {
        if self.outside {
            return self.node.sibling_position();
        }
        let list: Vec<usize> = self.siblings().collect();
        (list.iter().position(|&k| k == self.i).unwrap_or(0), list.len())
    }
    fn prev_sibling(&self) -> Option<Self> {
        if self.outside {
            return self.node.prev_sibling().map(|node| ShapeEl { node, ..*self });
        }
        self.siblings().take_while(|&k| k != self.i).last().map(|k| self.at(k))
    }
    fn next_sibling(&self) -> Option<Self> {
        if self.outside {
            return self.node.next_sibling().map(|node| ShapeEl { node, ..*self });
        }
        self.siblings().skip_while(|&k| k != self.i).nth(1).map(|k| self.at(k))
    }
    fn first_child(&self) -> Option<Self> {
        if self.outside {
            return self.node.first_child().map(|node| ShapeEl { node, ..*self });
        }
        (1..self.shapes.len()).find(|&k| self.shapes[k].parent == Some(self.i as u32)).map(|k| self.at(k))
    }
    fn state(&self) -> u32 {
        if self.outside { self.node.state() } else { 0 }
    }
    fn form_state(&self) -> u32 {
        if self.outside { self.node.form_state() } else { 0 }
    }
    fn host(&self) -> Option<Self> {
        self.node.host().map(|node| ShapeEl { node, outside: true, ..*self })
    }
    fn type_scope(&self) -> u32 {
        if self.outside { self.node.type_scope() } else { 0 }
    }
    fn scope(&self) -> u32 {
        self.node.scope()
    }
    fn outer_rules(&self) -> bool {
        self.node.outer_rules()
    }
}

/// What the page gives the elements of the picture `shapes` that the svg
/// node `host` shows: (element number, name, value) in cascade order per
/// element, the elements in order. A name with `!` in front wins over the
/// element's `style` attribute (see `rf_svg::Host::shapes`).
///
/// - `index`: the sheets, when they have rules for shapes.
/// - `live`: the values of the elements that change (html_elements.rs,
///   `live_shape_values`): lines of element number, name and value. A
///   bound presentation attribute loses to the page's rules, a `var()` in
///   a `style` attribute wins over them, and a bound attribute that is no
///   property (`class`, `id`, `data-*`, `href`) is what the selectors see
///   and an attribute of the element in the picture (`@id`).
/// - `vars`: the custom properties of the svg node.
///
/// Values have their variables put in (a value whose variable is missing
/// is left out), and `calc()` and colors that the SVG reader does not know
/// worked out (see [`normalize`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_declarations(index: Option<&rf_markup::StyleIndex>, host: El, shapes: &[rf_svg::Shape], live: &str, vars: &Vars, env: &rf_core::LenEnv, viewport: (f32, f32)) -> Vec<(u32, String, String)> {
    // the values that change: (element, name, value, bound)
    let mut props: Vec<(u32, String, String, bool)> = Vec::new();
    let mut over: Vec<(u32, String, String)> = Vec::new();
    for line in live.lines() {
        let mut f = line.splitn(3, '\t');
        let (Some(Ok(el)), Some(name), Some(value)) = (f.next().map(str::parse::<u32>), f.next(), f.next()) else { continue };
        let bound = value.starts_with("var(--rf-shape-");
        if bound && name == "style" {
            // (a bound style attribute: its declarations)
            let Some(v) = rf_markup::substitute_vars(value, vars) else { continue };
            for (k, v) in v.split(';').filter_map(|d| d.split_once(':')) {
                let k = k.trim();
                let k = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
                props.push((el, k, v.trim().to_string(), false));
            }
        } else if bound && (el == 0 || !rf_markup::SHAPE_PROPERTIES.contains(&name)) && !name.starts_with("--") && !name.starts_with('#') {
            // (a bound attribute of the svg itself, `viewBox`, `fill`: an
            // attribute of the picture's root; the page's CSS wins over it)
            if let Some(v) = rf_markup::substitute_vars(value, vars) {
                over.push((el, name.to_string(), v.into_owned()));
            }
        } else {
            props.push((el, name.to_string(), value.to_string(), bound));
        }
    }
    rf_util::sort::sort_by_key(&mut over, |o| o.0);
    // the names of the picture's elements: a rule that needs a name that
    // neither the page nor the picture has is not tested (`StyleIndex::shape_declarations`;
    // not when bound attributes add names)
    let picture: rf_util::FastSet<(u8, &str)> = match over.is_empty() && props.is_empty() {
        false => Default::default(),
        true => shapes
            .iter()
            .flat_map(|s| {
                let attrs = s.attrs.iter().flat_map(|(k, v)| {
                    let words: Box<dyn Iterator<Item = (u8, &str)>> = match k.as_str() {
                        "class" => Box::new(v.split_ascii_whitespace().map(|c| (2, c))),
                        "id" => Box::new(std::iter::once((1, v.as_str()))),
                        _ => Box::new(std::iter::empty()),
                    };
                    std::iter::once((3, k.as_str())).chain(words)
                });
                std::iter::once((0, s.name.as_str())).chain(attrs)
            })
            .collect(),
    };
    let kind_of = |k: rf_markup::Name| match k {
        rf_markup::Name::Tag => 0u8,
        rf_markup::Name::Id => 1,
        rf_markup::Name::Class => 2,
        rf_markup::Name::Attr => 3,
    };
    let may_have = |k: rf_markup::Name, name: &str| {
        host.document_may_have(k, name) || match k {
            rf_markup::Name::Tag => picture.iter().any(|(kk, n)| *kk == 0 && n.eq_ignore_ascii_case(name)),
            _ => picture.contains(&(kind_of(k), name)),
        }
    };
    let filter: Option<rf_markup::MayHave> = if over.is_empty() && props.is_empty() { Some(&may_have) } else { None };
    let mut out = Vec::new();
    // (the custom properties of each element: None, those of the svg node)
    let mut own_vars: Vec<Option<Arc<Vars>>> = vec![None; shapes.len()];
    for i in 1..shapes.len() {
        let parent = shapes[i].parent.map_or(0, |p| p as usize);
        if parent < i {
            own_vars[i] = own_vars[parent].clone();
        }
        let el = ShapeEl { shapes, i, node: host, outside: false, over: &over };
        let classes: Vec<&str> = el.own_attr("class").map(|c| c.split_ascii_whitespace().collect()).unwrap_or_default();
        let decls = index.map(|ix| ix.shape_declarations(el, &classes, viewport, filter)).unwrap_or_default();
        let live: Vec<&(u32, String, String, bool)> = props.iter().filter(|p| p.0 == i as u32).collect();
        let style = shapes[i].attr("style").unwrap_or("");
        if decls.is_empty() && live.is_empty() && !style.contains("--") {
            continue;
        }
        // the element's custom properties: from the rules, then its style
        // attribute (as written, or with var()), on those of its parent
        let written = style.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).filter(|(k, _)| k.starts_with("--"));
        let custom = decls.iter().filter(|d| d.name.starts_with("--")).map(|d| (d.name.as_str(), d.value.as_str())).chain(written).chain(live.iter().filter(|p| p.1.starts_with("--")).map(|p| (p.1.as_str(), p.2.as_str())));
        let mut mine: Option<Vars> = None;
        for (name, value) in custom {
            let map = mine.get_or_insert_with(|| own_vars[i].as_deref().unwrap_or(vars).clone());
            match rf_markup::substitute_vars(value, map).map(Cow::into_owned) {
                Some(v) => map.insert(name.to_string(), v),
                None => map.remove(name),
            };
        }
        if let Some(m) = mine {
            own_vars[i] = Some(Arc::new(m));
        }
        let vars = own_vars[i].as_deref().unwrap_or(vars);
        let mut put = |name: &str, value: &str, important: bool| {
            if name.starts_with("--") {
                return;
            }
            if let Some(v) = rf_markup::substitute_vars(value, vars) {
                let v = normalize(name, &v, env).into_owned();
                out.push((i as u32, if important { format!("!{name}") } else { name.to_string() }, v));
            }
        };
        // (a bound attribute is a presentation attribute: the page's rules
        // win over it; a declaration of the style attribute wins over them)
        for p in live.iter().filter(|p| p.3) {
            put(&p.1, &p.2, false);
        }
        for d in &decls {
            put(&d.name, &d.value, d.important);
        }
        for p in live.iter().filter(|p| !p.3) {
            put(&p.1, &p.2, false);
        }
    }
    // a bound attribute that is no property (`id`, `href`, `d`, `x` ...)
    // is an attribute of the element in the picture too, named with an `@`
    // (rf_svg::Host::shapes): so `mask="url(#..)"` finds a bound `id`, and
    // a new value makes the picture again
    if !over.is_empty() {
        out.extend(over.iter().map(|(el, name, v)| (*el, format!("@{name}"), v.clone())));
        // (by element number, as the picture reads them; stable: the
        // order of one element's declarations stays)
        rf_util::sort::sort_by_key(&mut out, |d| d.0);
    }
    out
}

/// A value of an element's property that can move: a number (an opacity,
/// a width in px), a color, a dash list or a transform.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ShapeValue {
    Num(f32),
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    List(Vec<f32>),
    Transform(Box<TransformList>),
}

/// How the value of a property reads.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Color,
    /// A number, or a share with `%` (an opacity).
    Share,
    /// A number or a length in px.
    Length,
    List,
    Transform,
}

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "fill" | "stroke" | "color" | "stop-color" => Kind::Color,
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" => Kind::Share,
        "stroke-width" | "stroke-dashoffset" | "stroke-miterlimit" | "font-size" | "letter-spacing" => Kind::Length,
        "stroke-dasharray" => Kind::List,
        "transform" => Kind::Transform,
        _ => return None,
    })
}

/// The parts of `v` split at commas and spaces outside of parentheses.
fn split_list(v: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, 0usize);
    for (i, b) in v.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' | b' ' | b'\t' | b'\n' if depth == 0 => {
                if i > start {
                    out.push(&v[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < v.len() {
        out.push(&v[start..]);
    }
    out
}

/// A number or a length in px (`calc()` too). `None` for a percentage.
fn length(t: &str, env: &rf_core::LenEnv) -> Option<f32> {
    let t = t.trim();
    if let Ok(v) = t.strip_suffix("px").unwrap_or(t).trim().parse::<f32>() {
        return Some(v).filter(|v| v.is_finite());
    }
    rf_core::math::parse_number(t).or_else(|| rf_core::Length::parse(t)?.resolve_px(env)).filter(|v| v.is_finite())
}

impl ShapeValue {
    /// The value `text` of property `name`. `None`: the property does not
    /// move, or the value is a keyword (`none`, `currentColor`, `url()`),
    /// a percentage of a length, or a transform in 3D or with a percentage.
    pub(crate) fn read(name: &str, text: &str, env: &rf_core::LenEnv) -> Option<ShapeValue> {
        let t = text.trim();
        Some(match kind(name)? {
            Kind::Color => {
                let lower = t.to_ascii_lowercase();
                if lower == "none" || lower == "currentcolor" || lower.starts_with("url(") || lower.starts_with("var(") {
                    return None;
                }
                ShapeValue::Color(rf_core::value::parse_color(t)?)
            }
            Kind::Share => match t.strip_suffix('%') {
                Some(p) => ShapeValue::Num(length(p, env)? / 100.0),
                None => ShapeValue::Num(length(t, env)?),
            },
            Kind::Length => ShapeValue::Num(length(t, env)?),
            Kind::List => {
                let parts = split_list(t);
                if parts.is_empty() || t.eq_ignore_ascii_case("none") {
                    return None;
                }
                ShapeValue::List(parts.into_iter().map(|p| length(p, env)).collect::<Option<Vec<f32>>>()?)
            }
            Kind::Transform => {
                let list = TransformList::parse(t).ok()?;
                let percent = list.0.iter().any(|f| matches!(f, TransformFn::Translate { x_percent, y_percent, .. } | TransformFn::Translate3d { x_percent, y_percent, .. } if *x_percent != 0.0 || *y_percent != 0.0));
                if list.is_3d() || percent {
                    return None;
                }
                ShapeValue::Transform(Box::new(list))
            }
        })
    }

    /// The value as SVG reads it.
    pub(crate) fn text(&self) -> String {
        match self {
            ShapeValue::Num(v) => format!("{v}"),
            ShapeValue::Color(c) => format!("#{:06x}{:02x}", c & 0xff_ffff, c >> 24),
            ShapeValue::List(l) => l.iter().map(|v| format!("{v}")).collect::<Vec<_>>().join(" "),
            ShapeValue::Transform(t) if t.is_none() => "none".into(),
            // (functions both CSS and the SVG reader know, so a value
            // read again blends function by function)
            ShapeValue::Transform(t) => t
                .0
                .iter()
                .take_while(|f| **f != TransformFn::None)
                .map(|f| match *f {
                    TransformFn::Translate { x, y, .. } => format!("translate({x}px, {y}px)"),
                    TransformFn::Rotate(a) => format!("rotate({a}deg)"),
                    TransformFn::Scale(x, y) => format!("scale({x}, {y})"),
                    TransformFn::Skew(x, y) => format!("skew({x}deg, {y}deg)"),
                    f => {
                        let m = rf_core::transform3d::affine_part(&f.matrix3d(0.0, 0.0));
                        format!("matrix({}, {}, {}, {}, {}, {})", m[0], m[1], m[2], m[3], m[4], m[5])
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    /// The value `t` (0 to 1) of the way from `self` to `to`. `None`: the
    /// two do not blend (other kinds, lists of other lengths, transforms
    /// that do not match); the value then changes at once.
    pub(crate) fn mix(&self, to: &ShapeValue, t: f32) -> Option<ShapeValue> {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Some(match (self, to) {
            (ShapeValue::Num(a), ShapeValue::Num(b)) => ShapeValue::Num(l(*a, *b)),
            (ShapeValue::Color(a), ShapeValue::Color(b)) => ShapeValue::Color(crate::animate::lerp_color(*a, *b, t)),
            (ShapeValue::List(a), ShapeValue::List(b)) if a.len() == b.len() => ShapeValue::List(a.iter().zip(b).map(|(a, b)| l(*a, *b)).collect()),
            (ShapeValue::Transform(a), ShapeValue::Transform(b)) => ShapeValue::Transform(Box::new(a.mix(b, t)?)),
            _ => return None,
        })
    }
}

/// The value `value` of property `name` in a form the SVG reader knows:
/// `calc()`, `min()` and the other math worked out, a color of CSS (`rgb(0
/// 128 0 / 50%)`, `color-mix()`) as `#rrggbbaa`, a CSS transform as a
/// matrix. Other values stay as they are.
pub(crate) fn normalize<'v>(name: &str, value: &'v str, env: &rf_core::LenEnv) -> Cow<'v, str> {
    let Some(k) = kind(name) else { return Cow::Borrowed(value) };
    let needs = match k {
        Kind::Color => rf_svg::parse_color(value).is_none(),
        Kind::Transform => true,
        // (`rem` and the viewport units: the SVG reader does not know them)
        _ => value.contains('(') || value.contains("rem") || value.contains("vw") || value.contains("vh") || value.contains("vmin") || value.contains("vmax"),
    };
    match needs.then(|| ShapeValue::read(name, value, env)).flatten() {
        Some(v) => Cow::Owned(v.text()),
        None => Cow::Borrowed(value),
    }
}
