//! libcurl's functions and constants, shared by rf-http (GET for assets)
//! and rf-net (the full HTTP client, WebSockets). There is one table for
//! the whole process: libcurl is opened at run time, or linked statically
//! with the `curl-static` feature (see rf-syslib).
//!
//! This module is on every Unix target that uses libcurl (not Apple, not
//! Android). In a build with the `no-curl` feature [`lib()`](crate::curl_sys::lib) says that there
//! is no libcurl, and nothing is opened.

use crate::Error;
use rf_util::time::Instant;
use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_void};
use std::time::Duration;

rf_syslib::syslib! {
    /// The libcurl functions renderfi uses. All of them are in libcurl
    /// 7.18 and newer.
    pub struct Curl {
        dynamic: ["libcurl.so.4", "libcurl.so", "libcurl-gnutls.so.4"],
        linked_if: rf_curl_static,
        fn curl_global_init(flags: c_long) -> c_int;
        fn curl_easy_init() -> *mut c_void;
        fn curl_easy_setopt(h: *mut c_void, opt: c_int, ...) -> c_int;
        fn curl_easy_perform(h: *mut c_void) -> c_int;
        fn curl_easy_getinfo(h: *mut c_void, info: c_int, ...) -> c_int;
        fn curl_easy_cleanup(h: *mut c_void);
        fn curl_easy_strerror(code: c_int) -> *const c_char;
        fn curl_easy_send(h: *mut c_void, buf: *const c_void, len: usize, sent: *mut usize) -> c_int;
        fn curl_easy_recv(h: *mut c_void, buf: *mut c_void, len: usize, got: *mut usize) -> c_int;
        fn curl_slist_append(list: *mut c_void, text: *const c_char) -> *mut c_void;
        fn curl_slist_free_all(list: *mut c_void);
        fn curl_version() -> *const c_char;
    }
}

rf_syslib::syslib! {
    /// libcurl's multi interface: many transfers on one thread. It needs
    /// libcurl 7.68 or newer (`curl_multi_poll`, `curl_multi_wakeup`);
    /// with an older libcurl this table does not load and every transfer
    /// runs on its own with the easy interface.
    pub struct CurlMulti {
        dynamic: ["libcurl.so.4", "libcurl.so", "libcurl-gnutls.so.4"],
        linked_if: rf_curl_static,
        fn curl_multi_init() -> *mut c_void;
        fn curl_multi_cleanup(m: *mut c_void) -> c_int;
        fn curl_multi_setopt(m: *mut c_void, opt: c_int, ...) -> c_int;
        fn curl_multi_add_handle(m: *mut c_void, easy: *mut c_void) -> c_int;
        fn curl_multi_remove_handle(m: *mut c_void, easy: *mut c_void) -> c_int;
        fn curl_multi_perform(m: *mut c_void, running: *mut c_int) -> c_int;
        fn curl_multi_poll(m: *mut c_void, extra_fds: *mut c_void, extra_n: c_uint, timeout_ms: c_int, ready: *mut c_int) -> c_int;
        fn curl_multi_wakeup(m: *mut c_void) -> c_int;
        fn curl_multi_info_read(m: *mut c_void, left: *mut c_int) -> *const CurlMsg;
    }
}

/// `CURLMsg`: what `curl_multi_info_read` gives.
#[repr(C)]
pub struct CurlMsg {
    /// [`CURLMSG_DONE`] for a transfer that ended.
    pub msg: c_int,
    pub easy: *mut c_void,
    pub data: CurlMsgData,
}

#[repr(C)]
pub union CurlMsgData {
    pub whatever: *mut c_void,
    /// The transfer's result (a `CURLcode`) for [`CURLMSG_DONE`].
    pub result: c_int,
}

pub const CURLMSG_DONE: c_int = 1;
pub const CURLM_OK: c_int = 0;
pub const CURLMOPT_PIPELINING: c_int = 3;
pub const CURLMOPT_MAXCONNECTS: c_int = 6;
pub const CURLMOPT_MAX_HOST_CONNECTIONS: c_int = 7;
/// `CURLMOPT_PIPELINING`: many HTTP/2 streams on one connection.
pub const CURLPIPE_MULTIPLEX: c_long = 2;

