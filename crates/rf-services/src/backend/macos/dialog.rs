//! `NSOpenPanel` and `NSSavePanel`. Runs on the main thread.
//!
//! Filters: a panel has no list of named filters, so all extensions of all
//! filters are allowed together (`setAllowedFileTypes:`; a `*` pattern
//! allows everything). MIME type patterns are skipped.

use super::objc::*;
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
            DialogKind::Save => msg(class(c"NSSavePanel"), c"savePanel"),
            _ => msg(class(c"NSOpenPanel"), c"openPanel"),
        };
        if panel.is_null() {
            handle.failed(id, "no file panel");
            return;
        }
        // kept until the completion block runs
        let _: Id = msg(panel, c"retain");
        if !d.title.is_empty() {
            let t = nsstring(&d.title);
            msg1::<Id, ()>(panel, c"setTitle:", t);
            // recent macOS shows the message, not the title
            msg1::<Id, ()>(panel, c"setMessage:", t);
        }
        if !d.accept_label.is_empty() {
            msg1::<Id, ()>(panel, c"setPrompt:", nsstring(&d.accept_label));
        }
        if let Some(folder) = &d.folder {
            msg1::<Id, ()>(panel, c"setDirectoryURL:", file_nsurl(folder));
        }
        if kind != DialogKind::Folder
            && let Some(exts) = extensions(d)
        {
            let items: Vec<Id> = exts.iter().map(|e| nsstring(e)).collect();
            msg1::<Id, ()>(panel, c"setAllowedFileTypes:", nsarray(&items));
        }
        match kind {
            DialogKind::Open => {
                msg1::<bool, ()>(panel, c"setCanChooseFiles:", true);
                msg1::<bool, ()>(panel, c"setCanChooseDirectories:", false);
                msg1::<bool, ()>(panel, c"setAllowsMultipleSelection:", d.multiple);
            }
            DialogKind::Folder => {
                msg1::<bool, ()>(panel, c"setCanChooseFiles:", false);
                msg1::<bool, ()>(panel, c"setCanChooseDirectories:", true);
                msg1::<bool, ()>(panel, c"setCanCreateDirectories:", true);
            }
            DialogKind::Save => {
                msg1::<bool, ()>(panel, c"setCanCreateDirectories:", true);
                if !d.name.is_empty() {
                    msg1::<Id, ()>(panel, c"setNameFieldStringValue:", nsstring(&d.name));
                }
            }
        }
        let p = panel as usize;
        let done = block1(move |response: isize| {
            let panel = p as Id;
            // NSModalResponseOK
            let paths = if response == 1 {
                if kind == DialogKind::Save { url_path(msg(panel, c"URL")).into_iter().collect() } else { array_items(msg(panel, c"URLs")).into_iter().filter_map(url_path).collect() }
            } else {
                Vec::new()
            };
            msg::<()>(panel, c"release");
            handle.send(Event::Files { request: id, paths });
        });
        match d.parent {
            ParentWindow::AppKit(w) if w != 0 => msg2::<Id, Id, ()>(panel, c"beginSheetModalForWindow:completionHandler:", w as Id, done.as_ptr()),
            _ => msg1::<Id, ()>(panel, c"beginWithCompletionHandler:", done.as_ptr()),
        }
    }
}
