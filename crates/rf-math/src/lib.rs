//! Math typesetting for renderfi.

pub mod alphabet;
pub mod layout;
pub mod mathml;
pub mod opdict;
pub mod speech;
pub mod symbols;
pub mod tex;
pub mod tree;

pub use layout::{Item, Layout, Metrics, layout};
pub use speech::speak;
pub use tex::ParseError;
pub use tree::{Len, Node, Op, Style, Variant};
mod widget;

#[cfg(feature = "bundled-font")]
pub use widget::{bundled_font, register};
pub use widget::{COPY, MathStats, MathWidget, copy_selection, register_with_font, stats};
