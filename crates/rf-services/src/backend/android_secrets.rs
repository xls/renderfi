//! Android: secrets sealed with a key of the Android Keystore.
//!
//! Android has no store of secrets that an app can list and read back
//! like a keychain. So the app keeps one AES-256 key in the
//! `AndroidKeyStore` (made at the first use, alias `renderfi.secrets`; the
//! key never leaves the keystore, often a secure chip), and each secret is
//! a file sealed with it (AES-GCM, a new IV each time; the service and the
//! account are the additional data, so a file cannot be moved to another
//! name). The files are in the app's private folder:
//! `$HOME/.rf-secrets/a<service as hex>/a<account as hex>` (rf-platform sets
//! `HOME` to the app's files folder). Android removes them with the app.
//! The sealing is in `crates/rf-platform/android/com/renderfi/Secrets.java`.
//!
//! Auto Backup copies the app's files folder, but not keys of the
//! keystore: sealed files from a backup cannot be opened on another phone,
//! and [`get`] says so. Leave `.rf-secrets` out of the backup (the
//! `fullBackupContent` rules of the manifest) to keep them off it.
//!
//! Secrets behind biometry ([`biometric`]) have a key pair of their own
//! per service and account (RSA 2048, alias
//! `renderfi.biometric.<service as hex>.<account as hex>`). Only
//! `BiometricPrompt` with strong biometry unlocks its private key
//! (`setUserAuthenticationRequired`, per use), and the keystore makes it
//! invalid when the user enrolls another face or finger. Sealing needs only
//! the public key, so a set shows no prompt: each secret gets a new AES-256
//! key in Java, the secret is sealed with it (AES-GCM, the service and the
//! account as additional data) and the AES key with the public key
//! (RSA-OAEP). The files are in `$HOME/.rf-secrets-bio`. A get shows the
//! prompt from the activity (on Android's main thread) and blocks the
//! calling thread (a worker of `Services::biometric`) until the user
//! answers. The Java side is
//! `crates/rf-platform/android/com/renderfi/Biometrics.java`; Android 11
//! (API 30) or later. The plain [`delete`] removes these secrets too, and
//! [`list`] lists them.

use crate::Error;
use crate::biometric::{BiometricAnswer, BiometricInfo, BiometricOp, BiometricStatus, Biometry};
use crate::credentials::{SystemBiometrics, SystemStore};
use crate::secret::{Secret, wipe};
use rf_jni::{Env, JObject, Ret, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn env() -> Result<Env, Error> {
    rf_jni::thread_env().ok_or_else(|| Error("no Java VM (not an Android app?)".into()))
}

static SECRETS: AtomicUsize = AtomicUsize::new(0);
static BIOMETRICS: AtomicUsize = AtomicUsize::new(0);

/// `com.renderfi.<name>`, loaded once into `cache` (a global reference
/// kept for ever).
fn class(env: &Env, name: &str, cache: &AtomicUsize) -> Result<JObject, Error> {
    let c = cache.load(Ordering::Acquire);
    if c != 0 {
        return Ok(c as JObject);
    }
    let class = rf_jni::app_class(env, &format!("com.renderfi.{name}")).map_err(|e| Error(format!("{e} (is {name}.java in the APK?)")))?;
    let raw = class.get();
    match cache.compare_exchange(0, raw as usize, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            std::mem::forget(class);
            Ok(raw)
        }
        Err(other) => Ok(other as JObject),
    }
}

/// Calls `Secrets.seal` or `Secrets.open` (`byte[] f(byte[] data, byte[] aad)`).
fn crypt(name: &str, data: &[u8], aad: &[u8]) -> Result<Vec<u8>, Error> {
    let env = env()?;
    let class = class(&env, "Secrets", &SECRETS)?;
    env.frame(|env| {
        let (d, a) = (env.bytes(data)?, env.bytes(aad)?);
        // SAFETY: the class's static method with this signature; the
        // result is a byte[] or null.
        unsafe {
            let m = env.static_method(class, name, "([B[B)[B")?;
            match env.call_static(class, m, Ret::Object, &[Value::Object(d), Value::Object(a)])? {
                Value::Object(o) => Ok(env.byte_vec(o)),
                _ => Ok(Vec::new()),
            }
        }
    })
    .map_err(|e| Error(format!("the Android Keystore cannot {}: {e}", if name == "seal" { "seal the secret" } else { "open the secret" })))
}

