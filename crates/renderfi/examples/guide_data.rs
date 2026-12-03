//! Cookbook recipes: data, themes, threads and tools (docs/guide/cookbook.md).
//!
//!   cargo run --release -p renderfi --example guide_data   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, THEME_DARK, THEME_LIGHT, base_ui};
use renderfi::{Action, AssetEvent, AssetSource, Color, DirAssets, Diagnostic, Input, Key, NodeId, PointerButton, Row, Ui};
use rf_widgets::dock::Dock;
use rf_widgets::{check, color, number, slider};
use std::path::Path;

pub fn main() {
    inspector();
    theme_and_language();
    app_files();
    worker_thread();
    hot_reload();
    list_from_code();
    big_list();
    docking();
    split_view();
    test_your_ui();
}

// region: inspector
const INSPECTOR: &str = r##"
<box class="app">
  <box class="card">
    <text class="title" text={obj.name}/>
    <box class="row"><text class="label">Position X</text><number-field id="x" class="grow" value={obj.x} step="0.1" precision="2" on-change="obj.x"/></box>
    <box class="row"><text class="label">Position Y</text><number-field id="y" class="grow" value={obj.y} step="0.1" precision="2" on-change="obj.y"/></box>
    <box class="row"><text class="label">Opacity</text><slider id="opacity" class="grow" value={obj.opacity} max="1" step="0.05" on-change="obj.opacity"/></box>
    <box class="row"><text class="label">Color</text><color-picker id="color" style="width: 60" value={obj.color} on-change="obj.color"/></box>
    <checkbox id="visible" checked={obj.visible} on-change="obj.visible">Visible</checkbox>
  </box>
  <text class="muted" text={obj.summary}/>
</box>"##;

/// The model. Widgets show it; the app changes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Obj {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub opacity: f64,
    pub color: u32,
    pub visible: bool,
}

/// Push the whole model into the UI. Setting data sends no action, so this
/// cannot loop back into `inspector_action`.
pub fn show_obj(ui: &mut Ui, o: &Obj) {
    ui.set_data("obj.name", o.name.as_str());
    ui.set_data("obj.x", o.x);
    ui.set_data("obj.y", o.y);
    ui.set_data("obj.opacity", o.opacity);
    ui.set_data("obj.color", Color(o.color));
    ui.set_data("obj.visible", o.visible);
    ui.set_data("obj.summary", format!("{} at ({:.2}, {:.2}), {:.0}% opaque{}", o.name, o.x, o.y, o.opacity * 100.0, if o.visible { "" } else { ", hidden" }));
}

/// A widget changed: copy its value into the model and show the model again.
pub fn inspector_action(ui: &mut Ui, o: &mut Obj, a: &Action) {
    match &*a.name {
        "obj.x" => o.x = number::value(ui, a.node),
        "obj.y" => o.y = number::value(ui, a.node),
        "obj.opacity" => o.opacity = slider::value(ui, a.node),
        "obj.color" => o.color = color::value(ui, a.node),
        "obj.visible" => o.visible = check::checked(ui, a.node),
        _ => return,
    }
    show_obj(ui, o);
}
// endregion

fn inspector() {
    let mut h = Harness::new(base_ui(), INSPECTOR, (520.0, 300.0));
    let mut obj = Obj { name: "Cube".into(), x: 1.25, y: 0.0, opacity: 1.0, color: 0xFFB8_7333, visible: true };
    show_obj(&mut h.ui, &obj);
    h.frame();
    // the user presses the arrow key on the X field
    for a in h.press_on("x", Key::Up) {
        inspector_action(&mut h.ui, &mut obj, &a);
    }
    h.frame();
    assert_eq!(obj.x, 1.35);
    // undo: the app changes the model, the widgets follow
    obj.x = 3.0;
    show_obj(&mut h.ui, &obj);
    h.frame();
    assert_eq!(number::value(&h.ui, h.ui.find("x").unwrap()), 3.0);
    h.png("inspector");
}

