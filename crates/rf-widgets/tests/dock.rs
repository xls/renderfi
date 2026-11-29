//! Dock tests. Everything runs headless: build a dock, feed input events,
//! update, and look at layout rects, the tree dump and the saved layout.

use renderfi::{Input, NodeId, PointerButton, Rect, Ui, Value};
use rf_testkit::{TestApp, css};
use rf_widgets::dock::{Dock, Zone};

const W: f32 = 800.0;
const H: f32 = 600.0;

const CSS: &str = "
    dock-tabs { height: 20 }
    dock-tab { width: 60 }
    dock-max { width: 16 }
    .dock-ghost { width: 60; height: 20 }
    .dock-enter { transition: flex-grow 100ms linear, flex-basis 100ms linear }
";

/// Left: a 200 px area with the tabs A and B. Right: a flexible area with C.
const TWO_AREAS: &str = r#"
    <dock id="dock">
      <dock-split>
        <dock-area size="200"><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
        <dock-area><dock-panel id="c" title="C"><input id="field"/></dock-panel></dock-area>
      </dock-split>
    </dock>"#;

type Test = TestApp<Dock>;

/// Helpers on top of `TestApp` for the dock tests.
trait DockTest {
    fn open(markup: &str) -> Test;
    fn update(&mut self);
    /// Feed one event. Returns the names of the actions the dock did not take.
    fn input(&mut self, event: Input) -> Vec<String>;
    /// Press at `from`, move to `to` in two steps, release.
    fn drag2(&mut self, from: (f32, f32), to: (f32, f32));
    fn by_id(&self, id: &str) -> NodeId;
    fn rect_of(&self, node: NodeId) -> Rect;
    /// (x, y, width, height) of a node.
    fn xywh(&self, node: NodeId) -> (f32, f32, f32, f32);
    fn center_of(&self, node: NodeId) -> (f32, f32);
    /// The middle of the tab of panel `id`.
    fn tab(&self, id: &str) -> (f32, f32);
    fn area(&self, id: &str) -> NodeId;
    fn shown(&self, id: &str) -> bool;
    fn layout(&self) -> String;
}

impl DockTest for Test {
    fn open(markup: &str) -> Test {
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        ui.set_stylesheet("test", CSS).unwrap();
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        let node = ui.find("dock").unwrap_or(root);
        let dock = Dock::attach(&mut ui, node).unwrap();
        TestApp::new(ui, dock, (W, H))
    }

    fn update(&mut self) {
        self.frame();
    }

    fn input(&mut self, event: Input) -> Vec<String> {
        self.send(event).iter().map(|a| a.name.to_string()).collect()
    }

    fn drag2(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag_steps(from, to, 2);
    }

    fn by_id(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
    }

    fn rect_of(&self, node: NodeId) -> Rect {
        self.ui.layout(node).expect("laid out").rect
    }

    fn xywh(&self, node: NodeId) -> (f32, f32, f32, f32) {
        let r = self.rect_of(node);
        (r.x, r.y, r.width, r.height)
    }

    fn center_of(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect_of(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn tab(&self, id: &str) -> (f32, f32) {
        self.center_of(self.app.tab_of(&self.ui, self.by_id(id)).expect("panel has a tab"))
    }

    fn area(&self, id: &str) -> NodeId {
        self.app.area_of(&self.ui, self.by_id(id)).expect("panel is in an area")
    }

    fn shown(&self, id: &str) -> bool {
        self.rect_of(self.by_id(id)).width > 0.0
    }

    fn layout(&self) -> String {
        self.app.save(&self.ui)
    }
}

#[test]
fn attach_adds_tabs_and_handles() {
    let t = Test::open(TWO_AREAS);
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
    // area | 4 px handle | area
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, 200.0, H));
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
    assert_eq!((t.count(&css("dock-handle")), t.count(&css("dock-tabs")), t.count(&css("dock-tab"))), (1, 2, 3));
    // the first panel is shown below the tab strip, the other is hidden
    assert_eq!(t.xywh(t.by_id("a")), (0.0, 20.0, 200.0, H - 20.0));
    assert!(!t.shown("b"));
    let dump = t.ui.dump_tree();
    assert!(dump.contains("dock-tab .active"), "{dump}");
    assert!(!dump.contains("size="), "`size` became flex-basis:\n{dump}");
    // handlers, cursors and roles are type defaults, not set on each node
    assert!(!dump.contains("on-click") && !dump.contains("on-drag") && !dump.contains("cursor="), "{dump}");
}

