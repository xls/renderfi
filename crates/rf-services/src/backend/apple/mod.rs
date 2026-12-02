//! macOS and iOS, through the Objective-C runtime (the shared `rf-objc`
//! crate). Public APIs only, App Store and sandbox safe. Notifications
//! (`notify.rs`, UserNotifications) are the same on both; dialogs and
//! opening URLs are per OS:
//!
//! - iOS (`picker.rs`): `UIDocumentPickerViewController` to open files
//!   (copies the app may read) and folders; a save dialog gives a path in
//!   the app's Documents folder at once (iOS has no save panel); with
//!   `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace` in the
//!   Info.plist the Files app shows that folder. `-[UIApplication
//!   openURL:options:completionHandler:]` opens URLs.
//!
//! macOS:
//!
//! - Dialogs: `NSOpenPanel` / `NSSavePanel`, as a sheet on the parent
//!   window (`beginSheetModalForWindow:completionHandler:`) or as their own
//!   window (`beginWithCompletionHandler:`). They never block: the
//!   completion block sends the event. In the App Sandbox the panel gives
//!   the app access to the chosen files (the `com.apple.security.files.user-selected.read-write`
//!   entitlement), for as long as the app runs. To open them again after
//!   a restart, the app keeps a security-scoped bookmark
//!   (`-[NSURL bookmarkDataWithOptions:NSURLBookmarkCreationWithSecurityScope ...]`,
//!   then `URLByResolvingBookmarkData:` and
//!   `startAccessingSecurityScopedResource` at the next start; needs the
//!   `com.apple.security.files.bookmarks.app-scope` entitlement). That is
//!   not wrapped here yet.
//! - Notifications: see `notify.rs`.
//! - Opening: `-[NSWorkspace openURL:]`.
//! - Single instance: the unix socket (`unix_instance.rs`) for apps run
//!   outside a bundle; a bundle is single instance already, and a second
//!   open becomes `application:openURLs:` in the running app. The macOS
//!   platform layer's application delegate passes that on with
//!   `Handle::send(Event::Launch(..))`, and `applicationShouldHandleReopen:hasVisibleWindows:`
//!   as `Event::Reopen`.
//!
//! Everything AppKit runs on the main thread (`rf_objc::on_main`), so the
//! calls work from any thread.

#[cfg(target_os = "macos")]
mod dialog;
mod notify;
#[cfg(target_os = "ios")]
mod picker;

use rf_objc::{Id, nsstring};
#[cfg(target_os = "macos")]
use rf_objc::{class, msg};
use std::path::{Path, PathBuf};

/// An `NSString` to pass as an argument: it lives until the current
/// autorelease pool ends (`rf_objc::on_main` opens one).
fn ns(s: &str) -> Id {
    nsstring(s).autorelease()
}

use super::{Backend, DialogKind};
use crate::{FileDialog, Handle, Notification, Options, RequestId};
#[cfg(target_os = "macos")]
use crate::Event;

pub(crate) struct Apple {
    handle: Handle,
}

impl Apple {
    pub(crate) fn new(_options: &Options, handle: Handle) -> Apple {
        Apple { handle }
    }
}

#[cfg(target_os = "macos")]
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

impl Backend for Apple {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        let (d, handle) = (d.clone(), self.handle.clone());
        #[cfg(target_os = "macos")]
        rf_objc::on_main(move || dialog::show(id, kind, &d, handle));
        #[cfg(target_os = "ios")]
        rf_objc::on_main(move || picker::show(id, kind, &d, handle));
    }

    fn notify(&mut self, id: RequestId, n: &Notification) {
        let (n, handle) = (n.clone(), self.handle.clone());
        rf_objc::on_main(move || notify::show(id, &n, handle));
    }

    fn close_notification(&mut self, id: RequestId) {
        let handle = self.handle.clone();
        rf_objc::on_main(move || notify::close(id, handle));
    }

    #[cfg(target_os = "ios")]
    fn open(&mut self, id: RequestId, url: &str) {
        let (url, handle) = (url.to_string(), self.handle.clone());
        rf_objc::on_main(move || picker::open(id, &url, handle));
    }

    #[cfg(target_os = "macos")]
    fn open(&mut self, id: RequestId, url: &str) {
        let (url, handle) = (url.to_string(), self.handle.clone());
        rf_objc::on_main(move || {
            // SAFETY: documented NSURL and NSWorkspace methods
            let opened = unsafe {
                let u: Id = msg![_; class!("NSURL"), "URLWithString:", ns(&url)];
                let ws: Id = msg![_; class!("NSWorkspace"), "sharedWorkspace"];
                !u.is_null() && msg![bool: ws, "openURL:", u => Id]
            };
            if opened {
                handle.send(Event::Opened { request: id });
            } else {
                handle.failed(id, format!("cannot open {url}"));
            }
        });
    }
}

/// Where a save goes on iOS (`picker.rs`): `name` (only its last part) in `dir`, " 2", " 3", ...
/// before the extension when a file of that name exists.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn save_path(dir: &Path, name: &str) -> PathBuf {
    let name = Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty()).unwrap_or("Untitled");
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..10_000).map(|n| dir.join(format!("{stem} {n}{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}


#[cfg(test)]
mod tests {
    use super::save_path;

    #[test]
    fn a_save_path_does_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("rf-save-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(save_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        assert_eq!(save_path(&dir, "a.txt"), dir.join("a 2.txt"));
        assert_eq!(save_path(&dir, "../../etc/b"), dir.join("b"), "only the name counts");
        assert_eq!(save_path(&dir, ""), dir.join("Untitled"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
