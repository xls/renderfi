//! The components example (examples/components) loads without problems,
//! and its cards send their actions with the card as the node.

#[path = "../../../examples/components/demo.rs"]
mod demo;

use renderfi::{Input, Modifiers, PointerButton, Ui};

fn click(ui: &mut Ui, selector: &str) -> Vec<String> {
    let node = ui.select(selector).unwrap()[0];
    let r = ui.layout(node).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    actions.iter().filter_map(|a| demo::action(ui, a)).collect()
}

#[test]
fn the_cards_example_works() {
    let mut ui = Ui::with_threads(1);
    demo::open(&mut ui);
    ui.update(640.0, 300.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(ui.select("card").unwrap().len(), 3);
    assert_eq!(ui.component_instance_count(), 3 + 4, "three cards, four badges");
    // Earth's own badge went to the actions slot, before the card's Visit badge
    assert_eq!(click(&mut ui, "#earth badge"), ["photos"]);
    assert_eq!(click(&mut ui, "#mars badge"), ["visit Mars"]);
    let mars = ui.find("mars").unwrap();
    assert!(ui.has_class(mars, "chosen"));
    // the subtitle part is styled by the page
    let sub = ui.component_part(mars, "subtitle").unwrap();
    assert_eq!(ui.layout(sub).unwrap().style.text.color, 0xFFA0_B4D0);
    assert_eq!(ui.shown_text(sub), "The red planet · 2 moons");
}
