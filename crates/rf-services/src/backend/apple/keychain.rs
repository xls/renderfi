//! macOS and iOS: secrets in the Keychain (Security.framework:
//! `SecItemAdd`, `SecItemCopyMatching`, `SecItemUpdate`, `SecItemDelete`).
//!
//! - [`Kind::App`](crate::credentials::Kind::App): a generic password
//!   (`kSecClassGenericPassword`) with `kSecAttrService` = service and
//!   `kSecAttrAccount` = account.
//! - [`Kind::Web`](crate::credentials::Kind::Web): an internet password
//!   (`kSecClassInternetPassword`) with `kSecAttrServer` = the domain and
//!   the protocol https, so the Passwords app and Safari show and fill it
//!   (with the associated domain of the app, see docs/guide/credentials.md).
//!
//! An access group (`kSecAttrAccessGroup`) shares items between apps of
//! one team; the app needs the `keychain-access-groups` entitlement. On
//! macOS an access group needs the data protection keychain
//! (`kSecUseDataProtectionKeychain`, a signed app); without one the items
//! go to the user's login keychain, which also works for programs that are
//! not signed (cargo run).

use crate::Error;
use crate::credentials::{Kind, SystemStore};
use rf_objc::{Bool, Id, Pool, array_items, class, msg, nsstring, string_from};
use std::ffi::c_void;

type OSStatus = i32;
const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;
const ERR_SEC_DUPLICATE_ITEM: OSStatus = -25299;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: Id;
    static kSecClassGenericPassword: Id;
    static kSecClassInternetPassword: Id;
    static kSecAttrService: Id;
    static kSecAttrServer: Id;
    static kSecAttrProtocol: Id;
    static kSecAttrProtocolHTTPS: Id;
    static kSecAttrAccount: Id;
    static kSecAttrLabel: Id;
    static kSecAttrAccessGroup: Id;
    static kSecValueData: Id;
    static kSecReturnData: Id;
    static kSecReturnAttributes: Id;
    static kSecMatchLimit: Id;
    static kSecMatchLimitOne: Id;
    static kSecMatchLimitAll: Id;
    #[cfg(target_os = "macos")]
    static kSecUseDataProtectionKeychain: Id;
    fn SecItemAdd(attributes: Id, result: *mut Id) -> OSStatus;
    fn SecItemCopyMatching(query: Id, result: *mut Id) -> OSStatus;
    fn SecItemUpdate(query: Id, attributes: Id) -> OSStatus;
    fn SecItemDelete(query: Id) -> OSStatus;
    fn SecCopyErrorMessageString(status: OSStatus, reserved: *mut c_void) -> Id;
}

/// The text of a Security status.
fn status_text(status: OSStatus, what: &str) -> Error {
    // SAFETY: SecCopyErrorMessageString gives an owned CFString or null;
    // it is toll-free bridged to NSString and released here.
    let msg = unsafe {
        let s = SecCopyErrorMessageString(status, std::ptr::null_mut());
        let text = string_from(s);
        if !s.is_null() {
            rf_objc::release(s);
        }
        text
    };
    Error(format!("the Keychain cannot {what}: {msg} ({status})"))
}

/// An autoreleased `NSMutableDictionary`.
unsafe fn dict() -> Id {
    unsafe { msg![Id; class!("NSMutableDictionary"), "dictionary"] }
}

unsafe fn put(d: Id, key: Id, value: Id) {
    unsafe { msg![(); d, "setObject:forKey:", value, key] }
}

fn ns(s: &str) -> Id {
    nsstring(s).autorelease()
}

/// The query of one item (`account` Some) or of all items of a service:
/// the class, the service or server, the access group.
///
/// # Safety
/// Inside an autorelease pool.
unsafe fn query(o: &SystemStore, service: &str, account: Option<&str>) -> Id {
    unsafe {
        let q = dict();
        match o.kind {
            Kind::App => {
                put(q, kSecClass, kSecClassGenericPassword);
                put(q, kSecAttrService, ns(service));
            }
            Kind::Web => {
                put(q, kSecClass, kSecClassInternetPassword);
                put(q, kSecAttrServer, ns(service));
            }
        }
        if let Some(a) = account {
            put(q, kSecAttrAccount, ns(a));
        }
        if !o.access_group.is_empty() {
            put(q, kSecAttrAccessGroup, ns(&o.access_group));
            #[cfg(target_os = "macos")]
            put(q, kSecUseDataProtectionKeychain, yes());
        }
        q
    }
}

