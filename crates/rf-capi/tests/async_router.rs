//! Cancel groups (rfCreateCancelGroup, rfCancel), rfFetch in a group, and
//! the router (rfNavigate, rfGetRoute, links and back from rfInput).
//! Requests go to rf-net's test server on 127.0.0.1 and are skipped, with a
//! message, when the OS network stack is missing.
#![cfg(all(feature = "net", feature = "router"))]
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

fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

fn node(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    unsafe { rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n) };
    n
}

fn group(ctx: RfContext, parent: RfCancelGroup, node: RfNode, timeout_ms: u32) -> RfCancelGroup {
    let info = RfCancelGroupInfo { sType: RF_STRUCTURE_TYPE_CANCEL_GROUP_INFO, pNext: std::ptr::null(), parent, node, timeoutMs: timeout_ms };
    let mut g = 0;
    assert_eq!(unsafe { rfCreateCancelGroup(ctx, &info, &mut g) }, RF_SUCCESS);
    g
}

fn reason(ctx: RfContext, g: RfCancelGroup) -> RfCancelReason {
    let mut r = -1;
    assert_eq!(unsafe { rfGetCancelReason(ctx, g, &mut r) }, RF_SUCCESS);
    r
}

/// rfUpdate until `done` holds (10 s at most).
fn pump(ctx: RfContext, what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn cancel_groups_end_by_hand_by_time_by_parent_and_with_their_node() {
    let ctx = context();
    load(ctx, r#"<box><box id="screen"/></box>"#);
    let app = group(ctx, 0, 0, 0);
    let screen = group(ctx, app, node(ctx, "screen"), 0);
    let search = group(ctx, screen, 0, 0);
    assert_eq!(reason(ctx, search), RF_CANCEL_REASON_NONE);
    // the screen goes: its groups end
    assert_eq!(unsafe { rfDestroyNode(ctx, node(ctx, "screen")) }, RF_SUCCESS);
    unsafe { rfUpdate(ctx, 100.0, 100.0) };
    assert_eq!(reason(ctx, screen), RF_CANCEL_REASON_GONE);
    assert_eq!(reason(ctx, search), RF_CANCEL_REASON_GONE);
    assert_eq!(reason(ctx, app), RF_CANCEL_REASON_NONE);
    // by hand: the first reason stays
    let child = group(ctx, app, 0, 0);
    assert_eq!(unsafe { rfCancel(ctx, app) }, RF_SUCCESS);
    assert_eq!(reason(ctx, child), RF_CANCEL_REASON_CANCELLED);
    assert_eq!(unsafe { rfCancel(ctx, screen) }, RF_SUCCESS);
    assert_eq!(reason(ctx, screen), RF_CANCEL_REASON_GONE);
    // by time
    let timed = group(ctx, 0, 0, 20);
    pump(ctx, "the timeout", || reason(ctx, timed) == RF_CANCEL_REASON_TIMEOUT);
    // a destroyed handle
    assert_eq!(unsafe { rfDestroyCancelGroup(ctx, timed) }, RF_SUCCESS);
    assert_eq!(unsafe { rfCancel(ctx, timed) }, RF_ERROR_INVALID_HANDLE);
    unsafe { rfDestroyContext(ctx) };
}

/// What the callback saw: (thread, type, error) per event.
type Seen = Mutex<Vec<(std::thread::ThreadId, RfFetchEventType, RfNetError)>>;

unsafe extern "C" fn on_fetch(user: *mut c_void, _fetch: RfFetch, ev: *const RfFetchEvent) {
    let seen = unsafe { &*(user as *const Seen) };
    let e = unsafe { &*ev };
    seen.lock().unwrap().push((std::thread::current().id(), e.r#type, e.error));
}

fn fetch(ctx: RfContext, url: &str, group: RfCancelGroup, seen: &Seen) -> RfFetch {
    let mut info: RfFetchInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_FETCH_INFO;
    (info.url, info.urlLength) = (url.as_ptr() as *const c_char, url.len());
    info.cancelGroup = group;
    let mut f: RfFetch = 0;
    assert_eq!(unsafe { rfFetch(ctx, &info, Some(on_fetch), seen as *const Seen as *mut c_void, None, &mut f) }, RF_SUCCESS);
    f
}

fn ended(seen: &Seen) -> Option<RfNetError> {
    seen.lock().unwrap().iter().find(|e| e.1 == RF_FETCH_EVENT_DONE).map(|e| e.2)
}

#[test]
fn requests_of_a_group_stop_together_and_answer_on_the_owner_thread() {
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return;
    }
    let ctx = context();
    let server = server::Server::start();
    let page = group(ctx, 0, 0, 0);
    // done before the cancel: it keeps its answer
    let quick = Seen::default();
    let f0 = fetch(ctx, &server.url("/api/items"), page, &quick);
    pump(ctx, "the quick request", || ended(&quick).is_some());
    assert_eq!(ended(&quick), Some(RF_NET_OK));
    // two slow ones in the group: one rfCancel stops both
    let (a, b) = (Seen::default(), Seen::default());
    let f1 = fetch(ctx, &server.url("/stall"), page, &a);
    let f2 = fetch(ctx, &server.url("/stall"), group(ctx, page, 0, 0), &b);
    unsafe { rfUpdate(ctx, 300.0, 200.0) };
    assert_eq!(unsafe { rfCancel(ctx, page) }, RF_SUCCESS);
    pump(ctx, "the cancelled requests", || ended(&a).is_some() && ended(&b).is_some());
    assert_eq!((ended(&a), ended(&b)), (Some(RF_NET_ERROR_CANCELLED), Some(RF_NET_ERROR_CANCELLED)));
    assert_eq!(ended(&quick), Some(RF_NET_OK));
    // a group that times out (AbortSignal.timeout)
    let c = Seen::default();
    let f3 = fetch(ctx, &server.url("/stall"), group(ctx, 0, 0, 50), &c);
    pump(ctx, "the timeout", || ended(&c).is_some());
    assert_eq!(ended(&c), Some(RF_NET_ERROR_TIMEOUT));
    // every event came on this thread, in rfUpdate
    let me = std::thread::current().id();
    for s in [&quick, &a, &b, &c] {
        assert!(s.lock().unwrap().iter().all(|e| e.0 == me));
    }
    for f in [f0, f1, f2, f3] {
        unsafe { rfFetchRelease(ctx, f) };
    }
    unsafe { rfDestroyContext(ctx) };
}

// region: c-router
const APP: &str = r#"<box>
  <nav-link id="to-user" to="/users/7">User 7</nav-link>
  <routes>
    <route path="/"><text id="home">Home</text></route>
    <route path="/users/:id"><text id="user" text={route.params.id}/></route>
    <route path="*"><text id="missing">Not found</text></route>
  </routes>
</box>"#;
// endregion

fn navigate(ctx: RfContext, kind: RfNavigateKind, url: &str, delta: i32) -> RfResult {
    let mut info: RfNavigateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_NAVIGATE_INFO;
    info.kind = kind;
    (info.url, info.urlLength) = (url.as_ptr() as *const c_char, url.len());
    info.delta = delta;
    unsafe { rfNavigate(ctx, &info) }
}

fn route(ctx: RfContext) -> (String, String, bool) {
    let mut r: RfRouteInfo = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetRoute(ctx, &mut r) }, RF_SUCCESS);
    let s = |p: *const c_char, n: usize| String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).into_owned();
    (s(r.url, r.urlLength), s(r.pattern, r.patternLength), r.canGoBack != 0)
}