// Values from curl/curl.h (checked against libcurl 8.x headers).
pub const CURL_GLOBAL_DEFAULT: c_long = 3;
pub const CURL_ERROR_SIZE: usize = 256;
/// What a read callback returns to stop the transfer.
pub const CURL_READFUNC_ABORT: usize = 0x1000_0000;

pub const CURLOPT_WRITEDATA: c_int = 10001;
pub const CURLOPT_URL: c_int = 10002;
pub const CURLOPT_READDATA: c_int = 10009;
pub const CURLOPT_ERRORBUFFER: c_int = 10010;
pub const CURLOPT_WRITEFUNCTION: c_int = 20011;
pub const CURLOPT_READFUNCTION: c_int = 20012;
pub const CURLOPT_POSTFIELDS: c_int = 10015;
pub const CURLOPT_USERAGENT: c_int = 10018;
pub const CURLOPT_HTTPHEADER: c_int = 10023;
pub const CURLOPT_HEADERDATA: c_int = 10029;
pub const CURLOPT_CUSTOMREQUEST: c_int = 10036;
pub const CURLOPT_NOPROGRESS: c_int = 43;
pub const CURLOPT_NOBODY: c_int = 44;
pub const CURLOPT_UPLOAD: c_int = 46;
pub const CURLOPT_POST: c_int = 47;
pub const CURLOPT_FOLLOWLOCATION: c_int = 52;
pub const CURLOPT_SSL_VERIFYPEER: c_int = 64;
pub const CURLOPT_MAXREDIRS: c_int = 68;
pub const CURLOPT_HEADERFUNCTION: c_int = 20079;
pub const CURLOPT_HTTPGET: c_int = 80;
pub const CURLOPT_SSL_VERIFYHOST: c_int = 81;
pub const CURLOPT_HTTP_VERSION: c_int = 84;
/// `CURLOPT_HTTP_VERSION`: HTTP/2 for https (when the server has it),
/// HTTP/1.1 for http.
pub const CURL_HTTP_VERSION_2TLS: c_long = 4;
/// `CURLOPT_HTTP_VERSION`: HTTP/1.1 only.
pub const CURL_HTTP_VERSION_1_1: c_long = 2;
pub const CURLOPT_NOSIGNAL: c_int = 99;
pub const CURLOPT_PRIVATE: c_int = 10103;
pub const CURLOPT_COPYPOSTFIELDS: c_int = 10165;
pub const CURLOPT_TCP_KEEPALIVE: c_int = 213;
/// Wait for a connection that can take one more HTTP/2 stream before a
/// new connection is made.
pub const CURLOPT_PIPEWAIT: c_int = 237;
pub const CURLOPT_ACCEPT_ENCODING: c_int = 10102;
pub const CURLOPT_INFILESIZE_LARGE: c_int = 30115;
pub const CURLOPT_POSTFIELDSIZE_LARGE: c_int = 30120;
pub const CURLOPT_CONNECT_ONLY: c_int = 141;
pub const CURLOPT_TIMEOUT_MS: c_int = 155;
pub const CURLOPT_CONNECTTIMEOUT_MS: c_int = 156;
pub const CURLOPT_HTTP_CONTENT_DECODING: c_int = 158;
pub const CURLOPT_XFERINFODATA: c_int = 10057;
pub const CURLOPT_XFERINFOFUNCTION: c_int = 20219;
pub const CURLOPT_PREREQFUNCTION: c_int = 20312;
pub const CURLOPT_PREREQDATA: c_int = 10313;
pub const CURLOPT_PROTOCOLS_STR: c_int = 10318;
pub const CURLOPT_REDIR_PROTOCOLS_STR: c_int = 10319;

pub const CURLINFO_EFFECTIVE_URL: c_int = 0x100000 + 1;
pub const CURLINFO_RESPONSE_CODE: c_int = 0x200000 + 2;
pub const CURLINFO_CONTENT_TYPE: c_int = 0x100000 + 18;
pub const CURLINFO_PRIVATE: c_int = 0x100000 + 21;
/// How many new connections the transfer made (0: it used an old one).
pub const CURLINFO_NUM_CONNECTS: c_int = 0x200000 + 26;
/// 2 for HTTP/1.1, 3 for HTTP/2, 30 for HTTP/3.
pub const CURLINFO_HTTP_VERSION: c_int = 0x200000 + 46;
pub const CURLINFO_REDIRECT_URL: c_int = 0x100000 + 31;
pub const CURLINFO_PRIMARY_IP: c_int = 0x100000 + 32;
/// A `curl_socket_t` (an int on Unix).
pub const CURLINFO_ACTIVESOCKET: c_int = 0x500000 + 44;

