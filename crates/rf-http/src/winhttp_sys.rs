//! WinHTTP's functions and constants, shared by rf-http (GET for assets)
//! and rf-net (the full HTTP client, WebSockets). Values from winhttp.h.
//! The WebSocket functions need Windows 8 or newer.

#![allow(non_snake_case)]

use std::ffi::c_void;

pub type Handle = *mut c_void;
pub type Bool = i32;

#[link(name = "winhttp")]
unsafe extern "system" {
    pub fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Handle;
    pub fn WinHttpSetTimeouts(h: Handle, resolve: i32, connect: i32, send: i32, receive: i32) -> Bool;
    pub fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    pub fn WinHttpOpenRequest(connect: Handle, verb: *const u16, object: *const u16, version: *const u16, referrer: *const u16, accept_types: *const *const u16, flags: u32) -> Handle;
    pub fn WinHttpSetOption(h: Handle, option: u32, buffer: *const c_void, len: u32) -> Bool;
    pub fn WinHttpAddRequestHeaders(h: Handle, headers: *const u16, len: u32, modifiers: u32) -> Bool;
    pub fn WinHttpSendRequest(h: Handle, headers: *const u16, headers_len: u32, optional: *const c_void, optional_len: u32, total_len: u32, context: usize) -> Bool;
    pub fn WinHttpWriteData(h: Handle, buffer: *const c_void, len: u32, written: *mut u32) -> Bool;
    pub fn WinHttpReceiveResponse(h: Handle, reserved: *mut c_void) -> Bool;
    pub fn WinHttpQueryHeaders(h: Handle, info: u32, name: *const u16, buffer: *mut c_void, len: *mut u32, index: *mut u32) -> Bool;
    pub fn WinHttpQueryOption(h: Handle, option: u32, buffer: *mut c_void, len: *mut u32) -> Bool;
    pub fn WinHttpReadData(h: Handle, buffer: *mut c_void, to_read: u32, read: *mut u32) -> Bool;
    pub fn WinHttpCloseHandle(h: Handle) -> Bool;
    pub fn WinHttpWebSocketCompleteUpgrade(request: Handle, context: usize) -> Handle;
    pub fn WinHttpWebSocketSend(ws: Handle, buffer_type: u32, buffer: *const c_void, len: u32) -> u32;
    pub fn WinHttpWebSocketReceive(ws: Handle, buffer: *mut c_void, len: u32, read: *mut u32, buffer_type: *mut u32) -> u32;
    pub fn WinHttpWebSocketClose(ws: Handle, status: u16, reason: *const c_void, len: u32) -> u32;
    pub fn WinHttpWebSocketShutdown(ws: Handle, status: u16, reason: *const c_void, len: u32) -> u32;
    pub fn WinHttpWebSocketQueryCloseStatus(ws: Handle, status: *mut u16, reason: *mut c_void, len: u32, consumed: *mut u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetLastError() -> u32;
}

pub const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
pub const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
pub const WINHTTP_OPTION_SECURITY_FLAGS: u32 = 31;
pub const WINHTTP_OPTION_URL: u32 = 34;
pub const WINHTTP_OPTION_DISABLE_FEATURE: u32 = 63;
pub const WINHTTP_OPTION_MAX_CONNS_PER_SERVER: u32 = 73;
pub const WINHTTP_OPTION_MAX_CONNS_PER_1_0_SERVER: u32 = 74;
pub const WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS: u32 = 89;
pub const WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET: u32 = 114;
pub const WINHTTP_OPTION_DECOMPRESSION: u32 = 118;
/// Which HTTP versions above 1.1 a session may speak (Windows 10 1607 and
/// newer for HTTP/2, Windows 11 and Server 2022 for HTTP/3).
pub const WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL: u32 = 133;
/// Which of them the answer of a request came with.
pub const WINHTTP_OPTION_HTTP_PROTOCOL_USED: u32 = 134;
pub const WINHTTP_PROTOCOL_FLAG_HTTP2: u32 = 0x1;
pub const WINHTTP_PROTOCOL_FLAG_HTTP3: u32 = 0x2;
pub const WINHTTP_DISABLE_COOKIES: u32 = 0x1;
pub const WINHTTP_DISABLE_REDIRECTS: u32 = 0x2;
pub const WINHTTP_DECOMPRESSION_FLAG_ALL: u32 = 0x3;
pub const SECURITY_FLAG_IGNORE_UNKNOWN_CA: u32 = 0x100;
pub const SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE: u32 = 0x200;
pub const SECURITY_FLAG_IGNORE_CERT_CN_INVALID: u32 = 0x1000;
pub const SECURITY_FLAG_IGNORE_CERT_DATE_INVALID: u32 = 0x2000;
pub const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
pub const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;

pub const WINHTTP_QUERY_CONTENT_TYPE: u32 = 1;
pub const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
pub const WINHTTP_QUERY_STATUS_TEXT: u32 = 20;
pub const WINHTTP_QUERY_RAW_HEADERS_CRLF: u32 = 22;
pub const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

pub const WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE: u32 = 0;
pub const WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE: u32 = 1;
pub const WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE: u32 = 2;
pub const WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE: u32 = 3;
pub const WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE: u32 = 4;

pub const ERROR_WINHTTP_TIMEOUT: u32 = 12002;
pub const ERROR_WINHTTP_INVALID_URL: u32 = 12005;
pub const ERROR_WINHTTP_UNRECOGNIZED_SCHEME: u32 = 12006;
pub const ERROR_WINHTTP_NAME_NOT_RESOLVED: u32 = 12007;
pub const ERROR_WINHTTP_OPERATION_CANCELLED: u32 = 12017;
pub const ERROR_WINHTTP_CANNOT_CONNECT: u32 = 12029;
pub const ERROR_WINHTTP_CONNECTION_ERROR: u32 = 12030;
pub const ERROR_WINHTTP_SECURE_FAILURE: u32 = 12175;
pub const ERROR_WINHTTP_REDIRECT_FAILED: u32 = 12156;

/// A WinHTTP handle, closed on drop.
pub struct Owned(pub Handle);

// SAFETY: WinHTTP handles may be used and closed on any thread.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Owned {
    /// Takes `h`, or the last error when it is null.
    pub fn new(h: Handle) -> Result<Owned, u32> {
        // SAFETY: no needs.
        if h.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Owned(h)) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP and is closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// `s` as a null-ended UTF-16 string.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Reads a wide-string header or option into a String: `f` gets the
/// buffer and its size in bytes. A value larger than 64 KiB is cut.
pub fn query_string(f: impl Fn(*mut c_void, *mut u32) -> Bool) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    if f(buf.as_mut_ptr().cast(), &raw mut len) == 0 {
        // ERROR_INSUFFICIENT_BUFFER: `len` is the size needed
        if len as usize <= buf.len() * 2 || len > 64 << 10 {
            return None;
        }
        buf = vec![0u16; len as usize / 2 + 1];
        len = (buf.len() * 2) as u32;
        if f(buf.as_mut_ptr().cast(), &raw mut len) == 0 {
            return None;
        }
    }
    let n = (len as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    Some(s.trim_end_matches('\0').to_string())
}
