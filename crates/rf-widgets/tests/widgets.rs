//! Widget tests. Everything runs headless: load markup, feed input events,
//! update, and look at properties, actions, layout rects and dumps.

use renderfi::{Input, Key, Modifiers, PointerButton, Value};
use rf_widgets::{check, color, number, select, slider};

mod common;
use common::{H, Test, W, WidgetTest};
use rf_testkit::{css, id, role, text};

const FORM: &str = r##"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <menu-bar id="bar">
    <menu id="file" title="File">
      <menu-item on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-separator/>
      <menu-item on-click="file.off" disabled>Off</menu-item>
      <menu-item on-click="file.quit">Quit</menu-item>
    </menu>
    <menu id="edit" title="Edit">
      <menu-item on-click="edit.undo">Undo</menu-item>
      <menu-item on-click="edit.snap" checked>Snap</menu-item>
    </menu>
  </menu-bar>
  <select id="sel" value="b" on-change="sel" style="width: 120">
    <option value="a">Alpha</option><option value="b">Beta</option><option value="c">Gamma</option>
  </select>
  <checkbox id="cb" on-change="cb">Check me</checkbox>
  <toggle id="tg" checked on-change="tg"/>
  <slider id="sl" min="0" max="100" step="10" value="50" on-change="sl" style="width: 214"/>
  <number-field id="nf" value="1" step="0.1" precision="2" min="0" max="10" on-change="nf" style="width: 120"/>
  <color-picker id="cp" value="#ff0000" on-change="cp" style="width: 40"/>
  <button id="btn" tooltip="Help text" on-click="btn" style="width: 50; height: 20"/>
  <box id="area" on-press="area.press" style="width: 300; height: 100"/>
  <context-menu id="ctx"><menu-item on-click="ctx.a">Add</menu-item><menu-item on-click="ctx.b">Delete</menu-item></context-menu>
</box>"##;

// ---- accessibility ------------------------------------------------------------

#[test]
fn widgets_have_roles_states_and_values() {
    let t = Test::open(FORM);
    // (text widths keep their fractions, in 1/64 px)
    let want = "\
group [0 0 800x600]
  menubar [10 10 78.078125x22]
    menuitem \"File\" [10 10 36.796875x22] (click)
    menuitem \"Edit\" [48.796875 10 39.28125x22] (click)
  combobox \"Beta\" [10 40 120x22] (click)
  checkbox \"Check me\" [10 70 79.640625x20] unchecked (click)
  switch [10 98 26x20] checked (click)
  slider value=\"50\" [10 126 214x14] (drag)
  spinbutton value=\"1.00\" [10 148 120x20] (click, drag)
  button value=\"#ff0000\" [10 176 40x20] (click)
  button [10 204 50x20] (click)
";
    // hidden menu items and options are not in the tree; parts are not either
    assert_eq!(t.ui.dump_accessibility(), want);
}

#[test]
fn type_defaults_stay_off_the_nodes() {
    let t = Test::open(FORM);
    let dump = t.ui.dump_tree();
    // handlers, cursors, roles and pointer-events come from the widget types
    for prop in ["cursor=", "role=", "pointer-events=", "on-click=\"widget", "on-key=", "on-hover="] {
        assert!(!dump.contains(prop), "{prop} in\n{dump}");
    }
}

#[test]
fn popup_roles() {
    let mut t = Test::open(FORM);
    t.click(id("sel"));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("\n  listbox ") && dump.contains("focused (dismiss)"), "{dump}");
    assert!(dump.contains("    option \"Beta\" [15 89 110x22] checked (click)\n    option \"Gamma\""), "{dump}");
    t.click(id("file"));
    let dump = t.ui.dump_accessibility();
    // the menu is named by its title; a row by its text and shortcut
    // (the menu lies in the menu-bar, in the top layer)
    assert!(dump.contains("\n    menu \"File\" ") && dump.contains("menuitem \"New Ctrl+N\""), "{dump}");
}

#[test]
fn a_typed_number_is_a_textbox_in_the_spinbutton() {
    let mut t = Test::open(FORM);
    t.click(id("nf"));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("  spinbutton value=\"1.00\" [10 148 120x20] (click, drag)\n    textbox value=\"1.00\" [11 151 118x14] focused (edit)\n"), "{dump}");
}

// ---- focus and keys -----------------------------------------------------------

#[test]
fn tab_moves_through_the_widgets_and_keys_follow() {
    let mut t = Test::open(FORM);
    let tab = |t: &mut Test, n: usize| (0..n).for_each(|_| _ = t.key(Key::Tab));
    // menus, then the select: keys go to the focused widget
    tab(&mut t, 3);
    assert_eq!(t.ui.focused(), Some(t.by_id("sel")));
    assert_eq!(Test::names(&t.key(Key::Down)), ["sel/change"]);
    tab(&mut t, 1);
    assert_eq!(t.ui.focused(), Some(t.by_id("cb")));
    assert_eq!(Test::names(&t.key(Key::Char(' '))), ["cb/change"]);
    // Shift+Tab goes back
    t.key_with(Key::Tab, Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(t.ui.focused(), Some(t.by_id("sel")));
    // the public key() takes the same path
    let sel = t.by_id("sel");
    assert!(t.app.key(&mut t.ui, &Key::Up));
    assert_eq!(select::value(&t.ui, sel), "b");
    // Tab does not stop on the arrows of a number-field; its text field
    // takes the keyboard, and the two are one stop
    tab(&mut t, 4);
    assert_eq!(t.ui.focused().and_then(|f| t.ui.tab_stop(f)), Some(t.by_id("nf")));
    assert_eq!(number::editor_text(&t.ui, t.by_id("nf")).as_deref(), Some("1.00"));
    tab(&mut t, 1);
    assert_eq!(t.ui.focused(), Some(t.by_id("cp")));
}

#[test]
fn a_popup_takes_the_focus_and_gives_it_back() {
    let mut t = Test::open(FORM);
    let sel = t.by_id("sel");
    t.click(id("sel"));
    assert_eq!(t.ui.focused(), t.popup());
    t.key(Key::Down);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["sel/change"]);
    assert_eq!(t.ui.focused(), Some(sel));
    // a context menu gives it back to what had it
    let ctx = t.by_id("ctx");
    t.app.open_context_menu(&mut t.ui, ctx, 400.0, 300.0).unwrap();
    t.update();
    assert_eq!(t.ui.focused(), t.popup());
    t.key(Key::Escape);
    assert!(t.popup().is_none());
    assert_eq!(t.ui.focused(), Some(sel));
}