// region: theme-language
const SETTINGS_BAR: &str = r##"
<box class="app">
  <box class="row">
    <text class="title" text-key="title">Library</text>
    <box class="grow"/>
    <button id="theme-btn" class="btn" on-click="theme.toggle"><text text-key="theme">Switch theme</text></button>
    <button id="lang-btn" class="btn" on-click="lang.toggle"><text text-key="lang">Deutsch</text></button>
  </box>
  <box class="card">
    <text text-key="books" text-args={library.args}>0 books</text>
    <input class="field" placeholder="Search..." placeholder-key="search"/>
  </box>
</box>"##;

const EN: &str = "# English\ntitle = Library\ntheme = Switch theme\nlang = Deutsch\nbooks = {count} books on {shelves} shelves\nsearch = Search...\n";
const DE: &str = "# Deutsch\ntitle = Bibliothek\ntheme = Design wechseln\nlang = English\nbooks = {count} Buecher auf {shelves} Regalen\nsearch = Suchen...\n";

pub struct Look {
    pub dark: bool,
    pub german: bool,
}

/// Replace the "theme" sheet. It keeps its place in the cascade, so the
/// widgets and the app sheets stay as they are. Only variables change.
pub fn apply_theme(ui: &mut Ui, dark: bool) {
    ui.set_stylesheet("theme", if dark { THEME_DARK } else { THEME_LIGHT }).unwrap();
}

pub fn apply_language(ui: &mut Ui, german: bool) {
    ui.set_language_text(if german { "de" } else { "en" }, if german { DE } else { EN });
}

pub fn look_action(ui: &mut Ui, look: &mut Look, a: &Action) {
    match &*a.name {
        "theme.toggle" => {
            look.dark = !look.dark;
            apply_theme(ui, look.dark);
        }
        "lang.toggle" => {
            look.german = !look.german;
            apply_language(ui, look.german);
        }
        _ => {}
    }
}
// endregion

// region: widget-words
/// The widgets speak the app's language: `rf_widgets::install` puts their
/// words (OK, Cancel, Today, the edit menu...) under the app's tables. A
/// new language is one file of the app; a key of the app's own wins.
pub fn widget_words(ui: &mut Ui) {
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    // lang/fr.lang of the app: its own texts, and one widget word it wants otherwise
    ui.set_language_text("fr", "title = Bibliothèque\nrf.today = Ce jour");
    assert_eq!(ui.translate("rf.cancel"), Some("Annuler")); // from the widgets' table
    assert_eq!(ui.translate("rf.today"), Some("Ce jour")); // the app's key wins
    assert_eq!(ui.locale().month_name(3, false), "mars"); // month names from CLDR
    // the widgets' table, to read it or to start a table of your own
    assert!(rf_widgets::language_text("fr").unwrap().contains("rf.ok = OK"));
}
// endregion

fn theme_and_language() {
    widget_words(&mut Ui::new());
    let mut h = Harness::new(base_ui(), SETTINGS_BAR, (520.0, 170.0));
    apply_language(&mut h.ui, false);
    h.ui.set_data("library.args", "count=1204; shelves=18");
    h.frame();
    h.png("theme-dark-en");
    let mut look = Look { dark: true, german: false };
    let mut actions = h.click("theme-btn");
    actions.extend(h.click("lang-btn"));
    for a in actions {
        look_action(&mut h.ui, &mut look, &a);
    }
    h.frame();
    assert_eq!(h.ui.language(), Some("de"));
    h.png("theme-light-de");
}

