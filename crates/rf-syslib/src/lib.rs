//! One way to reach optional system libraries.
//!
//! Every optional system library is used through a table of C function
//! pointers. The table is filled in one of two ways:
//!
//! - **dynamic**: the library is opened at run time (dlopen on Unix and
//!   Apple, LoadLibraryW on Windows). A missing library is a normal error,
//!   so the program still starts.
//! - **linked**: the functions come from a normal `extern "C"` block, so
//!   the library is linked at build time (static or shared). No dlopen.
//!
//! The [`syslib!`] macro makes the table and both loaders from one list of
//! signatures. A cfg predicate of the *calling* crate (usually a cargo
//! feature) picks the mode. Code that uses the table is the same in both
//! modes:
//!
//! ```ignore
//! use std::ffi::{c_char, c_int, c_void};
//!
//! rf_syslib::syslib! {
//!     /// libcurl's easy interface.
//!     pub struct Curl {
//!         dynamic: ["libcurl.so.4", "libcurl.so"],
//!         linked_if: feature = "curl-static",
//!         link: "curl", // optional; leave out when build.rs prints link lines
//!         fn curl_easy_init() -> *mut c_void;
//!         fn curl_easy_setopt(h: *mut c_void, opt: c_int, ...) -> c_int;
//!     }
//! }
//!
//! let curl = Curl::get()?; // &'static Curl, loaded once
//! let h = unsafe { (curl.curl_easy_init)() };
//! ```
//!
//! Rules for the list:
//! - Parameters need names (`h: *mut c_void`), as in any `extern` block.
//! - C variadics (`...`) work.
//! - All functions use the C ABI.
//! - The types are trusted. They must match the C headers.
//!
//! Libraries are never closed. A table lives for the whole process, so its
//! function pointers are always valid.
//!
//! # Moving Vulkan, Wayland and X11 onto this crate
//!
//! Today `rf-vulkan/src/loader.rs` and `rf-platform/src/backend/linux_sys.rs`
//! each have their own dlopen code. `linux_sys.rs` already has a `dylib!`
//! macro of the same shape. Moving means: replace `dylib!` with `syslib!`
//! (add parameter names, add `dynamic:` names and a `linked_if:` feature
//! such as `wayland-linked`), and replace `Xlib::load(names)` with
//! `Xlib::get()`. Wayland also reads data symbols (`wl_*_interface`
//! tables). In dynamic mode they come from [`Library::open`] and
//! [`Library::sym`]; in linked mode from an `extern { static ... }` block.
//! Vulkan only needs one function, `vkGetInstanceProcAddr`; everything else
//! is loaded through it, so its table is a single entry and the rest of
//! `rf-vulkan` does not change. Both loaders then drop their own
//! dlopen/LoadLibrary code.

use std::ffi::{CString, c_void};

/// An open system library. It is never closed.
#[derive(Clone, Copy, Debug)]
pub struct Library {
    handle: *mut c_void,
    name: &'static str,
}

// SAFETY: the handle is only an address. dlsym and GetProcAddress may be
// called from any thread.
unsafe impl Send for Library {}
unsafe impl Sync for Library {}

impl Library {
    /// Opens the first library of `names` that loads.
    pub fn open(names: &[&'static str]) -> Result<Library, String> {
        let mut reason = String::from("not found");
        for &name in names {
            match sys::open(name) {
                Ok(handle) => return Ok(Library { handle, name }),
                Err(r) => reason = r,
            }
        }
        Err(format!("cannot load {} ({reason})", names.join(" or ")))
    }

    /// The name this library was opened with.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The address of a symbol (function or data). Never null.
    pub fn sym(&self, name: &str) -> Result<*mut c_void, String> {
        let c = CString::new(name).map_err(|_| format!("bad symbol name {name:?}"))?;
        let p = sys::sym(self.handle, &c);
        if p.is_null() {
            return Err(format!("{} has no symbol {name} (library too old?)", self.name));
        }
        Ok(p)
    }
}

/// A library file opened by its path: a plugin. Like [`Library`] it is
/// never closed, because other threads may still run its code; a newer
/// build of the file is opened from another path (a copy) instead.
#[derive(Debug)]
pub struct DynLib {
    handle: *mut c_void,
    path: String,
}

// SAFETY: as for `Library`.
unsafe impl Send for DynLib {}
unsafe impl Sync for DynLib {}

impl DynLib {
    /// Opens a library file by its path.
    pub fn open(path: &std::path::Path) -> Result<DynLib, String> {
        let name = path.to_str().ok_or_else(|| format!("{} is not a UTF-8 path", path.display()))?;
        let handle = sys::open(name).map_err(|r| format!("cannot load {name} ({r})"))?;
        Ok(DynLib { handle, path: name.to_string() })
    }

    /// The path it was opened from.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The address of a symbol, or `None` when the library has none.
    pub fn sym(&self, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        let p = sys::sym(self.handle, &c);
        (!p.is_null()).then_some(p)
    }
}

#[cfg(unix)]
mod sys {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    const RTLD_NOW: c_int = 2;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *mut c_char;
    }