/// A name as a file name: `a` and its bytes in hex (an empty account is
/// `a`, never an empty name).
fn hex(s: &str) -> String {
    std::iter::once("a".to_string()).chain(s.bytes().map(|b| format!("{b:02x}"))).collect()
}

fn unhex(s: &str) -> Option<String> {
    let s = s.strip_prefix('a')?;
    let bytes: Option<Vec<u8>> = (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
    String::from_utf8(bytes?).ok()
}

fn folder(service: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".rf-secrets").join(hex(service))
}

/// The folder of the secrets behind biometry of a service.
fn bio_folder(service: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".rf-secrets-bio").join(hex(service))
}

/// The keystore alias of the key pair of a secret behind biometry.
fn bio_alias(service: &str, account: &str) -> String {
    format!("renderfi.biometric.{}.{}", hex(service), hex(account))
}

/// Writes a new file, then renames it over the old one.
fn write_sealed(dir: &Path, account: &str, sealed: &[u8]) -> Result<(), Error> {
    std::fs::create_dir_all(dir).map_err(|e| Error(format!("cannot make {}: {e}", dir.display())))?;
    let path = dir.join(hex(account));
    let tmp = dir.join(format!(".{}.new", hex(account)));
    std::fs::write(&tmp, sealed).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| Error(format!("cannot write {}: {e}", path.display())))
}

/// Removes a file; false when there was none. Its folder goes when it is
/// empty.
fn remove(dir: &Path, account: &str) -> Result<bool, Error> {
    let path = dir.join(hex(account));
    match std::fs::remove_file(&path) {
        Ok(()) => {
            // (else this fails, which is fine)
            let _ = std::fs::remove_dir(dir);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error(format!("cannot remove {}: {e}", path.display()))),
    }
}

/// The accounts of the files in `dir`.
fn accounts(dir: &Path) -> Result<Vec<String>, Error> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Ok(entries.flatten().filter_map(|e| e.file_name().to_str().and_then(unhex)).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(Error(format!("cannot read {}: {e}", dir.display()))),
    }
}

/// The additional data of a sealed secret: its names.
fn aad(service: &str, account: &str) -> Vec<u8> {
    format!("{service}\0{account}").into_bytes()
}

pub(crate) fn set(_: &SystemStore, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    let sealed = crypt("seal", secret, &aad(service, account))?;
    write_sealed(&folder(service), account, &sealed)?;
    // one item per service and account, as in Apple's Keychain
    if remove(&bio_folder(service), account)? {
        forget(service, account);
    }
    Ok(())
}

pub(crate) fn get(_: &SystemStore, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
    let path = folder(service).join(hex(account));
    let sealed = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error(format!("cannot read {}: {e}", path.display()))),
    };
    crypt("open", &sealed, &aad(service, account)).map(Some)
}

/// Removes the plain secret and the one behind biometry.
pub(crate) fn delete(_: &SystemStore, service: &str, account: &str) -> Result<bool, Error> {
    let plain = remove(&folder(service), account)?;
    let bio = remove(&bio_folder(service), account)?;
    if bio {
        forget(service, account);
    }
    Ok(plain || bio)
}

/// The accounts with a plain secret or one behind biometry.
pub(crate) fn list(_: &SystemStore, service: &str) -> Result<Vec<String>, Error> {
    let mut out = accounts(&folder(service))?;
    out.extend(accounts(&bio_folder(service))?);
    out.sort();
    out.dedup();
    Ok(out)
}

/// Calls a static method of `Biometrics` (made inside one frame).
fn bio_call<R>(name: &str, signature: &str, ret: Ret, args: impl FnOnce(&Env) -> Result<Vec<Value>, rf_jni::Error>, f: impl FnOnce(&Env, Value) -> R) -> Result<R, Error> {
    let env = env()?;
    let class = class(&env, "Biometrics", &BIOMETRICS)?;
    env.frame(|env| {
        let args = args(env)?;
        // SAFETY: the class's static method with this signature.
        unsafe {
            let m = env.static_method(class, name, signature)?;
            let v = env.call_static(class, m, ret, &args)?;
            Ok(f(env, v))
        }
    })
    .map_err(|e| Error(format!("the Android Keystore cannot use the biometric key: {e}")))
}

/// Removes the key pair of a secret behind biometry (when it fails, the
/// key stays unused).
fn forget(service: &str, account: &str) {
    let alias = bio_alias(service, account);
    let _ = bio_call("forget", "(Ljava/lang/String;)V", Ret::Void, |env| Ok(vec![Value::Object(env.string(&alias))]), |_, _| ());
}

