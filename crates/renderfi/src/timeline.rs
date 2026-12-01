//! Scroll-driven animations: `animation-timeline: scroll()` and `view()`,
//! the named timelines (`scroll-timeline`, `view-timeline`,
//! `timeline-scope`) and `animation-range`.
//!
//! An animation on a scroll or view timeline has no clock. Its progress is
//! a place in a scroll range. After each update that moved a scroll
//! position or laid something out, [`crate::Ui::timelines_pass`] works
//! out the progress of every such animation from the layout and the
//! scroll positions. Only a node whose progress changed is styled again.
//! An idle app does nothing here, and a subject out of view keeps the
//! same progress (before or after its range): it is not styled again.

use std::sync::Arc;

use rf_core::NodeId;
use rf_core::effects::Len;

/// What drives an animation (`animation-timeline`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Timeline {
    /// Time (the default).
    Auto,
    /// Nothing: the animation has no effect.
    None,
    /// `scroll()`: the scroll position of a scroll container.
    Scroll { scroller: Scroller, axis: Axis },
    /// `view()`: where the node is in its scroll container.
    View { axis: Axis, inset: [Inset; 2] },
    /// The name of a `scroll-timeline` or `view-timeline` (`--list`).
    Named(Arc<str>),
}

/// The timeline and the range of each animation of a node.
pub(crate) type Driven = Vec<(Timeline, [RangeEdge; 2])>;

/// The scroll container of `scroll()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scroller {
    Nearest,
    Root,
    Own,
}

/// The axis of a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Axis {
    #[default]
    Block,
    Inline,
    X,
    Y,
}

impl Axis {
    fn parse(t: &str) -> Option<Axis> {
        Some(match t {
            "block" => Axis::Block,
            "inline" => Axis::Inline,
            "x" => Axis::X,
            "y" => Axis::Y,
            _ => return None,
        })
    }

    /// Down (y) or across (x). Text runs across: the block axis is y.
    fn vertical(self) -> bool {
        matches!(self, Axis::Block | Axis::Y)
    }
}

/// One side of `view-timeline-inset` or of the inset of `view()`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Inset {
    /// The `scroll-padding` of the scroll container.
    #[default]
    Auto,
    /// px plus a percentage of the scroll port.
    Len(Len),
}

impl Inset {
    /// One or two insets (start, end; one is both).
    fn parse_pair(words: &[&str]) -> Option<[Inset; 2]> {
        let one = |w: &str| if w == "auto" { Some(Inset::Auto) } else { Len::parse(w).map(Inset::Len) };
        match words {
            [] => Some([Inset::Auto; 2]),
            [a] => Some([one(a)?; 2]),
            [a, b] => Some([one(a)?, one(b)?]),
            _ => None,
        }
    }

    fn px(self, padding: f32, port: f32) -> f32 {
        match self {
            Inset::Auto => padding,
            Inset::Len(l) => l.resolve(port),
        }
    }
}

/// A named part of a view timeline (`animation-range: entry 10%`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Cover,
    Contain,
    Entry,
    Exit,
    EntryCrossing,
    ExitCrossing,
}

/// `animation-range-start` or `-end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RangeEdge {
    /// `normal`: the start or end of the whole timeline.
    pub normal: bool,
    /// The part the offset is in; none is the whole timeline (`cover`).
    pub part: Option<Part>,
    pub offset: Len,
}

impl RangeEdge {
    pub const NORMAL: RangeEdge = RangeEdge { normal: true, part: None, offset: Len::ZERO };

