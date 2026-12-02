//! macOS and iOS: the system's password picker (AuthenticationServices).
//!
//! `ASAuthorizationController` with one `ASAuthorizationPasswordProvider`
//! request shows the saved passwords of the app's associated domains
//! (`webcredentials:` in the Associated Domains entitlement, and the
//! domain's `apple-app-site-association` file; see
//! docs/guide/credentials.md). The user picks one, or cancels.
//!
//! One object of the class `RFServicesPasswordDelegate` is the delegate
//! and the presentation context of one request: it holds the request's
//! state (a pointer ivar) and the controller, and lets both go when the
//! answer came. Everything runs on the main thread.
//!
//! Passkeys (`ASAuthorizationPlatformPublicKeyCredentialProvider`) use
//! the same controller; they are not wrapped yet.

use crate::{Event, Handle, ParentWindow, RequestId, Secret};
use rf_objc::{ClassBuilder, Class, Id, NIL, Sel, class, imp, msg, ns_array, sel, string_from};
use std::sync::OnceLock;

#[link(name = "AuthenticationServices", kind = "framework")]
unsafe extern "C" {}

/// `ASAuthorizationErrorCanceled`: the user closed the sheet (or there
/// was no saved password to pick).
const CANCELED: isize = 1001;

/// The state of one request (the delegate's `rf` ivar).
struct State {
    id: RequestId,
    handle: Handle,
    /// macOS: the window of the sheet.
    #[cfg_attr(target_os = "ios", allow(dead_code))]
    parent: ParentWindow,
    /// The controller (owned): it must live until the answer.
    controller: Id,
}

/// Shows the picker. On the main thread.
pub(crate) fn pick(id: RequestId, parent: ParentWindow, handle: Handle) {
    let cls = delegate_class();
    // SAFETY: documented AuthenticationServices calls on the main thread;
    // the delegate and the controller are owned (alloc/init) and released
    // in `finish`.
    unsafe {
        let provider_cls = class!("ASAuthorizationPasswordProvider");
        if provider_cls.is_null() {
            handle.failed(id, "the password picker needs macOS 10.15 or iOS 13");
            return;
        }
        let provider: Id = msg![Id; msg![Id; provider_cls, "alloc"], "init"];
        let request: Id = msg![_; provider, "createRequest"];
        let controller: Id = msg![_; msg![Id; class!("ASAuthorizationController"), "alloc"], "initWithAuthorizationRequests:", ns_array(&[request])];
        msg![(); provider, "release"];
        let delegate: Id = msg![Id; msg![Id; cls, "alloc"], "init"];
        let state = Box::new(State { id, handle, parent, controller });
        rf_objc::set_ivar(delegate, c"rf", Box::into_raw(state).cast());
        msg![(): controller, "setDelegate:", delegate => Id];
        msg![(): controller, "setPresentationContextProvider:", delegate => Id];
        msg![(); controller, "performRequests"];
    }
}

/// `RFServicesPasswordDelegate`, made once.
fn delegate_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| {
        // SAFETY: NSObject is a class; each method has the C signature of
        // its selector.
        unsafe {
            let cls = match ClassBuilder::new(c"RFServicesPasswordDelegate", class!("NSObject")) {
                Some(mut b) => {
                    b.add_protocol(c"ASAuthorizationControllerDelegate");
                    b.add_protocol(c"ASAuthorizationControllerPresentationContextProviding");
                    b.add_pointer_ivar(c"rf");
                    type Done = unsafe extern "C" fn(Id, Sel, Id, Id);
                    b.add_method(sel!("authorizationController:didCompleteWithAuthorization:"), imp!(did_complete: Done), &["v", "@", "@"]);
                    b.add_method(sel!("authorizationController:didCompleteWithError:"), imp!(did_fail: Done), &["v", "@", "@"]);
                    b.add_method(sel!("presentationAnchorForAuthorizationController:"), imp!(anchor: unsafe extern "C" fn(Id, Sel, Id) -> Id), &["@", "@"]);
                    b.register()
                }
                None => class!("RFServicesPasswordDelegate"),
            };
            cls as usize
        }
    }) as Class
}

/// Takes the state out of the delegate and lets the delegate and the
/// controller go (later: AppKit may still use them in this turn).
///
/// # Safety
/// `this` is a delegate made by `pick`.
unsafe fn finish(this: Id) -> Option<Box<State>> {
    unsafe {
        let p = rf_objc::get_ivar(this, c"rf");
        if p.is_null() {
            return None;
        }
        rf_objc::set_ivar(this, c"rf", std::ptr::null_mut());
        let state = Box::from_raw(p.cast::<State>());
        msg![(); state.controller, "autorelease"];
        msg![(); this, "autorelease"];
        Some(state)
    }
}

unsafe extern "C" fn did_complete(this: Id, _: Sel, _controller: Id, authorization: Id) {
    // SAFETY: the documented ASAuthorization and ASPasswordCredential
    // properties.
    unsafe {
        let Some(state) = finish(this) else { return };
        let credential: Id = msg![_; authorization, "credential"];
        if credential.is_null() || !rf_objc::responds_to(credential, sel!("password")) {
            state.handle.failed(state.id, "the system gave no password");
            return;
        }
        let account = string_from(msg![_; credential, "user"]);
        let password = Secret::from(string_from(msg![_; credential, "password"]));
        state.handle.send(Event::Password { request: state.id, account, password });
    }
}

unsafe extern "C" fn did_fail(this: Id, _: Sel, _controller: Id, error: Id) {
    // SAFETY: an NSError.
    unsafe {
        let Some(state) = finish(this) else { return };
        let code: isize = if error.is_null() { 0 } else { msg![_; error, "code"] };
        if code == CANCELED {
            state.handle.send(Event::Password { request: state.id, account: String::new(), password: Secret::default() });
        } else {
            state.handle.failed(state.id, format!("the password picker failed: {}", rf_objc::error_text(error)));
        }
    }
}

/// The window the sheet shows on.
unsafe extern "C" fn anchor(this: Id, _: Sel, _controller: Id) -> Id {
    // SAFETY: the state is live until `finish`; documented AppKit and
    // UIKit getters on the main thread.
    unsafe {
        let p = rf_objc::get_ivar(this, c"rf").cast::<State>();
        #[cfg(target_os = "macos")]
        {
            if let Some(ParentWindow::AppKit(w)) = p.as_ref().map(|s| &s.parent)
                && *w != 0
            {
                return *w as Id;
            }
            let app: Id = msg![_; class!("NSApplication"), "sharedApplication"];
            let key: Id = msg![_; app, "keyWindow"];
            if !key.is_null() {
                return key;
            }
            rf_objc::array_items(msg![_; app, "windows"]).into_iter().next().unwrap_or(NIL)
        }
        #[cfg(target_os = "ios")]
        {
            let _ = p;
            let app: Id = msg![_; class!("UIApplication"), "sharedApplication"];
            let scenes = rf_objc::array_items(msg![_; msg![Id; app, "connectedScenes"], "allObjects"]);
            let windows = scenes.into_iter().filter(|&s| rf_objc::responds_to(s, sel!("windows"))).flat_map(|s| rf_objc::array_items(msg![_; s, "windows"]));
            let mut first = NIL;
            for w in windows {
                if msg![bool; w, "isKeyWindow"] {
                    return w;
                }
                if first.is_null() {
                    first = w;
                }
            }
            first
        }
    }
}
