//! A sample SSH client on renderfi's terminal widget (README.md).
//!
//! - [`bridge`]: the terminal widget joined to a session through two
//!   queues; no SSH in it, so it is tested with a fake channel;
//! - [`net`]: the SSH session on russh, on its own thread;
//! - [`ui`]: the page: a connect form, the terminal, the host key question.

pub mod bridge;
pub mod net;
pub mod ui;
