//! Secrets behind the user's face or finger: "sign in with Face ID".
//!
//! The app keeps a secret (a token, a password) in an item that only a
//! check of the user's face or finger opens. [`BiometricInfo`] says what to
//! do ([`BiometricOp`]): ask what the device has, keep a secret, read it
//! (the system asks the user), or remove it.
//!
//! - [`BiometricStore`] is the one interface: `run(&info)`. It may block
//!   while the system asks the user, so [`crate::Services::biometric`]
//!   runs it on a worker thread and the answer comes as
//!   [`crate::Event::Biometric`].
//! - `credentials::SystemBiometrics` (feature `credentials`): the
//!   system's. Without the feature the services use a store that has no
//!   biometry.
//! - [`FakeBiometrics`]: in this process, with a prompt that tests answer
//!   ([`FakePrompt`]). Tests never touch the user's keychain.
//!
//! A secret of one service and account is one item: the plain
//! `SecretStore::delete` of `credentials::SystemStore` removes it too.

use crate::Error;
use crate::secret::{Secret, check};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Mutex;

/// What can check the user on this device. Apple systems name the kind
/// they have; Android names the kinds of sensor it has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Biometry {
    /// None, or none that is set up (no face or finger enrolled), or a
    /// system without biometric items (Windows, Linux, the web).
    #[default]
    None,
    /// iPhone, iPad.
    FaceId,
    /// Mac, iPhone, iPad.
    TouchId,
    /// Apple Vision Pro.
    OpticId,
    /// Android: a fingerprint sensor.
    Fingerprint,
    /// Android: a face sensor of the strong class.
    Face,
    /// Android: an iris sensor.
    Iris,
    /// Android: strong biometry of a kind that the system does not name
    /// (more than one kind of sensor).
    Strong,
}

/// What the device has, and if a secret is kept. Asking never shows a
/// prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BiometricStatus {
    pub biometry: Biometry,
    /// A secret is kept for the service and account (it may still fail to
    /// open: the user can turn off the biometry).
    pub saved: bool,
}

/// What a [`BiometricInfo`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BiometricOp {
    /// What the device has, and if a secret is kept. No prompt. The answer
    /// is [`BiometricAnswer::Status`].
    #[default]
    Status,
    /// Keep `secret`, in place of the one kept before. No prompt. The
    /// answer is [`BiometricAnswer::Saved`].
    Set,
    /// Read the secret: the system asks the user with `reason`. The answer
    /// is [`BiometricAnswer::Secret`], [`BiometricAnswer::Cancelled`] or
    /// [`BiometricAnswer::Missing`] (none is kept, or the user changed the
    /// enrolled faces or fingers, which makes the secret unusable).
    Get,
    /// Remove the secret. No prompt. The answer is
    /// [`BiometricAnswer::Deleted`], or [`BiometricAnswer::Missing`] when
    /// there was none.
    Delete,
}

/// One biometric request. Build it with the functions:
/// `BiometricInfo::get("org.example.Notes", "ada", "Sign in to Notes")`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BiometricInfo {
    pub op: BiometricOp,
    /// What the secret is for (the app's id). Not empty.
    pub service: String,
    /// The user name.
    pub account: String,
    /// [`BiometricOp::Set`]: the secret.
    pub secret: Secret,
    /// [`BiometricOp::Get`]: why the app asks, as the prompt shows it
    /// ("Sign in to Notes"). Not empty. iOS shows the text of
    /// `NSFaceIDUsageDescription` of the Info.plist too.
    pub reason: String,
}

impl BiometricInfo {
    pub fn status(service: &str, account: &str) -> BiometricInfo {
        BiometricInfo { op: BiometricOp::Status, service: service.into(), account: account.into(), ..Default::default() }
    }
    pub fn set(service: &str, account: &str, secret: impl Into<Secret>) -> BiometricInfo {
        BiometricInfo { op: BiometricOp::Set, service: service.into(), account: account.into(), secret: secret.into(), ..Default::default() }
    }
    pub fn get(service: &str, account: &str, reason: &str) -> BiometricInfo {
        BiometricInfo { op: BiometricOp::Get, service: service.into(), account: account.into(), reason: reason.into(), ..Default::default() }
    }
    pub fn delete(service: &str, account: &str) -> BiometricInfo {
        BiometricInfo { op: BiometricOp::Delete, service: service.into(), account: account.into(), ..Default::default() }
    }