// ---- select ---------------------------------------------------------------------

#[test]
fn select_shows_value_and_chooses_from_popup() {
    let mut t = Test::open(FORM);
    let sel = t.by_id("sel");
    assert!(t.ui.dump_tree().contains("text=\"Beta\""));
    assert_eq!((select::value(&t.ui, sel), select::index(&t.ui, sel)), ("b".into(), Some(1)));

    assert!(t.click(id("sel")).is_empty());
    assert_eq!(t.row_texts(), ["Alpha", "Beta", "Gamma"]);
    // the current option is checked and highlighted; the popup is under the select
    let rows = t.rows();
    assert_eq!(t.ui.get(rows[1], "checked"), Ok(Value::Bool(true)));
    assert!(t.ui.has_class(rows[1], "highlight"));
    let (s, p) = (t.rect_of(sel), t.rect_of(t.popup().unwrap()));
    assert_eq!((p.x, p.y), (s.x, s.y + s.height));
    assert!(p.width >= s.width);
    assert!(t.ui.has_class(sel, "open"));

    let actions = t.click(role("option").name("Gamma"));
    assert_eq!(actions.names(), ["sel/change"]);
    assert_eq!(actions[0].node, sel);
    assert_eq!((select::value(&t.ui, sel), select::index(&t.ui, sel)), ("c".into(), Some(2)));
    assert!(t.popup().is_none() && !t.ui.has_class(sel, "open"));
    assert!(t.ui.dump_tree().contains("text=\"Gamma\""));
}

/// `:open` matches a select, a menu and a color picker while their popup
/// is open, as for `<select>` in a browser; the class `.open` is not
/// needed. The owner also says `expanded` (what a screen reader hears).
#[test]
fn open_matches_a_widget_while_its_popup_is_open() {
    let mut t = Test::open(FORM);
    t.ui.set_stylesheet("page", "select:open, menu:open, color-picker:open { opacity: 0.5 }").unwrap();
    t.frame();
    let opacity = |t: &Test, n| t.ui.layout(n).unwrap().style.paint.opacity;
    for name in ["sel", "file", "cp"] {
        let n = t.by_id(name);
        assert_eq!(opacity(&t, n), 1.0, "{name}: closed");
        t.click(id(name));
        assert!(t.popup().is_some(), "{name}: the popup is open");
        assert_eq!(opacity(&t, n), 0.5, "{name}: :open");
        assert_eq!(t.ui.get(n, "expanded"), Ok(Value::Atom(renderfi::atoms::TRUE)));
        t.key(Key::Escape);
        assert!(t.popup().is_none());
        t.frame();
        assert_eq!(opacity(&t, n), 1.0, "{name}: closed again");
        assert_eq!(t.ui.get(n, "expanded"), Ok(Value::Atom(renderfi::atoms::FALSE)));
    }
}

#[test]
fn the_pointer_moves_the_one_highlight_of_a_select_popup() {
    // as in macOS, Windows and browsers: one row is lit; the chosen row
    // keeps only its check mark when the pointer is on another row
    let mut t = Test::open(FORM);
    t.click(id("sel"));
    let rows = t.rows();
    assert!(t.ui.has_class(rows[1], "highlight"));
    t.hover(role("option").name("Gamma"));
    let lit: Vec<bool> = rows.iter().map(|&r| t.ui.has_class(r, "highlight")).collect();
    assert_eq!(lit, [false, false, true]);
    assert_eq!(t.ui.get(rows[1], "checked"), Ok(Value::Bool(true)));
    // the arrow keys go on from the row under the pointer
    t.key(Key::Up);
    assert!(t.ui.has_class(rows[1], "highlight") && !t.ui.has_class(rows[2], "highlight"));
}

#[test]
fn select_popup_closes_by_outside_press_escape_and_own_button() {
    let mut t = Test::open(FORM);
    let sel = t.by_id("sel");
    t.click(id("sel"));
    assert!(t.popup().is_some());
    assert!(t.click(t.outside()).is_empty());
    assert!(t.popup().is_none());

    t.click(id("sel"));
    t.key(Key::Escape);
    assert!(t.popup().is_none());

    // a click on the select closes its open list and does not open it again
    t.click(id("sel"));
    t.click(id("sel"));
    assert!(t.popup().is_none());
    t.click(id("sel"));
    assert!(t.popup().is_some());
    assert_eq!(select::value(&t.ui, sel), "b");
}

