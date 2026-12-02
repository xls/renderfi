//! The user's languages and regional format, as the system has them.
//!
//! Systems keep two settings, and so does this module:
//!
//! - the **languages** of the UI, in the order the user likes them
//!   (`de-AT`, `de`, `en`): the app shows the first one it has texts for;
//! - the **regional format** (`de-AT`): how numbers, dates and money are
//!   written. It can be another locale than the language (English menus
//!   with German dates).
//!
//! | system | languages | regional format |
//! |---|---|---|
//! | Linux, BSD | `LANGUAGE` (a list), else `LC_ALL`, `LC_MESSAGES`, `LANG` | `LC_ALL`, `LC_TIME`, `LC_NUMERIC`, `LANG` |
//! | Windows | `GetUserPreferredUILanguages` | `GetUserDefaultLocaleName` |
//! | macOS | `CFLocaleCopyPreferredLanguages` | `CFLocaleCopyCurrent` |
//! | the web | `navigator.languages` | `navigator.language` |
//!
//! POSIX names are turned into BCP 47 tags (`de_AT.UTF-8@euro` is
//! `de-AT`). When the user changes the setting while the app runs
//! (Windows `WM_SETTINGCHANGE`, macOS
//! `NSCurrentLocaleDidChangeNotification`, the page's `languagechange`),
//! [`locales_serial`] counts up; rf-app gives the new values to the UI.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// The user's languages and regional format.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemLocales {
    /// BCP 47 tags, the one the user likes best first. Empty when the system says nothing.
    pub languages: Vec<String>,
    /// The regional format (BCP 47). Empty when the system says nothing.
    pub format: String,
}

static SERIAL: AtomicU64 = AtomicU64::new(0);
/// A headless backend runs: the system has no locales unless a test injects them
/// (so tests give the same results on every machine).
static HEADLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A headless backend started.
pub(crate) fn set_headless() {
    HEADLESS.store(true, Ordering::Release);
}
/// What the headless backend pretends the system has.
static INJECTED: Mutex<Option<SystemLocales>> = Mutex::new(None);

/// A number that changes when the system's locales change.
pub fn locales_serial() -> u64 {
    SERIAL.load(Ordering::Acquire)
}

/// The settings may have changed: the next reader looks again.
pub(crate) fn changed() {
    SERIAL.fetch_add(1, Ordering::AcqRel);
}

/// Pretend the system has these locales (the headless backend; `None`: the real ones again).
pub(crate) fn inject(locales: Option<SystemLocales>) {
    *INJECTED.lock().unwrap_or_else(|e| e.into_inner()) = locales;
    changed();
}

/// The user's languages and regional format now.
pub fn system_locales() -> SystemLocales {
    if let Some(l) = INJECTED.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return l;
    }
    if HEADLESS.load(Ordering::Acquire) {
        return SystemLocales::default();
    }
    let mut l = os::read();
    l.languages.dedup();
    l
}

/// A POSIX locale name as a BCP 47 tag: `de_AT.UTF-8@euro` -> `de-AT`,
/// `sr_RS@latin` -> `sr-Latn-RS`, `pt_BR` -> `pt-BR`. None for `C`,
/// `POSIX` and names that are not locales.
pub fn posix_to_bcp47(name: &str) -> Option<String> {
    let name = name.trim();
    let (base, modifier) = match name.split_once('@') {
        Some((b, m)) => (b, Some(m)),
        None => (name, None),
    };
    let base = base.split('.').next().unwrap_or("");
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    let mut parts = base.split(['_', '-']);
    let lang = parts.next()?.to_ascii_lowercase();
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let mut out = lang;
    let script = match modifier {
        Some("latin") => Some("Latn"),
        Some("cyrillic") => Some("Cyrl"),
        Some("devanagari") => Some("Deva"),
        _ => None,
    };
    let mut rest: Vec<String> = parts.map(str::to_string).collect();
    if let Some(s) = script {
        rest.insert(0, s.to_string());
    }
    for p in rest {
        out.push('-');
        if p.len() == 4 {
            let mut s = p.to_ascii_lowercase();
            s[..1].make_ascii_uppercase();
            out.push_str(&s);
        } else {
            out.push_str(&p.to_ascii_uppercase());
        }
    }
    Some(out)
}

