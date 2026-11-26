//! `NSPasteboard`: the clipboard and the data of a drag. Both are
//! pasteboards, so copy, paste, drop and drag out share this file.
//!
//! Apps name formats by MIME type; macOS names them by pasteboard type
//! (a UTI such as `public.utf8-plain-text`). The known pairs are in
//! [`type_for`] and [`mime_for`]. Other MIME types are used as the
//! pasteboard type as they are, so two renderfi apps can exchange their
//! own formats.
//!
//! A file list (`text/uri-list`) is one pasteboard item per file on macOS,
//! read and written as `NSURL` objects.

use std::ffi::c_void;

use rf_objc::{Bool, Id, NSUInteger, Obj, class, msg, nsstring, string_from};

use super::ffi::*;
use crate::backend::clipboard::{self, Answer, Want};
use crate::{Event, MimeData, Selection, WindowId, mime, same_mime};

/// `NSBitmapImageFileTypePNG`.
const FILE_TYPE_PNG: NSUInteger = 4;

/// The system clipboard.
pub unsafe fn general() -> Id {
    // SAFETY: a class method; main thread.
    unsafe { msg![Id; class!("NSPasteboard"), "generalPasteboard"] }
}

/// An autoreleased `NSArray` of `items`.
pub unsafe fn ns_array(items: &[Id]) -> Id {
    // SAFETY: the array copies (and retains) `items.len()` live objects.
    unsafe { msg![Id; class!("NSArray"), "arrayWithObjects:count:", items.as_ptr(), items.len()] }
}

/// The items of an `NSArray`.
unsafe fn array_items(array: Id) -> Vec<Id> {
    // SAFETY: a live NSArray or nil (count 0).
    unsafe { (0..msg![NSUInteger; array, "count"]).map(|i| msg![Id; array, "objectAtIndex:", i]).collect() }
}

/// The pasteboard type (an `NSString`) for a MIME type.
unsafe fn type_for(mime_type: &str) -> Obj {
    // SAFETY: the constants are live NSStrings of AppKit.
    unsafe {
        let known = if same_mime(mime_type, mime::TEXT) {
            NSPasteboardTypeString
        } else if same_mime(mime_type, mime::HTML) {
            NSPasteboardTypeHTML
        } else if same_mime(mime_type, mime::PNG) {
            NSPasteboardTypePNG
        } else if same_mime(mime_type, mime::URI_LIST) {
            NSPasteboardTypeFileURL
        } else {
            return nsstring(mime_type);
        };
        Obj::retained(known).expect("AppKit's pasteboard type names exist")
    }
}

/// The MIME type for a pasteboard type. `None` for types we do not read.
fn mime_for(pasteboard_type: &str) -> Option<&str> {
    Some(match pasteboard_type {
        "public.utf8-plain-text" => mime::TEXT,
        "public.html" => mime::HTML,
        // Most Mac apps copy images as TIFF; we hand them out as PNG.
        "public.png" | "public.tiff" => mime::PNG,
        "public.file-url" | "public.url" => mime::URI_LIST,
        // A MIME type written by a renderfi app.
        other if other.contains('/') => other,
        _ => return None,
    })
}

/// The MIME types a pasteboard offers, each once.
pub unsafe fn offers(pasteboard: Id) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // SAFETY: a live pasteboard; `types` is an NSArray of NSStrings.
    for t in unsafe { array_items(msg![Id; pasteboard, "types"]) } {
        let name = unsafe { string_from(t) };
        if let Some(m) = mime_for(&name)
            && !out.iter().any(|o| same_mime(o, m))
        {
            out.push(m.to_string());
        }
    }
    out
}

unsafe fn data_bytes(data: Id) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    // SAFETY: a live NSData; `bytes` is valid for `length` bytes.
    unsafe {
        let len = msg![NSUInteger; data, "length"];
        let ptr = msg![*const u8; data, "bytes"];
        Some(if len == 0 { Vec::new() } else { std::slice::from_raw_parts(ptr, len).to_vec() })
    }
}

