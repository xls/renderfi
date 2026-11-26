//! `NSOpenPanel` and `NSSavePanel`. Runs on the main thread.
//!
//! Filters: a panel has no list of named filters, so all extensions of all
//! filters are allowed together (`setAllowedFileTypes:`; a `*` pattern
//! allows everything). MIME type patterns are skipped.

use super::ns;
use rf_objc::{Id, array_items, block1, class, file_nsurl, msg, ns_array, url_path};
use crate::backend::DialogKind;
use crate::{Event, FileDialog, Handle, ParentWindow, RequestId};

/// The extensions of the filters, or None when any file may be chosen.
fn extensions(d: &FileDialog) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for p in d.filters.iter().flat_map(|f| &f.patterns) {
        if p == "*" || p == "*.*" {
            return None;
        }
        if let Some(e) = p.strip_prefix("*.").filter(|e| !e.contains(['*', '?', '/'])) {
            out.push(e.to_string());
        }
    }
    (!out.is_empty()).then_some(out)
}

pub(super) fn show(id: RequestId, kind: DialogKind, d: &FileDialog, handle: Handle) {
    // SAFETY: documented NSSavePanel / NSOpenPanel methods on the main thread.
    unsafe {
        let panel: Id = match kind {
            DialogKind::Save => msg![_; class!("NSSavePanel"), "savePanel"],
            _ => msg![_; class!("NSOpenPanel"), "openPanel"],
        };
        if panel.is_null() {
            handle.failed(id, "no file panel");
            return;
        }
        // kept until the completion block runs
        let _: Id = msg![_; panel, "retain"];
        if !d.title.is_empty() {
            let t = ns(&d.title);
            msg![(): panel, "setTitle:", t => Id];
            // recent macOS shows the message, not the title
            msg![(): panel, "setMessage:", t => Id];
        }
        if !d.accept_label.is_empty() {
            msg![(): panel, "setPrompt:", ns(&d.accept_label) => Id];
        }
        if let Some(folder) = &d.folder {
            msg![(): panel, "setDirectoryURL:", file_nsurl(folder) => Id];
        }
        if kind != DialogKind::Folder
            && let Some(exts) = extensions(d)
        {
            let items: Vec<Id> = exts.iter().map(|e| ns(e)).collect();
            msg![(): panel, "setAllowedFileTypes:", ns_array(&items) => Id];
        }
        match kind {
            DialogKind::Open => {
                msg![(): panel, "setCanChooseFiles:", true => bool];
                msg![(): panel, "setCanChooseDirectories:", false => bool];
                msg![(): panel, "setAllowsMultipleSelection:", d.multiple => bool];
            }
            DialogKind::Folder => {
                msg![(): panel, "setCanChooseFiles:", false => bool];
                msg![(): panel, "setCanChooseDirectories:", true => bool];
                msg![(): panel, "setCanCreateDirectories:", true => bool];
            }
            DialogKind::Save => {
                msg![(): panel, "setCanCreateDirectories:", true => bool];
                if !d.name.is_empty() {
                    msg![(): panel, "setNameFieldStringValue:", ns(&d.name) => Id];
                }
            }
        }
        let p = panel as usize;
        let done = block1(move |response: isize| {
            let panel = p as Id;
            // NSModalResponseOK
            let paths = if response == 1 {
                if kind == DialogKind::Save { url_path(msg![_; panel, "URL"]).into_iter().collect() } else { array_items(msg![_; panel, "URLs"]).into_iter().filter_map(|u| url_path(u)).collect() }
            } else {
                Vec::new()
            };
            msg![(): panel, "release"];
            handle.send(Event::Files { request: id, paths });
        });
        match d.parent {
            ParentWindow::AppKit(w) if w != 0 => msg![(): panel, "beginSheetModalForWindow:completionHandler:", w as Id => Id, done.as_ptr() => Id],
            _ => msg![(): panel, "beginWithCompletionHandler:", done.as_ptr() => Id],
        }
    }
}
