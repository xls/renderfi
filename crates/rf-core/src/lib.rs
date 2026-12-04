//! rf-core: the retained node tree, runtime reflection and the threading model.
//!
//! Zero external dependencies. See docs/DESIGN.md for the architecture.

pub mod anchoring;
pub mod atom;
pub mod border_image;
pub mod builtin;
pub mod clip_path;
pub mod color;
pub mod context;
pub mod deco;
pub mod effects;
pub mod error;
pub mod intern;
pub mod math;
pub mod offset;
pub mod style;
pub mod svg_paint;
pub mod transform3d;
pub mod tree;
pub mod types;
pub mod value;

pub use atom::Atom;
pub use builtin::atoms;
pub use context::{Context, IntoAtom, Op, OpError, Remote, Transaction};
pub use error::Error;
pub use rf_util::Mode;
pub use tree::{Node, NodeId};
pub use types::{EventDesc, EventInfo, Kind, PropDesc, PropertyInfo, Registry, TypeDesc, TypeId, TypeInfo, flags};
pub use math::{CssEnv, FontUnits, KeyboardSlide, LenEnv};
pub use value::{Color, Length, LengthUnit, Value};

#[cfg(test)]
mod tests;
