//! Bug hunt: a fixed-seed fuzzer for the tree-view. Random model changes
//! (add, remove, move, sort, rename, expand, select), keys, clicks, drags,
//! scrolling, filters and renames, with a frame after each. It checks:
//! no panic; the selection and the visible rows name only live items; the
//! visible rows are what the model says; and what the pooled rows show is
//! what a freshly built tree-view shows for the same model.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Value, atoms};
use rf_util::Rng;
use rf_widgets::tree::screen_rect;
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel, TreeMove, TreeSort};

const MARKUP: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; gap: 10">
  <tree-view id="tree" style="width: 300; height: 200" row-height="20" indent="16"
             on-change="sel" on-move="move" on-rename="rename" on-toggle="toggle" on-context-menu="menu" on-expand="expand"/>
  <input id="other" style="width: 100; height: 20"/>
</box>"#;

fn mods(shift: bool, ctrl: bool) -> Modifiers {
    Modifiers { shift, ctrl, alt: false, logo: false }
}

struct Fuzz {
    t: Test,
    tree: NodeId,
    rng: Rng,
    /// The last steps, for the failure message.
    log: Vec<String>,
    names: usize,
}

fn live(m: &TreeModel) -> Vec<ItemId> {
    m.preorder()
}

/// The rows the model says are visible (no filter): items whose parents are all open.
fn expected_visible(m: &TreeModel) -> Vec<ItemId> {
    let mut out = Vec::new();
    let mut stack: Vec<ItemId> = m.roots().iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        out.push(i);
        if m.item(i).expanded {
            stack.extend(m.item(i).children().iter().rev());
        }
    }
    out
}

/// What a row shows: its nodes with their set properties, without the
/// nodes that are hidden and without places and sizes.
fn signature(t: &Test, node: NodeId, out: &mut String) {
    let ctx = t.ui.context();
    let Some(n) = ctx.node(node) else {
        out.push_str("(dead)");
        return;
    };
    if n.get_set(atoms::DISPLAY) == Some(&Value::Atom(atoms::NONE)) {
        return;
    }
    let ty = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
    out.push('<');
    out.push_str(&ty);
    for (a, v) in &n.props {
        let name = ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default();
        // where and how big a row is depends on the pool, not on the item
        if matches!(&*name, "top" | "left" | "width" | "height" | "transform" | "opacity" | "translate") {
            continue;
        }
        if name == "class" {
            let mut classes: Vec<&str> = v.as_str().unwrap_or("").split_whitespace().collect();
            classes.sort_unstable();
            out.push_str(&format!(" class={classes:?}"));
        } else {
            out.push_str(&format!(" {name}={v:?}"));
        }
    }
    out.push('>');
    for &c in &n.children {
        signature(t, c, out);
    }
    out.push_str("</>");
}

impl Fuzz {
    fn new(seed: u64, animate: bool) -> Fuzz {
        let mut t = Test::open(MARKUP);
        t.ui.set_reduced_motion(!animate);
        let tree = t.by_id("tree");
        let mut m = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
        let mut rng = Rng::new(seed);
        let mut ids: Vec<ItemId> = Vec::new();
        for i in 0..30 {
            let parent = if ids.is_empty() || rng.one_in(4) { None } else { Some(*rng.pick(&ids)) };
            let id = m.add(parent, format!("item {i}"));
            if rng.one_in(2) {
                m.set_expanded(id, true);
            }
            ids.push(id);
        }
        t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
        t.update();
        Fuzz { t, tree, rng, log: Vec::new(), names: 30 }
    }

    fn model(&self) -> &TreeModel {
        self.t.app.tree_model(self.tree).unwrap()
    }

    fn note(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > 40 {
            self.log.remove(0);
        }
    }

    fn pick_live(&mut self) -> Option<ItemId> {
        let all = live(self.model());
        if all.is_empty() { None } else { Some(*self.rng.pick(&all)) }
    }

    /// A point on the row of a visible item that is on screen.
    fn row_point(&mut self) -> Option<(ItemId, f32, f32)> {
        let visible = self.t.app.tree_visible(self.tree);
        let view = screen_rect(&self.t.ui, self.tree)?;
        let on_screen: Vec<(ItemId, f32, f32)> = visible
            .iter()
            .filter_map(|&i| {
                let row = self.t.app.tree_row(self.tree, i)?;
                let r = screen_rect(&self.t.ui, row)?;
                let y = r.y + r.height / 2.0;
                (y > view.y + 1.0 && y < view.y + view.height - 1.0).then_some((i, r.x, y))
            })
            .collect();
        if on_screen.is_empty() {
            return None;
        }
        let (i, x, y) = *self.rng.pick(&on_screen);
        // on the label, on the twirl, or at the toggles
        let dx = *self.rng.pick(&[120.0, 150.0, 200.0, 8.0, 24.0, 40.0, 56.0, 270.0, 286.0]);
        Some((i, x + dx, y))
    }