    /// The checks before a store runs it: a service, no NUL characters,
    /// and a reason for a get.
    pub(crate) fn check(&self) -> Result<(), Error> {
        check(&self.service, &self.account)?;
        if self.op == BiometricOp::Get && self.reason.trim().is_empty() {
            return Err(Error("a biometric get needs a reason: the text the prompt shows".into()));
        }
        Ok(())
    }
}

/// The answer of a biometric request. A failure is an error
/// ([`crate::Event::Failed`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BiometricAnswer {
    /// [`BiometricOp::Status`].
    Status(BiometricStatus),
    /// [`BiometricOp::Set`]: the secret is kept.
    Saved,
    /// [`BiometricOp::Get`]: the user passed the check.
    Secret(Secret),
    /// [`BiometricOp::Delete`]: the secret is gone.
    Deleted,
    /// [`BiometricOp::Get`]: the user cancelled the prompt.
    Cancelled,
    /// [`BiometricOp::Get`], [`BiometricOp::Delete`]: no secret is kept
    /// (or it was made unusable by a change of the enrolled faces or
    /// fingers).
    Missing,
}

/// A store of secrets behind biometry. `run` may block while the system
/// asks the user ([`BiometricOp::Get`]): call it off the UI thread.
pub trait BiometricStore: Send + Sync {
    fn run(&self, info: &BiometricInfo) -> Result<BiometricAnswer, Error>;
}

/// The answer of a system without biometric items.
#[cfg_attr(all(feature = "credentials", any(target_os = "macos", target_os = "ios", target_os = "android"), not(test)), allow(dead_code))]
pub(crate) fn no_biometry(info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
    info.check()?;
    match info.op {
        BiometricOp::Status => Ok(BiometricAnswer::Status(BiometricStatus::default())),
        BiometricOp::Delete => Ok(BiometricAnswer::Missing),
        BiometricOp::Set | BiometricOp::Get => Err(Error("this system has no secrets behind biometry".into())),
    }
}

/// A [`BiometricStore`] that has no biometry (the services' store
/// without the feature `credentials`).
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(all(feature = "credentials", not(test)), allow(dead_code))]
pub(crate) struct NoBiometrics;

impl BiometricStore for NoBiometrics {
    fn run(&self, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
        no_biometry(info)
    }
}

/// How the prompt of a [`FakeBiometrics`] ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FakePrompt {
    /// The user passes the check.
    #[default]
    Pass,
    /// The user cancels.
    Cancel,
    /// The check fails with this text (too many tries, a locked sensor).
    Fail(String),
}

/// A [`BiometricStore`] in this process, for tests: a device with the
/// given biometry, whose prompt ends as the test says
/// ([`FakeBiometrics::answer_next`]; by default the user passes).
#[derive(Default)]
pub struct FakeBiometrics {
    biometry: Biometry,
    items: Mutex<BTreeMap<(String, String), Secret>>,
    answers: Mutex<VecDeque<FakePrompt>>,
    reasons: Mutex<Vec<String>>,
}

impl FakeBiometrics {
    /// A device with `biometry`. With [`Biometry::None`] a set and a get
    /// fail, as on a device without biometry.
    pub fn new(biometry: Biometry) -> FakeBiometrics {
        FakeBiometrics { biometry, ..Default::default() }
    }

    /// How the next prompt ends. More calls queue more answers.
    pub fn answer_next(&self, prompt: FakePrompt) {
        lock(&self.answers).push_back(prompt);
    }

    /// The reasons of the prompts shown so far, the first first.
    pub fn prompts(&self) -> Vec<String> {
        lock(&self.reasons).clone()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl fmt::Debug for FakeBiometrics {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "FakeBiometrics({:?})", self.biometry)
    }
}

