//! rf-inspect: the inspection and automation protocol of renderfi apps.
//!
//! One protocol for every tool that looks into a running app or drives
//! it: the inspector, the command-line tool `rf-inspect`, test drivers in
//! other languages, AI agents. It is JSON, one message per line, over a
//! local socket.
//!
//! ```text
//! -> {"id":1,"method":"Inspector.attach","params":{"token":"..."}}
//! <- {"id":1,"result":{"app":"modeler","mode":"debug",...}}
//! -> {"id":2,"method":"DOM.querySelector","params":{"selector":"#save"}}
//! <- {"id":2,"result":{"nodeId":4294967338}}
//! <- {"method":"DOM.documentUpdated","params":{}}          (an event)
//! ```
//!
//! The names and shapes follow the Chrome DevTools Protocol where they
//! fit (`DOM.getDocument`, `CSS.getMatchedStylesForNode`,
//! `Input.dispatchMouseEvent`, `Page.captureScreenshot`), because people
//! and AI models know them. It is **not** CDP: there is no JavaScript, the
//! nodes are renderfi nodes, and the `Renderfi` domain has what CDP has
//! not (reflection, a text snapshot, find and click by role and name).
//! [`METHODS`] lists everything.
//!
//! # Parts
//!
//! - [`Agent`]: answers the methods on a `Ui`. In the same process the
//!   inspector calls it directly ([`Agent::call`]).
//! - [`Server`]: the socket. Threads only move text; every request is
//!   answered on the UI thread in [`Server::serve`], between frames.
//! - [`Client`], [`Endpoint`], [`list`]: for tools. They need no UI code:
//!   build the crate without its default features.
//!
//! # Finding an app, and who may connect
//!
//! An app that serves the protocol writes `<pid>.json` into the
//! inspection folder ([`dir`]): its address and a random token. The
//! address is a Unix socket in that folder (only the user can open the
//! folder), or TCP on 127.0.0.1 (Windows, or [`ServerOptions::tcp`]). A
//! client must send the token first (`Inspector.attach`); anything else
//! closes the connection. The server is **off** unless the app runs in
//! debug or editor mode or `RF_INSPECT` is set: then there is no socket,
//! no thread and no file.

mod client;
mod endpoint;

#[cfg(feature = "agent")]
mod agent;
#[cfg(feature = "agent")]
mod edit;
#[cfg(feature = "agent")]
mod server;

pub use client::Client;
pub use endpoint::{Address, Endpoint, Stream, dir, list};
pub use rf_util::Json;
pub use rf_util::json::{base64, base64_decode};

#[cfg(feature = "agent")]
pub use agent::{Agent, EVENTS, Error, METHODS, Outcome, PROTOCOL_VERSION, Versions, Wait, WaitState};
#[cfg(feature = "agent")]
pub use server::{Server, ServerOptions};