/// The data of one format, in the form apps expect: UTF-8 text, a PNG
/// file, a `text/uri-list`.
pub unsafe fn read(pasteboard: Id, mime_type: &str) -> Option<Vec<u8>> {
    // SAFETY: a live pasteboard; main thread.
    unsafe {
        if same_mime(mime_type, mime::TEXT) {
            let s = msg![Id; pasteboard, "stringForType:", NSPasteboardTypeString];
            return (!s.is_null()).then(|| string_from(s).into_bytes());
        }
        if same_mime(mime_type, mime::URI_LIST) {
            return read_uri_list(pasteboard);
        }
        if same_mime(mime_type, mime::PNG) {
            let png = msg![Id; pasteboard, "dataForType:", NSPasteboardTypePNG];
            if !png.is_null() {
                return data_bytes(png);
            }
            // TIFF to PNG with AppKit's own codec.
            let tiff = msg![Id; pasteboard, "dataForType:", nsstring("public.tiff").id()];
            let rep = msg![Id; class!("NSBitmapImageRep"), "imageRepWithData:", tiff];
            let no_options = msg![Id; class!("NSDictionary"), "dictionary"];
            return data_bytes(msg![Id; rep, "representationUsingType:properties:", FILE_TYPE_PNG, no_options]);
        }
        data_bytes(msg![Id; pasteboard, "dataForType:", type_for(mime_type).id()])
    }
}

/// The URLs on the pasteboard as a `text/uri-list`.
unsafe fn read_uri_list(pasteboard: Id) -> Option<Vec<u8>> {
    // SAFETY: a live pasteboard; `readObjectsForClasses:options:` gives an
    // NSArray of NSURL (or nil).
    unsafe {
        let classes = ns_array(&[class!("NSURL")]);
        let urls = array_items(msg![Id; pasteboard, "readObjectsForClasses:options:", classes, rf_objc::NIL]);
        let uris: Vec<String> = urls
            .into_iter()
            .map(|url| {
                if msg![Bool; url, "isFileURL"].get() {
                    // `path` also resolves file reference URLs (file:///.file/id=...).
                    rf_util::uri::path_to_file_uri(std::path::Path::new(&string_from(msg![Id; url, "path"])))
                } else {
                    string_from(msg![Id; url, "absoluteString"])
                }
            })
            .filter(|u| !u.is_empty())
            .collect();
        (!uris.is_empty()).then(|| (uris.join("\r\n") + "\r\n").into_bytes())
    }
}

/// `data` as objects a pasteboard can take (`NSPasteboardWriting`): one
/// `NSPasteboardItem` with every format except files, then one `NSURL` per
/// file or link.
pub unsafe fn writers(data: &MimeData) -> Vec<Obj> {
    let mut out = Vec::new();
    // SAFETY: new objects and live NSStrings; main thread.
    unsafe {
        let Some(item) = Obj::owned(rf_objc::new(class!("NSPasteboardItem"))) else { return out };
        let mut used = false;
        for d in data.items.iter().filter(|d| !same_mime(&d.mime, mime::URI_LIST)) {
            let kind = type_for(&d.mime);
            used |= if same_mime(&d.mime, mime::TEXT) {
                msg![Bool; item.id(), "setString:forType:", nsstring(&String::from_utf8_lossy(&d.bytes)).id(), kind.id()].get()
            } else {
                let bytes = msg![Id; class!("NSData"), "dataWithBytes:length:", d.bytes.as_ptr() as *const c_void, d.bytes.len()];
                msg![Bool; item.id(), "setData:forType:", bytes, kind.id()].get()
            };
        }
        if used {
            out.push(item);
        }
        for uri in data.get(mime::URI_LIST).map(|d| d.uris()).unwrap_or_default() {
            let url = match rf_util::uri::file_uri_to_path(&uri) {
                Some(path) => msg![Id; class!("NSURL"), "fileURLWithPath:", nsstring(&path.to_string_lossy()).id()],
                None => msg![Id; class!("NSURL"), "URLWithString:", nsstring(&uri).id()],
            };
            out.extend(Obj::retained(url));
        }
    }
    out
}

/// Replaces what is on the pasteboard with `data`.
pub unsafe fn write(pasteboard: Id, data: &MimeData) {
    // SAFETY: a live pasteboard; main thread.
    unsafe {
        let writers = writers(data);
        let ids: Vec<Id> = writers.iter().map(Obj::id).collect();
        msg![isize; pasteboard, "clearContents"];
        msg![Bool; pasteboard, "writeObjects:", ns_array(&ids)];
    }
}

/// The answer to a paste request. The shared clipboard code picks the
/// format, so the choice is the same as on Linux.
pub unsafe fn answer(pasteboard: Id, window: WindowId, selection: Selection, want: &Want) -> Event {
    // SAFETY: a live pasteboard; main thread.
    unsafe {
        let offers = offers(pasteboard);
        match clipboard::pick(&offers, |m| m.as_str(), want) {
            Some(pick) => {
                // `read` gives UTF-8 for text already: nothing to convert.
                let pick = clipboard::Pick { text: None, ..pick };
                Answer::for_pick(window, selection, want, &pick).event(read(pasteboard, &pick.mime))
            }
            None => Answer::for_want(window, selection, want).event(None),
        }
    }
}
