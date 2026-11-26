//! rf-dbus: a small D-Bus client with no dependencies.
//!
//! - [`wire`]: values and their byte layout (marshalling), little endian
//!   out, both byte orders in.
//! - [`Message`]: method calls, replies, errors and signals.
//! - [`Connection`]: a unix socket to a bus, SASL EXTERNAL authentication,
//!   `Hello`, blocking calls with a timeout, match rules. Split it into a
//!   [`Sender`] and a [`Receiver`] to read on its own thread.
//! - [`Object`] and [`dispatch`]: exported objects, answered by path and
//!   interface, with the standard `Properties`, `Introspectable` and `Peer`
//!   interfaces and introspection XML made from [`Interface`] descriptions.
//!
//! Only unix sockets are supported (that is what session buses and the
//! accessibility bus use). No unix file descriptors are passed.
//!
//! ```no_run
//! use rf_dbus::{Connection, Message, Value};
//! use std::time::Duration;
//! let mut bus = Connection::session().unwrap();
//! let m = Message::call(Some("org.a11y.Bus"), "/org/a11y/bus", "org.a11y.Bus", "GetAddress");
//! let reply = bus.call(m, Duration::from_secs(1)).unwrap();
//! println!("{:?}", reply.args().unwrap());
//! ```

#![cfg(unix)]

mod connection;
mod message;
mod object;
mod private_bus;
pub mod wire;

pub use connection::{BUS_NAME, BUS_PATH, Connection, Receiver, Sender, SocketAddr, parse_address, session_address};
pub use message::{Kind, Message, NO_REPLY_EXPECTED};
pub use object::{Call, Fault, INTROSPECTABLE, Interface, Method, Object, PEER, PROPERTIES, Property, Signal, dispatch, introspect};
pub use private_bus::PrivateBus;
pub use wire::Value;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// Bytes that do not follow the protocol.
    Protocol(String),
    /// An error reply from the other side.
    Remote { name: String, message: String },
    /// No reply in time.
    Timeout,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "D-Bus I/O: {e}"),
            Error::Protocol(s) => write!(f, "D-Bus protocol: {s}"),
            Error::Remote { name, message } => write!(f, "{name}: {message}"),
            Error::Timeout => f.write_str("D-Bus: no reply in time"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error::Io(e)
    }
}
