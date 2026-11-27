//! tree-view twirls: a click on the twirl of every row on screen, at the
//! place where the twirl is drawn, opens or closes its item. In trees of
//! many shapes (deep, wide, template rows, scrolled, mid-slide, every
//! skin, right to left) and after long random runs of expands, collapses,
//! clicks, scrolls and keys with the clock moved by random steps.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, Modifiers, NodeId, PointerButton, map_point};
use rf_widgets::skin::{self, Skin};
use rf_widgets::tree_view::{ItemId, TreeModel};

/// A small random number generator (xorshift), so a run can be repeated.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// How the tree is shown.
#[derive(Clone, Copy, Debug)]
struct Look {
    template: bool,
    rtl: bool,
    /// None: the metrics are attributes on the tree (row-height 20, indent 16).
    skin: Option<Skin>,
}

const PLAIN: Look = Look { template: false, rtl: false, skin: None };

/// Built-in and template rows, left to right and right to left, and every skin.
fn looks() -> Vec<Look> {
    let mut looks = vec![PLAIN, Look { template: true, ..PLAIN }, Look { rtl: true, ..PLAIN }, Look { template: true, rtl: true, ..PLAIN }];
    looks.extend(Skin::ALL.map(|s| Look { skin: Some(s), ..PLAIN }));
    looks
}