#[test]
fn select_keyboard() {
    let mut t = Test::open(FORM);
    let sel = t.by_id("sel");
    // focus it (the click opens the list), close the list
    t.click(id("sel"));
    t.key(Key::Escape);
    // closed: Up/Down change the value directly
    assert_eq!(Test::names(&t.key(Key::Down)), ["sel/change"]);
    assert_eq!(select::value(&t.ui, sel), "c");
    assert!(t.key(Key::Down).is_empty(), "already the last option");
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(select::value(&t.ui, sel), "a");
    // Enter opens, Down moves the highlight, Enter chooses
    t.key(Key::Enter);
    assert!(t.popup().is_some());
    t.key(Key::Down);
    t.key(Key::Down);
    assert!(t.ui.has_class(t.rows()[2], "highlight"));
    assert_eq!(Test::names(&t.key(Key::Enter)), ["sel/change"]);
    assert_eq!(select::value(&t.ui, sel), "c");
    assert!(t.popup().is_none());
}

#[test]
fn select_flips_above_without_room() {
    let mut t = Test::open(
        r#"<box style="flex-direction: column; justify-content: flex-end; padding: 10">
             <select id="sel" value="a" style="width: 100">
               <option value="a">A</option><option value="b">B</option><option value="c">C</option>
             </select>
           </box>"#,
    );
    t.click(id("sel"));
    let (s, p) = (t.rect_of(t.by_id("sel")), t.rect_of(t.popup().unwrap()));
    assert!(s.y + s.height + p.height > H);
    assert_eq!(p.y + p.height, s.y, "the list sits on top of the select");
}

#[test]
fn select_options_from_data_list_and_binding() {
    let mut t = Test::open(
        r#"<box style="padding: 10">
             <select id="sel" value={view.mode} on-change="mode" style="width: 100">
               <repeat each={modes}><option value={item.id} text={item.name}/></repeat>
             </select>
           </box>"#,
    );
    let sel = t.by_id("sel");
    t.ui.set_list("modes", vec![renderfi::Row::new("1").with("id", "solid").with("name", "Solid"), renderfi::Row::new("2").with("id", "wire").with("name", "Wire")]);
    t.ui.set_data("view.mode", "wire");
    t.update();
    assert_eq!(select::index(&t.ui, sel), Some(1));
    assert!(t.ui.dump_tree().contains("text=\"Wire\""), "{}", t.ui.dump_tree());
    t.click(id("sel"));
    assert_eq!(t.row_texts(), ["Solid", "Wire"]);
}

// ---- menus ------------------------------------------------------------------------

#[test]
fn menu_opens_switches_on_hover_and_chooses() {
    let mut t = Test::open(FORM);
    let (file, edit) = (t.by_id("file"), t.by_id("edit"));
    t.click(id("file"));
    // separators are not rows; shortcut text is shown
    assert_eq!(t.row_texts(), ["New", "Off", "Quit"]);
    t.expect(text("Ctrl+N")).visible();
    assert!(t.ui.has_class(file, "open"));
    // hovering the next menu of the bar opens it
    t.hover(id("edit"));
    assert!(t.ui.has_class(edit, "open") && !t.ui.has_class(file, "open"));
    assert_eq!(t.row_texts(), ["Undo", "Snap"]);
    // a checked item shows its mark
    t.expect(role("menuitem").name("Snap")).checked();
    t.click(role("menuitem").name("Undo")).expect_event("edit.undo", "click");
    assert!(t.popup().is_none());
    t.expect(css(".menu-popup")).count(0);
    // without an open menu, hovering does not open one
    t.hover(id("file"));
    assert!(t.popup().is_none());
}

#[test]
fn menu_disabled_item_and_keyboard() {
    let mut t = Test::open(FORM);
    t.click(id("file"));
    // the disabled row takes no click
    t.expect(role("menuitem").name("Off")).disabled();
    assert!(t.click(t.center_of(t.rows()[1])).is_empty());
    assert!(t.popup().is_some());
    // Down skips the disabled row
    t.key(Key::Down);
    t.key(Key::Down);
    assert!(t.ui.has_class(t.rows()[2], "highlight"));
    // Right goes to the next menu
    t.key(Key::Right);
    assert!(t.ui.has_class(t.by_id("edit"), "open"));
    t.key(Key::Left);
    assert!(t.ui.has_class(t.by_id("file"), "open"));
    t.key(Key::Down);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["file.new/click"]);
    // Escape closes
    t.click(id("file"));
    t.key(Key::Escape);
    assert!(t.popup().is_none());
}

#[test]
fn context_menu_on_right_click() {
    let mut t = Test::open(FORM);
    let (x, y) = t.at("area");
    let actions = t.mouse_down_with((x, y), PointerButton::Secondary, Modifiers::default());
    let press = actions.iter().find(|a| &*a.name == "area.press").expect("press action");
    assert_eq!(press.button, PointerButton::Secondary, "right button");
    let ctx = t.by_id("ctx");
    t.app.open_context_menu(&mut t.ui, ctx, press.x, press.y).unwrap();
    t.update();
    let p = t.rect_of(t.popup().unwrap());
    assert_eq!((p.x, p.y), (x.round(), y.round()));
    assert_eq!(t.row_texts(), ["Add", "Delete"]);
    assert_eq!(Test::names(&t.click(t.center_of(t.rows()[1]))), ["ctx.b/click"]);
    // near the window corner it opens to the left and up
    t.app.open_context_menu(&mut t.ui, ctx, W - 5.0, H - 5.0).unwrap();
    t.update();
    let p = t.rect_of(t.popup().unwrap());
    assert!(p.x + p.width <= W && p.y + p.height <= H, "{p:?}");
    let area = t.by_id("area");
    assert!(t.app.open_context_menu(&mut t.ui, area, 0.0, 0.0).is_err());
}

