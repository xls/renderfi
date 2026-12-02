//! iOS: `UIDocumentPickerViewController` (iOS 14) for files and folders,
//! the Documents folder for saving, `UIApplication` for opening URLs.
//! Runs on the main thread.
//!
//! - Open: the picker copies the chosen files into the app's own space
//!   (`asCopy`), so the paths can be read at once and stay readable.
//!   Filters: the extensions of all filters together (`UTType` of each
//!   extension); `*` allows every file.
//! - Folder: the picker gives a folder of the Files app with
//!   security-scoped access, which is started here and kept while the app
//!   runs.
//! - Save: iOS has no save panel. The answer is a path in the app's
//!   Documents folder (the file name asked for, else "Untitled"); the app
//!   writes the file there. With `UIFileSharingEnabled` and
//!   `LSSupportsOpeningDocumentsInPlace` in the Info.plist (the build script
//!   sets both) the Files app shows the folder under the app's name. A
//!   file that exists gets " 2", " 3", ... before its extension.

use super::{ns, save_path};
use rf_objc::{Bool, ClassBuilder, Id, NIL, Sel, array_items, block1, class, imp, msg, ns_array, sel, url_path};
use crate::backend::DialogKind;
use crate::{Event, FileDialog, Handle, RequestId};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

/// What a picker answers to: kept in the delegate until the user is done.
struct Pending {
    id: RequestId,
    kind: DialogKind,
    handle: Handle,
}

const PENDING: &std::ffi::CStr = c"rf_pending";

pub(super) fn show(id: RequestId, kind: DialogKind, d: &FileDialog, handle: Handle) {
    if kind == DialogKind::Save {
        let path = save_path(&documents(), &d.name);
        handle.send(Event::Files { request: id, paths: vec![path] });
        return;
    }
    // SAFETY: documented UIKit and UniformTypeIdentifiers calls on the
    // main thread; the picker and the delegate live until the user is done
    // (the delegate is retained here and released in its callback).
    unsafe {
        let Some(top) = top_controller() else {
            handle.failed(id, "no window to show the file picker on");
            return;
        };
        let types = content_types(kind, d);
        let picker: Id = msg![_; class!("UIDocumentPickerViewController"), "alloc"];
        // files come as copies the app may read; a folder as itself
        let as_copy = kind == DialogKind::Open;
        let picker: Id = msg![Id: picker, "initForOpeningContentTypes:asCopy:", ns_array(&types) => Id, as_copy => bool];
        if picker.is_null() {
            handle.failed(id, "no file picker");
            return;
        }
        if kind == DialogKind::Open {
            msg![(): picker, "setAllowsMultipleSelection:", d.multiple => bool];
        }
        let delegate: Id = msg![_; delegate_class(), "new"];
        rf_objc::set_ivar(delegate, PENDING, Box::into_raw(Box::new(Pending { id, kind, handle })) as *mut c_void);
        msg![(): picker, "setDelegate:", delegate => Id];
        msg![(): top, "presentViewController:animated:completion:", picker => Id, true => bool, NIL => Id];
        msg![(): picker, "release"];
    }
}

/// Opens `url` in the app the system picks.
pub(super) fn open(id: RequestId, url: &str, handle: Handle) {
    // SAFETY: documented NSURL and UIApplication methods on the main thread.
    unsafe {
        let u: Id = msg![_; class!("NSURL"), "URLWithString:", ns(url)];
        if u.is_null() {
            handle.failed(id, format!("cannot open {url}"));
            return;
        }
        let url = url.to_string();
        let done = block1(move |ok: Bool| {
            if ok.get() {
                handle.send(Event::Opened { request: id });
            } else {
                handle.failed(id, format!("cannot open {url}"));
            }
        });
        let app: Id = msg![_; class!("UIApplication"), "sharedApplication"];
        let options: Id = msg![_; class!("NSDictionary"), "dictionary"];
        msg![(): app, "openURL:options:completionHandler:", u => Id, options => Id, done.as_ptr() => Id];
    }
}

