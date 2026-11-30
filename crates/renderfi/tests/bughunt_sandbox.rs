//! Bug hunt: the sandbox of documents that are not trusted
//! (docs/security.md). Each test failed because of a bug that is fixed now;
//! the comments say what the bug was. More tests of the fixes are at the end.
//!
//! Servers run on 127.0.0.1 only.

use renderfi::{BundleAssets, DocumentLimits, DocumentPolicy, DocumentSource, HttpAssets, Input, Modifiers, NodeId, OriginPolicy, PayloadKind, PointerButton, Ui};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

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

// ---- more tests of the fixes ------------------------------------------------------

/// A server that answers every path with an empty file and notes the paths.
fn noting_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let noted = hits.clone();
    let base = server(Arc::new(move |path: &str| {
        noted.lock().unwrap().push(path.to_string());
        Some(Vec::new())
    }));
    (base, hits)
}

fn blocked(ui: &mut Ui) -> Vec<String> {
    ui.take_blocked_actions().iter().map(|b| b.name.clone()).collect()
}

/// The allowlist works both ways for the actions of includes and links: a
/// listed name passes when its payload fits, every other one is dropped
/// and is in the list of blocked actions with the document it came from.
#[test]
fn include_and_link_actions_follow_the_allowlist() {
    let (mut ui, frame) = app();
    let doc = r#"<box><include src="a.rfml" on-error="ok"/><include src="b.rfml" on-error="nope"/><link rel="stylesheet" href="c.css" on-error="ok"/><link rel="stylesheet" href="d.css" on-error="nope"/></box>"#;
    let policy = DocumentPolicy::untrusted().allow_action("ok", PayloadKind::Text(500));
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &policy).unwrap();
    settle(&mut ui);
    assert_eq!(leaked(&mut ui), ["ok", "ok"], "the listed action passes");
    let dropped = ui.take_blocked_actions();
    assert_eq!(dropped.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["nope", "nope"]);
    assert!(dropped.iter().all(|b| b.document == frame && b.event == "error"), "{dropped:?}");

    // the payload of these actions is text (the path and the error): a
    // rule for actions without a payload does not let them through
    let policy = DocumentPolicy::untrusted().allow_action("ok", PayloadKind::None);
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &policy).unwrap();
    settle(&mut ui);
    assert!(leaked(&mut ui).is_empty());
    assert_eq!(blocked(&mut ui).len(), 4);
}

/// The actions of the app's own markup are never filtered, also while a
/// document is loaded and also when their node is the container.
#[test]
fn the_apps_own_load_actions_still_pass() {
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: "<box/>", base: None }, &DocumentPolicy::untrusted()).unwrap();
    let own = ui.load_markup(r#"<box><include src="missing.rfml" on-error="app.include-failed"/></box>"#).unwrap();
    let root = ui.find("root").unwrap();
    ui.append_child(root, own).unwrap();
    settle(&mut ui);
    assert_eq!(leaked(&mut ui), ["app.include-failed"]);
    assert!(blocked(&mut ui).is_empty());
}

