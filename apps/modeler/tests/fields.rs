//! The Properties panel with the keyboard: Tab goes through Location X, Y
//! and Z, and a number can be typed in each at once, without a click.

mod harness;

use harness::{App, modeler};
use renderfi::schema::PropValue;
use renderfi::{Input, Key, Modifiers, NodeId};
use rf_widgets::number;

const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };

fn key(app: &mut App, key: Key, mods: Modifiers) {
    app.send(Input::Key { key: key.clone(), pressed: true, mods });
    app.send(Input::Key { key, pressed: false, mods });
}

/// Keys and the text they type, as the platform sends them: the text
/// comes only while a field is edited.
fn type_str(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, Key::Char(c), Modifiers::default());
        if app.ui.editing().is_some() {
            app.send(Input::Text(c.to_string()));
        }
    }
}

fn location(app: &App) -> Option<PropValue> {
    app.m.widgets.property_grid(modeler::properties_node(&app.ui)).unwrap().value("location").cloned()
}

/// The number-fields of a vector row.
fn cells(app: &App, id: &str) -> Vec<NodeId> {
    app.m.widgets.property_grid(modeler::properties_node(&app.ui)).unwrap().editors(id).to_vec()
}

/// The number-field that is typed in, and the text in it.
fn typing(app: &App) -> Option<(NodeId, String)> {
    let editor = app.ui.editing().filter(|&e| app.ui.focused() == Some(e))?;
    let field = app.ui.context().node(editor)?.parent?;
    // (the whole text is selected)
    let text = number::editor_text(&app.ui, field)?;
    (app.ui.selection() == Some((editor, 0, text.len()))).then_some((field, text))
}

#[test]
fn tab_goes_through_location_x_y_z_and_typing_sets_them() {
    let mut app = App::new();
    app.turn();
    let loc = cells(&app, "location");
    let rot = cells(&app, "rotation");
    assert_eq!((loc.len(), rot.len()), (3, 3));
    assert_eq!(location(&app), Some(PropValue::Vec3([0.0, 1.25, 0.0])));
    // a click on Location X: type a value there, as before
    let r = app.ui.screen_rect(loc[0]).unwrap_or_else(|| panic!("Location X is not laid out:\n{}", app.ui.dump_tree()));
    app.click(r.x + r.width / 2.0, r.y + r.height / 2.0);
    assert_eq!(typing(&app), Some((loc[0], "0.00".into())));
    type_str(&mut app, "1.5");
    // Tab: the value is kept, and Y is typed in at once
    key(&mut app, Key::Tab, Modifiers::default());
    assert_eq!(location(&app), Some(PropValue::Vec3([1.5, 1.25, 0.0])));
    assert_eq!(typing(&app), Some((loc[1], "1.25".into())));
    type_str(&mut app, "2");
    key(&mut app, Key::Tab, Modifiers::default());
    assert_eq!(typing(&app), Some((loc[2], "0.00".into())));
    type_str(&mut app, "-3");
    key(&mut app, Key::Tab, Modifiers::default());
    assert_eq!(location(&app), Some(PropValue::Vec3([1.5, 2.0, -3.0])));
    // one Tab stop for each field: the next one is Rotation X
    assert_eq!(typing(&app).map(|t| t.0), Some(rot[0]));
    // Shift+Tab goes back the same way
    key(&mut app, Key::Tab, SHIFT);
    assert_eq!(typing(&app), Some((loc[2], "-3.00".into())));
    key(&mut app, Key::Tab, SHIFT);
    assert_eq!(typing(&app), Some((loc[1], "2.00".into())));
    type_str(&mut app, "7");
    // Enter keeps the number; the field has the focus
    key(&mut app, Key::Enter, Modifiers::default());
    assert_eq!(location(&app), Some(PropValue::Vec3([1.5, 7.0, -3.0])));
    assert_eq!((app.ui.focused(), app.ui.editing()), (Some(loc[1]), None));
    // typing on the focused field starts a new number; Escape throws it away
    type_str(&mut app, "99");
    assert_eq!(number::editor_text(&app.ui, loc[1]).as_deref(), Some("99"));
    key(&mut app, Key::Escape, Modifiers::default());
    assert_eq!(location(&app), Some(PropValue::Vec3([1.5, 7.0, -3.0])));
    type_str(&mut app, "8");
    key(&mut app, Key::Tab, Modifiers::default());
    assert_eq!(location(&app), Some(PropValue::Vec3([1.5, 8.0, -3.0])));
    assert_eq!(typing(&app), Some((loc[2], "-3.00".into())));
}