/// The actions queued now: (event, name).
fn actions(ctx: RfContext) -> Vec<(RfActionEvent, String)> {
    let mut out = Vec::new();
    loop {
        let mut a: RfAction = unsafe { std::mem::zeroed() };
        if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
            return out;
        }
        out.push((a.event, String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(a.name as *const u8, a.nameLength) }).into_owned()));
    }
}

fn input(ctx: RfContext, e: RfInputEvent) {
    assert_eq!(unsafe { rfInput(ctx, &e) }, RF_SUCCESS);
}

#[test]
fn the_router_from_c() {
    let ctx = context();
    let mut features = 0;
    unsafe { rfGetFeatures(&mut features) };
    assert_ne!(features & RF_FEATURE_ROUTER_BIT, 0);
    let mut r: RfRouteInfo = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetRoute(ctx, &mut r) }, RF_EMPTY, "before the start");
    load(ctx, APP);
    assert_eq!(navigate(ctx, RF_NAVIGATE_START, "/", 0), RF_SUCCESS);
    assert_ne!(node(ctx, "home"), 0);
    assert_eq!(actions(ctx), [(RF_ACTION_NAVIGATE, "/".to_string())]);
    unsafe { rfUpdate(ctx, 300.0, 200.0) };

    // a click on a link: a navigation, not the link's own action
    let link = node(ctx, "to-user");
    let mut rect: RfRect = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetLayout(ctx, link, &mut rect) }, RF_SUCCESS);
    let (x, y) = (rect.x + 2.0, rect.y + 2.0);
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    (e.x, e.y) = (x, y);
    e.r#type = RF_INPUT_POINTER_DOWN;
    input(ctx, e);
    e.r#type = RF_INPUT_POINTER_UP;
    input(ctx, e);
    assert_eq!(actions(ctx), [(RF_ACTION_NAVIGATE, "/users/7".to_string())]);
    assert_eq!(route(ctx), ("/users/7".to_string(), "/users/:id".to_string(), true));
    assert_ne!(node(ctx, "user"), 0);

    // a deep link of the app's scheme
    let mut info: RfNavigateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_NAVIGATE_INFO;
    info.kind = RF_NAVIGATE_PUSH;
    let (url, scheme) = ("demo://nowhere", "demo");
    (info.url, info.urlLength) = (url.as_ptr() as *const c_char, url.len());
    (info.scheme, info.schemeLength) = (scheme.as_ptr() as *const c_char, scheme.len());
    assert_eq!(unsafe { rfNavigate(ctx, &info) }, RF_SUCCESS);
    assert_ne!(node(ctx, "missing"), 0);
    let other = "mailto:x@y";
    (info.url, info.urlLength) = (other.as_ptr() as *const c_char, other.len());
    assert_eq!(unsafe { rfNavigate(ctx, &info) }, RF_EMPTY);
    actions(ctx);

    // Alt+Left: back
    let mut k: RfInputEvent = unsafe { std::mem::zeroed() };
    k.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    k.r#type = RF_INPUT_KEY_DOWN;
    k.key = RF_KEY_LEFT;
    k.modifiers = RF_MODIFIER_ALT_BIT;
    input(ctx, k);
    assert_eq!(actions(ctx), [(RF_ACTION_NAVIGATE, "/users/7".to_string())]);
    assert_eq!(navigate(ctx, RF_NAVIGATE_GO, "", -1), RF_SUCCESS);
    assert_eq!(route(ctx).0, "/");
    assert_eq!(navigate(ctx, RF_NAVIGATE_GO, "", -1), RF_EMPTY, "no entry before the first");
    unsafe { rfDestroyContext(ctx) };
}
