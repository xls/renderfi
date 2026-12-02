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
//!   `UIActivityViewController` shares (the only Apple backend that does:
//!   macOS answers `Failed`).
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
//! - The contact card (feature `autofill`): see `contacts.rs`.
//!
//! Everything AppKit runs on the main thread (`rf_objc::on_main`), so the
//! calls work from any thread.

#[cfg(all(target_os = "macos", feature = "autofill"))]
mod contacts;
#[cfg(target_os = "macos")]
mod dialog;
#[cfg(feature = "credentials")]
pub(crate) mod keychain;
#[cfg(feature = "credentials")]
mod passwords;
mod notify;
#[cfg(target_os = "ios")]
mod picker;

use rf_objc::{Id, nsstring};
#[cfg(target_os = "macos")]
use rf_objc::{class, msg};

/// An `NSString` to pass as an argument: it lives until the current
/// autorelease pool ends (`rf_objc::on_main` opens one).
fn ns(s: &str) -> Id {
    nsstring(s).autorelease()
}

use super::{Backend, DialogKind};
use crate::{FileDialog, Handle, Notification, Options, RequestId};
#[cfg(feature = "credentials")]
use crate::ParentWindow;

/// macOS 10.15 and iOS 13 have `ASAuthorizationPasswordProvider`.
#[cfg(feature = "credentials")]
pub(crate) fn can_pick_password() -> bool {
    !rf_objc::class!("ASAuthorizationPasswordProvider").is_null()
}
#[cfg(target_os = "ios")]
use crate::Share;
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

    #[cfg(feature = "credentials")]
    fn pick_password(&mut self, id: RequestId, parent: ParentWindow, _: &Handle) {
        let handle = self.handle.clone();
        rf_objc::on_main(move || passwords::pick(id, parent, handle));
    }

    #[cfg(target_os = "ios")]
    fn open(&mut self, id: RequestId, url: &str) {
        let (url, handle) = (url.to_string(), self.handle.clone());
        rf_objc::on_main(move || picker::open(id, &url, handle));
    }

    #[cfg(target_os = "ios")]
    fn share(&mut self, id: RequestId, s: &Share, _: &Handle) {
        let (s, handle) = (s.clone(), self.handle.clone());
        rf_objc::on_main(move || picker::share(id, &s, handle));
    }

    #[cfg(all(target_os = "macos", feature = "autofill"))]
    fn me_card(&mut self, id: RequestId, _: &Handle) {
        contacts::me_card(id, self.handle.clone());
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
