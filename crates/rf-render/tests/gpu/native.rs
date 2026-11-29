//! Native widgets on the GPU: what a widget paints is ordinary display-list
//! commands, so the GPU and fatmap must draw the same picture.
//! Skipped (with a note) on machines without a GPU for the backend.
//!
//! Shared by the GPU backends: `crates/rf-vulkan/tests` and
//! `crates/rf-metal/tests` include this file. `crate::backend` names the
//! renderer under test.

mod common;
#[path = "../../../../examples/nodegraph/demo.rs"]
mod demo;

use common::{Limits, compare, renderer};
use renderfi::native::{NativeWidget, Painter, Rect, WidgetCx};
use renderfi::{Input, Modifiers, PointerButton, Ui};

/// Every kind of painter call, also through transforms.
struct Shapes;

impl NativeWidget for Shapes {
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        p.gradient_rect(Rect::new(0.0, 0.0, s.width, s.height), 8.0, 0xFF2A_3038, 0xFF16_1A1F);
        let mut text = cx.text_style();
        for (i, zoom) in [1.0f32, 1.5, 0.75].into_iter().enumerate() {
            p.push_translate(10.0 + i as f32 * 130.0, 12.0);
            p.push_scale(zoom);
            p.rounded_rect(Rect::new(0.0, 0.0, 70.0, 40.0), 6.0, 0xFF3D_7BE0);
            p.border(Rect::new(0.0, 0.0, 70.0, 40.0), 6.0, 2.0, 0xFFE8_E8E8);
            p.rect(Rect::new(8.0, 28.0, 54.0, 4.0), 0xC0FF_D060);
            text.color = 0xFFFF_FFFF;
            p.text("Zoom", &text, 8.0, 6.0);
            p.pop_transform();
            p.pop_transform();
        }
        p.push_clip(Rect::new(10.0, 90.0, 120.0, 40.0), 10.0);
        for i in 0..12 {
            p.rect(Rect::new(i as f32 * 12.0, 84.0, 8.0, 60.0), 0xFF40_C080);
        }
        p.pop_clip();
        p.shadow(Rect::new(160.0, 96.0, 80.0, 30.0), 6.0, 8.0, 0xA000_0000);
        p.rounded_rect(Rect::new(160.0, 94.0, 80.0, 30.0), 6.0, 0xFF50_5866);
        p.line(260.0, 95.0, 380.0, 130.0, 0xFFFF_8040, 3.0);
    }
}

#[test]
fn a_native_widget_looks_the_same_on_gpu_and_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = Ui::with_threads(0);
    ui.register_native("shapes", "box", Vec::new(), &[], |_| Box::new(Shapes)).unwrap();
    let root = ui
        .load_markup(r#"<box style="padding: 16; background-color: #101214; color: #d0d4da; font-size: 13; flex-direction: column; gap: 8"><text>Native</text><shapes style="height: 150; opacity: 0.9"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    for (name, scale) in [("native-shapes", 1.0f32), ("native-shapes-2x", 2.0)] {
        ui.set_pixel_scale(scale);
        let (list, fonts) = ui.prepare_frame(440.0, 220.0);
        let (list, fonts) = (list.clone(), fonts.clone());
        // text and curved edges differ a little, as in the other tests
        compare(&mut gpu, name, &list, &fonts, (440.0 * scale) as u32, (220.0 * scale) as u32, scale, Limits { exact: 2, edge_fraction: 0.012, worst: 40 });
    }
}

#[test]
fn the_node_graph_looks_the_same_on_gpu_and_cpu() {
    let Some(mut gpu) = renderer() else { return };
    let mut ui = Ui::with_threads(0);
    let graph = demo::load(&mut ui);
    ui.update(960.0, 560.0);
    // pull a wire out of a port, so the picture has a loose wire too
    let port = ui.select("#image node-port[name=color]").unwrap()[0];
    let r = ui.screen_rect(port).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let _ = graph;
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: x + 60.0, y: y + 80.0 });
    let (list, fonts) = ui.prepare_frame(960.0, 560.0);
    let (list, fonts) = (list.clone(), fonts.clone());
    let d = compare(&mut gpu, "native-nodegraph", &list, &fonts, 960, 560, 1.0, Limits { exact: 2, edge_fraction: 0.012, worst: 40 });
    assert!(d.pixels > 0);
}

