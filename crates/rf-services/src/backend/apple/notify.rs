//! macOS notifications: `UNUserNotificationCenter` (macOS 11 or later).
//!
//! It needs an app bundle with a bundle identifier (`CFBundleIdentifier`
//! in `Info.plist`): without one the framework stops the process, so we
//! check first and fail the request instead. The first notification asks
//! the user for permission (the system asks once and remembers).
//!
//! - Title, body, and an icon file as an attachment (the app icon is the
//!   bundle's own).
//! - Buttons: one `UNNotificationCategory` per notification with its
//!   `UNNotificationAction`s. A click on a button or the notification comes
//!   to our delegate (`userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:`),
//!   a dismissal too (the category asks for it).
//! - While the app is in front, notifications still show
//!   (`userNotificationCenter:willPresentNotification:withCompletionHandler:`).
//!
//! A click that launches the app needs the delegate set before launching
//! ends; ours is set by the first notification, so set it early with any
//! notify call, or have the platform layer call into this later.

use super::ns;
use rf_objc::{ClassBuilder, Id, NIL, Sel, block1, block2, call_block0, call_block1, class, file_nsurl, imp, msg, ns_array, sel, string_from};
use crate::{Event, Handle, Notification, RequestId};
use std::sync::Mutex;

/// Where the delegate sends clicks (the latest `Services`).
static HANDLE: Mutex<Option<Handle>> = Mutex::new(None);
/// Our categories (retained), as every `setNotificationCategories:`
/// replaces the whole set.
static CATEGORIES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

const DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
const DISMISS_ACTION: &str = "com.apple.UNNotificationDismissActionIdentifier";
/// UNNotificationCategoryOptionCustomDismissAction
const CUSTOM_DISMISS: usize = 1;
/// alert, sound, badge
const AUTH_OPTIONS: usize = 0b111;
/// banner, list, sound
const PRESENT_OPTIONS: usize = (1 << 4) | (1 << 3) | (1 << 1);

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

fn note_id(id: RequestId) -> String {
    format!("rf-{}", id.0)
}

fn send(e: Event) {
    let h = HANDLE.lock().ok().and_then(|h| h.clone());
    if let Some(h) = h {
        h.send(e);
    }
}

/// The notification center with our delegate, or None outside a bundle.
fn center() -> Option<Id> {
    // SAFETY: documented NSBundle and UNUserNotificationCenter methods.
    unsafe {
        let bundle: Id = msg![_; class!("NSBundle"), "mainBundle"];
        let ident: Id = if bundle.is_null() { NIL } else { msg![_; bundle, "bundleIdentifier"] };
        let cls = class!("UNUserNotificationCenter");
        if ident.is_null() || cls.is_null() {
            return None;
        }
        let center: Id = msg![_; cls, "currentNotificationCenter"];
        let delegate: Id = msg![_; center, "delegate"];
        if delegate.is_null() {
            type Handler = unsafe extern "C" fn(Id, Sel, Id, Id, Id);
            // made once; a second call finds the class
            let dcls = match ClassBuilder::new(c"RFServicesNotificationDelegate", class!("NSObject")) {
                Some(mut b) => {
                    b.add_protocol(c"UNUserNotificationCenterDelegate");
                    // "@?" is the encoding of a block
                    b.add_method(
                        sel!("userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:"),
                        imp!(did_receive: Handler),
                        &["v", "@", "@", "@?"],
                    );
                    b.add_method(
                        sel!("userNotificationCenter:willPresentNotification:withCompletionHandler:"),
                        imp!(will_present: Handler),
                        &["v", "@", "@", "@?"],
                    );
                    b.register()
                }
                None => class!("RFServicesNotificationDelegate"),
            };
            // never released: the center keeps only a weak reference
            let d: Id = msg![_; msg![Id: dcls, "alloc"], "init"];
            msg![(): center, "setDelegate:", d => Id];
        }
        Some(center)
    }
}

/// A click, a button or a dismissal.
unsafe extern "C" fn did_receive(_this: Id, _cmd: Sel, _center: Id, response: Id, done: Id) {
    // SAFETY: the documented UNNotificationResponse properties; `done` is
    // a `void (^)(void)` block.
    unsafe {
        let action = string_from(msg![_; response, "actionIdentifier"]);
        let request: Id = msg![_; msg![Id: response, "notification"], "request"];
        let ident = string_from(msg![_; request, "identifier"]);
        if let Some(n) = ident.strip_prefix("rf-").and_then(|n| n.parse().ok()) {
            let request = RequestId(n);
            send(match action.as_str() {
                DISMISS_ACTION => Event::NotificationClosed { request },
                DEFAULT_ACTION => Event::NotificationAction { request, action: "default".into() },
                _ => Event::NotificationAction { request, action },
            });
        }
        call_block0(done);
    }
}