    /// `normal`, `10%`, `entry`, `exit 20px`. A name alone is its 0% at
    /// the start and its 100% at the end.
    pub fn parse(s: &str, end: bool) -> Option<RangeEdge> {
        let words: Vec<&str> = s.split_whitespace().collect();
        let part = |w: &str| {
            Some(match w {
                "cover" => Part::Cover,
                "contain" => Part::Contain,
                "entry" => Part::Entry,
                "exit" => Part::Exit,
                "entry-crossing" => Part::EntryCrossing,
                "exit-crossing" => Part::ExitCrossing,
                _ => return None,
            })
        };
        Some(match words[..] {
            ["normal"] => RangeEdge::NORMAL,
            [w] => match part(w) {
                Some(p) => RangeEdge { normal: false, part: Some(p), offset: Len { px: 0.0, percent: if end { 100.0 } else { 0.0 }, expr: 0 } },
                None => RangeEdge { normal: false, part: None, offset: Len::parse(w)? },
            },
            [p, w] => RangeEdge { normal: false, part: Some(part(p)?), offset: Len::parse(w)? },
            _ => return None,
        })
    }
}

/// `animation-composition`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Composition {
    #[default]
    Replace,
    Add,
    Accumulate,
}

impl Composition {
    pub fn parse(s: &str) -> Option<Composition> {
        Some(match s.trim() {
            "replace" => Composition::Replace,
            "add" => Composition::Add,
            "accumulate" => Composition::Accumulate,
            _ => return None,
        })
    }
}

impl Timeline {
    /// One value of `animation-timeline`.
    pub fn parse(s: &str) -> Option<Timeline> {
        let s = s.trim();
        let args = |f: &str| s.strip_prefix(f).and_then(|r| r.trim_start().strip_prefix('(')).and_then(|r| r.strip_suffix(')')).map(|r| r.split_whitespace().collect::<Vec<_>>());
        if let Some(words) = args("scroll") {
            let (mut scroller, mut axis) = (None, None);
            for w in words {
                match w {
                    "nearest" if scroller.is_none() => scroller = Some(Scroller::Nearest),
                    "root" if scroller.is_none() => scroller = Some(Scroller::Root),
                    "self" if scroller.is_none() => scroller = Some(Scroller::Own),
                    _ if axis.is_none() => axis = Some(Axis::parse(w)?),
                    _ => return None,
                }
            }
            return Some(Timeline::Scroll { scroller: scroller.unwrap_or(Scroller::Nearest), axis: axis.unwrap_or_default() });
        }
        if let Some(words) = args("view") {
            // [axis] [inset], in either order
            let (axis, rest): (Option<Axis>, Vec<&str>) = match (words.first().and_then(|w| Axis::parse(w)), words.last().and_then(|w| Axis::parse(w))) {
                (Some(a), _) => (Some(a), words[1..].to_vec()),
                (None, Some(a)) => (Some(a), words[..words.len() - 1].to_vec()),
                _ => (None, words),
            };
            return Some(Timeline::View { axis: axis.unwrap_or_default(), inset: Inset::parse_pair(&rest)? });
        }
        match s {
            "auto" => Some(Timeline::Auto),
            "none" => Some(Timeline::None),
            _ if s.len() > 2 && s.starts_with("--") && !s.contains(|c: char| c.is_whitespace() || c == '(') => Some(Timeline::Named(Arc::from(s))),
            _ => None,
        }
    }
}

/// The named timelines a node declares, and the names it lets its whole
/// subtree see (`timeline-scope`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Declared {
    /// `scroll-timeline`: (name, axis).
    pub scroll: Vec<(Arc<str>, Axis)>,
    /// `view-timeline`: (name, axis, inset).
    pub view: Vec<(Arc<str>, Axis, [Inset; 2])>,
    /// `timeline-scope`: `all`, or names.
    pub scope_all: bool,
    pub scope: Vec<Arc<str>>,
}

