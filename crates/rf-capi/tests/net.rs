//! The network functions of the C API (feature `net`): rfFetch with a
//! callback and an action, rfSocketOpen without a callback, and the store.
//! Requests go to a server of the test on 127.0.0.1 (rf-net's test server)
//! and are skipped, with a message, when the OS network stack is missing.
#![cfg(feature = "net")]
#![allow(non_snake_case)]

#[path = "../../rf-net/tests/server/mod.rs"]
mod server;

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use std::time::Duration;
use renderfi::time::Instant;

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

/// What the callback saw: (type, status, error) per event.
type Seen = Mutex<Vec<(RfFetchEventType, u32, RfNetError)>>;

unsafe extern "C" fn on_fetch(user: *mut c_void, _fetch: RfFetch, ev: *const RfFetchEvent) {
    let seen = unsafe { &*(user as *const Seen) };
    let e = unsafe { &*ev };
    seen.lock().unwrap().push((e.r#type, e.status, e.error));
}

static FREED: Mutex<u32> = Mutex::new(0);

unsafe extern "C" fn on_free(user: *mut c_void) {
    drop(unsafe { Box::from_raw(user as *mut Seen) });
    *FREED.lock().unwrap() += 1;
}

fn bytes<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
}

/// rfUpdate until `done` holds (10 s at most).
fn pump(ctx: RfContext, what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        assert_eq!(unsafe { rfUpdate(ctx, 200.0, 100.0) }, RF_SUCCESS);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn fetch(ctx: RfContext, url: &str, method: RfHttpMethod, kind: RfFetchBodyKind, body: &str, action: &str) -> (RfFetch, *const Seen) {
    let seen: *mut Seen = Box::into_raw(Box::new(Mutex::new(Vec::new())));
    let mut info: RfFetchInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_FETCH_INFO;
    (info.url, info.urlLength) = (url.as_ptr() as *const c_char, url.len());
    info.method = method;
    info.bodyKind = kind;
    (info.pBody, info.bodyLength) = (body.as_ptr(), body.len());
    (info.actionName, info.actionNameLength) = (action.as_ptr() as *const c_char, action.len());
    let mut f: RfFetch = 0;
    assert_eq!(unsafe { rfFetch(ctx, &info, Some(on_fetch), seen as *mut c_void, Some(on_free), &mut f) }, RF_SUCCESS);
    (f, seen)
}

#[test]
fn fetch_socket_and_storage() {
    let ctx = context();
    let mut features = 0;
    unsafe { rfGetFeatures(&mut features) };
    assert_ne!(features & RF_FEATURE_NET_BIT, 0);

    // the store, in a folder of the test (not the user's settings)
    let dir = std::env::temp_dir().join(format!("rf-capi-net-{}", std::process::id()));
    // SAFETY: the only test of this program that reads the environment
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
    let app = "net-test";
    unsafe {
        let (k, v) = ("theme", "dark");
        assert_eq!(rfStorageGetCount(ctx, &mut 0), RF_ERROR_INVALID_ARGUMENT, "not open yet");
        assert_eq!(rfStorageOpen(ctx, app.as_ptr() as *const c_char, app.len()), RF_SUCCESS);
        assert_eq!(rfStorageSetItem(ctx, k.as_ptr() as *const c_char, k.len(), v.as_ptr() as *const c_char, v.len()), RF_SUCCESS);
        let (mut p, mut n) = (std::ptr::null(), 0);
        assert_eq!(rfStorageGetItem(ctx, k.as_ptr() as *const c_char, k.len(), &mut p, &mut n), RF_SUCCESS);
        assert_eq!(bytes(p.cast::<u8>(), n), b"dark");
        let mut count = 0;
        assert_eq!(rfStorageGetCount(ctx, &mut count), RF_SUCCESS);
        assert_eq!(count, 1);
        assert_eq!(rfStorageGetKey(ctx, 0, &mut p, &mut n), RF_SUCCESS);
        assert_eq!(bytes(p.cast::<u8>(), n), b"theme");
        assert_eq!(rfStorageGetKey(ctx, 1, &mut p, &mut n), RF_EMPTY);
        assert_eq!(rfStorageRemoveItem(ctx, k.as_ptr() as *const c_char, k.len()), RF_SUCCESS);
        assert_eq!(rfStorageGetItem(ctx, k.as_ptr() as *const c_char, k.len(), &mut p, &mut n), RF_EMPTY);
    }
    assert!(dir.join(app).join("local-storage.json").is_file());
    let _ = std::fs::remove_dir_all(&dir);

    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped the requests: no system network stack ({e})");
        unsafe { rfDestroyContext(ctx) };
        return;
    }
    let server = server::Server::start();

    // GET with a callback and an action
    let (f, seen) = fetch(ctx, &server.url("/api/items"), RF_HTTP_METHOD_GET, RF_FETCH_BODY_NONE, "", "items.loaded");
    let done = || unsafe { &*seen }.lock().unwrap().iter().any(|e| e.0 == RF_FETCH_EVENT_DONE);
    pump(ctx, "the GET", done);
    {
        let events = unsafe { &*seen }.lock().unwrap().clone();
        let head = events.iter().position(|e| e.0 == RF_FETCH_EVENT_HEAD).expect("a HEAD event");
        assert!(head < events.len() - 1);
        assert_eq!(*events.last().unwrap(), (RF_FETCH_EVENT_DONE, 200, RF_NET_OK));
    }
    unsafe {
        let (mut p, mut n) = (std::ptr::null(), 0);
        assert_eq!(rfFetchGetBody(ctx, f, &mut p, &mut n), RF_SUCCESS);
        assert!(bytes(p, n).starts_with(b"[{\"id\":1"), "{}", String::from_utf8_lossy(bytes(p, n)));
        let name = "content-TYPE";
        let (mut v, mut vn) = (std::ptr::null(), 0);
        assert_eq!(rfFetchGetHeader(ctx, f, name.as_ptr() as *const c_char, name.len(), &mut v, &mut vn), RF_SUCCESS);
        assert_eq!(bytes(v.cast::<u8>(), vn), b"application/json");
        let mut state: RfFetchEvent = std::mem::zeroed();
        assert_eq!(rfFetchGetState(ctx, f, &mut state), RF_SUCCESS);
        assert_eq!((state.r#type, state.status), (RF_FETCH_EVENT_DONE, 200));
        // the action of each event
        let mut a: RfAction = std::mem::zeroed();
        let mut actions = 0;
        while rfNextAction(ctx, &mut a) == RF_SUCCESS {
            assert_eq!((a.event, bytes(a.name.cast::<u8>(), a.nameLength)), (RF_ACTION_NET, &b"items.loaded"[..]));
            assert_eq!(a.payload.integer as u64, f);
            actions += 1;
        }
        assert!(actions >= 2);
        let freed = *FREED.lock().unwrap();
        assert_eq!(rfFetchRelease(ctx, f), RF_SUCCESS);
        assert_eq!(*FREED.lock().unwrap(), freed + 1);
        assert_eq!(rfFetchRelease(ctx, f), RF_ERROR_INVALID_HANDLE);
    }

    // POST JSON
    let (f, seen) = fetch(ctx, &server.url("/echo"), RF_HTTP_METHOD_POST, RF_FETCH_BODY_JSON, "{\"a\":1}", "");
    pump(ctx, "the POST", || unsafe { &*seen }.lock().unwrap().iter().any(|e| e.0 == RF_FETCH_EVENT_DONE));
    unsafe {
        let (mut p, mut n) = (std::ptr::null(), 0);
        assert_eq!(rfFetchGetBody(ctx, f, &mut p, &mut n), RF_SUCCESS);
        let echo = rf_util::Json::parse(std::str::from_utf8(bytes(p, n)).unwrap()).unwrap();
        assert_eq!(echo.get("method").as_str(), Some("POST"));
        assert_eq!(echo.get("body").as_str(), Some("{\"a\":1}"));
        assert!(echo.get("headers").items().iter().any(|h| h.items()[0].as_str() == Some("content-type") && h.items()[1].as_str() == Some("application/json")));
        rfFetchRelease(ctx, f);
    }

    // a failure is a DONE event with the reason
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (f, seen) = fetch(ctx, &format!("http://127.0.0.1:{port}/"), RF_HTTP_METHOD_GET, RF_FETCH_BODY_NONE, "", "");
    pump(ctx, "the refused request", || unsafe { &*seen }.lock().unwrap().iter().any(|e| e.0 == RF_FETCH_EVENT_DONE));
    assert_eq!(unsafe { &*seen }.lock().unwrap().last().unwrap().2, RF_NET_ERROR_IO);
    unsafe { rfFetchRelease(ctx, f) };

    // a WebSocket without a callback
    unsafe {
        let url = server.ws_url("/ws");
        let mut info: RfSocketInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_SOCKET_INFO;
        (info.url, info.urlLength) = (url.as_ptr() as *const c_char, url.len());
        info.kind = RF_SOCKET_WEBSOCKET;
        let mut sock: RfSocket = 0;
        assert_eq!(rfSocketOpen(ctx, &info, None, std::ptr::null_mut(), None, &mut sock), RF_SUCCESS);
        let mut texts = Vec::new();
        let mut take = |want: usize| {
            pump(ctx, "socket events", || {
                let mut e: RfSocketEvent = std::mem::zeroed();
                while rfSocketNextEvent(ctx, sock, &mut e) == RF_SUCCESS {
                    texts.push((e.r#type, String::from_utf8_lossy(bytes(e.text.cast::<u8>(), e.textLength)).into_owned(), e.code));
                }
                texts.len() >= want
            });
        };
        take(2);
        let hi = "hi";
        assert_eq!(rfSocketSend(ctx, sock, hi.as_ptr(), hi.len(), 0), RF_SUCCESS);
        take(3);
        assert_eq!(rfSocketClose(ctx, sock, 1000, std::ptr::null(), 0), RF_SUCCESS);
        take(4);
        drop(take);
        assert_eq!(texts[0].0, RF_SOCKET_EVENT_OPEN);
        assert_eq!((texts[1].0, texts[1].1.as_str()), (RF_SOCKET_EVENT_TEXT, "welcome"));
        assert_eq!((texts[2].0, texts[2].1.as_str()), (RF_SOCKET_EVENT_TEXT, "echo hi"));
        assert_eq!((texts[3].0, texts[3].2), (RF_SOCKET_EVENT_CLOSE, 1000));
        let mut st = 0;
        assert_eq!(rfSocketGetState(ctx, sock, &mut st), RF_SUCCESS);
        assert_eq!(st, RF_SOCKET_CLOSED);
        assert_eq!(rfSocketRelease(ctx, sock), RF_SUCCESS);
    }
    unsafe { rfDestroyContext(ctx) };
}
