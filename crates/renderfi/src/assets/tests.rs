use super::*;
use crate::Ui;
use std::sync::atomic::AtomicUsize;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="red"/></svg>"#;

/// A 3x2 QOI image of gray `v`.
pub(crate) fn qoi(v: u8) -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, v, v, v, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    f
}

fn bundle(files: &[(&str, &[u8])]) -> BundleAssets {
    let files: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
    BundleAssets::from_rfb(rf_bundle::write_rfb(&files, true)).unwrap()
}

pub(crate) fn ui_with(files: &[(&str, &[u8])]) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(bundle(files));
    ui
}

fn bg(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap()).unwrap().style.paint.background
}

fn size(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.width, r.height)
}

/// Update until `done` or 5 seconds.
fn wait(ui: &mut Ui, mut done: impl FnMut(&mut Ui) -> bool) {
    let t = Instant::now();
    loop {
        ui.update(200.0, 200.0);
        if done(ui) {
            return;
        }
        assert!(t.elapsed().as_secs() < 5, "timed out");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn paths_are_normalized_and_stay_inside() {
    assert_eq!(normalize_path("a/b.css").as_deref(), Some("a/b.css"));
    assert_eq!(normalize_path("/a//./b.css").as_deref(), Some("a/b.css"));
    assert_eq!(normalize_path("a/x/../b.css").as_deref(), Some("a/b.css"));
    assert_eq!(normalize_path("../b.css"), None);
    assert_eq!(normalize_path("a/../../b.css"), None);
    assert_eq!(normalize_path("a\\..\\b"), None);
    assert_eq!(normalize_path("C:/x"), None);
    assert_eq!(normalize_path(""), None);
    assert!(is_url("https://x.org/a.png") && is_url("app+v1://x") && !is_url("icons/a.svg") && !is_url("://x"));
    // the web: a file the user picked or dropped, with its name after the `#`
    assert!(is_url("blob:http://localhost:8000/1f2e-9a#scene.glb") && is_url("blob:null/1f2e-9a") && !is_url("blob:"));
}

#[test]
fn remote_files_resolve_against_their_url_and_origin() {
    let base = Some("https://ex.org/ui/app.rfml");
    assert_eq!(resolve(base, "a.css").unwrap(), "https://ex.org/ui/a.css");
    assert_eq!(resolve(base, "/icons/x.svg").unwrap(), "https://ex.org/icons/x.svg");
    assert_eq!(resolve(base, "../../../etc/passwd").unwrap(), "https://ex.org/etc/passwd");
    assert!(resolve(base, "https://evil.org/x.css").unwrap_err().contains("same origin"));
    // local files may use URLs; local paths stay in the root
    assert_eq!(resolve(None, "https://ex.org/a.png").unwrap(), "https://ex.org/a.png");
    assert_eq!(resolve(Some("ui/app.rfml"), "/theme.css").unwrap(), "theme.css");
    assert!(resolve(None, "../secret").is_err());
}

#[test]
fn bundle_and_dir_sources_read_and_list() {
    let b = bundle(&[("a.css", b"x"), ("icons/s.svg", SVG.as_bytes()), ("icons/t.svg", SVG.as_bytes())]);
    assert_eq!(b.read("a.css").as_deref(), Some(&b"x"[..]));
    assert_eq!(AssetSource::list(&b, "icons"), ["icons/s.svg", "icons/t.svg"]);
    let dir = temp_dir("list");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/one.txt"), "1").unwrap();
    std::fs::write(dir.join(".hidden"), "1").unwrap();
    let d = DirAssets::new(&dir);
    assert_eq!(d.list(""), ["sub/one.txt"]);
    assert!(d.modified("sub/one.txt").is_some() && d.exists("sub/one.txt"));
    // a chain: the first source that has a file wins
    let c = ChainAssets::new().then(DirAssets::new(&dir)).then(b);
    assert_eq!(c.read("sub/one.txt").as_deref(), Some(&b"1"[..]));
    assert_eq!(c.read("a.css").as_deref(), Some(&b"x"[..]));
    assert!(c.modified("a.css").is_none() && c.modified("sub/one.txt").is_some());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn links_imports_and_style_blocks_cascade_in_order() {
    let mut ui = ui_with(&[
        ("theme.css", b"#a { background-color: #ff0000 } #b { background-color: #ff0000 } #c { background-color: #ff0000 }"),
        ("app.css", b"@import \"theme.css\";\n#b { background-color: #00ff00 }"),
        ("late.css", b"#c { background-color: #0000ff }"),
    ]);
    let root = ui
        .load_markup(
            r#"<box><link rel="stylesheet" href="app.css"/><style>#a { background-color: #00ffff }</style>
            <link rel="stylesheet" href="late.css"/><box id="a"/><box id="b"/><box id="c"/></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    assert_eq!(bg(&ui, "a"), 0xFF00_FFFF); // the <style> after the link wins
    assert_eq!(bg(&ui, "b"), 0xFF00_FF00); // app.css wins over the theme it imports
    assert_eq!(bg(&ui, "c"), 0xFF00_00FF); // the later link wins
}

#[test]
fn stylesheet_files_import_cycles_and_errors_warn_with_path_and_line() {
    let mut ui = ui_with(&[
        ("a.css", b"@import \"b.css\";\n#x { background-color: #102030 }"),
        ("b.css", b"@import \"a.css\";\n#x { width: 10 }\n#x { color: }"),
    ]);
    ui.set_stylesheet_file("main", "a.css").unwrap();
    assert!(ui.set_stylesheet_file("other", "nope.css").unwrap_err().contains("not found"));
    let root = ui.load_markup(r#"<box><box id="x"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(bg(&ui, "x"), 0xFF10_2030);
    assert_eq!(size(&ui, "x").0, 10.0);
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.starts_with("b.css:1:1: import cycle: a.css -> b.css -> a.css")), "{w:?}");
    assert!(w.iter().any(|w| w.starts_with("b.css:3:")), "{w:?}");
    // set_stylesheet with @import uses the assets too
    ui.set_stylesheet("code", "@import \"b.css\";").unwrap();
    assert!(ui.stylesheet_names().any(|n| n == "code"));
}

#[test]
fn includes_are_put_in_place_and_cycles_stop() {
    let mut ui = ui_with(&[
        ("main.rfml", br#"<box id="root"><include src="panels/one.rfml" on-load="one-ok"/><include src="panels/loop.rfml"/><include src="missing.rfml" on-error="gone"/></box>"#),
        ("panels/one.rfml", br#"<text id="one">One</text><style>#one { background-color: #abcdef }</style>"#),
        ("panels/loop.rfml", br#"<box id="loop"><include src="panels/loop.rfml"/></box>"#),
    ]);
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    // the content took the place of the include: no include node left
    let kids = &ui.context().node(root).unwrap().children;
    assert_eq!(kids.len(), 2);
    assert_eq!(bg(&ui, "one"), 0xFFAB_CDEF);
    assert!(ui.find("loop").is_some());
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("panels/loop.rfml:1:16: include cycle: main.rfml -> panels/loop.rfml -> panels/loop.rfml")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("main.rfml:1:") && w.contains("missing.rfml: not found")), "{w:?}");
    let actions: Vec<(String, &str)> = ui.take_actions().into_iter().map(|a| (a.name.to_string(), a.event)).collect();
    assert_eq!(actions, [("one-ok".to_string(), "load"), ("gone".to_string(), "error")]);
}

#[test]
fn errors_in_included_markup_name_the_file() {
    let mut ui = ui_with(&[("p.rfml", b"<bxo/>")]);
    let e = ui.load_markup(r#"<box><include src="p.rfml"/></box>"#).unwrap_err();
    assert!(e[0].message.starts_with("p.rfml: unknown element <bxo>"), "{e:?}");
}

#[test]
fn svg_and_image_src_load_from_the_assets_after_registered_names() {
    let mut ui = ui_with(&[("icons/s.svg", SVG.as_bytes()), ("img/p.qoi", &qoi(40)), ("bad.qoi", b"junk")]);
    ui.add_svg("named", &SVG.replace("height=\"20\"", "height=\"30\"")).unwrap();
    let root = ui
        .load_markup(r#"<box style="align-items: flex-start"><svg id="s" src="icons/s.svg"/><svg id="n" src="named"/><image id="p" src="img/p.qoi" on-load="pic"/><image id="b" src="bad.qoi" on-error="broken"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(size(&ui, "s"), (10.0, 20.0)); // read at once
    assert_eq!(size(&ui, "n"), (10.0, 30.0));
    wait(&mut ui, |ui| ui.assets_pending() == 0);
    assert_eq!(size(&ui, "p"), (3.0, 2.0));
    let actions: Vec<(String, &str)> = ui.take_actions().into_iter().map(|a| (a.name.to_string(), a.event)).collect();
    assert!(actions.contains(&("pic".into(), "load")) && actions.contains(&("broken".into(), "error")), "{actions:?}");
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("bad.qoi")), "{w:?}");
    // without assets the old message stays
    let mut plain = Ui::with_threads(1);
    let r = plain.load_markup(r#"<box><svg src="nothing"/></box>"#).unwrap();
    plain.set_root(r).unwrap();
    plain.update(10.0, 10.0);
    assert_eq!(plain.take_warnings(), ["svg: no image named 'nothing' (register it with Ui::add_svg)"]);
}

#[test]
fn files_load_from_the_assets() {
    let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSansMono-Regular.ttf")).unwrap();
    let mut ui = ui_with(&[("lang/de.lang", b"hi = Hallo"), ("lang/ar.lang", "hi = \u{645}\u{631}\u{62d}\u{628}\u{627}".as_bytes()), ("f.ttf", &font)]);
    ui.load_language_file("de", "lang/de.lang").unwrap();
    assert_eq!(ui.language(), Some("de"));
    assert!(ui.load_language_file("fr", "lang/fr.lang").is_err());
    // a language beside the active one: it keeps its file
    ui.add_language_file("ar", "lang/ar.lang").unwrap();
    assert_eq!(ui.language(), Some("de"));
    assert_eq!((ui.language_file(), ui.language_file_of("ar")), (Some("lang/de.lang"), Some("lang/ar.lang")));
    assert_eq!(ui.language_table("ar").unwrap()["hi"], "\u{645}\u{631}\u{62d}\u{628}\u{627}");
    ui.use_language("ar").unwrap();
    assert_eq!(ui.translate("hi"), Some("\u{645}\u{631}\u{62d}\u{628}\u{627}"));
    assert!(ui.use_language("fr").is_err());
    let before = ui.fonts().len();
    ui.add_font_file("f.ttf").unwrap();
    assert_eq!(ui.fonts().len(), before + 1);
    assert!(ui.load_markup_file("none.rfml").unwrap_err()[0].message.contains("not found"));
}

// ---- async sources ---------------------------------------------------------------

/// A network-like source: requests wait until the test answers them.
#[derive(Clone, Default)]
pub(crate) struct Later {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    sinks: Arc<Mutex<Vec<(String, AssetSink)>>>,
    pub(crate) requests: Arc<AtomicUsize>,
}

impl Later {
    pub(crate) fn with(files: &[(&str, &[u8])]) -> Later {
        let l = Later::default();
        l.files.lock().unwrap().extend(files.iter().map(|(p, b)| (p.to_string(), b.to_vec())));
        l
    }

    pub(crate) fn answer(&self) {
        let sinks = std::mem::take(&mut *self.sinks.lock().unwrap());
        for (p, s) in sinks {
            let r = self.files.lock().unwrap().get(&p).cloned().ok_or_else(|| "404".to_string());
            s.finish(r);
        }
    }
}

impl AssetSource for Later {
    fn read(&self, _: &str) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, path: &str, sink: AssetSink) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.sinks.lock().unwrap().push((path.to_string(), sink));
    }
}

#[test]
fn network_images_load_without_blocking_and_share_one_request() {
    let net = Later::with(&[("http://h/p.qoi", &qoi(90)), ("http://h/i.svg", SVG.as_bytes())]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    ui.add_svg("wait", &SVG.replace("width=\"10\"", "width=\"40\"")).unwrap();
    let root = ui
        .load_markup(
            r#"<box style="align-items: flex-start"><style>image:loading { background-color: #ff00ff }</style>
            <image id="a" src="http://h/p.qoi" on-load="a"/><image id="b" src="http://h/p.qoi"/>
            <image id="sized" src="http://h/p.qoi" style="width: 30; height: 30"/>
            <svg id="s" src="http://h/i.svg" placeholder="wait"/><image id="x" src="http://h/none.png" on-error="x"/></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    ui.update(200.0, 200.0);
    // waiting: nothing blocks, :loading is set, the placeholder shows
    assert_eq!(net.requests.load(Ordering::Relaxed), 3, "one request per URL");
    assert_eq!(bg(&ui, "a"), 0xFFFF_00FF);
    assert_eq!(size(&ui, "a"), (0.0, 0.0));
    assert_eq!(size(&ui, "sized"), (30.0, 30.0));
    assert_eq!(size(&ui, "s"), (40.0, 20.0));
    assert!(ui.assets_pending() >= 3);
    net.answer();
    wait(&mut ui, |ui| ui.assets_pending() == 0 && ui.layout(ui.find("a").unwrap()).unwrap().rect.width > 0.0);
    assert_eq!(size(&ui, "a"), (3.0, 2.0));
    assert_eq!(size(&ui, "b"), (3.0, 2.0));
    assert_eq!(size(&ui, "sized"), (30.0, 30.0)); // no jump
    assert_eq!(size(&ui, "s"), (10.0, 20.0));
    assert_eq!(bg(&ui, "a"), 0); // :loading is gone
    let actions: Vec<(String, &str)> = ui.take_actions().into_iter().map(|a| (a.name.to_string(), a.event)).collect();
    assert!(actions.contains(&("a".into(), "load")) && actions.contains(&("x".into(), "error")), "{actions:?}");
    let events = ui.asset_events();
    assert!(events.iter().any(|e| matches!(e, AssetEvent::Failed { path, .. } if path == "http://h/none.png")), "{events:?}");
    // the file is cached: a new node needs no new request
    let n = ui.load_markup(r#"<image src="http://h/p.qoi"/>"#).unwrap();
    ui.append_child(root, n).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(net.requests.load(Ordering::Relaxed), 3);
}

#[test]
fn requests_nobody_wants_are_cancelled() {
    let net = Later::default();
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui.load_markup(r#"<box><image id="a" src="http://h/slow.png"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(ui.assets_pending(), 1);
    ui.destroy(ui.find("a").unwrap()).unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(ui.assets_pending(), 0);
    assert!(net.sinks.lock().unwrap()[0].1.is_cancelled());
    // a changed src cancels too
    let img = ui.load_markup(r#"<image id="b" src="http://h/one.png"/>"#).unwrap();
    ui.append_child(root, img).unwrap();
    ui.update(100.0, 100.0);
    ui.set(img, "src", "http://h/two.png").unwrap();
    ui.update(100.0, 100.0);
    ui.update(100.0, 100.0);
    let sinks = net.sinks.lock().unwrap();
    assert!(sinks.iter().find(|(p, _)| p == "http://h/one.png").unwrap().1.is_cancelled());
    assert!(!sinks.iter().find(|(p, _)| p == "http://h/two.png").unwrap().1.is_cancelled());
}

#[test]
fn a_warmed_network_picture_is_fetched_once_and_shows_in_the_first_frame() {
    let net = Later::with(&[("http://h/next.qoi", &qoi(90))]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    // a full cache: a picture far from the screen would wait; a warmed one is fetched
    ui.set_image_budget(0);
    let root = ui.load_markup(r#"<box style="align-items: flex-start"><show when={step == 2}><image id="next" src="http://h/next.qoi"/></show></box>"#).unwrap();
    ui.set_data("step", 1);
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    ui.warm_image("http://h/next.qoi", None).unwrap();
    ui.warm_image("http://h/next.qoi", None).unwrap();
    assert_eq!(net.requests.load(Ordering::Relaxed), 1, "one request");
    // (room for the decode)
    ui.set_image_budget(1 << 20);
    net.answer();
    wait(&mut ui, |ui| ui.image_size("http://h/next.qoi").is_some());
    ui.set_data("step", 2);
    ui.update(100.0, 100.0);
    let next = ui.find("next").unwrap();
    assert!(!ui.matches(next, ":loading").unwrap());
    assert_eq!(size(&ui, "next"), (3.0, 2.0));
    assert_eq!(net.requests.load(Ordering::Relaxed), 1);
    // no URL source, no assets: an error
    let mut bare = Ui::with_threads(1);
    assert!(bare.warm_image("http://h/next.qoi", None).unwrap_err().contains("no source"));
}

#[test]
fn network_links_and_includes_apply_when_they_arrive() {
    let net = Later::with(&[
        ("http://h/ui/app.css", b"@import \"theme.css\";\n#t { width: 50 }"),
        ("http://h/ui/theme.css", b"#t { background-color: #123456 }"),
        ("http://h/ui/panel.rfml", br#"<box id="panel"><image id="logo" src="logo.qoi"/><include src="https://other.org/x.rfml"/></box>"#),
        ("http://h/ui/logo.qoi", &qoi(10)),
    ]);
    let mut ui = Ui::with_threads(1);
    ui.set_assets(bundle(&[("local.css", b"#t { height: 5 }")]));
    ui.set_url_source(net.clone());
    let root = ui
        .load_markup(
            r#"<box style="align-items: flex-start"><link rel="stylesheet" href="http://h/ui/app.css" on-load="styled"/>
            <box id="t"/><include id="inc" src="http://h/ui/panel.rfml" on-load="inc"/></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.hold_render_for_styles(std::time::Duration::from_secs(10));
    assert!(!ui.needs_render(200.0, 200.0), "held while the stylesheet loads");
    assert_eq!(size(&ui, "t").0, 0.0); // built without the styles
    assert!(ui.find("inc").is_some() && ui.find("panel").is_none());
    for _ in 0..3 {
        net.answer();
        ui.update(200.0, 200.0);
    }
    wait(&mut ui, |ui| ui.assets_pending() == 0);
    assert!(!ui.is_holding());
    assert_eq!(size(&ui, "t").0, 50.0);
    assert_eq!(bg(&ui, "t"), 0xFF12_3456);
    // the include got its content; its image came from its own origin
    let panel = ui.find("panel").unwrap();
    assert_eq!(ui.context().node(panel).unwrap().parent, ui.find("inc"));
    assert_eq!(ui.get(ui.find("logo").unwrap(), "src").unwrap(), crate::Value::String("http://h/ui/logo.qoi".into()));
    assert_eq!(size(&ui, "logo"), (3.0, 2.0));
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("same origin")), "{w:?}");
    let names: Vec<String> = ui.take_actions().into_iter().map(|a| a.name.to_string()).collect();
    assert!(names.contains(&"styled".into()) && names.contains(&"inc".into()), "{names:?}");
}

#[test]
fn the_cache_keeps_to_its_limit() {
    let mut c = Cache { limit: 10, ..Default::default() };
    c.put("a", Arc::from(&b"12345"[..]));
    c.put("b", Arc::from(&b"12345"[..]));
    assert!(c.get("a").is_some()); // a is newer than b now
    c.put("c", Arc::from(&b"123"[..]));
    assert!(c.get("b").is_none() && c.get("a").is_some() && c.get("c").is_some());
    c.put("big", Arc::from(&[0u8; 11][..]));
    assert!(c.get("big").is_none());
    assert!(c.bytes <= 10);
}

// ---- hot reload ------------------------------------------------------------------

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("renderfi-assets-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Write a file so that its modification time surely changes.
fn rewrite(path: &Path, text: &str) {
    let before = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    loop {
        std::fs::write(path, text).unwrap();
        if std::fs::metadata(path).and_then(|m| m.modified()).ok() != before {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn changed_files_reload_live() {
    let dir = temp_dir("reload");
    std::fs::write(dir.join("app.css"), "#x { background-color: #111111 }").unwrap();
    std::fs::write(dir.join("en.lang"), "k = one").unwrap();
    std::fs::write(dir.join("de.lang"), "k = eins").unwrap();
    std::fs::write(dir.join("s.svg"), SVG).unwrap();
    std::fs::write(dir.join("main.rfml"), r#"<box id="main" style="align-items: flex-start"><box id="x"/><svg id="s" src="s.svg"/><text id="t" text-key="k"/></box>"#).unwrap();
    let mut ui = Ui::with_threads(1);
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    ui.set_wake_callback(move || {
        w.fetch_add(1, Ordering::Relaxed);
    });
    ui.set_assets(DirAssets::new(&dir));
    ui.set_stylesheet_file("app", "app.css").unwrap();
    ui.add_language_file("de", "de.lang").unwrap();
    ui.load_language_file("en", "en.lang").unwrap();
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(bg(&ui, "x"), 0xFF11_1111);
    assert_eq!(size(&ui, "s"), (10.0, 20.0));

    // the watcher sees the change and an update applies it
    rewrite(&dir.join("app.css"), "#x { background-color: #222222 }");
    wait(&mut ui, |ui| bg(ui, "x") == 0xFF22_2222);
    assert!(woken.load(Ordering::Relaxed) > 0, "the watcher wakes the event loop");
    // check_assets applies changes right away
    rewrite(&dir.join("s.svg"), &SVG.replace("height=\"20\"", "height=\"40\""));
    rewrite(&dir.join("en.lang"), "k = two");
    rewrite(&dir.join("de.lang"), "k = zwei");
    ui.check_assets();
    ui.update(200.0, 200.0);
    assert_eq!(size(&ui, "s"), (10.0, 40.0));
    assert!(ui.dump_tree().contains("two"));
    // a language that is not active reloads too, and stays not active
    assert_eq!((ui.language(), ui.language_table("de").unwrap()["k"].as_str()), (Some("en"), "zwei"));
    // markup is built again and put in place
    rewrite(&dir.join("main.rfml"), r#"<box id="main"><box id="x"/><box id="new"/></box>"#);
    ui.check_assets();
    ui.update(200.0, 200.0);
    assert!(ui.find("new").is_some());
    assert_ne!(ui.context().root(), Some(root));
    assert_eq!(bg(&ui, "x"), 0xFF22_2222);
    let events = ui.asset_events();
    assert!(events.iter().any(|e| matches!(e, AssetEvent::MarkupReplaced { old, .. } if *old == root)), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, AssetEvent::Changed { path } if path == "app.css")));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn bundles_are_not_watched() {
    let mut ui = ui_with(&[("a.css", b"#x { width: 1 }")]);
    ui.set_stylesheet_file("a", "a.css").unwrap();
    assert!(ui.assets.watch.thread.is_none());
}

#[test]
fn app_files_load_on_a_thread_and_arrive_as_events() {
    let mut ui = ui_with(&[("src/main.rs", b"fn main() {}")]);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    ui.load_file("src/main.rs").unwrap();
    ui.load_file("src/missing.rs").unwrap();
    assert!(ui.load_file("../out.rs").is_err());
    let mut got = Vec::new();
    wait(&mut ui, |ui| {
        got.extend(ui.asset_events().into_iter().filter(|e| matches!(e, AssetEvent::File { .. })));
        got.len() == 2
    });
    assert!(got.contains(&AssetEvent::File { path: "src/main.rs".into(), data: Ok(Arc::from(&b"fn main() {}"[..])) }));
    assert!(got.iter().any(|e| matches!(e, AssetEvent::File { path, data: Err(_) } if path == "src/missing.rs")));
}

// ---- components ------------------------------------------------------------------

const CARD_V1: &str = r#"<component name="card" scoped props="title"><text class="t">{title}</text><box class="body"><slot/></box></component>"#;
const CARD_V2: &str = r#"<component name="card" scoped props="title"><style scoped>.t2 { color: #00ff00 }</style><box class="body2"><slot/></box><text class="t2">New: {title}</text></component>"#;

/// The text of the first node inside instance `host` that has one.
fn first_text(ui: &Ui, host: NodeId) -> String {
    let mut stack = vec![host];
    while let Some(n) = stack.pop() {
        if ui.component_host(n) == Some(host)
            && let Ok(Value::String(s)) = ui.get(n, "text")
        {
            return s.to_string();
        }
        stack.extend(ui.context().node(n).unwrap().children.iter().rev().copied());
    }
    String::new()
}

#[test]
fn component_files_reload_in_place() {
    let dir = temp_dir("components");
    std::fs::write(dir.join("card.rfml"), CARD_V1).unwrap();
    std::fs::write(dir.join("main.rfml"), r#"<box><link rel="component" href="card.rfml"/><card id="c" title="Mars"><text id="mine">kept</text></card></box>"#).unwrap();
    let mut ui = Ui::with_threads(1);
    ui.set_assets(DirAssets::new(&dir));
    let root = ui.load_markup_file("main.rfml").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let card = ui.find("c").unwrap();
    let mine = ui.find("mine").unwrap();
    assert_eq!(first_text(&ui, card), "Mars");
    ui.set(card, "title", "Venus").unwrap();
    // the file changes: the same node gets the new template, with its props and children
    rewrite(&dir.join("card.rfml"), CARD_V2);
    ui.check_assets();
    ui.update(200.0, 200.0);
    assert_eq!(ui.find("c"), Some(card));
    assert_eq!(first_text(&ui, card), "New: Venus");
    let body = ui.context().node(mine).unwrap().parent.unwrap();
    assert!(ui.has_class(body, "body2"), "the slotted child is in the new slot");
    let t2 = ui.select("card .t2").unwrap()[0];
    assert_eq!(ui.layout(t2).unwrap().style.text.color, 0xFF00_FF00, "the new scoped style applies");
    assert!(ui.asset_events().contains(&AssetEvent::Changed { path: "card.rfml".into() }));
    // a broken edit keeps the old definition and warns
    rewrite(&dir.join("card.rfml"), r#"<component name="card" scoped><text>unclosed</component>"#);
    ui.check_assets();
    ui.update(200.0, 200.0);
    assert_eq!(first_text(&ui, card), "New: Venus");
    assert!(ui.take_warnings().iter().any(|w| w.starts_with("card.rfml:")));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn components_from_the_network_upgrade_their_nodes() {
    let net = Later::with(&[("http://h/ui/card.rfml", CARD_V1.as_bytes())]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(net.clone());
    let root = ui
        .load_markup(r#"<box><link rel="component" href="http://h/ui/card.rfml"/><card id="c" title="Mars" style="width: 50"><text id="mine">kept</text></card></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    // before the file: a plain box with its children, the props kept aside
    let card = ui.find("c").unwrap();
    assert_eq!(ui.component_type("card"), None);
    assert_eq!(ui.context().node(card).unwrap().children, [ui.find("mine").unwrap()]);
    assert_eq!(ui.layout(card).unwrap().rect.width, 50.0);
    net.answer();
    wait(&mut ui, |ui| ui.component_type("card").is_some());
    ui.update(200.0, 200.0);
    assert_eq!(first_text(&ui, card), "Mars");
    let mine = ui.find("mine").unwrap();
    assert!(ui.has_class(ui.context().node(mine).unwrap().parent.unwrap(), "body"));
    assert!(ui.asset_events().contains(&AssetEvent::Loaded { path: "http://h/ui/card.rfml".into() }));
    // nodes made after it arrived are instances at once
    let more = ui.load_markup(r#"<card title="Venus"/>"#).unwrap();
    assert_eq!(first_text(&ui, more), "Venus");
}

/// The same-origin rule compared origins that could not be read as equal:
/// from a file of an app's own URL scheme, `file:///etc/passwd` and other
/// hosts passed as "the same origin" and went to the app's fetcher.
#[test]
fn a_file_of_a_custom_scheme_stays_on_its_origin() {
    assert_eq!(resolve(Some("app://ui/page.rfml"), "part.rfml").unwrap(), "app://ui/part.rfml");
    assert_eq!(resolve(Some("app://ui/a/page.rfml"), "/img/x.png").unwrap(), "app://ui/img/x.png");
    for bad in ["file:///etc/passwd", "app://other/x.rfml", "other://ui/x.rfml", "http://ui/x.rfml", "//other/x.rfml"] {
        let e = resolve(Some("app://ui/page.rfml"), bad).unwrap_err();
        assert!(e.contains("same origin"), "{bad}: {e}");
    }
    // http as before
    assert!(resolve(Some("https://a.example/x/page.rfml"), "../y.png").is_ok());
    assert!(resolve(Some("https://a.example/page.rfml"), "https://b.example/y.png").is_err());
    assert!(resolve(Some("https://a.example/page.rfml"), "file:///etc/passwd").is_err());
    assert!(resolve(Some("https://a.example/page.rfml"), "http://a.example/y.png").is_err(), "another scheme is another origin");
}

// ---- @font-face --------------------------------------------------------------------

const BOLD: &[u8] = include_bytes!("../../../../assets/fonts/NotoSans-Bold.ttf");

/// A WOFF 1 file of a font file, its tables stored without compression.
fn woff(sfnt: &[u8]) -> Vec<u8> {
    let u16_at = |o: usize| u16::from_be_bytes([sfnt[o], sfnt[o + 1]]) as usize;
    let u32_at = |o: usize| u32::from_be_bytes([sfnt[o], sfnt[o + 1], sfnt[o + 2], sfnt[o + 3]]) as usize;
    let n = u16_at(4);
    let mut out = b"wOFF".to_vec();
    out.extend_from_slice(&sfnt[0..4]);
    out.extend_from_slice(&[0; 4]); // length (not read)
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&(sfnt.len() as u32).to_be_bytes());
    out.resize(44, 0);
    let mut data = Vec::new();
    let start = 44 + 20 * n;
    for t in 0..n {
        let r = 12 + 16 * t;
        let (off, len) = (u32_at(r + 8), u32_at(r + 12));
        out.extend_from_slice(&sfnt[r..r + 4]);
        out.extend_from_slice(&((start + data.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        out.extend_from_slice(&sfnt[r + 4..r + 8]);
        data.extend_from_slice(&sfnt[off..off + len]);
        data.resize(data.len().div_ceil(4) * 4, 0);
    }
    out.extend_from_slice(&data);
    out
}

#[test]
fn woff_files_read_as_their_font() {
    let back = crate::fontface::woff_to_sfnt(&woff(BOLD)).unwrap();
    let a = rf_text::Font::from_bytes(back).unwrap();
    let b = rf_text::Font::from_bytes(BOLD.to_vec()).unwrap();
    assert_eq!(a.glyph_count(), b.glyph_count());
    assert_eq!(a.family_name(), b.family_name());
    assert!(crate::fontface::woff_to_sfnt(b"wOFF\0\0").is_err());
}

#[test]
fn font_face_gives_a_family_its_font() {
    let woff = woff(BOLD);
    let mut ui = ui_with(&[("fonts/b.ttf", BOLD), ("fonts/b.woff", &woff)]);
    let css = r#"
        @font-face { font-family: Brand; src: url(missing.woff2) format("woff2"), url(nothing.ttf), url(fonts/b.ttf) }
        @font-face { font-family: "Web Font"; src: url(fonts/b.woff) format("woff") }
        .a { font-family: Brand, sans } .w { font-family: 'Web Font' } .b { font-weight: bold }"#;
    let root = ui.load_markup(&format!(r#"<box><style>{css}</style><text id="a" class="a">Hello world</text><text id="w" class="w">Hello world</text><text id="b" class="b">Hello world</text><text id="n">Hello world</text></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 200.0);
    let (a, w, b, n) = (size(&ui, "a").0, size(&ui, "w").0, size(&ui, "b").0, size(&ui, "n").0);
    assert_eq!(a, b, "Brand is the bold font");
    assert_eq!(w, b, "so is the WOFF font");
    assert_ne!(n, b);
    let warnings = ui.take_warnings().join("\n");
    assert!(warnings.contains("WOFF2 is not supported"), "{warnings}");
    assert!(warnings.contains("nothing.ttf"), "{warnings}");
    // the same rules again load nothing again
    let fonts = ui.fonts().len();
    ui.load_markup(&format!("<box><style>{css}</style></box>")).unwrap();
    ui.update(800.0, 200.0);
    assert_eq!(ui.fonts().len(), fonts);
}

/// `size-adjust` scales the advances and the font's metrics of its face
/// (and the glyphs it draws), not a line height the author gives; the
/// overrides set the ascent, descent and line gap as parts of the font
/// size, scaled by `size-adjust` as well.
#[test]
fn font_face_size_adjust_and_metric_overrides() {
    let mut ui = ui_with(&[("fonts/b.ttf", BOLD)]);
    let css = r#"
        @font-face { font-family: Plain; src: url(fonts/b.ttf) }
        @font-face { font-family: Half; src: url(fonts/b.ttf); size-adjust: 50% }
        @font-face { font-family: Over; src: url(fonts/b.ttf); ascent-override: 80%; descent-override: 20%; line-gap-override: 10% }
        @font-face { font-family: Both; src: url(fonts/b.ttf); size-adjust: 92.3%; ascent-override: 100%; descent-override: 0%; line-gap-override: normal }
        text { align-self: flex-start }
        .p40 { font: 40px Plain } .p20 { font: 20px Plain } .h40 { font: 40px Half }
        .o { font: 50px Over } .b { font: 100px Both }
        .fixed { line-height: 1.5 } .px { line-height: 30px }
        .ch { font: 40px Half; width: 10ch; height: 2ex } .ch20 { font: 20px Plain; width: 10ch; height: 2ex }"#;
    let markup = format!(
        r#"<box style="flex-direction: column"><style>{css}</style>
        <text id="p40" class="p40">Play along</text><text id="p20" class="p20">Play along</text><text id="h40" class="h40">Play along</text>
        <text id="hf" class="h40 fixed">Play along</text><text id="hpx" class="h40 px">Play along</text>
        <text id="o" class="o">Play along</text><text id="b" class="b">Play along</text><text id="p92" style="font: 92.3px Plain">Play along</text>
        <box id="ch" class="ch"/><box id="ch20" class="ch20"/></box>"#
    );
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(1000.0, 1000.0);
    let (p40, p20, h40) = (size(&ui, "p40"), size(&ui, "p20"), size(&ui, "h40"));
    assert!(p40.0 > 150.0, "{p40:?}");
    // 40px at 50%: the text and its normal line are those of 20px
    assert_eq!(h40, p20, "size-adjust: 50% at 40px is 20px");
    // an author line height does not come from the font: not scaled
    assert_eq!(size(&ui, "hf"), (p20.0, 60.0));
    assert_eq!(size(&ui, "hpx"), (p20.0, 30.0));
    // overrides: ascent 40 + descent 10 + line gap 5 (each rounded)
    let o = size(&ui, "o");
    assert!((o.0 - p40.0 * 1.25).abs() < 1.0 && o.1 == 55.0, "{o:?}");
    // size-adjust 92.3% scales the advances and the overrides: the line is
    // round(100 x 0.923) + 0 = 92 high
    let b = size(&ui, "b");
    assert_eq!(b.0, size(&ui, "p92").0, "as wide as the font at 92.3px");
    assert_eq!(b.1, 92.0);
    // ch and ex come from the scaled face
    assert_eq!(size(&ui, "ch"), size(&ui, "ch20"));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn font_face_from_a_source_that_answers_later() {
    let later = Later::with(&[("https://fonts.example/b.ttf", BOLD)]);
    let mut ui = Ui::with_threads(1);
    ui.set_url_source(later.clone());
    let root = ui.load_markup(r#"<box><style>@font-face { font-family: Brand; src: url(https://fonts.example/b.ttf) } .a { font-family: Brand }</style><text id="a" class="a">Hello world</text><text id="b" style="font-weight: bold">Hello world</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 200.0);
    assert_ne!(size(&ui, "a").0, size(&ui, "b").0, "the next family until the font is there");
    later.answer();
    wait(&mut ui, |ui| size(ui, "a").0 == size(ui, "b").0);
}

/// `@import url(x) layer(name) supports(...) media`: the rules of the file
/// are in that layer (an unlayered rule wins over them) and hold only
/// under the conditions.
#[test]
fn imports_with_a_layer_supports_and_media() {
    let mut ui = ui_with(&[
        ("base.css", b"#a { background-color: #ff0000 } #b { background-color: #ff0000 } @layer inner { #c { background-color: #ff0000 } }"),
        ("wide.css", b"#d { background-color: #00ff00 }"),
        ("never.css", b"#e { background-color: #00ff00 }"),
        ("app.css", b"@import url(base.css) layer(base);\n@import 'wide.css' (min-width: 150px);\n@import 'never.css' supports(float: left);\n@layer base { #b { background-color: #0000ff } }\n#a { background-color: #00ffff } #c { background-color: #00ffff }"),
    ]);
    ui.set_stylesheet_file("main", "app.css").unwrap();
    let root = ui.load_markup(r#"<box><box id="a"/><box id="b"/><box id="c"/><box id="d"/><box id="e"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    assert_eq!(bg(&ui, "a"), 0xFF00_FFFF, "an unlayered rule wins over the imported layer");
    assert_eq!(bg(&ui, "b"), 0xFF00_00FF, "the later rule of the same layer wins");
    assert_eq!(bg(&ui, "c"), 0xFF00_FFFF, "a layer inside the imported layer");
    assert_eq!(bg(&ui, "d"), 0xFF00_FF00, "the media list holds");
    assert_eq!(bg(&ui, "e"), 0, "supports() does not hold");
    ui.update(100.0, 200.0);
    assert_eq!(bg(&ui, "d"), 0, "the media list does not hold in a narrow window");
}

/// The `supports()` and media list of an `@import` gate also the
/// `@keyframes` and `@property` rules of the file, and the media list is
/// asked again when the window changes.
#[test]
fn import_conditions_gate_keyframes_and_properties() {
    let mut ui = ui_with(&[
        ("wide.css", b"@keyframes grow { from { width: 30px } to { width: 30px } } @property --w { syntax: \"<length>\"; inherits: false; initial-value: 40px; }"),
        ("never.css", b"@keyframes shrink { from { width: 5px } to { width: 5px } } @property --h { syntax: \"<length>\"; inherits: false; initial-value: 40px; }"),
        ("app.css", b"@import 'wide.css' (min-width: 150px);\n@import 'never.css' supports(float: left);\n#a { width: 10px; height: 10px; animation: grow 1s paused } #b { width: 10px; height: 10px; animation: shrink 1s paused } #c { width: var(--w, 10px); height: var(--h, 10px) }"),
    ]);
    ui.set_stylesheet_file("main", "app.css").unwrap();
    let root = ui.load_markup(r#"<box style="align-items: start"><box id="a"/><box id="b"/><box id="c"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.take_warnings(), ["animation: no @keyframes named 'shrink'"], "the gated keyframes do not count");
    assert_eq!(size(&ui, "a").0, 30.0, "the keyframes of a file whose media list holds");
    assert_eq!(size(&ui, "b").0, 10.0, "no keyframes from a file whose supports() fails");
    assert_eq!(size(&ui, "c"), (40.0, 10.0), "@property of the file that holds only");
    ui.update(100.0, 200.0);
    ui.update(100.0, 200.0);
    assert_eq!(size(&ui, "a").0, 10.0, "a narrow window: the keyframes are gone");
    assert_eq!(size(&ui, "c"), (10.0, 10.0), "and so is the @property rule");
    ui.update(200.0, 200.0);
    ui.update(200.0, 200.0);
    assert_eq!(size(&ui, "a").0, 30.0, "wide again");
    assert_eq!(size(&ui, "c").0, 40.0);
}

/// An `<img>` of an SVG file draws it as vectors, sized by its own width
/// and height like the svg node: known by the extension, or by the
/// content (`<svg`, `<?xml`) when the name does not say it.
#[test]
fn an_image_of_an_svg_file_draws_it() {
    let xml = format!("<?xml version=\"1.0\"?>\n{SVG}");
    let mut ui = ui_with(&[("icons/mail.svg", SVG.as_bytes()), ("logo", xml.as_bytes())]);
    let root = ui
        .load_markup(r#"<link rel="preset" href="html"><div style="display: flex; align-items: flex-start"><img id="mail" src="/icons/mail.svg"><img id="logo" src="logo"><img id="wide" src="icons/mail.svg" style="width: 40px"></div>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    wait(&mut ui, |ui| ui.assets_pending() == 0 && size(ui, "logo").0 > 0.0);
    ui.update(200.0, 200.0);
    assert_eq!(size(&ui, "mail"), (10.0, 20.0));
    assert_eq!(size(&ui, "logo"), (10.0, 20.0));
    assert_eq!(size(&ui, "wide"), (40.0, 80.0), "CSS sizes it, the ratio stays");
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

/// `data:` URLs load like files, with no assets: SVG as percent-encoded
/// text or base64, and other pictures in base64 (the media type picks SVG,
/// the content picks the decoder).
#[test]
fn data_urls_load_like_files() {
    let svg_text = "data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%20width%3D%2210%22%20height%3D%2220%22%3E%3Crect%20width%3D%2210%22%20height%3D%2220%22%20fill%3D%22red%22/%3E%3C/svg%3E";
    let svg_b64 = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxMCIgaGVpZ2h0PSIyMCI+PHJlY3Qgd2lkdGg9IjEwIiBoZWlnaHQ9IjIwIiBmaWxsPSJyZWQiLz48L3N2Zz4=";
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAYAAACddGYaAAAAEUlEQVR4nGP4z8DwH4YZkDkAm34L9XKwuTwAAAAASUVORK5CYII=";
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(&format!(
            r#"<link rel="preset" href="html"><div style="display: flex; align-items: flex-start"><img id="a" src="{svg_text}"><img id="b" src="{svg_b64}"><img id="c" src="{png}"><svg id="d" src="{svg_b64}"/><img id="e" src="data:image/png;base64,@@@" on-error="bad"></div>"#
        ))
        .unwrap();
    ui.set_root(root).unwrap();
    for _ in 0..3 {
        ui.update(200.0, 200.0);
    }
    assert_eq!(size(&ui, "a"), (10.0, 20.0));
    assert_eq!(size(&ui, "b"), (10.0, 20.0));
    assert_eq!(size(&ui, "c"), (3.0, 2.0));
    assert_eq!(size(&ui, "d"), (10.0, 20.0));
    let w = ui.take_warnings();
    assert!(w.len() == 1 && w[0].contains("base64"), "only the broken one warns: {w:?}");
    assert!(ui.take_actions().iter().any(|a| &*a.name == "bad" && a.event == "error"));
}

#[test]
fn data_url_parts() {
    assert_eq!(decode_data_url("data:,a%20b").unwrap(), ("text/plain".to_string(), b"a b".to_vec()));
    assert_eq!(decode_data_url("data:image/svg+xml;charset=utf-8;base64,PHN2Zz4=").unwrap().1, b"<svg>");
    assert!(decode_data_url("data:image/png").is_err());
    assert!(is_svg_src("a/b.SVG?v=2") && is_svg_src("DATA:image/svg+xml,<svg/>") && !is_svg_src("a.png"));
    assert!(looks_like_svg(b"\xEF\xBB\xBF  <svg/>") && looks_like_svg(b"<?xml?>") && !looks_like_svg(b"\x89PNG"));
}

// ---- pictures of CSS url()s --------------------------------------------------

/// A square SVG with only a ratio (a viewBox): its left half is red.
const HALF: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="5" height="10" fill="red"/></svg>"#;
const RED: u32 = 0xFFFF_0000;
const WHITE: u32 = 0xFFFF_FFFF;
const GREEN: u32 = 0xFF00_A000;

/// A page of boxes on white, with the files of the assets, its files loaded.
fn css_page(files: &[(&str, &[u8])], css: &str, boxes: &str) -> Ui {
    let mut ui = ui_with(files);
    let root = ui.load_markup(&format!(r#"<box style="width: 200; height: 100; background-color: #ffffff; align-items: flex-start"><style>{css}</style>{boxes}</box>"#)).unwrap();
    ui.set_root(root).unwrap();
    wait(&mut ui, |ui| ui.assets_pending() == 0);
    ui
}

/// An SVG file as `mask-image` loads by itself (no node asks for it) and
/// masks with its alpha: inside the shape the box is painted, outside it
/// is gone. A PNG-like file (QOI here) as a background loads the same way.
#[test]
fn an_svg_mask_of_a_css_url_loads_and_masks_with_its_shape() {
    let mut ui = css_page(
        &[("signs/half.svg", HALF), ("g.qoi", &qoi(0x80))],
        "#m { width: 40; height: 20; background-color: #00a000; mask: url(signs/half.svg) center / contain no-repeat }
         #p { width: 30; height: 20; background: url(g.qoi) 0 0 / 30px 20px no-repeat }",
        r#"<box id="m"/><box id="p"/>"#,
    );
    let s = ui.render(200, 100, 1.0);
    // contain: the square is 20x20 in the middle (x 10..30), its left half shows
    assert_eq!(s.pixel(15, 10), GREEN, "inside the shape");
    assert_eq!(s.pixel(25, 10), WHITE, "outside the shape");
    assert_eq!(s.pixel(5, 10), WHITE, "outside the picture");
    assert_eq!(s.pixel(45, 10), 0xFF80_8080, "the QOI background");
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

/// An SVG background: `contain`, tiles that repeat, and the natural size
/// of an SVG with `width` and `height` (CSS Images 3 default sizing).
#[test]
fn an_svg_background_takes_size_position_and_repeat() {
    let sized: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 10 10"><rect width="5" height="10" fill="red"/></svg>"#;
    let mut ui = css_page(
        &[("half.svg", HALF), ("sized.svg", sized)],
        "#c { width: 40; height: 20; background: url(half.svg) center / contain no-repeat }
         #t { width: 40; height: 20; background: url(half.svg) 0 0 / 10px 10px repeat }
         #n { width: 40; height: 20; background: url(sized.svg) no-repeat }",
        r#"<box id="c"/><box id="t"/><box id="n"/>"#,
    );
    let s = ui.render(200, 100, 1.0);
    // contain: 20x20 at x 10..30
    assert_eq!([s.pixel(15, 10), s.pixel(25, 10), s.pixel(5, 10)], [RED, WHITE, WHITE], "contain");
    // tiles of 10x10 from x 40: red, white, red, white ... in both rows
    assert_eq!([s.pixel(42, 5), s.pixel(47, 5), s.pixel(52, 15), s.pixel(57, 15), s.pixel(72, 5)], [RED, WHITE, RED, WHITE, RED], "repeat");
    // auto: its own 8x8 at x 80
    assert_eq!([s.pixel(82, 2), s.pixel(86, 2), s.pixel(82, 10)], [RED, WHITE, WHITE], "natural size");
    assert!(ui.take_warnings().is_empty());
}

/// At a scale of 2 the SVG is drawn with the screen's pixels: an edge on
/// a half px (a whole device pixel) is sharp, not the blur of a picture
/// made at scale 1 and stretched.
#[test]
fn an_svg_background_is_sharp_at_scale_2() {
    let edge: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 10"><rect width="41" height="10" fill="red"/></svg>"#;
    let mut ui = css_page(&[("edge.svg", edge)], "#e { width: 40; height: 5; background: url(edge.svg) 0 0 / 40px 5px no-repeat }", r#"<box id="e"/>"#);
    // the edge is at 20.5 px: device pixel 41
    let s = ui.render(200, 100, 2.0);
    assert_eq!((s.pixel(40, 4), s.pixel(41, 4)), (RED, WHITE));
}

/// A box that changes its size draws the SVG at the new size, the same as
/// a page made at that size.
#[test]
fn an_svg_mask_follows_the_size_of_its_box() {
    let css = "#m { width: 40; height: 20; background-color: #00a000; mask: url(half.svg) center / contain no-repeat } #m.big { width: 80; height: 40 }";
    let mut ui = css_page(&[("half.svg", HALF)], css, r#"<box id="m"/>"#);
    let before = ui.render(200, 100, 1.0);
    assert_eq!(before.pixel(15, 10), GREEN);
    let m = ui.find("m").unwrap();
    ui.set_class(m, "big", true).unwrap();
    ui.update(200.0, 100.0);
    let after = ui.render(200, 100, 1.0);
    // 40x40 at x 20..60: its left half (20..40) shows
    assert_eq!([after.pixel(30, 20), after.pixel(50, 20), after.pixel(15, 20)], [GREEN, WHITE, WHITE]);
    let mut full = css_page(&[("half.svg", HALF)], css, r#"<box id="m" class="big"/>"#);
    let fresh = full.render(200, 100, 1.0);
    for y in 0..100 {
        for x in 0..200 {
            assert_eq!(after.pixel(x, y), fresh.pixel(x, y), "at {x}, {y}: incremental = full");
        }
    }
}

/// An SVG file that does not parse, and a file that is not there, give a
/// warning each (once), and the box draws as without the picture.
#[test]
fn a_broken_svg_of_a_css_url_warns() {
    let mut ui = css_page(
        &[("bad.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"5\"")],
        "#a { width: 40; height: 20; background: url(bad.svg) } #b { width: 40; height: 20; mask-image: url(gone.svg) }",
        r#"<box id="a"/><box id="b"/>"#,
    );
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("url(bad.svg)")), "{w:?}");
    assert!(w.iter().any(|w| w.contains("url(gone.svg)") && w.contains("not found")), "{w:?}");
    assert_eq!(w.len(), 2, "{w:?}");
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty(), "once");
}
