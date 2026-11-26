use std::fmt;

/// Errors of the core API. The C API maps each to an `RfResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidArgument(&'static str),
    InvalidHandle,
    WrongThread,
    UnknownType,
    UnknownProperty,
    TypeMismatch { expected: &'static str, got: &'static str },
    ReadOnly,
    Cycle,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::InvalidArgument(m) => write!(f, "invalid argument: {m}"),
            Error::InvalidHandle => write!(f, "invalid or destroyed handle"),
            Error::WrongThread => write!(f, "called from a thread that does not own the context"),
            Error::UnknownType => write!(f, "unknown type"),
            Error::UnknownProperty => write!(f, "the node's type has no such property"),
            Error::TypeMismatch { expected, got } => write!(f, "expected a {expected} value, got {got}"),
            Error::ReadOnly => write!(f, "the property is read-only"),
            Error::Cycle => write!(f, "the operation would make a node its own ancestor"),
        }
    }
}

impl std::error::Error for Error {}
