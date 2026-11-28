//! Bug hunt: the dock. Single tests for the edges (the last panel, layout
//! text that is malformed) and a fixed-seed fuzzer: random panel moves,
//! removes, tab clicks and drags, handle drags, maximize, save and restore.
//! It checks: no panic, every panel is in the dock once, the splits and
//! areas are well formed, and a saved layout restores to itself.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui};
use rf_testkit::TestApp;
use rf_util::Rng;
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

const FIVE: &str = r#"
    <dock id="dock">
      <dock-split>
        <dock-area size="200"><dock-panel id="a" title="A"/><dock-panel id="b" title="B"/></dock-area>
        <dock-split axis="column">
          <dock-area><dock-panel id="c" title="C"><input id="field"/></dock-panel></dock-area>
          <dock-area size="150"><dock-panel id="d" title="D"/><dock-panel id="e" title="E"/></dock-area>
        </dock-split>
      </dock-split>
    </dock>"#;

const IDS: [&str; 5] = ["a", "b", "c", "d", "e"];

type Test = TestApp<Dock>;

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

fn type_name(ui: &Ui, node: NodeId) -> String {
    let ctx = ui.context();
    ctx.node(node).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default()
}

fn kids(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default()
}

/// The layout text without the sizes.
fn shape(layout: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for ch in layout.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == '*' {
            run.push(ch);
        } else if ch == ':' {
            run.clear();
        } else {
            out.push_str(&run);
            run.clear();
            out.push(ch);
        }
    }
    out + &run
}

/// The dock is well formed. `present`: the panels that must be in it.
fn check(t: &Test, present: &[NodeId], log: &[String]) {
    let fail = |what: String| -> ! { panic!("{what}\nlayout: {}\nthe last steps:\n  {}", t.app.save(&t.ui), log.join("\n  ")) };
    let ui = &t.ui;
    let root_kids = kids(ui, t.app.root());
    // (a drag ghost may be a second child of the dock while a tab is dragged)
    if root_kids.is_empty() {
        fail("the dock has no child".into());
    }
    let mut seen: Vec<NodeId> = Vec::new();
    let mut stack = vec![(root_kids[0], true)];
    while let Some((node, top)) = stack.pop() {
        match type_name(ui, node).as_str() {
            "dock-split" => {
                let k = kids(ui, node);
                if k.len() < 3 || k.len().is_multiple_of(2) {
                    fail(format!("a split has {} children", k.len()));
                }
                for (i, &c) in k.iter().enumerate() {
                    let ty = type_name(ui, c);
                    if i % 2 == 1 {
                        if ty != "dock-handle" {
                            fail(format!("child {i} of a split is a {ty}, not a handle"));
                        }
                    } else {
                        stack.push((c, false));
                    }
                }
            }
            "dock-area" => {
                let k = kids(ui, node);
                if k.first().map(|&s| type_name(ui, s)).as_deref() != Some("dock-tabs") {
                    fail("an area has no tab strip first".into());
                }
                let panels = t.app.panels(ui, node);
                if panels.is_empty() && !top {
                    fail("an empty area that is not the only one".into());
                }
                for &p in panels {
                    if type_name(ui, p) != "dock-panel" {
                        fail(format!("an area holds a {}", type_name(ui, p)));
                    }
                    if seen.contains(&p) {
                        fail("a panel is in the dock twice".into());
                    }
                    seen.push(p);
                }
                if !panels.is_empty() {
                    let active = t.app.active_panel(ui, node);
                    if active.is_none() {
                        fail("an area with panels has no active panel".into());
                    }
                    // as many tabs as panels
                    let tabs = kids(ui, k[0]).iter().filter(|&&c| type_name(ui, c) == "dock-tab").count();
                    if tabs != panels.len() {
                        fail(format!("{tabs} tabs for {} panels", panels.len()));
                    }
                    for &p in panels {
                        if t.app.tab_of(ui, p).is_none() {
                            fail("a panel has no tab".into());
                        }
                    }
                }
            }
            other => fail(format!("a {other} in the dock")),
        }
    }
    for &p in present {
        if !seen.contains(&p) {
            fail(format!("the panel {:?} is gone from the dock", t.app.panel_key(ui, p)));
        }
    }
    if seen.len() != present.len() {
        fail(format!("{} panels in the dock, {} expected", seen.len(), present.len()));
    }
}

