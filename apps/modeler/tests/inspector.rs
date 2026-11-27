//! The inspector over the modeler: picking, the panel's parts, a live
//! edit, the dock panel, and goldens of the pictures (dark theme).

#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod modeler;
#[allow(dead_code)]
#[path = "../src/tool_panel.rs"]
mod tool_panel;

use renderfi::{Action, Input, Key, Mode, Modifiers, NodeId, PointerButton, Surface, Ui, Value};
use rf_app::rf_inspector::Inspector;
use rf_testkit::Golden;
use rf_widgets::dock::Dock;

const W: f32 = 1400.0;
const H: f32 = 900.0;

struct App {
    ui: Ui,
    m: modeler::Modeler,
    dock: Dock,
    inspector: Inspector,
    /// The actions the modeler itself got.
    actions: Vec<Action>,
}

fn key(c: char) -> Input {
    Input::Key { key: Key::Char(c), pressed: true, mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() } }
}

impl App {
    fn new() -> App {
        let mut ui = Ui::with_threads(1);
        ui.set_mode(Mode::Debug);
        ui.set_time(0.0);
        let mut m = modeler::open(&mut ui, "dark", "en");
        let node = modeler::dock_node(&ui);
        let dock = Dock::attach(&mut ui, node).unwrap();
        m.frame(&mut ui, W, H);
        let inspector = Inspector::new(&ui);
        assert!(inspector.is_enabled() && !inspector.is_open() && inspector.ui().is_none());
        App { ui, m, dock, inspector, actions: Vec::new() }
    }

    /// One turn of the app's loop.
    fn turn(&mut self) {
        for _ in 0..3 {
            self.inspector.frame(&mut self.ui);
            tool_panel::INSPECTOR.frame(&mut self.ui, &mut self.dock, &mut self.inspector);
            self.dock.frame(&mut self.ui);
            self.m.frame(&mut self.ui, W, H);
        }
        // (the clock moves on: the inspector follows the app ten times a second)
        self.ui.set_time(self.ui.now() + 0.2);
        self.inspector.frame(&mut self.ui);
        self.m.frame(&mut self.ui, W, H);
    }

    /// An input event as the app's loop gives it: the inspector first.
    fn send(&mut self, input: Input) {
        if !self.inspector.event(&mut self.ui, &input) {
            let actions = self.m.widgets.input(&mut self.ui, input);
            for a in actions {
                if !tool_panel::INSPECTOR.action(&mut self.ui, &mut self.dock, &mut self.inspector, &a) && !self.dock.handle(&mut self.ui, &a) {
                    self.actions.push(a);
                }
            }
        }
        self.turn();
    }