pub const CURLE_OK: c_int = 0;
pub const CURLE_UNSUPPORTED_PROTOCOL: c_int = 1;
pub const CURLE_URL_MALFORMAT: c_int = 3;
pub const CURLE_COULDNT_RESOLVE_HOST: c_int = 6;
pub const CURLE_COULDNT_CONNECT: c_int = 7;
pub const CURLE_WRITE_ERROR: c_int = 23;
pub const CURLE_READ_ERROR: c_int = 26;
pub const CURLE_OPERATION_TIMEDOUT: c_int = 28;
pub const CURLE_SSL_CONNECT_ERROR: c_int = 35;
pub const CURLE_ABORTED_BY_CALLBACK: c_int = 42;
pub const CURLE_TOO_MANY_REDIRECTS: c_int = 47;
pub const CURLE_GOT_NOTHING: c_int = 52;
pub const CURLE_SEND_ERROR: c_int = 55;
pub const CURLE_RECV_ERROR: c_int = 56;
pub const CURLE_PEER_FAILED_VERIFICATION: c_int = 60;
/// curl_easy_send and curl_easy_recv: try again later.
pub const CURLE_AGAIN: c_int = 81;

/// `size_t write(char* data, size_t size, size_t n, void* user)`; also the
/// header callback.
pub type WriteFn = extern "C" fn(*const c_char, usize, usize, *mut c_void) -> usize;
/// `size_t read(char* buffer, size_t size, size_t n, void* user)`.
pub type ReadFn = extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize;
pub type XferInfoFn = extern "C" fn(*mut c_void, i64, i64, i64, i64) -> c_int;
pub type PrereqFn = extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int, c_int) -> c_int;

/// libcurl, initialized once, and its name.
#[cfg_attr(not(rf_curl), allow(dead_code))]
struct Ready {
    lib: &'static Curl,
    name: String,
}

#[cfg(rf_curl)]
fn ready() -> Result<&'static Ready, String> {
    use std::sync::OnceLock;
    static READY: OnceLock<Result<Ready, String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            let lib = Curl::get().map_err(|e| format!("https needs libcurl: {e}"))?;
            // SAFETY: called once, before any other curl call.
            let rc = unsafe { (lib.curl_global_init)(CURL_GLOBAL_DEFAULT) };
            if rc != CURLE_OK {
                return Err(format!("curl_global_init failed ({rc})"));
            }
            // SAFETY: curl_version returns a static C string.
            let version = unsafe { CStr::from_ptr((lib.curl_version)()) }.to_string_lossy();
            // "libcurl/8.11.0 OpenSSL/3.4.0 ..." -> "libcurl 8.11.0"
            let name = version.split_whitespace().next().unwrap_or("libcurl").replacen('/', " ", 1);
            Ok(Ready { lib, name })
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[cfg(not(rf_curl))]
fn ready() -> Result<&'static Ready, String> {
    Err("this build has no libcurl (the no-curl feature, or no curl feature)".into())
}

/// The libcurl table, initialized, or why there is none.
pub fn lib() -> Result<&'static Curl, String> {
    ready().map(|r| r.lib)
}

/// The libcurl name and version, like "libcurl 8.11.0", or why there is
/// none.
pub fn name() -> Result<&'static str, String> {
    ready().map(|r| r.name.as_str())
}

/// The text of a curl error code.
pub fn strerror(lib: &Curl, rc: c_int) -> String {
    // SAFETY: curl_easy_strerror returns a static C string.
    unsafe { CStr::from_ptr((lib.curl_easy_strerror)(rc)) }.to_string_lossy().into_owned()
}

/// An easy handle, cleaned up on drop.
pub struct Easy {
    pub lib: &'static Curl,
    pub h: *mut c_void,
}