unsafe fn yes() -> Id {
    unsafe { msg![Id; class!("NSNumber"), "numberWithBool:", Bool::new(true)] }
}

pub(crate) fn set(o: &SystemStore, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    let _pool = Pool::new();
    // SAFETY: documented Security calls with live, autoreleased
    // dictionaries (toll-free bridged to CFDictionary).
    unsafe {
        let data: Id = msg![Id; class!("NSData"), "dataWithBytes:length:", secret.as_ptr() as *const c_void, secret.len()];
        let label = ns(if o.label.is_empty() { service } else { &o.label });
        let q = query(o, service, Some(account));
        let changes = dict();
        put(changes, kSecValueData, data);
        put(changes, kSecAttrLabel, label);
        let status = SecItemUpdate(q, changes);
        if status != ERR_SEC_ITEM_NOT_FOUND {
            return if status == 0 { Ok(()) } else { Err(status_text(status, "change the secret")) };
        }
        // a new item: the query and the changes together
        put(q, kSecValueData, data);
        put(q, kSecAttrLabel, label);
        if o.kind == Kind::Web {
            put(q, kSecAttrProtocol, kSecAttrProtocolHTTPS);
        }
        match SecItemAdd(q, std::ptr::null_mut()) {
            0 => Ok(()),
            // (another thread added it in between)
            ERR_SEC_DUPLICATE_ITEM => match SecItemUpdate(query(o, service, Some(account)), changes) {
                0 => Ok(()),
                s => Err(status_text(s, "change the secret")),
            },
            s => Err(status_text(s, "store the secret")),
        }
    }
}

pub(crate) fn get(o: &SystemStore, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
    let _pool = Pool::new();
    // SAFETY: as in `set`; the result is an owned CFData, released here.
    unsafe {
        let q = query(o, service, Some(account));
        put(q, kSecReturnData, yes());
        put(q, kSecMatchLimit, kSecMatchLimitOne);
        let mut result: Id = std::ptr::null_mut();
        match SecItemCopyMatching(q, &mut result) {
            0 => {}
            ERR_SEC_ITEM_NOT_FOUND => return Ok(None),
            s => return Err(status_text(s, "read the secret")),
        }
        if result.is_null() {
            return Ok(Some(Vec::new()));
        }
        let len: usize = msg![usize; result, "length"];
        let p: *const u8 = msg![*const u8; result, "bytes"];
        let bytes = if p.is_null() || len == 0 { Vec::new() } else { std::slice::from_raw_parts(p, len).to_vec() };
        rf_objc::release(result);
        Ok(Some(bytes))
    }
}

pub(crate) fn delete(o: &SystemStore, service: &str, account: &str) -> Result<bool, Error> {
    let _pool = Pool::new();
    // SAFETY: as in `set`.
    unsafe {
        match SecItemDelete(query(o, service, Some(account))) {
            0 => Ok(true),
            ERR_SEC_ITEM_NOT_FOUND => Ok(false),
            s => Err(status_text(s, "remove the secret")),
        }
    }
}

pub(crate) fn list(o: &SystemStore, service: &str) -> Result<Vec<String>, Error> {
    let _pool = Pool::new();
    // SAFETY: as in `set`; the result is an owned CFArray of dictionaries,
    // released here after the accounts are copied.
    unsafe {
        let q = query(o, service, None);
        put(q, kSecReturnAttributes, yes());
        put(q, kSecMatchLimit, kSecMatchLimitAll);
        let mut result: Id = std::ptr::null_mut();
        match SecItemCopyMatching(q, &mut result) {
            0 => {}
            ERR_SEC_ITEM_NOT_FOUND => return Ok(Vec::new()),
            s => return Err(status_text(s, "list the secrets")),
        }
        let mut out: Vec<String> = array_items(result).into_iter().map(|item| string_from(msg![Id; item, "objectForKey:", kSecAttrAccount])).collect();
        if !result.is_null() {
            rf_objc::release(result);
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}