    fn click(&mut self, x: f32, y: f32) {
        self.send(Input::PointerMove { x, y });
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    /// The middle of a node of the UI the inspector's panel is in.
    fn panel_point(&self, node: NodeId) -> (f32, f32) {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let r = ui.box_model(node).expect("laid out").border;
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The first node of the panel with this class (and text, if given).
    fn part(&self, class: &str, text: Option<&str>) -> NodeId {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        let fits = |n: &NodeId| text.is_none_or(|t| ui.text_content(*n).contains(t));
        ui.find_by_class(class).into_iter().find(fits).unwrap_or_else(|| panic!("no .{class} {text:?} in the panel"))
    }

    fn click_part(&mut self, class: &str, text: Option<&str>) {
        let (x, y) = self.panel_point(self.part(class, text));
        self.click(x, y);
    }

    /// The app's picture with the inspector on top, as the window shows it.
    fn picture(&mut self) -> Surface {
        let mut s = Surface::new(W as u32, H as u32);
        self.ui.render_into(&mut s, 1.0);
        if let Some(over) = self.inspector.overlay() {
            over.ui.render_over(&mut s, 1.0);
        }
        s
    }

    /// The texts of the panel's rows of one class.
    fn texts(&self, class: &str) -> Vec<String> {
        let ui = self.inspector.ui().unwrap_or(&self.ui);
        ui.find_by_class(class).into_iter().map(|n| ui.text_content(n)).collect()
    }
}

/// Compare the picture (the app with the inspector over it) and the
/// panel's laid-out tree with the stored golden `name`. The picture is
/// also written to `out/golden/<name>.png`: look at it before blessing
/// (`RF_BLESS=1`).
fn check(app: &mut App, name: &str) {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = here.join("../../out/golden");
    let picture = app.picture();
    let _ = std::fs::create_dir_all(&out);
    picture.write_png(&out.join(format!("{name}.png"))).expect("the picture is written");
    let panel = app.inspector.ui().map(Ui::dump_tree).unwrap_or_default();
    Golden::new(here.join("tests/golden"), out).check(name).text("txt", &panel).hash(&picture).finish();
}

#[test]
fn pick_selects_and_the_panel_shows_the_node() {
    let mut app = App::new();
    let save = app.ui.select(".toolbar button").unwrap()[0];
    let b = app.ui.box_model(save).unwrap().border;
    let (x, y) = (b.x + b.width / 2.0, b.y + b.height / 2.0);

    // Ctrl+Shift+C: the inspector opens and picks
    app.send(key('C'));
    assert!(app.inspector.is_open() && app.inspector.is_picking() && app.inspector.ui().is_some());
    // the node under the pointer is marked in the app
    app.send(Input::PointerMove { x, y });
    let marked = app.ui.highlight().expect("a highlight").node;
    assert!(app.ui.context().tree().is_ancestor(save, marked) || marked == save, "{}", app.ui.describe(marked));
    assert!(app.ui.highlight().unwrap().box_model);
    check(&mut app, "inspector-pick-dark");

    // the click picks: the app does not get it
    app.click(x, y);
    assert!(!app.inspector.is_picking());
    assert_eq!(app.inspector.selected(), Some(marked));
    assert!(app.actions.is_empty(), "the pick went to the app: {:?}", app.actions.iter().map(|a| a.name.to_string()).collect::<Vec<_>>());
    // the tree is open down to the node, and its row is the selected one
    let ui = app.inspector.ui().unwrap();
    let selected = ui.find_by_class("sel");
    assert_eq!(selected.len(), 1);
    let tag = app.ui.describe(marked);
    assert!(tag.starts_with(ui.text_content(selected[0]).split(['#', '.', '"']).next().unwrap().trim()), "{tag}");
    // styles: rules with their files, the strongest first
    let places = app.texts("ins-place");
    assert!(places.iter().any(|p| p.contains(".css:")), "{places:?}");
    assert!(!app.texts("ins-selector").is_empty());
    check(&mut app, "inspector-styles-dark");
}

#[test]
fn a_value_edited_in_the_panel_changes_the_app_at_once() {
    let mut app = App::new();
    let button = app.ui.select(".toolbar button").unwrap()[0];
    app.inspector.open(&mut app.ui).unwrap();
    app.inspector.select(&app.ui, Some(button));
    app.turn();
    let before = app.ui.layout(button).unwrap().rect;

    // add a property to the node's own style: "width: 90"
    let add = app.part("ins-add", None);
    let (x, y) = app.panel_point(add);
    app.click(x, y);
    app.send(Input::Text("width: 90".into()));
    app.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 90.0);
    assert_eq!(app.ui.style_edits().len(), 1);

    // the value is a field: typing changes the app with every key
    let value = app.inspector.ui().unwrap().find_by_class("ins-value")[0];
    assert_eq!(app.inspector.ui().unwrap().get(value, "text").unwrap(), Value::from("90px"));
    let (x, y) = app.panel_point(value);
    app.click(x, y);
    app.send(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
    app.send(Input::Text("120".into()));
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);
    // text the property cannot take changes nothing and marks the field
    app.send(Input::Text("x".into()));
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);
    assert!(app.inspector.ui().unwrap().has_class(value, "bad"));
    app.send(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    assert!(!app.inspector.ui().unwrap().has_class(value, "bad"));

    // the checkbox switches the declaration off, and on again
    app.click_part("ins-check", None);
    assert_ne!(app.ui.layout(button).unwrap().rect.width, 120.0);
    app.click_part("ins-check", None);
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);

    // Changes: the edit is listed with a diff; Revert all takes it back
    app.click_part("ins-tab", Some("Changes"));
    let diff = app.texts("ins-diff").join("\n");
    assert!(diff.contains("+  width: 120"), "{diff}");
    check(&mut app, "inspector-changes-dark");
    app.click_part("ins-btn", Some("Revert all"));
    assert!(app.ui.style_edits().is_empty());
    assert_eq!(app.ui.layout(button).unwrap().rect, before);

    // the other tabs show their part of the node
    for (tab, class, text) in [("Computed", "ins-key", "width"), ("Layout", "ins-box-name", "margin"), ("Access", "ins-key", "role"), ("Props", "ins-key", "on-click")] {
        app.click_part("ins-tab", Some(tab));
        assert!(app.texts(class).iter().any(|t| t == text), "{tab}: {:?}", app.texts(class));
    }
    app.click_part("ins-tab", Some("Layout"));
    check(&mut app, "inspector-layout-dark");
    assert!(app.actions.is_empty());
    assert!(app.ui.take_warnings().is_empty());
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_inspector_docks_beside_the_properties_and_detaches() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    app.turn();
    let nodes = app.ui.context().tree().len();