fn markup(look: Look) -> String {
    let dir = if look.rtl { r#" dir="rtl""# } else { "" };
    let metrics = if look.skin.is_some() { "" } else { r#" row-height="20" indent="16""# };
    let rows = if look.template { "<tree-template><tree-indent/><tree-twirl/><tree-label/><checkbox checked={item.on}/></tree-template>" } else { "" };
    format!(r#"<box id="root"{dir} style="padding: 10; flex-direction: column"><tree-view id="tree" style="width: 300; height: 200"{metrics}>{rows}</tree-view></box>"#)
}

/// A deep chain, a wide item with children of its own, a few small items
/// and some leaves: more rows than the view shows once a few are open.
fn shapes() -> TreeModel {
    let mut m = TreeModel::new();
    let mut parent = m.add(None, "Deep");
    for d in 0..12 {
        parent = m.add(Some(parent), format!("Deep {d}"));
    }
    let wide = m.add(None, "Wide");
    for i in 0..40 {
        let w = m.add(Some(wide), format!("Wide {i}"));
        if i % 3 == 0 {
            for k in 0..3 {
                m.add(Some(w), format!("Wide {i}.{k}"));
            }
        }
    }
    for r in 0..6 {
        let s = m.add(None, format!("Small {r}"));
        for k in 0..5 {
            m.add(Some(s), format!("Small {r}.{k}"));
        }
        m.add(None, format!("Leaf {r}"));
    }
    for (k, id) in m.preorder().into_iter().enumerate() {
        m.set_field(id, "on", k % 2 == 0);
    }
    m
}

fn open(look: Look) -> (Test, NodeId) {
    let mut t = Test::open(&markup(look));
    if let Some(s) = look.skin {
        skin::set(&mut t.ui, s).unwrap();
    }
    let tree = t.by_id("tree");
    t.app.set_tree_model(&mut t.ui, tree, shapes()).unwrap();
    t.update();
    t.ui.focus(Some(tree));
    (t, tree)
}

fn model(t: &Test, tree: NodeId) -> &TreeModel {
    t.app.tree_model(tree).unwrap()
}

fn is_open(t: &Test, tree: NodeId, item: ItemId) -> bool {
    model(t, tree).item(item).expanded
}

/// Where the twirl of `item` is drawn now: the middle of its box, through
/// `node_to_screen` (scroll, slide transform, mirroring). None when its
/// row is not on screen or the twirl is out of the view.
fn twirl_at(t: &Test, tree: NodeId, item: ItemId) -> Option<(f32, f32)> {
    let row = t.app.tree_row(tree, item)?;
    let ty = t.ui.context().registry().find(t.ui.context().intern("tree-twirl"))?;
    let mut stack = vec![row];
    let twirl = loop {
        let n = stack.pop()?;
        let node = t.ui.context().node(n)?;
        if node.ty == ty {
            break n;
        }
        stack.extend(node.children.iter().rev());
    };
    let r = t.ui.layout(twirl)?.rect;
    let (x, y) = map_point(&t.ui.node_to_screen(twirl)?, r.x + r.width / 2.0, r.y + r.height / 2.0);
    let view = t.ui.screen_rect(tree)?;
    // a row half out of the view: the view clips the click
    let inside = x > view.x + 2.0 && x < view.x + view.width - 2.0 && y > view.y + 2.0 && y < view.y + view.height - 2.0;
    (inside && !covered(t, tree, row, (x, y))).then_some((x, y))
}

/// Is the point also on another row? Mid-slide the row after an opening
/// item's rows slides over the row it is passing (which fades in): there
/// the row on top takes the click, as it should.
fn covered(t: &Test, tree: NodeId, row: NodeId, (x, y): (f32, f32)) -> bool {
    t.app.tree_visible(tree).into_iter().filter_map(|i| t.app.tree_row(tree, i)).filter(|&r| r != row).filter_map(|r| t.ui.screen_rect(r)).any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
}

/// The items with children whose twirls are on screen.
fn twirls(t: &Test, tree: NodeId) -> Vec<ItemId> {
    t.app.tree_visible(tree).into_iter().filter(|&i| !model(t, tree).item(i).children().is_empty() && twirl_at(t, tree, i).is_some()).collect()
}

fn click(t: &mut Test, at: (f32, f32)) {
    t.click_with(at, PointerButton::Primary, Modifiers::default());
}

/// A click on a twirl, at once: `click` moves the clock past the
/// double-click time for a second click at the same place, which would
/// end a slide before the press (a twirl acts on the press, so a
/// double-click does no harm).
fn click_twirl(t: &mut Test, at: (f32, f32)) {
    t.mouse_down(at);
    t.mouse_up(at);
}

/// Every row on screen, leaves too, takes the pointer: a point in its
/// middle hits the row or a part of it.
fn check_rows(t: &Test, tree: NodeId) -> Result<(), String> {
    let view = t.ui.screen_rect(tree).unwrap();
    for item in t.app.tree_visible(tree) {
        let Some(row) = t.app.tree_row(tree, item) else { continue };
        let r = t.ui.screen_rect(row).unwrap();
        let (x, y) = (r.x + r.width * 0.6, r.y + r.height / 2.0);
        if y < view.y + 2.0 || y > view.y + view.height - 2.0 || covered(t, tree, row, (x, y)) {
            continue;
        }
        let mut hit = t.ui.hit_test(x, y);
        let first = hit;
        while let Some(h) = hit.filter(|&h| h != row) {
            hit = t.ui.context().node(h).and_then(|n| n.parent);
        }
        if hit.is_none() {
            let label = &model(t, tree).item(item).label;
            return Err(format!("the row of {label:?} does not take the pointer at {:?} (hit {first:?})", (x, y)));
        }
    }
    Ok(())
}

/// Click the twirl of every row on screen: it must open or close its item;
/// a second click puts it back. The clock does not move between clicks
/// (only the harness's gap that keeps two clicks from being a
/// double-click), so the clicks land mid-slide too. Returns the first
/// failure.
fn check_twirls(t: &mut Test, tree: NodeId) -> Result<(), String> {
    check_rows(t, tree)?;
    for item in twirls(t, tree) {
        let label = model(t, tree).item(item).label.clone();
        // a toggle before may have moved it out of the view
        let Some(at) = twirl_at(t, tree, item) else { continue };
        let before = is_open(t, tree, item);
        let hit = t.ui.hit_test(at.0, at.1);
        click_twirl(t, at);
        if is_open(t, tree, item) == before {
            return Err(format!("a click on the twirl of {label:?} at {at:?} did not toggle it (hit {hit:?})"));
        }
        // a toggle of another item stops the slide that moved this row:
        // it may now be out of the view, so bring it back
        if twirl_at(t, tree, item).is_none() {
            step_time(t, 0.5);
            t.app.tree_reveal(&mut t.ui, tree, item).unwrap();
            t.update();
            t.update();
        }
        let Some(at) = twirl_at(t, tree, item) else { return Err(format!("the twirl of {label:?} is not on screen after a reveal")) };
        click_twirl(t, at);
        if is_open(t, tree, item) != before {
            return Err(format!("a second click on the twirl of {label:?} at {at:?} did not toggle it back"));
        }
    }
    Ok(())
}

/// Move the clock and run a frame.
fn step_time(t: &mut Test, dt: f64) {
    let now = t.ui.now();
    t.ui.set_time(now + dt);
    t.update();
}

/// One step of a random run.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Click the twirl of the k-th twirl on screen.
    Twirl(usize),
    /// Click the label of the k-th row on screen.
    Select(usize),
    Key(usize),
    Scroll(i32),
    /// Move the clock by this many milliseconds.
    Wait(u32),
}

const KEYS: [Key; 6] = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End];

fn random_steps(rng: &mut Rng, n: usize) -> Vec<Step> {
    (0..n)
        .map(|_| match rng.below(10) {
            0..=2 => Step::Twirl(rng.below(12)),
            3 | 4 => Step::Select(rng.below(12)),
            5 | 6 => Step::Key(rng.below(KEYS.len())),
            7 => Step::Scroll(rng.below(7) as i32 - 3),
            // sometimes the slide ends, sometimes not (it takes 150 ms)
            _ => Step::Wait([5, 30, 80, 160, 400][rng.below(5)]),
        })
        .collect()
}

fn run_step(t: &mut Test, tree: NodeId, s: Step) {
    match s {
        Step::Twirl(k) => {
            let ts = twirls(t, tree);
            if let Some(at) = ts.get(k % ts.len().max(1)).and_then(|&i| twirl_at(t, tree, i)) {
                click_twirl(t, at);
            }
        }
        Step::Select(k) => {
            let rows: Vec<NodeId> = t.app.tree_visible(tree).into_iter().filter_map(|i| t.app.tree_row(tree, i)).collect();
            if let Some(&row) = rows.get(k % rows.len().max(1))
                && let Some(r) = t.ui.screen_rect(row)
            {
                let view = t.ui.screen_rect(tree).unwrap();
                let y = r.y + r.height / 2.0;
                if y > view.y && y < view.y + view.height {
                    click(t, (r.x + r.width * 0.6, y));
                }
            }
        }
        Step::Key(k) => {
            t.ui.focus(Some(tree));
            t.key(KEYS[k].clone());
        }
        Step::Scroll(d) => {
            let (sx, sy) = t.ui.scroll_offset(tree);
            t.ui.set_scroll_offset(tree, sx, (sy + d as f32 * 37.0).max(0.0));
            t.update();
        }
        Step::Wait(ms) => step_time(t, f64::from(ms) / 1000.0),
    }
}

/// Run `steps` in a new tree; after each step every twirl on screen is
/// clicked. The step after which a twirl failed, and why.
fn run(look: Look, steps: &[Step]) -> Option<(usize, String)> {
    let (mut t, tree) = open(look);
    for (n, &s) in steps.iter().enumerate() {
        run_step(&mut t, tree, s);
        if let Err(e) = check_twirls(&mut t, tree) {
            return Some((n, e));
        }
    }
    None
}

/// The shortest run that still fails: drop steps one by one while it fails.
fn shrink(look: Look, mut steps: Vec<Step>) -> Vec<Step> {
    let mut i = 0;
    while i < steps.len() {
        let mut fewer = steps.clone();
        fewer.remove(i);
        if run(look, &fewer).is_some() { steps = fewer } else { i += 1 }
    }
    steps
}

fn assert_runs(look: Look, seeds: std::ops::Range<u64>, len: usize) {
    for seed in seeds {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed + 1).wrapping_mul(0x2545_f491_4f6c_dd1d));
        let steps = random_steps(&mut rng, len);
        if let Some((at, _)) = run(look, &steps) {
            let small = shrink(look, steps[..=at].to_vec());
            let (_, why) = run(look, &small).unwrap();
            panic!("{look:?} seed {seed}: {why}\nthe shortest run: {small:?}");
        }
    }
}

