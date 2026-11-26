//! Windows: URL schemes and file types in the registry, for the current
//! user (`HKEY_CURRENT_USER\Software\Classes`; no administrator needed).
//!
//! ```text
//! Software\Classes\notes                       (default) = "URL:Notes"
//!                                              URL Protocol = ""
//! Software\Classes\notes\DefaultIcon           (default) = "C:\...\notes.exe,0"
//! Software\Classes\notes\shell\open\command    (default) = "\"C:\...\notes.exe\" \"%1\""
//! Software\Classes\org.example.Notes           (the ProgID: same keys, no URL Protocol)
//! Software\Classes\.note                       (default) = "org.example.Notes"
//! Software\Classes\.note\OpenWithProgids       org.example.Notes = ""
//! ```

use super::ffi::*;
use crate::{Error, Registration};

fn status(code: i32, what: &str) -> Result<(), Error> {
    if code == 0 { Ok(()) } else { Err(Error(format!("{what}: {}", std::io::Error::from_raw_os_error(code)))) }
}

/// Sets a string value (`name` None: the key's default value).
fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), Error> {
    let mut h: HKEY = 0;
    // SAFETY: zero-terminated strings and a valid out pointer.
    status(unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, wide(key).as_ptr(), 0, std::ptr::null_mut(), 0, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) }, key)?;
    let data = wide(value);
    let name = name.map(wide);
    // SAFETY: an open key; the data is UTF-16 with its trailing zero.
    let r = unsafe { RegSetValueExW(h, name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) };
    // SAFETY: an open key
    unsafe { RegCloseKey(h) };
    status(r, key)
}

/// Reads a string value; None when it is not there.
fn get(key: &str, name: Option<&str>) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let name = name.map(wide);
    // SAFETY: valid strings and a buffer of `size` bytes.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    // SAFETY: the value is zero-terminated
    (r == 0).then(|| unsafe { from_wide(buf.as_ptr()) }.to_string_lossy().into_owned())
}

fn delete_tree(key: &str) -> Result<(), Error> {
    // SAFETY: a zero-terminated string
    let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
    if r == ERROR_FILE_NOT_FOUND { Ok(()) } else { status(r, key) }
}

fn delete_value(key: &str, name: Option<&str>) {
    let name = name.map(wide);
    // SAFETY: zero-terminated strings
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr())) };
}

/// The keys that start the program: `DefaultIcon` and `shell\open\command`.
fn command_keys(key: &str, exe: &str) -> Result<(), Error> {
    set(&format!(r"{key}\DefaultIcon"), None, &format!("{exe},0"))?;
    set(&format!(r"{key}\shell\open\command"), None, &format!("\"{exe}\" \"%1\""))
}

pub(crate) fn run(r: &Registration, install: bool) -> Result<(), Error> {
    let exe = r.program()?.to_string_lossy().into_owned();
    let classes = r"Software\Classes";
    let prog_id = format!(r"{classes}\{}", r.app_id);
    for s in &r.schemes {
        let key = format!(r"{classes}\{s}");
        if install {
            set(&key, None, &format!("URL:{}", r.name))?;
            set(&key, Some("URL Protocol"), "")?;
            command_keys(&key, &exe)?;
        } else {
            delete_tree(&key)?;
        }
    }
    if !r.file_types.is_empty() {
        if install {
            set(&prog_id, None, &r.name)?;
            command_keys(&prog_id, &exe)?;
        } else {
            delete_tree(&prog_id)?;
        }
    }
    for e in r.file_types.iter().flat_map(|t| &t.extensions) {
        let key = format!(r"{classes}\.{e}");
        if install {
            set(&key, None, &r.app_id)?;
            set(&format!(r"{key}\OpenWithProgids"), Some(&r.app_id), "")?;
        } else {
            delete_value(&format!(r"{key}\OpenWithProgids"), Some(&r.app_id));
            // the default only when it is still ours
            if get(&key, None).as_deref() == Some(r.app_id.as_str()) {
                delete_value(&key, None);
            }
        }
    }
    // tell Explorer
    // SAFETY: no items for this event
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    Ok(())
}
