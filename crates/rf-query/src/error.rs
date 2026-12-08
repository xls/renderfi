//! The error of a query or a mutation.

use rf_util::Json;
use std::fmt;

/// Why a query or a mutation failed: the `error` of React Query.
///
/// `message` is the text (`error.message`), `status` the HTTP status when
/// the server answered (0 when not), `data` the body of the answer or
/// whatever the fetcher wants to keep (axios' `error.response.data`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryError {
    pub message: String,
    pub status: u16,
    pub data: Json,
}

impl QueryError {
    pub fn new(message: impl Into<String>) -> QueryError {
        QueryError { message: message.into(), status: 0, data: Json::Null }
    }

    /// An error of an HTTP answer.
    pub fn status(status: u16, message: impl Into<String>) -> QueryError {
        QueryError { message: message.into(), status, data: Json::Null }
    }

    /// The same error with this data.
    pub fn with_data(mut self, data: Json) -> QueryError {
        self.data = data;
        self
    }

    /// The error of a fetch that `cancel_queries` stopped.
    pub fn cancelled() -> QueryError {
        QueryError::new("cancelled")
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for QueryError {}

impl From<&str> for QueryError {
    fn from(s: &str) -> QueryError {
        QueryError::new(s)
    }
}

impl From<String> for QueryError {
    fn from(s: String) -> QueryError {
        QueryError::new(s)
    }
}

impl From<rf_net::Error> for QueryError {
    fn from(e: rf_net::Error) -> QueryError {
        let status = if let rf_net::Error::Status(s) = e { s } else { 0 };
        QueryError { message: e.to_string(), status, data: Json::Null }
    }
}