#[test]
fn every_twirl_on_screen_toggles_in_many_shapes() {
    for look in looks() {
        let (mut t, tree) = open(look);
        let what = |s: &str| format!("{look:?} {s}");
        check_twirls(&mut t, tree).map_err(|e| what(&e)).unwrap();
        // open everything at the top: deep and wide rows
        for _ in 0..3 {
            for item in twirls(&t, tree) {
                if !is_open(&t, tree, item)
                    && let Some(at) = twirl_at(&t, tree, item)
                {
                    click(&mut t, at);
                }
            }
            step_time(&mut t, 1.0);
        }
        check_twirls(&mut t, tree).map_err(|e| what(&format!("opened: {e}"))).unwrap();
        // mid-slide: a sibling just opened
        let first = twirls(&t, tree)[0];
        if let Some(at) = twirl_at(&t, tree, first) {
            click(&mut t, at);
        }
        step_time(&mut t, 0.04);
        check_twirls(&mut t, tree).map_err(|e| what(&format!("mid-slide: {e}"))).unwrap();
        // scrolled to the middle and to the end
        step_time(&mut t, 1.0);
        for y in [130.0, 1.0e6] {
            t.ui.set_scroll_offset(tree, 0.0, y);
            t.update();
            check_twirls(&mut t, tree).map_err(|e| what(&format!("scrolled to {y}: {e}"))).unwrap();
        }
    }
}

