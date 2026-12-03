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
//!
//! Secrets behind biometry ([`biometric`]) are generic passwords too, with
//! an access control (`SecAccessControlCreateWithFlags`) of
//! `kSecAccessControlBiometryCurrentSet` and
//! `kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`: only the faces or
//! fingers enrolled when the item was made open it, and it is gone when
//! the passcode is removed. A read with an `LAContext` whose
//! `localizedReason` is the request's reason shows the Face ID, Touch ID
//! or Optic ID prompt; it blocks the calling thread (a worker of
//! `Services::biometric`) until the user answers. The status asks with an
//! `LAContext` whose `interactionNotAllowed` is set, so it never prompts.
//! On macOS these items need the data protection keychain, so a signed app
//! (with an application identifier); `cargo run` gets an error
//! (-34018, a missing entitlement).

use crate::Error;
use crate::biometric::{BiometricAnswer, BiometricInfo, BiometricOp, BiometricStatus, Biometry};
use crate::credentials::{Kind, SystemBiometrics, SystemStore};
use crate::secret::Secret;
use rf_objc::{Bool, Id, Pool, array_items, class, msg, nsstring, string_from};
use std::ffi::c_void;

type OSStatus = i32;
const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;
const ERR_SEC_DUPLICATE_ITEM: OSStatus = -25299;
const ERR_SEC_USER_CANCELED: OSStatus = -128;
const ERR_SEC_INTERACTION_NOT_ALLOWED: OSStatus = -25308;
/// `kSecAccessControlBiometryCurrentSet`.
const BIOMETRY_CURRENT_SET: usize = 1 << 3;
/// `LAPolicyDeviceOwnerAuthenticationWithBiometrics`.
const POLICY_BIOMETRICS: isize = 1;

#[link(name = "LocalAuthentication", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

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
    static kSecAttrAccessControl: Id;
    static kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly: Id;
    static kSecUseAuthenticationContext: Id;
    fn SecAccessControlCreateWithFlags(allocator: *const c_void, protection: Id, flags: usize, error: *mut Id) -> Id;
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
        let found = match SecItemDelete(query(o, service, Some(account))) {
            0 => true,
            ERR_SEC_ITEM_NOT_FOUND => false,
            s => return Err(status_text(s, "remove the secret")),
        };
        // macOS: a secret behind biometry is in the data protection
        // keychain, which the query above does not reach without an access
        // group (iOS has one keychain). An app that is not signed has none:
        // that error is not one here.
        #[cfg(target_os = "macos")]
        if o.access_group.is_empty() && o.kind == Kind::App {
            let q = query(o, service, Some(account));
            put(q, kSecUseDataProtectionKeychain, yes());
            if SecItemDelete(q) == 0 {
                return Ok(true);
            }
        }
        Ok(found)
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

/// A secret behind biometry: the request of `Services::biometric`.
pub(crate) fn biometric(o: &SystemBiometrics, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
    let (service, account) = (info.service.as_str(), info.account.as_str());
    match info.op {
        BiometricOp::Delete => {
            let found = delete(&plain(o), service, account)?;
            return Ok(if found { BiometricAnswer::Deleted } else { BiometricAnswer::Missing });
        }
        BiometricOp::Set => {
            // an update cannot change the access control of an item: the
            // old item (plain or behind biometry) goes first
            delete(&plain(o), service, account)?;
        }
        BiometricOp::Status | BiometricOp::Get => {}
    }
    let _pool = Pool::new();
    // SAFETY: documented Security and LocalAuthentication calls with live,
    // autoreleased dictionaries; the owned objects (the contexts, the
    // access control, the result) are released in the functions.
    unsafe {
        match info.op {
            BiometricOp::Status => Ok(BiometricAnswer::Status(BiometricStatus { biometry: biometry(), saved: saved(o, service, account)? })),
            BiometricOp::Set => set_biometric(o, service, account, info.secret.bytes()).map(|()| BiometricAnswer::Saved),
            BiometricOp::Get => get_biometric(o, service, account, &info.reason),
            BiometricOp::Delete => unreachable!("answered above"),
        }
    }
}

/// The plain store of the same items (a generic password).
fn plain(o: &SystemBiometrics) -> SystemStore {
    SystemStore { access_group: o.access_group.clone(), ..SystemStore::new() }
}

/// The query of a secret behind biometry: a generic password, in the data
/// protection keychain on macOS.
///
/// # Safety
/// Inside an autorelease pool.
unsafe fn bio_query(o: &SystemBiometrics, service: &str, account: &str) -> Id {
    unsafe {
        let q = query(&plain(o), service, Some(account));
        #[cfg(target_os = "macos")]
        put(q, kSecUseDataProtectionKeychain, yes());
        q
    }
}

/// An owned `LAContext`, or nil when LocalAuthentication is missing.
unsafe fn context() -> Id {
    unsafe {
        let cls = class!("LAContext");
        if cls.is_null() {
            return std::ptr::null_mut();
        }
        msg![Id; msg![Id; cls, "alloc"], "init"]
    }
}

