//! A smoke test of the modeler, driven like a user: open a menu and choose
//! an item, type into a number field, drag a panel tab to another area.

mod common;

use common::modeler_app;
use rf_testkit::{css, id, role};

#[test]
fn menus_fields_and_dock_tabs_work_together() {
    let mut app = modeler_app::open("dark", "en", (1600.0, 1000.0));

    // File > Save
    app.click(role("menuitem").name("File"));
    let save = role("menuitem").name("Save Ctrl+S");
    app.expect(&save).visible().enabled();
    app.click(&save);
    app.expect_action("file.save");
    app.expect(&save).hidden();

    // type a location; Enter takes it
    app.fill(id("loc-x"), "2.5");
    app.press("Enter").expect_event("transform.location", "change");
    app.expect(id("loc-x")).value("2.50 m").accessible("spinbutton", "Location");

    // drag the Outliner tab into the middle of the Properties area: it
    // becomes a second tab there
    let outliner = role("tab").name("Outliner");
    let properties = id("properties");
    let areas = app.count(&css("dock-area"));
    app.drag(&outliner, &properties);
    app.settle();
    let dock = &app.app.dock;
    let (o, p) = (app.node(&id("outliner")), app.node(&properties));
    assert_eq!(dock.area_of(&app.ui, o), dock.area_of(&app.ui, p), "one area holds both panels");
    app.expect(&outliner).visible();
    app.expect(role("tab").name("Properties")).visible();
    assert_eq!(app.count(&css("dock-area")), areas - 1, "the Outliner's old area is gone");
    app.expect_no_problems();
}
