//! Picks the https stack for Unix targets that use libcurl.
//!
//! Sets `rf_curl` when libcurl is used and `rf_curl_static` when it is
//! linked statically. Precedence: no-curl > curl-static > curl-dynamic.

use std::env;
use std::path::PathBuf;

const LIB_DIRS: &[&str] = &[
    "/usr/lib",
    "/usr/lib64",
    "/usr/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/usr/local/lib",
    "/usr/local/lib64",
];

fn main() {
    println!("cargo::rustc-check-cfg=cfg(rf_curl, rf_curl_static)");
    println!("cargo::rerun-if-env-changed=CURL_LIB_DIR");
    println!("cargo::rerun-if-env-changed=CURL_STATIC_DEPS");

    let feature = |name: &str| env::var_os(format!("CARGO_FEATURE_{name}")).is_some();
    let target = |name: &str| env::var(format!("CARGO_CFG_TARGET_{name}")).unwrap_or_default();
    let uses_curl =
        target("FAMILY").split(',').any(|f| f == "unix") && target("VENDOR") != "apple" && target("OS") != "android";
    if !uses_curl || feature("NO_CURL") {
        return;
    }
    if feature("CURL_STATIC") {
        println!("cargo::rustc-cfg=rf_curl");
        println!("cargo::rustc-cfg=rf_curl_static");
        let dir = find_static_curl().unwrap_or_else(|| {
            panic!(
                "feature curl-static: libcurl.a not found. Set CURL_LIB_DIR to the folder \
                 with libcurl.a (searched: {LIB_DIRS:?})"
            )
        });
        println!("cargo::rustc-link-search=native={}", dir.display());
        println!("cargo::rustc-link-lib=static=curl");
        // Deps of the static libcurl, for example "ssl crypto z nghttp2".
        // Entries like "static=z" are passed as they are.
        for dep in env::var("CURL_STATIC_DEPS").unwrap_or_default().split([' ', ',']) {
            if !dep.is_empty() {
                println!("cargo::rustc-link-lib={dep}");
            }
        }
    } else if feature("CURL_DYNAMIC") {
        println!("cargo::rustc-cfg=rf_curl");
    }
}

fn find_static_curl() -> Option<PathBuf> {
    env::var_os("CURL_LIB_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain(LIB_DIRS.iter().map(PathBuf::from))
        .find(|dir| dir.join("libcurl.a").is_file())
}
