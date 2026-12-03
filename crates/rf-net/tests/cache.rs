//! The HTTP cache: against the mock transport (no network), and through
//! the OS stack against the local test server (skipped, with a message,
//! when the stack is missing). No other host is contacted.

mod server;

use rf_net::{Cache, CacheMode, Client, MockResponse, MockTransport, Request};
use server::Server;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A server of its own and a client on the system stack with a cache of
/// its own (so one test does not see what another stored), or None (skip).
fn setup() -> Option<(Server, Client)> {
    if let Err(e) = rf_net::system_name() {
        eprintln!("skipped: no system network stack ({e})");
        return None;
    }
    let server = Server::start();
    let client = Client::new().base_url(&server.url("/")).cache(Some(Arc::new(Cache::new())));
    Some((server, client))
}

// region: cache
#[test]
fn a_fresh_response_needs_no_request() {
    let mock = MockTransport::new();
    let served = Arc::new(AtomicUsize::new(0));
    let count = served.clone();
    mock.on("GET", "/logo.png", move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        MockResponse::text("the picture").header("Cache-Control", "max-age=3600")
    });
    let client = Client::with_transport(mock.clone());

    let first = client.get("http://cdn.test/logo.png").wait().unwrap();
    assert!(!first.from_cache);
    // the second answer comes from the cache: the server is not asked
    let second = client.get("http://cdn.test/logo.png").wait().unwrap();
    assert!(second.from_cache);
    assert_eq!(second.text(), "the picture");
    assert_eq!(served.load(Ordering::SeqCst), 1);

    // a request can go around the cache, as fetch's `cache` option
    let again = client.fetch(Request::get("http://cdn.test/logo.png").cache(CacheMode::Reload)).wait().unwrap();
    assert!(!again.from_cache);
    assert_eq!(served.load(Ordering::SeqCst), 2);
}
// endregion: cache

#[test]
fn mock_etag_post_and_only_if_cached() {
    let mock = MockTransport::new();
    mock.on("GET", "/doc", |r| match r.headers.get("if-none-match") {
        Some("\"v1\"") => MockResponse::new(304).header("ETag", "\"v1\"").header("X-Checked", "yes"),
        _ => MockResponse::text("the document").header("ETag", "\"v1\"").header("Cache-Control", "no-cache"),
    });
    mock.on("POST", "/doc", |_| MockResponse::new(204));
    let client = Client::with_transport(mock.clone()).base_url("http://api.test/");
    // only the cache, and nothing is there: what a browser answers
    let none = client.fetch(Request::get("doc").cache(CacheMode::OnlyIfCached)).wait().unwrap();
    assert_eq!((none.status, mock.requests().len()), (504, 0));

    assert!(!client.get("doc").wait().unwrap().from_cache);
    let checked = client.get("doc").wait().unwrap();
    // a 304: the kept body, as a 200, with the new headers
    assert_eq!((checked.status, checked.text().as_str(), checked.from_cache), (200, "the document", true));
    assert_eq!(checked.header("x-checked"), Some("yes"));
    assert_eq!(mock.requests()[1].headers.get("if-none-match"), Some("\"v1\""));
    let kept = client.fetch(Request::get("doc").cache(CacheMode::OnlyIfCached)).wait().unwrap();
    assert_eq!((kept.status, kept.from_cache, mock.requests().len()), (200, true, 2));

    // a streamed response does not use the cache
    let streamed = client.fetch(Request::get("doc").streaming()).wait().unwrap();
    assert!(!streamed.from_cache && mock.requests()[2].headers.get("if-none-match").is_none());
    // a condition of the app is the app's business: the 304 comes through
    let own = client.fetch(Request::get("doc").header("If-None-Match", "\"v1\"")).wait().unwrap();
    assert_eq!((own.status, own.from_cache), (304, false));

    // a POST changes the document: what is kept is forgotten
    assert_eq!(client.fetch(Request::post("doc").text("new")).wait().unwrap().status, 204);
    let after = client.get("doc").wait().unwrap();
    assert!(!after.from_cache);
    assert_eq!(mock.requests().last().unwrap().headers.get("if-none-match"), None);

    // no cache at all
    let plain = client.clone().cache(None);
    assert!(plain.http_cache().is_none());
    assert!(!plain.get("doc").wait().unwrap().from_cache);
    assert_eq!(mock.requests().last().unwrap().headers.get("if-none-match"), None);
}

