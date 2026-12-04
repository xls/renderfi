//! `::placeholder`: the look of the placeholder text of a field.
//!
//! As for `::first-line` (first_line.rs), no node is made. After the
//! styles of an update, each node that was styled is asked for the
//! `::placeholder` rules that fit it (only when a sheet has such rules).
//! Their declarations give a text style, made as the style of a child of
//! the node: a [`Part`]. A field that shows its placeholder takes the part
//! of the nearest node at or above it (a widget that is an `<input>` holds
//! the field that shows the text), and lays out and draws its placeholder
//! with it ([`Look`]): its font, `letter-spacing`, `word-spacing`,
//! `text-transform`, `text-align`, `text-decoration` and `text-shadow`,
//! its color, `opacity` and `background-color`. What the rule does not
//! set comes from the field, as in CSS.
//!
//! Without such rules none of this runs and nothing is kept: the
//! placeholder has the field's style, in `placeholder-color` or else in
//! the text color faded.

use crate::first_line::apply;
use rf_core::style::TextStyle;
use rf_core::{Context, NodeId};

/// What the `::placeholder` rules of one node give.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    /// The node's own text style: what `text` is compared with (see
    /// [`apply`]).
    pub base: TextStyle,
    /// The text style made as the style of a child of the node.
    pub text: TextStyle,
    /// A rule sets the color (else the field's `placeholder-color`, or
    /// its text color faded).
    pub color: bool,
    pub opacity: f32,
    /// `background-color` (straight alpha); 0: none.
    pub background: u32,
}

/// How a field lays out and draws its placeholder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    /// Its text style; `color` is the color the glyphs are drawn in.
    pub text: TextStyle,
    /// Drawn at 45% (no color of its own).
    pub faded: bool,
    pub opacity: f32,
    /// Behind the line, as wide as the field (0: none).
    pub background: u32,
}

/// How much a placeholder with no color of its own is faded.
const FADED: f32 = 0.45;

impl Look {
    /// The look of the placeholder of a field with the text style `own`,
    /// under `part` (the nearest `::placeholder` part at or above it).
    /// `input`: a one-line field, whose line keeps its own line height (as
    /// in Chromium).
    pub fn of(part: Option<&Part>, own: &TextStyle, input: bool) -> Look {
        let mut text = *own;
        let (mut opacity, mut background, mut color) = (1.0, 0, false);
        if let Some(p) = part {
            apply(&mut text, &p.base, &p.text);
            text.rise = 0.0;
            // (Chromium's placeholder is a block: it takes `text-align` too)
            if p.text.align != p.base.align && text.align == p.base.align {
                text.align = p.text.align;
            }
            if p.color {
                text.color = p.text.color;
            }
            (opacity, background, color) = (p.opacity, p.background, p.color);
            if input {
                text.line_height = own.line_height;
            }
        }
        let own_color = (own.rare != 0).then(|| own.rare().placeholder_color).filter(|c| c >> 24 != 0);
        let faded = match own_color {
            _ if color => false,
            Some(c) => {
                text.color = c;
                false
            }
            None => true,
        };
        Look { text, faded, opacity, background }
    }

    /// The opacity the glyphs are drawn with, from the node's `op`.
    pub fn opacity(&self, op: f32) -> f32 {
        op * self.opacity * if self.faded { FADED } else { 1.0 }
    }
}

/// The part that styles the placeholder of `node`: its own, else that of
/// the nearest node above it that has one.
pub(crate) fn part_of<'p>(parts: &'p rf_util::FastMap<NodeId, Part>, ctx: &Context, node: NodeId) -> Option<&'p Part> {
    if parts.is_empty() {
        return None;
    }
    std::iter::successors(Some(node), |&n| ctx.node(n)?.parent).find_map(|n| parts.get(&n))
}
