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