/// The locales from POSIX environment variables (a function of the
/// variables, so tests can give their own).
pub fn from_posix_env(get: impl Fn(&str) -> Option<String>) -> SystemLocales {
    let first = |names: &[&str]| names.iter().find_map(|n| get(n).filter(|v| !v.is_empty()));
    let messages = first(&["LC_ALL", "LC_MESSAGES", "LANG"]);
    let mut languages: Vec<String> = Vec::new();
    // LANGUAGE counts only when the locale is not C (as in gettext)
    if messages.as_deref().and_then(posix_to_bcp47).is_some()
        && let Some(list) = get("LANGUAGE")
    {
        languages.extend(list.split(':').filter_map(posix_to_bcp47));
    }
    if let Some(m) = messages.as_deref().and_then(posix_to_bcp47)
        && !languages.contains(&m)
    {
        languages.push(m);
    }
    let format = first(&["LC_ALL", "LC_TIME", "LC_NUMERIC", "LANG"]).as_deref().and_then(posix_to_bcp47).unwrap_or_default();
    SystemLocales { languages, format }
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android", target_arch = "wasm32")))]
mod os {
    pub fn read() -> super::SystemLocales {
        super::from_posix_env(rf_util::env::raw)
    }
}

#[cfg(windows)]
mod os {
    #![allow(non_snake_case)]
    use super::SystemLocales;

    const MUI_LANGUAGE_NAME: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, buffer: *mut u16, len: *mut u32) -> i32;
        fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
    }

    pub fn read() -> SystemLocales {
        let mut languages = Vec::new();
        let (mut count, mut len) = (0u32, 0u32);
        // SAFETY: a first call with no buffer asks for the length
        if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut len) } != 0 && len > 0 {
            let mut buf = vec![0u16; len as usize];
            // SAFETY: the buffer holds `len` UTF-16 units
            if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len) } != 0 {
                for part in buf.split(|&c| c == 0).filter(|p| !p.is_empty()) {
                    languages.push(String::from_utf16_lossy(part));
                }
            }
        }
        let mut name = [0u16; 85];
        // SAFETY: the buffer holds 85 units (LOCALE_NAME_MAX_LENGTH)
        let n = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
        let format = if n > 1 { String::from_utf16_lossy(&name[..n as usize - 1]) } else { String::new() };
        SystemLocales { languages, format }
    }
}

// macOS and iOS: CoreFoundation
#[cfg(target_vendor = "apple")]
mod os {
    use super::SystemLocales;
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> CFTypeRef;
        fn CFLocaleCopyCurrent() -> CFTypeRef;
        fn CFLocaleGetIdentifier(locale: CFTypeRef) -> CFTypeRef;
        fn CFArrayGetCount(array: CFTypeRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFTypeRef, i: isize) -> CFTypeRef;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut u8, len: isize, encoding: u32) -> u8;
        fn CFRelease(obj: CFTypeRef);
        fn CFNotificationCenterGetLocalCenter() -> CFTypeRef;
        fn CFNotificationCenterAddObserver(center: CFTypeRef, observer: *const c_void, callback: extern "C" fn(CFTypeRef, *const c_void, CFTypeRef, *const c_void, CFTypeRef), name: CFTypeRef, object: *const c_void, behavior: isize);
        static kCFLocaleCurrentLocaleDidChangeNotification: CFTypeRef;
    }

    const UTF8: u32 = 0x0800_0100;

    fn text(s: CFTypeRef) -> Option<String> {
        let mut buf = [0u8; 128];
        // SAFETY: s is a CFString; the buffer is writable for its length
        if s.is_null() || unsafe { CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8) } == 0 {
            return None;
        }
        let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        std::str::from_utf8(&buf[..n]).ok().map(str::to_string)
    }

    /// `en_US@rg=dezzzz` -> `en-US` (the region override of the format is
    /// a newer setting; its language is the one of the identifier).
    fn identifier_to_tag(id: &str) -> Option<String> {
        let base = id.split('@').next().unwrap_or(id);
        super::posix_to_bcp47(base).or_else(|| (!base.is_empty()).then(|| base.replace('_', "-")))
    }

    extern "C" fn on_change(_: CFTypeRef, _: *const c_void, _: CFTypeRef, _: *const c_void, _: CFTypeRef) {
        super::changed();
    }

    pub fn watch() {
        // SAFETY: public CoreFoundation API; the callback lives for the whole program
        unsafe { CFNotificationCenterAddObserver(CFNotificationCenterGetLocalCenter(), std::ptr::null(), on_change, kCFLocaleCurrentLocaleDidChangeNotification, std::ptr::null(), 4) };
    }

    pub fn read() -> SystemLocales {
        let mut languages = Vec::new();
        // SAFETY: Copy functions return owned objects, released below
        unsafe {
            let list = CFLocaleCopyPreferredLanguages();
            if !list.is_null() {
                for i in 0..CFArrayGetCount(list) {
                    if let Some(t) = text(CFArrayGetValueAtIndex(list, i)) {
                        languages.push(t);
                    }
                }
                CFRelease(list);
            }
        }
        // SAFETY: as above; the identifier is owned by the locale
        let format = unsafe {
            let loc = CFLocaleCopyCurrent();
            let id = if loc.is_null() { None } else { text(CFLocaleGetIdentifier(loc)) };
            if !loc.is_null() {
                CFRelease(loc);
            }
            id.and_then(|i| identifier_to_tag(&i)).unwrap_or_default()
        };
        SystemLocales { languages, format }
    }
}