/// A secret behind biometry: the request of `Services::biometric`. It runs
/// on a worker thread.
pub(crate) fn biometric(_: &SystemBiometrics, info: &BiometricInfo) -> Result<BiometricAnswer, Error> {
    // attaches this thread to the VM, and detaches it when it ends
    env()?;
    let (service, account) = (info.service.as_str(), info.account.as_str());
    let (dir, alias, aad) = (bio_folder(service), bio_alias(service, account), aad(service, account));
    let path = dir.join(hex(account));
    match info.op {
        BiometricOp::Status => {
            // the numbers of Biometrics.biometry
            let biometry = rf_jni::call("biometry", "()I", Ret::Int, &[], |_, v| match v {
                Value::Int(4) => Biometry::Fingerprint,
                Value::Int(5) => Biometry::Face,
                Value::Int(6) => Biometry::Iris,
                Value::Int(7) => Biometry::Strong,
                _ => Biometry::None,
            })
            .map_err(|e| Error(format!("cannot ask for the biometry: {e}")))?;
            let saved = path.is_file() && bio_call("usable", "(Ljava/lang/String;)Z", Ret::Bool, |env| Ok(vec![Value::Object(env.string(&alias))]), |_, v| matches!(v, Value::Bool(true)))?;
            Ok(BiometricAnswer::Status(BiometricStatus { biometry, saved }))
        }
        BiometricOp::Set => {
            let secret = info.secret.bytes();
            let sealed = bio_call(
                "seal",
                "(Ljava/lang/String;[B[B)[B",
                Ret::Object,
                |env| Ok(vec![Value::Object(env.string(&alias)), Value::Object(env.bytes(secret)?), Value::Object(env.bytes(&aad)?)]),
                // SAFETY: the method returns a byte[].
                |env, v| match v {
                    Value::Object(o) => unsafe { env.byte_vec(o) },
                    _ => Vec::new(),
                },
            )?;
            write_sealed(&dir, account, &sealed)?;
            // one item per service and account
            remove(&folder(service), account)?;
            Ok(BiometricAnswer::Saved)
        }
        BiometricOp::Get => {
            let sealed = match std::fs::read(&path) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BiometricAnswer::Missing),
                Err(e) => return Err(Error(format!("cannot read {}: {e}", path.display()))),
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let request = rf_jni::request(move |answer| {
                let _ = tx.send(answer);
            });
            let reason = info.reason.as_str();
            let shown = rf_jni::call_built(
                "biometricOpen",
                "(JLjava/lang/String;[B[BLjava/lang/String;)V",
                Ret::Void,
                |env| {
                    let bytes = |b: &[u8]| env.bytes(b).unwrap_or(std::ptr::null_mut());
                    vec![Value::Long(request), Value::Object(env.string(&alias)), Value::Object(bytes(&sealed)), Value::Object(bytes(&aad)), Value::Object(env.string(reason))]
                },
                |_, _| (),
            );
            if let Err(e) = shown {
                rf_jni::answer(request, Err(format!("cannot show the biometric prompt: {e}")));
            }
            // blocks while the system asks the user
            let answer = rx.recv().map_err(|_| Error("the biometric prompt gave no answer".into()))?;
            let mut values = answer.map_err(Error)?;
            match values.first().map(String::as_str) {
                Some("secret") => {
                    let mut text = values.get_mut(1).map(std::mem::take).unwrap_or_default().into_bytes();
                    let bytes = unhex_bytes(&text);
                    wipe(&mut text);
                    bytes.map(|b| BiometricAnswer::Secret(Secret::from(b))).ok_or_else(|| Error("the biometric prompt gave a broken secret".into()))
                }
                Some("cancelled") => Ok(BiometricAnswer::Cancelled),
                Some("missing") => {
                    // the key was made invalid (another face or finger)
                    remove(&dir, account)?;
                    Ok(BiometricAnswer::Missing)
                }
                _ => Err(Error(format!("the biometric prompt gave an unknown answer: {values:?}"))),
            }
        }
        BiometricOp::Delete => {
            let found = remove(&dir, account)?;
            forget(service, account);
            Ok(if found { BiometricAnswer::Deleted } else { BiometricAnswer::Missing })
        }
    }
}

/// Bytes from hex text (Java's answer).
fn unhex_bytes(s: &[u8]) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16);
    s.chunks(2).map(|p| Some((digit(p[0])? * 16 + digit(p[1])?) as u8)).collect()
}
