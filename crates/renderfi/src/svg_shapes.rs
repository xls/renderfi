//! Page CSS for the elements inside an SVG picture: `.icon circle { fill:
//! currentColor }`, `svg:hover path { stroke: red }`, `svg .accent {
//! stroke-width: 3 }`.
//!
//! The elements of a picture are not nodes. When the sheets have such
//! rules (`StyleIndex::has_shape_rules`), an svg node that is styled
//! matches them against the elements of its picture, whose parents lead
//! to the svg node itself (the root `<svg>` element is the node) and on
//! up the tree. The declarations go into the node's SVG paint values
//! (`SvgPaint::shapes`), so the picture is made again only when they
//! change, and kept for each state (`vectors.rs`). Nothing runs per
//! frame, and an app without such rules pays one test per svg node that
//! is styled.
//!
//! The cascade is the one of the web: the presentation attributes of an
//! element, then the picture's own `<style>` rules, then the page's rules,
//! then the element's `style` attribute. An element of a picture has no
//! states of its own: `:hover` matches on the svg node and the nodes above
//! it (`svg:hover path`), not on one shape (`svg path:hover`).

use crate::frame::El;
use rf_markup::Element;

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
}

impl<'a, 'e> ShapeEl<'a, 'e> {
    fn shape(&self) -> &'a rf_svg::Shape {
        &self.shapes[self.i]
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
        if self.outside { self.node.id() } else { self.shape().attr("id").map(str::trim) }
    }
    fn has_class(&self, class: &str) -> bool {
        if self.outside {
            return self.node.has_class(class);
        }
        self.shape().attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
    }
    fn attr(&self, name: &str) -> Option<&str> {
        if self.outside { self.node.attr(name) } else { self.shape().attr(name) }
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

/// The declarations the page's rules give the elements of the picture
/// `shapes` that the svg node `host` shows: (element number, name, value),
/// with the node's variables put in. A value whose variable is missing is
/// left out.
pub(crate) fn shape_declarations(index: &rf_markup::StyleIndex, host: El, shapes: &[rf_svg::Shape], vars: &rf_markup::Vars, viewport: (f32, f32)) -> Vec<(u32, String, String)> {
    let mut out = Vec::new();
    for i in 1..shapes.len() {
        let el = ShapeEl { shapes, i, node: host, outside: false };
        for d in index.shape_declarations(el, viewport) {
            if let Some(v) = rf_markup::substitute_vars(&d.value, vars) {
                out.push((i as u32, d.name.clone(), v.into_owned()));
            }
        }
    }
    out
}
