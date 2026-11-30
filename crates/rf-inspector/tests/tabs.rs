//! The Animations and Console tabs, headless: the inspector over an app,
//! driven with the pointer and the keys like a user. (The Signals tab and
//! the bindings: bindings.rs.)

use renderfi::{Input, Key, Mode, Modifiers, NodeId, PointerButton, Ui};
use rf_inspector::Inspector;
use rf_testkit::TestApp;

const MARKUP: &str = r##"<box id="root" style="flex-direction: column; gap: 8; padding: 10; width: 100%; height: 100%">
  <style>
    @keyframes spin { from { opacity: 1 } to { opacity: 0.4 } }
    .spinner { width: 40; height: 40; background-color: #3366ff; animation: spin 2s ease-in-out 0.5s infinite alternate }
  </style>
  <box id="spinner" class="spinner"/>
  <button id="go"><text>Go</text></button>
</box>"##;

const SIZE: (f32, f32) = (900.0, 700.0);

struct Harness {
    app: TestApp,
    ins: Inspector,
}

impl Harness {
    fn new() -> Harness {
        let mut ui = TestApp::widgets_ui();
        ui.set_mode(Mode::Debug);
        let app = TestApp::with_widgets(ui, MARKUP, SIZE);
        let mut ins = Inspector::new(&app.ui);
        let mut h = Harness { app, ins: Inspector::new(&Ui::new()) };
        ins.open(&mut h.app.ui).unwrap();
        h.ins = ins;
        h.turn();
        h
    }

    /// A turn of the app's loop: the app's frame, then the inspector's
    /// (a refresh waits for the inspector's refresh time: dirty forces it).
    fn turn(&mut self) {
        self.app.frame();
        for _ in 0..3 {
            self.ins.frame(&mut self.app.ui);
        }
    }

    fn own(&self) -> &Ui {
        self.ins.ui().expect("over the app")
    }

    /// The node of the panel with `class` (and `text` in it).
    fn part(&self, class: &str, text: Option<&str>) -> NodeId {
        let own = self.own();
        own.find_by_class(class).into_iter().find(|&n| text.is_none_or(|t| own.text_content(n).trim() == t)).unwrap_or_else(|| panic!("no .{class} {text:?}: {:?}", self.texts(class)))
    }

    fn texts(&self, class: &str) -> Vec<String> {
        let own = self.own();
        own.find_by_class(class).into_iter().map(|n| own.text_content(n).trim().to_string()).collect()
    }

    fn send(&mut self, input: Input) {
        let used = self.ins.event(&mut self.app.ui, &input);
        assert!(used, "the inspector did not take {input:?}");
        self.turn();
    }

    /// Click a point of the panel (`fx` across the node: 0 left, 1 right).
    fn click_at(&mut self, node: NodeId, fx: f32) {
        let r = self.own().screen_rect(node).expect("on screen");
        let (x, y) = (r.x + r.width * fx, r.y + r.height / 2.0);
        self.send(Input::PointerMove { x, y });
        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    fn click(&mut self, class: &str, text: Option<&str>) {
        let n = self.part(class, text);
        self.click_at(n, 0.5);
    }

    fn type_line(&mut self, text: &str) {
        let field = *self.own().find_by_class("ins-eval").first().expect("the console's line");
        let input = self.own().context().node(field).unwrap().children.iter().copied().find(|&c| self.own().has_class(c, "ins-field")).expect("its field");
        self.click_at(input, 0.5);
        self.send(Input::Text(text.into()));
        self.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    }
}

#[test]
fn the_animations_tab_lists_and_drives_the_clock() {
    let mut h = Harness::new();
    let spinner = h.app.ui.find("spinner").unwrap();
    h.click("ins-tab", Some("Animations"));
    // the animation with its timing and the rule it comes from
    assert!(h.texts("ins-prop").iter().any(|t| t == "spin"), "{:?}", h.texts("ins-prop"));
    let timing = h.texts("ins-anim-text").join(" ");
    assert!(timing.contains("2s ease-in-out, delay 500ms, infinite x alternate"), "{timing}");
    let src = h.texts("ins-anim-src").join(" ");
    assert!(src.contains(".spinner") && src.contains("@keyframes spin at line 3"), "{src}");
    assert_eq!(h.own().find_by_class("ins-curve").len(), 1);

    // slower, paused, moved, replayed: the app's clock follows
    h.click("ins-btn", Some("0.25x"));
    assert_eq!(h.app.ui.animation_clock().rate, 0.25);
    h.click("ins-btn", Some("Pause"));
    assert!(h.app.ui.animation_clock().paused);
    assert!(h.own().has_class(h.part("ins-btn", Some("Resume")), "on"));
    // a click on the scrubber moves the clock to that point (and keeps it stopped)
    let scrub = h.part("ins-scrub", None);
    h.click_at(scrub, 0.9);
    let after = h.app.ui.animation_clock();
    assert!(after.paused);
    let start = h.app.ui.animations()[0].start;
    assert!(after.time > start + 1.0, "near the end of the range: {} (start {start})", after.time);
    h.click("ins-btn", Some("Replay"));
    assert_eq!(h.app.ui.animations()[0].start, h.app.ui.animation_time());
    h.click("ins-btn", Some("Resume"));
    assert!(!h.app.ui.animation_clock().paused);
    h.click("ins-btn", Some("1x"));
    assert_eq!(h.app.ui.animation_clock().rate, 1.0);

    // the rule's link: the node is selected, and Styles shows the rule
    h.click("ins-anim-src", None);
    assert_eq!(h.ins.selected(), Some(spinner));
    assert!(h.texts("ins-selector").iter().any(|s| s.starts_with(".spinner")), "{:?}", h.texts("ins-selector"));
    assert_eq!(h.ins.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_console_shows_log_lines_and_runs_typed_lines() {
    let mut h = Harness::new();
    let go = h.app.ui.find("go").unwrap();
    renderfi::log_warn!("console-test", "theme.css:3:7: unknown property 'colr'");
    renderfi::log_info!("console-test", "the app started");
    h.click("ins-tab", Some("Console"));
    let texts = h.texts("ins-log-text");
    assert!(texts.iter().any(|t| t == "the app started"), "{texts:?}");
    assert!(h.texts("ins-place").iter().any(|p| p == "theme.css:3:7"), "{:?}", h.texts("ins-place"));
    // a line that comes while the tab is open shows at its next refresh
    renderfi::log_error!("console-test", "a callback failed");
    h.app.advance(0.2);
    h.turn();
    assert!(h.texts("ins-log-text").iter().any(|t| t == "a callback failed"));
    // the level filter: errors only
    h.click("ins-word", Some("Errors"));
    let shown = h.texts("ins-log-text");
    assert!(shown.iter().any(|t| t == "a callback failed") && !shown.iter().any(|t| t == "the app started"), "{shown:?}");
    h.click("ins-word", Some("All"));

    // a selector selects the first node it finds
    h.type_line("$('#go')");
    assert_eq!(h.ins.selected(), Some(go));
    assert!(h.texts("ins-log-text").iter().any(|t| t == "1 found, selected"), "{:?}", h.texts("ins-log-text"));
    assert!(h.texts("ins-log-node").iter().any(|t| t.contains("go")), "{:?}", h.texts("ins-log-node"));
    // a protocol call, with $0 for the selected node
    h.type_line("DOM.getBoxModel {\"nodeId\": $0}");
    assert!(h.texts("ins-log-text").iter().any(|t| t.contains("\"content\"")), "{:?}", h.texts("ins-log-text"));
    h.type_line("Animation.setPlaybackRate {\"playbackRate\": 0.5}");
    assert_eq!(h.app.ui.animation_clock().rate, 0.5);
    // what does not work says why
    h.type_line("alert(1)");
    assert!(h.texts("ins-log-text").iter().any(|t| t.contains("type help")));
    h.type_line("clear");
    assert!(h.texts("ins-log-text").is_empty(), "{:?}", h.texts("ins-log-text"));
    assert_eq!(h.ins.take_warnings(), Vec::<String>::new());
}

/// A node selected from code (or by a pick) deep in a long tree: the tree
/// opens down to it and scrolls its row into view, at once.
#[test]
fn the_tree_scrolls_to_a_selected_node_far_down() {
    let rows: String = (0..60).map(|i| format!("<box class=\"r\"><box class=\"in\"><text>row {i}</text></box></box>")).collect();
    let markup = format!("<box id=\"root\" style=\"flex-direction: column\">{rows}<box id=\"last\"><button id=\"deep\"><text>Deep</text></button></box>{rows}</box>");
    let mut ui = TestApp::widgets_ui();
    ui.set_mode(Mode::Debug);
    let app = TestApp::with_widgets(ui, &markup, SIZE);
    let mut ins = Inspector::new(&app.ui);
    let mut h = Harness { app, ins: Inspector::new(&Ui::new()) };
    ins.open(&mut h.app.ui).unwrap();
    h.ins = ins;
    h.turn();
    // every row open, so the tree is much longer than its box
    for i in 0..120 {
        let n = h.app.ui.select(".r .in").unwrap()[i];
        h.ins.select(&h.app.ui, Some(n));
    }
    let deep = h.app.ui.find("deep").unwrap();
    h.ins.select(&h.app.ui, Some(deep));
    h.turn();
    let own = h.own();
    let tree = own.screen_rect(*own.find_by_class("ins-tree").first().unwrap()).unwrap();
    let row = own.select(".ins-row.sel").unwrap();
    let row = own.screen_rect(*row.first().expect("the selected row")).unwrap();
    // in the tree's box, and not under its horizontal scroll bar
    assert!(row.y >= tree.y && row.y + row.height <= tree.y + tree.height - 12.0, "the row {row:?} is in the tree's box {tree:?}");
    // a row that shows already: a click on it does not scroll the tree
    let before = own.screen_rect(*own.select(".ins-row.sel").unwrap().first().unwrap()).unwrap();
    let up = own.select(".ins-row").unwrap().into_iter().filter_map(|n| own.screen_rect(n).map(|r| (n, r))).find(|(_, r)| r.y > tree.y + 10.0 && r.y + r.height < before.y).expect("a row above");
    h.click_at(up.0, 0.5);
    let own = h.own();
    let after = own.screen_rect(up.0).unwrap();
    assert_eq!(after.y, up.1.y, "the clicked row stays where it was");
}

/// A rule of a `<style>` in markup that was loaded without a file shows
/// `markup:line`, not the internal name of its sheet (`markup:<node id>`).
#[test]
fn a_rule_of_markup_without_a_file_shows_markup_and_its_line() {
    let mut h = Harness::new();
    let spinner = h.app.ui.find("spinner").unwrap();
    h.ins.select(&h.app.ui, Some(spinner));
    h.turn();
    h.click("ins-tab", Some("Styles"));
    let places = h.texts("ins-place");
    assert!(places.iter().any(|p| p == "markup:4"), "the rule .spinner is on line 4: {places:?}");
    assert!(places.iter().all(|p| !p.starts_with("markup:") || p[7..].parse::<u32>().is_ok()), "{places:?}");
}