#[test]
fn mock_credentials_are_kept_apart() {
    let mock = MockTransport::new();
    mock.on("GET", "/me", |r| MockResponse::text(r.headers.get("authorization").unwrap_or("nobody")).header("Cache-Control", "private, max-age=60"));
    mock.on("GET", "/login", |_| MockResponse::text("ok").header("Set-Cookie", "sid=1; Path=/").header("Cache-Control", "max-age=60"));
    mock.on("GET", "/page", |r| MockResponse::text(r.headers.get("cookie").unwrap_or("no cookie")).header("Cache-Control", "max-age=60"));
    let cache = Arc::new(Cache::new());
    let client = |m: &Arc<MockTransport>| Client::with_transport(m.clone()).base_url("http://api.test/").cache(Some(cache.clone()));
    let (ann, bob) = (client(&mock), client(&mock));
    // two tokens: two responses
    assert_eq!(ann.fetch(Request::get("me").bearer("ann")).wait().unwrap().text(), "Bearer ann");
    assert_eq!(bob.fetch(Request::get("me").bearer("bob")).wait().unwrap().text(), "Bearer bob");
    let again = ann.fetch(Request::get("me").bearer("ann")).wait().unwrap();
    assert_eq!((again.text().as_str(), again.from_cache), ("Bearer ann", true));
    assert_eq!(bob.get("me").wait().unwrap().text(), "nobody");
    // cookies of a jar: its client only, and Set-Cookie is not played again
    assert!(!ann.get("login").wait().unwrap().from_cache);
    assert_eq!(ann.get("page").wait().unwrap().text(), "sid=1");
    let kept = ann.get("page").wait().unwrap();
    assert_eq!((kept.text().as_str(), kept.from_cache), ("sid=1", true));
    let other = bob.get("page").wait().unwrap();
    assert_eq!((other.text().as_str(), other.from_cache), ("no cookie", false));
    // bob gets the kept /login, and with it no cookie
    let login = bob.get("login").wait().unwrap();
    assert!(login.from_cache && login.header("set-cookie").is_none());
    assert!(bob.cookies().cookies().is_empty());
}

#[test]
fn fresh_responses_come_from_the_cache() {
    let Some((server, client)) = setup() else { return };
    let first = client.get("cache/fresh").wait().unwrap();
    assert_eq!((first.text().as_str(), first.from_cache), ("fresh 1", false));
    for _ in 0..5 {
        let r = client.get("cache/fresh").wait().unwrap();
        assert_eq!((r.status, r.text().as_str(), r.from_cache), (200, "fresh 1", true));
    }
    assert_eq!(server.hits("/cache/fresh"), 1);
    let stats = client.http_cache().unwrap().stats();
    eprintln!("6 requests for a fresh response: the server saw {}, the cache answered {}", server.hits("/cache/fresh"), stats.hits);
    assert_eq!((stats.hits, stats.stored), (5, 1));
    // around the cache, and a new copy
    assert_eq!(client.fetch(Request::get("cache/fresh").cache(CacheMode::NoStore)).wait().unwrap().text(), "fresh 2");
    assert_eq!(client.get("cache/fresh").wait().unwrap().text(), "fresh 1");
    assert_eq!(client.fetch(Request::get("cache/fresh").cache(CacheMode::Reload)).wait().unwrap().text(), "fresh 3");
    assert_eq!(client.get("cache/fresh").wait().unwrap().text(), "fresh 3");
    // the server forbids it
    assert_eq!(client.get("cache/no-store").wait().unwrap().text(), "no-store 1");
    assert_eq!(client.get("cache/no-store").wait().unwrap().text(), "no-store 2");
    // "private" is fine for the cache of one user
    client.get("cache/private").wait().unwrap();
    assert!(client.get("cache/private").wait().unwrap().from_cache);
}

