//! The credential functions: rfSetCredential, rfGetCredential,
//! rfRemoveCredential, rfListCredentials. They need no context: the store
//! is the system's (rf-services' `credentials::SystemStore`) or one
//! memory store of the process (tests). The answers stay in buffers of the
//! calling thread until the next call; the secret's buffer is overwritten
//! with zeros first.

use crate::generated::*;
use crate::{fail, guard, null_arg, str_arg};
use rf_services::credentials::{Kind, SystemStore};
use rf_services::{MemoryStore, SecretStore};
use std::cell::RefCell;
use std::ffi::c_char;
use std::sync::OnceLock;

thread_local! {
    /// The secret of the last rfGetCredential of this thread.
    static SECRET: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The accounts of the last rfListCredentials of this thread.
    static ACCOUNTS: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The memory store of the process (RF_CREDENTIAL_STORE_MEMORY).
fn memory() -> &'static MemoryStore {
    static STORE: OnceLock<MemoryStore> = OnceLock::new();
    STORE.get_or_init(MemoryStore::new)
}

/// What an RfCredentialInfo names: the store and the service and account.
struct Named {
    system: Option<SystemStore>,
    service: String,
    account: String,
}

impl Named {
    fn store(&self) -> &dyn SecretStore {
        match &self.system {
            Some(s) => s,
            None => memory(),
        }
    }
}

fn read(f: &str, info: *const RfCredentialInfo) -> Result<Named, RfResult> {
    // SAFETY: NULL or a caller's struct.
    let Some(i) = (unsafe { info.as_ref() }) else { return Err(null_arg("pInfo")) };
    if i.sType != RF_STRUCTURE_TYPE_CREDENTIAL_INFO {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{f}: pInfo->sType must be RF_STRUCTURE_TYPE_CREDENTIAL_INFO")));
    }
    let text = |p: *const c_char, n: usize, what: &str| -> Result<String, RfResult> {
        // SAFETY: a caller's string of n bytes, or NULL with 0.
        match unsafe { str_arg(p, n) } {
            Some(s) if !s.contains('\0') => Ok(s.to_string()),
            _ => Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{f}: pInfo->{what} is not valid text: NULL with a length above 0, not UTF-8, or with a NUL character"))),
        }
    };
    let service = text(i.service, i.serviceLength, "service")?;
    if service.is_empty() {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{f}: pInfo->service is empty: name what the secret is for, like the app's id 'org.example.Notes'")));
    }
    let account = text(i.account, i.accountLength, "account")?;
    let label = text(i.label, i.labelLength, "label")?;
    let access_group = text(i.accessGroup, i.accessGroupLength, "accessGroup")?;
    let kind = match i.kind {
        RF_CREDENTIAL_KIND_APP => Kind::App,
        RF_CREDENTIAL_KIND_WEB => Kind::Web,
        k => return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{f}: pInfo->kind {k} is not an RfCredentialKind (APP or WEB)"))),
    };
    let system = match i.store {
        RF_CREDENTIAL_STORE_SYSTEM => Some(SystemStore { kind, label, access_group, ..SystemStore::new() }),
        RF_CREDENTIAL_STORE_MEMORY => None,
        s => return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{f}: pInfo->store {s} is not an RfCredentialStore (SYSTEM or MEMORY)"))),
    };
    Ok(Named { system, service, account })
}

fn io(f: &str, e: rf_services::Error) -> RfResult {
    fail(RF_ERROR_IO, format!("{f}: {e}"))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetCredential(pInfo: *const RfCredentialInfo, pSecret: *const u8, secretLength: usize) -> RfResult {
    guard(|| {
        let n = match read("rfSetCredential", pInfo) {
            Ok(n) => n,
            Err(r) => return r,
        };
        let secret = if pSecret.is_null() {
            if secretLength > 0 {
                return null_arg("pSecret");
            }
            &[][..]
        } else {
            // SAFETY: the caller's secretLength bytes.
            unsafe { std::slice::from_raw_parts(pSecret, secretLength) }
        };
        match n.store().set(&n.service, &n.account, secret) {
            Ok(()) => RF_SUCCESS,
            Err(e) => io("rfSetCredential", e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetCredential(pInfo: *const RfCredentialInfo, ppSecret: *mut *const u8, pSecretLength: *mut usize) -> RfResult {
    guard(|| {
        if ppSecret.is_null() || pSecretLength.is_null() {
            return null_arg("ppSecret or pSecretLength");
        }
        let n = match read("rfGetCredential", pInfo) {
            Ok(n) => n,
            Err(r) => return r,
        };
        let got = n.store().get(&n.service, &n.account);
        SECRET.with(|keep| {
            let mut keep = keep.borrow_mut();
            wipe(&mut keep);
            match got {
                Ok(Some(bytes)) => {
                    *keep = bytes;
                    // SAFETY: the caller's out pointers, checked above.
                    unsafe {
                        *ppSecret = keep.as_ptr();
                        *pSecretLength = keep.len();
                    }
                    RF_SUCCESS
                }
                Ok(None) => {
                    // SAFETY: as above.
                    unsafe {
                        *ppSecret = keep.as_ptr();
                        *pSecretLength = 0;
                    }
                    RF_EMPTY
                }
                Err(e) => io("rfGetCredential", e),
            }
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRemoveCredential(pInfo: *const RfCredentialInfo) -> RfResult {
    guard(|| {
        let n = match read("rfRemoveCredential", pInfo) {
            Ok(n) => n,
            Err(r) => return r,
        };
        match n.store().delete(&n.service, &n.account) {
            Ok(true) => RF_SUCCESS,
            Ok(false) => RF_EMPTY,
            Err(e) => io("rfRemoveCredential", e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfListCredentials(pInfo: *const RfCredentialInfo, pAccounts: *mut *const c_char, pAccountsLength: *mut usize) -> RfResult {
    guard(|| {
        if pAccounts.is_null() || pAccountsLength.is_null() {
            return null_arg("pAccounts or pAccountsLength");
        }
        let n = match read("rfListCredentials", pInfo) {
            Ok(n) => n,
            Err(r) => return r,
        };
        match n.store().list(&n.service) {
            Ok(accounts) => ACCOUNTS.with(|keep| {
                let mut keep = keep.borrow_mut();
                *keep = accounts.join("\n");
                // SAFETY: the caller's out pointers, checked above.
                unsafe {
                    *pAccounts = keep.as_ptr().cast();
                    *pAccountsLength = keep.len();
                }
                RF_SUCCESS
            }),
            Err(e) => io("rfListCredentials", e),
        }
    })
}

/// Overwrites the bytes with zeros, then empties the vector.
fn wipe(v: &mut Vec<u8>) {
    rf_services::wipe(v);
    v.clear();
}