/// The content types the picker allows.
unsafe fn content_types(kind: DialogKind, d: &FileDialog) -> Vec<Id> {
    // SAFETY: class methods of UTType.
    unsafe {
        let by_id = |id: &str| -> Id { msg![_; class!("UTType"), "typeWithIdentifier:", ns(id)] };
        if kind == DialogKind::Folder {
            return vec![by_id("public.folder")];
        }
        let mut types = Vec::new();
        for p in d.filters.iter().flat_map(|f| &f.patterns) {
            if p == "*" || p == "*.*" {
                return vec![by_id("public.item")];
            }
            if let Some(e) = p.strip_prefix("*.").filter(|e| !e.contains(['*', '?', '/'])) {
                let t: Id = msg![_; class!("UTType"), "typeWithFilenameExtension:", ns(e)];
                if !t.is_null() {
                    types.push(t);
                }
            }
        }
        if types.is_empty() {
            types.push(by_id("public.item"));
        }
        types
    }
}

/// The view controller on top of the app's window: the picker shows over it.
unsafe fn top_controller() -> Option<Id> {
    // SAFETY: documented UIApplication, UIWindowScene and UIViewController
    // getters on the main thread.
    unsafe {
        let app: Id = msg![_; class!("UIApplication"), "sharedApplication"];
        let scenes = array_items(msg![_; msg![Id; app, "connectedScenes"], "allObjects"]);
        for scene in scenes {
            if !rf_objc::responds_to(scene, sel!("windows")) {
                continue;
            }
            for window in array_items(msg![_; scene, "windows"]) {
                let mut top: Id = msg![_; window, "rootViewController"];
                while !top.is_null() {
                    let above: Id = msg![_; top, "presentedViewController"];
                    if above.is_null() {
                        return Some(top);
                    }
                    top = above;
                }
            }
        }
        None
    }
}

/// The app's Documents folder (made when missing).
fn documents() -> PathBuf {
    let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Documents");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `RfDocumentPickerDelegate`: the answer of a picker.
fn delegate_class() -> rf_objc::Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        // SAFETY: NSObject is a class; each method has the C signature of
        // its selector (UIDocumentPickerDelegate).
        unsafe {
            let mut b = ClassBuilder::new(c"RfDocumentPickerDelegate", class!("NSObject")).expect("the class is made once");
            b.add_pointer_ivar(PENDING);
            b.add_protocol(c"UIDocumentPickerDelegate");
            use rf_objc::encoding::{ID, VOID};
            b.add_method(sel!("documentPicker:didPickDocumentsAtURLs:"), imp!(picked: extern "C" fn(Id, Sel, Id, Id)), &[VOID, ID, ID]);
            b.add_method(sel!("documentPickerWasCancelled:"), imp!(cancelled: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
            b.register() as usize
        }
    }) as rf_objc::Class
}

/// Takes the request back from the delegate (once) and lets the delegate go.
unsafe fn take(this: Id) -> Option<Box<Pending>> {
    // SAFETY: our delegate; the ivar holds null or the box made in `show`.
    unsafe {
        let p = rf_objc::get_ivar(this, PENDING) as *mut Pending;
        rf_objc::set_ivar(this, PENDING, std::ptr::null_mut());
        if p.is_null() {
            return None;
        }
        msg![(): this, "autorelease"];
        Some(Box::from_raw(p))
    }
}

extern "C" fn picked(this: Id, _cmd: Sel, _picker: Id, urls: Id) {
    // SAFETY: UIKit calls with our delegate and an NSArray of NSURLs.
    unsafe {
        let Some(p) = take(this) else { return };
        let paths = array_items(urls)
            .into_iter()
            .filter_map(|u| {
                if p.kind == DialogKind::Folder {
                    // a folder of the Files app: readable while the app runs
                    let _: Bool = msg![_; u, "startAccessingSecurityScopedResource"];
                }
                url_path(u)
            })
            .collect();
        p.handle.send(Event::Files { request: p.id, paths });
    }
}

extern "C" fn cancelled(this: Id, _cmd: Sel, _picker: Id) {
    // SAFETY: UIKit calls with our delegate.
    if let Some(p) = unsafe { take(this) } {
        p.handle.send(Event::Files { request: p.id, paths: Vec::new() });
    }
}

