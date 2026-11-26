//! URL parsing and RFC 3986 reference resolution.

use rf_http::{Error, join, origin, parse_url};

#[test]
fn rfc3986_normal_examples() {
    let base = "http://a/b/c/d;p?q";
    let cases = [
        ("g:h", "g:h"),
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g#s", "http://a/b/c/g#s"),
        ("g?y#s", "http://a/b/c/g?y#s"),
        (";x", "http://a/b/c/;x"),
        ("g;x", "http://a/b/c/g;x"),
        ("g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../", "http://a/"),
        ("../../g", "http://a/g"),
    ];
    for (rel, want) in cases {
        assert_eq!(join(base, rel).unwrap(), want, "join({base:?}, {rel:?})");
    }
}

#[test]
fn rfc3986_abnormal_examples() {
    let base = "http://a/b/c/d;p?q";
    let cases = [
        ("../../../g", "http://a/g"),
        ("../../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        (".g", "http://a/b/c/.g"),
        ("g..", "http://a/b/c/g.."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("./g/.", "http://a/b/c/g/"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("g?y/./x", "http://a/b/c/g?y/./x"),
        ("g?y/../x", "http://a/b/c/g?y/../x"),
        ("g#s/./x", "http://a/b/c/g#s/./x"),
        ("g#s/../x", "http://a/b/c/g#s/../x"),
    ];
    for (rel, want) in cases {
        assert_eq!(join(base, rel).unwrap(), want, "join({base:?}, {rel:?})");
    }
}

#[test]
fn join_edge_cases() {
    assert_eq!(join("http://h", "x").unwrap(), "http://h/x");
    assert_eq!(join("http://h:81/a/b", "https://o/p/../q").unwrap(), "https://o/q");
    assert_eq!(join("https://h/a/b", "//cdn.example/x.png").unwrap(), "https://cdn.example/x.png");
    assert!(matches!(join("no/scheme", "x"), Err(Error::InvalidUrl(_))));
}

#[test]
fn parse_http_urls() {
    let u = parse_url("http://Host.example:8080/p/q?x=1#frag").unwrap();
    assert_eq!((&*u.scheme, u.host, u.port, &*u.path_and_query), ("http", "Host.example", 8080, "/p/q?x=1"));
    assert_eq!(u.authority(), "Host.example:8080");

    let u = parse_url("HTTPS://h").unwrap();
    assert_eq!((&*u.scheme, u.port, &*u.path_and_query), ("https", 443, "/"));
    assert_eq!(u.authority(), "h");

    let u = parse_url("http://h?x").unwrap();
    assert_eq!(&*u.path_and_query, "/?x");

    let u = parse_url("http://[::1]:99/x").unwrap();
    assert_eq!((u.host, u.port), ("::1", 99));
    assert_eq!(u.authority(), "[::1]:99");

    for bad in ["ftp://h/", "h/x", "http:///x", "http://h:0/", "http://h:99999/", "http://u@h/", "http://h/a b"] {
        assert!(matches!(parse_url(bad), Err(Error::InvalidUrl(_))), "{bad}");
    }
}

#[test]
fn origins() {
    assert_eq!(origin("http://h/x?y").as_deref(), Some("http://h:80"));
    assert_eq!(origin("https://h:8443/").as_deref(), Some("https://h:8443"));
    assert_eq!(origin("http://[::1]/").as_deref(), Some("http://[::1]:80"));
    assert_eq!(origin("mailto:x@y"), None);
}
