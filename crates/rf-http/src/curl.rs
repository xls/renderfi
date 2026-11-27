//! https (and http with `Backend::System`) through libcurl's easy
//! interface. libcurl is opened at run time, or linked statically with the
//! `curl-static` feature; see rf-syslib.

use crate::{Error, Hop, Request, Response, push_body, remaining};
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
use std::sync::OnceLock;
use rf_util::time::Instant;

rf_syslib::syslib! {
    /// The few libcurl functions we use.
    struct Lib {
        dynamic: ["libcurl.so.4", "libcurl.so", "libcurl-gnutls.so.4"],
        linked_if: rf_curl_static,
        fn curl_global_init(flags: c_long) -> c_int;
        fn curl_easy_init() -> *mut c_void;
        fn curl_easy_setopt(h: *mut c_void, opt: c_int, ...) -> c_int;
        fn curl_easy_perform(h: *mut c_void) -> c_int;
        fn curl_easy_getinfo(h: *mut c_void, info: c_int, ...) -> c_int;
        fn curl_easy_cleanup(h: *mut c_void);
        fn curl_easy_strerror(code: c_int) -> *const c_char;
        fn curl_version() -> *const c_char;
    }
}

// Values from curl/curl.h (checked against libcurl 8.x headers).
const CURL_GLOBAL_DEFAULT: c_long = 3;
const CURL_ERROR_SIZE: usize = 256;

const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_URL: c_int = 10002;
const CURLOPT_ERRORBUFFER: c_int = 10010;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_USERAGENT: c_int = 10018;
const CURLOPT_NOPROGRESS: c_int = 43;
const CURLOPT_FOLLOWLOCATION: c_int = 52;
const CURLOPT_XFERINFODATA: c_int = 10057;
const CURLOPT_MAXREDIRS: c_int = 68;
const CURLOPT_NOSIGNAL: c_int = 99;
const CURLOPT_TIMEOUT_MS: c_int = 155;
const CURLOPT_CONNECTTIMEOUT_MS: c_int = 156;
const CURLOPT_XFERINFOFUNCTION: c_int = 20219;
const CURLOPT_PROTOCOLS_STR: c_int = 10318;
const CURLOPT_REDIR_PROTOCOLS_STR: c_int = 10319;
const CURLOPT_PREREQFUNCTION: c_int = 20312;
const CURLOPT_PREREQDATA: c_int = 10313;

const CURLINFO_EFFECTIVE_URL: c_int = 0x100000 + 1;
const CURLINFO_RESPONSE_CODE: c_int = 0x200000 + 2;
const CURLINFO_CONTENT_TYPE: c_int = 0x100000 + 18;
const CURLINFO_REDIRECT_URL: c_int = 0x100000 + 31;

const CURLE_OK: c_int = 0;
const CURLE_UNSUPPORTED_PROTOCOL: c_int = 1;
const CURLE_URL_MALFORMAT: c_int = 3;
const CURLE_OPERATION_TIMEDOUT: c_int = 28;
const CURLE_ABORTED_BY_CALLBACK: c_int = 42;
const CURLE_TOO_MANY_REDIRECTS: c_int = 47;

type WriteFn = extern "C" fn(*const c_char, usize, usize, *mut c_void) -> usize;
type XferInfoFn = extern "C" fn(*mut c_void, i64, i64, i64, i64) -> c_int;
type PrereqFn = extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int, c_int) -> c_int;

/// libcurl, initialized once, and its name.
struct Ready {
    lib: &'static Lib,
    name: String,
}

fn ready() -> Result<&'static Ready, String> {
    static READY: OnceLock<Result<Ready, String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            let lib = Lib::get().map_err(|e| format!("https needs libcurl: {e}"))?;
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

pub fn name() -> Result<&'static str, String> {
    ready().map(|r| r.name.as_str())
}

/// What the callbacks see.
struct Sink<'r> {
    req: &'r Request<'r>,
    body: Vec<u8>,
    /// Why a callback stopped the transfer.
    error: Option<Error>,
}

extern "C" fn on_write(data: *const c_char, size: usize, n: usize, sink: *mut c_void) -> usize {
    // SAFETY: `sink` is the Sink given as WRITEDATA, alive during perform.
    // `data` holds `size * n` bytes.
    let sink = unsafe { &mut *sink.cast::<Sink>() };
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size * n) };
    match push_body(sink.req, &mut sink.body, bytes) {
        Ok(()) => size * n,
        Err(e) => {
            sink.error = Some(e);
            0 // Not `size * n`: curl stops with CURLE_WRITE_ERROR.
        }
    }
}