// SAFETY: an easy handle may move between threads; it is used by one
// thread at a time (a mutex guards it where threads share it).
unsafe impl Send for Easy {}

impl Easy {
    pub fn new(lib: &'static Curl) -> Result<Easy, Error> {
        // SAFETY: no needs.
        let h = unsafe { (lib.curl_easy_init)() };
        if h.is_null() { Err(Error::Io("curl_easy_init failed".into())) } else { Ok(Easy { lib, h }) }
    }
}

impl Drop for Easy {
    fn drop(&mut self) {
        // SAFETY: the handle came from curl_easy_init and is freed only here.
        unsafe { (self.lib.curl_easy_cleanup)(self.h) }
    }
}

/// A curl error as our error. `errbuf`: the handle's error buffer.
pub fn error_of(lib: &Curl, rc: c_int, errbuf: &[c_char], url: &str) -> Error {
    // SAFETY: curl writes a C string into the error buffer.
    let detail = unsafe { CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
    let msg = if detail.is_empty() { strerror(lib, rc) } else { detail };
    match rc {
        CURLE_OPERATION_TIMEDOUT => Error::Timeout,
        CURLE_ABORTED_BY_CALLBACK => Error::Cancelled,
        CURLE_URL_MALFORMAT => Error::InvalidUrl(url.into()),
        CURLE_UNSUPPORTED_PROTOCOL => Error::Unsupported(msg),
        CURLE_TOO_MANY_REDIRECTS => Error::TooManyRedirects,
        CURLE_SSL_CONNECT_ERROR | CURLE_PEER_FAILED_VERIFICATION | 51 | 53 | 54 | 58 | 59 | 64 | 66 | 77 | 80 | 82 | 83 | 90 | 91 => Error::Tls(msg),
        CURLE_GOT_NOTHING => Error::Protocol(msg),
        _ => Error::Io(msg),
    }
}

/// The options every handle gets: the URL, time limits, TLS, protocols,
/// HTTP/2 for https and TCP keep-alive.
///
/// # Safety
/// `easy` is a live handle; `url` and `errbuf` live until it is done.
pub unsafe fn common(lib: &Curl, easy: *mut c_void, url: &CStr, errbuf: *mut c_char, deadline: Option<Instant>, connect: Duration, insecure: bool) -> Result<(), Error> {
    let ms = |d: Duration| d.as_millis().clamp(1, c_long::MAX as u128) as c_long;
    let left = crate::stack::time_left(deadline)?;
    let rcs = unsafe {
        [
            (lib.curl_easy_setopt)(easy, CURLOPT_URL, url.as_ptr()),
            (lib.curl_easy_setopt)(easy, CURLOPT_ERRORBUFFER, errbuf),
            (lib.curl_easy_setopt)(easy, CURLOPT_NOSIGNAL, 1 as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_FOLLOWLOCATION, 0 as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_TIMEOUT_MS, left.map_or(0, ms)),
            (lib.curl_easy_setopt)(easy, CURLOPT_CONNECTTIMEOUT_MS, ms(left.map_or(connect, |l| l.min(connect)))),
            (lib.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYPEER, (!insecure) as c_long),
            (lib.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYHOST, if insecure { 0 } else { 2 } as c_long),
        ]
    };
    if let Some(&bad) = rcs.iter().find(|&&rc| rc != CURLE_OK) {
        return Err(Error::Io(format!("curl_easy_setopt: {}", strerror(lib, bad))));
    }
    // Only http and https; libcurl before 7.85 does not know these
    // options, and its defaults are safe too. HTTP/2 needs a libcurl built
    // with it: one without says no here and speaks HTTP/1.1.
    unsafe {
        (lib.curl_easy_setopt)(easy, CURLOPT_PROTOCOLS_STR, c"http,https".as_ptr());
        (lib.curl_easy_setopt)(easy, CURLOPT_REDIR_PROTOCOLS_STR, c"http,https".as_ptr());
        (lib.curl_easy_setopt)(easy, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_2TLS);
        (lib.curl_easy_setopt)(easy, CURLOPT_PIPEWAIT, 1 as c_long);
        (lib.curl_easy_setopt)(easy, CURLOPT_TCP_KEEPALIVE, 1 as c_long);
    }
    Ok(())
}
