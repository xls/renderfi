//! Text measured without a layout pass: the web's `measureText` of a
//! canvas, or a hidden span that a page measures (fitted titles, labels
//! drawn on a canvas, a column as wide as its longest cell).
//!
//! [`Ui::measure_text`] styles the text as a `span` with the given CSS,
//! alone below a node (the root by default), and lays it out as layout
//! lays out such a span: the same font resolution (family lists, the
//! fallback fonts, `@font-face` fonts), the same `letter-spacing`,
//! `text-transform` and line height, the same wrapping, and the same
//! units (widths in 1/64 px, as browsers do). The style of one style text
//! is kept, and the layout comes from the text cache that layout uses:
//! measuring the same text again costs a lookup.

use crate::{NodeId, Ui, declarations::plan_style};
use rf_core::{Atom, Error, Value};

/// The `white-space` a measured text gets ([`MeasureTextInfo::white_space`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhiteSpace {
    /// What the style says, else what the text inherits (`normal`).
    #[default]
    Inherit,
    /// Lines wrap at the width.
    Normal,
    /// One line, whatever the width.
    Nowrap,
    /// Lines break only at line breaks in the text.
    Pre,
    PreWrap,
    PreLine,
    /// Like `Normal`, and spaces at the end of a line take room.
    BreakSpaces,
}

impl WhiteSpace {
    /// The CSS keyword (`None` for [`WhiteSpace::Inherit`]).
    fn css(self) -> Option<&'static str> {
        Some(match self {
            WhiteSpace::Inherit => return None,
            WhiteSpace::Normal => "normal",
            WhiteSpace::Nowrap => "nowrap",
            WhiteSpace::Pre => "pre",
            WhiteSpace::PreWrap => "pre-wrap",
            WhiteSpace::PreLine => "pre-line",
            WhiteSpace::BreakSpaces => "break-spaces",
        })
    }
}

/// What [`Ui::measure_text`] measures.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeasureTextInfo<'a> {
    /// The text, as it is: spaces are not collapsed (as for the value of
    /// a `<text>` or a bound span).
    pub text: &'a str,
    /// A CSS `font` shorthand (`"bold 16px Inter, sans-serif"`), or CSS
    /// declarations (`"font-size: 20px; letter-spacing: 1px;
    /// text-transform: uppercase"`). Empty: the style the text inherits.
    /// `var()` is not read here.
    pub style: &'a str,
    /// Wrap the lines at this width. `None` (or 0): one line per line
    /// break in the text.
    pub max_width: Option<f32>,
    pub white_space: WhiteSpace,
    /// The node the text inherits from (its font, size, line height,
    /// ...). `None`: the root.
    pub parent: Option<NodeId>,
}

/// The size of a measured text ([`Ui::measure_text`]), like the web's
/// `TextMetrics` with lines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMeasure {
    /// The width of the widest line, in 1/64 px rounded up (as layout).
    pub width: f32,
    /// The height of all lines: in 1/64 px on a page of the HTML preset,
    /// else whole pixels (as layout).
    pub height: f32,
    pub line_count: u32,
    /// The baseline of the first line, from the top of the text.
    pub baseline: f32,
}

impl Ui {
    /// Measure a text without a layout pass. The numbers are the size a
    /// `span` with `info.style` would get, alone in a box below
    /// `info.parent`: the same fonts, fallbacks, family lists, spacing,
    /// wrapping and rounding as layout.
    ///
    /// Before the first update nothing is styled yet: the text inherits
    /// the defaults. An unknown property or a value that cannot be read
    /// is the error. Needs the fonts (`load_default_fonts`).
    pub fn measure_text(&self, info: &MeasureTextInfo) -> Result<TextMeasure, Error> {
        let set = self.font_set.ok_or(Error::InvalidArgument("measure text: no fonts are loaded (load_default_fonts)"))?;
        let parent = match info.parent {
            Some(p) if self.ctx.node(p).is_none() => return Err(Error::InvalidHandle { node: p }),
            Some(p) => p,
            None => self.ctx.root().ok_or(Error::InvalidArgument("measure text: the tree has no root"))?,
        };
        let parent_text = self.frame.computed_style(parent).map_or(rf_core::style::TextStyle::ROOT, |c| c.text);
        // (a font shorthand has no colon; declarations have one)
        let font = !info.style.contains(':') && !info.style.trim().is_empty();
        let white_space = info.white_space.css();
        // the key of the kept style: the style text, and the white-space
        // after a byte that no CSS has (no allocation for the common case)
        let mut key_buf = String::new();
        let key = match (font, white_space) {
            (false, None) => info.style,
            _ => {
                key_buf.push_str(if font { "font:" } else { "" });
                key_buf.push_str(info.style);
                if let Some(ws) = white_space {
                    key_buf.push('\u{0}');
                    key_buf.push_str(ws);
                }
                &key_buf
            }
        };
        let ts = self.frame.measure_style(&self.ctx, &self.fonts, Some(&set), key, &parent_text, self.viewport, || {
            let target = MeasureDecls { ctx: &self.ctx, node: parent };
            let mut planned = match font {
                true => plan_style(&target, &format!("font: {}", info.style)),
                false => plan_style(&target, info.style),
            }
            .map_err(|e| e.error)?;
            if let Some(ws) = white_space {
                planned.extend(plan_style(&target, &format!("white-space: {ws}")).map_err(|e| e.error)?);
            }
            // (the values as a sheet gives them: converted, the last one
            // wins, and a value taken back is not there)
            let mut values: Vec<(Atom, Value)> = Vec::with_capacity(planned.len());
            for (a, v) in planned {
                values.retain(|(x, _)| *x != a);
                if !matches!(v, Value::Null) {
                    values.push((a, self.ctx.convert(parent, a, &v)?));
                }
            }
            Ok(values)
        })?;
        Ok(self.frame.measure_laid(&self.ctx, &self.fonts, &set, &ts, info.text, info.max_width))
    }
}

/// The node type the declarations of a measured text are read for.
struct MeasureDecls<'a> {
    ctx: &'a rf_core::Context,
    node: NodeId,
}

impl crate::declarations::DeclTarget for MeasureDecls<'_> {
    fn property(&self, name: &str) -> Option<Atom> {
        self.ctx.lookup_atom(name)
    }
    fn takes(&self, prop: Atom, value: &Value) -> Result<(), Error> {
        self.ctx.convert(self.node, prop, value).map(drop)
    }
}

#[cfg(test)]
#[path = "measure_tests.rs"]
mod tests;