impl Declared {
    /// From the values of the properties (None: not set). Values that
    /// cannot be read go to `warnings`.
    pub fn parse(get: impl Fn(rf_core::Atom) -> Option<String>, warnings: &mut Vec<String>) -> Declared {
        use rf_core::builtin::atoms;
        let list = |a: rf_core::Atom| get(a).map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
        let names = |a: rf_core::Atom, what: &str, warnings: &mut Vec<String>| {
            list(a)
                .into_iter()
                .filter_map(|n| match n.as_str() {
                    "none" => None,
                    _ if n.starts_with("--") && n.len() > 2 => Some(Arc::from(n.as_str())),
                    _ => {
                        warnings.push(format!("{what}: '{n}' is not a name like --name"));
                        None
                    }
                })
                .collect::<Vec<Arc<str>>>()
        };
        let axes = |a: rf_core::Atom, what: &str, warnings: &mut Vec<String>| {
            list(a)
                .into_iter()
                .map(|w| {
                    Axis::parse(&w).unwrap_or_else(|| {
                        warnings.push(format!("{what}: '{w}' is not block, inline, x or y"));
                        Axis::Block
                    })
                })
                .collect::<Vec<_>>()
        };
        let at = |v: &[Axis], i: usize| if v.is_empty() { Axis::Block } else { v[i % v.len()] };
        let mut d = Declared::default();
        let scroll_names = names(atoms::SCROLL_TIMELINE_NAME, "scroll-timeline-name", warnings);
        let scroll_axes = axes(atoms::SCROLL_TIMELINE_AXIS, "scroll-timeline-axis", warnings);
        d.scroll = scroll_names.into_iter().enumerate().map(|(i, n)| (n, at(&scroll_axes, i))).collect();
        let view_names = names(atoms::VIEW_TIMELINE_NAME, "view-timeline-name", warnings);
        let view_axes = axes(atoms::VIEW_TIMELINE_AXIS, "view-timeline-axis", warnings);
        let insets: Vec<[Inset; 2]> = list(atoms::VIEW_TIMELINE_INSET)
            .into_iter()
            .map(|v| {
                Inset::parse_pair(&v.split_whitespace().collect::<Vec<_>>()).unwrap_or_else(|| {
                    warnings.push(format!("view-timeline-inset: '{v}' is not auto or one or two lengths"));
                    [Inset::Auto; 2]
                })
            })
            .collect();
        d.view = view_names.into_iter().enumerate().map(|(i, n)| (n, at(&view_axes, i), if insets.is_empty() { [Inset::Auto; 2] } else { insets[i % insets.len()] })).collect();
        for n in list(atoms::TIMELINE_SCOPE) {
            match n.as_str() {
                "all" => d.scope_all = true,
                "none" => {}
                _ if n.starts_with("--") => d.scope.push(Arc::from(n.as_str())),
                _ => warnings.push(format!("timeline-scope: '{n}' is not none, all or a name like --name")),
            }
        }
        d
    }

    pub fn is_empty(&self) -> bool {
        self.scroll.is_empty() && self.view.is_empty() && !self.scope_all && self.scope.is_empty()
    }

    fn declares(&self, name: &str) -> bool {
        self.scroll.iter().any(|s| &*s.0 == name) || self.view.iter().any(|v| &*v.0 == name)
    }

    fn scopes(&self, name: &str) -> bool {
        self.scope_all || self.scope.iter().any(|s| &**s == name)
    }
}

/// A timeline found for one animation: what the progress is measured on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// The scroll position of `scroller`.
    Scroll { scroller: NodeId, axis: Axis },
    /// Where `subject` is in the scroll port of `scroller`.
    View { subject: NodeId, scroller: NodeId, axis: Axis, inset: [Inset; 2] },
}

/// The box of a node the pass needs: its border box (x, y, width,
/// height), its border (top, right, bottom, left), its scroll padding and
/// its scroll range (max x, max y).
struct BoxOf {
    rect: [f32; 4],
    border: [f32; 4],
    padding: [f32; 4],
    max: (f32, f32),
}

/// The progress of an animation in its range: below 0 before it, above 1
/// after it. All values before (and all after) are one value, so a
/// subject far out of view does not change it.
fn progress(at: f32, start: f32, end: f32) -> f32 {
    let p = if end - start > 1e-4 { (at - start) / (end - start) } else if at < start { -1.0 } else { 2.0 };
    if p < 0.0 {
        -1.0
    } else if p > 1.0 {
        2.0
    } else {
        p
    }
}