/// What the device has. None when it has no biometry or none is enrolled.
unsafe fn biometry() -> Biometry {
    unsafe {
        let ctx = context();
        if ctx.is_null() {
            return Biometry::None;
        }
        let mut error: Id = std::ptr::null_mut();
        let can: Bool = msg![Bool; ctx, "canEvaluatePolicy:error:", POLICY_BIOMETRICS, &mut error as *mut Id];
        // LABiometryType: 1 Touch ID, 2 Face ID, 4 Optic ID
        let kind: isize = if can.get() { msg![isize; ctx, "biometryType"] } else { 0 };
        rf_objc::release(ctx);
        match kind {
            1 => Biometry::TouchId,
            2 => Biometry::FaceId,
            4 => Biometry::OpticId,
            _ => Biometry::None,
        }
    }
}

/// True when an item is kept. It never prompts: the context does not
/// allow it, and an item that would need the user answers "interaction not
/// allowed", which means it is there.
///
/// # Safety
/// Inside an autorelease pool.
unsafe fn saved(o: &SystemBiometrics, service: &str, account: &str) -> Result<bool, Error> {
    unsafe {
        let q = bio_query(o, service, account);
        let ctx = context();
        if !ctx.is_null() {
            msg![(); ctx, "setInteractionNotAllowed:", Bool::new(true)];
            put(q, kSecUseAuthenticationContext, ctx);
        }
        let status = SecItemCopyMatching(q, std::ptr::null_mut());
        if !ctx.is_null() {
            rf_objc::release(ctx);
        }
        match status {
            0 | ERR_SEC_INTERACTION_NOT_ALLOWED => Ok(true),
            ERR_SEC_ITEM_NOT_FOUND => Ok(false),
            s => Err(status_text(s, "look for the secret")),
        }
    }
}

/// # Safety
/// Inside an autorelease pool.
unsafe fn set_biometric(o: &SystemBiometrics, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    unsafe {
        let mut error: Id = std::ptr::null_mut();
        let access = SecAccessControlCreateWithFlags(std::ptr::null(), kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, BIOMETRY_CURRENT_SET, &mut error);
        if access.is_null() {
            let why = rf_objc::error_text(error);
            if !error.is_null() {
                CFRelease(error as *const c_void);
            }
            return Err(Error(format!("the Keychain cannot make the biometric access control: {why}")));
        }
        let data: Id = msg![Id; class!("NSData"), "dataWithBytes:length:", secret.as_ptr() as *const c_void, secret.len()];
        let label = ns(if o.label.is_empty() { service } else { &o.label });
        let add = || {
            let q = bio_query(o, service, account);
            put(q, kSecValueData, data);
            put(q, kSecAttrLabel, label);
            put(q, kSecAttrAccessControl, access);
            SecItemAdd(q, std::ptr::null_mut())
        };
        let result = match add() {
            0 => Ok(()),
            // another thread added it in between: once more
            ERR_SEC_DUPLICATE_ITEM => match delete(&plain(o), service, account).map(|_| add()) {
                Ok(0) => Ok(()),
                Ok(s) => Err(status_text(s, "store the secret")),
                Err(e) => Err(e),
            },
            s => Err(status_text(s, "store the secret")),
        };
        CFRelease(access as *const c_void);
        result
    }
}

/// Shows the prompt and blocks until the user answers.
///
/// # Safety
/// Inside an autorelease pool.
unsafe fn get_biometric(o: &SystemBiometrics, service: &str, account: &str, reason: &str) -> Result<BiometricAnswer, Error> {
    unsafe {
        let q = bio_query(o, service, account);
        put(q, kSecReturnData, yes());
        put(q, kSecMatchLimit, kSecMatchLimitOne);
        let ctx = context();
        if !ctx.is_null() {
            msg![(); ctx, "setLocalizedReason:", ns(reason)];
            put(q, kSecUseAuthenticationContext, ctx);
        }
        let mut result: Id = std::ptr::null_mut();
        let status = SecItemCopyMatching(q, &mut result);
        if !ctx.is_null() {
            rf_objc::release(ctx);
        }
        match status {
            0 => {}
            // none, or made unusable by a change of the enrolled biometry
            ERR_SEC_ITEM_NOT_FOUND => return Ok(BiometricAnswer::Missing),
            ERR_SEC_USER_CANCELED => return Ok(BiometricAnswer::Cancelled),
            s => return Err(status_text(s, "read the secret")),
        }
        if result.is_null() {
            return Ok(BiometricAnswer::Secret(Secret::default()));
        }
        let len: usize = msg![usize; result, "length"];
        let p: *const u8 = msg![*const u8; result, "bytes"];
        let bytes = if p.is_null() || len == 0 { Vec::new() } else { std::slice::from_raw_parts(p, len).to_vec() };
        rf_objc::release(result);
        Ok(BiometricAnswer::Secret(Secret::from(bytes)))
    }
}