/// BUG: `remove_item` takes the handle next to the area with
/// `kids[if i == 0 { 1 } else { i - 1 }]`. A `dock-split` with one child
/// (markup may have it: a split whose other areas come later, or a layout
/// file written by hand) has no handle: index 1 is out of bounds when the
/// last panel of that area leaves (`remove_panel`, a tab dragged away).
#[test]
#[ignore = "bug: removing the last panel of an area in a one-child dock-split panics (index out of bounds)"]
fn remove_last_panel_in_a_one_child_split() {
    let mut t = open(r#"<dock id="dock"><dock-split><dock-area><dock-panel id="a" title="A"/></dock-area></dock-split></dock>"#);
    let a = t.ui.find("a").unwrap();
    t.app.remove_panel(&mut t.ui, a).unwrap();
    t.frame();
}

/// The same split, nested: a tab moved out of it to another area.
#[test]
#[ignore = "bug: moving the last panel out of a one-child dock-split panics (index out of bounds)"]
fn move_last_panel_out_of_a_one_child_split() {
    let mut t = open(
        r#"<dock id="dock"><dock-split>
             <dock-area><dock-panel id="a" title="A"/></dock-area>
             <dock-split axis="column"><dock-area><dock-panel id="b" title="B"/></dock-area></dock-split>
           </dock-split></dock>"#,
    );
    let (a, b) = (t.ui.find("a").unwrap(), t.ui.find("b").unwrap());
    let area_a = t.app.area_of(&t.ui, a).unwrap();
    t.app.move_panel(&mut t.ui, b, area_a, Zone::Center).unwrap();
    t.frame();
    check(&t, &[a, b], &[]);
}

/// Probe: the last panels of a dock can all leave and come back.
#[test]
fn remove_every_panel_and_add_them_again() {
    let mut t = open(FIVE);
    let panels: Vec<NodeId> = IDS.iter().map(|id| t.ui.find(id).unwrap()).collect();
    for &p in &panels {
        t.app.remove_panel(&mut t.ui, p).unwrap();
        t.frame();
    }
    check(&t, &[], &[]);
    assert_eq!(t.app.save(&t.ui), "[]");
    assert!(t.app.remove_panel(&mut t.ui, panels[0]).is_err());
    t.app.restore(&mut t.ui, "row([a] [b])").unwrap();
    let area = t.app.areas(&t.ui)[0];
    for (i, &p) in panels.iter().enumerate() {
        let zone = [Zone::Center, Zone::Left, Zone::Right, Zone::Top, Zone::Bottom][i % 5];
        let target = *t.app.areas(&t.ui).last().unwrap_or(&area);
        t.app.move_panel(&mut t.ui, p, target, zone).unwrap();
        t.frame();
    }
    check(&t, &panels, &[]);
}

/// Probe: layout text that is malformed, or names panels that do not
/// exist, gives an error or a layout with every panel. No panic.
#[test]
fn restore_takes_any_text() {
    let texts = [
        "", " ", "[", "]", "[]", "[,]", "[a", "a]", "row(", "row()", "col()", "row(row())", "row([a]", "row([a]))", "row [a]", "row([a] [a] [a])", "col([a] [b] [a,b,c,d,e])", "[a]@99",
        "[a]@", "[a]@-1", "[a]@99999999999999999999999999", "@1", ":", "*:[a]", "*0:[a]", "0:[a]", "-5:[a]", "1e9:[a]", ".:[a]", "..:[a]", "*.:[a]", "**2:[a]", "1.2.3:[a]",
        "999999999999999999999999999999999999999999999999999999:[a]", "0.0000000000000000000000000000000000000000000000001:[a]", "*0.0000000000000000000000000000000000000000000000001:row([a] [b])",
"row(*0.001:[a] *0.001:[b])", "row(99999:[a] 99999:[b] 99999:[c,d,e])", "[zzz]", "row([zzz] [yyy])", "row([zzz] [a])", "[a]]", "row([a])x",
        "[\u{e9}]", "row(\u{0}[a])", "[a\u{0}b]", "row(col(row(col(row(col([a] [b]) [c]) [d]) [e]) [a]) [b])", "row([a,b,c,d,e]@4 [a]@3)", "[a,b,c,d,e]@5", "ROW([a])", "row([a]\n[b]\t[c])",
        "row(col([a]) col([b]) col(col(col([c]))))", "[a,b];[c]", "row([a] 100:)", "row([a] 100)", "100", "row", "col", "[[a]]", "row([a] [b]]", "\u{1F600}",
    ];
    let mut t = open(FIVE);
    let panels: Vec<NodeId> = IDS.iter().map(|id| t.ui.find(id).unwrap()).collect();
    for text in texts {
        let before = t.app.save(&t.ui);
        let r = t.app.restore(&mut t.ui, text);
        t.frame();
        check(&t, &panels, &[format!("restore {text:?} -> {r:?}")]);
        if r.is_err() {
            assert_eq!(t.app.save(&t.ui), before, "an error must change nothing ({text:?})");
        }
        // what it saves now restores to itself
        let saved = t.app.save(&t.ui);
        t.app.restore(&mut t.ui, &saved).unwrap_or_else(|e| panic!("the dock cannot read its own layout {saved:?}: {e}"));
        t.frame();
        assert_eq!(shape(&t.app.save(&t.ui)), shape(&saved), "after {text:?}");
        check(&t, &panels, &[format!("restore {text:?}, save, restore")]);
    }
}

/// BUG: `save` writes a fixed size with `basis.round()`. A size below
/// half a pixel (`0.4:[a]` in a layout, `size="0.4"` in markup, or a
/// handle dragged in a window so small that an area has no pixels) is
/// saved as `0:`, and `restore` refuses a size of 0: the dock cannot read
/// the layout it saved.
#[test]
#[ignore = "bug: Dock::save writes a size of 0 that Dock::restore refuses"]
fn a_saved_size_of_zero() {
    let mut t = open(FIVE);
    t.app.restore(&mut t.ui, "row(0.4:[a,b] [c] [d,e])").unwrap();
    t.frame();
    let saved = t.app.save(&t.ui);
    t.app.restore(&mut t.ui, &saved).unwrap_or_else(|e| panic!("the dock cannot read its own layout {saved:?}: {e}"));
}

/// BUG: when every panel has left, the dock keeps one empty area. A
/// panel moved to a SIDE of that area (a tab dropped at its edge) makes a
/// new area next to it, and the empty one stays for good: an empty box
/// with an empty tab strip beside the panel.
#[test]
#[ignore = "bug: a panel moved beside the last, empty area leaves the empty area in the dock"]
fn move_beside_the_empty_area() {
    let mut t = open(FIVE);
    let panels: Vec<NodeId> = IDS.iter().map(|id| t.ui.find(id).unwrap()).collect();
    for &p in &panels {
        t.app.remove_panel(&mut t.ui, p).unwrap();
    }
    t.frame();
    let empty = t.app.areas(&t.ui)[0];
    t.app.move_panel(&mut t.ui, panels[0], empty, Zone::Left).unwrap();
    t.frame();
    assert_eq!(shape(&t.app.save(&t.ui)), "[a]", "one panel is in the dock");
}

struct Fuzz {
    t: Test,
    rng: Rng,
    panels: Vec<NodeId>,
    /// Panels taken out with `remove_panel`.
    out: Vec<NodeId>,
    log: Vec<String>,
}

impl Fuzz {
    fn note(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > 30 {
            self.log.remove(0);
        }
    }

    fn inside(&self) -> Vec<NodeId> {
        self.panels.iter().copied().filter(|p| !self.out.contains(p)).collect()
    }

    fn center(&self, node: NodeId) -> Option<(f32, f32)> {
        let r = rf_widgets::tree::screen_rect(&self.t.ui, node)?;
        (r.width > 0.0 && r.height > 0.0).then_some((r.x + r.width / 2.0, r.y + r.height / 2.0))
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32), cancel: bool) {
        self.t.send(Input::PointerMove { x: from.0, y: from.1 });
        self.t.send(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
        for k in 1..=3 {
            let f = k as f32 / 3.0;
            self.t.send(Input::PointerMove { x: from.0 + (to.0 - from.0) * f, y: from.1 + (to.1 - from.1) * f });
        }
        if cancel {
            self.t.send(Input::PointerCancel);
        } else {
            self.t.send(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary });
        }
    }

    fn step(&mut self) {
        let inside = self.inside();
        let areas = self.t.app.areas(&self.t.ui);
        let zones = [Zone::Center, Zone::Left, Zone::Right, Zone::Top, Zone::Bottom];
        match self.rng.below(16) {
            0..=2 => {
                let p = *self.rng.pick(&self.panels);
                let target = *self.rng.pick(&areas);
                // (beside an empty area: the bug of `move_beside_the_empty_area`)
                let zone = if self.t.app.panels(&self.t.ui, target).is_empty() { Zone::Center } else { *self.rng.pick(&zones) };
                self.note(format!("move_panel {} {zone:?}", self.t.app.panel_key(&self.t.ui, p)));
                self.t.app.move_panel(&mut self.t.ui, p, target, zone).unwrap();
                self.out.retain(|&o| o != p);
            }
            3 => {
                if !inside.is_empty() {
                    let p = *self.rng.pick(&inside);
                    self.note(format!("remove_panel {}", self.t.app.panel_key(&self.t.ui, p)));
                    self.t.app.remove_panel(&mut self.t.ui, p).unwrap();
                    self.out.push(p);
                }
            }
            4 => {
                if !inside.is_empty() {
                    let p = *self.rng.pick(&inside);
                    self.note("activate".into());
                    self.t.app.activate(&mut self.t.ui, p).unwrap();
                }
            }
            5 => {
                let area = *self.rng.pick(&areas);
                self.note("toggle_maximize".into());
                self.t.app.toggle_maximize(&mut self.t.ui, area).unwrap();
            }
            6 => {
                let saved = self.t.app.save(&self.t.ui);
                self.note(format!("restore its own layout {saved}"));
                // (a size of 0: the bug of `a_saved_size_of_zero`)
                if saved.contains("(0:") || saved.contains(" 0:") || saved.starts_with("0:") {
                    return;
                }
                self.t.app.restore(&mut self.t.ui, &saved).unwrap();
                let again = self.t.app.save(&self.t.ui);
                assert_eq!(shape(&again), shape(&saved), "a saved layout restores to itself\n  {}", self.log.join("\n  "));
            }
            7 => {
                let text = *self.rng.pick(&["row([a] [b] [c] [d] [e])", "col(100:[a,b] row([c] *2:[d,e]@1))", "[a,b,c,d,e]@3", "row(col([a] [b]) col([c] [d]) [e])", "row([e] [zzz])", "row(", "[a]@9"]);
                self.note(format!("restore {text}"));
                let _ = self.t.app.restore(&mut self.t.ui, text);
            }
            8 | 9 => {
                // click or drag a tab
                if !inside.is_empty() {
                    let p = *self.rng.pick(&inside);
                    if let Some(from) = self.t.app.tab_of(&self.t.ui, p).and_then(|tab| self.center(tab)) {
                        let to = match self.rng.below(5) {
                            0 => from,
                            1 => (self.rng.below(800) as f32, self.rng.below(600) as f32),
                            2 => (from.0 + 70.0, from.1),
                            3 => (-50.0, -50.0),
                            _ => {
                                let area = *self.rng.pick(&areas);
                                self.center(area).unwrap_or(from)
                            }
                        };
                        let cancel = self.rng.one_in(6);
                        self.note(format!("drag the tab of {} from {from:?} to {to:?} cancel={cancel}", self.t.app.panel_key(&self.t.ui, p)));
                        self.drag(from, to, cancel);
                    }
                }
            }
            10 | 11 => {
                // drag a handle
                let handles = self.t.ui.find_by_class("dock-handle");
                let all: Vec<NodeId> = if handles.is_empty() {
                    let mut out = Vec::new();
                    let mut stack = vec![self.t.app.root()];
                    while let Some(n) = stack.pop() {
                        if type_name(&self.t.ui, n) == "dock-handle" {
                            out.push(n);
                        }
                        stack.extend(kids(&self.t.ui, n));
                    }
                    out
                } else {
                    handles
                };
                if !all.is_empty() {
                    let h = *self.rng.pick(&all);
                    if let Some(from) = self.center(h) {
                        let by = *self.rng.pick(&[-2000.0, -100.0, -5.0, 5.0, 100.0, 2000.0]);
                        let cancel = self.rng.one_in(6);
                        self.note(format!("drag a handle at {from:?} by {by}"));
                        self.drag(from, (from.0 + by, from.1 + by), cancel);
                    }
                }
            }
            12 => {
                // click the maximize button of an area
                let mut buttons = Vec::new();
                let mut stack = vec![self.t.app.root()];
                while let Some(n) = stack.pop() {
                    if type_name(&self.t.ui, n) == "dock-max" {
                        buttons.push(n);
                    }
                    stack.extend(kids(&self.t.ui, n));
                }
                if !buttons.is_empty() {
                    let b = *self.rng.pick(&buttons);
                    if let Some(at) = self.center(b) {
                        self.note("click a maximize button".into());
                        self.drag(at, at, false);
                    }
                }
            }
            13 => {
                let (w, h) = *self.rng.pick(&[(800.0, 600.0), (200.0, 150.0), (30.0, 30.0), (1600.0, 40.0)]);
                self.note(format!("window {w} x {h}"));
                self.t.set_size(w, h);
            }
            14 => {
                let on = self.rng.one_in(2);
                self.note(format!("dock-animate {on}"));
                let root = self.t.app.root();
                self.t.ui.set_class(root, "dock-animate", on).unwrap();
            }
            _ => {
                self.note("time passes".into());
                self.t.advance(0.06);
            }
        }
        self.t.frame();
    }
}