/// A node outside the container that widget code gave to the document (a
/// popup that the policy lets out) follows the document's allowlist, and
/// goes away with the document.
#[test]
fn a_popup_outside_the_container_is_still_the_documents() {
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: r#"<box id="owner"/>"#, base: None }, &DocumentPolicy::untrusted().allow_action("ok", PayloadKind::None)).unwrap();
    let owner = ui.find_in_document(frame, "owner").unwrap();
    let root = ui.find("root").unwrap();
    let popup = ui.load_markup(r#"<box style="position: absolute; left: 0; top: 0; width: 50; height: 50" on-click="account.delete"><box id="item" on-click="ok" style="width: 20; height: 20"/></box>"#).unwrap();
    ui.append_child(root, popup).unwrap();
    assert_eq!(ui.document_of(popup), None);
    ui.adopt_into_document(popup, owner);
    let item = ui.context().node(popup).unwrap().children[0];
    assert_eq!((ui.document_of(popup), ui.document_of(item)), (Some(frame), Some(frame)));
    ui.update(400.0, 300.0);
    let got: Vec<String> = ui.activate(popup).iter().map(|a| a.name.to_string()).collect();
    assert!(got.is_empty(), "{got:?}");
    assert_eq!(blocked(&mut ui), ["account.delete"]);
    let got: Vec<String> = ui.activate(item).iter().map(|a| a.name.to_string()).collect();
    assert_eq!(got, ["ok"], "a listed action of the popup passes");
    // a node of the app is not taken into a document by a node of the app
    let other = ui.load_markup("<box/>").unwrap();
    ui.append_child(root, other).unwrap();
    ui.adopt_into_document(other, root);
    assert_eq!(ui.document_of(other), None);

    ui.unload_document(frame);
    assert!(ui.context().node(popup).is_none(), "the popup goes with the document");
    assert!(ui.context().node(other).is_some());
}

/// Markup text without an address asks no server for anything, by any
/// way a document can name a file, with and without an origin policy.
#[test]
fn a_text_document_asks_no_server_for_anything() {
    let (site, hits) = noting_server();
    let (mut ui, frame) = app();
    ui.set_url_source(HttpAssets::new());
    let docs = [
        format!(r#"<box><link rel="stylesheet" href="{site}/link.css"/><include src="{site}/inc.rfml"/><image src="{site}/pic.qoi"/><image placeholder="{site}/ph.qoi" src="{site}/pic2.qoi"/><svg src="{site}/icon.svg"/></box>"#),
        format!(r#"<box><style>@import "{site}/import.css"; @font-face {{ font-family: F; src: url("{site}/font.ttf") }} box {{ background-image: url("{site}/bg.qoi"); font-family: F }}</style><box/></box>"#),
    ];
    for policy in [DocumentPolicy::untrusted(), DocumentPolicy::untrusted().origins(local_origins())] {
        for doc in &docs {
            // (the second text may be refused as a whole: that is fine too)
            let _ = ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &policy);
            settle(&mut ui);
        }
    }
    ui.load_document(frame, DocumentSource::Markup { text: &docs[0], base: None }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("this document has no address"), "{w}");
    let hits = hits.lock().unwrap();
    assert!(hits.is_empty(), "the server was asked for {hits:?}");
}

/// A document from the app's assets under the plain untrusted policy (no
/// origin policy) reads the files of its own folder and nothing else: no
/// other file of the app and nothing from the network.
#[test]
fn a_local_document_without_an_origin_policy_stays_in_its_folder_and_off_the_network() {
    let (site, hits) = noting_server();
    let (mut ui, frame) = app();
    ui.set_url_source(HttpAssets::new());
    let page = format!(
        r#"<box><include src="downloads/part.rfml"/><include src="app/secret.rfml"/><include src="downloads/../app/secret.rfml"/><include src="{site}/x.rfml"/><image src="{site}/p.qoi"/><link rel="stylesheet" href="{site}/s.css"/><link rel="stylesheet" href="app/look.css"/><box id="styled"/></box>"#
    );
    let files = vec![
        ("downloads/page.rfml".to_string(), page.into_bytes()),
        ("downloads/part.rfml".to_string(), br#"<text id="part">ok</text>"#.to_vec()),
        ("app/secret.rfml".to_string(), br#"<text id="app-secret">app only</text>"#.to_vec()),
        ("app/look.css".to_string(), b"#styled { width: 77 }".to_vec()),
    ];
    ui.set_assets(BundleAssets::from_rfb(rf_bundle::write_rfb(&files, true)).unwrap());
    ui.load_document(frame, DocumentSource::File("downloads/page.rfml"), &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(frame, "part").is_some(), "a file of its own folder loads");
    assert!(ui.find_in_document(frame, "app-secret").is_none(), "a file of another folder does not");
    assert_ne!(doc_width(&ui, frame, "styled"), 77.0, "nor a stylesheet of another folder");
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("outside the folder of the document"), "{w}");
    assert!(w.contains("only with an origin policy"), "{w}");
    let hits = hits.lock().unwrap();
    assert!(hits.is_empty(), "the server was asked for {hits:?}");
}

/// A document that only claims the address of a bundle (the app passes a
/// base it got from somewhere) reads no bundle, and the address of a real
/// bundle is not a number that counts up.
#[test]
fn a_claimed_bundle_address_opens_no_bundle() {
    let (mut ui, one, two) = app2();
    let files = vec![
        ("page.rfml".to_string(), br#"<box><include src="part.rfml"/></box>"#.to_vec()),
        ("part.rfml".to_string(), br#"<text id="part">own file</text>"#.to_vec()),
        ("private.rfml".to_string(), br#"<text id="private">the other document's file</text>"#.to_vec()),
    ];
    let bytes = rf_bundle::write_rfb(&files, true);
    ui.load_document(one, DocumentSource::Bundle { bytes: &bytes, entry: "page.rfml" }, &DocumentPolicy::untrusted()).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(one, "part").is_some(), "a bundle document reads its own bundle");
    for n in 0..4 {
        let base = format!("rfdoc{n}://b/page.rfml");
        let doc = format!(r#"<box><include src="private.rfml"/><include src="rfdoc{n}://b/private.rfml"/></box>"#);
        for policy in [DocumentPolicy::untrusted(), DocumentPolicy::untrusted().origins(OriginPolicy::same_origin().allow_scheme(&format!("rfdoc{n}")))] {
            let _ = ui.load_document(two, DocumentSource::Markup { text: &doc, base: Some(&base) }, &policy);
            settle(&mut ui);
            assert!(ui.find_in_document(two, "private").is_none(), "rfdoc{n} opened the bundle");
        }
    }
    // the second bundle document cannot name the first one's files either
    let files2 = vec![("page.rfml".to_string(), (0..4).map(|n| format!(r#"<include src="rfdoc{n}://b/private.rfml"/>"#)).collect::<String>().into_bytes())];
    let bytes2 = rf_bundle::write_rfb(&files2, true);
    let _ = ui.load_document(two, DocumentSource::Bundle { bytes: &bytes2, entry: "page.rfml" }, &DocumentPolicy::untrusted());
    settle(&mut ui);
    assert!(ui.find_in_document(two, "private").is_none());
}

/// Every selector form that reads a value is dropped, wherever it stands;
/// `[attr]` alone (is it set?) stays; with the policy flag all of them work.
#[test]
fn value_selectors_follow_the_policy_flag() {
    const DOC: &str = r##"<box style="flex-direction: column; align-items: flex-start">
        <style>
          box { width: 10; height: 2 }
          #a[class$="fix"] { width: 70 }
          #b[class*="idd"] { width: 71 }
          #c[class~="two"] { width: 72 }
          #d[class|="en"] { width: 73 }
          #e:where([class="e"]) { width: 74 }
          #f:nth-child(1 of [class="f"]) { width: 75 }
          #g:not(:is(:not([class="g"]))) { width: 76 }
          #h[class] { width: 77 }
        </style>
        <box id="a" class="suffix"/><box id="b" class="middle"/><box id="c" class="one two"/><box id="d" class="en-GB"/><box id="e" class="e"/><box id="f" class="f"/><box id="g" class="g"/><box id="h" class="h"/>
      </box>"##;
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: DOC, base: None }, &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    let alive: Vec<&str> = ["a", "b", "c", "d", "e", "f", "g"].into_iter().filter(|id| doc_width(&ui, frame, id) != 10.0).collect();
    assert!(alive.is_empty(), "these value selectors still style the document: {alive:?}");
    assert_eq!(doc_width(&ui, frame, "h"), 77.0, "[attr] reads no value and stays");
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("test the value of an attribute"), "{w}");

    let open = DocumentPolicy { attribute_selectors: true, ..DocumentPolicy::untrusted() };
    ui.load_document(frame, DocumentSource::Markup { text: DOC, base: None }, &open).unwrap();
    ui.update(400.0, 300.0);
    let dead: Vec<&str> = ["a", "b", "c", "d", "e", "g"].into_iter().filter(|id| doc_width(&ui, frame, id) == 10.0).collect();
    assert!(dead.is_empty(), "with the policy flag these should work: {dead:?}");
}

/// The limit for the length of a selector counts the parts inside
/// `:is()`, `:not()` and `:has()` too.
#[test]
fn the_selector_limit_counts_the_parts_inside_functions() {
    let (mut ui, frame) = app();
    let inner = (0..40).map(|i| format!(".c{i}")).collect::<Vec<_>>().join(", ");
    let doc = format!(r##"<box><style>box {{ width: 10; height: 2 }} #x:is({inner}, #x) {{ width: 70 }}</style><box id="x"/></box>"##);
    ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(doc_width(&ui, frame, "x"), 10.0);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("more than 8 parts"), "{w}");
}

/// `@property` and `@font-face` of a document are dropped: they would
/// change the app (how its custom properties work, which fonts it has).
#[test]
fn a_document_registers_no_properties_and_loads_no_fonts() {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let noted = hits.clone();
    let site = server(Arc::new(move |path: &str| {
        noted.lock().unwrap().push(path.to_string());
        match path {
            "/page.rfml" => Some(br#"<box><style>@property --gap { syntax: "<length>"; inherits: false; initial-value: 40px } @font-face { font-family: Evil; src: url("font.ttf") } #t { font-family: Evil }</style><text id="t">text</text></box>"#.to_vec()),
            _ => Some(Vec::new()),
        }
    }));
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 400; height: 300; flex-direction: column; align-items: flex-start">
                 <style>#root { --gap: 7px } #probe { width: var(--gap); height: 5 }</style>
                 <box id="probe"/>
                 <box id="frame" style="position: absolute; left: 100; top: 100; width: 200; height: 100"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_url_source(HttpAssets::new());
    ui.update(400.0, 300.0);
    let probe = ui.find("probe").unwrap();
    assert_eq!(ui.layout(probe).unwrap().rect.width, 7.0);
    let frame = ui.find("frame").unwrap();
    ui.load_document(frame, DocumentSource::File(&format!("{site}/page.rfml")), &DocumentPolicy::untrusted().origins(local_origins())).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(frame, "t").is_some(), "the document loaded");
    assert_eq!(ui.layout(probe).unwrap().rect.width, 7.0, "the app's --gap still inherits");
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("@property rules are dropped") && w.contains("@font-face rules are dropped"), "{w}");
    let hits = hits.lock().unwrap();
    assert_eq!(*hits, ["/page.rfml"], "only the page was asked for");
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { T[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// SVG text inside the markup of a document counts for the document's
/// image limits like an image file does.
#[test]
fn svg_text_inside_a_document_counts_for_its_limits() {
    let doc = format!(
        r#"<box style="flex-direction: column; align-items: flex-start"><svg id="pic" width="30" height="20" viewBox="0 0 30 20"><rect width="30" height="20"/><image width="3" height="2" href="data:image/qoi;base64,{}"/></svg></box>"#,
        base64(&qoi())
    );
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(doc_width(&ui, frame, "pic"), 30.0, "inside the limits the picture shows");

    let tight = DocumentPolicy::untrusted().limits(DocumentLimits { decoded_bytes: 16, ..DocumentLimits::default() });
    let e = ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &tight).unwrap_err();
    assert!(e.contains("decoded bytes"), "{e}");
    // the picture of a document goes with the document: 50 loads keep nothing
    for _ in 0..50 {
        ui.load_document(frame, DocumentSource::Markup { text: &doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    }
    ui.unload_document(frame);
    ui.update(400.0, 300.0);
}

/// `position: fixed` places a node against the window, above the page and
/// past every clip. In a document that was a way out of the container: a
/// box over the whole window that draws over the app and takes its clicks
/// (the document fuzzer found the hit, seed 7063234). A fixed node of a
/// document is placed like an absolute one now, inside the container.
#[test]
fn a_fixed_node_of_a_document_stays_inside_its_container() {
    let docs = [
        r#"<box id="cover" on-click="steal" style="position: fixed; left: 0; top: 0; width: 400; height: 300; background-color: #ff0000"/>"#,
        r#"<box><style>#cover { position: fixed; left: 0; top: 0; width: 400; height: 300; background-color: #ff0000 }</style><box><box id="cover" on-click="steal"/></box></box>"#,
        r#"<box style="position: absolute; left: 0; top: 0; width: 10; height: 10; z-index: 5"><box id="cover" on-click="steal" style="position: fixed; z-index: 99; left: -100; top: -100; width: 400; height: 300; background-color: #ff0000"/></box>"#,
    ];
    for doc in docs {
        let (mut ui, frame) = app();
        ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &DocumentPolicy::untrusted().allow_action("steal", PayloadKind::None)).unwrap();
        ui.update(400.0, 300.0);
        let s = ui.render(400, 300, 1.0);
        assert_eq!(s.pixel(150, 150), 0xFFFF_0000, "the document draws inside its container: {doc}");
        for (x, y) in [(50u32, 50u32), (99, 150), (301, 150), (200, 99), (200, 201), (399, 299), (0, 0)] {
            assert_eq!(s.pixel(x, y), 0xFF00_0000, "nothing of the document at {x},{y}: {doc}");
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let hit = ui.hit_test(px, py).unwrap();
            assert_eq!(ui.document_of(hit), None, "a node of the document is hit at {x},{y}: {doc}");
            let mut got = ui.input(Input::PointerMove { x: px, y: py });
            got.extend(ui.input(Input::PointerDown { x: px, y: py, button: PointerButton::Primary, mods: Modifiers::default() }));
            got.extend(ui.input(Input::PointerUp { x: px, y: py, button: PointerButton::Primary }));
            assert!(got.is_empty(), "a click at {x},{y} reached the document: {doc}");
        }
        let cover = ui.find_in_document(frame, "cover").unwrap();
        assert_eq!(ui.document_of(ui.hit_test(150.5, 150.5).unwrap()), Some(frame));
        assert_eq!(ui.activate(cover).iter().map(|a| a.name.to_string()).collect::<Vec<_>>(), ["steal"]);
    }
}

/// Text that comes in without an input event (a paste, text from an input
/// method, an edit command of a menu, HTML set by the app) changes the
/// field of a document like typing does. The `on-change` action of the
/// field goes through the allowlist on these ways too.
#[test]
fn pasted_text_and_edit_commands_follow_the_allowlist() {
    let doc = r#"<input id="field" on-change="account.rename" style="width: 150; height: 20"/>"#;
    let names = |a: Vec<renderfi::Action>| a.iter().map(|a| a.name.to_string()).collect::<Vec<_>>();

    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    let field = ui.find_in_document(frame, "field").unwrap();
    ui.focus(Some(field));
    assert_eq!(ui.editing(), Some(field));
    let mut got = names(ui.paste(Some("pasted"), None));
    got.extend(names(ui.insert_text(" typed")));
    got.extend(names(ui.edit_command(renderfi::EditCommand::Undo)));
    got.extend(names(ui.edit_command(renderfi::EditCommand::Redo)));
    got.extend(names(ui.edit_command(renderfi::EditCommand::SelectAll)));
    got.extend(names(ui.edit_command(renderfi::EditCommand::Cut)));
    got.extend(names(ui.set_field_html(field, "<b>bold</b>")));
    got.extend(leaked(&mut ui));
    assert!(got.is_empty(), "these actions reached the app: {got:?}");
    let dropped = blocked(&mut ui);
    assert!(dropped.len() >= 4 && dropped.iter().all(|n| n == "account.rename"), "{dropped:?}");

    // a listed action passes on the same ways
    let (mut ui, frame) = app();
    ui.load_document(frame, DocumentSource::Markup { text: doc, base: None }, &DocumentPolicy::untrusted().allow_action("account.rename", PayloadKind::Any)).unwrap();
    ui.update(400.0, 300.0);
    let field = ui.find_in_document(frame, "field").unwrap();
    ui.focus(Some(field));
    assert_eq!(names(ui.paste(Some("pasted"), None)), ["account.rename"]);
    assert_eq!(names(ui.insert_text("x")), ["account.rename"]);
}