extern "C" fn on_progress(sink: *mut c_void, _: i64, _: i64, _: i64, _: i64) -> c_int {
    // SAFETY: `sink` is the Sink given as XFERINFODATA, alive during perform.
    let sink = unsafe { &mut *sink.cast::<Sink>() };
    if sink.req.cancelled() {
        sink.error = Some(Error::Cancelled);
        return 1;
    }
    0
}

/// Called when a connection is made, before the request is sent: the
/// address it goes to is given to the caller's check.
extern "C" fn on_prereq(sink: *mut c_void, primary_ip: *const c_char, _: *const c_char, _: c_int, _: c_int) -> c_int {
    // SAFETY: `sink` is the Sink given as PREREQDATA, alive during perform.
    // `primary_ip` is a C string from curl.
    let sink = unsafe { &mut *sink.cast::<Sink>() };
    let text = unsafe { CStr::from_ptr(primary_ip) }.to_string_lossy();
    // "fe80::1%eth0": the part after % names the interface
    let ip = text.split('%').next().unwrap_or("").parse::<std::net::IpAddr>();
    let r = match ip {
        Ok(ip) => sink.req.allow(Hop::Addr(ip)),
        Err(_) => Err(Error::Blocked(format!("cannot read the address '{text}'"))),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            sink.error = Some(e);
            1
        }
    }
}

