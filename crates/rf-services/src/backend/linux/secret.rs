//! Linux: secrets in the Secret Service (GNOME Keyring, KWallet, KeePassXC)
//! through libsecret, opened at run time (rf-syslib). Without libsecret,
//! or without a Secret Service on the session bus, every call is an error:
//! secrets are never written to plain files.
//!
//! Items use the schema `org.renderfi.Secret` with the attributes
//! `service` and `account`, so they never mix with other apps' items.
//! The secret goes in as bytes (`text/plain` when it is UTF-8, so the
//! keyring app shows a password). A lookup may ask the user to unlock the
//! keyring (the Secret Service shows its prompt); [`list`] never does.

use crate::credentials::SystemStore;
use crate::Error;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

#[repr(C)]
struct SchemaAttribute {
    name: *const c_char,
    /// `SECRET_SCHEMA_ATTRIBUTE_STRING` is 0.
    kind: c_int,
}

/// `SecretSchema` of `<libsecret/secret-schema.h>`.
#[repr(C)]
struct Schema {
    name: *const c_char,
    /// `SECRET_SCHEMA_NONE`: the schema name must match too.
    flags: c_int,
    attributes: [SchemaAttribute; 32],
    reserved: c_int,
    reserved1: *const c_void,
    reserved2: *const c_void,
    reserved3: *const c_void,
    reserved4: *const c_void,
    reserved5: *const c_void,
    reserved6: *const c_void,
    reserved7: *const c_void,
}

// SAFETY: only static strings and nulls; libsecret reads it.
unsafe impl Sync for Schema {}

const NO_ATTRIBUTE: SchemaAttribute = SchemaAttribute { name: null(), kind: 0 };

static SCHEMA: Schema = {
    let mut attributes = [NO_ATTRIBUTE; 32];
    attributes[0] = SchemaAttribute { name: c"service".as_ptr(), kind: 0 };
    attributes[1] = SchemaAttribute { name: c"account".as_ptr(), kind: 0 };
    Schema {
        name: c"org.renderfi.Secret".as_ptr(),
        flags: 0,
        attributes,
        reserved: 0,
        reserved1: null(),
        reserved2: null(),
        reserved3: null(),
        reserved4: null(),
        reserved5: null(),
        reserved6: null(),
        reserved7: null(),
    }
};

/// `GError`.
#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

/// `GList`.
#[repr(C)]
struct GList {
    data: *mut c_void,
    next: *mut GList,
    prev: *mut GList,
}

/// `SECRET_SEARCH_ALL`: every match, not only the first. Without
/// `SECRET_SEARCH_UNLOCK`, so a list never shows a prompt.
const SEARCH_ALL: c_uint = 1 << 1;

rf_syslib::syslib! {
    /// libsecret 0.19 or newer (the binary calls and `SecretRetrievable`).
    /// The GLib functions come through the same library (its
    /// dependencies).
    struct Libsecret {
        dynamic: ["libsecret-1.so.0", "libsecret-1.so"],
        fn secret_value_new(secret: *const c_char, length: isize, content_type: *const c_char) -> *mut c_void;
        fn secret_value_get(value: *mut c_void, length: *mut usize) -> *const c_char;
        fn secret_value_unref(value: *mut c_void);
        fn secret_password_store_binary_sync(schema: *const Schema, collection: *const c_char, label: *const c_char, value: *mut c_void, cancellable: *mut c_void, error: *mut *mut GError, ...) -> c_int;
        fn secret_password_lookup_binary_sync(schema: *const Schema, cancellable: *mut c_void, error: *mut *mut GError, ...) -> *mut c_void;
        fn secret_password_clear_sync(schema: *const Schema, cancellable: *mut c_void, error: *mut *mut GError, ...) -> c_int;
        fn secret_password_search_sync(schema: *const Schema, flags: c_uint, cancellable: *mut c_void, error: *mut *mut GError, ...) -> *mut GList;
        fn secret_retrievable_get_attributes(item: *mut c_void) -> *mut c_void;
        fn g_hash_table_lookup(table: *mut c_void, key: *const c_void) -> *mut c_void;
        fn g_hash_table_unref(table: *mut c_void);
        fn g_list_free_full(list: *mut GList, free: unsafe extern "C" fn(*mut c_void));
        fn g_object_unref(object: *mut c_void);
        fn g_error_free(error: *mut GError);
    }
}

fn lib() -> Result<&'static Libsecret, Error> {
    Libsecret::get().map_err(|e| Error(format!("no Secret Service: libsecret is missing ({e})")))
}

fn c(s: &str) -> Result<CString, Error> {
    CString::new(s).map_err(|_| Error("a NUL character in a secret's name".into()))
}

/// Takes a GError: its message as an Error.
///
/// # Safety
/// `e` is null or a GError that libsecret gave us.
unsafe fn take_error(l: &Libsecret, e: *mut GError, what: &str) -> Error {
    if e.is_null() {
        return Error(format!("the Secret Service cannot {what}"));
    }
    // SAFETY: a GError has a message (a C string) until it is freed.
    let msg = unsafe { CStr::from_ptr((*e).message) }.to_string_lossy().into_owned();
    unsafe { (l.g_error_free)(e) };
    Error(format!("the Secret Service cannot {what}: {msg}"))
}

