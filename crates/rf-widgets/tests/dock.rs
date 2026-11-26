//! Dock tests. Everything runs headless: build a dock, feed input events,
//! update, and look at layout rects, the tree dump and the saved layout.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Rect, Ui, Value};
use rf_widgets::dock::{self, Dock, Zone};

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

struct Test {
    ui: Ui,
    dock: Dock,
}

impl Test {
    fn new(markup: &str) -> Test {
        let mut ui = Ui::with_threads(1);
        dock::register(&mut ui).unwrap();
        ui.set_stylesheet("test", CSS).unwrap();
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        let node = ui.find("dock").unwrap_or(root);
        let dock = Dock::attach(&mut ui, node).unwrap();
        let mut t = Test { ui, dock };
        t.update();
        t
    }

    fn update(&mut self) {
        self.ui.update(W, H);
        self.dock.frame(&mut self.ui);
        self.ui.update(W, H);
    }

    /// Feed one event. Returns the names of the actions the dock did not take.
    fn input(&mut self, event: Input) -> Vec<String> {
        let mut rest = Vec::new();
        for a in self.ui.input(event) {
            if !self.dock.handle(&mut self.ui, &a) {
                rest.push(a.name.to_string());
            }
        }
        self.update();
        rest
    }

    fn press(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerMove { x, y });
        self.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    }

    fn release(&mut self, (x, y): (f32, f32)) {
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    }

    fn click(&mut self, at: (f32, f32)) {
        self.press(at);
        self.release(at);
    }

    /// Press at `from`, move to `to` in two steps, release.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.press(from);
        self.input(Input::PointerMove { x: (from.0 + to.0) / 2.0, y: (from.1 + to.1) / 2.0 });
        self.input(Input::PointerMove { x: to.0, y: to.1 });
        self.release(to);
    }

    fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
    }

    fn rect(&self, node: NodeId) -> Rect {
        self.ui.layout(node).expect("laid out").rect
    }

    /// (x, y, width, height) of a node.
    fn xywh(&self, node: NodeId) -> (f32, f32, f32, f32) {
        let r = self.rect(node);
        (r.x, r.y, r.width, r.height)
    }

    fn center(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    /// The middle of the tab of panel `id`.
    fn tab(&self, id: &str) -> (f32, f32) {
        self.center(self.dock.tab_of(&self.ui, self.node(id)).expect("panel has a tab"))
    }

    fn area(&self, id: &str) -> NodeId {
        self.dock.area_of(&self.ui, self.node(id)).expect("panel is in an area")
    }

    fn shown(&self, id: &str) -> bool {
        self.rect(self.node(id)).width > 0.0
    }

    fn layout(&self) -> String {
        self.dock.save(&self.ui)
    }

    fn count(&self, what: &str) -> usize {
        self.ui.dump_tree().lines().filter(|l| l.trim_start().starts_with(what)).count()
    }
}

#[test]
fn attach_adds_tabs_and_handles() {
    let t = Test::new(TWO_AREAS);
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
    // area | 4 px handle | area
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, 200.0, H));
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
    assert_eq!((t.count("dock-handle"), t.count("dock-tabs"), t.count("dock-tab ")), (1, 2, 3));
    // the first panel is shown below the tab strip, the other is hidden
    assert_eq!(t.xywh(t.node("a")), (0.0, 20.0, 200.0, H - 20.0));
    assert!(!t.shown("b"));
    let dump = t.ui.dump_tree();
    assert!(dump.contains("dock-tab .active"), "{dump}");
    assert!(!dump.contains("size="), "`size` became flex-basis:\n{dump}");
    // handlers, cursors and roles are type defaults, not set on each node
    assert!(!dump.contains("on-click") && !dump.contains("on-drag") && !dump.contains("cursor="), "{dump}");
}

