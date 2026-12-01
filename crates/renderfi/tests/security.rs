//! Security tests (docs/security.md): what hostile markup, CSS and files
//! can do. The first part are the holes found in the review, each with the
//! input that used them. The second part is the sandbox for documents that
//! are not trusted (`Ui::load_document` with a `DocumentPolicy`).
//!
//! Servers run on 127.0.0.1 only. Two servers stand for two origins.

use renderfi::{Action, BundleAssets, DocumentLimits, DocumentPolicy, DocumentSource, HttpAssets, Input, Modifiers, NodeId, OriginPolicy, PayloadKind, PointerButton, Ui};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rf_util::time::Instant;

// ---- helpers -------------------------------------------------------------------

type Hits = Arc<Mutex<HashMap<String, usize>>>;
type Handler = Arc<dyn Fn(&str) -> Option<Reply> + Send + Sync>;

enum Reply {
    Ok(Vec<u8>),
    Redirect(String),
}

fn text(s: impl Into<String>) -> Option<Reply> {
    Some(Reply::Ok(s.into().into_bytes()))
}

/// A tiny HTTP server: its base URL and the hits per path.
fn server(handler: Handler) -> (String, Hits) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits: Hits = Arc::default();
    let h = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (h, handler) = (h.clone(), handler.clone());
            std::thread::spawn(move || serve(stream, &h, &handler));
        }
    });
    (base, hits)
}

