//! tree-view pictures. Two trees (built-in rows, and template rows with
//! images, icons, badges and a checkbox per kind) get random runs of
//! expands, collapses, scrolls, clicks, keys, filters, drags, model
//! changes by the app, window sizes and skins, with the clock moved by
//! random steps. After each step:
//!
//! - the picture drawn in parts (only the damage, `render_changes_into`)
//!   must be the picture of the same frame drawn in full, bit for bit;
//! - once the slides have ended, a new UI with the same model, filter,
//!   scroll position, size, skin, focus and pointer must draw the same
//!   picture, bit for bit. A pooled row that kept something of a row it
//!   showed before (an image, an icon, a mark, a guide) shows there.

mod common;

use renderfi::{Input, Key, Modifiers, NodeId, PixelRect, PointerButton, Surface, Ui};
use rf_testkit::TestApp;
use rf_util::Rng;
use rf_widgets::Widgets;
use rf_widgets::skin::{self, Skin};
use rf_widgets::tree_view::{ItemId, Toggle, TreeEvent, TreeModel};

type Test = TestApp<Widgets>;

const MARKUP: &str = r#"
<box id="root" style="padding: 6; flex-direction: row; gap: 6">
  <tree-view id="plain" style="width: 220; height: 230" row-height="20" indent="14" guides="true"
             on-move="move" on-load="load"/>
  <tree-view id="rich" style="width: 260; height: 230" row-height="22" indent="12"
             on-move="move" on-load="load">
    <tree-template>
      <tree-indent/><tree-twirl/><tree-icon/><image class="thumb" src={item.thumb}/><tree-label/><text class="badge" text={item.badge}/>
    </tree-template>
    <tree-template kind="folder">
      <tree-indent/><tree-twirl/><tree-icon/><tree-label/><checkbox checked={item.on}/>
    </tree-template>
    <tree-template kind="loading">
      <tree-indent/><tree-label/><progress style="width: 30" value="0.5"/>
    </tree-template>
  </tree-view>
</box>"#;

