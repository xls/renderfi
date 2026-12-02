//! Windows: secrets in the Credential Manager (`CredWriteW`, `CredReadW`,
//! `CredDeleteW`, `CredEnumerateW`), as generic credentials of the user,
//! kept on this computer (`CRED_PERSIST_LOCAL_MACHINE`: not roamed). The
//! Credential Manager in the Control Panel shows them under "Windows
//! Credentials".
//!
//! The target name is `<service>/<account>`; in the service `%`, `/` and
//! `*` are written `%25`, `%2F` and `%2A`, so a list (`<service>/*`)
//! finds the accounts of one service only. The user name is the account,
//! the comment the label. Windows keeps at most 2560 bytes of secret.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use super::ffi::{BOOL, GetLastError, PCWSTR, from_wide, wide};
use crate::Error;
use crate::credentials::SystemStore;
use std::ffi::c_void;
use std::ptr::null_mut;

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: u32 = 1168;
/// `CRED_MAX_CREDENTIAL_BLOB_SIZE`.
const MAX_SECRET: usize = 5 * 512;

#[repr(C)]
struct CREDENTIALW {
    Flags: u32,
    Type: u32,
    TargetName: *mut u16,
    Comment: *mut u16,
    LastWritten: [u32; 2],
    CredentialBlobSize: u32,
    CredentialBlob: *mut u8,
    Persist: u32,
    AttributeCount: u32,
    Attributes: *mut c_void,
    TargetAlias: *mut u16,
    UserName: *mut u16,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> BOOL;
    fn CredReadW(target: PCWSTR, kind: u32, flags: u32, credential: *mut *mut CREDENTIALW) -> BOOL;
    fn CredDeleteW(target: PCWSTR, kind: u32, flags: u32) -> BOOL;
    fn CredEnumerateW(filter: PCWSTR, flags: u32, count: *mut u32, credentials: *mut *mut *mut CREDENTIALW) -> BOOL;
    fn CredFree(buffer: *mut c_void);
}

/// The service as the first part of a target name.
fn prefix(service: &str) -> String {
    let mut out = String::with_capacity(service.len() + 1);
    for ch in service.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '/' => out.push_str("%2F"),
            '*' => out.push_str("%2A"),
            _ => out.push(ch),
        }
    }
    out.push('/');
    out
}

fn target(service: &str, account: &str) -> Vec<u16> {
    wide(format!("{}{account}", prefix(service)))
}

fn last_error(what: &str) -> Error {
    // SAFETY: plain call.
    let code = unsafe { GetLastError() };
    Error(format!("the Credential Manager cannot {what} (error {code})"))
}

pub(crate) fn set(o: &SystemStore, service: &str, account: &str, secret: &[u8]) -> Result<(), Error> {
    if secret.len() > MAX_SECRET {
        return Err(Error(format!("the Credential Manager keeps at most {MAX_SECRET} bytes of secret, not {}", secret.len())));
    }
    let mut target = target(service, account);
    let mut user = wide(account);
    let mut comment = wide(if o.label.is_empty() { service } else { &o.label });
    let c = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: comment.as_mut_ptr(),
        LastWritten: [0; 2],
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: user.as_mut_ptr(),
    };
    // SAFETY: every pointer of `c` lives until the call returns; Windows
    // copies what it keeps.
    if unsafe { CredWriteW(&c, 0) } == 0 {
        return Err(last_error("store the secret"));
    }
    Ok(())
}

pub(crate) fn get(_: &SystemStore, service: &str, account: &str) -> Result<Option<Vec<u8>>, Error> {
    let target = target(service, account);
    let mut c = null_mut();
    // SAFETY: `target` is a terminated string; `c` is freed with CredFree.
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND { Ok(None) } else { Err(last_error("read the secret")) };
        }
        let blob = &*c;
        let bytes = if blob.CredentialBlob.is_null() { Vec::new() } else { std::slice::from_raw_parts(blob.CredentialBlob, blob.CredentialBlobSize as usize).to_vec() };
        CredFree(c.cast());
        Ok(Some(bytes))
    }
}

pub(crate) fn delete(_: &SystemStore, service: &str, account: &str) -> Result<bool, Error> {
    let target = target(service, account);
    // SAFETY: `target` is a terminated string.
    unsafe {
        if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND { Ok(false) } else { Err(last_error("remove the secret")) };
        }
    }
    Ok(true)
}

pub(crate) fn list(_: &SystemStore, service: &str) -> Result<Vec<String>, Error> {
    let prefix = prefix(service);
    let filter = wide(format!("{prefix}*"));
    let (mut count, mut items) = (0u32, null_mut());
    let mut out = Vec::new();
    // SAFETY: `filter` is a terminated string; the array and its
    // credentials are one buffer, freed with CredFree.
    unsafe {
        if CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut items) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND { Ok(out) } else { Err(last_error("list the secrets")) };
        }
        for i in 0..count as usize {
            let c = &**items.add(i);
            if c.Type != CRED_TYPE_GENERIC || c.TargetName.is_null() {
                continue;
            }
            let name = from_wide(c.TargetName).to_string_lossy().into_owned();
            if let Some(account) = name.strip_prefix(&prefix) {
                out.push(account.to_string());
            }
        }
        CredFree(items.cast());
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::prefix;

    #[test]
    fn a_service_cannot_reach_into_another() {
        assert_eq!(prefix("example.com"), "example.com/");
        assert_eq!(prefix("a/b"), "a%2Fb/");
        assert_eq!(prefix("50%*"), "50%25%2A/");
    }
}