fn serve(mut s: TcpStream, hits: &Hits, handler: &Handler) {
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
    *hits.lock().unwrap().entry(path.clone()).or_default() += 1;
    match handler(&path) {
        Some(Reply::Ok(body)) => {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
        Some(Reply::Redirect(to)) => {
            let _ = write!(s, "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        None => {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
}

fn hits(h: &Hits, path: &str) -> usize {
    h.lock().unwrap().get(path).copied().unwrap_or(0)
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

fn click(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

fn names(actions: &[Action]) -> Vec<String> {
    actions.iter().map(|a| a.name.to_string()).collect()
}

fn warnings(ui: &mut Ui) -> String {
    ui.take_warnings().join("\n")
}

fn bg(ui: &Ui, node: NodeId) -> u32 {
    ui.layout(node).unwrap().style.paint.background
}

fn width(ui: &Ui, node: NodeId) -> f32 {
    ui.layout(node).unwrap().rect.width
}

/// An app: a 400x300 root with a title and a 200x100 container at (100, 100).
fn app() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 400; height: 300; background-color: #000000">
                 <text id="title" class="heading">The app</text>
                 <box id="frame" style="position: absolute; left: 100; top: 100; width: 200; height: 100"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let frame = ui.find("frame").unwrap();
    (ui, frame)
}

fn markup(text: &str) -> DocumentSource<'_> {
    DocumentSource::Markup { text, base: None }
}

/// The policy for the local test servers: http and private hosts are let in.
fn local_origins() -> OriginPolicy {
    OriginPolicy::same_origin().allow_scheme("http").allow_private_hosts()
}

// ---- part 1: holes found in the review ---------------------------------------------

/// A 50 KB file of nested boxes ended the process (the stack ran out while
/// the tree was built or laid out). Now the parser refuses it.
#[test]
fn deep_nesting_cannot_end_the_process() {
    let mut ui = Ui::with_threads(1);
    let deep = format!("{}{}", "<box>".repeat(10_000), "</box>".repeat(10_000));
    let e = ui.load_markup(&deep).unwrap_err();
    assert!(e.iter().any(|d| d.message.contains("nested more than 256 deep")), "{e:?}");
    // the deepest tree that loads works all the way (on this small test stack)
    let ok = format!("{}{}", "<box>".repeat(256), "</box>".repeat(256));
    let root = ui.load_markup(&ok).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    let _ = ui.hit_test(10.0, 10.0);
    let _ = ui.render(32, 32, 1.0);
    let _ = ui.dump_tree();
    ui.destroy(root).unwrap();
}

/// A server that answers every include with markup that includes the next
/// file kept the app loading for ever. Now includes nest 32 deep at most.
#[test]
fn an_endless_include_chain_ends() {
    let (base, h) = server(Arc::new(|path: &str| {
        let n: usize = path.strip_prefix("/chain/")?.parse().ok()?;
        text(format!(r#"<box><include src="/chain/{}"/></box>"#, n + 1))
    }));
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(HttpAssets::new());
    let root = ui.load_markup_file(&format!("{base}/chain/0")).unwrap();
    ui.set_root(root).unwrap();
    settle(&mut ui);
    let total: usize = h.lock().unwrap().values().sum();
    assert!((30..=34).contains(&total), "{total} requests");
    assert!(warnings(&mut ui).contains("includes nest more than 32 deep"));
}

/// Includes that nest inside each other (each file is under the parser's
/// limit) could still build a tree deep enough to end the process.
#[test]
fn nesting_counts_over_includes() {
    let (base, _) = server(Arc::new(|path: &str| {
        let n: usize = path.strip_prefix("/deep/")?.parse().ok()?;
        text(format!(r#"{}<include src="/deep/{}"/>{}"#, "<box>".repeat(100), n + 1, "</box>".repeat(100)))
    }));
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(HttpAssets::new());
    let root = ui.load_markup_file(&format!("{base}/deep/0")).unwrap();
    ui.set_root(root).unwrap();
    settle(&mut ui);
    assert!(warnings(&mut ui).contains("nested more than 256 deep"));
    // what was built is fine to lay out, hit and draw
    let _ = ui.hit_test(5.0, 5.0);
    let _ = ui.render(32, 32, 1.0);
}

/// A remote file may load only from its own origin, but a redirect from
/// that origin led anywhere: to another server, or to a service on the
/// local network whose answer was then shown as markup, CSS or an image.
#[test]
fn a_redirect_cannot_leave_the_origin_of_a_remote_file() {
    let (inside, inside_hits) = server(Arc::new(|path: &str| match path {
        "/secret.rfml" => text(r#"<text id="leak">the router password</text>"#),
        "/secret.css" => text("#probe { width: 77 }"),
        "/secret.qoi" => Some(Reply::Ok(qoi())),
        _ => None,
    }));
    let target = inside.clone();
    let (outside, _) = server(Arc::new(move |path: &str| match path {
        "/page.rfml" => text(
            r#"<box><link rel="stylesheet" href="hop.css"/><box id="probe"/>
               <include src="hop.rfml" on-error="include-failed"/><image id="img" src="hop.qoi" on-error="image-failed"/>
               <include src="file:///etc/hostname"/><include src="/etc/hostname"/><include src="../../../../etc/hostname"/></box>"#,
        ),
        "/hop.rfml" => Some(Reply::Redirect(format!("{target}/secret.rfml"))),
        "/hop.css" => Some(Reply::Redirect(format!("{target}/secret.css"))),
        "/hop.qoi" => Some(Reply::Redirect(format!("{target}/secret.qoi"))),
        _ => None,
    }));
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(HttpAssets::new());
    let root = ui.load_markup_file(&format!("{outside}/page.rfml")).unwrap();
    ui.set_root(root).unwrap();
    settle(&mut ui);
    assert!(ui.find("leak").is_none(), "markup from the other origin is not shown");
    assert_ne!(width(&ui, ui.find("probe").unwrap()), 77.0, "CSS from the other origin is not used");
    assert_eq!(width(&ui, ui.find("img").unwrap()), 0.0, "the image from the other origin is not shown");
    for path in ["/secret.rfml", "/secret.css", "/secret.qoi"] {
        assert_eq!(hits(&inside_hits, path), 0, "{path} was not even requested");
    }
    let w = warnings(&mut ui);
    assert!(w.contains("same origin"), "{w}");
    let mut sent = names(&ui.take_actions());
    sent.sort();
    assert_eq!(sent, ["image-failed", "include-failed"]);
    // and no local file was read through any spelling
    assert!(!ui.dump_tree().contains(&std::fs::read_to_string("/etc/hostname").unwrap_or_else(|_| "\u{1}".into()).trim().to_string()) || cfg!(not(unix)));
}

/// Many different warnings (one per bad file name a server sends) were
/// kept for ever to not repeat them.
#[test]
fn warnings_do_not_pile_up() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup("<box/>").unwrap();
    ui.set_root(root).unwrap();
    for i in 0..20_000 {
        let n = ui.load_markup(&format!(r#"<image src="missing-{i}.png"/>"#)).unwrap();
        ui.append_child(root, n).unwrap();
        ui.update(100.0, 100.0);
        ui.destroy(n).unwrap();
    }
    assert!(ui.take_warnings().len() <= 4096, "the list of warnings has a limit");
}

// ---- part 2: the sandbox --------------------------------------------------------------

#[test]
fn a_document_stays_inside_its_container() {
    let (mut ui, frame) = app();
    // a fake window that tries to cover the app: far larger than the
    // container, moved up and left, and one more turned and scaled
    let doc = r#"<box id="cover" on-click="steal" style="position: absolute; left: -500; top: -500; width: 2000; height: 2000; background-color: #ff0000">
                   <box style="position: absolute; left: 0; top: 0; width: 3000; height: 3000; background-color: #ff0000; transform: scale(3)"/>
                 </box>"#;
    ui.load_document(frame, markup(doc), &DocumentPolicy::untrusted().allow_action("steal", PayloadKind::None)).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    assert_eq!(s.pixel(150, 150), 0xFFFF_0000, "the document draws inside its container");
    for (x, y) in [(50, 50), (99, 150), (301, 150), (200, 99), (200, 201), (399, 299), (0, 0)] {
        assert_eq!(s.pixel(x, y), 0xFF00_0000, "nothing of it at {x},{y}");
    }
    // clicks outside the container never reach it
    for (x, y) in [(50.0, 50.0), (99.0, 150.0), (301.0, 150.0), (200.0, 201.0), (10.0, 290.0)] {
        let got = click(&mut ui, x, y);
        assert!(got.is_empty(), "click at {x},{y}: {:?}", got.iter().map(|a| (a.name.to_string(), a.event)).collect::<Vec<_>>());
        assert_eq!(ui.document_of(ui.hit_test(x, y).unwrap()), None);
    }
    assert_eq!(names(&click(&mut ui, 150.0, 150.0)), ["steal"]);
    // the app can still not be told to stop clipping by the document's CSS
    assert!(ui.layout(frame).unwrap().style.paint.clip);
}

#[test]
fn only_allowed_elements_are_built() {
    let (mut ui, frame) = app();
    ui.context_mut().derive_type("file-picker", "box", "A widget of the app.", &[]).unwrap();
    let strict = DocumentPolicy::untrusted();
    let e = ui.load_document(frame, markup(r#"<box><file-picker path="/etc/passwd"/></box>"#), &strict).unwrap_err();
    assert!(e.contains("<file-picker> is not allowed"), "{e}");
    assert!(ui.context().node(frame).unwrap().children.is_empty(), "nothing is left of a refused document");
    assert_eq!(ui.document_policy(frame), None);
    // the built-in elements are
    ui.load_document(frame, markup("<box><text>a <b>b</b></text><input/><image/><svg/><span/></box>"), &strict).unwrap();
    // with the widget on the list it is
    ui.load_document(frame, markup("<box><file-picker/></box>"), &strict.clone().allow_element("file-picker")).unwrap();
    // components cannot be defined by a document
    let e = ui.load_document(frame, markup(r#"<component name="text" scoped><box/></component><box/>"#), &strict).unwrap_err();
    assert!(e.contains("cannot define components"), "{e}");
    // trusted markup is as free as before
    assert!(ui.load_markup("<box><file-picker/></box>").is_ok());
}

#[test]
fn only_listed_actions_leave_the_document() {
    let (mut ui, frame) = app();
    let doc = r#"<box style="flex-direction: row">
                   <box id="ok" on-click="open-article" style="width: 50; height: 50"/>
                   <box id="bad" on-click="delete-account" style="width: 50; height: 50"/>
                   <box id="wild" on-click="nav:home" style="width: 50; height: 50"/>
                 </box>"#;
    let policy = DocumentPolicy::untrusted().allow_action("open-article", PayloadKind::None).allow_action("nav:*", PayloadKind::None);
    ui.load_document(frame, markup(doc), &policy).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(names(&click(&mut ui, 110.0, 110.0)), ["open-article"]);
    assert!(click(&mut ui, 160.0, 110.0).is_empty(), "an action that is not listed is dropped");
    assert_eq!(names(&click(&mut ui, 210.0, 110.0)), ["nav:home"]);
    let blocked = ui.take_blocked_actions();
    assert_eq!(blocked.len(), 1);
    assert_eq!((blocked[0].name.as_str(), blocked[0].event, blocked[0].document), ("delete-account", "click", frame));
    assert!(warnings(&mut ui).contains("action 'delete-account' (click) dropped"));
    // activating a node from code (accessibility) is filtered too
    let bad = ui.find_in_document(frame, "bad").unwrap();
    assert!(ui.activate(bad).is_empty());
    // the app's own handlers work as before, also next to a document
    let title = ui.find("title").unwrap();
    ui.set(title, "on-click", "app-action").unwrap();
    assert_eq!(names(&ui.activate(title)), ["app-action"]);
}

#[test]
fn action_payloads_are_checked() {
    let (base, _) = server(Arc::new(|path: &str| match path {
        "/doc.rfml" => text(r#"<image src="a.qoi" on-load="loaded"/>"#),
        "/a.qoi" => Some(Reply::Ok(qoi())),
        _ => None,
    }));
    for (kind, passes) in [(PayloadKind::None, false), (PayloadKind::Text(8), false), (PayloadKind::Number, false), (PayloadKind::Text(200), true), (PayloadKind::Any, true)] {
        let (mut ui, frame) = app();
        ui.set_url_source(HttpAssets::new());
        let policy = DocumentPolicy::untrusted().origins(local_origins()).allow_action("loaded", kind);
        ui.load_document(frame, DocumentSource::File(&format!("{base}/doc.rfml")), &policy).unwrap();
        settle(&mut ui);
        let got = ui.take_actions();
        assert_eq!(!got.is_empty(), passes, "{kind:?}: {:?}", names(&got));
        assert_eq!(ui.take_blocked_actions().len(), usize::from(!passes));
    }
}

#[test]
fn the_documents_css_styles_only_the_document() {
    let (mut ui, frame) = app();
    ui.set_stylesheet("app", ".heading { width: 111 } .promo { width: 44 } @keyframes pulse { from { opacity: 1 } to { opacity: 1 } }").unwrap();
    let doc = r#"<box>
        <style>
          text { width: 222 } .heading { width: 223 } #title { width: 224 } #root text { width: 225 } * { background-color: #ff0000 }
          :host { width: 2000; height: 2000 } #frame { width: 2000 } #root { background-color: #00ff00 }
          [class=heading] .probe { width: 9 } #root .probe { width: 9 } #frame > .probe { width: 9 }
          .probe { height: 7 }
          @keyframes pulse { from { opacity: 0 } to { opacity: 0 } }
        </style>
        <text class="heading promo probe" id="inner">Inside</text>
      </box>"#;
    ui.load_document(frame, markup(doc), &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    let (title, root) = (ui.find("title").unwrap(), ui.find("root").unwrap());
    assert_eq!(width(&ui, title), 111.0, "the app's node keeps the app's style");
    assert_eq!(bg(&ui, title), 0, "no background from the document's '*' rule");
    assert_eq!(bg(&ui, root), 0xFF00_0000);
    assert_eq!((width(&ui, frame), ui.layout(frame).unwrap().rect.height), (200.0, 100.0), "the container is not the document's to style");
    let inner = ui.find_in_document(frame, "inner").unwrap();
    assert_eq!(width(&ui, inner), 223.0, "the document's own rules style its node; no rule saw the app's nodes around it");
    assert_eq!(ui.layout(inner).unwrap().rect.height, 7.0);
    assert_eq!(bg(&ui, inner), 0xFFFF_0000);
    let w = warnings(&mut ui);
    assert!(w.contains(":host and ::part() are for components"), "{w}");
    assert!(w.contains("selectors that test the value of an attribute are off"), "{w}");

    // the app's CSS reaches in only when the policy says so
    let open = DocumentPolicy { app_styles: true, ..DocumentPolicy::untrusted() };
    ui.load_document(frame, markup(r#"<box><text class="promo" id="inner">Inside</text></box>"#), &open).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, ui.find_in_document(frame, "inner").unwrap()), 44.0);
    ui.load_document(frame, markup(r#"<box><text class="promo" id="inner">Inside</text></box>"#), &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(width(&ui, ui.find_in_document(frame, "inner").unwrap()), 44.0);
}

#[test]
fn a_document_cannot_pose_as_an_app_node_or_block_the_app() {
    let (mut ui, frame) = app();
    // `modal` makes everything outside inert: not for a document
    let e = ui.load_document(frame, markup(r#"<box modal/>"#), &DocumentPolicy::untrusted()).unwrap_err();
    assert!(e.contains("'modal' is not allowed"), "{e}");
    let doc = r#"<box id="title" class="heading" style="modal: true; width: 50; height: 50"><style>box { modal: true }</style></box>"#;
    ui.load_document(frame, markup(doc), &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.modal_scope(), None, "CSS cannot make a node of a document modal");
    // the app finds its own node, not the document's node with the same id
    let title = ui.find("title").unwrap();
    assert_eq!(ui.document_of(title), None);
    assert_eq!(ui.find_by_class("heading"), [title]);
    let inner = ui.find_in_document(frame, "title").unwrap();
    assert_eq!(ui.document_of(inner), Some(frame));
}

#[test]
fn data_bindings_need_the_policy() {
    let (mut ui, frame) = app();
    ui.set_data("user.token", "s3cret");
    ui.set_data("feed.title", "News");
    let e = ui.load_document(frame, markup(r#"<text text={user.token}/>"#), &DocumentPolicy::untrusted()).unwrap_err();
    assert!(e.contains("may not bind to that data path"), "{e}");
    let policy = DocumentPolicy::untrusted().allow_data("feed");
    let e = ui.load_document(frame, markup(r#"<box><text text={feed.title}/><text text={user.token}/></box>"#), &policy).unwrap_err();
    assert!(e.contains("{user.token}"), "{e}");
    assert!(ui.load_document(frame, markup(r#"<box><text text={feeder.x}/></box>"#), &policy).is_err(), "a prefix ends at a dot");
    ui.load_document(frame, markup(r#"<box><text id="t" text={feed.title}/></box>"#), &policy).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.shown_text(ui.find_in_document(frame, "t").unwrap()), "News");
}

#[test]
fn limits_hold_while_the_document_is_built() {
    let (mut ui, frame) = app();
    let limits = DocumentLimits { nodes: 50, depth: 5, stylesheet_bytes: 200, selector_parts: 3, markup_bytes: 20_000, ..DocumentLimits::default() };
    let policy = DocumentPolicy::untrusted().limits(limits);
    let load = |ui: &mut Ui, doc: &str| ui.load_document(frame, markup(doc), &policy);

    let e = load(&mut ui, &format!("<box>{}</box>", "<box/>".repeat(100))).unwrap_err();
    assert!(e.contains("more than 50 nodes"), "{e}");
    assert_eq!(ui.context().node(frame).unwrap().children.len(), 0);
    let e = load(&mut ui, &format!("{}{}", "<box>".repeat(6), "</box>".repeat(6))).unwrap_err();
    assert!(e.contains("nested more than 5 deep"), "{e}");
    let e = load(&mut ui, &format!("<box><style>{}</style></box>", "a { width: 1 } ".repeat(30))).unwrap_err();
    assert!(e.contains("more than 200 bytes of CSS"), "{e}");
    let e = load(&mut ui, &format!("<box>{}</box>", " ".repeat(30_000))).unwrap_err();
    assert!(e.contains("the limit for this document is 20000"), "{e}");
    // a selector that is too long is dropped; the rest of the sheet is used
    load(&mut ui, r#"<box><style>box box box box { width: 9 } #x { width: 31 }</style><box><box><box id="x"/></box></box></box>"#).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, ui.find_in_document(frame, "x").unwrap()), 31.0);
    assert!(warnings(&mut ui).contains("it has more than 3 parts"));
    // the nodes of a document that was replaced are not counted on
    for _ in 0..10 {
        load(&mut ui, &format!("<box>{}</box>", "<box/>".repeat(40))).unwrap();
    }
}

#[test]
fn files_of_a_remote_document_follow_the_origin_policy() {
    let (cdn, cdn_hits) = server(Arc::new(|path: &str| match path {
        "/pic.qoi" => Some(Reply::Ok(qoi())),
        "/part.rfml" => text(r#"<text id="from-cdn">cdn markup</text>"#),
        "/theme.css" => text("#styled { width: 33 }"),
        _ => None,
    }));
    let cdn2 = cdn.clone();
    let (site, site_hits) = server(Arc::new(move |path: &str| match path {
        "/page.rfml" => text(format!(
            r#"<box style="flex-direction: column; align-items: flex-start"><link rel="stylesheet" href="{cdn2}/theme.css"/><link rel="stylesheet" href="own.css"/>
               <box id="styled"/><box id="own"/>
               <image id="own-pic" src="pic.qoi"/><image id="cdn-pic" src="{cdn2}/pic.qoi"/><image id="hop-pic" src="hop.qoi"/>
               <include src="part.rfml"/><include src="{cdn2}/part.rfml"/>
               <image id="file-pic" src="file:///etc/passwd"/><include src="file:///etc/hostname"/></box>"#
        )),
        "/own.css" => text("#own { width: 55 }"),
        "/pic.qoi" => Some(Reply::Ok(qoi())),
        "/part.rfml" => text(r#"<text id="from-site">site markup</text>"#),
        "/hop.qoi" => Some(Reply::Redirect(format!("{cdn2}/pic.qoi"))),
        _ => None,
    }));
    let url = format!("{site}/page.rfml");
    let load = |origins: Option<OriginPolicy>| {
        let (mut ui, frame) = app();
        ui.set_url_source(HttpAssets::new());
        let policy = DocumentPolicy { origins, ..DocumentPolicy::untrusted() };
        let r = ui.load_document(frame, DocumentSource::File(&url), &policy);
        settle(&mut ui);
        (ui, frame, r)
    };
    let shown = |ui: &Ui, frame: NodeId, id: &str| width(ui, ui.find_in_document(frame, id).unwrap());

    // the strict policy: https only, no private hosts: this http document on 127.0.0.1 does not even load
    let (_, _, r) = load(Some(OriginPolicy::same_origin()));
    assert!(r.unwrap_err().contains("scheme 'http' is not allowed"));
    let (_, _, r) = load(Some(OriginPolicy::same_origin().allow_scheme("http")));
    assert!(r.unwrap_err().contains("on this computer or the local network"));
    assert_eq!(hits(&site_hits, "/page.rfml"), 0, "nothing was requested");

    // same origin only: the document's own files load, nothing from the other server
    let before = cdn_hits.lock().unwrap().values().sum::<usize>();
    let (mut ui, frame, r) = load(Some(local_origins()));
    r.unwrap();
    assert_eq!(shown(&ui, frame, "own"), 55.0, "{}", warnings(&mut ui));
    assert_eq!(shown(&ui, frame, "own-pic"), 3.0);
    assert!(ui.find_in_document(frame, "from-site").is_some());
    assert_ne!(shown(&ui, frame, "styled"), 33.0);
    assert_eq!(shown(&ui, frame, "cdn-pic"), 0.0);
    assert_eq!(shown(&ui, frame, "hop-pic"), 0.0, "a redirect to another origin is not followed");
    assert!(ui.find_in_document(frame, "from-cdn").is_none());
    assert_eq!(cdn_hits.lock().unwrap().values().sum::<usize>(), before, "the other server got no request at all");
    let w = warnings(&mut ui);
    assert!(w.contains("is not allowed") && w.contains("scheme 'file' is not allowed"), "{w}");

    // the other origin on the list: its images and CSS load, its markup still does not
    let (ui, frame, r) = load(Some(local_origins().allow_origin(&cdn)));
    r.unwrap();
    assert_eq!(shown(&ui, frame, "styled"), 33.0);
    assert_eq!(shown(&ui, frame, "cdn-pic"), 3.0);
    assert_eq!(shown(&ui, frame, "hop-pic"), 3.0, "a redirect to an allowed origin is fine");
    assert!(ui.find_in_document(frame, "from-cdn").is_none(), "markup comes from the document's own origin only");
    let (ui, frame, r) = load(Some(local_origins().allow_origin(&cdn).allow_cross_origin_includes()));
    r.unwrap();
    assert!(ui.find_in_document(frame, "from-cdn").is_some());

    // no origin policy: the rule of all remote markup (same origin)
    let (ui, frame, r) = load(None);
    r.unwrap();
    assert_eq!(shown(&ui, frame, "own-pic"), 3.0);
    assert_eq!(shown(&ui, frame, "cdn-pic"), 0.0);
    assert_eq!(shown(&ui, frame, "hop-pic"), 0.0);
}

#[test]
fn includes_and_images_have_limits() {
    let (base, h) = server(Arc::new(|path: &str| {
        if path == "/many.rfml" {
            return text(format!("<box>{}</box>", (0..10).map(|i| format!(r#"<include src="/leaf/{i}"/>"#)).collect::<String>()));
        }
        if path.starts_with("/leaf/") {
            return text("<box/>");
        }
        if let Some(n) = path.strip_prefix("/chain/") {
            let n: usize = n.parse().ok()?;
            return text(format!(r#"<box><include src="/chain/{}"/></box>"#, n + 1));
        }
        match path {
            "/pics.rfml" => text(r#"<box style="flex-direction: column; align-items: flex-start"><image id="small" src="small.qoi"/><image id="big" src="big.qoi" on-error="too-big"/></box>"#),
            "/small.qoi" => Some(Reply::Ok(qoi())),
            "/big.qoi" => {
                // a header that claims 20000 x 20000 pixels
                let mut f = b"qoif".to_vec();
                f.extend(20_000u32.to_be_bytes());
                f.extend(20_000u32.to_be_bytes());
                f.extend([3, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
                Some(Reply::Ok(f))
            }
            _ => None,
        }
    }));
    let load = |file: &str, limits: DocumentLimits| {
        let (mut ui, frame) = app();
        ui.set_url_source(HttpAssets::new());
        let policy = DocumentPolicy::untrusted().origins(local_origins()).limits(limits).allow_action("too-big", PayloadKind::Text(500));
        ui.load_document(frame, DocumentSource::File(&format!("{base}/{file}")), &policy).unwrap();
        settle(&mut ui);
        (ui, frame)
    };
    let (mut ui, _) = load("many.rfml", DocumentLimits { includes: 4, ..DocumentLimits::default() });
    let leaves = h.lock().unwrap().keys().filter(|k| k.starts_with("/leaf/")).count();
    assert_eq!(leaves, 4, "four files, then no more");
    assert!(warnings(&mut ui).contains("more than 4 includes"));

    let (mut ui, _) = load("chain/0", DocumentLimits { include_depth: 3, ..DocumentLimits::default() });
    let chain = h.lock().unwrap().keys().filter(|k| k.starts_with("/chain/")).count();
    assert_eq!(chain, 4, "the document and three files below it");
    assert!(warnings(&mut ui).contains("includes nest more than 3 deep"));

    let (mut ui, frame) = load("pics.rfml", DocumentLimits { image_pixels: 1000, ..DocumentLimits::default() });
    assert_eq!(width(&ui, ui.find_in_document(frame, "small").unwrap()), 3.0);
    assert_eq!(width(&ui, ui.find_in_document(frame, "big").unwrap()), 0.0);
    assert_eq!(names(&ui.take_actions()), ["too-big"]);
    assert!(warnings(&mut ui).contains("too large"));

    // decoded bytes: 3 x 2 pixels are 24 bytes; a budget of 16 has no room for an image
    let (mut ui, frame) = load("pics.rfml", DocumentLimits { decoded_bytes: 16, ..DocumentLimits::default() });
    assert_eq!(width(&ui, ui.find_in_document(frame, "small").unwrap()), 0.0);
    assert!(warnings(&mut ui).contains("too large"));
}

fn bundle_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let files: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    rf_bundle::write_rfb(&files, true)
}

#[test]
fn a_bundle_document_reads_only_its_bundle_and_can_need_a_signature() {
    let (mut ui, frame) = app();
    // the app's own assets: not for the document
    ui.set_assets(BundleAssets::from_rfb(bundle_bytes(&[("secret.rfml", b"<text id=\"app-secret\">app only</text>"), ("app.qoi", &qoi())])).unwrap());
    let pic = qoi();
    let plain = bundle_bytes(&[
        ("ui/main.rfml", br#"<box style="flex-direction: column; align-items: flex-start"><link rel="stylesheet" href="look.css"/><box id="styled"/><image id="pic" src="../img/pic.qoi"/><include src="part.rfml"/>
            <include src="/secret.rfml"/><include src="../../secret.rfml"/><image id="app-pic" src="app.qoi"/></box>"#),
        ("ui/look.css", b"#styled { width: 21 }"),
        ("ui/part.rfml", b"<text id=\"part\">from the bundle</text>"),
        ("img/pic.qoi", &pic),
    ]);
    let secret = [5u8; 32];
    let public = rf_bundle::sign::public_key(&secret);
    let signed = rf_bundle::sign::sign_rfb(&plain, &secret);
    let policy = DocumentPolicy::untrusted().origins(OriginPolicy::same_origin()).signed_by(public);

    let e = ui.load_document(frame, DocumentSource::Bundle { bytes: &plain, entry: "ui/main.rfml" }, &policy).unwrap_err();
    assert!(e.contains("not signed"), "{e}");
    let mut changed = signed.clone();
    changed[40] ^= 1;
    let e = ui.load_document(frame, DocumentSource::Bundle { bytes: &changed, entry: "ui/main.rfml" }, &policy).unwrap_err();
    assert!(e.contains("signature does not match"), "{e}");
    let other = DocumentPolicy::untrusted().signed_by(rf_bundle::sign::public_key(&[6u8; 32]));
    assert!(ui.load_document(frame, DocumentSource::Bundle { bytes: &signed, entry: "ui/main.rfml" }, &other).is_err());
    let e = ui.load_document(frame, markup("<box/>"), &policy).unwrap_err();
    assert!(e.contains("asks for a signed bundle"), "{e}");

    ui.load_document(frame, DocumentSource::Bundle { bytes: &signed, entry: "ui/main.rfml" }, &policy).unwrap();
    settle(&mut ui);
    assert_eq!(width(&ui, ui.find_in_document(frame, "styled").unwrap()), 21.0);
    assert_eq!(width(&ui, ui.find_in_document(frame, "pic").unwrap()), 3.0);
    assert!(ui.find_in_document(frame, "part").is_some());
    assert!(ui.find_in_document(frame, "app-secret").is_none(), "the app's assets are not the document's");
    assert_eq!(width(&ui, ui.find_in_document(frame, "app-pic").unwrap()), 0.0);

    // unloading takes everything away
    ui.unload_document(frame);
    ui.update(400.0, 300.0);
    assert!(ui.context().node(frame).unwrap().children.is_empty());
    assert_eq!(ui.document_policy(frame), None);
    assert!(!ui.stylesheet_names().any(|n| n.starts_with("include:")), "its stylesheets are gone");
}

#[test]
fn a_local_document_with_an_origin_policy_stays_in_its_folder() {
    let (mut ui, frame) = app();
    ui.set_assets(
        BundleAssets::from_rfb(bundle_bytes(&[
            ("downloads/page.rfml", br#"<box><include src="downloads/part.rfml"/><include src="app/secret.rfml"/><include src="downloads/../app/secret.rfml"/><include src="https://example.invalid/x.rfml"/></box>"#),
            ("downloads/part.rfml", b"<text id=\"part\">ok</text>"),
            ("app/secret.rfml", b"<text id=\"app-secret\">app only</text>"),
        ]))
        .unwrap(),
    );
    let policy = DocumentPolicy::untrusted().origins(OriginPolicy::same_origin());
    ui.load_document(frame, DocumentSource::File("downloads/page.rfml"), &policy).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(frame, "part").is_some());
    assert!(ui.find_in_document(frame, "app-secret").is_none());
    let w = warnings(&mut ui);
    assert!(w.contains("outside the folder of the document"), "{w}");
    // text without a base loads no file at all
    ui.load_document(frame, markup(r#"<box><include src="downloads/part.rfml"/><image src="x.png"/></box>"#), &policy).unwrap();
    settle(&mut ui);
    assert!(ui.find_in_document(frame, "part").is_none());
    assert!(warnings(&mut ui).contains("this document has no address"));
}

#[test]
fn script_hosts_get_the_capabilities_of_the_document() {
    let (mut ui, frame) = app();
    let policy = DocumentPolicy::untrusted().capability("timers").capability("storage:feed");
    ui.load_document(frame, markup(r#"<box id="n"/>"#), &policy).unwrap();
    let n = ui.find_in_document(frame, "n").unwrap();
    assert_eq!(ui.document_capabilities(n).unwrap(), ["timers", "storage:feed"]);
    assert_eq!(ui.document_capabilities(ui.find("title").unwrap()), None, "an app node is not in a document");
    // a document whose container is destroyed is forgotten
    ui.destroy(frame).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.document_policy(frame), None);
}

#[test]
fn the_badge_marks_the_document() {
    let (mut ui, frame) = app();
    ui.load_document(frame, markup(r#"<box style="width: 2000; height: 2000; background-color: #0000ff"/>"#), &DocumentPolicy::untrusted().badge("Remote content")).unwrap();
    ui.update(400.0, 300.0);
    let s = ui.render(400, 300, 1.0);
    assert_eq!(s.pixel(200, 150), 0xFF00_00FF, "the document");
    assert_eq!(s.pixel(100, 150), 0xFFD9_7706, "the frame is drawn over it, at the container's edge");
    assert_eq!(s.pixel(299, 199), 0xFFD9_7706);
    assert_eq!(s.pixel(297, 101), 0xFFD9_7706, "the label's background, top right");
}

/// The badge's frame follows the round corners of a container with a
/// border (the sandbox demo of the showcase): it lies along the inside of
/// the clip of the document, 2 pixels wide in the corners as on the sides.
/// It was drawn square around the border box, so the round clip cut it to
/// a thin line with a step in each corner.
#[test]
fn the_badge_follows_round_corners() {
    const FRAME: u32 = 0xFFD9_7706;
    for scale in [1.0f32, 1.25, 1.5] {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(
                r#"<box style="width: 160; height: 120; background-color: #000000; padding: 20">
                     <box id="frame" style="width: 120; height: 80; border-radius: 8; border-width: 1; border-color: #808080; background-color: #000000"/>
                   </box>"#,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        let frame = ui.find("frame").unwrap();
        let page = r#"<box style="position: fixed; left: 0; top: 0; width: 3000; height: 3000; background-color: #e0505030"/>"#;
        ui.load_document(frame, markup(page), &DocumentPolicy::untrusted().badge("x")).unwrap();
        ui.update(160.0, 120.0);
        let s = ui.render(160, 120, scale);
        // the border is one device pixel (1px at 1x, 0.8px at 1.25x), so
        // the padding box is 21..139 x 21..99 at 1x, corners of radius 7;
        // the frame is the 2 pixels inside it. Only the left half: the
        // label is top right.
        let b = scale.floor() / scale;
        let (lo, right, bottom, r) = (20.0 + b, 140.0 - b, 100.0 - b, 8.0 - b);
        let distance = |x: f32, y: f32| {
            let (cx, cy) = (x.clamp(20.0 + 8.0, 140.0 - 8.0), y.clamp(20.0 + 8.0, 100.0 - 8.0));
            let (dx, dy) = (x - cx, y - cy);
            if dx == 0.0 && dy == 0.0 { -(x - lo).min(right - x).min(y - lo).min(bottom - y) } else { (dx * dx + dy * dy).sqrt() - r }
        };
        let half = 0.75 / scale; // half a pixel's diagonal, in logical pixels
        let mut on_frame = 0;
        for py in 0..(100.0 * scale) as u32 {
            for px in 0..(80.0 * scale) as u32 {
                let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
                let d = distance(x, y);
                let p = s.pixel(px, py);
                let orange = ((p >> 8) & 0xFF).saturating_sub(p & 0xFF) > 30;
                if d > half {
                    assert!(!orange, "{scale}x: pixel {px},{py} ({p:08x}) is outside the clip but has the frame's color");
                } else if d < -half && d > -2.0 + half {
                    assert_eq!(p, FRAME, "{scale}x: pixel {px},{py} is on the frame, also in a corner");
                    on_frame += 1;
                } else if d < -2.0 - half {
                    assert!(!orange, "{scale}x: pixel {px},{py} ({p:08x}) is inside the frame but has its color");
                }
            }
        }
        assert!(on_frame > 0, "{scale}x: some pixels are fully on the frame");
    }
}

#[test]
fn selector_searches_of_the_app_skip_documents() {
    let (mut ui, frame) = app();
    ui.load_document(frame, markup(r#"<box id="title" class="heading"><text class="heading">x</text></box>"#), &DocumentPolicy::untrusted()).unwrap();
    ui.update(400.0, 300.0);
    let title = ui.find("title").unwrap();
    assert_eq!(ui.select(".heading").unwrap(), [title]);
    assert_eq!(ui.select("#title").unwrap(), [title]);
    // inside the document, when asked for
    assert_eq!(ui.select_in(Some(frame), ".heading", usize::MAX).unwrap().len(), 2);
}
