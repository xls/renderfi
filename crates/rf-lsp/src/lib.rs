//! `rf-lsp`: a Language Server Protocol client for the renderfi code
//! editor (`rf_widgets::code`), and a language server for RFML markup and
//! CSS ([`serve`], the program `rfml-language-server`) that gives other
//! editors the completion the code editor has.
//!
//! ```no_run
//! # use renderfi::{Ui, NodeId};
//! # fn demo(ui: &mut Ui, editor: NodeId) {
//! use rf_lsp::{Config, Lsp};
//! let (config, _problems) = Config::load("my-app", Some(std::path::Path::new("/my/project")));
//! let mut lsp = Lsp::new(config);
//! lsp.add_folder(std::path::Path::new("/my/project"));
//! // when a file is in the editor:
//! lsp.open(ui, editor, std::path::Path::new("/my/project/src/main.rs"));
//! // with every editor event:
//! for event in rf_widgets::code::take_events(ui, editor) {
//!     lsp.handle(ui, editor, &event);
//! }
//! // after each frame, or when the wake callback ran:
//! lsp.update(ui);
//! # }
//! ```
//!
//! - **Processes:** each server is a child process (`std::process`)
//!   speaking JSON-RPC 2.0 with `Content-Length` frames on stdin and
//!   stdout. Worker threads write, read and parse; answers come to the UI
//!   thread through a channel, and a wake callback starts the event loop.
//!   Nothing blocks the UI thread.
//! - **Documents:** `didOpen`, `didChange` with incremental ranges from
//!   the editor's change events (batched: one message per update), `didSave`
//!   and `didClose`.
//! - **Features:** completion (with resolve and extra edits), hover,
//!   signature help, definition, declaration, type definition,
//!   references, diagnostics, semantic tokens (whole and delta), inlay
//!   hints, formatting, rename (prepare and apply), code actions, progress,
//!   messages, and `$/cancelRequest` for answers that are no longer
//!   wanted.
//! - **Positions:** UTF-8 when the server offers it (the editor's own
//!   columns), else UTF-16 through the editor's helpers.
//! - **Crashes:** a server that ends without being asked starts again
//!   after 0.5 s, 1 s, 2 s, ... (up to 30 s; it gives up after 6 crashes
//!   in a row) and gets its open files again.
//! - **Configuration:** [`Config`]: which server runs for which language,
//!   from a small file; the defaults run only when their program is found.
//!
//! The JSON value type is `rf_util::Json`.

mod client;
pub mod config;
pub mod framing;
pub mod protocol;
pub mod serve;
mod server;
mod transport;

pub use client::{Level, Lsp, LspEvent, ServerStatus};
pub use config::{Config, ServerConfig};
pub use protocol::{Encoding, Location};
pub use server::{Goto, State};