#[test]
fn tabs_handles_and_buttons_have_roles() {
    let t = Test::open(TWO_AREAS);
    let dump = t.ui.dump_accessibility();
    for want in [
        "  tablist [0 0 200x20]\n    tab \"A\" [0 0 60x20] (click, drag)\n    tab \"B\" [60 0 60x20] (click, drag)\n    button \"Maximize\" [184 0 16x20] (click)\n",
        "  splitter [200 0 4x600] (drag)\n",
    ] {
        assert!(dump.contains(want), "missing {want:?} in\n{dump}");
    }
}

#[test]
fn loose_panels_become_one_area() {
    let t = Test::open(r#"<dock><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock>"#);
    assert_eq!(t.layout(), "[a,b]");
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, W, H));
}

#[test]
fn attach_rejects_wrong_trees() {
    let mut ui = Ui::with_threads(1);
    let plain = ui.add(None, "box", "").unwrap();
    assert!(Dock::attach(&mut ui, plain).is_err(), "types are not registered");
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    assert!(Dock::attach(&mut ui, plain).is_err(), "not a <dock>");
    for bad in ["<dock/>", "<dock><box/></dock>", "<dock><dock-split><dock-panel/></dock-split></dock>", "<dock><dock-area><box/></dock-area></dock>"] {
        let root = ui.load_markup(bad).unwrap();
        assert!(Dock::attach(&mut ui, root).is_err(), "{bad}");
    }
}

