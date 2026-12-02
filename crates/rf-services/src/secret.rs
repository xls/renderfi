//! Secret stores: where an app keeps logins, tokens and keys.
//!
//! [`SecretStore`] is the one interface. A secret has a `service` (what it
//! is for: the app's id, a domain like `example.com`, or a part of the app
//! like `org.example.Notes.sync`) and an `account` (the user name, or a
//! name of the app's own). The bytes are the secret.
//!
//! - [`MemoryStore`]: in this process only, lost when it ends. For tests,
//!   and for systems without a store.
//! - `SystemStore` (feature `credentials`): the system's own store, the
//!   Keychain on macOS and iOS, the Credential Manager on Windows, the
//!   Secret Service on Linux, the Android Keystore on Android. See
//!   [`crate::credentials`].
//!
//! Other parts of the app (the autofill store, a sync client) take a
//! `&dyn SecretStore`, so tests give them a [`MemoryStore`].

use crate::Error;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

/// A store of small secrets, by service and account. Each call goes to
/// the store at once and may block for a short time (a system store talks
/// to another process); call it off the UI thread when that matters.
pub trait SecretStore: Send + Sync {
    /// Keeps `secret` for `service` and `account`. An old secret of the
    /// same service and account is replaced.
    fn set(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), Error>;
    /// The secret of `service` and `account`, or None when there is none.
    fn get(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error>;
    /// Removes the secret. False when there was none.
    fn delete(&self, service: &str, account: &str) -> Result<bool, Error>;
    /// The accounts that have a secret for `service`, sorted.
    fn list(&self, service: &str) -> Result<Vec<String>, Error>;
}

/// The checks every store makes first: a service that is not empty, and
/// no NUL characters (C APIs end strings there).
pub(crate) fn check(service: &str, account: &str) -> Result<(), Error> {
    if service.is_empty() {
        return Err(Error("the service of a secret is empty".into()));
    }
    if service.contains('\0') || account.contains('\0') {
        return Err(Error("the service or account of a secret has a NUL character".into()));
    }
    Ok(())
}

/// A [`SecretStore`] in this process only.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<BTreeMap<(String, String), Secret>>,
}

impl MemoryStore {
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("MemoryStore")
    }
}

impl SecretStore for MemoryStore {
    fn set(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
        check(service, account)?;
        let mut items = self.items.lock().map_err(|_| Error("the memory store is poisoned".into()))?;
        items.insert((service.into(), account.into()), Secret::from(secret.to_vec()));
        Ok(())
    }

    fn get(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
        check(service, account)?;
        let items = self.items.lock().map_err(|_| Error("the memory store is poisoned".into()))?;
        Ok(items.get(&(service.to_string(), account.to_string())).map(|s| s.bytes().to_vec()))
    }

    fn delete(&self, service: &str, account: &str) -> Result<bool, Error> {
        check(service, account)?;
        let mut items = self.items.lock().map_err(|_| Error("the memory store is poisoned".into()))?;
        Ok(items.remove(&(service.to_string(), account.to_string())).is_some())
    }

    fn list(&self, service: &str) -> Result<Vec<String>, Error> {
        check(service, "")?;
        let items = self.items.lock().map_err(|_| Error("the memory store is poisoned".into()))?;
        Ok(items.keys().filter(|(s, _)| s == service).map(|(_, a)| a.clone()).collect())
    }
}

/// Bytes that are a secret: a password from the system's password picker,
/// a key. `{:?}` does not show them, and they are overwritten with zeros
/// when the value is dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The secret as text, when it is UTF-8 (a password).
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Vec<u8>> for Secret {
    fn from(v: Vec<u8>) -> Secret {
        Secret(v)
    }
}

impl From<String> for Secret {
    fn from(s: String) -> Secret {
        Secret(s.into_bytes())
    }
}

impl From<&str> for Secret {
    fn from(s: &str) -> Secret {
        Secret(s.as_bytes().to_vec())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Secret({} bytes)", self.0.len())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Overwrites `bytes` with zeros, in a way the compiler keeps (for a
/// buffer that held a secret).
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // SAFETY: a valid, aligned &mut u8.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// What every store must do; the system stores' tests run it too.
#[cfg(test)]
pub(crate) fn contract(store: &dyn SecretStore, service: &str) {
    assert_eq!(store.list(service).unwrap(), Vec::<String>::new());
    assert_eq!(store.get(service, "ada").unwrap(), None);
    store.set(service, "ada", b"first").unwrap();
    store.set(service, "bob", "pässword".as_bytes()).unwrap();
    assert_eq!(store.get(service, "ada").unwrap().as_deref(), Some(&b"first"[..]));
    store.set(service, "ada", b"second").unwrap();
    assert_eq!(store.get(service, "ada").unwrap().as_deref(), Some(&b"second"[..]), "a set replaces");
    assert_eq!(store.get(service, "bob").unwrap().as_deref(), Some("pässword".as_bytes()));
    assert_eq!(store.list(service).unwrap(), ["ada", "bob"]);
    assert!(store.delete(service, "ada").unwrap());
    assert!(!store.delete(service, "ada").unwrap(), "gone already");
    assert_eq!(store.get(service, "ada").unwrap(), None);
    assert_eq!(store.list(service).unwrap(), ["bob"]);
    assert!(store.delete(service, "bob").unwrap());
    assert_eq!(store.list(service).unwrap(), Vec::<String>::new());
    assert!(store.set("", "ada", b"x").is_err(), "a service is needed");
    assert!(store.get(service, "a\0b").is_err());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_store_keeps_secrets_by_service_and_account() {
        let store = MemoryStore::new();
        contract(&store, "org.example.Test");
        store.set("one", "ada", b"1").unwrap();
        store.set("two", "ada", b"2").unwrap();
        assert_eq!(store.list("one").unwrap(), ["ada"], "services are apart");
        assert_eq!(store.get("two", "ada").unwrap().as_deref(), Some(&b"2"[..]));
    }

    #[test]
    fn a_secret_does_not_show_itself() {
        let s = Secret::from("hunter2");
        assert_eq!(format!("{s:?}"), "Secret(7 bytes)");
        assert_eq!(s.as_str(), Some("hunter2"));
        let mut v = b"abc".to_vec();
        wipe(&mut v);
        assert_eq!(v, [0, 0, 0]);
    }
}