#[cfg(target_arch = "wasm32")]
mod os {
    use super::SystemLocales;

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        /// `navigator.languages` joined with commas, into `buf`; gives the length.
        fn rf_locale_list(buf: *mut u8, cap: usize) -> usize;
    }

    /// The page's loader calls this on the `languagechange` event.
    #[unsafe(no_mangle)]
    pub extern "C" fn rf_locale_changed() {
        super::changed();
    }

    pub fn read() -> SystemLocales {
        let mut buf = [0u8; 512];
        // SAFETY: the buffer is writable for its length
        let n = unsafe { rf_locale_list(buf.as_mut_ptr(), buf.len()) }.min(buf.len());
        let list = std::str::from_utf8(&buf[..n]).unwrap_or("");
        let languages: Vec<String> = list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
        let format = languages.first().cloned().unwrap_or_default();
        SystemLocales { languages, format }
    }
}

// Android: the activity's LocaleList (Java); the platform layer calls
// `changed` when the configuration changes
#[cfg(target_os = "android")]
mod os {
    use super::SystemLocales;

    pub fn read() -> SystemLocales {
        // "en-US,de-DE|en-US": the languages, then the regional format
        let text = rf_jni::call("localeTags", "()Ljava/lang/String;", rf_jni::Ret::Object, &[], |env, v| match v {
            // SAFETY: the method returns a String or null.
            rf_jni::Value::Object(o) if !o.is_null() => unsafe { env.text(o) },
            _ => String::new(),
        });
        let text = text.unwrap_or_default();
        let (languages, format) = text.split_once('|').unwrap_or((text.as_str(), ""));
        SystemLocales {
            languages: languages.split(',').map(str::trim).filter(|t| !t.is_empty() && *t != "und").map(str::to_string).collect(),
            format: format.trim().to_string(),
        }
    }
}

/// Start listening for changes of the setting (macOS and iOS; the others
/// need no start).
pub(crate) fn watch() {
    #[cfg(target_vendor = "apple")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(os::watch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_names() {
        assert_eq!(posix_to_bcp47("de_AT.UTF-8@euro").as_deref(), Some("de-AT"));
        assert_eq!(posix_to_bcp47("en_US.UTF-8").as_deref(), Some("en-US"));
        assert_eq!(posix_to_bcp47("pt_BR").as_deref(), Some("pt-BR"));
        assert_eq!(posix_to_bcp47("sr_RS@latin").as_deref(), Some("sr-Latn-RS"));
        assert_eq!(posix_to_bcp47("zh_Hant_TW").as_deref(), Some("zh-Hant-TW"));
        assert_eq!(posix_to_bcp47("fr").as_deref(), Some("fr"));
        assert_eq!(posix_to_bcp47("C"), None);
        assert_eq!(posix_to_bcp47("C.UTF-8"), None);
        assert_eq!(posix_to_bcp47("POSIX"), None);
        assert_eq!(posix_to_bcp47(""), None);
    }

    #[test]
    fn posix_variables() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |n: &str| pairs.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string());
        let l = from_posix_env(env(&[("LANG", "de_AT.UTF-8"), ("LANGUAGE", "de_AT:de:en"), ("LC_TIME", "en_GB.UTF-8")]));
        assert_eq!(l.languages, ["de-AT", "de", "en"]);
        assert_eq!(l.format, "en-GB");
        let l = from_posix_env(env(&[("LANG", "fr_CA.UTF-8")]));
        assert_eq!(l, SystemLocales { languages: vec!["fr-CA".into()], format: "fr-CA".into() });
        // LC_ALL wins over everything; LANGUAGE is ignored under C
        let l = from_posix_env(env(&[("LC_ALL", "C"), ("LANGUAGE", "de"), ("LANG", "en_US.UTF-8")]));
        assert_eq!(l, SystemLocales::default());
        let l = from_posix_env(env(&[("LC_MESSAGES", "es_MX.UTF-8"), ("LC_NUMERIC", "de_DE.UTF-8")]));
        assert_eq!(l.languages, ["es-MX"]);
        assert_eq!(l.format, "de-DE");
    }
}