pub(crate) fn set(o: &SystemStore, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    let l = lib()?;
    let (s, a) = (c(service)?, c(account)?);
    let label = c(&if o.label.is_empty() { format!("{service} ({account})") } else { o.label.clone() })?;
    let collection = if o.collection.is_empty() { None } else { Some(c(&o.collection)?) };
    let kind = if std::str::from_utf8(secret).is_ok() { c"text/plain" } else { c"application/octet-stream" };
    let mut error = null_mut();
    // SAFETY: libsecret's documented calls; the strings live until they
    // return, the value is copied by libsecret and unreferenced here, and
    // the attribute list ends with a null.
    unsafe {
        let value = (l.secret_value_new)(secret.as_ptr().cast(), secret.len() as isize, kind.as_ptr());
        let ok = (l.secret_password_store_binary_sync)(
            &SCHEMA,
            collection.as_ref().map_or(null(), |c| c.as_ptr()),
            label.as_ptr(),
            value,
            null_mut(),
            &mut error,
            c"service".as_ptr(),
            s.as_ptr(),
            c"account".as_ptr(),
            a.as_ptr(),
            null::<c_char>(),
        );
        (l.secret_value_unref)(value);
        if ok == 0 || !error.is_null() {
            return Err(take_error(l, error, "store the secret"));
        }
    }
    Ok(())
}

pub(crate) fn get(_: &SystemStore, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
    let l = lib()?;
    let (s, a) = (c(service)?, c(account)?);
    let mut error = null_mut();
    // SAFETY: as in `set`; the value's bytes are copied before it is
    // unreferenced.
    unsafe {
        let value = (l.secret_password_lookup_binary_sync)(&SCHEMA, null_mut(), &mut error, c"service".as_ptr(), s.as_ptr(), c"account".as_ptr(), a.as_ptr(), null::<c_char>());
        if !error.is_null() {
            return Err(take_error(l, error, "look up the secret"));
        }
        if value.is_null() {
            return Ok(None);
        }
        let mut len = 0usize;
        let p = (l.secret_value_get)(value, &mut len);
        let bytes = if p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p.cast::<u8>(), len).to_vec() };
        (l.secret_value_unref)(value);
        Ok(Some(bytes))
    }
}

pub(crate) fn delete(_: &SystemStore, service: &str, account: &str) -> Result<bool, Error> {
    let l = lib()?;
    let (s, a) = (c(service)?, c(account)?);
    let mut error = null_mut();
    // SAFETY: as in `set`.
    unsafe {
        let removed = (l.secret_password_clear_sync)(&SCHEMA, null_mut(), &mut error, c"service".as_ptr(), s.as_ptr(), c"account".as_ptr(), a.as_ptr(), null::<c_char>());
        if !error.is_null() {
            return Err(take_error(l, error, "remove the secret"));
        }
        Ok(removed != 0)
    }
}

pub(crate) fn list(_: &SystemStore, service: &str) -> Result<Vec<String>, Error> {
    let l = lib()?;
    let s = c(service)?;
    let mut error = null_mut();
    let mut out = Vec::new();
    // SAFETY: as in `set`. Each item of the list is a SecretRetrievable
    // (a GObject); its attributes are a GHashTable of C strings that we
    // own and unreference; the list is freed with its items.
    unsafe {
        let items = (l.secret_password_search_sync)(&SCHEMA, SEARCH_ALL, null_mut(), &mut error, c"service".as_ptr(), s.as_ptr(), null::<c_char>());
        if !error.is_null() {
            return Err(take_error(l, error, "list the secrets"));
        }
        let mut node = items;
        while !node.is_null() {
            let attributes = (l.secret_retrievable_get_attributes)((*node).data);
            if !attributes.is_null() {
                let account = (l.g_hash_table_lookup)(attributes, c"account".as_ptr().cast());
                if !account.is_null() {
                    out.push(CStr::from_ptr(account.cast()).to_string_lossy().into_owned());
                }
                (l.g_hash_table_unref)(attributes);
            }
            node = (*node).next;
        }
        if !items.is_null() {
            (l.g_list_free_full)(items, l.g_object_unref);
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::credentials::SystemStore;

    /// True when a Secret Service runs on the session bus now. It only
    /// asks the bus (`NameHasOwner`), so none is started for the test.
    fn secret_service_runs() -> bool {
        use rf_dbus::{Connection, Message, Value};
        let Ok(mut bus) = Connection::session() else { return false };
        let m = Message::call(Some(rf_dbus::BUS_NAME), rf_dbus::BUS_PATH, rf_dbus::BUS_NAME, "NameHasOwner").with_args(&[Value::str("org.freedesktop.secrets")]);
        bus.call(m, std::time::Duration::from_secs(5)).is_ok_and(|r| r.args().is_ok_and(|a| a.first() == Some(&Value::Bool(true))))
    }

    /// The store contract against the real Secret Service, in its
    /// `session` collection (kept in memory, gone at log out), under a
    /// service name of this test only, which it cleans. Skipped without
    /// libsecret or without a Secret Service on the bus.
    #[test]
    fn the_secret_service_keeps_secrets() {
        if super::lib().is_err() || !secret_service_runs() {
            eprintln!("skipped: no libsecret or no Secret Service on the session bus");
            return;
        }
        let store = SystemStore { collection: "session".into(), ..SystemStore::new() };
        let service = format!("org.renderfi.test.credentials.{}", std::process::id());
        let clean = || {
            for a in super::list(&store, &service).unwrap_or_default() {
                let _ = super::delete(&store, &service, &a);
            }
        };
        clean();
        let r = std::panic::catch_unwind(|| crate::secret::contract(&store, &service));
        clean();
        if let Err(e) = r {
            std::panic::resume_unwind(e);
        }
    }
}