/// The scroll offsets (along the axis) where a part of a view timeline
/// starts and ends: the subject goes from `s0` to `s1` in the content of
/// the scroll container, whose port is `port` long; `inset` shrinks the
/// port at its start and end.
fn part_range(part: Part, s0: f32, s1: f32, port: f32, inset: [f32; 2]) -> (f32, f32) {
    // the subject's start meets the port's end, and its end the port's start
    let cover = (s0 - port + inset[1], s1 - inset[0]);
    // the subject's end meets the port's end, and its start the port's start
    let (a, b) = (s1 - port + inset[1], s0 - inset[0]);
    let contain = (a.min(b), a.max(b));
    match part {
        Part::Cover => cover,
        Part::Contain => contain,
        Part::Entry => (cover.0, contain.0),
        Part::Exit => (contain.1, cover.1),
        Part::EntryCrossing => (cover.0, a),
        Part::ExitCrossing => (b, cover.1),
    }
}

/// Where an edge of `animation-range` is, as a scroll offset. `whole` is
/// the range of `normal` and of an edge without a part; `part` gives the
/// range of a named part.
fn edge_at(edge: RangeEdge, end: bool, whole: (f32, f32), part: &dyn Fn(Part) -> (f32, f32)) -> f32 {
    if edge.normal {
        return if end { whole.1 } else { whole.0 };
    }
    let (a, b) = edge.part.map_or(whole, part);
    a + edge.offset.percent / 100.0 * (b - a) + edge.offset.px
}

impl crate::Ui {
    /// The box of `node` as the pass needs it.
    fn timeline_box(&self, node: NodeId) -> Option<BoxOf> {
        let l = self.frame.layout(node)?;
        let b = &l.style.layout.border;
        let p = &l.style.scroll.padding;
        Some(BoxOf { rect: [l.rect.x, l.rect.y, l.rect.width, l.rect.height], border: [b.top, b.right, b.bottom, b.left], padding: *p, max: self.frame.max_scroll(node) })
    }

    /// The node is a scroll container.
    fn scrolls(&self, node: NodeId) -> bool {
        self.frame.layout(node).is_some_and(|l| l.style.layout.overflow != rf_layout::Overflow::Visible)
    }

    /// The nearest scroll container above `node` (not `node` itself).
    fn scroller_above(&self, node: NodeId) -> Option<NodeId> {
        std::iter::successors(self.ctx.node(node).and_then(|n| n.parent), |&n| self.ctx.node(n).and_then(|x| x.parent)).find(|&n| self.scrolls(n))
    }

    /// The timeline named `name` for an animation of `node`: declared by
    /// the node or a node above it, or inside a node above it that lets
    /// its subtree see the name (`timeline-scope`).
    fn named_timeline(&self, node: NodeId, name: &str) -> Option<Source> {
        let decls = &self.frame.timelines;
        let declared = |n: NodeId| -> Option<Source> {
            let d = decls.get(&n)?;
            if let Some((_, axis)) = d.scroll.iter().find(|s| &*s.0 == name) {
                return Some(Source::Scroll { scroller: n, axis: *axis });
            }
            let (_, axis, inset) = d.view.iter().find(|v| &*v.0 == name)?;
            Some(Source::View { subject: n, scroller: self.scroller_above(n)?, axis: *axis, inset: *inset })
        };
        for a in std::iter::successors(Some(node), |&n| self.ctx.node(n).and_then(|x| x.parent)) {
            let Some(d) = decls.get(&a) else { continue };
            if d.declares(name) {
                return declared(a);
            }
            if d.scopes(name) {
                // the one node inside that declares it (none, or more than one: inactive)
                let mut found = decls.iter().filter(|(n, d)| **n != a && d.declares(name) && crate::frame::is_below(&self.ctx, **n, a)).map(|(n, _)| *n);
                let first = found.next()?;
                return if found.next().is_none() { declared(first) } else { None };
            }
        }
        None
    }