    pub fn open(name: &str) -> Result<*mut c_void, String> {
        let c = CString::new(name).map_err(|_| format!("bad library name {name:?}"))?;
        // SAFETY: `c` is a valid C string.
        let handle = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
        if !handle.is_null() {
            return Ok(handle);
        }
        // SAFETY: dlerror returns null or a C string valid until the next
        // dl* call on this thread. We copy it at once.
        let msg = unsafe { dlerror() };
        if msg.is_null() {
            return Err("not found".into());
        }
        Err(unsafe { CStr::from_ptr(msg) }.to_string_lossy().into_owned())
    }

    pub fn sym(handle: *mut c_void, name: &CStr) -> *mut c_void {
        // SAFETY: the handle came from dlopen and is never closed.
        unsafe { dlsym(handle, name.as_ptr()) }
    }
}

/// Systems with no libraries to load at run time (the web): every open fails.
#[cfg(not(any(unix, windows)))]
mod sys {
    use std::ffi::{CStr, c_void};

    pub fn open(_name: &str) -> Result<*mut c_void, String> {
        Err("this system has no libraries to load".into())
    }

    pub fn sym(_handle: *mut c_void, _name: &CStr) -> *mut c_void {
        std::ptr::null_mut()
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::{CStr, c_char, c_void};

    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    pub fn open(name: &str) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `wide` is a valid, null-ended UTF-16 string.
        let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
        if handle.is_null() {
            // SAFETY: no needs.
            return Err(format!("error {}", unsafe { GetLastError() }));
        }
        Ok(handle)
    }

    pub fn sym(handle: *mut c_void, name: &CStr) -> *mut c_void {
        // SAFETY: the handle came from LoadLibraryW and is never freed.
        unsafe { GetProcAddress(handle, name.as_ptr()) }
    }
}

#[doc(hidden)]
pub mod __private {
    pub use std::sync::OnceLock;
}

/// Makes a table of C functions and a `get()` that fills it once.
///
/// See the [crate docs](crate) for the syntax. The table type gets one
/// public field per function and
/// `pub fn get() -> Result<&'static Self, String>`. The error is cached too.
///
/// `linked_if` is a cfg predicate. When it is true, the functions come
/// from an `extern "C"` block (with `#[link(name = ...)]` when `link` is
/// given). When it is false or left out, the library is opened at run time
/// from the `dynamic` names.
#[macro_export]
macro_rules! syslib {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            dynamic: [$($lib:literal),+ $(,)?],
            $(linked_if: $cfg:meta,)?
            $(link: $link:literal,)?
            $($(#[$fmeta:meta])* fn $f:ident($($args:tt)*) $(-> $ret:ty)?;)*
        }
    ) => {
        $(#[$meta])*
        #[allow(non_snake_case, dead_code)]
        $vis struct $name {
            $($(#[$fmeta])* pub $f: unsafe extern "C" fn($($args)*) $(-> $ret)?,)*
        }

        impl $name {
            /// Loads the library once and returns its table.
            $vis fn get() -> ::std::result::Result<&'static $name, ::std::string::String> {
                $crate::syslib!(@get $name [all() $(, $cfg)?] [$($lib),+] [$($link)?]
                    $(fn $f($($args)*) $(-> $ret)?;)*)
            }
        }
    };

    // No `linked_if`: the list is [all()], which means "never linked".
    (@get $name:ident [all()] $libs:tt $link:tt $($rest:tt)*) => {
        $crate::syslib!(@dynamic $name $libs $($rest)*)
    };

    (@get $name:ident [all(), $cfg:meta] $libs:tt [$($link:literal)?]
        $(fn $f:ident($($args:tt)*) $(-> $ret:ty)?;)*) => {{
        #[cfg($cfg)]
        {
            $(#[link(name = $link)])?
            unsafe extern "C" {
                $(fn $f($($args)*) $(-> $ret)?;)*
            }
            static TABLE: $name = $name { $($f,)* };
            Ok(&TABLE)
        }
        #[cfg(not($cfg))]
        {
            $crate::syslib!(@dynamic $name $libs $(fn $f($($args)*) $(-> $ret)?;)*)
        }
    }};

    (@dynamic $name:ident [$($lib:literal),+] $(fn $f:ident($($args:tt)*) $(-> $ret:ty)?;)*) => {{
        static TABLE: $crate::__private::OnceLock<::std::result::Result<$name, ::std::string::String>> =
            $crate::__private::OnceLock::new();
        TABLE
            .get_or_init(|| {
                let lib = $crate::Library::open(&[$($lib),+])?;
                Ok($name {
                    $($f: {
                        let p = lib.sym(stringify!($f))?;
                        // SAFETY: `p` is the non-null address of this C
                        // function and the library is never closed. The
                        // signature is trusted to match the C header.
                        unsafe {
                            ::std::mem::transmute::<*mut ::std::ffi::c_void, unsafe extern "C" fn($($args)*) $(-> $ret)?>(p)
                        }
                    },)*
                })
            })
            .as_ref()
            .map_err(|e| e.clone())
    }};
}