#[test]
fn the_keyboard_and_the_twirl_open_the_same_rows() {
    let (mut t, tree) = open(PLAIN);
    for _ in 0..30 {
        t.key(Key::Down);
        let Some(item) = model(&t, tree).active() else { continue };
        if model(&t, tree).item(item).children().is_empty() {
            continue;
        }
        let before = is_open(&t, tree, item);
        t.key(if before { Key::Left } else { Key::Right });
        assert_ne!(is_open(&t, tree, item), before, "the key toggles");
        step_time(&mut t, 0.05);
        let at = twirl_at(&t, tree, item).expect("the active row is on screen");
        click(&mut t, at);
        assert_eq!(is_open(&t, tree, item), before, "the twirl toggles back");
    }
}

/// The smallest case of the first bug a user saw: open an item, close it,
/// open it again (each slide ends). The pooled rows that showed its
/// closing rows (which take no pointer while they slide away) show live
/// rows now, and must take clicks.
#[test]
fn rows_that_slid_away_take_clicks_again() {
    let (mut t, tree) = open(PLAIN);
    let small = model(&t, tree).roots()[2];
    for _ in 0..3 {
        let at = twirl_at(&t, tree, small).unwrap();
        click(&mut t, at);
        step_time(&mut t, 1.0);
    }
    assert!(is_open(&t, tree, small));
    check_twirls(&mut t, tree).unwrap();
}

/// The bug a user saw: after a few expands and collapses, some rows could
/// not be opened with the twirl. Two causes: a pooled row that showed a
/// closing row kept `pointer-events: none` when it showed a live row
/// later; and a slide whose last frames had every row in place did not
/// fill the rows again at its end, so a slot kept the row the slide gave
/// it while the usual fill put that row in another slot too: two nodes
/// at one place, and the stale one was never updated again (an old label
/// or arrow over the right row).
#[test]
fn twirls_keep_working_after_random_runs() {
    for look in looks() {
        assert_runs(look, 0..6, 50);
    }
}