/// An easy handle, cleaned up on drop.
struct Easy(&'static Lib, *mut c_void);

impl Drop for Easy {
    fn drop(&mut self) {
        // SAFETY: the handle came from curl_easy_init and is freed only here.
        unsafe { (self.0.curl_easy_cleanup)(self.1) }
    }
}

pub fn get(req: &Request, url: &str, max_redirects: u32, deadline: Instant) -> Result<Response, Error> {
    if req.check.is_none() {
        return perform(req, url, Some(max_redirects), deadline).map(|r| r.0);
    }
    // with a check we follow the redirects, so that it sees every URL
    let mut current = url.to_string();
    let mut left = max_redirects;
    loop {
        req.allow(Hop::Url(&current))?;
        match perform(req, &current, None, deadline)? {
            (resp, Some(next)) if matches!(resp.status, 301 | 302 | 303 | 307 | 308) => {
                if left == 0 {
                    return Err(Error::TooManyRedirects);
                }
                left -= 1;
                current = next;
            }
            (resp, _) => return Ok(resp),
        }
    }
}

/// One transfer. `follow`: curl follows up to that many redirects; None:
/// it follows none and the redirect target comes back with the response.
fn perform(req: &Request, url: &str, follow: Option<u32>, deadline: Instant) -> Result<(Response, Option<String>), Error> {
    let lib = ready().map_err(Error::Unsupported)?.lib;
    let left = remaining(deadline)?;
    let ms = |d: std::time::Duration| d.as_millis().clamp(1, c_long::MAX as u128) as c_long;
    let c_url = CString::new(url).map_err(|_| Error::InvalidUrl(url.into()))?;

    // SAFETY: no needs.
    let easy = Easy(lib, unsafe { (lib.curl_easy_init)() });
    if easy.1.is_null() {
        return Err(Error::Io("curl_easy_init failed".into()));
    }
    let h = easy.1;
    let mut sink = Sink { req, body: Vec::new(), error: None };
    let sink_ptr = (&raw mut sink).cast::<c_void>();
    let mut errbuf = [0 as c_char; CURL_ERROR_SIZE];
    let strerror = |rc: c_int| {
        // SAFETY: curl_easy_strerror returns a static C string.
        unsafe { CStr::from_ptr((lib.curl_easy_strerror)(rc)) }.to_string_lossy().into_owned()
    };

    // SAFETY: each option gets the argument type curl.h asks for. All
    // pointers stay alive until `easy` is dropped at the end.
    let rc = unsafe {
        let setopts = [
            (lib.curl_easy_setopt)(h, CURLOPT_URL, c_url.as_ptr()),
            (lib.curl_easy_setopt)(h, CURLOPT_ERRORBUFFER, errbuf.as_mut_ptr()),
            (lib.curl_easy_setopt)(h, CURLOPT_USERAGENT, c"renderfi".as_ptr()),
            (lib.curl_easy_setopt)(h, CURLOPT_NOSIGNAL, 1 as c_long),
            (lib.curl_easy_setopt)(h, CURLOPT_FOLLOWLOCATION, follow.is_some() as c_long),
            (lib.curl_easy_setopt)(h, CURLOPT_MAXREDIRS, follow.unwrap_or(0).min(c_long::MAX as u32) as c_long),
            (lib.curl_easy_setopt)(h, CURLOPT_TIMEOUT_MS, ms(left)),
            (lib.curl_easy_setopt)(h, CURLOPT_CONNECTTIMEOUT_MS, ms(left.min(req.connect_timeout))),
            (lib.curl_easy_setopt)(h, CURLOPT_WRITEFUNCTION, on_write as WriteFn),
            (lib.curl_easy_setopt)(h, CURLOPT_WRITEDATA, sink_ptr),
            (lib.curl_easy_setopt)(h, CURLOPT_XFERINFOFUNCTION, on_progress as XferInfoFn),
            (lib.curl_easy_setopt)(h, CURLOPT_XFERINFODATA, sink_ptr),
            (lib.curl_easy_setopt)(h, CURLOPT_NOPROGRESS, 0 as c_long),
        ];
        if let Some(&bad) = setopts.iter().find(|&&rc| rc != CURLE_OK) {
            return Err(Error::Io(format!("curl_easy_setopt: {}", strerror(bad))));
        }
        // Only http and https, also after redirects. Older libcurl (before
        // 7.85) does not know these options; its defaults are safe too.
        (lib.curl_easy_setopt)(h, CURLOPT_PROTOCOLS_STR, c"http,https".as_ptr());
        (lib.curl_easy_setopt)(h, CURLOPT_REDIR_PROTOCOLS_STR, c"http,https".as_ptr());
        if req.check.is_some() {
            // the check must see the address: without this option (libcurl
            // before 7.80) the request is not made at all
            let rc = [(lib.curl_easy_setopt)(h, CURLOPT_PREREQFUNCTION, on_prereq as PrereqFn), (lib.curl_easy_setopt)(h, CURLOPT_PREREQDATA, sink_ptr)];
            if rc != [CURLE_OK; 2] {
                return Err(Error::Unsupported("this libcurl is too old to check addresses (7.80 or newer is needed)".into()));
            }
        }
        (lib.curl_easy_perform)(h)
    };

    if let Some(e) = sink.error.take() {
        return Err(e);
    }
    match rc {
        CURLE_OK => {}
        CURLE_OPERATION_TIMEDOUT => return Err(Error::Timeout),
        CURLE_TOO_MANY_REDIRECTS => return Err(Error::TooManyRedirects),
        CURLE_ABORTED_BY_CALLBACK => return Err(Error::Cancelled),
        CURLE_URL_MALFORMAT => return Err(Error::InvalidUrl(url.into())),
        CURLE_UNSUPPORTED_PROTOCOL => return Err(Error::Unsupported(strerror(rc))),
        _ => {
            // SAFETY: curl writes a C string into the error buffer.
            let detail = unsafe { CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy();
            let msg = if detail.is_empty() { strerror(rc) } else { detail.into_owned() };
            return Err(Error::Io(msg));
        }
    }

    let mut status: c_long = 0;
    let mut final_url: *const c_char = std::ptr::null();
    let mut content_type: *const c_char = std::ptr::null();
    let mut redirect: *const c_char = std::ptr::null();
    // SAFETY: each info gets a pointer to the type curl.h names. The
    // strings stay valid until the handle is cleaned up; we copy them now.
    let (final_url, content_type, redirect) = unsafe {
        (lib.curl_easy_getinfo)(h, CURLINFO_RESPONSE_CODE, &raw mut status);
        (lib.curl_easy_getinfo)(h, CURLINFO_EFFECTIVE_URL, &raw mut final_url);
        (lib.curl_easy_getinfo)(h, CURLINFO_CONTENT_TYPE, &raw mut content_type);
        if follow.is_none() {
            (lib.curl_easy_getinfo)(h, CURLINFO_REDIRECT_URL, &raw mut redirect);
        }
        let copy = |p: *const c_char| (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned());
        (copy(final_url), copy(content_type), copy(redirect))
    };
    drop(easy);
    let resp = Response {
        status: u16::try_from(status).map_err(|_| Error::Protocol(format!("bad status {status}")))?,
        body: sink.body,
        url: final_url.unwrap_or_else(|| url.to_string()),
        content_type,
    };
    Ok((resp, redirect))
}