#[test]
fn tabs_handles_and_buttons_have_roles() {
    let t = Test::new(TWO_AREAS);
    let dump = t.ui.dump_accessibility();
    for want in [
        "  tablist \"A B\" [0 0 200x20]\n    tab \"A\" [0 0 60x20] (click, drag)\n    tab \"B\" [60 0 60x20] (click, drag)\n    button \"Maximize\" [184 0 16x20] (click)\n",
        "  splitter [200 0 4x600] (drag)\n",
    ] {
        assert!(dump.contains(want), "missing {want:?} in\n{dump}");
    }
}

#[test]
fn loose_panels_become_one_area() {
    let t = Test::new(r#"<dock><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock>"#);
    assert_eq!(t.layout(), "[a,b]");
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, W, H));
}

#[test]
fn attach_rejects_wrong_trees() {
    let mut ui = Ui::with_threads(1);
    let plain = ui.add(None, "box", "").unwrap();
    assert!(Dock::attach(&mut ui, plain).is_err(), "types are not registered");
    dock::register(&mut ui).unwrap();
    assert!(Dock::attach(&mut ui, plain).is_err(), "not a <dock>");
    for bad in ["<dock/>", "<dock><box/></dock>", "<dock><dock-split><dock-panel/></dock-split></dock>", "<dock><dock-area><box/></dock-area></dock>"] {
        let root = ui.load_markup(bad).unwrap();
        assert!(Dock::attach(&mut ui, root).is_err(), "{bad}");
    }
}