const CSS: &str = "
  .thumb { width: 14; height: 14; flex-shrink: 0 }
  .badge { color: #ffcc00; padding: 0 4 }
  tree-guide { border-color: #ff00ff }
  tree-match { color: #00ff00 }
";

const SIZE: (f32, f32) = (560.0, 260.0);

fn images(ui: &mut Ui) {
    let solid = |c: u32| vec![c; 16 * 16];
    ui.set_image("red", 16, 16, solid(0xffe0_3030));
    ui.set_image("blue", 16, 16, solid(0xff30_60e0));
    ui.set_image("green", 16, 16, solid(0xff30_c040));
    ui.add_svg("ic-a", r#"<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="currentColor"/></svg>"#).unwrap();
    ui.add_svg("ic-b", r#"<svg viewBox="0 0 16 16"><rect x="2" y="3" width="12" height="10" fill="currentColor"/></svg>"#).unwrap();
}

/// A model of folders, files with images and badges, lazy items, deep chains.
fn model(rng: &mut Rng) -> TreeModel {
    let mut m = TreeModel::with_toggles(vec![Toggle::visible()]);
    let mut parents: Vec<Option<ItemId>> = vec![None];
    for i in 0..140 {
        let p = parents[rng.below(parents.len())];
        let folder = rng.below(4) == 0;
        let id = if folder { m.add_kind(p, format!("Folder {i}"), "folder") } else { m.add(p, format!("File {i}")) };
        if rng.below(9) == 0 {
            m.item_mut(id).lazy = true;
        }
        if folder || rng.below(5) == 0 {
            parents.push(Some(id));
        }
        m.item_mut(id).icon = ["", "ic-a", "ic-b"][rng.below(3)].into();
        m.item_mut(id).expanded = rng.below(3) == 0;
        if rng.below(3) == 0 {
            m.set_field(id, "thumb", ["red", "blue", "green"][rng.below(3)]);
        }
        if rng.below(4) == 0 {
            m.set_field(id, "badge", format!("{}", rng.below(99)));
        }
        m.set_field(id, "on", rng.below(2) == 0);
        m.set_flag(id, 0, rng.below(2) == 0);
    }
    m
}

struct Run {
    t: Test,
    trees: [NodeId; 2],
    skin: Skin,
    filter: String,
    /// Items were opened or closed under the filter: that state is the
    /// view's own (not in the model), so a new UI cannot have it.
    view_only: bool,
    kept: Surface,
    damage: Vec<PixelRect>,
}

fn open_app(skin: Skin) -> Test {
    let mut ui = Test::widgets_ui();
    images(&mut ui);
    let mut t = Test::with_widgets(ui, MARKUP, SIZE);
    skin::set(&mut t.ui, skin).unwrap();
    t.ui.set_stylesheet("test", CSS).unwrap();
    t.frame();
    t
}

impl Run {
    fn new(seed: u64) -> Run {
        let mut t = open_app(Skin::default());
        let mut rng = Rng::new(seed);
        let trees = [t.ui.find("plain").unwrap(), t.ui.find("rich").unwrap()];
        for tree in trees {
            let m = model(&mut rng);
            t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
        }
        t.frame();
        Run { t, trees, skin: Skin::default(), filter: String::new(), view_only: false, kept: Surface::new(SIZE.0 as u32, SIZE.1 as u32), damage: Vec::new() }
    }

    /// The rows on screen of a tree: (item, row node).
    fn rows(&self, tree: NodeId) -> Vec<(ItemId, NodeId)> {
        self.t.app.tree_visible(tree).into_iter().filter_map(|i| Some((i, self.t.app.tree_row(tree, i)?))).collect()
    }

    fn point_in(&self, tree: NodeId, row: NodeId, fx: f32) -> Option<(f32, f32)> {
        let r = self.t.ui.screen_rect(row)?;
        let v = self.t.ui.screen_rect(tree)?;
        let (x, y) = (r.x + r.width * fx, r.y + r.height / 2.0);
        (y > v.y + 2.0 && y < v.y + v.height - 2.0).then_some((x, y))
    }

    /// Apply the actions the app answers: moves and lazy loads.
    fn answer(&mut self, actions: Vec<renderfi::Action>, rng: &mut Rng) {
        for a in actions {
            let Some(&tree) = self.trees.iter().find(|&&t| t == a.node) else { continue };
            match self.t.app.tree_event(tree).cloned() {
                Some(TreeEvent::Move(m)) if a.name.as_ref() == "move" => {
                    self.t.app.tree_model_mut(tree).unwrap().apply_move(&m);
                }
                Some(TreeEvent::Load { .. }) if a.name.as_ref() == "load" => {
                    let item = renderfi::Value::as_f32(&a.payload).map(|v| ItemId(v as u32));
                    if let Some(item) = item {
                        let m = self.t.app.tree_model_mut(tree).unwrap();
                        for k in 0..rng.below(4) {
                            let c = m.add(Some(item), format!("Loaded {}.{k}", item.0));
                            m.set_field(c, "thumb", "green");
                        }
                        m.set_loaded(item);
                    }
                }
                _ => {}
            }
        }
    }

    fn step(&mut self, rng: &mut Rng) -> String {
        let tree = self.trees[rng.below(2)];
        let what = rng.below(20);
        self.view_only |= !self.filter.is_empty() && what < 8;
        let mut actions = Vec::new();
        let done = match what {
            // a twirl or a row
            0..=4 => {
                let rows = self.rows(tree);
                if rows.is_empty() {
                    return "nothing".into();
                }
                let (item, row) = rows[rng.below(rows.len())];
                let twirl = what < 3;
                let fx = if twirl { 0.0 } else { 0.7 };
                let at = self.point_in(tree, row, fx).map(|(x, y)| {
                    // the twirl is after the indent of the row
                    let depth = self.t.app.tree_model(tree).unwrap().depth(item) as f32;
                    let x0 = self.t.ui.screen_rect(row).unwrap().x;
                    if twirl { (x0 + depth * if tree == self.trees[0] { 14.0 } else { 12.0 } + 9.0, y) } else { (x, y) }
                });
                if let Some(at) = at {
                    let mods = if rng.below(4) == 0 { Modifiers { ctrl: true, ..Modifiers::default() } } else { Modifiers::default() };
                    actions = self.t.click_with(at, PointerButton::Primary, mods).0;
                }
                format!("{} {item:?}", if twirl { "twirl" } else { "click" })
            }
            5..=7 => {
                self.t.ui.focus(Some(tree));
                let key = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::Char('*'), Key::PageDown][rng.below(8)].clone();
                actions = self.t.key(key.clone()).0;
                format!("key {key:?}")
            }
            8 | 9 => {
                let dy = [-80.0, -20.0, 20.0, 60.0, 400.0][rng.below(5)];
                let c = self.t.ui.screen_rect(tree).unwrap();
                self.t.send(Input::PointerMove { x: c.x + 30.0, y: c.y + 40.0 });
                actions = self.t.send(Input::Wheel { dx: 0.0, dy }).0;
                format!("wheel {dy}")
            }
            10 => {
                self.filter = ["", "", "1", "Fold", "file 2", "zzz"][rng.below(6)].to_string();
                self.view_only = false;
                for tr in self.trees {
                    self.t.ui.set(tr, "filter", self.filter.as_str()).unwrap();
                }
                self.t.frame();
                format!("filter {:?}", self.filter)
            }
            11 | 12 => {
                // the app changes the model: opens, closes, a field, a removal
                let m = self.t.app.tree_model_mut(tree).unwrap();
                let ids = m.preorder();
                let id = ids[rng.below(ids.len())];
                let change = rng.below(4);
                match change {
                    0 => m.item_mut(id).expanded ^= true,
                    1 => m.set_field(id, "thumb", ["red", "blue"][rng.below(2)]),
                    2 if ids.len() > 20 => m.remove(id),
                    _ => m.item_mut(id).icon = ["", "ic-b"][rng.below(2)].into(),
                }
                self.t.frame();
                format!("app change {change} on {id:?}")
            }
            13 => {
                let rows = self.rows(tree);
                if rows.len() < 3 {
                    return "nothing".into();
                }
                let (a, ra) = rows[rng.below(rows.len())];
                let (b, rb) = rows[rng.below(rows.len())];
                if let (Some(from), Some(to)) = (self.point_in(tree, ra, 0.6), self.point_in(tree, rb, 0.6)) {
                    actions = self.t.drag_steps(from, to, 4).0;
                }
                format!("drag {a:?} to {b:?}")
            }
            14 => {
                let w = [560.0, 500.0, 420.0][rng.below(3)];
                self.t.set_size(w, SIZE.1);
                format!("width {w}")
            }
            15 => {
                self.skin = *rng.pick(&Skin::ALL);
                skin::set(&mut self.t.ui, self.skin).unwrap();
                self.t.frame();
                format!("skin {:?}", self.skin)
            }
            _ => {
                let dt = [0.008, 0.03, 0.07, 0.2, 1.0][rng.below(5)];
                self.t.advance(dt);
                format!("wait {dt}")
            }
        };
        self.answer(actions, rng);
        done
    }

    /// The kept surface drawn with only the damage, and a full render.
    fn check_parts(&mut self) -> Result<(), String> {
        let (w, h) = (self.t.size().0 as u32, self.t.size().1 as u32);
        if self.kept.width() != w {
            self.kept = Surface::new(w, h);
        }
        self.t.ui.render_changes_into(&mut self.kept, 1.0, &mut self.damage);
        let mut full = Surface::new(w, h);
        self.t.ui.render_into(&mut full, 1.0);
        match different(&self.kept, &full) {
            Some((x, y)) => Err(format!("drawn in parts, pixel ({x}, {y}) is {:08X}; in full {:08X} (damage {:?})", self.kept.pixel(x, y), full.pixel(x, y), self.damage)),
            None => Ok(()),
        }
    }

    /// End the slides, then a new UI in the same state must draw the same.
    fn check_fresh(&mut self) -> Result<(), String> {
        self.t.advance(1.0);
        // (the pointer leaves: the engine moves the hover only on pointer
        // events, so after rows moved under a still pointer it may differ)
        self.t.send(Input::PointerLeave);
        self.t.advance(1.0);
        let mut f = open_app(self.skin);
        f.set_size(self.t.size().0, self.t.size().1);
        for tree in self.trees {
            let id = self.t.ui.context().get_set(tree, renderfi::atoms::ID).cloned();
            let other = f.ui.find(id.as_ref().and_then(|v| v.as_str()).unwrap()).unwrap();
            f.ui.set(other, "filter", self.filter.as_str()).unwrap();
            let model = self.t.app.tree_model(tree).unwrap().clone();
            f.app.set_tree_model(&mut f.ui, other, model).unwrap();
            f.frame();
            let (sx, sy) = self.t.ui.scroll_offset(tree);
            f.ui.set_scroll_offset(other, sx, sy);
            f.frame();
        }
        let focus = self.t.ui.focused().and_then(|n| self.trees.iter().position(|&t| t == n));
        f.ui.focus(focus.map(|k| f.ui.find(["plain", "rich"][k]).unwrap()));
        f.advance(1.0);
        f.advance(1.0);
        let (w, h) = (self.t.size().0 as u32, self.t.size().1 as u32);
        let (mut a, mut b) = (Surface::new(w, h), Surface::new(w, h));
        self.t.ui.render_into(&mut a, 1.0);
        f.ui.render_into(&mut b, 1.0);
        match different(&a, &b) {
            Some((x, y)) => {
                if std::env::var_os("RF_TREE_PNG").is_some() {
                    let _ = a.write_png(std::path::Path::new("/tmp/claude-1000/tree_kept.png"));
                    let _ = b.write_png(std::path::Path::new("/tmp/claude-1000/tree_fresh.png"));
                }
                let hover = |ui: &Ui| ui.hovered().map(|h| (rf_testkit::describe(ui, h), ui.screen_rect(h)));
                Err(format!(
                    "after the run, pixel ({x}, {y}) is {:08X}; a new UI in the same state draws {:08X}\nhovered: {:?} / new UI: {:?}, pointer {:?}\n{}",
                    a.pixel(x, y),
                    b.pixel(x, y),
                    hover(&self.t.ui),
                    hover(&f.ui),
                    self.t.ui.pointer(),
                    self.t.ui.dump_tree()
                ))
            }
            None => Ok(()),
        }
    }
}

fn different(a: &Surface, b: &Surface) -> Option<(u32, u32)> {
    for (y, (ra, rb)) in a.rows().zip(b.rows()).enumerate() {
        if let Some(x) = ra.iter().zip(rb).position(|(p, q)| p != q) {
            return Some((x as u32, y as u32));
        }
    }
    None
}

fn run(seed: u64, steps: usize) {
    let mut r = Run::new(seed);
    let mut rng = Rng::new(seed ^ 0x5eed);
    let mut log = Vec::new();
    for n in 0..steps {
        log.push(r.step(&mut rng));
        if let Err(e) = r.check_parts() {
            panic!("seed {seed}, step {n}: {e}\nsteps: {log:?}");
        }
        if n % 6 == 5
            && !r.view_only
            && let Err(e) = r.check_fresh()
        {
            panic!("seed {seed}, step {n}: {e}\nsteps: {log:?}");
        }
    }
}

#[test]
fn pictures_match_a_new_ui_after_random_runs() {
    // RF_TREE_SEED=n runs only seed n
    let only: Option<u64> = std::env::var("RF_TREE_SEED").ok().and_then(|s| s.parse().ok());
    for seed in (1..=16).filter(|s| only.is_none_or(|o| o == *s)) {
        run(seed, 80);
    }
}
