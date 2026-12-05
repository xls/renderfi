//! Math typesetting for renderfi: MathML Core and a TeX subset, laid out
//! with the OpenType `MATH` table of a math font.
//!
//! - [`register`] adds the `math` node type: `<math tex="..."/>`, or
//!   MathML as the element's content. A `math` inside a `text` flows in the
//!   line, on the text's baseline. Colour and font size come from CSS.
//! - [`tex::parse`] and [`mathml::parse`] read a formula into the same
//!   tree ([`Node`]); [`mathml::write`] writes a tree as MathML.
//! - [`layout()`] turns a tree into glyphs and rules ([`Layout`]) by the
//!   rules of MathML Core and TeX: display and inline style, script
//!   levels, the operator dictionary, stretchy fences and big operators
//!   from the font's glyph variants and assemblies.
//! - [`speak`] is the spoken form for screen readers; the node has the
//!   role `math` and this text as its name.
//! - A formula is selected as a whole where `user-select` allows it, by
//!   the engine's text selection: a press or a drag over the text around
//!   it selects it, and a copy gives its source as text and MathML as
//!   HTML (`Ui::copy_selection`, Ctrl+C).
//! - With `editable` (`<math editable="true">`) a formula is an equation
//!   editor: a caret that moves through the structure, typing with
//!   templates, commands for a toolbar ([`edit()`], [`edit_state`]), undo,
//!   and TeX and MathML on the clipboard. The model is [`edit::Editor`].
//!
//! One formula is one node (a native widget). It is parsed when its source
//! changes and laid out when the source, font, size or style changes; the
//! engine keeps its drawing, so a redraw makes no new commands.
//!
//! ```
//! use renderfi::Ui;
//! let mut ui = Ui::with_threads(1);
//! rf_math::register(&mut ui).unwrap();
//! let root = ui
//!     .load_markup(
//!         r#"<box style="flex-direction: column; font-size: 18">
//!              <math id="f" display="block" tex="x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}"/>
//!              <text>Inline: <math id="g"><msup><mi>e</mi><mi>x</mi></msup></math>.</text>
//!            </box>"#,
//!     )
//!     .unwrap();
//! ui.set_root(root).unwrap();
//! ui.update(640.0, 200.0);
//! let f = ui.find("f").unwrap();
//! assert_eq!(ui.accessible_name(ui.find("g").unwrap()), "e to the power x");
//! // an edit lays out this formula only
//! ui.set(f, "tex", r"\frac{a}{b}").unwrap();
//! ui.update(640.0, 200.0);
//! assert_eq!(ui.accessible_name(f), "fraction a over b end fraction");
//! assert_eq!(rf_math::stats(&mut ui, f).unwrap().layouts, 2);
//! ```
//!
//! The parsers and the layout work without a `Ui`:
//!
//! ```
//! let tree = rf_math::tex::parse(r"\sum_{i=1}^n i^2").unwrap();
//! assert_eq!(rf_math::speak(&tree), "sum from i equals 1 to n of i squared");
//! let mut fonts = renderfi::FontCollection::new();
//! let font = fonts.add(rf_math::bundled_font());
//! let inline = rf_math::layout(&tree, &fonts, font, 16.0, false, &mut rf_math::Metrics::default());
//! let display = rf_math::layout(&tree, &fonts, font, 16.0, true, &mut rf_math::Metrics::default());
//! // display style: the limits go above and below the bigger sign
//! assert!(display.width < inline.width && display.ascent > inline.ascent);
//! ```
//!
//! The bundled font is Latin Modern Math (GUST Font License, see
//! `fonts/README.md`), behind the feature `bundled-font` (on by default).
//! Guide: `docs/guide/math.md`.

pub mod alphabet;
pub mod edit;
pub mod layout;
pub mod mathml;
pub mod opdict;
pub mod speech;
pub mod symbols;
pub mod tex;
pub mod tree;
mod widget;

pub use layout::{Item, Layout, Mark, Metrics, layout, layout_edit};
pub use speech::speak;
pub use tex::ParseError;
pub use tree::{Len, Node, Op, Style, Variant};
#[cfg(feature = "bundled-font")]
pub use widget::{bundled_font, register};
pub use widget::{MathBeforeInput, MathStats, MathWidget, clipboard, edit, edit_mathml, edit_state, move_caret, register_with_font, set_before_input, stats, with_editor};
