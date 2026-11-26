//! Measures the tree-view with 100,000 items ten levels deep, headless.
//!
//!   cargo run --release -p rf-widgets --example tree_bench
//!
//! Each step is the input (or property change), `Widgets::frame`,
//! `Ui::update` and a new display list, like one frame of an app.

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_widgets::Widgets;
use rf_widgets::tree_view::{ItemId, Toggle, TreeModel};
use std::time::Instant;

const W: f32 = 400.0;
const H: f32 = 800.0;
const ITEMS: usize = 100_000;

/// One frame: let the widgets react, lay out and paint.
fn frame(ui: &mut Ui, w: &mut Widgets) {
    w.frame(ui);
    ui.update(W, H);
    w.frame(ui);
    ui.display_list();
}

/// Microseconds per call of `f`, over `n` calls.
fn time(n: usize, mut f: impl FnMut(usize)) -> f64 {
    let t = Instant::now();
    for i in 0..n {
        f(i);
    }
    t.elapsed().as_secs_f64() * 1e6 / n as f64
}

fn main() {
    let mut ui = Ui::with_threads(1);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let root = ui.load_markup(r#"<box style="padding: 4; flex-direction: column"><box on-click="pad" style="height: 20"/><tree-view id="tree" style="flex-grow: 1" on-change="sel"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let mut w = Widgets::new(&mut ui).unwrap();
    let tree = ui.find("tree").unwrap();

    // 100,000 items: ten chains ten levels deep, the rest spread under them
    let t = Instant::now();
    let mut m = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
    let mut parents: Vec<Option<ItemId>> = vec![None];
    for i in 0..ITEMS {
        let p = parents[i % parents.len()];
        let id = m.add(p, format!("Item {i}"));
        m.set_expanded(id, true);
        if parents.len() < 10 {
            parents.push(Some(id));
        }
    }
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    w.set_tree_model(&mut ui, tree, m).unwrap();
    frame(&mut ui, &mut w);
    let first_ms = t.elapsed().as_secs_f64() * 1e3;
    let nodes = ui.context().tree().len();
    println!("{ITEMS} items: model built in {build_ms:.1} ms, first frame (flatten + rows) {first_ms:.2} ms");
    println!("visible rows: {}, row nodes: {}, all nodes in the UI: {nodes}", w.tree_visible(tree).len(), w.tree_row_nodes(tree));

    // scrolling: one wheel step (60 px) per frame, down and back up
    let us = time(400, |i| {
        let dy = if (i / 200) % 2 == 0 { 60.0 } else { -60.0 };
        ui.input(Input::PointerMove { x: 100.0, y: 100.0 });
        w.input(&mut ui, Input::Wheel { dx: 0.0, dy });
        frame(&mut ui, &mut w);
    });
    println!("scroll step (60 px): {us:.1} us");
    let us = time(100, |i| {
        let y = (i * 7919 % ITEMS) as f32 * 20.0;
        ui.set_scroll_offset(tree, 0.0, y);
        frame(&mut ui, &mut w);
    });
    println!("scroll jump (anywhere): {us:.1} us");
    ui.set_scroll_offset(tree, 0.0, 0.0);
    frame(&mut ui, &mut w);

    // selecting with clicks and keys; first a click on a plain box, to
    // see what any click costs (hover, :active, focus, restyle)
    let click = |ui: &mut Ui, w: &mut Widgets, y: f32| {
        w.input(ui, Input::PointerDown { x: 350.0, y, button: PointerButton::Primary, mods: Modifiers::default() });
        w.input(ui, Input::PointerUp { x: 350.0, y, button: PointerButton::Primary });
    };
    let us = time(200, |i| {
        ui.set_time(i as f64);
        click(&mut ui, &mut w, 10.0);
        frame(&mut ui, &mut w);
    });
    println!("click on a plain box (baseline): {us:.1} us");
    let us = time(200, |i| {
        let y = 34.0 + (i % 30) as f32 * 20.0;
        ui.set_time(i as f64);
        click(&mut ui, &mut w, y);
        frame(&mut ui, &mut w);
    });
    println!("click select: {us:.1} us");
    let us = time(200, |i| {
        let key = if (i / 100) % 2 == 0 { Key::Down } else { Key::Up };
        w.input(&mut ui, Input::Key { key, pressed: true, mods: Modifiers::default() });
        frame(&mut ui, &mut w);
    });
    println!("key down/up: {us:.1} us");

    // collapse and expand the first item (all 100,000 rows are inside it
    // or after it)
    ui.focus(Some(tree));
    w.input(&mut ui, Input::Key { key: Key::Home, pressed: true, mods: Modifiers::default() });
    frame(&mut ui, &mut w);
    let all = w.tree_visible(tree).len();
    w.input(&mut ui, Input::Key { key: Key::Left, pressed: true, mods: Modifiers::default() });
    frame(&mut ui, &mut w);
    let inside = all - w.tree_visible(tree).len();
    let us = time(50, |i| {
        let key = if i % 2 == 0 { Key::Right } else { Key::Left };
        w.input(&mut ui, Input::Key { key, pressed: true, mods: Modifiers::default() });
        frame(&mut ui, &mut w);
    });
    println!("expand / collapse the first item ({inside} of {all} rows inside it): {us:.0} us");

    // filter
    let us = time(20, |i| {
        let text = if i % 2 == 0 { "item 9999" } else { "" };
        ui.set(tree, "filter", text).unwrap();
        frame(&mut ui, &mut w);
    });
    println!("filter on / off: {us:.0} us");
    ui.set(tree, "filter", "item 9999").unwrap();
    frame(&mut ui, &mut w);
    println!("  'item 9999' shows {} rows", w.tree_visible(tree).len());

    // an idle frame
    let us = time(1000, |_| frame(&mut ui, &mut w));
    println!("idle frame: {us:.2} us");
}