#[test]
fn stale_responses_are_checked_with_the_server() {
    let Some((server, client)) = setup() else { return };
    assert_eq!(client.get("cache/etag").wait().unwrap().text(), "etag 1");
    for i in 2..5 {
        let r = client.get("cache/etag").wait().unwrap();
        // the body is the kept one; the headers are those of the 304
        assert_eq!((r.status, r.text().as_str(), r.from_cache), (200, "etag 1", true));
        assert_eq!(r.header("x-fresh"), Some(i.to_string().as_str()));
    }
    assert_eq!((server.hits("/cache/etag"), server.not_modified()), (4, 3));
    assert_eq!(client.get("cache/modified").wait().unwrap().text(), "modified 1");
    let r = client.get("cache/modified").wait().unwrap();
    assert_eq!((r.text().as_str(), r.from_cache), ("modified 1", true));
    assert_eq!(server.not_modified(), 4);
    eprintln!("4 requests for an ETag response: 1 full answer, {} times 304", 3);
    assert_eq!(client.http_cache().unwrap().stats().revalidated, 4);
}

#[test]
fn vary_keeps_one_response_for_each_request_kind() {
    let Some((server, client)) = setup() else { return };
    let get = |lang: &str| client.fetch(Request::get("cache/vary").header("X-Lang", lang)).wait().unwrap();
    assert_eq!(get("de").text(), "de 1");
    assert!(get("de").from_cache);
    // another language: the kept response is not for this request
    assert_eq!(get("en").text(), "en 2");
    assert!(get("en").from_cache);
    // both are kept
    assert_eq!(get("de").text(), "de 1");
    assert_eq!(server.hits("/cache/vary"), 2);
}

/// The headers of a real API behind a CDN: `max-age=0` (the `s-maxage` is
/// for the CDN, not for us), a weak ETag, `Vary: Origin`.
#[test]
fn an_api_answer_is_kept_and_checked_at_every_use() {
    let Some((server, client)) = setup() else { return };
    let first = client.get("cache/api").wait().unwrap();
    assert_eq!((first.text().as_str(), first.from_cache), ("{\"n\":1}", false));
    for i in 2..6 {
        let r = client.get("cache/api").wait().unwrap();
        // a 304 each time: the kept body, as a 200
        assert_eq!((r.status, r.text().as_str(), r.from_cache), (200, "{\"n\":1}", true));
        assert_eq!(r.header("x-fresh"), Some(i.to_string().as_str()));
        assert_eq!(r.content_type().as_deref(), Some("application/json"));
    }
    assert_eq!((server.hits("/cache/api"), server.not_modified()), (5, 4));
    // another Origin is another answer
    let other = client.fetch(Request::get("cache/api").header("Origin", "https://app.test")).wait().unwrap();
    assert_eq!((other.text().as_str(), other.from_cache), ("{\"n\":6}", false));
    assert!(client.get("cache/api").wait().unwrap().from_cache);
    let stats = client.http_cache().unwrap().stats();
    assert_eq!((stats.hits, stats.revalidated, stats.stored, stats.bytes_saved), (0, 5, 2, 5 * 7));
    // with a token: kept for that token, and gone at sign-out
    let me = |token: &str| client.fetch(Request::get("cache/api").bearer(token)).wait().unwrap();
    assert!(!me("ann").from_cache);
    assert!(me("ann").from_cache);
    assert!(!me("bob").from_cache);
    client.forget_account("Bearer ann");
    assert!(!me("ann").from_cache);
    assert!(me("bob").from_cache);
}

