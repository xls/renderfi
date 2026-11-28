//! Bug hunt: the sandbox of documents that are not trusted
//! (docs/security.md). Each ignored test fails because of a bug.
//!
//! Servers run on 127.0.0.1 only.

use renderfi::{DocumentLimits, DocumentPolicy, DocumentSource, HttpAssets, NodeId, OriginPolicy, Ui};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Handler = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// A tiny HTTP server: its base URL.
fn server(handler: Handler) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = handler.clone();
            std::thread::spawn(move || serve(stream, &handler));
        }
    });
    base
}

fn serve(mut s: TcpStream, handler: &Handler) {
    let mut req = Vec::new();
    let mut buf = [0u8; 1024];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or_default().to_string();
    let path = line.split(' ').nth(1).unwrap_or("/").to_string();
    match handler(&path) {
        Some(body) => {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
        None => {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
}

/// A 3x2 QOI image.
fn qoi() -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, 9, 9, 9, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

/// Update until nothing loads any more (at most 10 seconds).
fn settle(ui: &mut Ui) {
    let t = Instant::now();
    loop {
        ui.update(400.0, 300.0);
        if ui.assets_pending() == 0 {
            ui.update(400.0, 300.0);
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "loads did not end");
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// An app: a 400x300 root and a 200x100 container at (100, 100).
fn app() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 400; height: 300; background-color: #000000; flex-direction: column; align-items: flex-start">
                 <box id="frame" style="position: absolute; left: 100; top: 100; width: 200; height: 100"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let frame = ui.find("frame").unwrap();
    (ui, frame)
}

fn local_origins() -> OriginPolicy {
    OriginPolicy::same_origin().allow_scheme("http").allow_private_hosts()
}

/// The names of all actions that reached the app.
fn leaked(ui: &mut Ui) -> Vec<String> {
    ui.take_actions().iter().map(|a| a.name.to_string()).collect()
}

/// BUG (security, threat 2 of docs/security.md): the action allowlist does
/// not see the `on-error` and `on-load` actions of an `<include>` that is
/// handled while the document is built. `finish_includes` (assets/refs.rs)
/// sends them with the node the markup was built into. For a document that
/// node is the container, which is a node of the app. `filter_actions`
/// (sandbox.rs) asks `document_of(action.node)`; that looks only at the
/// parents of the node, so for the container it says "not in a document"
/// and the action passes.
///
/// So a document with the strictest policy, with no allowed action at
/// all, sends any action name to the app at load time, with no click.
#[test]
#[ignore = "bug: an include's on-error action of a document passes the action allowlist"]
fn an_include_cannot_send_an_action_that_is_not_on_the_list() {
    let (mut ui, frame) = app();
    // markup text without a base can load no files: the include fails, and
    // its on-error action is sent
    let doc = r#"<box><include src="nothing.rfml" on-error="account.delete"/></box>"#;
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    let got = leaked(&mut ui);
    assert!(got.is_empty(), "these actions reached the app: {got:?}; blocked: {:?}", ui.blocked_actions().iter().map(|b| b.name.clone()).collect::<Vec<_>>());
}

/// The same hole with `on-load`: a file of the document's own bundle is
/// included at once, and the action leaves.
#[test]
#[ignore = "bug: an include's on-load action of a document passes the action allowlist"]
fn an_include_of_a_bundle_cannot_send_an_action_either() {
    let (mut ui, frame) = app();
    let files = vec![
        ("page.rfml".to_string(), br#"<box><include src="part.rfml" on-load="account.delete"/></box>"#.to_vec()),
        ("part.rfml".to_string(), b"<box/>".to_vec()),
    ];
    let bytes = rf_bundle::write_rfb(&files, true);
    ui.load_document(frame, DocumentSource::Bundle { bytes: &bytes, entry: "page.rfml" }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    let got = leaked(&mut ui);
    assert!(got.is_empty(), "these actions reached the app: {got:?}");
}

/// BUG (the same hole, second door): the `on-load` and `on-error` actions
/// of `<link rel="stylesheet">` are sent with the "owner" of the sheets
/// (`link_done` in assets/refs.rs), which is the node the markup was built
/// into: for a document from text or from a bundle that is the container
/// again. Here a text document names a stylesheet it cannot load, and a
/// bundle document names one of its own.
#[test]
#[ignore = "bug: a stylesheet link's action of a document passes the action allowlist"]
fn a_stylesheet_link_cannot_send_an_action_that_is_not_on_the_list() {
    let (mut ui, frame) = app();
    let doc = r#"<box><link rel="stylesheet" href="missing.css" on-error="account.wipe"/><box id="own"/></box>"#;
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    let mut got = leaked(&mut ui);

    let files = vec![
        ("page.rfml".to_string(), br#"<box><link rel="stylesheet" href="own.css" on-load="account.delete"/><box id="own"/></box>"#.to_vec()),
        ("own.css".to_string(), b"#own { width: 55 }".to_vec()),
    ];
    let bytes = rf_bundle::write_rfb(&files, true);
    ui.load_document(frame, DocumentSource::Bundle { bytes: &bytes, entry: "page.rfml" }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    got.extend(leaked(&mut ui));
    assert!(got.is_empty(), "these actions reached the app: {got:?}");
}

/// A probe: the same link in a document that comes from a server. There
/// the markup is built into a node of the document, so the filter sees it.
#[test]
#[ignore = "hunt: probe"]
fn probe_a_stylesheet_link_of_a_remote_document() {
    let site = server(Arc::new(|path: &str| match path {
        "/page.rfml" => Some(br#"<box><link rel="stylesheet" href="own.css" on-load="account.delete"/><link rel="stylesheet" href="missing.css" on-error="account.wipe"/><include src="nothing.rfml" on-error="account.gone"/><box id="own"/></box>"#.to_vec()),
        "/own.css" => Some(b"#own { width: 55 }".to_vec()),
        _ => None,
    }));
    let (mut ui, frame) = app();
    ui.set_url_source(HttpAssets::new());
    let policy = DocumentPolicy::untrusted().origins(local_origins());
    ui.load_document(frame, DocumentSource::File(&format!("{site}/page.rfml")), &policy).unwrap();
    settle(&mut ui);
    let own = ui.find_in_document(frame, "own").expect("the document loaded");
    assert_eq!(ui.layout(own).unwrap().rect.width, 55.0, "the stylesheet loaded");
    let got = leaked(&mut ui);
    assert!(got.is_empty(), "these actions reached the app: {got:?}");
}

/// BUG: the list of images that failed is one list for the app and all
/// documents, with the URL as the key (`assets.failed` in assets/mod.rs).
/// A document whose own limits refuse an image (here: its pixel limit)
/// puts the URL on that list. When the app's own markup asks for the same
/// URL later, `load_image_src` finds it on the list and shows a broken
/// image without a request. So a document can take away images of the app
/// (every URL of an origin its policy allows; the app's CDN is the usual
/// one on that list).
#[test]
#[ignore = "bug: an image refused for a document stays broken for the app"]
fn an_image_refused_for_a_document_still_loads_for_the_app() {
    let cdn = server(Arc::new(|path: &str| match path {
        "/logo.qoi" => Some(qoi()),
        _ => None,
    }));
    let cdn2 = cdn.clone();
    let site = server(Arc::new(move |path: &str| match path {
        "/page.rfml" => Some(format!(r#"<box><image id="theirs" src="{cdn2}/logo.qoi"/></box>"#).into_bytes()),
        _ => None,
    }));
    let (mut ui, frame) = app();
    ui.set_url_source(HttpAssets::new());
    // the document may use the CDN, but only images of up to 4 pixels (the logo has 6)
    let policy = DocumentPolicy::untrusted().origins(local_origins().allow_origin(&cdn)).limits(DocumentLimits { image_pixels: 4, ..DocumentLimits::default() });
    ui.load_document(frame, DocumentSource::File(&format!("{site}/page.rfml")), &policy).unwrap();
    settle(&mut ui);
    let theirs = ui.find_in_document(frame, "theirs").expect("the document loaded");
    assert_eq!(ui.layout(theirs).unwrap().rect.width, 0.0, "the document's limit refuses the image");
    ui.take_warnings();

    // now the app shows the same logo in its own markup
    let mine = ui.load_markup(&format!(r#"<image id="mine" src="{cdn}/logo.qoi"/>"#)).unwrap();
    let root = ui.find("root").unwrap();
    ui.append_child(root, mine).unwrap();
    settle(&mut ui);
    let w = ui.layout(mine).unwrap().rect.width;
    assert_eq!(w, 3.0, "the app's own image must load (3 pixels wide); warnings: {:?}", ui.take_warnings());
}

fn doc_width(ui: &Ui, frame: NodeId, id: &str) -> f32 {
    ui.layout(ui.find_in_document(frame, id).unwrap()).unwrap().rect.width
}

const VALUE_RULES_DOC: &str = r##"<box style="flex-direction: column; align-items: flex-start">
    <style>
      box { width: 10; height: 2 }
      #plain[class="plain"] { width: 70 }
      #prefix[class^="pre"] { width: 71 }
      #anycase[class="ANYCASE" i] { width: 72 }
      #innot:not([class="zzz"]) { width: 73 }
      #inis:is([class="inis"]) { width: 74 }
      #inhas:has([class="child"]) { width: 75 }
    </style>
    <box id="plain" class="plain"/><box id="prefix" class="prefix"/><box id="anycase" class="anycase"/><box id="innot" class="innot"/><box id="inis" class="inis"/><box id="inhas" class="inhas"><box id="child" class="child"/></box>
  </box>"##;

/// BUG (security, threat 4 of docs/security.md, "data out through CSS"):
/// without `attribute_selectors` in the policy, rules that test the value
/// of an attribute must be dropped, "so CSS cannot react to values".
/// `sanitize_sheet` (sandbox.rs) drops only the exact form `[attr=value]`
/// (`AttrMatch::Equals`) and only when it is in the outer part of the
/// selector. These forms all test values and all pass:
/// `[attr^=value]` (also `$=`, `*=`, `~=`, `|=`: `AttrMatch::Op`),
/// `[attr=value i]`, and any attribute test inside `:not()`, `:is()`,
/// `:where()` or `:has()`. The prefix form is the one that reads a value
/// one character at a time.
#[test]
#[ignore = "bug: attribute value selectors other than the plain [a=b] pass the document filter"]
fn all_value_selectors_are_dropped_without_the_policy_flag() {
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: VALUE_RULES_DOC, base: None }, &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(doc_width(&ui, frame, "plain"), 10.0, "the plain form is dropped (this part works)");
    let mut alive = Vec::new();
    for (id, form) in [("prefix", "[class^=\"pre\"]"), ("anycase", "[class=\"ANYCASE\" i]"), ("innot", ":not([class=\"zzz\"])"), ("inis", ":is([class=\"inis\"])"), ("inhas", ":has([class=\"child\"])")] {
        if doc_width(&ui, frame, id) != 10.0 {
            alive.push(form);
        }
    }
    assert!(alive.is_empty(), "these value selectors still style the document: {alive:?}");
}

/// An app with two containers.
fn app2() -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 400; height: 300">
                 <box id="one" style="position: absolute; left: 0; top: 0; width: 200; height: 100"/>
                 <box id="two" style="position: absolute; left: 200; top: 0; width: 200; height: 100"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let (one, two) = (ui.find("one").unwrap(), ui.find("two").unwrap());
    (ui, one, two)
}

/// BUG: the files of a document's bundle have URLs of their own
/// (`rfdoc1://b/page.rfml`, sandbox.rs). The number is the count of loaded
/// documents, so it is easy to guess. A second document reads these files
/// when it is markup text without a base under a policy without `origins`
/// (`DocumentPolicy::untrusted()` as it is): `document_resolve` takes any
/// URL for such a document ("`_ if is_url(href)`"), and `allows` has no
/// rule for a document without a base when `origins` is not set.
/// The docs say "A bundle document reads only its bundle"; the other way
/// round, only that document should read its bundle.
#[test]
#[ignore = "bug: a document reads the files of another document's bundle"]
fn a_document_cannot_read_the_bundle_of_another_document() {
    let (mut ui, one, two) = app2();
    let files = vec![("page.rfml".to_string(), b"<box/>".to_vec()), ("private.rfml".to_string(), br#"<text id="private">the other document's file</text>"#.to_vec())];
    let bytes = rf_bundle::write_rfb(&files, true);
    ui.load_document(one, DocumentSource::Bundle { bytes: &bytes, entry: "page.rfml" }, &DocumentPolicy::untrusted()).unwrap();
    // the second document: text from anywhere, the strictest policy
    let mut found = None;
    for n in 1..4 {
        let doc = format!(r#"<box><include src="rfdoc{n}://b/private.rfml"/></box>"#);
        ui.load_document(two, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
        settle(&mut ui);
        if ui.find_in_document(two, "private").is_some() {
            found = Some(n);
            break;
        }
    }
    assert_eq!(found, None, "the second document shows a file of the first document's bundle (rfdoc{}://)", found.unwrap_or(0));
}

/// BUG (or a default that is not safe): markup text without a base, under
/// `DocumentPolicy::untrusted()`, loads markup and images from any URL,
/// also from this computer and the local network. docs/security.md says
/// "markup text without a base loads no files", but that rule is only in
/// the code path of a policy with `origins`. Without `origins` the code
/// has a rule for remote documents only ("a remote file stays on its
/// origin"); a document without a base has no origin, and everything
/// passes. `untrusted()` is documented as "allows the least".
#[test]
#[ignore = "bug: an untrusted text document without a base loads any URL"]
fn text_without_a_base_loads_no_files_under_the_untrusted_policy() {
    let local = server(Arc::new(|path: &str| match path {
        "/admin.rfml" => Some(br#"<text id="admin">a page of the local network</text>"#.to_vec()),
        _ => None,
    }));
    let (mut ui, frame) = app();
    ui.set_url_source(HttpAssets::new());
    let doc = format!(r#"<box><include src="{local}/admin.rfml"/></box>"#);
    ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(frame, "admin").is_none(), "the document shows a page from {local} (this computer)");
}
