//! Tests the `syslib!` macro against libc and libm, in both modes.
#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_double, c_int};

/// One list of signatures, used for a dynamic and a linked table.
macro_rules! libc_table {
    ($name:ident, $cfg:meta) => {
        rf_syslib::syslib! {
            /// A few libc and libm functions.
            pub struct $name {
                dynamic: ["libm.so.6", "libm.so"],
                linked_if: $cfg,
                link: "m",
                fn cos(x: c_double) -> c_double;
                fn sqrt(x: c_double) -> c_double;
                fn snprintf(buf: *mut c_char, size: usize, fmt: *const c_char, ...) -> c_int;
            }
        }
    };
}

libc_table!(Dynamic, any());
libc_table!(Linked, all());

rf_syslib::syslib! {
    struct Strings {
        dynamic: ["libc.so.6"],
        fn strlen(s: *const c_char) -> usize;
    }
}

rf_syslib::syslib! {
    struct NoLib {
        dynamic: ["librf-does-not-exist.so.9", "librf-does-not-exist.so"],
        fn nothing() -> c_int;
    }
}

rf_syslib::syslib! {
    struct NoSym {
        dynamic: ["libc.so.6"],
        fn rf_no_such_symbol_here() -> c_int;
    }
}

fn format_int(f: unsafe extern "C" fn(*mut c_char, usize, *const c_char, ...) -> c_int, v: c_int) -> String {
    let mut buf = [0u8; 32];
    let n = unsafe { f(buf.as_mut_ptr().cast(), buf.len(), c"<%d>".as_ptr(), v) };
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

#[test]
fn dynamic_and_linked_agree() {
    let d = Dynamic::get().expect("libm loads");
    let l = Linked::get().expect("linked table");
    for x in [0.0, 0.5, 1.0, 3.0] {
        assert_eq!(unsafe { (d.cos)(x) }, unsafe { (l.cos)(x) });
        assert_eq!(unsafe { (d.sqrt)(x) }, x.sqrt());
    }
    // libm links against libc, so snprintf is found through libm too.
    assert_eq!(format_int(d.snprintf, 42), "<42>");
    assert_eq!(format_int(l.snprintf, 42), "<42>");
    // Loaded once: the same table every time.
    assert!(std::ptr::eq(d, Dynamic::get().unwrap()));
}

#[test]
fn strlen_works() {
    let s = Strings::get().unwrap();
    assert_eq!(unsafe { (s.strlen)(c"hello".as_ptr()) }, 5);
}

#[test]
fn missing_library_is_a_clear_error() {
    let e = NoLib::get().err().unwrap();
    assert!(e.contains("librf-does-not-exist.so.9 or librf-does-not-exist.so"), "{e}");
    // The error is cached and stays the same.
    assert_eq!(NoLib::get().err().unwrap(), e);
}

#[test]
fn missing_symbol_is_a_clear_error() {
    let e = NoSym::get().err().unwrap();
    assert!(e.contains("libc.so.6 has no symbol rf_no_such_symbol_here"), "{e}");
}

#[test]
fn library_helpers() {
    let lib = rf_syslib::Library::open(&["libc.so.6"]).unwrap();
    assert_eq!(lib.name(), "libc.so.6");
    assert!(lib.sym("strlen").is_ok());
    assert!(lib.sym("bad\0name").is_err());
}
