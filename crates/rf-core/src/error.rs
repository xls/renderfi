use crate::tree::NodeId;
use std::fmt;

/// Errors of the core API. The C API maps each to an `RfResult`.
///
/// Each error names the thing that was wrong, so that its text alone is
/// enough to fix the call: `type 'slider' has no property 'valeu'; did
/// you mean 'value'?`. The names are only made on the failure path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// An argument is not valid. The text says which one and why.
    InvalidArgument(&'static str),
    /// `node` is not a live node (null, destroyed, or of another context).
    InvalidHandle { node: NodeId },
    WrongThread,
    /// No type has this name. `nearest` is the closest registered name.
    UnknownType { name: Box<str>, nearest: Option<Box<str>> },
    /// Type `ty` has no property `name`. `nearest` is the closest
    /// property the type does have.
    UnknownProperty { ty: Box<str>, name: Box<str>, nearest: Option<Box<str>> },
    /// The value does not fit the property (`property` is empty when the
    /// value was converted on its own).
    TypeMismatch { property: Box<str>, expected: &'static str, got: &'static str },
    ReadOnly { property: Box<str> },
    /// `node` cannot go under `parent`: `parent` is `node` or is inside it.
    Cycle { node: NodeId, parent: NodeId },
}

impl Error {
    /// An invalid handle error with no node to name: a part that a
    /// widget expects is not there.
    pub const NO_NODE: Error = Error::InvalidHandle { node: NodeId::NULL };

    /// An unknown type `name`, with the closest of `known` as the hint.
    #[cold]
    pub fn unknown_type<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Error {
        Error::UnknownType { name: name.into(), nearest: rf_util::suggest::nearest(name, known).map(Into::into) }
    }

    /// An unknown property `name` of type `ty`, with the closest of
    /// `known` as the hint.
    #[cold]
    pub fn unknown_property<'a>(ty: &str, name: &str, known: impl IntoIterator<Item = &'a str>) -> Error {
        Error::UnknownProperty { ty: ty.into(), name: name.into(), nearest: rf_util::suggest::nearest(name, known).map(Into::into) }
    }

    /// A value of kind `got` where `expected` is needed, with no property
    /// named yet (see [`Error::for_property`]).
    pub fn mismatch(expected: &'static str, got: &'static str) -> Error {
        Error::TypeMismatch { property: "".into(), expected, got }
    }

    /// The same error, with the property name filled in if it was empty.
    #[cold]
    pub fn for_property(self, name: &str) -> Error {
        match self {
            Error::TypeMismatch { property, expected, got } if property.is_empty() => Error::TypeMismatch { property: name.into(), expected, got },
            e => e,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let hint = |f: &mut fmt::Formatter, nearest: &Option<Box<str>>| match nearest {
            Some(n) => write!(f, "; did you mean '{n}'?"),
            None => Ok(()),
        };
        match self {
            Error::InvalidArgument(m) => write!(f, "invalid argument: {m}"),
            Error::InvalidHandle { node } if node.0 == 0 => write!(f, "invalid handle: the node is null or does not exist"),
            Error::InvalidHandle { node } => write!(f, "invalid handle: node {} does not exist (it was destroyed, or it is from another context)", node.0),
            Error::WrongThread => write!(f, "called from a thread that does not own the context; call it on the thread that made the context, or use a transaction"),
            Error::UnknownType { name, nearest } => {
                write!(f, "unknown type '{name}'")?;
                hint(f, nearest)
            }
            Error::UnknownProperty { ty, name, nearest } => {
                if ty.is_empty() {
                    write!(f, "unknown property '{name}'")?;
                } else {
                    write!(f, "type '{ty}' has no property '{name}'")?;
                }
                hint(f, nearest)
            }
            Error::TypeMismatch { property, expected, got } if property.is_empty() => write!(f, "expected a {expected} value, got {got}"),
            Error::TypeMismatch { property, expected, got } => write!(f, "property '{property}' takes a {expected} value, got {got}"),
            Error::ReadOnly { property } => write!(f, "property '{property}' is read-only: the library sets it, the app can only read it"),
            Error::Cycle { node, parent } => write!(f, "node {} cannot go under node {}: that would make it its own ancestor", node.0, parent.0),
        }
    }
}

impl std::error::Error for Error {}