// ---- checkbox and toggle --------------------------------------------------------

#[test]
fn checkbox_and_toggle() {
    let mut t = Test::open(FORM);
    let (cb, tg) = (t.by_id("cb"), t.by_id("tg"));
    assert!(!check::checked(&t.ui, cb) && check::checked(&t.ui, tg));
    assert_eq!(Test::names(&t.click(id("cb"))), ["cb/change"]);
    assert!(check::checked(&t.ui, cb));
    // Space and Enter flip the focused one
    t.key(Key::Char(' '));
    assert!(!check::checked(&t.ui, cb));
    t.key(Key::Enter);
    assert!(check::checked(&t.ui, cb));
    assert_eq!(Test::names(&t.click(id("tg"))), ["tg/change"]);
    assert!(!check::checked(&t.ui, tg));
    // the knob moves with :checked (CSS), so the layout follows the state
    let knob_x = |t: &Test| {
        let track = t.ui.context().node(tg).unwrap().children[0];
        t.rect_of(t.ui.context().node(track).unwrap().children[0]).x - t.rect_of(track).x
    };
    t.ui.set_time(1.0); // past the transition
    t.update();
    assert_eq!(knob_x(&t), 1.0);
    check::set_checked(&mut t.ui, tg, true).unwrap();
    t.update();
    t.ui.set_time(2.0); // past the transition that started now
    t.update();
    assert_eq!(knob_x(&t), 13.0);
}

// ---- slider -------------------------------------------------------------------------

#[test]
fn slider_click_drag_and_keys() {
    let mut t = Test::open(FORM);
    let sl = t.by_id("sl");
    let r = t.rect_of(sl);
    // 214 px wide with a 14 px thumb: 200 px of travel
    let x_of = |v: f32| r.x + 7.0 + v / 100.0 * 200.0;
    // the thumb shows the value
    let thumb = |t: &Test| t.rect_of(t.ui.context().node(t.ui.context().node(sl).unwrap().children[1]).unwrap().children[0]);
    assert_eq!(thumb(&t).x, r.x + 100.0);
    // a press jumps (and snaps to the step of 10)
    let actions = t.click((x_of(23.0), r.y + 7.0));
    assert_eq!(Test::names(&actions), ["sl/change"]);
    assert_eq!(slider::value(&t.ui, sl), 20.0);
    assert_eq!(thumb(&t).x, r.x + 40.0);
    // dragging follows the pointer and clamps
    t.drag_mods((x_of(20.0), r.y + 7.0), (x_of(140.0), r.y + 30.0), Modifiers::default());
    assert_eq!(slider::value(&t.ui, sl), 100.0);
    // keys
    t.key(Key::Left);
    assert_eq!(slider::value(&t.ui, sl), 90.0);
    t.key(Key::Home);
    assert_eq!(slider::value(&t.ui, sl), 0.0);
    t.key(Key::Down);
    assert_eq!(slider::value(&t.ui, sl), 0.0);
    t.key(Key::End);
    assert_eq!(slider::value(&t.ui, sl), 100.0);
    slider::set_value(&mut t.ui, sl, 33.0).unwrap();
    assert_eq!(slider::value(&t.ui, sl), 30.0);
}

#[test]
fn dragging_a_slider_holds_the_hover() {
    let mut t = Test::open(FORM);
    t.ui.set_stylesheet("hot", "#area { background-color: #000000 } #area:hover { background-color: #ff0000 }").unwrap();
    t.update();
    let (sl, area) = (t.by_id("sl"), t.by_id("area"));
    let red = |t: &mut Test| {
        t.update();
        t.ui.layout(area).unwrap().style.paint.background == 0xFFFF_0000
    };
    let r = t.rect_of(sl);
    let start = (r.x + 100.0, r.y + 7.0);
    let over = t.center_of(area);
    let tree_has = |t: &Test, top: renderfi::NodeId| t.ui.hovered().is_some_and(|h| t.ui.context().tree().is_ancestor(top, h));
    t.input(Input::PointerMove { x: start.0, y: start.1 });
    t.input(Input::PointerDown { x: start.0, y: start.1, button: PointerButton::Primary, mods: Modifiers::default() });
    for i in 1..=6 {
        let f = i as f32 / 6.0;
        let a = t.input(Input::PointerMove { x: start.0 + (over.0 - start.0) * f, y: start.1 + (over.1 - start.1) * f });
        assert!(a.iter().all(|a| a.node != area), "no actions for the area while the slider holds the pointer");
        assert!(tree_has(&t, sl), "the slider keeps :hover");
        assert!(!red(&mut t), "the area under the pointer gets no :hover");
    }
    t.input(Input::PointerUp { x: over.0, y: over.1, button: PointerButton::Primary });
    assert_eq!(t.ui.hovered(), Some(area), "the release gives the hover to the node under the pointer");
    assert!(red(&mut t), "in the frame of the release");
}

/// Widgets in a pane drawn at one and a half times its size (a popup that
/// grows, a zoomed panel).
const SCALED: &str = r##"<box style="width: 800; height: 600">
  <box id="pane" style="position: absolute; left: 100; top: 100; width: 320; height: 120; flex-direction: column; align-items: flex-start; gap: 8; transform: scale(1.5); transform-origin: top left">
    <slider id="sl" min="0" max="100" step="10" value="0" on-change="sl" style="width: 214"/>
    <select id="sel" value="a" on-change="sel" style="width: 120"><option value="a">Alpha</option><option value="b">Beta</option></select>
  </box>
