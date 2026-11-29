//! The data bindings in the inspector, headless: the Bindings part of the
//! Props tab, the Signals tab (tree, search, edits, undo, the readers
//! marked in the app) and its change log. The inspector is over the app
//! and is driven with the pointer and the keys like a user.

use renderfi::{Input, Key, Mode, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_inspector::Inspector;
use rf_testkit::TestApp;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 8; padding: 10; width: 100%; height: 100%">
  <text id="total" class={["sum", big && "big"]}>Total: {cart.total}</text>
  <input id="name" text={bind form.name}/>
  <button id="add" on-click={cart.qty = cart.qty + 1}><text>Add</text></button>
</box>"##;

const SIZE: (f32, f32) = (1000.0, 760.0);

struct Harness {
    app: TestApp,
    ins: Inspector,
}

impl Harness {
    /// The app with its signals, and an inspector that is not open yet.
    fn closed() -> Harness {
        let mut ui = TestApp::widgets_ui();
        ui.set_mode(Mode::Debug);
        let mut app = TestApp::with_widgets(ui, MARKUP, SIZE);
        app.ui.set_data("cart.price", 5);
        app.ui.set_data("cart.qty", 2);
        app.ui.set_data("big", false);
        app.ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
        app.ui.set_data("form.name", "Ada");
        app.frame();
        let ins = Inspector::new(&app.ui);
        Harness { app, ins }
    }

    fn new() -> Harness {
        let mut h = Harness::closed();
        h.ins.open(&mut h.app.ui).unwrap();
        h.turn();
        h
    }

    /// A turn of the app's loop: the app's frame, then the inspector's.
    fn turn(&mut self) {
        self.app.frame();
        for _ in 0..3 {
            self.ins.frame(&mut self.app.ui);
        }
    }

    /// Later: the panel reads the app again every 0.1 s.
    fn later(&mut self) {
        self.app.advance(0.3);
        self.turn();
    }

    fn own(&self) -> &Ui {
        self.ins.ui().expect("over the app")
    }

    fn texts(&self, class: &str) -> Vec<String> {
        let own = self.own();
        own.find_by_class(class).into_iter().map(|n| own.text_content(n).trim().to_string()).collect()
    }

    fn part(&self, class: &str, text: Option<&str>) -> NodeId {
        let own = self.own();
        own.find_by_class(class).into_iter().find(|&n| text.is_none_or(|t| own.text_content(n).trim() == t)).unwrap_or_else(|| panic!("no .{class} {text:?}: {:?}", self.texts(class)))
    }

    /// The node with `class` inside the signal row of `leaf` (or the row itself).
    fn in_row(&self, leaf: &str, class: &str) -> NodeId {
        let own = self.own();
        let row = own.find_by_class("ins-sig-row").into_iter().find(|&r| own.find_by_class("ins-sig-path").into_iter().any(|p| own.text_content(p).trim() == leaf && own.context().tree().is_ancestor(r, p))).unwrap_or_else(|| panic!("no row {leaf}: {:?}", self.texts("ins-sig-path")));
        if class.is_empty() {
            return row;
        }
        own.find_by_class(class).into_iter().find(|&n| own.context().tree().is_ancestor(row, n)).unwrap_or_else(|| panic!("no .{class} in the row {leaf}"))
    }

    fn send(&mut self, input: Input) {
        let used = self.ins.event(&mut self.app.ui, &input);
        assert!(used, "the inspector did not take {input:?}");
        self.turn();
    }

    fn click_node(&mut self, node: NodeId) {
        let r = self.own().screen_rect(node).expect("on screen");
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        self.send(Input::PointerMove { x, y });
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    fn click(&mut self, class: &str, text: Option<&str>) {
        let n = self.part(class, text);
        self.click_node(n);
    }

    /// Click a field, put `text` in place of what it holds, and press Enter.
    fn type_into(&mut self, field: NodeId, text: &str) {
        self.click_node(field);
        self.send(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
        self.send(Input::Text(text.into()));
        self.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    }

    /// With `RF_INSPECTOR_SHOTS=<folder>`: the panel and the app as PNG
    /// pictures to look at (they are not goldens, and not kept in git).
    fn shot(&mut self, name: &str) {
        let Some(dir) = rf_util::env::text("RF_INSPECTOR_SHOTS") else { return };
        let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
        let png = |s: renderfi::Surface| s.encode(renderfi::rf_image::ImageFormat::Png).expect("a PNG");
        std::fs::write(format!("{dir}/{name}-app.png"), png(self.app.ui.render(w, h, 1.0))).expect("written");
        if let Some(f) = self.ins.overlay() {
            std::fs::write(format!("{dir}/{name}-panel.png"), png(f.ui.render(w, h, 1.0))).expect("written");
        }
    }

    fn app_text(&self, id: &str) -> String {
        self.app.ui.text_content(self.app.ui.find(id).unwrap()).trim().to_string()
    }
}

#[test]
fn the_props_tab_shows_the_bindings_of_the_node() {
    let mut h = Harness::new();
    let total = h.app.ui.find("total").unwrap();
    h.ins.select(&h.app.ui, Some(total));
    h.turn();
    h.click("ins-tab", Some("Props"));
    assert_eq!(h.texts("ins-bind-prop"), ["class", "text"]);
    assert_eq!(h.texts("ins-expr"), [r#"{["sum", big && "big"]}"#, r#""Total: {cart.total}""#]);
    assert_eq!(h.texts("ins-bind-value"), [r#"= "sum""#, r#"= "Total: 10""#]);
    assert!(h.texts("ins-place").iter().any(|p| p == "line 2"), "{:?}", h.texts("ins-place"));
    assert_eq!(h.texts("ins-sig-link"), ["big", "cart.total"]);
    h.shot("props-bindings");

    // the two-way binding is marked; the handler names what it writes and its line
    h.ins.select(&h.app.ui, h.app.ui.find("name"));
    h.turn();
    assert_eq!(h.texts("ins-badge"), ["two-way"]);
    assert_eq!(h.texts("ins-expr"), ["{bind form.name}"]);
    h.ins.select(&h.app.ui, h.app.ui.find("add"));
    h.turn();
    assert!(h.texts("ins-head").iter().any(|t| t == "Handlers"), "{:?}", h.texts("ins-head"));
    assert_eq!(h.texts("ins-expr"), ["{cart.qty = cart.qty + 1}"]);
    assert!(h.texts("ins-bind").iter().any(|t| t.contains("writes") && t.contains("line 4")), "{:?}", h.texts("ins-bind"));
    h.shot("props-handler");

    // a signal it reads: the Signals tab shows it, selected, and its readers are marked in the app
    h.ins.select(&h.app.ui, Some(total));
    h.turn();
    h.click("ins-sig-link", Some("cart.total"));
    assert!(h.own().has_class(h.part("ins-tab", Some("Signals")), "on"));
    let row = h.in_row("total", "");
    assert!(h.own().has_class(row, "sel"));
    assert_eq!(h.app.ui.highlight_nodes(), [total]);
    assert!(h.texts("ins-reader-link").iter().any(|t| t.starts_with("<- text of text#total")), "{:?}", h.texts("ins-reader-link"));
    // a computed signal: what it reads and how often it ran
    let label = h.texts("ins-sig-note").join(" | ");
    assert!(label.contains("computed once, the last time at") || label.contains("computed 2 times, the last time at"), "{label}");
    assert!(h.texts("ins-sig-link").iter().any(|t| t == "cart.qty"));
    h.shot("signals-readers");
    // a click on a reader selects its node
    h.click("ins-reader-link", None);
    assert_eq!(h.ins.selected(), Some(total));
    // closed: the marks go
    h.ins.close(&mut h.app.ui);
    assert!(h.app.ui.highlight_nodes().is_empty());
    assert_eq!(h.ins.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_signals_tab_is_a_tree_with_a_search() {
    let mut h = Harness::new();
    h.click("ins-tab", Some("Signals"));
    // the groups of the paths, and the signals in them
    let names = h.texts("ins-sig-path");
    for n in ["big", "cart", "price", "qty", "total", "form", "name"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    assert!(h.texts("ins-place").iter().any(|t| t == "3 signals"), "{:?}", h.texts("ins-place"));
    assert_eq!(h.texts("ins-sig-text"), ["10"], "the computed value");
    // a group closes
    let arrow = h.in_row("cart", "ins-arrow");
    h.click_node(arrow);
    assert!(!h.texts("ins-sig-path").iter().any(|x| x == "qty"), "{:?}", h.texts("ins-sig-path"));
    h.click_node(h.in_row("cart", "ins-arrow"));
    assert!(h.texts("ins-sig-path").iter().any(|x| x == "qty"));
    // a search by path
    let search = h.part("ins-field", None);
    h.click_node(search);
    h.send(Input::Text("QTY".into()));
    h.later();
    assert_eq!(h.texts("ins-sig-path"), ["cart", "qty"]);
    assert_eq!(h.ins.take_warnings(), Vec::<String>::new());
}

#[test]
fn an_edit_in_the_signals_tab_goes_through_the_write_path() {
    let mut h = Harness::new();
    h.click("ins-tab", Some("Signals"));
    // a number: the computed signal and the text that reads it follow
    let qty = h.in_row("qty", "ins-value");
    h.type_into(qty, "4");
    assert_eq!(h.app.ui.data("cart.qty"), Some(&Value::Int(4)));
    h.turn();
    assert_eq!(h.app_text("total"), "Total: 20");
    h.later();
    assert_eq!(h.texts("ins-sig-text"), ["20"]);
    // what is not a number is not written, and the field says so
    let qty = h.in_row("qty", "ins-value");
    h.type_into(qty, "many");
    assert_eq!(h.app.ui.data("cart.qty"), Some(&Value::Int(4)));
    assert!(h.texts("ins-flash").iter().any(|t| t.contains("not a number")), "{:?}", h.texts("ins-flash"));
    // text stays text
    let name = h.in_row("name", "ins-value");
    h.type_into(name, "Grace");
    assert_eq!(h.app.ui.data("form.name"), Some(&Value::from("Grace")));
    // a boolean is a switch: the class of the reader follows
    h.shot("signals-edited");
    h.click_node(h.in_row("big", "ins-switch"));
    assert_eq!(h.app.ui.data("big"), Some(&Value::Bool(true)));
    h.turn();
    assert!(h.app.ui.has_class(h.app.ui.find("total").unwrap(), "big"));
    // a group as JSON: every field as one step
    h.click("ins-sig-name", Some("cart"));
    let json = {
        let own = h.own();
        let detail = h.part("ins-sig-detail", None);
        own.find_by_class("ins-field").into_iter().find(|&n| own.context().tree().is_ancestor(detail, n)).expect("the JSON field")
    };
    assert_eq!(h.own().get(json, "text").unwrap(), Value::from(r#"{"price":5,"qty":4}"#));
    h.type_into(json, r#"{"price": 2, "qty": 3}"#);
    h.turn();
    assert_eq!(h.app_text("total"), "Total: 6");

    // undo, one step at a time
    h.later();
    assert!(h.texts("ins-btn").iter().any(|t| t == "Undo (4)"), "{:?}", h.texts("ins-btn"));
    h.click("ins-btn", Some("Undo (4)"));
    h.turn();
    assert_eq!(h.app_text("total"), "Total: 20");
    h.later();
    h.click("ins-btn", Some("Undo (3)"));
    assert_eq!(h.app.ui.data("big"), Some(&Value::Bool(false)));
    assert_eq!(h.ins.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_change_log_records_while_the_inspector_is_open() {
    let mut h = Harness::closed();
    // closed: writes are not recorded, a write costs one branch more
    for i in 0..10 {
        h.app.ui.set_data("cart.qty", i);
        h.app.frame();
        h.ins.frame(&mut h.app.ui);
    }
    assert_eq!(h.app.ui.signal_stats().logged, 0);

    h.ins.open(&mut h.app.ui).unwrap();
    h.turn();
    h.click("ins-tab", Some("Signals"));
    h.click("ins-word", Some("Changes"));
    assert!(h.texts("ins-empty").iter().any(|t| t.starts_with("No writes yet")), "{:?}", h.texts("ins-empty"));
    // a click in the app runs the handler of markup
    h.app.click(rf_testkit::id("add"));
    h.app.ui.set_data("form.name", "Bo");
    h.later();
    let changes = h.texts("ins-write-change");
    assert_eq!(changes, [r#""Ada" -> "Bo""#, "9 -> 10"], "newest first");
    let sources = h.texts("ins-write-source");
    assert_eq!(sources[0], "code");
    assert_eq!(sources[1], "handler on-click {cart.qty = cart.qty + 1}  line 4");
    h.shot("signals-changes");
    // the source of a handler selects its node; the path shows the signal
    h.click("ins-write-source", Some("handler on-click {cart.qty = cart.qty + 1}  line 4"));
    assert_eq!(h.ins.selected(), h.app.ui.find("add"));
    // pause, clear
    h.click("ins-btn", Some("Pause"));
    h.app.ui.set_data("cart.qty", 50);
    h.later();
    assert_eq!(h.texts("ins-write-change").len(), 2);
    h.click("ins-btn", Some("Resume"));
    h.click("ins-btn", Some("Clear"));
    assert!(h.texts("ins-write").is_empty());
    // closed again: nothing more is recorded
    h.ins.close(&mut h.app.ui);
    let logged = h.app.ui.signal_stats().logged;
    h.app.ui.set_data("cart.qty", 60);
    assert_eq!(h.app.ui.signal_stats().logged, logged);
    assert!(!h.app.ui.signal_log_state().on);
}