/// The headers of a picture on a CDN: a year, `immutable`. It is loaded
/// once, also over a restart of the app (the disk store).
#[test]
fn an_immutable_picture_is_never_asked_for_again() {
    let Some((server, _)) = setup() else { return };
    let dir = std::env::temp_dir().join(format!("rf-net-picture-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let start_app = || {
        let cache = Cache::new();
        cache.set_disk(Some(&dir), rf_http::cache::default_disk_limit(&dir));
        Client::new().base_url(&server.url("/")).cache(Some(Arc::new(cache)))
    };
    let client = start_app();
    assert_eq!(client.get("cache/picture").wait().unwrap().text(), "picture 1");
    for _ in 0..3 {
        let r = client.get("cache/picture").wait().unwrap();
        assert_eq!((r.text().as_str(), r.from_cache, r.content_type().as_deref()), ("picture 1", true, Some("image/png")));
    }
    assert!(client.http_cache().unwrap().disk_size() > 0);
    // the app starts again
    let client = start_app();
    let r = client.get("cache/picture").wait().unwrap();
    assert_eq!((r.text().as_str(), r.from_cache), ("picture 1", true));
    assert_eq!(server.hits("/cache/picture"), 1);
    // the system emptied the cache folder: one more load, no error
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(start_app().get("cache/picture").wait().unwrap().text(), "picture 2");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_redirect_for_good_is_kept() {
    let Some((server, client)) = setup() else { return };
    for _ in 0..3 {
        let r = client.get("cache/moved").wait().unwrap();
        assert_eq!((r.text().as_str(), r.redirected), ("fresh 1", true));
        assert!(r.url.ends_with("/cache/fresh"));
    }
    assert_eq!((server.hits("/cache/moved"), server.hits("/cache/fresh")), (1, 1));
    let r = client.fetch(Request::get("cache/moved").redirect(rf_net::Redirect::Manual)).wait().unwrap();
    assert_eq!((r.status, r.from_cache, r.header("location")), (301, true, Some("/cache/fresh")));
}

#[test]
fn the_disk_store_lives_longer_than_the_client() {
    let Some((server, _)) = setup() else { return };
    let dir = std::env::temp_dir().join(format!("rf-net-cache-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let with_disk = || {
        let cache = Cache::new();
        cache.set_disk(Some(&dir), 1 << 20);
        Client::new().base_url(&server.url("/")).cache(Some(Arc::new(cache)))
    };
    assert_eq!(with_disk().get("cache/fresh").wait().unwrap().text(), "fresh 1");
    // a new cache on the same folder, as after a restart of the app
    let r = with_disk().get("cache/fresh").wait().unwrap();
    assert_eq!((r.text().as_str(), r.from_cache), ("fresh 1", true));
    assert_eq!(server.hits("/cache/fresh"), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// renderfi's asset loader (`rf_http::get`) and `fetch` use the same
/// connections and the same cache.
#[test]
fn assets_and_fetch_share_connections_and_the_cache() {
    if rf_net::system_name().is_err() {
        eprintln!("skipped: no system network stack");
        return;
    }
    let server = Server::start();
    // a client with the cache of the process, as an app has it
    let client = Client::new().base_url(&server.url("/"));
    let asset = |path: &str| {
        let url = server.url(path);
        let mut req = rf_http::Request::new(&url);
        // the OS stack for http:// too (https always uses it)
        req.backend = rf_http::Backend::System;
        String::from_utf8(rf_http::get(&req).unwrap().body).unwrap()
    };
    for i in 0..10 {
        assert_eq!(asset(&format!("/small?asset={i}")), "ok");
        assert_eq!(client.get(&format!("small?fetch={i}")).wait().unwrap().text(), "ok");
    }
    assert_eq!(server.connections(), 1, "20 requests of both kinds, one connection");
    // fetch stores, the asset loader finds it (and the other way round)
    assert_eq!(client.get("cache/fresh").wait().unwrap().text(), "fresh 1");
    assert_eq!(asset("/cache/fresh"), "fresh 1");
    assert_eq!(asset("/cache/private"), "private 1");
    assert!(client.get("cache/private").wait().unwrap().from_cache);
    assert_eq!((server.hits("/cache/fresh"), server.hits("/cache/private")), (1, 1));
    // a 304 through the asset loader
    assert_eq!(asset("/cache/etag"), "etag 1");
    assert_eq!(asset("/cache/etag"), "etag 1");
    assert_eq!(server.not_modified(), 1);
    // a picture of the CDN kind, loaded by an <img>: once
    assert_eq!(asset("/cache/picture"), "picture 1");
    assert_eq!(asset("/cache/picture"), "picture 1");
    assert!(client.get("cache/picture").wait().unwrap().from_cache);
    assert_eq!(asset("/cache/moved"), "fresh 1");
    assert_eq!(asset("/cache/moved"), "fresh 1");
    assert_eq!((server.hits("/cache/picture"), server.hits("/cache/moved"), server.hits("/cache/fresh")), (1, 1, 1));
    // the built-in client for http:// uses the cache too
    let url = server.url("/cache/vary");
    assert_eq!(rf_http::get(&rf_http::Request::new(&url)).unwrap().body, b"none 1");
    assert_eq!(rf_http::get(&rf_http::Request::new(&url)).unwrap().body, b"none 1");
    assert_eq!(server.hits("/cache/vary"), 1);
}