</box>"##;

#[test]
fn widgets_inside_a_transform_follow_the_pointer_and_place_their_popups() {
    let mut t = Test::open(SCALED);
    let (pane, sl, sel) = (t.rect_of(t.by_id("pane")), t.by_id("sl"), t.by_id("sel"));
    // a point of the layout, where it is drawn
    let on_screen = |x: f32, y: f32| (pane.x + (x - pane.x) * 1.5, pane.y + (y - pane.y) * 1.5);
    let r = t.rect_of(sl);
    assert_eq!(t.ui.screen_rect(sl).map(|s| (s.x, s.y, s.width)), Some((on_screen(r.x, r.y).0, on_screen(r.x, r.y).1, 321.0)));
    // 214 px wide with a 14 px thumb: 200 px of travel, 300 on screen
    let at = |v: f32| on_screen(r.x + 7.0 + v / 100.0 * 200.0, r.y + 7.0);
    let actions = t.click(at(50.0));
    assert_eq!(Test::names(&actions), ["sl/change"]);
    assert_eq!(slider::value(&t.ui, sl), 50.0, "the value under the pointer, not the one 1.5 times further");
    t.drag_mods(at(50.0), at(80.0), Modifiers::default());
    assert_eq!(slider::value(&t.ui, sl), 80.0);
    t.drag_mods(at(80.0), at(20.0), Modifiers::default());
    assert_eq!(slider::value(&t.ui, sl), 20.0);

    // the list opens under the select where it is drawn; the list itself is not scaled
    t.click(id("sel"));
    let popup = t.popup().expect("the list opens");
    let (s, p) = (t.ui.screen_rect(sel).unwrap(), t.ui.screen_rect(popup).unwrap());
    assert_eq!(s.width, 180.0);
    assert_eq!((p.x, p.y), (s.x.round(), (s.y + s.height).round()));
    assert_eq!(p, t.rect_of(popup));
    let actions = t.click(role("option").name("Beta"));
    assert_eq!(actions.names(), ["sel/change"]);
}

#[test]
fn snap_steps() {
    assert_eq!(rf_widgets::snap(0.30000000000000004, 0.0, 1.0, 0.1), 0.3);
    assert_eq!(rf_widgets::snap(0.26, 0.0, 1.0, 0.05), 0.25);
    assert_eq!(rf_widgets::snap(7.0, 2.0, 20.0, 4.0), 6.0);
    assert_eq!(rf_widgets::snap(-3.0, 0.0, 1.0, 0.0), 0.0);
    assert_eq!(rf_widgets::snap(0.123, 0.0, 1.0, 0.0), 0.123);
}

// ---- number field ----------------------------------------------------------------------