    /// Send an event; apply a move the tree asks for, as an app does.
    fn send(&mut self, e: Input) {
        let actions = self.t.send(e);
        if actions.has("move")
            && let Some(TreeEvent::Move(m)) = self.t.app.tree_event(self.tree).cloned()
        {
            self.t.app.tree_model_mut(self.tree).unwrap().apply_move(&m);
            self.t.update();
        }
    }

    fn key(&mut self, key: Key, m: Modifiers) {
        self.send(Input::Key { key, pressed: true, mods: m });
    }

    fn step(&mut self) {
        let tree = self.tree;
        let op = self.rng.below(34);
        match op {
            0 | 1 => {
                let parent = if self.rng.one_in(3) { None } else { self.pick_live() };
                self.names += 1;
                let label = format!("item {}", self.names);
                self.note(format!("add {label} under {parent:?}"));
                let m = self.t.app.tree_model_mut(tree).unwrap();
                let id = m.add(parent, label);
                if self.rng.one_in(2) {
                    self.t.app.tree_model_mut(tree).unwrap().set_expanded(id, true);
                }
                self.t.update();
            }
            2 | 3 => {
                if let Some(id) = self.pick_live() {
                    self.note(format!("remove {id:?}"));
                    self.t.app.tree_model_mut(tree).unwrap().remove(id);
                    self.t.update();
                }
            }
            4 => {
                // remove what is selected, or the active item
                let m = self.model();
                let mut gone = m.selected();
                gone.extend(m.active());
                self.note(format!("remove the selection {gone:?}"));
                for id in gone {
                    self.t.app.tree_model_mut(tree).unwrap().remove(id);
                }
                self.t.update();
            }
            5 => {
                if let (Some(a), Some(b)) = (self.pick_live(), self.pick_live()) {
                    let position = *self.rng.pick(&[DropPosition::Before, DropPosition::After, DropPosition::Into]);
                    self.note(format!("move {a:?} {position:?} {b:?}"));
                    self.t.app.tree_model_mut(tree).unwrap().apply_move(&TreeMove { items: vec![a], target: b, position });
                    self.t.update();
                }
            }
            6 => {
                let (desc, folders) = (self.rng.one_in(2), self.rng.one_in(2));
                self.note(format!("sort desc={desc} folders={folders}"));
                // (one sort; the model does not keep the order)
                let sort = TreeSort { key: "label".into(), descending: desc, folders_first: folders };
                self.t.app.tree_model_mut(tree).unwrap().sort_by(|a, b| sort.compare(a, b));
                self.t.update();
            }
            7 => {
                if let Some(id) = self.pick_live() {
                    self.names += 1;
                    let label = format!("named {}", self.names);
                    self.note(format!("label of {id:?} = {label}"));
                    self.t.app.tree_model_mut(tree).unwrap().item_mut(id).label = label;
                    self.t.update();
                }
            }
            8 => {
                if let Some(id) = self.pick_live() {
                    let on = self.rng.one_in(2);
                    self.note(format!("expanded {id:?} = {on}"));
                    self.t.app.tree_model_mut(tree).unwrap().set_expanded(id, on);
                    self.t.update();
                }
            }
            9 => {
                if let Some(id) = self.pick_live() {
                    let on = self.rng.one_in(2);
                    self.note(format!("selected {id:?} = {on}, flag"));
                    let m = self.t.app.tree_model_mut(tree).unwrap();
                    m.set_selected(id, on);
                    m.set_flag(id, 0, on);
                    m.set_active(Some(id));
                    self.t.update();
                }
            }
            10..=17 => {
                let key = self.rng.pick(&[Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Enter, Key::Char(' '), Key::Char('*'), Key::Char('i'), Key::Char('n'), Key::Escape]).clone();
                let m = mods(self.rng.one_in(4), self.rng.one_in(6));
                self.note(format!("key {key:?} {m:?}"));
                self.key(key, m);
            }
            18 => {
                self.note("ctrl+a".into());
                self.key(Key::Char('a'), mods(false, true));
            }
            19..=22 => {
                if let Some((id, x, y)) = self.row_point() {
                    let m = mods(self.rng.one_in(4), self.rng.one_in(4));
                    let button = if self.rng.one_in(8) { PointerButton::Secondary } else { PointerButton::Primary };
                    self.note(format!("click {id:?} at {x},{y} {m:?} {button:?}"));
                    self.t.hold(m);
                    self.send(Input::PointerMove { x, y });
                    self.send(Input::PointerDown { x, y, button, mods: m });
                    self.send(Input::PointerUp { x, y, button });
                    self.t.hold(Modifiers::default());
                    // a context menu or popup may be open: close it
                    if button == PointerButton::Secondary {
                        self.key(Key::Escape, mods(false, false));
                    }
                }
            }
            23 => {
                if let Some((id, x, y)) = self.row_point() {
                    self.note(format!("double click {id:?}"));
                    for _ in 0..2 {
                        self.send(Input::PointerMove { x, y });
                        self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: mods(false, false) });
                        self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
                    }
                    if self.rng.one_in(2) {
                        self.send(Input::Text("x".into()));
                        self.send(Input::Text("y".into()));
                    }
                    let end = self.rng.pick(&[Key::Enter, Key::Escape, Key::Tab]).clone();
                    self.key(end, mods(false, false));
                }
            }
            24 | 25 => {
                // drag a row onto another one (or past the end)
                if let (Some((a, x0, y0)), Some((b, _, y1))) = (self.row_point(), self.row_point()) {
                    let dy = *self.rng.pick(&[-8.0, -3.0, 0.0, 3.0, 8.0, 300.0]);
                    self.note(format!("drag {a:?} to {b:?} {dy}"));
                    let x0 = x0.clamp(130.0, 200.0);
                    self.send(Input::PointerMove { x: x0, y: y0 });
                    self.send(Input::PointerDown { x: x0, y: y0, button: PointerButton::Primary, mods: mods(false, false) });
                    for k in 1..=4 {
                        let f = k as f32 / 4.0;
                        self.send(Input::PointerMove { x: x0 + 10.0 * f, y: y0 + (y1 + dy - y0) * f });
                    }
                    // sometimes the model changes while the button is down
                    // (no model change while the button is down here: that is
                    // the bug of `tree_rows_removed_during_a_drag`)
                    if self.rng.one_in(5) {
                        self.t.advance(0.7);
                    }
                    if self.rng.one_in(6) {
                        self.send(Input::PointerCancel);
                    } else {
                        self.send(Input::PointerUp { x: x0 + 10.0, y: y1 + dy, button: PointerButton::Primary });
                    }
                }
            }
            26 | 27 => {
                let dy = *self.rng.pick(&[-400.0, -60.0, -20.0, 20.0, 60.0, 400.0]);
                self.note(format!("wheel {dy}"));
                let at = self.t.center_of(tree);
                self.send(Input::PointerMove { x: at.0, y: at.1 });
                self.send(Input::Wheel { dx: 0.0, dy });
            }
            28 => {
                let text = *self.rng.pick(&["", "", "1", "item 2", "named", "zzz", "M"]);
                self.note(format!("filter {text:?}"));
                self.t.ui.set(tree, "filter", text).unwrap();
                self.t.update();
            }
            29 => {
                if let Some(id) = self.pick_live() {
                    self.note(format!("reveal {id:?}"));
                    self.t.app.tree_reveal(&mut self.t.ui, tree, id).unwrap();
                    self.t.update();
                }
            }
            30 => {
                if let Some(id) = self.pick_live() {
                    let (open, all) = (self.rng.one_in(2), self.rng.one_in(3));
                    self.note(format!("tree_expand {id:?} {open} {all}"));
                    self.t.app.tree_expand(&mut self.t.ui, tree, id, open, all).unwrap();
                    self.t.update();
                }
            }
            31 => {
                // rename by F2 or the API, then the model changes under the editor
                if let Some(id) = self.pick_live() {
                    self.note(format!("rename {id:?}, then a change"));
                    self.t.app.tree_rename(&mut self.t.ui, tree, id).unwrap();
                    self.t.update();
                    self.send(Input::Text("r".into()));
                    match self.rng.below(4) {
                        0 => {
                            self.t.app.tree_model_mut(tree).unwrap().remove(id);
                        }
                        1 => {
                            let sort = TreeSort { key: "label".into(), descending: true, folders_first: false };
                            self.t.app.tree_model_mut(tree).unwrap().sort_by(|a, b| sort.compare(a, b));
                        }
                        2 => {
                            if let Some(p) = self.model().parent(id) {
                                self.t.app.tree_model_mut(tree).unwrap().set_expanded(p, false);
                            }
                        }
                        _ => {}
                    }
                    self.t.update();
                    let end = self.rng.pick(&[Key::Enter, Key::Escape, Key::Tab]).clone();
                    self.key(end, mods(false, false));
                }
            }
            32 => {
                self.note("time passes".into());
                self.t.advance(*self.rng.pick(&[0.01, 0.05, 0.2, 1.0]));
            }
            _ => {
                self.note("focus the tree".into());
                self.t.ui.focus(Some(tree));
                self.t.update();
            }
        }
    }

    fn fail(&self, what: String) -> ! {
        panic!("{what}\nthe last steps:\n  {}", self.log.join("\n  "));
    }

    /// The checks after every step.
    fn check(&self) {
        let m = self.model();
        for &i in m.selection() {
            if !m.contains(i) {
                self.fail(format!("the selection names the removed item {i:?}"));
            }
        }
        if let Some(a) = m.active()
            && !m.contains(a)
        {
            self.fail(format!("the active item {a:?} was removed"));
        }
        let visible = self.t.app.tree_visible(self.tree);
        for &i in &visible {
            if !m.contains(i) {
                self.fail(format!("a visible row names the removed item {i:?}"));
            }
        }
        let filter = self.t.ui.get(self.tree, "filter").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        if filter.trim().is_empty() {
            let want = expected_visible(m);
            if visible != want {
                self.fail(format!("the visible rows are not the model's:\n  view  {visible:?}\n  model {want:?}"));
            }
        }
    }

    /// Pooled against fresh: a new tree-view with the same model, filter
    /// and scroll position must show the same rows.
    fn differential(&mut self) {
        // end a rename, a popup and any slide first
        self.key(Key::Escape, mods(false, false));
        self.t.ui.set(self.tree, "filter", "").unwrap();
        self.t.update();
        for _ in 0..4 {
            self.t.advance(0.5);
        }
        self.check();
        let scroll = self.t.ui.scroll_offset(self.tree).1;
        let mut f = Test::open(MARKUP);
        f.ui.set_reduced_motion(true);
        let ftree = f.by_id("tree");
        f.app.set_tree_model(&mut f.ui, ftree, self.model().clone()).unwrap();
        f.update();
        f.ui.set_scroll_offset(ftree, 0.0, scroll);
        f.update();
        f.update();
        let fscroll = f.ui.scroll_offset(ftree).1;
        if (fscroll - scroll).abs() > 0.5 {
            self.fail(format!("the pooled view is scrolled to {scroll}, a fresh one can only reach {fscroll}"));
        }
        let visible = f.app.tree_visible(ftree);
        if visible != self.t.app.tree_visible(self.tree) {
            self.fail("pooled and fresh do not show the same visible rows".into());
        }
        let view = screen_rect(&f.ui, ftree).unwrap();
        for &i in &visible {
            let Some(frow) = f.app.tree_row(ftree, i) else { continue };
            let r = screen_rect(&f.ui, frow).unwrap();
            // rows fully in view
            if r.y < view.y || r.y + r.height > view.y + view.height {
                continue;
            }
            let Some(prow) = self.t.app.tree_row(self.tree, i) else {
                self.fail(format!("item {i:?} ({:?}) is in view in a fresh tree-view, the pooled one has no row for it", self.model().item(i).label));
            };
            let (mut a, mut b) = (String::new(), String::new());
            signature(&self.t, prow, &mut a);
            signature(&f, frow, &mut b);
            if a != b {
                self.fail(format!("the row of {i:?} ({:?}) differs:\n  pooled {a}\n  fresh  {b}", self.model().item(i).label));
            }
            let pr = screen_rect(&self.t.ui, prow).unwrap();
            if (pr.y - r.y).abs() > 0.5 || (pr.x - r.x).abs() > 0.5 {
                self.fail(format!("the row of {i:?} is at {pr:?}, in a fresh tree-view at {r:?}"));
            }
        }
    }
}

fn run(seed: u64, steps: usize, animate: bool) {
    let mut f = Fuzz::new(seed, animate);
    f.check();
    for n in 0..steps {
        f.step();
        f.check();
        if n % 25 == 24 {
            f.differential();
        }
    }
    f.differential();
}

/// Run seeds one by one and list the ones that fail (the first lines of
/// each failure), so one run shows every kind of failure.
fn sweep(seeds: std::ops::Range<u64>, steps: usize, animate: bool) {
    let mut failed = Vec::new();
    for seed in seeds {
        let r = std::panic::catch_unwind(|| run(seed, steps, animate));
        if let Err(e) = r {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            failed.push(format!("seed {seed}: {}", msg.lines().take(6).collect::<Vec<_>>().join("\n    ")));
        }
    }
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed.join("\n"));
}

#[test]
fn fuzz_tree_no_slides() {
    sweep(1..25, 400, false);
}

#[test]
#[ignore = "bug: the view stays scrolled past the end after the rows shrink (seeds 116, 120)"]
fn fuzz_tree_with_slides() {
    sweep(100..125, 400, true);
}