#[test]
fn clicking_a_tab_shows_its_panel() {
    let mut t = Test::open(TWO_AREAS);
    t.click(t.tab("b"));
    assert!(t.shown("b") && !t.shown("a"));
    assert_eq!(t.app.active_panel(&t.ui, t.area("a")), Some(t.by_id("b")));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    t.click(t.tab("a"));
    assert!(t.shown("a") && !t.shown("b"));
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn tab_titles_follow_the_language() {
    let mut t = Test::open(r#"<dock><dock-panel title="Outliner" title-key="panel.outliner"/></dock>"#);
    assert!(t.ui.dump_tree().contains("shown=\"Outliner\""));
    t.ui.set_language_text("de", "panel.outliner = Gliederung");
    t.update();
    assert!(t.ui.dump_tree().contains("shown=\"Gliederung\""));
}

/// Drag the tab of B onto each edge of the area of C.
#[test]
fn dropping_on_an_edge_splits_the_area() {
    // the right area is x 204..800, y 0..600; the new area takes half of it
    let cases = [
        ((230.0, 300.0), "row(200:[a] *0.5:[b] *0.5:[c])", (204.0, 0.0, 296.0, H)),
        ((780.0, 300.0), "row(200:[a] *0.5:[c] *0.5:[b])", (504.0, 0.0, 296.0, H)),
        ((500.0, 40.0), "row(200:[a] col([b] [c]))", (204.0, 0.0, 596.0, 298.0)),
        ((500.0, 580.0), "row(200:[a] col([c] [b]))", (204.0, 302.0, 596.0, 298.0)),
    ];
    for (to, layout, new_area) in cases {
        let mut t = Test::open(TWO_AREAS);
        let (b, field) = (t.by_id("b"), t.by_id("field"));
        t.drag2(t.tab("b"), to);
        assert_eq!(t.layout(), layout);
        assert_eq!(t.xywh(t.area("b")), new_area, "{layout}");
        // the panel node moved; it was not built again
        assert_eq!((t.by_id("b"), t.by_id("field")), (b, field));
        assert!(t.shown("b") && t.shown("a") && t.shown("c"));
    }
}

#[test]
fn dropping_in_the_middle_adds_a_tab() {
    let mut t = Test::open(TWO_AREAS);
    t.ui.set(t.by_id("field"), "text", "typed").unwrap();
    t.drag2(t.tab("b"), (500.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a] [c,b]@1)");
    assert!(t.shown("b") && !t.shown("c"));
    // dropping on a tab strip adds a tab too
    t.drag2(t.tab("b"), (150.0, 10.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.ui.get(t.by_id("field"), "text").unwrap(), Value::from("typed"), "content keeps its state");
}

#[test]
fn an_empty_area_is_removed_and_its_split_collapses() {
    let mut t = Test::open(TWO_AREAS);
    t.drag2(t.tab("c"), (100.0, 300.0));
    // one area is left, so the split is gone too
    assert_eq!(t.layout(), "[a,b,c]@2");
    assert_eq!((t.count(&css("dock-split")), t.count(&css("dock-handle")), t.count(&css("dock-area"))), (0, 0, 1));
    assert_eq!(t.xywh(t.area("c")), (0.0, 0.0, W, H));
    // and back out again, below
    t.drag2(t.tab("c"), (400.0, 590.0));
    assert_eq!(t.layout(), "col([a,b]@1 [c])");
}

#[test]
fn a_nested_split_collapses_into_its_parent() {
    let mut t = Test::open(TWO_AREAS);
    t.drag2(t.tab("b"), (500.0, 580.0));
    assert_eq!(t.layout(), "row(200:[a] col([c] [b]))");
    // move B back: the column split has one child left and is replaced by it
    t.drag2(t.tab("b"), (100.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.count(&css("dock-split")), 1);
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn removing_the_flexible_area_keeps_the_dock_filled() {
    let mut t = Test::open(
        r#"<dock><dock-split>
             <dock-area size="100"><dock-panel id="a" title="A"/></dock-area>
             <dock-area><dock-panel id="b" title="B"/></dock-area>
             <dock-area size="300"><dock-panel id="c" title="C"/></dock-area>
           </dock-split></dock>"#,
    );
    let (b, a) = (t.by_id("b"), t.area("a"));
    t.app.move_panel(&mut t.ui, b, a, Zone::Center).unwrap();
    t.update();
    // both areas left had a fixed size: the larger one now takes the free space
    assert_eq!(t.layout(), "row(100:[a,b]@1 [c])");
    assert_eq!(t.xywh(t.area("c")), (104.0, 0.0, 696.0, H));
}

#[test]
fn drops_that_change_nothing_or_miss_cancel() {
    let mut t = Test::open(
        r#"<box style="flex-direction: column">
             <box id="bar" style="height: 100"/>
             <dock id="dock" style="flex-grow: 1">
               <dock-area><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
             </dock>
           </box>"#,
    );
    let before = t.layout();
    t.drag2(t.tab("b"), (400.0, 50.0)); // outside of the dock
    assert_eq!(t.layout(), before);
    t.drag2(t.tab("b"), (400.0, 350.0)); // the middle of its own area
    assert_eq!(t.layout(), before);
    assert_eq!(t.count(&css("box.dock-ghost")) + t.count(&css("box.dock-drop")), 0);
    // a single panel cannot split its own area
    let mut t = Test::open(TWO_AREAS);
    t.drag2(t.tab("c"), (780.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn a_dragged_tab_shows_a_ghost_and_the_drop_place() {
    let mut t = Test::open(TWO_AREAS);
    t.mouse_down(t.tab("b"));
    t.input(Input::PointerMove { x: 300.0, y: 300.0 });
    let find = |t: &Test, class: &str| t.ui.find_by_class(class).first().copied();
    let (ghost, marker) = (find(&t, "dock-ghost").unwrap(), find(&t, "dock-drop").unwrap());
    // the ghost follows the pointer and never takes it
    assert_eq!(t.xywh(ghost), (312.0, 312.0, 60.0, 20.0));
    assert_eq!(t.ui.hit_test(320.0, 320.0), Some(t.by_id("c")));
    assert!(t.ui.dump_tree().contains("text=\"B\""));
    // near the left edge of the right area: the left half is marked
    t.input(Input::PointerMove { x: 230.0, y: 300.0 });
    assert_eq!(t.xywh(marker), (204.0, 0.0, 298.0, H));
    // the middle: the whole area
    t.input(Input::PointerMove { x: 500.0, y: 300.0 });
    assert_eq!(t.xywh(marker), (204.0, 0.0, 596.0, H));
    // its own area in the middle: no place
    t.input(Input::PointerMove { x: 100.0, y: 300.0 });
    assert_eq!(t.rect_of(marker).width, 0.0);
    // the handle belongs to no area
    t.input(Input::PointerMove { x: 202.0, y: 300.0 });
    assert_eq!(t.rect_of(marker).width, 0.0);
    t.mouse_up((202.0, 300.0));
    assert_eq!(find(&t, "dock-ghost"), None);
    assert_eq!(find(&t, "dock-drop"), None);
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn handles_resize_their_neighbours() {
    let mut t = Test::open(TWO_AREAS);
    // fixed | flexible: the fixed one follows the pointer
    t.drag2((202.0, 300.0), (252.0, 310.0));
    assert_eq!(t.layout(), "row(250:[a,b] [c])");
    assert_eq!(t.xywh(t.area("c")), (254.0, 0.0, 546.0, H));
    // never smaller than min_size
    t.drag2((252.0, 300.0), (5.0, 300.0));
    assert_eq!(t.rect_of(t.area("a")).width, 40.0);
    t.drag2((42.0, 300.0), (795.0, 300.0));
    assert_eq!(t.rect_of(t.area("c")).width, 40.0);
}

#[test]
fn flexible_neighbours_share_their_weight() {
    let mut t = Test::open(
        r#"<dock><dock-split axis="column">
             <dock-area><dock-panel id="a" title="A"/></dock-area>
             <dock-area><dock-panel id="b" title="B"/></dock-area>
             <dock-area size="96"><dock-panel id="c" title="C"/></dock-area>
           </dock-split></dock>"#,
    );
    // 600 = 248 + 4 + 248 + 4 + 96
    assert_eq!(t.xywh(t.area("b")), (0.0, 252.0, W, 248.0));
    t.drag2((400.0, 250.0), (400.0, 150.0));
    assert_eq!((t.rect_of(t.area("a")).height, t.rect_of(t.area("b")).height), (148.0, 348.0));
    // flexible | fixed: the fixed one changes, the flexible ones share the rest
    t.drag2((400.0, 502.0), (400.0, 402.0));
    assert_eq!(t.rect_of(t.area("c")).height, 196.0);
    assert_eq!(t.rect_of(t.area("a")).height + t.rect_of(t.area("b")).height, 396.0);
    // the sizes survive a round trip
    let saved = t.layout();
    let heights = ["a", "b", "c"].map(|id| t.rect_of(t.area(id)).height);
    t.app.restore(&mut t.ui, "[a,b,c]").unwrap();
    t.app.restore(&mut t.ui, &saved).unwrap();
    t.update();
    assert_eq!(t.layout(), saved);
    assert_eq!(["a", "b", "c"].map(|id| t.rect_of(t.area(id)).height), heights);
}

#[test]
fn save_and_restore_round_trip() {
    let mut t = Test::open(TWO_AREAS);
    let nodes = ["a", "b", "c", "field"].map(|id| t.by_id(id));
    let start = t.layout();
    let other = "col(row([c] 120:[b]) *3:[a])";
    t.app.restore(&mut t.ui, other).unwrap();
    t.update();
    assert_eq!(t.layout(), other);
    // 600 - 4 = 596 shared 1 : 3
    assert_eq!(t.xywh(t.area("b")), (680.0, 0.0, 120.0, 149.0));
    assert_eq!(t.xywh(t.area("a")), (0.0, 153.0, W, 447.0));
    assert_eq!(["a", "b", "c", "field"].map(|id| t.by_id(id)), nodes, "panels are moved, not rebuilt");
    // the new tree works like one from markup
    t.drag2(t.tab("b"), (300.0, 100.0));
    assert_eq!(t.layout(), "col([c,b]@1 *3:[a])");
    t.app.restore(&mut t.ui, &start).unwrap();
    t.update();
    assert_eq!(t.layout(), start);
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn restore_copes_with_unknown_and_missing_panels() {
    let mut t = Test::open(TWO_AREAS);
    // "gone" does not exist; its area and split are not built. "b" is not named: first area.
    t.app.restore(&mut t.ui, "row(col([gone] 100:[c]) [a] [gone])").unwrap();
    t.update();
    assert_eq!(t.layout(), "row([c,b] [a])");
    for bad in ["", "row(", "row([a] [b]", "[a", "x[a]", "12[a]", "*:[a]", "[a]@x", "[a] [b]", "0:[a]"] {
        assert!(t.app.restore(&mut t.ui, bad).is_err(), "{bad:?}");
        assert_eq!(t.layout(), "row([c,b] [a])", "a bad layout changes nothing");
    }
}

#[test]
fn maximize_hides_the_other_areas() {
    let mut t = Test::open(
        r#"<dock><dock-split>
             <dock-area size="200"><dock-panel id="a" title="A"/></dock-area>
             <dock-split axis="column">
               <dock-area><dock-panel id="b" title="B"/></dock-area>
               <dock-area><dock-panel id="c" title="C"/></dock-area>
             </dock-split>
           </dock-split></dock>"#,
    );
    let (b_area, normal) = (t.area("b"), t.xywh(t.area("b")));
    // the button is at the right end of the tab strip
    t.click((790.0, 10.0));
    assert_eq!(t.app.maximized(), Some(b_area));
    assert_eq!(t.xywh(b_area), (0.0, 0.0, W, H));
    assert!(!t.shown("a") && !t.shown("c"));
    assert_eq!(t.layout(), "row(200:[a] col([b] [c]))", "the tree is the same");
    t.click((790.0, 10.0));
    assert_eq!(t.app.maximized(), None);
    assert_eq!(t.xywh(b_area), normal);
    assert!(t.shown("a") && t.shown("c"));
    // from a key: the area under the pointer
    t.input(Input::PointerMove { x: 100.0, y: 300.0 });
    t.app.toggle_maximize_hovered(&mut t.ui).unwrap();
    t.update();
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, W, H));
    // moving a panel goes back to the normal layout first
    let (c, a_area) = (t.by_id("c"), t.area("a"));
    t.app.move_panel(&mut t.ui, c, a_area, Zone::Right).unwrap();
    t.update();
    assert_eq!(t.app.maximized(), None);
    assert_eq!(t.layout(), "row(100:[a] 100:[c] [b])");
    assert!(t.shown("a") && t.shown("b") && t.shown("c"));
}

#[test]
fn panels_can_be_added_and_removed_from_code() {
    let mut t = Test::open(TWO_AREAS);
    let new = t.ui.add(None, "dock-panel", "").unwrap();
    t.ui.set(new, "id", "new").unwrap();
    t.ui.set(new, "title", "New").unwrap();
    let c_area = t.area("c");
    t.app.move_panel(&mut t.ui, new, c_area, Zone::Bottom).unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[a,b] col([c] [new]))");
    assert_eq!(t.app.find_panel(&t.ui, "new"), Some(new));
    // removing the active first tab shows the next one
    let a = t.by_id("a");
    t.app.remove_panel(&mut t.ui, a).unwrap();
    t.app.remove_panel(&mut t.ui, new).unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[b] [c])");
    assert!(t.shown("b"));
    assert!(t.ui.context().node(a).is_some_and(|n| n.parent.is_none()), "removed panels stay alive");
    assert!(t.app.remove_panel(&mut t.ui, a).is_err());
}

#[test]
fn hide_tab_shows_no_strip_for_a_single_panel() {
    let mut t = Test::open(
        r#"<dock><dock-split>
             <dock-area size="50"><dock-panel id="tools" title="Tools" hide-tab/></dock-area>
             <dock-area><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
           </dock-split></dock>"#,
    );
    assert_eq!(t.xywh(t.by_id("tools")), (0.0, 0.0, 50.0, H));
    // a second panel brings the strip back
    t.drag2(t.tab("b"), (25.0, 300.0));
    assert_eq!(t.layout(), "row(50:[tools,b]@1 [a])");
    assert_eq!(t.rect_of(t.by_id("b")).y, 20.0);
    t.drag2(t.tab("b"), (400.0, 300.0));
    assert_eq!(t.rect_of(t.by_id("tools")).y, 0.0);
}

#[test]
fn new_areas_animate_in_with_the_dock_animate_class() {
    let mut t = Test::open(&TWO_AREAS.replace(r#"id="dock""#, r#"id="dock" class="dock-animate""#));
    t.drag2(t.tab("b"), (500.0, 580.0));
    // the layout text already has the final sizes
    assert_eq!(t.layout(), "row(200:[a] col([c] [b]))");
    assert!(t.ui.is_animating());
    assert!(t.rect_of(t.area("b")).height < 1.0, "starts with no height");
    t.ui.set_time(0.05);
    t.update();
    let half = t.rect_of(t.area("b")).height;
    assert!((half - 198.67).abs() < 1.0, "half way: a third of the space, got {half}");
    t.ui.set_time(0.2);
    t.update();
    assert_eq!(t.xywh(t.area("b")), (204.0, 302.0, 596.0, 298.0));
    t.update();
    assert!(!t.ui.is_animating());
    // a handle drag is not slowed down by the transition
    t.drag2((500.0, 300.0), (500.0, 200.0));
    assert_eq!(t.rect_of(t.area("b")).height, 398.0);
    assert!(!t.ui.is_animating());
    // same direction as the split: the target shrinks while the new area grows
    t.drag2(t.tab("b"), (230.0, 100.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    t.ui.set_time(0.25);
    t.update();
    assert_eq!(t.rect_of(t.area("b")).width + t.rect_of(t.area("c")).width, 592.0);
    assert!(t.rect_of(t.area("b")).width < 200.0);
    t.ui.set_time(0.4);
    t.update();
    assert_eq!((t.rect_of(t.area("b")).width, t.rect_of(t.area("c")).width), (296.0, 296.0));
}

#[test]
fn a_dock_only_takes_its_own_actions() {
    let mut t = Test::open(
        r#"<box>
             <dock id="dock" style="flex-grow: 1"><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock>
             <dock id="two" style="flex-grow: 1"><dock-panel id="c" title="C"/><dock-panel id="d" title="D"/>
               </dock>
             <box id="app" style="width: 100" on-click="app.click"/>
           </box>"#,
    );
    let second = t.by_id("two");
    let mut two = Dock::attach(&mut t.ui, second).unwrap();
    t.update();
    // the test harness only knows dock "one": the others' actions come back
    assert_eq!(t.input(Input::PointerMove { x: 750.0, y: 300.0 }), Vec::<String>::new());
    t.mouse_down((750.0, 300.0));
    assert_eq!(t.input(Input::PointerUp { x: 750.0, y: 300.0, button: PointerButton::Primary }), ["app.click"]);
    let d = t.tab("d");
    t.mouse_down(d);
    let actions = t.ui.input(Input::PointerUp { x: d.0, y: d.1, button: PointerButton::Primary });
    assert_eq!(actions.len(), 1);
    assert!(!t.app.handle(&mut t.ui, &actions[0]), "dock one ignores a tab of dock two");
    assert!(two.handle(&mut t.ui, &actions[0]));
    t.update();
    assert!(t.shown("d") && !t.shown("c"));
    // a tab cannot be dropped into another dock
    t.drag2(t.tab("b"), (500.0, 300.0));
    assert_eq!((t.layout(), two.save(&t.ui)), ("[a,b]".to_string(), "[c,d]@1".to_string()));
}

#[test]
fn areas_always_fill_their_split() {
    let mut t = Test::open(TWO_AREAS);
    t.drag2(t.tab("b"), (230.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    // B leaves again: C must not stay at half of the free space
    t.drag2(t.tab("b"), (100.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn a_split_inside_a_split_of_the_same_direction_merges() {
    let mut t = Test::open(TWO_AREAS);
    // B below C, then B left of C: the column is replaced by a row inside the row
    t.drag2(t.tab("b"), (500.0, 580.0));
    t.drag2(t.tab("b"), (230.0, 100.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    assert_eq!(t.count(&css("dock-split")), 1);
    assert_eq!((t.xywh(t.area("b")), t.xywh(t.area("c"))), ((204.0, 0.0, 296.0, H), (504.0, 0.0, 296.0, H)));
}

#[test]
fn attaching_again_adds_nothing() {
    let mut t = Test::open(TWO_AREAS);
    t.drag2(t.tab("b"), (500.0, 580.0));
    let before = t.ui.dump_tree();
    let root = t.app.root();
    let mut second = Dock::attach(&mut t.ui, root).unwrap();
    t.update();
    assert_eq!(t.ui.dump_tree(), before);
    // the new `Dock` works on the same tree
    let (b, a_area) = (t.by_id("b"), t.area("a"));
    second.move_panel(&mut t.ui, b, a_area, Zone::Center).unwrap();
    assert_eq!(second.save(&t.ui), "row(200:[a,b]@1 [c])");
}

#[test]
fn dragging_a_tab_or_a_splitter_does_not_select_text() {
    let mut t = Test::open(
        r#"
    <dock id="dock">
      <dock-split>
        <dock-area size="200"><dock-panel id="a" title="A"><text id="words" text="some words here" style="user-select: text"/></dock-panel><dock-panel id="b" title="B"/></dock-area>
        <dock-area><dock-panel id="c" title="C"/></dock-area>
      </dock-split>
    </dock>"#,
    );
    t.update();
    let words = t.by_id("words");
    let r = t.rect_of(words);
    // the panel's own text selects
    t.drag2((r.x + 1.0, r.y + r.height * 0.5), (r.x + r.width - 1.0, r.y + r.height * 0.5));
    assert_eq!(t.ui.selected_text().as_deref(), Some("some words here"));
    // a tab dragged over the text of a panel: a dock drag, no text selection
    t.drag2(t.tab("b"), (r.x + r.width * 0.5, r.y + r.height * 0.5));
    assert!(t.ui.text_selection().is_empty(), "{:?}", t.ui.selected_text());
    t.update();
    // the splitter between the areas
    t.drag2((202.0, 300.0), (150.0, 300.0));
    assert!(t.ui.text_selection().is_empty(), "{:?}", t.ui.selected_text());
}

#[test]
fn a_header_slot_sits_in_the_tab_strip_and_follows_its_panel() {
    let mut t = Test::open(
        r#"<dock id="dock"><dock-split>
          <dock-area size="300"><dock-panel id="a" title="A" header-slot="pick"><box id="pick" style="width: 50; height: 16"/><box id="body"/></dock-panel><dock-panel id="b" title="B"/></dock-area>
          <dock-area><dock-panel id="c" title="C"/></dock-area>
        </dock-split></dock>"#,
    );
    let strip_of = |t: &Test, id: &str| t.rect_of(rf_widgets::tree::children(&t.ui, t.area(id))[0]);
    // in the strip of its area: right of the tabs, left of the maximize button, no row of its own
    let strip = strip_of(&t, "a");
    let (pick, max) = (t.rect_of(t.by_id("pick")), t.rect_of(*rf_widgets::tree::children(&t.ui, t.area("a"))[0..1].iter().flat_map(|&s| rf_widgets::tree::children(&t.ui, s)).last().unwrap()));
    assert!(pick.y >= strip.y && pick.y + pick.height <= strip.y + strip.height, "{pick:?} in {strip:?}");
    assert!(pick.x >= strip.x + 120.0 && pick.x + pick.width <= max.x + 0.5, "{pick:?} before {max:?}");
    assert_eq!(t.xywh(t.by_id("body")).1, 20.0, "the panel's other content starts below the strip");
    // another tab is active: the slot is hidden with its panel
    let b = t.tab("b");
    t.click(b);
    assert!(t.ui.layout(t.by_id("pick")).is_none_or(|l| l.rect.width == 0.0));
    let a = t.tab("a");
    t.click(a);
    assert!(t.rect_of(t.by_id("pick")).width > 0.0);
    // the panel moves to the other area: the slot goes with it
    let (panel, target) = (t.by_id("a"), t.area("c"));
    t.app.move_panel(&mut t.ui, panel, target, Zone::Center).unwrap();
    t.update();
    let (strip_c, pick) = (strip_of(&t, "c"), t.rect_of(t.by_id("pick")));
    assert!(pick.x >= strip_c.x && pick.y >= strip_c.y && pick.y + pick.height <= strip_c.y + strip_c.height, "{pick:?} in {strip_c:?}");
}

#[test]
fn a_panel_floats_and_docks_again() {
    let mut t = Test::open(TWO_AREAS);
    let b = t.by_id("b");
    let float = t.app.float_panel(&mut t.ui, b, Rect::new(300.0, 200.0, 240.0, 160.0)).unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[a] [c]) float(300,200,240,160 [b])");
    assert_eq!(t.xywh(float), (300.0, 200.0, 240.0, 160.0));
    assert_eq!(t.app.float_of(&t.ui, b), Some(float));
    assert!(t.shown("b"));
    // the empty part of the floating strip moves the group
    t.drag2((520.0, 210.0), (420.0, 260.0));
    assert_eq!(t.app.float_rect(&t.ui, float), Rect::new(200.0, 250.0, 240.0, 160.0));
    // a group is kept inside the dock
    t.app.set_float_rect(&mut t.ui, float, Rect::new(700.0, -50.0, 240.0, 160.0)).unwrap();
    assert_eq!(t.app.float_rect(&t.ui, float), Rect::new(W - 240.0, 0.0, 240.0, 160.0));
    // its tab docks again like any other tab; the empty group goes away
    t.update();
    t.drag2(t.tab("b"), (400.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a] [c,b]@1)");
    assert!(t.app.floats(&t.ui).is_empty());
}

#[test]
fn a_tab_dropped_with_shift_floats() {
    let mut t = Test::open(TWO_AREAS);
    t.hold(renderfi::Modifiers { shift: true, ..Default::default() });
    t.drag2(t.tab("b"), (400.0, 300.0));
    t.hold(renderfi::Modifiers::default());
    t.update();
    let floats = t.app.floats(&t.ui);
    assert_eq!(floats.len(), 1);
    assert_eq!(t.app.float_of(&t.ui, t.by_id("b")), Some(floats[0]));
    // at the pointer, as large as the area it came from (at most 480 x 360),
    // and moved up to stay inside the dock
    assert_eq!(t.layout(), "row(200:[a] [c]) float(380,240,200,360 [b])");
}

#[test]
fn floating_groups_round_trip_through_the_layout_text() {
    let mut t = Test::open(TWO_AREAS);
    let nodes = ["a", "b", "c", "field"].map(|id| t.by_id(id));
    let text = "[c] float(40,60,320,240 col([a] [b])) float(400,100,200,150 [gone])";
    t.app.restore(&mut t.ui, text).unwrap();
    t.update();
    // the group with no panel is not built
    assert_eq!(t.layout(), "[c] float(40,60,320,240 col([a] [b]))");
    assert_eq!(["a", "b", "c", "field"].map(|id| t.by_id(id)), nodes, "panels are moved, not rebuilt");
    let float = t.app.floats(&t.ui)[0];
    assert_eq!(t.xywh(float), (40.0, 60.0, 320.0, 240.0));
    // 240 - 4 = 236: two tab groups of 118 inside the group
    assert_eq!(t.xywh(t.area("b")), (40.0, 182.0, 320.0, 118.0));
    // maximize leaves floating groups alone
    let area = t.area("a");
    t.app.toggle_maximize(&mut t.ui, area).unwrap();
    assert_eq!(t.app.maximized(), None);
    // back to the start: the floating group goes
    t.app.restore(&mut t.ui, "row(200:[a,b] [c])").unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
    assert!(t.app.floats(&t.ui).is_empty());
    for bad in ["[c] float(", "[c] float(1,2,3 [a])", "[c] float(1,2,3,4 [a]", "[c] floats(1,2,3,4 [a])", "[c] float(1,2,3,4)"] {
        assert!(t.app.restore(&mut t.ui, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn floating_groups_in_markup_are_adopted() {
    let mut t = Test::open(
        r#"<dock id="dock">
             <dock-area><dock-panel id="a" title="A"/></dock-area>
             <dock-float style="left: 10; top: 20; width: 200; height: 100">
               <dock-area><dock-panel id="f" title="F"/></dock-area>
             </dock-float>
           </dock>"#,
    );
    t.update();
    assert_eq!(t.layout(), "[a] float(10,20,200,100 [f])");
    assert!(t.shown("f"));
}