// region: app-files
/// An app kept as files, like examples/modeler: `app.rfml` (markup), `app.css`, `themes/<name>.css`,
/// `lang/<code>.lang` and `icons/<name>.svg` (each becomes `<svg src="name"/>`). `files` is a
/// folder (`DirAssets`) or the bundle in the binary (`BundleAssets`, see assets.md).
pub fn load_app(ui: &mut Ui, files: impl AssetSource, name: &str, theme: &str, lang: &str) -> Result<NodeId, String> {
    ui.set_assets(files);
    for path in ui.asset_list("icons") {
        let icon_name = path.trim_start_matches("icons/").trim_end_matches(".svg").to_string();
        let svg = String::from_utf8(ui.read_asset(&path).unwrap_or_default()).map_err(|e| format!("{path}: {e}"))?;
        ui.add_svg(&icon_name, &svg).map_err(|e| format!("{path}: {e:?}"))?;
    }
    // sheets apply in the order they were added: widgets, then the app, then the theme variables
    // (variables work from any sheet, but a theme is easy to swap when it has its own slot)
    ui.set_stylesheet("widgets", rf_widgets::STYLE).map_err(|e| format!("{e:?}"))?;
    ui.set_stylesheet_file("app", &format!("{name}.css"))?;
    ui.set_stylesheet_file("theme", &format!("themes/{theme}.css"))?;
    ui.load_language_file(lang, &format!("lang/{lang}.lang"))?;
    let root = ui.load_markup_file(&format!("{name}.rfml")).map_err(|problems| problems.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"))?;
    ui.set_root(root).map_err(|e| e.to_string())?;
    Ok(root)
}
// endregion

/// Stands in for the modeler's `<viewport-3d>` (apps/modeler/src/viewport.rs).
struct EmptyView;

impl renderfi::NativeWidget for EmptyView {
    fn paint(&mut self, _cx: &mut renderfi::WidgetCx, _p: &mut renderfi::native::Painter) {}
}

fn app_files() {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    // the modeler's timeline panel is app code (apps/modeler/crates/timeline): here an empty box
    rf_widgets::tree::add_type(ui.context_mut(), "timeline", "box", "A stand-in for the modeler's timeline.", &[], vec![]).unwrap();
    // the modeler's 3D views are a widget type of that app: here an empty stand-in
    let props = vec![renderfi::native::prop("view", renderfi::Kind::String, "persp"), renderfi::native::prop("shading", renderfi::Kind::String, "solid")];
    ui.register_native("viewport-3d", "box", props, &[], |_| Box::new(EmptyView)).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modeler");
    load_app(&mut ui, DirAssets::new(dir), "modeler", "light", "de").unwrap();
    let mut widgets = rf_widgets::Widgets::new(&mut ui).unwrap();
    let dock_node = ui.find("dock").unwrap();
    Dock::attach(&mut ui, dock_node).unwrap();
    ui.update(1200.0, 700.0);
    widgets.frame(&mut ui);
    let surface = ui.render(1200, 700, 1.0);
    surface.save(&common::out_dir().join("app-files.png")).unwrap();
    assert!(ui.take_warnings().is_empty());
}

// region: worker
const JOBS: &str = r##"
<box class="app">
  <box class="card">
    <text text={job.percent}/>
    <box id="log" style="flex-direction: column; gap: 2"/>
  </box>
</box>"##;

/// Work on another thread. Nothing here touches the `Ui` directly:
/// `SignalSender` and `Remote` queue their changes, and the next `Ui::update`
/// on the UI thread applies them in order. `wake` makes a sleeping event
/// loop run that update (with rf-platform: `platform.waker()`).
pub fn spawn_worker(ui: &Ui, log: NodeId, wake: impl Fn() + Send + 'static) -> std::thread::JoinHandle<()> {
    let data = ui.signal_sender();
    let remote = ui.remote();
    std::thread::spawn(move || {
        for step in 1..=4 {
            std::thread::sleep(std::time::Duration::from_millis(5)); // the real work
            data.set("job.percent", format!("{}% done", step * 25));
            // a transaction applies as one unit: no frame shows half of it
            let mut tx = remote.transaction();
            let line = tx.create("text");
            tx.set(line, "text", format!("step {step} finished"));
            tx.append_child(log, line);
            tx.commit();
            wake();
        }
    })
}
// endregion

fn worker_thread() {
    let mut h = Harness::new(base_ui(), JOBS, (520.0, 190.0));
    let log = h.ui.find("log").unwrap();
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = woken.clone();
    let worker = spawn_worker(&h.ui, log, move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    worker.join().unwrap();
    assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 4);
    h.frame(); // the queued changes are applied here
    assert_eq!(h.ui.context().node(log).unwrap().children.len(), 4);
    h.png("worker");
}

// region: hot-reload
/// Files from a folder (`DirAssets`) reload by themselves when they change:
/// stylesheets, languages, SVGs and images in place, and markup loaded with
/// `load_markup_file` is built again and put in place of the old tree.
pub fn load_watched(ui: &mut Ui, dir: &Path) -> Result<NodeId, Vec<Diagnostic>> {
    ui.set_assets(DirAssets::new(dir));
    let root = ui.load_markup_file("main.rfml")?;
    ui.set_root(root).unwrap();
    Ok(root)
}

/// After each `update`: node ids from a rebuilt tree are stale, so find
/// the nodes you keep again. A bad edit keeps the old tree and warns.
pub fn after_update(ui: &mut Ui, title: &mut Option<NodeId>) {
    for event in ui.asset_events() {
        match event {
            AssetEvent::MarkupReplaced { .. } => *title = ui.find("title"),
            AssetEvent::Changed { path } => println!("{path} changed"),
            _ => {}
        }
    }
    for w in ui.take_warnings() {
        eprintln!("{w}"); // "main.rfml:1:18: unknown element <nope>"
    }
}
// endregion

fn hot_reload() {
    let dir = std::env::temp_dir().join(format!("renderfi-guide-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.rfml");
    std::fs::write(&path, r#"<box class="app"><text id="title" class="title">Version one</text></box>"#).unwrap();
    let mut ui = base_ui();
    load_watched(&mut ui, &dir).unwrap();
    let mut title = ui.find("title");
    let mut h = Harness { widgets: rf_widgets::Widgets::new(&mut ui).unwrap(), ui, size: (520.0, 90.0) };
    h.frame();
    // a bad edit reports problems and keeps the old UI
    std::fs::write(&path, r#"<box class="app"><nope/></box>"#).unwrap();
    bump_mtime(&path);
    h.ui.check_assets(); // an app's update does this when the watcher sees the change
    let w = h.ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("main.rfml:1:18: unknown element <nope>")), "{w:?}");
    assert!(h.ui.find("title").is_some());
    // a good edit replaces it
    std::fs::write(&path, r#"<box class="app"><text id="title" class="title">Version two</text></box>"#).unwrap();
    bump_mtime(&path);
    h.ui.check_assets();
    let old = title;
    after_update(&mut h.ui, &mut title);
    assert!(title.is_some() && title != old);
    h.frame();
    h.png("hot-reload");
    std::fs::remove_dir_all(&dir).ok();
}

/// File times can have a coarse step: make sure the edit has a new time.
fn bump_mtime(path: &Path) {
    let later = std::time::UNIX_EPOCH + renderfi::time::unix_time() + std::time::Duration::from_secs(5);
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(later).unwrap();
}

// region: builder
/// UI from code, with no markup: describe the children, and `build` makes
/// the tree match. Call it again when the data changes; kept rows keep their
/// nodes, so an unchanged list costs no layout.
pub fn show_files(ui: &mut Ui, parent: NodeId, files: &[(&str, u64)], selected: &str) {
    ui.build(parent, |b| {
        for (name, size) in files {
            let class = if *name == selected { "item selected" } else { "item" };
            b.node("box").key(name).class(class).on_click(&format!("open:{name}")).children(|b| {
                b.text(name).set("flex-grow", 1.0);
                b.text(&format!("{} KB", size / 1024)).class("muted");
            });
        }
    });
}
// endregion

fn list_from_code() {
    let mut ui = base_ui();
    ui.set_stylesheet(
        "files",
        ".item { flex-direction: row; height: 26; padding: 0 8; align-items: center; border-radius: 4 } .item.selected { background-color: var(--rf-accent); color: var(--rf-accent-fg) }",
    )
    .unwrap();
    let mut h = Harness::new(ui, r#"<box class="app"><box id="files" class="card" style="flex-direction: column; gap: 2"/></box>"#, (520.0, 170.0));
    let panel = h.ui.find("files").unwrap();
    let files = [("report.pdf", 482_000), ("notes.txt", 2_100), ("photo.jpg", 3_400_000)];
    show_files(&mut h.ui, panel, &files, "notes.txt");
    h.frame();
    let before = h.ui.context().node(panel).unwrap().children.clone();
    show_files(&mut h.ui, panel, &files, "photo.jpg");
    assert_eq!(h.ui.context().node(panel).unwrap().children, before, "the same nodes, only classes changed");
    h.png("builder");
}

// region: big-list
const BIG_LIST: &str = r##"
<box class="app">
  <text class="muted" text={big.count}/>
  <box id="scroll" class="card grow" style="overflow: scroll; padding: 0">
    <repeat each={lines} item-size="22" style="flex-direction: column">
      <box class="row" style="height: 22; padding: 0 8"><text class="muted" text={item.n} style="width: 70"/><text text={item.name}/></box>
    </repeat>
  </box>
</box>"##;

/// 100 000 rows. Only the rows in view (and a few more) are real nodes.
/// Every row is `item-size` tall: nothing is measured.
pub fn fill_big_list(ui: &mut Ui, count: usize) {
    let rows = (0..count).map(|i| Row::new(i.to_string()).with("n", format!("{:06}", i + 1)).with("name", format!("Object {}", i + 1))).collect();
    ui.set_list("lines", rows);
    ui.set_data("big.count", format!("{count} rows"));
}
// endregion

fn big_list() {
    let mut h = Harness::new(base_ui(), BIG_LIST, (520.0, 300.0));
    fill_big_list(&mut h.ui, 100_000);
    h.frame();
    let scroll = h.ui.find("scroll").unwrap();
    h.ui.set_scroll_offset(scroll, 0.0, 22.0 * 50_000.0);
    h.frame();
    let built = h.ui.context().tree().len();
    assert!(built < 200, "only the rows in view are built: {built} nodes");
    h.png("big-list");
}

// region: dock
const DOCK_APP: &str = r##"
<box class="app" style="padding: 0; gap: 0">
  <style>
    dock-area { background-color: var(--rf-panel) }
    dock-tabs { height: 24; background-color: var(--rf-header) }
    dock-tab { padding: 0 12; align-items: center; color: var(--rf-muted); cursor: pointer }
    dock-tab.active { background-color: var(--rf-panel); color: var(--rf-fg); font-weight: bold }
    dock-handle { background-color: var(--rf-bg) }
    dock-handle:hover { background-color: var(--rf-accent) }
    dock-max { display: none }
    .pad { padding: 10; gap: 6 }
  </style>
  <dock id="dock" class="grow">
    <dock-split axis="row">
      <dock-area size="150">
        <dock-panel id="files" title="Files" class="pad"><text>main.rs</text><text>lib.rs</text></dock-panel>
        <dock-panel id="search" title="Search" class="pad"><text class="muted">No results</text></dock-panel>
      </dock-area>
      <dock-split axis="column">
        <dock-area><dock-panel id="editor" title="Editor" class="pad"><text class="title">main.rs</text></dock-panel></dock-area>
        <dock-area size="90"><dock-panel id="log" title="Log" class="pad"><text class="muted">Build finished</text></dock-panel></dock-area>
      </dock-split>
    </dock-split>
  </dock>
</box>"##;

/// Make the dock work and route its actions first. Tabs can be clicked and
/// dragged onto other areas, and the bars resized, with no more code.
pub fn dock_actions(ui: &mut Ui, dock: &mut Dock, actions: Vec<Action>) -> Vec<Action> {
    actions.into_iter().filter(|a| !dock.handle(ui, a)).collect()
}
// endregion

fn docking() {
    let mut h = Harness::new(base_ui(), DOCK_APP, (520.0, 300.0));
    let node = h.ui.find("dock").unwrap();
    let mut dock = Dock::attach(&mut h.ui, node).unwrap();
    h.frame();
    let saved = dock.save(&h.ui);
    assert_eq!(saved, "row(150:[files,search] col([editor] 90:[log]))");
    // move the Log panel into the left area as a third tab, with the saved text
    dock.restore(&mut h.ui, "row(150:[files,search,log] col([editor]))").unwrap();
    h.frame();
    // drag the Search tab onto the editor: it becomes a tab there
    let tab = dock.tab_of(&h.ui, dock.find_panel(&h.ui, "search").unwrap()).unwrap();
    let from = h.center_of(tab);
    let area = dock.area_of(&h.ui, dock.find_panel(&h.ui, "editor").unwrap()).unwrap();
    let to = h.center_of(area);
    let actions = h.drag(from, to);
    let rest = dock_actions(&mut h.ui, &mut dock, actions);
    assert!(rest.is_empty());
    h.frame();
    h.png("dock");
    println!("layout: {}", dock.save(&h.ui));
}

// region: split
const SPLIT: &str = r##"
<box class="app" style="padding: 0; gap: 0; flex-direction: row">
  <style>
    .side { flex-shrink: 0; background-color: var(--rf-panel); padding: 12; min-width: 80; max-width: 320 }
    .bar { width: 5; background-color: var(--rf-bg); cursor: ew-resize }
    .bar:hover, .bar:active { background-color: var(--rf-accent) }
  </style>
  <box id="side" class="side" style="width: 160"><text class="title">Sidebar</text></box>
  <splitter class="bar" resizes="side" axis="horizontal"/>
  <box class="grow" style="padding: 12"><text>Drag the bar. The sidebar stops at 80 and 320.</text></box>
</box>"##;
// endregion

fn split_view() {
    let mut h = Harness::new(base_ui(), SPLIT, (520.0, 160.0));
    let bar = h.ui.find_by_class("bar")[0];
    let from = h.center_of(bar);
    h.drag(from, (from.0 + 80.0, from.1));
    let side = h.ui.find("side").unwrap();
    assert_eq!(h.ui.layout(side).unwrap().rect.width, 240.0);
    h.png("split");
}

// region: testing
/// A UI test needs no window: load, update, send input, read the result.
/// `dump_tree` and `dump_accessibility` show the UI as text.
pub fn counter_test() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: row; gap: 8; padding: 8">
                  <box id="inc" on-click="inc" style="padding: 4 10; background-color: #383b42"><text>Add one</text></box>
                  <text id="count" text={count}/>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("count", "0");
    ui.update(300.0, 60.0);

    // the accessibility tree shows what a screen reader (or an AI) sees
    let access = ui.dump_accessibility();
    assert!(access.contains(r#"button "Add one""#), "{access}");

    // click the button like a user: move, press, release
    let r = ui.layout(ui.find("inc").unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() });
    let actions = ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    assert_eq!(actions.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["inc"]);

    // the app reacts; the tree dump shows the new text
    ui.set_data("count", "1");
    ui.update(300.0, 60.0);
    assert!(ui.dump_tree().contains(r#"text="1""#));
    assert!(ui.take_warnings().is_empty(), "styling problems show up here");
}
// endregion

fn test_your_ui() {
    counter_test();
}