    // Dock: the app makes a panel, the inspector fills it
    app.click_part("ins-dock", None);
    assert!(app.inspector.is_docked() && app.inspector.is_open() && app.inspector.ui().is_none());
    let panel = app.dock.find_panel(&app.ui, tool_panel::INSPECTOR.id).expect("the dock panel");
    let properties = app.dock.find_panel(&app.ui, "properties").unwrap();
    assert_eq!(app.dock.area_of(&app.ui, panel), app.dock.area_of(&app.ui, properties));
    assert!(app.ui.context().tree().len() > nodes);
    // its own nodes are not in the tree it shows
    assert!(app.texts("ins-tag").iter().all(|t| !t.contains("ins-")), "{:?}", app.texts("ins-class"));
    assert!(app.texts("ins-class").iter().all(|t| !t.contains("ins-")), "{:?}", app.texts("ins-class"));
    // docked, a row still selects (the app passes the action on)
    let rows = app.ui.find_by_class("ins-row");
    let (x, y) = app.panel_point(rows[1]);
    app.click(x, y);
    assert!(app.ui.has_class(rows[1], "sel") || app.ui.find_by_class("sel").len() == 1);

    // Detach: into its own window (the host makes the window); the panel goes
    app.click_part("ins-detach", None);
    assert!(!app.inspector.is_docked() && app.inspector.mode() == rf_app::rf_tool::Mode::Window && app.inspector.is_open());
    assert!(app.dock.find_panel(&app.ui, tool_panel::INSPECTOR.id).is_none());
    assert!(app.ui.find_by_class("ins-row").is_empty(), "the panel's nodes left the app");
    // Ctrl+Shift+I hides it
    app.send(key('I'));
    assert!(!app.inspector.is_open());
    assert!(app.ui.highlight().is_none());
}

/// In release mode the inspector is off: nothing is made, and its calls
/// in the app's loop are one branch each.
#[test]
fn in_release_mode_the_inspector_costs_a_branch() {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Release);
    let mut m = modeler::open(&mut ui, "dark", "en");
    m.frame(&mut ui, W, H);
    let mut inspector = Inspector::with_options(rf_app::rf_inspector::Options { enabled: false, ..rf_app::rf_inspector::Options::for_ui(&ui) });
    assert!(!inspector.is_enabled());
    let turns = 1_000_000u32;
    let t = std::time::Instant::now();
    let mut used = 0;
    for i in 0..turns {
        used += inspector.event(&mut ui, &Input::PointerMove { x: (i % 500) as f32, y: 40.0 }) as u32;
        used += inspector.frame(&mut ui) as u32;
    }
    let per_turn = t.elapsed().as_nanos() as f64 / turns as f64;
    println!("inspector off: {per_turn:.1} ns for an event and a frame");
    assert_eq!(used, 0);
    assert!(per_turn < 100.0, "{per_turn} ns");
    // its shortcut does nothing, and nothing was made
    assert!(!inspector.event(&mut ui, &key('C')) && !inspector.is_open() && inspector.ui().is_none());
    assert!(inspector.open(&mut ui).is_err());
    // no source positions were kept either
    assert!(ui.node_source(ui.context().root().unwrap()).is_none());
}

/// What the inspector costs while it is open (printed, with loose limits).
#[test]
fn an_open_inspector_refreshes_in_well_under_a_frame() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    let button = app.ui.select(".toolbar button").unwrap()[0];
    app.inspector.select(&app.ui, Some(button));
    app.turn();
    let nodes = app.ui.context().tree().len();
    // the whole tree through the protocol
    let t = std::time::Instant::now();
    let doc = app.inspector.agent.call(&mut app.ui, "DOM.getDocument", &rf_app::rf_inspect::Json::obj([("depth", (-1i64).into())])).unwrap();
    let whole_tree = t.elapsed();
    assert!(doc.to_string().len() > 10_000);
    // a refresh of the panel after the app changed (tree rows and the Styles tab)
    let rounds = 50;
    let t = std::time::Instant::now();
    for i in 0..rounds {
        app.ui.set(button, "label", format!("Select {i}")).unwrap();
        app.ui.set_time(app.ui.now() + 0.2);
        app.inspector.frame(&mut app.ui);
    }
    let refresh = t.elapsed() / rounds;
    // a turn with nothing new
    let t = std::time::Instant::now();
    for _ in 0..10_000 {
        app.inspector.frame(&mut app.ui);
    }
    let idle = t.elapsed() / 10_000;
    println!("inspector over the modeler ({nodes} nodes): DOM.getDocument of the whole tree {whole_tree:?}, a refresh {refresh:?}, an idle turn {idle:?}");
    assert!(refresh < std::time::Duration::from_millis(8) && idle < std::time::Duration::from_micros(200), "{refresh:?} {idle:?}");
}