/// A node dragged frame by frame, nodes moved with the arrow keys, a wire
/// pulled and the view panned:
///
/// - the dragged node is drawn where it is now in every frame (a pixel of
///   its body is where its screen place says);
/// - the renderer that keeps the instances of unchanged pieces and draws
///   only the damage shows the same pixels as one that draws every frame
///   in full. (A node is moved by its widget, not by a layout: its piece
///   and the wires at it must be drawn again where they are now, and the
///   damage must cover where they were.)
/// - while a node or a wire is dragged, a frame draws a small part of the
///   picture: the wires that follow the pointer are paths made for one
///   frame, and they damage their old and new boxes, not the whole target.
#[test]
fn a_node_graph_drag_is_drawn_where_the_nodes_are_and_kept_frames_match_full_frames() {
    let (Some(mut kept), Some(mut full)) = (renderer(), renderer()) else { return };
    kept.set_keep(true);
    full.set_keep(false);
    let (w, h) = (960u32, 560u32);
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    demo::load(&mut ui);
    ui.update(w as f32, h as f32);
    let mid = |ui: &Ui, sel: &str| {
        let r = ui.screen_rect(ui.select(sel).unwrap()[0]).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    let title = |ui: &Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        (r.x + 30.0, r.y + 8.0)
    };
    // a point in the bottom padding of a node's body
    let body = |ui: &Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        ((r.x + 16.0) as usize, (r.y + r.height - 4.0) as usize)
    };
    let (mut frames, mut partial, mut kept_instances, mut worst) = (0, 0, 0, 0.0f64);
    // draw a frame with both renderers and compare; `node`: its body is drawn where it is
    let mut draw = |ui: &mut Ui, what: &str, node: Option<&str>, look: &mut Option<u32>| -> f64 {
        ui.set_time(frames as f64 / 60.0);
        ui.update(w as f32, h as f32);
        let at = node.map(|id| body(ui, id));
        let (list, fonts) = ui.prepare_frame(w as f32, h as f32);
        let a = kept.render_to_surface(list, fonts, w, h, 1.0, 0xFF16_181D).unwrap();
        let stats = kept.stats();
        let b = full.render_to_surface(list, fonts, w, h, 1.0, 0xFF16_181D).unwrap();
        frames += 1;
        partial += (stats.drawn_pixels < w as u64 * h as u64) as usize;
        kept_instances += stats.build.kept_instances;
        let (pa, pb): (Vec<u32>, Vec<u32>) = (a.rows().flatten().copied().collect(), b.rows().flatten().copied().collect());
        let save = || {
            let dir = common::out_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let name = |kind: &str| dir.join(format!("nodegraph-drag-{}-{kind}.png", crate::backend::FILE));
            a.save(&name("kept")).unwrap();
            b.save(&name("full")).unwrap();
            dir
        };
        if let Some(first) = pa.iter().zip(&pb).position(|(x, y)| x != y) {
            let differ = pa.iter().zip(&pb).filter(|(x, y)| x != y).count();
            let dir = save();
            panic!("{what}: {differ} pixels differ between the kept frame and the full frame, the first at {},{}; pictures in {}", first % w as usize, first / w as usize, dir.display());
        }
        if let Some((x, y)) = at {
            let px = pa[y * w as usize + x];
            let want = *look.get_or_insert(px);
            if px != want {
                let dir = save();
                panic!("{what}: the node's body at {x},{y} is {px:08x}, not {want:08x}: it is not drawn where it is; pictures in {}", dir.display());
            }
        }
        stats.drawn_pixels as f64 / (w as u64 * h as u64) as f64
    };
    type Path = Box<dyn Fn(&Ui) -> ((f32, f32), (f32, f32))>;
    // (what, the node that moves, from and to): a node, the node with two
    // wires, a new wire, a pan
    let drags: [(&str, Option<&str>, Path); 4] = [
        ("drag noise", Some("noise"), Box::new(move |ui| (title(ui, "noise"), (title(ui, "noise").0 + 120.0, title(ui, "noise").1 + 90.0)))),
        ("drag mix", Some("mix"), Box::new(move |ui| (title(ui, "mix"), (title(ui, "mix").0 - 80.0, title(ui, "mix").1 + 60.0)))),
        ("pull a wire", None, Box::new(move |ui| (mid(ui, "#image node-port[name=color]"), mid(ui, "#out node-port")))),
        ("pan", None, Box::new(|_| ((900.0, 520.0), (760.0, 470.0)))),
    ];
    for (what, node, path) in &drags {
        let (from, to) = path(&ui);
        // the color of the body of the node that moves, from the first frame
        let mut look = None;
        draw(&mut ui, what, *node, &mut look);
        ui.input(Input::PointerMove { x: from.0, y: from.1 });
        ui.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods: Modifiers::default() });
        for step in 0..=10 {
            let k = step as f32 / 10.0;
            let (x, y) = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
            if step == 10 {
                ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
            } else if step > 0 {
                ui.input(Input::PointerMove { x, y });
            }
            let drawn = draw(&mut ui, &format!("{what}, step {step}"), *node, &mut look);
            // The share of the picture a frame of the drag may draw again:
            // the old and new boxes of the dragged node and of the wires that
            // follow it. (The first move also selects the node, raises it and
            // takes its wires out of the path of the others; a pan moves the
            // grid, so all of the graph is new.)
            let budget = match *what {
                "pull a wire" => 0.15,
                "pan" => 1.0,
                _ if step < 2 => 1.0,
                _ => 0.35,
            };
            if (1..10).contains(&step) && budget < 1.0 {
                assert!(drawn <= budget, "{what}, step {step}: {:.1}% of the picture was drawn again, the budget is {:.1}%", drawn * 100.0, budget * 100.0);
                worst = worst.max(drawn);
            }
        }
    }
    println!("{}: a drag frame draws at most {:.1}% of the picture again", crate::backend::NAME, worst * 100.0);
    // the arrow keys move the selected node (mix, from its drag): its wires
    // are not pulled live, so these frames draw only their damage
    let mut look = None;
    for step in 0..6 {
        let key = if step % 2 == 0 { renderfi::Key::Down } else { renderfi::Key::Left };
        ui.input(Input::Key { key, pressed: true, mods: Modifiers::default() });
        draw(&mut ui, &format!("key {step}"), Some("mix"), &mut look);
    }
    // the test must test something: instances kept from the frame before,
    // and frames that drew only their damage
    assert!(kept_instances > 0, "no instance was kept");
    assert!(partial >= 30, "only {partial} of {frames} frames drew a part of the picture");
}