#[test]
fn clicking_a_tab_shows_its_panel() {
    let mut t = Test::new(TWO_AREAS);
    t.click(t.tab("b"));
    assert!(t.shown("b") && !t.shown("a"));
    assert_eq!(t.dock.active_panel(&t.ui, t.area("a")), Some(t.node("b")));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    t.click(t.tab("a"));
    assert!(t.shown("a") && !t.shown("b"));
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn tab_titles_follow_the_language() {
    let mut t = Test::new(r#"<dock><dock-panel title="Outliner" title-key="panel.outliner"/></dock>"#);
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
        let mut t = Test::new(TWO_AREAS);
        let (b, field) = (t.node("b"), t.node("field"));
        t.drag(t.tab("b"), to);
        assert_eq!(t.layout(), layout);
        assert_eq!(t.xywh(t.area("b")), new_area, "{layout}");
        // the panel node moved; it was not built again
        assert_eq!((t.node("b"), t.node("field")), (b, field));
        assert!(t.shown("b") && t.shown("a") && t.shown("c"));
    }
}

#[test]
fn dropping_in_the_middle_adds_a_tab() {
    let mut t = Test::new(TWO_AREAS);
    t.ui.set(t.node("field"), "text", "typed").unwrap();
    t.drag(t.tab("b"), (500.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a] [c,b]@1)");
    assert!(t.shown("b") && !t.shown("c"));
    // dropping on a tab strip adds a tab too
    t.drag(t.tab("b"), (150.0, 10.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.ui.get(t.node("field"), "text").unwrap(), Value::from("typed"), "content keeps its state");
}

#[test]
fn an_empty_area_is_removed_and_its_split_collapses() {
    let mut t = Test::new(TWO_AREAS);
    t.drag(t.tab("c"), (100.0, 300.0));
    // one area is left, so the split is gone too
    assert_eq!(t.layout(), "[a,b,c]@2");
    assert_eq!((t.count("dock-split"), t.count("dock-handle"), t.count("dock-area")), (0, 0, 1));
    assert_eq!(t.xywh(t.area("c")), (0.0, 0.0, W, H));
    // and back out again, below
    t.drag(t.tab("c"), (400.0, 590.0));
    assert_eq!(t.layout(), "col([a,b]@1 [c])");
}

#[test]
fn a_nested_split_collapses_into_its_parent() {
    let mut t = Test::new(TWO_AREAS);
    t.drag(t.tab("b"), (500.0, 580.0));
    assert_eq!(t.layout(), "row(200:[a] col([c] [b]))");
    // move B back: the column split has one child left and is replaced by it
    t.drag(t.tab("b"), (100.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.count("dock-split"), 1);
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn removing_the_flexible_area_keeps_the_dock_filled() {
    let mut t = Test::new(
        r#"<dock><dock-split>
             <dock-area size="100"><dock-panel id="a" title="A"/></dock-area>
             <dock-area><dock-panel id="b" title="B"/></dock-area>
             <dock-area size="300"><dock-panel id="c" title="C"/></dock-area>
           </dock-split></dock>"#,
    );
    let (b, a) = (t.node("b"), t.area("a"));
    t.dock.move_panel(&mut t.ui, b, a, Zone::Center).unwrap();
    t.update();
    // both areas left had a fixed size: the larger one now takes the free space
    assert_eq!(t.layout(), "row(100:[a,b]@1 [c])");
    assert_eq!(t.xywh(t.area("c")), (104.0, 0.0, 696.0, H));
}

#[test]
fn drops_that_change_nothing_or_miss_cancel() {
    let mut t = Test::new(
        r#"<box style="flex-direction: column">
             <box id="bar" style="height: 100"/>
             <dock id="dock" style="flex-grow: 1">
               <dock-area><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
             </dock>
           </box>"#,
    );
    let before = t.layout();
    t.drag(t.tab("b"), (400.0, 50.0)); // outside of the dock
    assert_eq!(t.layout(), before);
    t.drag(t.tab("b"), (400.0, 350.0)); // the middle of its own area
    assert_eq!(t.layout(), before);
    assert_eq!(t.count("box .dock-ghost") + t.count("box .dock-drop"), 0);
    // a single panel cannot split its own area
    let mut t = Test::new(TWO_AREAS);
    t.drag(t.tab("c"), (780.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn a_dragged_tab_shows_a_ghost_and_the_drop_place() {
    let mut t = Test::new(TWO_AREAS);
    t.press(t.tab("b"));
    t.input(Input::PointerMove { x: 300.0, y: 300.0 });
    let find = |t: &Test, class: &str| t.ui.find_by_class(class).first().copied();
    let (ghost, marker) = (find(&t, "dock-ghost").unwrap(), find(&t, "dock-drop").unwrap());
    // the ghost follows the pointer and never takes it
    assert_eq!(t.xywh(ghost), (312.0, 312.0, 60.0, 20.0));
    assert_eq!(t.ui.hit_test(320.0, 320.0), Some(t.node("c")));
    assert!(t.ui.dump_tree().contains("text=\"B\""));
    // near the left edge of the right area: the left half is marked
    t.input(Input::PointerMove { x: 230.0, y: 300.0 });
    assert_eq!(t.xywh(marker), (204.0, 0.0, 298.0, H));
    // the middle: the whole area
    t.input(Input::PointerMove { x: 500.0, y: 300.0 });
    assert_eq!(t.xywh(marker), (204.0, 0.0, 596.0, H));
    // its own area in the middle: no place
    t.input(Input::PointerMove { x: 100.0, y: 300.0 });
    assert_eq!(t.rect(marker).width, 0.0);
    // the handle belongs to no area
    t.input(Input::PointerMove { x: 202.0, y: 300.0 });
    assert_eq!(t.rect(marker).width, 0.0);
    t.release((202.0, 300.0));
    assert_eq!(find(&t, "dock-ghost"), None);
    assert_eq!(find(&t, "dock-drop"), None);
    assert_eq!(t.layout(), "row(200:[a,b] [c])");
}

#[test]
fn handles_resize_their_neighbours() {
    let mut t = Test::new(TWO_AREAS);
    // fixed | flexible: the fixed one follows the pointer
    t.drag((202.0, 300.0), (252.0, 310.0));
    assert_eq!(t.layout(), "row(250:[a,b] [c])");
    assert_eq!(t.xywh(t.area("c")), (254.0, 0.0, 546.0, H));
    // never smaller than min_size
    t.drag((252.0, 300.0), (5.0, 300.0));
    assert_eq!(t.rect(t.area("a")).width, 40.0);
    t.drag((42.0, 300.0), (795.0, 300.0));
    assert_eq!(t.rect(t.area("c")).width, 40.0);
}

#[test]
fn flexible_neighbours_share_their_weight() {
    let mut t = Test::new(
        r#"<dock><dock-split axis="column">
             <dock-area><dock-panel id="a" title="A"/></dock-area>
             <dock-area><dock-panel id="b" title="B"/></dock-area>
             <dock-area size="96"><dock-panel id="c" title="C"/></dock-area>
           </dock-split></dock>"#,
    );
    // 600 = 248 + 4 + 248 + 4 + 96
    assert_eq!(t.xywh(t.area("b")), (0.0, 252.0, W, 248.0));
    t.drag((400.0, 250.0), (400.0, 150.0));
    assert_eq!((t.rect(t.area("a")).height, t.rect(t.area("b")).height), (148.0, 348.0));
    // flexible | fixed: the fixed one changes, the flexible ones share the rest
    t.drag((400.0, 502.0), (400.0, 402.0));
    assert_eq!(t.rect(t.area("c")).height, 196.0);
    assert_eq!(t.rect(t.area("a")).height + t.rect(t.area("b")).height, 396.0);
    // the sizes survive a round trip
    let saved = t.layout();
    let heights = ["a", "b", "c"].map(|id| t.rect(t.area(id)).height);
    t.dock.restore(&mut t.ui, "[a,b,c]").unwrap();
    t.dock.restore(&mut t.ui, &saved).unwrap();
    t.update();
    assert_eq!(t.layout(), saved);
    assert_eq!(["a", "b", "c"].map(|id| t.rect(t.area(id)).height), heights);
}

#[test]
fn save_and_restore_round_trip() {
    let mut t = Test::new(TWO_AREAS);
    let nodes = ["a", "b", "c", "field"].map(|id| t.node(id));
    let start = t.layout();
    let other = "col(row([c] 120:[b]) *3:[a])";
    t.dock.restore(&mut t.ui, other).unwrap();
    t.update();
    assert_eq!(t.layout(), other);
    // 600 - 4 = 596 shared 1 : 3
    assert_eq!(t.xywh(t.area("b")), (680.0, 0.0, 120.0, 149.0));
    assert_eq!(t.xywh(t.area("a")), (0.0, 153.0, W, 447.0));
    assert_eq!(["a", "b", "c", "field"].map(|id| t.node(id)), nodes, "panels are moved, not rebuilt");
    // the new tree works like one from markup
    t.drag(t.tab("b"), (300.0, 100.0));
    assert_eq!(t.layout(), "col([c,b]@1 *3:[a])");
    t.dock.restore(&mut t.ui, &start).unwrap();
    t.update();
    assert_eq!(t.layout(), start);
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn restore_copes_with_unknown_and_missing_panels() {
    let mut t = Test::new(TWO_AREAS);
    // "gone" does not exist; its area and split are not built. "b" is not named: first area.
    t.dock.restore(&mut t.ui, "row(col([gone] 100:[c]) [a] [gone])").unwrap();
    t.update();
    assert_eq!(t.layout(), "row([c,b] [a])");
    for bad in ["", "row(", "row([a] [b]", "[a", "x[a]", "12[a]", "*:[a]", "[a]@x", "[a] [b]", "0:[a]"] {
        assert!(t.dock.restore(&mut t.ui, bad).is_err(), "{bad:?}");
        assert_eq!(t.layout(), "row([c,b] [a])", "a bad layout changes nothing");
    }
}

#[test]
fn maximize_hides_the_other_areas() {
    let mut t = Test::new(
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
    assert_eq!(t.dock.maximized(), Some(b_area));
    assert_eq!(t.xywh(b_area), (0.0, 0.0, W, H));
    assert!(!t.shown("a") && !t.shown("c"));
    assert_eq!(t.layout(), "row(200:[a] col([b] [c]))", "the tree is the same");
    t.click((790.0, 10.0));
    assert_eq!(t.dock.maximized(), None);
    assert_eq!(t.xywh(b_area), normal);
    assert!(t.shown("a") && t.shown("c"));
    // from a key: the area under the pointer
    t.input(Input::PointerMove { x: 100.0, y: 300.0 });
    t.dock.toggle_maximize_hovered(&mut t.ui).unwrap();
    t.update();
    assert_eq!(t.xywh(t.area("a")), (0.0, 0.0, W, H));
    // moving a panel goes back to the normal layout first
    let (c, a_area) = (t.node("c"), t.area("a"));
    t.dock.move_panel(&mut t.ui, c, a_area, Zone::Right).unwrap();
    t.update();
    assert_eq!(t.dock.maximized(), None);
    assert_eq!(t.layout(), "row(100:[a] 100:[c] [b])");
    assert!(t.shown("a") && t.shown("b") && t.shown("c"));
}

#[test]
fn panels_can_be_added_and_removed_from_code() {
    let mut t = Test::new(TWO_AREAS);
    let new = t.ui.add(None, "dock-panel", "").unwrap();
    t.ui.set(new, "id", "new").unwrap();
    t.ui.set(new, "title", "New").unwrap();
    let c_area = t.area("c");
    t.dock.move_panel(&mut t.ui, new, c_area, Zone::Bottom).unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[a,b] col([c] [new]))");
    assert_eq!(t.dock.find_panel(&t.ui, "new"), Some(new));
    // removing the active first tab shows the next one
    let a = t.node("a");
    t.dock.remove_panel(&mut t.ui, a).unwrap();
    t.dock.remove_panel(&mut t.ui, new).unwrap();
    t.update();
    assert_eq!(t.layout(), "row(200:[b] [c])");
    assert!(t.shown("b"));
    assert!(t.ui.context().node(a).is_some_and(|n| n.parent.is_none()), "removed panels stay alive");
    assert!(t.dock.remove_panel(&mut t.ui, a).is_err());
}

#[test]
fn hide_tab_shows_no_strip_for_a_single_panel() {
    let mut t = Test::new(
        r#"<dock><dock-split>
             <dock-area size="50"><dock-panel id="tools" title="Tools" hide-tab/></dock-area>
             <dock-area><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
           </dock-split></dock>"#,
    );
    assert_eq!(t.xywh(t.node("tools")), (0.0, 0.0, 50.0, H));
    // a second panel brings the strip back
    t.drag(t.tab("b"), (25.0, 300.0));
    assert_eq!(t.layout(), "row(50:[tools,b]@1 [a])");
    assert_eq!(t.rect(t.node("b")).y, 20.0);
    t.drag(t.tab("b"), (400.0, 300.0));
    assert_eq!(t.rect(t.node("tools")).y, 0.0);
}

#[test]
fn new_areas_animate_in_with_the_dock_animate_class() {
    let mut t = Test::new(&TWO_AREAS.replace(r#"id="dock""#, r#"id="dock" class="dock-animate""#));
    t.drag(t.tab("b"), (500.0, 580.0));
    // the layout text already has the final sizes
    assert_eq!(t.layout(), "row(200:[a] col([c] [b]))");
    assert!(t.ui.is_animating());
    assert!(t.rect(t.area("b")).height < 1.0, "starts with no height");
    t.ui.set_time(0.05);
    t.update();
    let half = t.rect(t.area("b")).height;
    assert!((half - 198.67).abs() < 1.0, "half way: a third of the space, got {half}");
    t.ui.set_time(0.2);
    t.update();
    assert_eq!(t.xywh(t.area("b")), (204.0, 302.0, 596.0, 298.0));
    t.update();
    assert!(!t.ui.is_animating());
    // a handle drag is not slowed down by the transition
    t.drag((500.0, 300.0), (500.0, 200.0));
    assert_eq!(t.rect(t.area("b")).height, 398.0);
    assert!(!t.ui.is_animating());
    // same direction as the split: the target shrinks while the new area grows
    t.drag(t.tab("b"), (230.0, 100.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    t.ui.set_time(0.25);
    t.update();
    assert_eq!(t.rect(t.area("b")).width + t.rect(t.area("c")).width, 592.0);
    assert!(t.rect(t.area("b")).width < 200.0);
    t.ui.set_time(0.4);
    t.update();
    assert_eq!((t.rect(t.area("b")).width, t.rect(t.area("c")).width), (296.0, 296.0));
}

#[test]
fn a_dock_only_takes_its_own_actions() {
    let mut t = Test::new(
        r#"<box>
             <dock id="dock" style="flex-grow: 1"><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock>
             <dock id="two" style="flex-grow: 1"><dock-panel id="c" title="C"/><dock-panel id="d" title="D"/>
               </dock>
             <box id="app" style="width: 100" on-click="app.click"/>
           </box>"#,
    );
    let second = t.node("two");
    let mut two = Dock::attach(&mut t.ui, second).unwrap();
    t.update();
    // the test harness only knows dock "one": the others' actions come back
    assert_eq!(t.input(Input::PointerMove { x: 750.0, y: 300.0 }), Vec::<String>::new());
    t.press((750.0, 300.0));
    assert_eq!(t.input(Input::PointerUp { x: 750.0, y: 300.0, button: PointerButton::Primary }), ["app.click"]);
    let d = t.tab("d");
    t.press(d);
    let actions = t.ui.input(Input::PointerUp { x: d.0, y: d.1, button: PointerButton::Primary });
    assert_eq!(actions.len(), 1);
    assert!(!t.dock.handle(&mut t.ui, &actions[0]), "dock one ignores a tab of dock two");
    assert!(two.handle(&mut t.ui, &actions[0]));
    t.update();
    assert!(t.shown("d") && !t.shown("c"));
    // a tab cannot be dropped into another dock
    t.drag(t.tab("b"), (500.0, 300.0));
    assert_eq!((t.layout(), two.save(&t.ui)), ("[a,b]".to_string(), "[c,d]@1".to_string()));
}

#[test]
fn areas_always_fill_their_split() {
    let mut t = Test::new(TWO_AREAS);
    t.drag(t.tab("b"), (230.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    // B leaves again: C must not stay at half of the free space
    t.drag(t.tab("b"), (100.0, 300.0));
    assert_eq!(t.layout(), "row(200:[a,b]@1 [c])");
    assert_eq!(t.xywh(t.area("c")), (204.0, 0.0, 596.0, H));
}

#[test]
fn a_split_inside_a_split_of_the_same_direction_merges() {
    let mut t = Test::new(TWO_AREAS);
    // B below C, then B left of C: the column is replaced by a row inside the row
    t.drag(t.tab("b"), (500.0, 580.0));
    t.drag(t.tab("b"), (230.0, 100.0));
    assert_eq!(t.layout(), "row(200:[a] *0.5:[b] *0.5:[c])");
    assert_eq!(t.count("dock-split"), 1);
    assert_eq!((t.xywh(t.area("b")), t.xywh(t.area("c"))), ((204.0, 0.0, 296.0, H), (504.0, 0.0, 296.0, H)));
}

#[test]
fn attaching_again_adds_nothing() {
    let mut t = Test::new(TWO_AREAS);
    t.drag(t.tab("b"), (500.0, 580.0));
    let before = t.ui.dump_tree();
    let root = t.dock.root();
    let mut second = Dock::attach(&mut t.ui, root).unwrap();
    t.update();
    assert_eq!(t.ui.dump_tree(), before);
    // the new `Dock` works on the same tree
    let (b, a_area) = (t.node("b"), t.area("a"));
    second.move_panel(&mut t.ui, b, a_area, Zone::Center).unwrap();
    assert_eq!(second.save(&t.ui), "row(200:[a,b]@1 [c])");
}
