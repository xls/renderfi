//! The web: the browser's file picker, downloads and new tabs.
//!
//! A page cannot read or write paths, so the services work with what a
//! browser has:
//!
//! - **Open**: an `<input type="file">` (its `accept` from the filters).
//!   The chosen files come as `blob:` URLs with the file's name after the
//!   `#` (as files dropped on the page do): `blob:https://host/id#scene.glb`.
//!   The app loads them with `fetch` (`HttpAssets` as the UI's URL source).
//!   A cancelled picker gives no paths. A browser shows the picker only
//!   while a user's input event runs ("user activation"): call
//!   [`crate::Services::open_files`] from the handling of a click or a
//!   key (the web loop handles each page event at once), not from a timer
//!   or after a `fetch`.
//! - **Save**: there is no save dialog. The answer comes at once, with the
//!   suggested name as the path; [`crate::write_file`] then gives the bytes
//!   to the browser as a download with that name.
//! - **Choose a folder**, **notifications**: not on the web (`Failed`).
//! - **Open a URL**: a new tab (`window.open`).
//!
//! The page's side is the loader `web/renderfi.js`: the imports
//! `env.rf_services_open`, `env.rf_services_download`,
//! `env.rf_services_open_url`, and the export `rf_services_files` for the
//! picker's answer. The answer's memory comes from the export `rf_web_alloc`
//! of rf-platform.

use super::{Backend, DialogKind};
use crate::{Event, FileDialog, Handle, Notification, RequestId};
use std::cell::RefCell;
use std::path::PathBuf;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    /// Show the file picker; `rf_services_files(id, ...)` follows.
    fn rf_services_open(id: u32, accept: *const u8, len: usize, multiple: u32);
    /// Give `data` to the browser as a download named `name`.
    fn rf_services_download(name: *const u8, name_len: usize, data: *const u8, len: usize);
    /// Open `url` in a new tab.
    fn rf_services_open_url(url: *const u8, len: usize);
}

thread_local! {
    /// Who gets the picker's answers: the backend made last.
    static HANDLE: RefCell<Option<Handle>> = const { RefCell::new(None) };
}

pub(crate) struct Web(Handle);

impl Web {
    pub(crate) fn new(handle: Handle) -> Web {
        HANDLE.with(|h| *h.borrow_mut() = Some(handle.clone()));
        Web(handle)
    }
}

/// The `accept` attribute of the picker: `.png,.jpg,image/png` from the
/// patterns of the filters (`*` and patterns with other wild cards are left
/// out; no pattern left: every file).
fn accept(d: &FileDialog) -> String {
    let mut parts: Vec<String> = Vec::new();
    for p in d.filters.iter().flat_map(|f| &f.patterns) {
        let part = if p.contains('/') {
            p.clone()
        } else if let Some(ext) = p.strip_prefix("*.").filter(|e| !e.contains(['*', '?'])) {
            format!(".{ext}")
        } else {
            // "*" (all files) makes the filter useless
            return String::new();
        };
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    parts.join(",")
}

impl Backend for Web {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        match kind {
            DialogKind::Open => {
                let accept = accept(d);
                unsafe { rf_services_open(id.0 as u32, accept.as_ptr(), accept.len(), d.multiple as u32) }
            }
            // no save dialog: the suggested name; write_file downloads
            DialogKind::Save => {
                let name = if d.name.is_empty() { "download".to_string() } else { d.name.clone() };
                self.0.send(Event::Files { request: id, paths: vec![PathBuf::from(name)] });
            }
            DialogKind::Folder => self.0.failed(id, "a page cannot choose a folder"),
        }
    }
    fn notify(&mut self, id: RequestId, _: &Notification) {
        self.0.failed(id, "notifications are not supported on the web");
    }
    fn close_notification(&mut self, _: RequestId) {}
    fn open(&mut self, id: RequestId, url: &str) {
        unsafe { rf_services_open_url(url.as_ptr(), url.len()) }
        self.0.send(Event::Opened { request: id });
    }
}

/// Give `bytes` to the browser as a download named after the file name of
/// `name`.
pub(crate) fn download(name: &str, bytes: &[u8]) {
    unsafe { rf_services_download(name.as_ptr(), name.len(), bytes.as_ptr(), bytes.len()) }
}

/// The picker's answer: the chosen files, one `blob:` URL per line (none:
/// cancelled).
///
/// # Safety
/// `data` is `len` bytes from `rf_web_alloc(len)` (or null); they are freed here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rf_services_files(id: u32, data: *mut u8, len: usize) {
    let text = if data.is_null() { String::new() } else { String::from_utf8_lossy(&unsafe { Vec::from_raw_parts(data, len, len.max(1)) }).into_owned() };
    let paths = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    if let Some(handle) = HANDLE.with(|h| h.borrow().clone()) {
        handle.send(Event::Files { request: RequestId(id as u64), paths });
    }
}