/// Show notifications while the app is in front too.
unsafe extern "C" fn will_present(_this: Id, _cmd: Sel, _center: Id, _notification: Id, done: Id) {
    // SAFETY: `done` is a `void (^)(UNNotificationPresentationOptions)` block.
    unsafe { call_block1::<usize>(done, PRESENT_OPTIONS) }
}

pub(super) fn show(id: RequestId, n: &Notification, handle: Handle) {
    if let Ok(mut h) = HANDLE.lock() {
        *h = Some(handle.clone());
    }
    let Some(center) = center() else {
        handle.failed(id, "notifications need an app bundle with a bundle identifier (UNUserNotificationCenter)");
        return;
    };
    let ident = note_id(id);
    // SAFETY: documented UserNotifications methods on the main thread.
    unsafe {
        let content: Id = msg![_; msg![Id: class!("UNMutableNotificationContent"), "alloc"], "init"];
        msg![(): content, "setTitle:", ns(&n.title) => Id];
        msg![(): content, "setBody:", ns(&n.body) => Id];
        // a category for the buttons and to hear about dismissals
        let actions: Vec<Id> = n.actions.iter().map(|(aid, label)| msg![Id: class!("UNNotificationAction"), "actionWithIdentifier:title:options:", ns(aid) => Id, ns(label) => Id, 0 => usize]).collect();
        let category: Id = msg![_; class!("UNNotificationCategory"), "categoryWithIdentifier:actions:intentIdentifiers:options:", ns(&ident), ns_array(&actions), ns_array(&[]), CUSTOM_DISMISS];
        if let Ok(mut all) = CATEGORIES.lock() {
            let _: Id = msg![_; category, "retain"];
            all.push(category as usize);
            let items: Vec<Id> = all.iter().map(|c| *c as Id).collect();
            let set: Id = msg![_; class!("NSSet"), "setWithArray:", ns_array(&items)];
            msg![(): center, "setNotificationCategories:", set => Id];
        }
        msg![(): content, "setCategoryIdentifier:", ns(&ident) => Id];
        if n.icon.starts_with('/') {
            let url = file_nsurl(std::path::Path::new(&n.icon));
            let att: Id = msg![_; class!("UNNotificationAttachment"), "attachmentWithIdentifier:URL:options:error:", ns("icon"), url, NIL, std::ptr::null_mut::<Id>()];
            if !att.is_null() {
                msg![(): content, "setAttachments:", ns_array(&[att]) => Id];
            }
        }
        let request: Id = msg![_; class!("UNNotificationRequest"), "requestWithIdentifier:content:trigger:", ns(&ident), content, NIL];
        let _: Id = msg![_; request, "retain"];
        msg![(): content, "release"];
        // ask for permission (asked once, then remembered), then add it;
        // both answers come on a background queue
        let (r, c) = (request as usize, center as usize);
        let auth = block2(move |granted: bool, _error: Id| {
            let (request, center) = (r as Id, c as Id);
            if granted {
                let h = handle.clone();
                let added = block1(move |error: Id| {
                    if !error.is_null() {
                        h.failed(id, "the notification was not added");
                    }
                });
                msg![(): center, "addNotificationRequest:withCompletionHandler:", request => Id, added.as_ptr() => Id];
            } else {
                handle.failed(id, "notifications are not allowed for this app");
            }
            msg![(): request, "release"];
        });
        msg![(): center, "requestAuthorizationWithOptions:completionHandler:", AUTH_OPTIONS => usize, auth.as_ptr() => Id];
    }
}

pub(super) fn close(id: RequestId, handle: Handle) {
    let Some(center) = center() else { return };
    // SAFETY: documented UNUserNotificationCenter methods
    unsafe {
        let ids = ns_array(&[ns(&note_id(id))]);
        msg![(): center, "removeDeliveredNotificationsWithIdentifiers:", ids => Id];
        msg![(): center, "removePendingNotificationRequestsWithIdentifiers:", ids => Id];
    }
    handle.send(Event::NotificationClosed { request: id });
}
