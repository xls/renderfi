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

use super::objc::*;
use crate::{Event, Handle, Notification, RequestId};
use std::ffi::c_void;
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
        let bundle: Id = msg(class(c"NSBundle"), c"mainBundle");
        let ident: Id = if bundle.is_null() { NIL } else { msg(bundle, c"bundleIdentifier") };
        let cls = class(c"UNUserNotificationCenter");
        if ident.is_null() || cls.is_null() {
            return None;
        }
        let center: Id = msg(cls, c"currentNotificationCenter");
        let delegate: Id = msg(center, c"delegate");
        if delegate.is_null() {
            let dcls = make_class(
                c"RFServicesNotificationDelegate",
                c"NSObject",
                &[
                    (c"userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:", did_receive as *const c_void, c"v@:@@@?"),
                    (c"userNotificationCenter:willPresentNotification:withCompletionHandler:", will_present as *const c_void, c"v@:@@@?"),
                ],
                &[c"UNUserNotificationCenterDelegate"],
            );
            // never released: the center keeps only a weak reference
            let d: Id = msg(msg::<Id>(dcls, c"alloc"), c"init");
            msg1::<Id, ()>(center, c"setDelegate:", d);
        }
        Some(center)
    }
}

/// A click, a button or a dismissal.
unsafe extern "C" fn did_receive(_this: Id, _cmd: Sel, _center: Id, response: Id, done: Id) {
    // SAFETY: the documented UNNotificationResponse properties; `done` is
    // a `void (^)(void)` block.
    unsafe {
        let action = string(msg(response, c"actionIdentifier"));
        let request: Id = msg(msg::<Id>(response, c"notification"), c"request");
        let ident = string(msg(request, c"identifier"));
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
        let content: Id = msg(msg::<Id>(class(c"UNMutableNotificationContent"), c"alloc"), c"init");
        msg1::<Id, ()>(content, c"setTitle:", nsstring(&n.title));
        msg1::<Id, ()>(content, c"setBody:", nsstring(&n.body));
        // a category for the buttons and to hear about dismissals
        let actions: Vec<Id> = n.actions.iter().map(|(aid, label)| msg3::<Id, Id, usize, Id>(class(c"UNNotificationAction"), c"actionWithIdentifier:title:options:", nsstring(aid), nsstring(label), 0)).collect();
        let category: Id = msg4(class(c"UNNotificationCategory"), c"categoryWithIdentifier:actions:intentIdentifiers:options:", nsstring(&ident), nsarray(&actions), nsarray(&[]), CUSTOM_DISMISS);
        if let Ok(mut all) = CATEGORIES.lock() {
            let _: Id = msg(category, c"retain");
            all.push(category as usize);
            let items: Vec<Id> = all.iter().map(|c| *c as Id).collect();
            let set: Id = msg1(class(c"NSSet"), c"setWithArray:", nsarray(&items));
            msg1::<Id, ()>(center, c"setNotificationCategories:", set);
        }
        msg1::<Id, ()>(content, c"setCategoryIdentifier:", nsstring(&ident));
        if n.icon.starts_with('/') {
            let url = file_nsurl(std::path::Path::new(&n.icon));
            let att: Id = msg4(class(c"UNNotificationAttachment"), c"attachmentWithIdentifier:URL:options:error:", nsstring("icon"), url, NIL, std::ptr::null_mut::<Id>());
            if !att.is_null() {
                msg1::<Id, ()>(content, c"setAttachments:", nsarray(&[att]));
            }
        }
        let request: Id = msg3(class(c"UNNotificationRequest"), c"requestWithIdentifier:content:trigger:", nsstring(&ident), content, NIL);
        let _: Id = msg(request, c"retain");
        msg::<()>(content, c"release");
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
                msg2::<Id, Id, ()>(center, c"addNotificationRequest:withCompletionHandler:", request, added.as_ptr());
            } else {
                handle.failed(id, "notifications are not allowed for this app");
            }
            msg::<()>(request, c"release");
        });
        msg2::<usize, Id, ()>(center, c"requestAuthorizationWithOptions:completionHandler:", AUTH_OPTIONS, auth.as_ptr());
    }
}

pub(super) fn close(id: RequestId, handle: Handle) {
    let Some(center) = center() else { return };
    // SAFETY: documented UNUserNotificationCenter methods
    unsafe {
        let ids = nsarray(&[nsstring(&note_id(id))]);
        msg1::<Id, ()>(center, c"removeDeliveredNotificationsWithIdentifiers:", ids);
        msg1::<Id, ()>(center, c"removePendingNotificationRequestsWithIdentifiers:", ids);
    }
    handle.send(Event::NotificationClosed { request: id });
}