impl BiometricStore for FakeBiometrics {
    fn run(&self, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
        info.check()?;
        let key = (info.service.clone(), info.account.clone());
        let none = || Error("this device has no biometry that is set up".into());
        match info.op {
            BiometricOp::Status => Ok(BiometricAnswer::Status(BiometricStatus { biometry: self.biometry, saved: lock(&self.items).contains_key(&key) })),
            BiometricOp::Set => {
                if self.biometry == Biometry::None {
                    return Err(none());
                }
                lock(&self.items).insert(key, info.secret.clone());
                Ok(BiometricAnswer::Saved)
            }
            BiometricOp::Get => {
                if self.biometry == Biometry::None {
                    return Err(none());
                }
                // (a system finds no item without asking the user)
                let Some(secret) = lock(&self.items).get(&key).cloned() else { return Ok(BiometricAnswer::Missing) };
                lock(&self.reasons).push(info.reason.clone());
                match lock(&self.answers).pop_front().unwrap_or_default() {
                    FakePrompt::Pass => Ok(BiometricAnswer::Secret(secret)),
                    FakePrompt::Cancel => Ok(BiometricAnswer::Cancelled),
                    FakePrompt::Fail(why) => Err(Error(why)),
                }
            }
            BiometricOp::Delete => Ok(if lock(&self.items).remove(&key).is_some() { BiometricAnswer::Deleted } else { BiometricAnswer::Missing }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fake_keeps_a_secret_behind_its_prompt() {
        let store = FakeBiometrics::new(Biometry::FaceId);
        let status = |s: &FakeBiometrics| s.run(&BiometricInfo::status("org.example.Test", "ada")).unwrap();
        assert_eq!(status(&store), BiometricAnswer::Status(BiometricStatus { biometry: Biometry::FaceId, saved: false }));
        assert_eq!(store.run(&BiometricInfo::get("org.example.Test", "ada", "Sign in")).unwrap(), BiometricAnswer::Missing, "nothing kept: no prompt");
        assert!(store.prompts().is_empty());

        assert_eq!(store.run(&BiometricInfo::set("org.example.Test", "ada", "token")).unwrap(), BiometricAnswer::Saved);
        assert_eq!(status(&store), BiometricAnswer::Status(BiometricStatus { biometry: Biometry::FaceId, saved: true }));

        assert_eq!(store.run(&BiometricInfo::get("org.example.Test", "ada", "Sign in")).unwrap(), BiometricAnswer::Secret("token".into()));
        store.answer_next(FakePrompt::Cancel);
        store.answer_next(FakePrompt::Fail("too many tries".into()));
        assert_eq!(store.run(&BiometricInfo::get("org.example.Test", "ada", "Again")).unwrap(), BiometricAnswer::Cancelled);
        assert_eq!(store.run(&BiometricInfo::get("org.example.Test", "ada", "Once more")).unwrap_err().0, "too many tries");
        assert_eq!(store.prompts(), ["Sign in", "Again", "Once more"]);

        assert_eq!(store.run(&BiometricInfo::delete("org.example.Test", "ada")).unwrap(), BiometricAnswer::Deleted);
        assert_eq!(store.run(&BiometricInfo::delete("org.example.Test", "ada")).unwrap(), BiometricAnswer::Missing);
        assert_eq!(status(&store), BiometricAnswer::Status(BiometricStatus { biometry: Biometry::FaceId, saved: false }));
    }

    #[test]
    fn requests_are_checked_first() {
        let store = FakeBiometrics::new(Biometry::TouchId);
        assert!(store.run(&BiometricInfo::status("", "ada")).is_err(), "a service is needed");
        assert!(store.run(&BiometricInfo::get("s", "ada", " ")).unwrap_err().0.contains("reason"));
        assert!(store.run(&BiometricInfo::set("s", "a\0b", "x")).is_err());
        let none = FakeBiometrics::new(Biometry::None);
        assert!(none.run(&BiometricInfo::set("s", "ada", "x")).is_err(), "no biometry: nothing is kept");
        assert_eq!(NoBiometrics.run(&BiometricInfo::status("s", "ada")).unwrap(), BiometricAnswer::Status(BiometricStatus::default()));
        assert_eq!(NoBiometrics.run(&BiometricInfo::delete("s", "ada")).unwrap(), BiometricAnswer::Missing);
        assert!(NoBiometrics.run(&BiometricInfo::get("s", "ada", "why")).is_err());
    }
}