#[test]
fn number_drag_changes_value() {
    let mut t = Test::open(FORM);
    let nf = t.by_id("nf");
    let (x, y) = t.at("nf");
    // step 0.1: 0.025 per pixel
    let actions = t.drag_mods((x, y), (x + 40.0, y), Modifiers::default());
    assert!(Test::names(&actions).iter().all(|n| n == "nf/change") && !actions.is_empty());
    assert_eq!(number::value(&t.ui, nf), 2.0);
    // a drag does not start typing
    assert_eq!(number::editor_text(&t.ui, nf), None);
    // Shift: ten times finer
    t.drag_mods((x, y), (x - 40.0, y), Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(number::value(&t.ui, nf), 1.9);
    // Shift pressed during the drag counts from then on
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    t.mouse_down((x, y));
    t.input(Input::PointerMove { x: x + 20.0, y });
    t.ui.set_modifiers(shift);
    t.input(Input::PointerMove { x: x + 40.0, y });
    t.mouse_up((x + 40.0, y));
    assert_eq!(number::value(&t.ui, nf), 2.45);
    // clamped to min
    t.drag_mods((x, y), (x - 400.0, y), Modifiers::default());
    assert_eq!(number::value(&t.ui, nf), 0.0);
    assert!(t.ui.dump_tree().contains("text=\"0.00\""));
}

#[test]
fn number_drag_cancel_restores() {
    let mut t = Test::open(FORM);
    let nf = t.by_id("nf");
    let (x, y) = t.at("nf");
    t.mouse_down((x, y));
    t.input(Input::PointerMove { x: x + 20.0, y });
    t.input(Input::PointerMove { x: x + 40.0, y });
    assert_eq!(number::value(&t.ui, nf), 2.0);
    t.key(Key::Escape);
    assert_eq!(number::value(&t.ui, nf), 1.0);
}

#[test]
fn number_arrows_and_keys() {
    let mut t = Test::open(FORM);
    let nf = t.by_id("nf");
    let r = t.rect_of(nf);
    let actions = t.click((r.x + r.width - 4.0, r.y + r.height / 2.0));
    assert_eq!(Test::names(&actions), ["nf/change"]);
    assert_eq!(number::value(&t.ui, nf), 1.1);
    t.click((r.x + 4.0, r.y + r.height / 2.0));
    t.click((r.x + 4.0, r.y + r.height / 2.0));
    assert_eq!(number::value(&t.ui, nf), 0.9);
    t.key(Key::Up);
    assert_eq!(number::value(&t.ui, nf), 1.0);
    t.key(Key::Left);
    assert_eq!(number::value(&t.ui, nf), 0.9);
}

#[test]
fn number_click_to_type() {
    let mut t = Test::open(FORM);
    let nf = t.by_id("nf");
    assert!(t.click(id("nf")).is_empty());
    // the field turned into a text field with everything selected
    assert_eq!(number::editor_text(&t.ui, nf).as_deref(), Some("1.00"));
    assert!(t.ui.has_class(nf, "editing"));
    assert_eq!(t.ui.selected_text().as_deref(), Some("1.00"));
    t.input(Input::Text("3.456".into()));
    assert_eq!(Test::names(&t.key(Key::Enter)), ["nf/change"]);
    assert_eq!(number::value(&t.ui, nf), 3.46);
    assert_eq!(number::editor_text(&t.ui, nf), None);
    assert!(t.ui.editing().is_none() && !t.ui.has_class(nf, "editing"));

    // Escape throws the text away
    t.click(id("nf"));
    t.input(Input::Text("7".into()));
    assert!(t.key(Key::Escape).is_empty());
    assert_eq!(number::value(&t.ui, nf), 3.46);
    assert_eq!(number::editor_text(&t.ui, nf), None);

    // a click elsewhere keeps it; out of range is clamped; junk is ignored
    t.click(id("nf"));
    t.input(Input::Text("99".into()));
    assert_eq!(Test::names(&t.click(t.outside())), ["nf/change"]);
    assert_eq!(number::value(&t.ui, nf), 10.0);
    t.click(id("nf"));
    t.input(Input::Text("abc".into()));
    assert!(t.key(Key::Enter).is_empty());
    assert_eq!(number::value(&t.ui, nf), 10.0);
}

// ---- color picker -------------------------------------------------------------------

#[test]
fn hsv_rgb_round_trip() {
    let close = |a: (f32, f32, f32), b: (f32, f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4 && (a.2 - b.2).abs() < 1e-4;
    assert!(close(color::hsv_to_rgb(0.0, 1.0, 1.0), (1.0, 0.0, 0.0)));
    assert!(close(color::hsv_to_rgb(120.0, 1.0, 1.0), (0.0, 1.0, 0.0)));
    assert!(close(color::hsv_to_rgb(240.0, 1.0, 0.5), (0.0, 0.0, 0.5)));
    assert!(close(color::hsv_to_rgb(360.0 + 60.0, 1.0, 1.0), (1.0, 1.0, 0.0)));
    assert!(close(color::rgb_to_hsv(0.0, 1.0, 1.0), (180.0, 1.0, 1.0)));
    assert!(close(color::rgb_to_hsv(0.5, 0.5, 0.5), (0.0, 0.0, 0.5)));
    for argb in [0xFFB8_7333u32, 0xFF12_3456, 0xFFFF_FFFF, 0xFF00_0000, 0xFF80_00FF] {
        let (h, s, v) = color::argb_to_hsv(argb);
        assert_eq!(color::hsv_to_argb(h, s, v), argb, "{argb:08x}");
    }
    assert_eq!(color::parse_hex("#B87333").map(color::to_hex).as_deref(), Some("#b87333"));
}

#[test]
fn color_picker_popup() {
    let mut t = Test::open(FORM);
    let cp = t.by_id("cp");
    assert!(t.click(id("cp")).is_empty());
    let popup = t.popup().expect("picker open");
    let find = |t: &Test, ty: &str| {
        let ty = t.ui.context().registry().find(t.ui.context().intern(ty)).unwrap();
        t.ui.context().tree().iter().find(|n| n.ty == ty && t.ui.context().tree().is_ancestor(popup, n.id)).map(|n| n.id).unwrap()
    };
    let (sv, hue, hex) = (find(&t, "color-sv"), find(&t, "color-hue"), find(&t, "color-hex"));
    assert_eq!(t.ui.get(hex, "text"), Ok(Value::from("#ff0000")));
    // the middle of the hue strip is cyan
    let h = t.rect_of(hue);
    let actions = t.click((h.x + h.width / 2.0, h.y + h.height / 2.0));
    assert_eq!(Test::names(&actions), ["cp/change"]);
    assert_eq!(color::value(&t.ui, cp), 0xFF00_FFFF);
    // bottom-left of the square: black; dragging to the top-left: white
    let s = t.rect_of(sv);
    t.click((s.x, s.y + s.height - 0.5));
    let c = color::value(&t.ui, cp);
    assert!([16, 8, 0].iter().all(|s| (c >> s) & 0xFF <= 2), "{c:08x}");
    t.drag_mods((s.x + 1.0, s.y + s.height - 1.0), (s.x - 20.0, s.y - 20.0), Modifiers::default());
    assert_eq!(color::value(&t.ui, cp), 0xFFFF_FFFF);
    assert_eq!(t.ui.get(hex, "text"), Ok(Value::from("#ffffff")));
    // typing a hex color
    t.click(t.center_of(hex));
    t.key_with(Key::Char('a'), Modifiers { ctrl: true, ..Modifiers::default() });
    let actions = t.input(Input::Text("#00ff00".into()));
    assert_eq!(Test::names(&actions), ["cp/change"]);
    assert_eq!(color::value(&t.ui, cp), 0xFF00_FF00);
    // the swatch shows the color
    let swatch = t.ui.context().node(cp).unwrap().children[0];
    assert_eq!(t.ui.get(swatch, "background-color"), Ok(Value::Color(0xFF00_FF00)));
    // a press outside closes it
    t.click(t.outside());
    assert!(t.popup().is_none());
}

// ---- tooltip ----------------------------------------------------------------------------

#[test]
fn tooltip_after_delay() {
    let mut t = Test::open(FORM);
    let (x, y) = t.at("btn");
    t.input(Input::PointerMove { x, y });
    assert!(t.app.tooltip_node().is_none());
    assert_eq!(t.app.wake_at(), Some(rf_widgets::TOOLTIP_DELAY));
    t.ui.set_time(0.6);
    t.update();
    let tip = t.app.tooltip_node().expect("tooltip shows");
    assert!(t.ui.dump_tree().contains("text=\"Help text\""));
    assert!(t.ui.dump_accessibility().contains("tooltip \"Help text\""));
    // under the pointer, with a gap for the cursor
    let r = t.rect_of(tip);
    assert_eq!((r.x, r.y), (x.round(), y + 18.0));
    // a press hides it, and it stays hidden on the same node
    t.mouse_down((x, y));
    t.mouse_up((x, y));
    t.ui.set_time(2.0);
    t.update();
    assert!(t.app.tooltip_node().is_none());
    // leaving hides it for good
    t.input(Input::PointerMove { x: 700.0, y: 500.0 });
    assert_eq!(t.app.wake_at(), None);
}

#[test]
fn tooltip_flips_above_the_pointer_near_the_bottom() {
    let mut t = Test::open(r#"<box style="flex-direction: column; justify-content: flex-end">
        <button id="btn" tooltip="Help" style="height: 10"/></box>"#);
    let (x, y) = t.at("btn");
    t.input(Input::PointerMove { x, y });
    t.ui.set_time(1.0);
    t.update();
    let r = t.rect_of(t.app.tooltip_node().expect("tooltip shows"));
    assert_eq!(r.y + r.height, y - 18.0);
}

// ---- syncing from properties --------------------------------------------------------------

#[test]
fn properties_set_by_the_app_show_after_frame() {
    let mut t = Test::open(FORM);
    let (nf, sl) = (t.by_id("nf"), t.by_id("sl"));
    t.ui.set(nf, "value", 4.5).unwrap();
    t.ui.set(sl, "value", 0.0).unwrap();
    t.ui.set(t.by_id("sel"), "value", "a").unwrap();
    t.update();
    let dump = t.ui.dump_tree();
    assert!(dump.contains("text=\"4.50\"") && dump.contains("text=\"Alpha\""), "{dump}");
    let thumb = t.ui.context().node(t.ui.context().node(sl).unwrap().children[1]).unwrap().children[0];
    assert_eq!(t.rect_of(thumb).x, t.rect_of(sl).x);
    // nothing changed: a frame does no work
    assert!(!t.app.frame(&mut t.ui));
}

#[test]
fn widgets_from_the_builder() {
    let mut t = Test::open(r#"<box id="panel" style="flex-direction: column"/>"#);
    let panel = t.by_id("panel");
    t.ui.build(panel, |b| {
        b.node("number-field").id("n").set("value", 2.0).set("unit", " m");
        b.node("checkbox").id("c").set("text", "On");
    });
    t.update();
    let dump = t.ui.dump_tree();
    assert!(dump.contains("text=\"2.000 m\"") && dump.contains("text=\"On\""), "{dump}");
}


#[test]
fn menu_item_shortcuts_send_their_action() {
    let mut t = Test::open(FORM);
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    // Ctrl+N is file.new, with no menu open
    assert_eq!(Test::names(&t.key_with(Key::Char('n'), ctrl)), ["file.new/click"]);
    // a disabled item does nothing; a key without the modifier does nothing
    assert!(Test::names(&t.key(Key::Char('n'))).iter().all(|n| n != "file.new/click"));
}

#[test]
fn time_ruler_scrubs_and_labels() {
    let mut t = Test::open(r#"<box style="flex-direction: column"><time-ruler id="r" start="0" end="100" value="10" format="timecode" fps="25" on-change="frame"/></box>"#);
    let r = t.rect_of(t.by_id("r"));
    // labels: time codes, spaced out for the width (800 px / 100 frames)
    let dump = t.ui.dump_tree();
    assert!(dump.contains("ruler-label") && dump.contains("text=\"00:00:20\"") && dump.contains("text=\"00:01:15\""), "{dump}");
    assert!(dump.contains("ruler-badge") && dump.contains("text=\"00:00:10\""), "{dump}");
    // press in the middle: frame 50, an on-change action
    let a = t.mouse_down((r.x + r.width * 0.5, r.y + 5.0));
    assert!(Test::names(&a).contains(&"frame/change".to_string()), "{a:?}");
    assert_eq!(t.ui.get(t.by_id("r"), "value").unwrap().as_f32(), Some(50.0));
    // drag to the right edge: the last frame
    let a = t.input(Input::PointerMove { x: r.x + r.width + 50.0, y: r.y + 5.0 });
    assert!(Test::names(&a).contains(&"frame/change".to_string()), "{a:?}");
    assert_eq!(t.ui.get(t.by_id("r"), "value").unwrap().as_f32(), Some(100.0));
    t.mouse_up((r.x + r.width, r.y + 5.0));
    // keys step one frame
    t.ui.focus(Some(t.by_id("r")));
    t.key(Key::Left);
    assert_eq!(t.ui.get(t.by_id("r"), "value").unwrap().as_f32(), Some(99.0));
    // idle: nothing to do
    t.update();
    assert!(!t.app.frame(&mut t.ui), "an idle ruler makes no work");
}

#[test]
fn time_ruler_pans_and_zooms_without_new_ticks() {
    let mut t = Test::open(r#"<box style="flex-direction: column"><time-ruler id="r" start="0" end="100" min="0" max="1000" value="10" format="short" fps="25" on-change="frame"/></box>"#);
    let ruler = t.by_id("r");
    let ticks = t.ui.context().node(ruler).unwrap().children[0];
    let kids = |t: &Test| t.ui.context().node(ticks).unwrap().children.clone();
    let before = kids(&t);
    // no ticks before `min`; the labels are seconds and frames
    let dump = t.ui.dump_tree();
    assert!(dump.contains("text=\"00f\"") && dump.contains("text=\"01:05f\"") && !dump.contains("text=\"-"), "{dump}");
    // pan by a quarter of the view: the same tick nodes, the box moved
    let x0 = t.rect_of(before[0]).x;
    t.ui.set(ruler, "start", 25.0).unwrap();
    t.ui.set(ruler, "end", 125.0).unwrap();
    t.update();
    assert_eq!(kids(&t), before, "panning inside the box keeps the ticks");
    assert_eq!(t.rect_of(before[0]).x, x0 - 200.0);
    // a small zoom step keeps them too
    t.ui.set(ruler, "end", 115.0).unwrap();
    t.update();
    assert_eq!(kids(&t), before);
    // far away: new ticks
    t.ui.set(ruler, "start", 500.0).unwrap();
    t.ui.set(ruler, "end", 600.0).unwrap();
    t.update();
    assert_ne!(kids(&t), before);
    // scrubbing stops at the last frame of the timeline
    t.ui.set(ruler, "start", 950.0).unwrap();
    t.ui.set(ruler, "end", 1050.0).unwrap();
    t.update();
    let r = t.rect_of(ruler);
    t.mouse_down((r.x + r.width - 2.0, r.y + 5.0));
    assert_eq!(t.ui.get(ruler, "value").unwrap().as_f32(), Some(1000.0));
}

// ---- the HTML preset ------------------------------------------------------------

/// With the widgets registered, HTML's form controls are widgets.
#[test]
fn html_form_controls_are_widgets() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<form id="f">
  <label>Remember <input id="cb" type="checkbox" checked></label>
  <div><input id="r1" type="radio" name="size" value="s" checked><input id="r2" type="radio" name="size" value="m"></div>
  <input id="rg" type="range" min="0" max="10" step="1" value="4">
  <select id="sel"><option value="a">A</option><option value="b" selected>B</option></select>
</form>"#,
    );
    let ty = |t: &Test, n: &str| {
        let ctx = t.ui.context();
        ctx.atom_name(ctx.registry().get(ctx.node(t.by_id(n)).unwrap().ty).unwrap().name).unwrap().to_string()
    };
    assert_eq!([ty(&t, "cb"), ty(&t, "r1"), ty(&t, "rg"), ty(&t, "sel")], ["checkbox", "radio", "slider", "select"]);
    t.expect(id("cb")).checked();
    t.expect(id("r1")).checked();
    assert_eq!(t.ui.get(t.by_id("rg"), "max").unwrap(), Value::Float(10.0));
    assert_eq!(slider::value(&t.ui, t.by_id("rg")), 4.0);
    assert_eq!(select::value(&t.ui, t.by_id("sel")), "b");
    // radios of one name are one group
    t.click(id("r2"));
    t.expect(id("r2")).checked();
    t.expect(id("r1")).unchecked();
    t.click(id("cb"));
    t.expect(id("cb")).unchecked();
}

// ---- fingers ------------------------------------------------------------------------

/// A finger that starts on a widget scrolls the list around it, as in a
/// phone's browser (gap 533 of the Litty port); a slider keeps its drag,
/// and a tap still works the widget.
#[test]
fn a_finger_drag_from_a_widget_scrolls_the_list_and_a_slider_keeps_its_drag() {
    let mut t = Test::open(
        r#"<box style="width: 800; height: 600">
  <box id="list" style="flex-direction: column; width: 300; height: 300; overflow: scroll">
    <button id="b" on-click="save" style="height: 60; flex-shrink: 0">Save</button>
    <checkbox id="cb" on-change="cb" style="height: 60; flex-shrink: 0">Agree</checkbox>
    <toggle id="tg" on-change="tg" style="height: 60; flex-shrink: 0"/>
    <slider id="sl" min="0" max="100" value="50" on-change="sl" style="width: 214; height: 60; flex-shrink: 0"/>
    <box style="height: 2000; flex-shrink: 0"/>
  </box>
</box>"#,
    );
    let list = t.by_id("list");
    for widget in ["b", "cb", "tg"] {
        t.ui.set_scroll_offset(list, 0.0, 0.0);
        t.frame();
        let actions = t.touch_drag_by(id(widget), 0.0, -40.0).0;
        assert_eq!(t.ui.scroll_offset(list).1, 40.0 - renderfi::TOUCH_SLOP, "a finger drags up from #{widget}");
        assert_eq!(Test::names(&actions), [] as [&str; 0], "and works nothing (#{widget})");
        t.ui.set_scroll_offset(list, 0.0, 0.0);
        t.advance(2.0);
    }
    t.expect(id("cb")).unchecked();
    // the slider keeps its drag: the value follows the finger, the list stays
    let sl = t.by_id("sl");
    let (x, y) = t.center_of(sl);
    t.touch_drag_steps((x, y), (x + 60.0, y), 4);
    assert!(slider::value(&t.ui, sl) > 70.0, "the slider follows the finger: {}", slider::value(&t.ui, sl));
    assert_eq!(t.ui.scroll_offset(list), (0.0, 0.0));
    // a tap still clicks
    let (x, y) = t.at("b");
    let actions = t.touch_drag_steps((x, y), (x, y), 1).0;
    assert_eq!(Test::names(&actions), ["save/click"]);
}
