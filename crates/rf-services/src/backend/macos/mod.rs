//! macOS: AppKit panels, UserNotifications and NSWorkspace, through the
//! Objective-C runtime (the shared `rf-objc` crate). Public APIs only, App Store and
//! sandbox safe.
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

mod dialog;
mod notify;

use rf_objc::{Id, class, msg, nsstring};

/// An `NSString` to pass as an argument: it lives until the current
/// autorelease pool ends (`rf_objc::on_main` opens one).
fn ns(s: &str) -> Id {
    nsstring(s).autorelease()
}

use super::{Backend, DialogKind};
use crate::{Event, FileDialog, Handle, Notification, Options, RequestId};

pub(crate) struct MacOs {
    handle: Handle,
}

impl MacOs {
    pub(crate) fn new(_options: &Options, handle: Handle) -> MacOs {
        MacOs { handle }
    }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

impl Backend for MacOs {
    fn dialog(&mut self, id: RequestId, kind: DialogKind, d: &FileDialog) {
        let (d, handle) = (d.clone(), self.handle.clone());
        rf_objc::on_main(move || dialog::show(id, kind, &d, handle));
    }

    fn notify(&mut self, id: RequestId, n: &Notification) {
        let (n, handle) = (n.clone(), self.handle.clone());
        rf_objc::on_main(move || notify::show(id, &n, handle));
    }

    fn close_notification(&mut self, id: RequestId) {
        let handle = self.handle.clone();
        rf_objc::on_main(move || notify::close(id, handle));
    }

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
