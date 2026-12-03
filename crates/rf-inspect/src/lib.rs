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
//! - The profiler stream: `Profiler.enable` sends the app's trace records
//!   (rf-trace) to a connection as `Profiler.data` events, with a rate and
//!   a ring with a byte limit on the app's side. `rf_trace::Collector::remote`
//!   reads them.
//! - [`pair`] and [`Remote`]: an app on another device (a phone). See below.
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
//! no thread and no file. In a release build it is off whatever the
//! environment says, unless the app turns it on in code (rf-app:
//! `rf_app::tools::Tools::release_protocol`): a shipped app must not become a remote
//! control because of an environment variable.
//!
//! What protects the socket (docs/security.md has the threat model):
//!
//! - It never listens on a network address: a Unix socket in the user's
//!   folder, or 127.0.0.1. Peers that are not local are refused, and an
//!   endpoint file that names another host is ignored.
//! - The folder must be the user's own, closed to others and no link, and
//!   the endpoint file with the token is made new, for the user only.
//! - The first line of a connection must be `Inspector.attach` with the
//!   token (compared in constant time). Anything else gets one error and
//!   the connection ends; so does a client that waits 5 seconds, sends a
//!   first line over 4 KiB or any line over 8 MiB. At most 16 connections.
//! - Whoever has the token can read the UI and click and type in it. That
//!   is what the protocol is for: do not turn it on where others on the
//!   same account are not trusted.
//!
//! # An app on another device
//!
//! The one way in from another computer is the **remote listener**
//! ([`ServerOptions::remote`]): TCP on one address of the device, its own
//! 127.0.0.1 for a port forwarded over USB ([`Remote::usb`]) or one
//! address of the local network. It is compiled only in debug builds and
//! with the feature `remote` ([`REMOTE_BUILT`]); a release build without
//! the feature has no such code. A client attaches there with a proof of
//! the pairing code the app shows ([`Server::pairing`], [`pair`],
//! [`Client::connect_remote`], [`Client::connect_device`]), never with
//! the token of the endpoint file. The traffic is not encrypted: the
//! module text of [`pair`] says what that means. Guide:
//! docs/guide/inspecting.md, "Remote devices".
//!
//! Or the other way round, which suits Wi-Fi: the desktop tool listens
//! ([`AppListener`], `rf-inspect-ui --listen`) and prints a key, and the
//! app dials it ([`ServerOptions::connect`], `RF_INSPECT=connect` with
//! `RF_INSPECT_HOST` and `RF_INSPECT_KEY`). Both sides prove the key with
//! the same exchange as the pairing code; the key is never sent. The app
//! has no listening port then, and it dials again when the connection
//! ends. The same build rule holds ([`REMOTE_BUILT`]).

mod client;
mod endpoint;
mod listen;
pub mod eval;
pub mod frames;
pub mod pair;

#[cfg(feature = "agent")]
mod agent;
#[cfg(feature = "agent")]
mod anim;
#[cfg(feature = "agent")]
pub mod logs;
#[cfg(feature = "agent")]
mod edit;
#[cfg(feature = "agent")]
mod lang;
#[cfg(feature = "agent")]
mod memory;
#[cfg(feature = "agent")]
mod parts;
#[cfg(feature = "agent")]
mod server;
#[cfg(feature = "agent")]
mod signals;

pub use client::{Auth, Client};
pub use endpoint::{Address, Endpoint, Stream, dir, list};
pub use listen::{AppListener, Arrival};
pub use eval::Eval;
pub use frames::FrameBuffer;
pub use rf_util::Json;
/// Memory usage, snapshots and diffs as plain data (the `Memory` domain's answers).
pub use rf_util::mem;
pub use rf_util::json::{base64, base64_decode};

#[cfg(feature = "agent")]
pub use agent::{Agent, EVENTS, Error, METHODS, Outcome, PROTOCOL_VERSION, Versions, Wait, WaitState};
#[cfg(feature = "agent")]
pub use server::{Connect, Dialing, Pairing, REMOTE_BUILT, Remote, Server, ServerOptions};