fn run(seed: u64, steps: usize) {
    let t = open(FIVE);
    let panels: Vec<NodeId> = IDS.iter().map(|id| t.ui.find(id).unwrap()).collect();
    let mut f = Fuzz { t, rng: Rng::new(seed), panels, out: Vec::new(), log: Vec::new() };
    for _ in 0..steps {
        f.step();
        check(&f.t, &f.inside(), &f.log);
    }
    // at the end: nothing is maximized or animating; the layout restores to itself
    f.t.set_size(W, H);
    f.t.advance(1.0);
    if let Some(area) = f.t.app.maximized() {
        f.t.app.toggle_maximize(&mut f.t.ui, area).unwrap();
        f.t.frame();
    }
    let saved = f.t.app.save(&f.t.ui);
    if !(saved.contains("(0:") || saved.contains(" 0:") || saved.starts_with("0:")) {
        f.t.app.restore(&mut f.t.ui, &saved).unwrap_or_else(|e| panic!("{saved}: {e}"));
        f.t.frame();
        assert_eq!(shape(&f.t.app.save(&f.t.ui)), shape(&saved));
    }
    check(&f.t, &f.inside(), &f.log);
}

#[test]
fn fuzz_dock() {
    let mut failed = Vec::new();
    for seed in 1..40u64 {
        let r = std::panic::catch_unwind(|| run(seed, 300));
        if let Err(e) = r {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failed.push(format!("seed {seed}: {}", msg.lines().take(8).collect::<Vec<_>>().join("\n    ")));
        }
    }
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed.join("\n"));
}
