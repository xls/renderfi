//! The system's store of secrets (feature `credentials`): the app's own
//! logins, tokens and keys.
//!
//! [`SystemStore`] is a [`SecretStore`] on the store of the OS:
//!
//! | system | store |
//! |---|---|
//! | macOS, iOS | the Keychain: a generic password ([`Kind::App`]) or an internet password of a domain ([`Kind::Web`]) |
//! | Windows | the Credential Manager: generic credentials of the user, on this computer |
//! | Linux | the Secret Service (GNOME Keyring, KWallet, KeePassXC) through libsecret, opened at run time; without it an error, never a plain file |
//! | Android | an AES key of the Android Keystore that seals files in the app's private folder |
//! | the web | none: an error |
//!
//! ```no_run
//! use rf_services::SecretStore;
//! use rf_services::credentials::SystemStore;
//! let store = SystemStore::new();
//! store.set("org.example.Notes", "ada", b"token")?;
//! let token = store.get("org.example.Notes", "ada")?;
//! # Ok::<(), rf_services::Error>(())
//! ```
//!
//! Each call goes to the store at once and may wait for it (another
//! process; the user may have to unlock the keyring). Call it off the UI
//! thread when that matters.
//!
//! The system's password picker, which lets the user pick a saved login
//! of the app's domain, is [`crate::Services::pick_password`].
//!
//! [`SystemBiometrics`] keeps secrets behind the user's face or finger
//! (see [`crate::biometric`]):
//!
//! | system | store |
//! |---|---|
//! | macOS, iOS | a generic password of the Keychain with an access control of `biometryCurrentSet`, kept only while the device has a passcode, on this device only; reading it shows the Face ID, Touch ID or Optic ID prompt |
//! | Android | a key pair of the Android Keystore that only `BiometricPrompt` (strong biometry) unlocks, made invalid when the user enrolls another face or finger; the secret is sealed with it in a file of the app's private folder |
//! | Windows, Linux, the web | none: the biometry is `None`, a set and a get fail |
//!
//! It is the same item as the plain one of the same service and account:
//! a set replaces a plain secret, and [`SystemStore`]'s `delete` removes
//! a secret behind biometry too.

use crate::Error;
use crate::biometric::{BiometricAnswer, BiometricInfo, BiometricStore};
use crate::secret::{SecretStore, check};

/// What kind of secret, where the system makes a difference (Apple's
/// Keychain); elsewhere both are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A secret of the app: a token, a key, a login of the app's own
    /// server. Apple: a generic password.
    #[default]
    App,
    /// A login of a website: the service is its domain (`example.com`).
    /// Apple: an internet password of that server, which the Passwords app
    /// and Safari show and fill too.
    Web,
}

/// The system's store of secrets. Its fields say how items are written;
/// [`SystemStore::new`] gives the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemStore {
    pub kind: Kind,
    /// What the system's password manager shows for an item that is set.
    /// Empty: the service (Linux: `service (account)`).
    pub label: String,
    /// Apple: the Keychain access group that apps of one team share
    /// (`TEAMID.org.example.shared`); the app needs the
    /// `keychain-access-groups` entitlement. Empty: the app's own.
    pub access_group: String,
    /// Linux: the Secret Service collection, an alias (`session`: in
    /// memory until the user logs out) or an object path. Empty: the
    /// default collection. Only new items go there; reads look everywhere.
    pub collection: String,
}

impl SystemStore {
    pub fn new() -> SystemStore {
        SystemStore::default()
    }

    /// Logins of a website ([`Kind::Web`]).
    pub fn web() -> SystemStore {
        SystemStore { kind: Kind::Web, ..SystemStore::default() }
    }
}

impl SecretStore for SystemStore {
    fn set(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
        check(service, account)?;
        os::set(self, service, account, secret)
    }

    fn get(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
        check(service, account)?;
        os::get(self, service, account)
    }

    fn delete(&self, service: &str, account: &str) -> Result<bool, Error> {
        check(service, account)?;
        os::delete(self, service, account)
    }

    fn list(&self, service: &str) -> Result<Vec<String>, Error> {
        check(service, "")?;
        os::list(self, service)
    }
}

/// The system's store of secrets behind biometry. Its fields say how
/// items are written; [`SystemBiometrics::new`] gives the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemBiometrics {
    /// What the system's password manager shows. Empty: the service.
    pub label: String,
    /// Apple: the Keychain access group (see [`SystemStore`]). Empty: the
    /// app's own.
    pub access_group: String,
}

impl SystemBiometrics {
    pub fn new() -> SystemBiometrics {
        SystemBiometrics::default()
    }
}

impl BiometricStore for SystemBiometrics {
    fn run(&self, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
        info.check()?;
        biometric_os(self, info)
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
use crate::backend::apple::keychain::biometric as biometric_os;
#[cfg(target_os = "android")]
use crate::backend::android_secrets::biometric as biometric_os;

/// Systems without secrets behind biometry. Windows Hello
/// (`KeyCredentialManager`) is a WinRT API, which renderfi does not reach
/// yet.
#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))]
fn biometric_os(_: &SystemBiometrics, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
    crate::biometric::no_biometry(info)
}

#[cfg(target_os = "linux")]
use crate::backend::linux::secret as os;
#[cfg(windows)]
use crate::backend::windows::credman as os;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use crate::backend::apple::keychain as os;
#[cfg(target_os = "android")]
use crate::backend::android_secrets as os;

/// Systems without a store (the web).
#[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios", target_os = "android")))]
mod os {
    use super::SystemStore;
    use crate::Error;

    fn none() -> Error {
        Error("this system has no store of secrets".into())
    }
    pub(crate) fn set(_: &SystemStore, _: &str, _: &str, _: &[u8]) -> Result<(), Error> {
        Err(none())
    }
    pub(crate) fn get(_: &SystemStore, _: &str, _: &str) -> Result<Option<Vec<u8>>, Error> {
        Err(none())
    }
    pub(crate) fn delete(_: &SystemStore, _: &str, _: &str) -> Result<bool, Error> {
        Err(none())
    }
    pub(crate) fn list(_: &SystemStore, _: &str) -> Result<Vec<String>, Error> {
        Err(none())
    }
}
