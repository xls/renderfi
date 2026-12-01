//! Gap 183: a block-level box (a span with `display: block`, `flex` or
//! `grid`) in the line of a span that is a flex item is as wide as the
//! span, also when the span's text does not wrap (`white-space: nowrap`),
//! as CSS lays out a block in an inline box. Chromium's numbers are in the
//! web probe `block-in-flex-item-span.rfml`.

use renderfi::Ui;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/20px sans-serif">
  <style>.wrap { white-space: normal } .nowrap { white-space: nowrap } .block { display: block } .flex { display: flex } .grid { display: grid } .inline { display: inline }</style>
  <span style="display: inline-flex; width: 200px"><span id="name" class={ws} style="min-width: 0; overflow: hidden">Love Island USA<span id="ep" class={d}>S7 E22</span></span></span>
</body>"#;

fn page(ws: &str, d: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("ws", ws);
    ui.set_data("d", d);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

fn width(ui: &Ui, id: &str) -> f32 {
    ui.layout(ui.find(id).unwrap()).unwrap().rect.width
}

#[test]
fn a_block_in_a_span_that_does_not_wrap_is_as_wide_as_the_span() {
    for ws in ["wrap", "nowrap"] {
        for d in ["block", "flex", "grid"] {
            let ui = page(ws, d);
            let (name, ep) = (width(&ui, "name"), width(&ui, "ep"));
            assert!(name > ep - 0.5 && (name - ep).abs() < 1.0, "{ws} {d}: {name} {ep}");
        }
    }
}

#[test]
fn an_update_equals_a_full_build() {
    let mut ui = page("wrap", "inline");
    for (ws, d) in [("nowrap", "block"), ("nowrap", "inline"), ("wrap", "block"), ("nowrap", "flex")] {
        ui.set_data("ws", ws);
        ui.set_data("d", d);
        ui.update(400.0, 300.0);
        let fresh = page(ws, d);
        for id in ["name", "ep"] {
            assert_eq!(ui.layout(ui.find(id).unwrap()).unwrap().rect, fresh.layout(fresh.find(id).unwrap()).unwrap().rect, "{ws} {d}: {id}");
        }
    }
}
