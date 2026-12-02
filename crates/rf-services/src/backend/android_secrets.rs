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

use crate::Error;
use crate::credentials::SystemStore;
use rf_jni::{Env, JObject, Ret, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

fn env() -> Result<Env, Error> {
    rf_jni::thread_env().ok_or_else(|| Error("no Java VM (not an Android app?)".into()))
}

/// `com.renderfi.Secrets`, loaded once (a global reference kept for ever).
fn class(env: &Env) -> Result<JObject, Error> {
    static CLASS: AtomicUsize = AtomicUsize::new(0);
    let c = CLASS.load(Ordering::Acquire);
    if c != 0 {
        return Ok(c as JObject);
    }
    let class = rf_jni::app_class(env, "com.renderfi.Secrets").map_err(|e| Error(format!("{e} (is Secrets.java in the APK?)")))?;
    let raw = class.get();
    match CLASS.compare_exchange(0, raw as usize, Ordering::AcqRel, Ordering::Acquire) {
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
    let class = class(&env)?;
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

/// The additional data of a sealed secret: its names.
fn aad(service: &str, account: &str) -> Vec<u8> {
    format!("{service}\0{account}").into_bytes()
}

pub(crate) fn set(_: &SystemStore, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    let sealed = crypt("seal", secret, &aad(service, account))?;
    let dir = folder(service);
    std::fs::create_dir_all(&dir).map_err(|e| Error(format!("cannot make {}: {e}", dir.display())))?;
    // write a new file, then rename it over the old one
    let path = dir.join(hex(account));
    let tmp = dir.join(format!(".{}.new", hex(account)));
    std::fs::write(&tmp, &sealed).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| Error(format!("cannot write {}: {e}", path.display())))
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

pub(crate) fn delete(_: &SystemStore, service: &str, account: &str) -> Result<bool, Error> {
    let dir = folder(service);
    let path = dir.join(hex(account));
    match std::fs::remove_file(&path) {
        Ok(()) => {
            // (the folder goes when it is empty; else this fails, which is fine)
            let _ = std::fs::remove_dir(&dir);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error(format!("cannot remove {}: {e}", path.display()))),
    }
}

pub(crate) fn list(_: &SystemStore, service: &str) -> Result<Vec<String>, Error> {
    let dir = folder(service);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error(format!("cannot read {}: {e}", dir.display()))),
    };
    let mut out: Vec<String> = entries.flatten().filter_map(|e| e.file_name().to_str().and_then(unhex)).collect();
    out.sort();
    Ok(out)
}