    /// The source of timeline `t` for an animation of `node`.
    fn timeline_source(&self, node: NodeId, t: &Timeline) -> Option<Source> {
        match t {
            Timeline::Auto | Timeline::None => None,
            Timeline::Scroll { scroller, axis } => {
                let scroller = match scroller {
                    Scroller::Nearest => self.scroller_above(node)?,
                    Scroller::Root => self.ctx.root()?,
                    Scroller::Own => node,
                };
                Some(Source::Scroll { scroller, axis: *axis })
            }
            Timeline::View { axis, inset } => Some(Source::View { subject: node, scroller: self.scroller_above(node)?, axis: *axis, inset: *inset }),
            Timeline::Named(name) => self.named_timeline(node, name),
        }
    }

    /// The progress of one animation on its timeline. None: the timeline
    /// is not active (no scroll container, nothing to scroll, no layout).
    fn timeline_progress(&self, node: NodeId, t: &Timeline, range: [RangeEdge; 2]) -> Option<f32> {
        match self.timeline_source(node, t)? {
            Source::Scroll { scroller, axis } => {
                let b = self.timeline_box(scroller)?;
                let v = axis.vertical();
                let max = if v { b.max.1 } else { b.max.0 };
                if max <= 0.0 || !self.scrolls(scroller) {
                    return None;
                }
                let off = self.scroll_offset(scroller);
                let at = if v { off.1 } else { off.0 };
                let whole = (0.0, max);
                let start = edge_at(range[0], false, whole, &|_| whole);
                let end = edge_at(range[1], true, whole, &|_| whole);
                Some(progress(at, start, end)).filter(|p| !p.is_nan())
            }
            Source::View { subject, scroller, axis, inset } => {
                let (s, c) = (self.timeline_box(subject)?, self.timeline_box(scroller)?);
                let v = axis.vertical();
                let (i, len) = if v { (1, 3) } else { (0, 2) };
                // (the start side of the axis: top or left)
                let (start_side, end_side) = if v { (0, 2) } else { (3, 1) };
                let port = c.rect[len] - c.border[start_side] - c.border[end_side];
                let s0 = s.rect[i] - c.rect[i] - c.border[start_side];
                let s1 = s0 + s.rect[len];
                let insets = [inset[0].px(c.padding[start_side], port), inset[1].px(c.padding[end_side], port)];
                let off = self.scroll_offset(scroller);
                let at = if v { off.1 } else { off.0 };
                let part = |p: Part| part_range(p, s0, s1, port, insets);
                let whole = part(Part::Cover);
                let start = edge_at(range[0], false, whole, &part);
                let end = edge_at(range[1], true, whole, &part);
                Some(progress(at, start, end)).filter(|p| !p.is_nan())
            }
        }
    }

    /// Work out the progress of every scroll-driven animation after an
    /// update, from the layout and the scroll positions. A node whose
    /// progress changed is styled again; then the caller runs the update
    /// once more (true). Nothing is done without such animations, and
    /// nothing when no scroll position, layout or animation changed.
    pub(crate) fn timelines_pass(&mut self, relayout: bool) -> bool {
        if !self.frame.animator.has_driven() {
            return false;
        }
        let key = self.view_key();
        let version = self.frame.animator.driven_version() ^ self.frame.timelines_version.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        if !relayout && key == self.timeline_key.0 && version == self.timeline_key.1 {
            return false;
        }
        self.timeline_key = (key, version);
        rf_trace::zone!("ui.timelines");
        let mut changed: Vec<NodeId> = Vec::new();
        let nodes: Vec<(NodeId, Driven)> = self.frame.animator.driven().filter(|(n, _)| self.ctx.node(*n).is_some()).collect();
        for (node, list) in nodes {
            // (a node that is not shown has no box: its timelines are not active)
            let values: Vec<Option<f32>> = list.iter().map(|(t, range)| if *t == Timeline::Auto { None } else { self.timeline_progress(node, t, *range) }).collect();
            if self.frame.animator.set_progress(node, values) {
                changed.push(node);
            }
        }
        if changed.is_empty() {
            return false;
        }
        self.frame.invalidate_style_of(&changed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timelines_parse() {
        assert_eq!(Timeline::parse("scroll()"), Some(Timeline::Scroll { scroller: Scroller::Nearest, axis: Axis::Block }));
        assert_eq!(Timeline::parse("scroll(root x)"), Some(Timeline::Scroll { scroller: Scroller::Root, axis: Axis::X }));
        assert_eq!(Timeline::parse("scroll(inline self)"), Some(Timeline::Scroll { scroller: Scroller::Own, axis: Axis::Inline }));
        assert_eq!(Timeline::parse("scroll(root root)"), None);
        assert_eq!(Timeline::parse("view()"), Some(Timeline::View { axis: Axis::Block, inset: [Inset::Auto; 2] }));
        assert_eq!(Timeline::parse("view(x 10px 20%)"), Some(Timeline::View { axis: Axis::X, inset: [Inset::Len(Len::px(10.0)), Inset::Len(Len { px: 0.0, percent: 20.0, expr: 0 })] }));
        assert_eq!(Timeline::parse("view(10px inline)"), Some(Timeline::View { axis: Axis::Inline, inset: [Inset::Len(Len::px(10.0)); 2] }));
        assert_eq!(Timeline::parse("--list"), Some(Timeline::Named(Arc::from("--list"))));
        assert_eq!(Timeline::parse("auto"), Some(Timeline::Auto));
        assert_eq!(Timeline::parse("none"), Some(Timeline::None));
        assert_eq!(Timeline::parse("list"), None);
    }

    #[test]
    fn ranges_parse() {
        assert_eq!(RangeEdge::parse("normal", false), Some(RangeEdge::NORMAL));
        assert_eq!(RangeEdge::parse("entry", false), Some(RangeEdge { normal: false, part: Some(Part::Entry), offset: Len::ZERO }));
        assert_eq!(RangeEdge::parse("entry", true), Some(RangeEdge { normal: false, part: Some(Part::Entry), offset: Len { px: 0.0, percent: 100.0, expr: 0 } }));
        assert_eq!(RangeEdge::parse("exit-crossing 20px", true), Some(RangeEdge { normal: false, part: Some(Part::ExitCrossing), offset: Len::px(20.0) }));
        assert_eq!(RangeEdge::parse("25%", false), Some(RangeEdge { normal: false, part: None, offset: Len { px: 0.0, percent: 25.0, expr: 0 } }));
        assert_eq!(RangeEdge::parse("sideways 2%", false), None);
    }

    #[test]
    fn view_parts_follow_the_web() {
        // a 100 px subject at 500 px in the content of a 300 px port
        let r = |p| part_range(p, 500.0, 600.0, 300.0, [0.0, 0.0]);
        assert_eq!(r(Part::Cover), (200.0, 600.0));
        assert_eq!(r(Part::Contain), (300.0, 500.0));
        assert_eq!(r(Part::Entry), (200.0, 300.0));
        assert_eq!(r(Part::Exit), (500.0, 600.0));
        assert_eq!(r(Part::EntryCrossing), (200.0, 300.0));
        assert_eq!(r(Part::ExitCrossing), (500.0, 600.0));
        // a subject larger than the port: contain is while it fills the port
        let big = |p| part_range(p, 500.0, 900.0, 300.0, [0.0, 0.0]);
        assert_eq!(big(Part::Contain), (500.0, 600.0));
        assert_eq!(big(Part::EntryCrossing), (200.0, 600.0));
        // insets make the port smaller
        assert_eq!(part_range(Part::Cover, 500.0, 600.0, 300.0, [10.0, 20.0]), (220.0, 590.0));
        // progress before and after the range is one value each
        assert_eq!(progress(100.0, 200.0, 600.0), -1.0);
        assert_eq!(progress(400.0, 200.0, 600.0), 0.5);
        assert_eq!(progress(900.0, 200.0, 600.0), 2.0);
    }
}
