//! Widget tests. Everything runs headless: load markup, feed input events,
//! update, and look at properties, actions, layout rects and dumps.

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Rect, Ui, Value};
use rf_widgets::{Widgets, check, color, number, select, slider};

const W: f32 = 800.0;
const H: f32 = 600.0;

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

struct Test {
    ui: Ui,
    w: Widgets,
}

impl Test {
    fn new(markup: &str) -> Test {
        let mut ui = Ui::with_threads(1);
        rf_widgets::register(&mut ui).unwrap();
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        ui.update(W, H);
        let w = Widgets::new(&mut ui).unwrap();
        let mut t = Test { ui, w };
        t.update();
        let warnings = t.ui.take_warnings();
        assert!(warnings.is_empty(), "{warnings:#?}");
        t
    }

    /// Update and let the widgets react, a few rounds (popups are placed
    /// after their first layout, editors focused after theirs).
    fn update(&mut self) {
        for _ in 0..3 {
            self.ui.update(W, H);
            self.w.frame(&mut self.ui);
        }
        self.ui.update(W, H);
    }

    fn input(&mut self, event: Input) -> Vec<Action> {
        let out = self.w.input(&mut self.ui, event);
        self.update();
        out
    }

    fn names(actions: &[Action]) -> Vec<String> {
        actions.iter().map(|a| format!("{}/{}", a.name, a.event)).collect()
    }

    fn press_with(&mut self, (x, y): (f32, f32), button: PointerButton, mods: Modifiers) -> Vec<Action> {
        let mut a = self.input(Input::PointerMove { x, y });
        a.extend(self.input(Input::PointerDown { x, y, button, mods }));
        a
    }

    fn press(&mut self, at: (f32, f32)) -> Vec<Action> {
        self.press_with(at, PointerButton::Primary, Modifiers::default())
    }

    fn release(&mut self, (x, y): (f32, f32)) -> Vec<Action> {
        self.input(Input::PointerUp { x, y, button: PointerButton::Primary })
    }

    fn click(&mut self, at: (f32, f32)) -> Vec<Action> {
        let mut a = self.press(at);
        a.extend(self.release(at));
        a
    }

    fn key(&mut self, key: Key) -> Vec<Action> {
        self.key_with(key, Modifiers::default())
    }

    fn key_with(&mut self, key: Key, mods: Modifiers) -> Vec<Action> {
        let mut a = self.input(Input::Key { key: key.clone(), pressed: true, mods });
        a.extend(self.input(Input::Key { key, pressed: false, mods }));
        a
    }

    /// Press at `from`, move to `to` in steps, release.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32), mods: Modifiers) -> Vec<Action> {
        let mut a = self.press_with(from, PointerButton::Primary, mods);
        for i in 1..=4 {
            let f = i as f32 / 4.0;
            a.extend(self.input(Input::PointerMove { x: from.0 + (to.0 - from.0) * f, y: from.1 + (to.1 - from.1) * f }));
        }
        a.extend(self.release(to));
        a
    }

    fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
    }

    fn rect(&self, node: NodeId) -> Rect {
        self.ui.layout(node).expect("laid out").rect
    }

    fn center(&self, node: NodeId) -> (f32, f32) {
        let r = self.rect(node);
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    }

    fn at(&self, id: &str) -> (f32, f32) {
        self.center(self.node(id))
    }

    fn popup(&self) -> Option<NodeId> {
        self.w.popup_node()
    }

    /// The rows of the open popup list.
    fn rows(&self) -> Vec<NodeId> {
        let p = self.popup().expect("a popup is open");
        let row = self.ui.context().registry().find(self.ui.context().intern("popup-item")).unwrap();
        self.ui.context().node(p).unwrap().children.iter().copied().filter(|&c| self.ui.context().node(c).unwrap().ty == row).collect()
    }

    /// The text of a popup row.
    fn row_text(&self, row: NodeId) -> String {
        let kids = &self.ui.context().node(row).unwrap().children;
        kids.iter().find_map(|&k| self.ui.get(k, "text").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())).unwrap_or_default()
    }

    fn row_texts(&self) -> Vec<String> {
        self.rows().into_iter().map(|r| self.row_text(r)).collect()
    }

    fn outside(&self) -> (f32, f32) {
        (700.0, 500.0)
    }
}

// ---- accessibility ------------------------------------------------------------

#[test]
fn widgets_have_roles_states_and_values() {
    let t = Test::new(FORM);
    let want = "\
group [0 0 800x600]
  menubar [10 10 79x22]
    menuitem \"File\" [10 10 37x22] (click)
    menuitem \"Edit\" [49 10 40x22] (click)
  combobox \"Beta\" [10 40 120x22] (click)
  checkbox \"Check me\" [10 70 80x20] unchecked (click)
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
    let t = Test::new(FORM);
    let dump = t.ui.dump_tree();
    // handlers, cursors, roles and pointer-events come from the widget types
    for prop in ["cursor=", "role=", "pointer-events=", "on-click=\"widget", "on-key=", "on-hover="] {
        assert!(!dump.contains(prop), "{prop} in\n{dump}");
    }
}

#[test]
fn popup_roles() {
    let mut t = Test::new(FORM);
    t.click(t.at("sel"));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("\n  listbox ") && dump.contains("focused (dismiss)"), "{dump}");
    assert!(dump.contains("    option \"Beta\" [15 89 110x22] checked (click)\n    option \"Gamma\""), "{dump}");
    t.click(t.at("file"));
    let dump = t.ui.dump_accessibility();
    // the menu is named by its title; a row by its text and shortcut
    assert!(dump.contains("\n  menu \"File\" ") && dump.contains("menuitem \"New Ctrl+N\""), "{dump}");
}

#[test]
fn a_typed_number_is_a_textbox_in_the_spinbutton() {
    let mut t = Test::new(FORM);
    t.click(t.at("nf"));
    let dump = t.ui.dump_accessibility();
    assert!(dump.contains("  spinbutton value=\"1.00\" [10 148 120x20] (click, drag)\n    textbox value=\"1.00\" [11 151 118x14] focused (edit)\n"), "{dump}");
}

// ---- focus and keys -----------------------------------------------------------

#[test]
fn tab_moves_through_the_widgets_and_keys_follow() {
    let mut t = Test::new(FORM);
    let tab = |t: &mut Test, n: usize| (0..n).for_each(|_| _ = t.key(Key::Tab));
    // menus, then the select: keys go to the focused widget
    tab(&mut t, 3);
    assert_eq!(t.ui.focused(), Some(t.node("sel")));
    assert_eq!(Test::names(&t.key(Key::Down)), ["sel/change"]);
    tab(&mut t, 1);
    assert_eq!(t.ui.focused(), Some(t.node("cb")));
    assert_eq!(Test::names(&t.key(Key::Char(' '))), ["cb/change"]);
    // Shift+Tab goes back
    t.key_with(Key::Tab, Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(t.ui.focused(), Some(t.node("sel")));
    // the public key() takes the same path
    let sel = t.node("sel");
    assert!(t.w.key(&mut t.ui, &Key::Up));
    assert_eq!(select::value(&t.ui, sel), "b");
    // Tab does not stop on the arrows of a number-field
    tab(&mut t, 4);
    assert_eq!(t.ui.focused(), Some(t.node("nf")));
    tab(&mut t, 1);
    assert_eq!(t.ui.focused(), Some(t.node("cp")));
}

#[test]
fn a_popup_takes_the_focus_and_gives_it_back() {
    let mut t = Test::new(FORM);
    let sel = t.node("sel");
    t.click(t.at("sel"));
    assert_eq!(t.ui.focused(), t.popup());
    t.key(Key::Down);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["sel/change"]);
    assert_eq!(t.ui.focused(), Some(sel));
    // a context menu gives it back to what had it
    let ctx = t.node("ctx");
    t.w.open_context_menu(&mut t.ui, ctx, 400.0, 300.0).unwrap();
    t.update();
    assert_eq!(t.ui.focused(), t.popup());
    t.key(Key::Escape);
    assert!(t.popup().is_none());
    assert_eq!(t.ui.focused(), Some(sel));
}

// ---- select ---------------------------------------------------------------------

#[test]
fn select_shows_value_and_chooses_from_popup() {
    let mut t = Test::new(FORM);
    let sel = t.node("sel");
    assert!(t.ui.dump_tree().contains("text=\"Beta\""));
    assert_eq!((select::value(&t.ui, sel), select::index(&t.ui, sel)), ("b".into(), Some(1)));

    assert!(t.click(t.at("sel")).is_empty());
    assert_eq!(t.row_texts(), ["Alpha", "Beta", "Gamma"]);
    // the current option is checked and highlighted; the popup is under the select
    let rows = t.rows();
    assert_eq!(t.ui.get(rows[1], "checked"), Ok(Value::Bool(true)));
    assert!(t.ui.has_class(rows[1], "highlight"));
    let (s, p) = (t.rect(sel), t.rect(t.popup().unwrap()));
    assert_eq!((p.x, p.y), (s.x, s.y + s.height));
    assert!(p.width >= s.width);
    assert!(t.ui.has_class(sel, "open"));

    let actions = t.click(t.center(rows[2]));
    assert_eq!(Test::names(&actions), ["sel/change"]);
    assert_eq!(actions[0].node, sel);
    assert_eq!((select::value(&t.ui, sel), select::index(&t.ui, sel)), ("c".into(), Some(2)));
    assert!(t.popup().is_none() && !t.ui.has_class(sel, "open"));
    assert!(t.ui.dump_tree().contains("text=\"Gamma\""));
}

#[test]
fn select_popup_closes_by_outside_press_escape_and_own_button() {
    let mut t = Test::new(FORM);
    let sel = t.node("sel");
    t.click(t.at("sel"));
    assert!(t.popup().is_some());
    assert!(t.click(t.outside()).is_empty());
    assert!(t.popup().is_none());

    t.click(t.at("sel"));
    t.key(Key::Escape);
    assert!(t.popup().is_none());

    // a click on the select closes its open list and does not open it again
    t.click(t.at("sel"));
    t.click(t.at("sel"));
    assert!(t.popup().is_none());
    t.click(t.at("sel"));
    assert!(t.popup().is_some());
    assert_eq!(select::value(&t.ui, sel), "b");
}

#[test]
fn select_keyboard() {
    let mut t = Test::new(FORM);
    let sel = t.node("sel");
    // focus it (the click opens the list), close the list
    t.click(t.at("sel"));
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
    let mut t = Test::new(
        r#"<box style="flex-direction: column; justify-content: flex-end; padding: 10">
             <select id="sel" value="a" style="width: 100">
               <option value="a">A</option><option value="b">B</option><option value="c">C</option>
             </select>
           </box>"#,
    );
    t.click(t.at("sel"));
    let (s, p) = (t.rect(t.node("sel")), t.rect(t.popup().unwrap()));
    assert!(s.y + s.height + p.height > H);
    assert_eq!(p.y + p.height, s.y, "the list sits on top of the select");
}

#[test]
fn select_options_from_data_list_and_binding() {
    let mut t = Test::new(
        r#"<box style="padding: 10">
             <select id="sel" value={view.mode} on-change="mode" style="width: 100">
               <repeat each={modes}><option value={item.id} text={item.name}/></repeat>
             </select>
           </box>"#,
    );
    let sel = t.node("sel");
    t.ui.set_list("modes", vec![renderfi::Row::new("1").with("id", "solid").with("name", "Solid"), renderfi::Row::new("2").with("id", "wire").with("name", "Wire")]);
    t.ui.set_data("view.mode", "wire");
    t.update();
    assert_eq!(select::index(&t.ui, sel), Some(1));
    assert!(t.ui.dump_tree().contains("text=\"Wire\""), "{}", t.ui.dump_tree());
    t.click(t.at("sel"));
    assert_eq!(t.row_texts(), ["Solid", "Wire"]);
}

// ---- menus ------------------------------------------------------------------------

#[test]
fn menu_opens_switches_on_hover_and_chooses() {
    let mut t = Test::new(FORM);
    let (file, edit) = (t.node("file"), t.node("edit"));
    t.click(t.at("file"));
    // separators are not rows; shortcut text is shown
    assert_eq!(t.row_texts(), ["New", "Off", "Quit"]);
    assert!(t.ui.dump_tree().contains("text=\"Ctrl+N\""));
    assert!(t.ui.has_class(file, "open"));
    // hovering the next menu of the bar opens it
    let (x, y) = t.at("edit");
    t.input(Input::PointerMove { x, y });
    assert!(t.ui.has_class(edit, "open") && !t.ui.has_class(file, "open"));
    assert_eq!(t.row_texts(), ["Undo", "Snap"]);
    // a checked item shows its mark
    assert_eq!(t.ui.get(t.rows()[1], "checked"), Ok(Value::Bool(true)));
    let actions = t.click(t.center(t.rows()[0]));
    assert_eq!(Test::names(&actions), ["edit.undo/click"]);
    assert!(t.popup().is_none());
    // without an open menu, hovering does not open one
    t.input(Input::PointerMove { x: t.at("file").0, y });
    assert!(t.popup().is_none());
}

#[test]
fn menu_disabled_item_and_keyboard() {
    let mut t = Test::new(FORM);
    t.click(t.at("file"));
    // the disabled row takes no click
    assert!(t.click(t.center(t.rows()[1])).is_empty());
    assert!(t.popup().is_some());
    // Down skips the disabled row
    t.key(Key::Down);
    t.key(Key::Down);
    assert!(t.ui.has_class(t.rows()[2], "highlight"));
    // Right goes to the next menu
    t.key(Key::Right);
    assert!(t.ui.has_class(t.node("edit"), "open"));
    t.key(Key::Left);
    assert!(t.ui.has_class(t.node("file"), "open"));
    t.key(Key::Down);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["file.new/click"]);
    // Escape closes
    t.click(t.at("file"));
    t.key(Key::Escape);
    assert!(t.popup().is_none());
}

#[test]
fn context_menu_on_right_click() {
    let mut t = Test::new(FORM);
    let (x, y) = t.at("area");
    let actions = t.press_with((x, y), PointerButton::Secondary, Modifiers::default());
    let press = actions.iter().find(|a| &*a.name == "area.press").expect("press action");
    assert_eq!(press.button, 1, "right button");
    let ctx = t.node("ctx");
    t.w.open_context_menu(&mut t.ui, ctx, press.x, press.y).unwrap();
    t.update();
    let p = t.rect(t.popup().unwrap());
    assert_eq!((p.x, p.y), (x.round(), y.round()));
    assert_eq!(t.row_texts(), ["Add", "Delete"]);
    assert_eq!(Test::names(&t.click(t.center(t.rows()[1]))), ["ctx.b/click"]);
    // near the window corner it opens to the left and up
    t.w.open_context_menu(&mut t.ui, ctx, W - 5.0, H - 5.0).unwrap();
    t.update();
    let p = t.rect(t.popup().unwrap());
    assert!(p.x + p.width <= W && p.y + p.height <= H, "{p:?}");
    let area = t.node("area");
    assert!(t.w.open_context_menu(&mut t.ui, area, 0.0, 0.0).is_err());
}

// ---- checkbox and toggle --------------------------------------------------------

#[test]
fn checkbox_and_toggle() {
    let mut t = Test::new(FORM);
    let (cb, tg) = (t.node("cb"), t.node("tg"));
    assert!(!check::checked(&t.ui, cb) && check::checked(&t.ui, tg));
    assert_eq!(Test::names(&t.click(t.at("cb"))), ["cb/change"]);
    assert!(check::checked(&t.ui, cb));
    // Space and Enter flip the focused one
    t.key(Key::Char(' '));
    assert!(!check::checked(&t.ui, cb));
    t.key(Key::Enter);
    assert!(check::checked(&t.ui, cb));
    assert_eq!(Test::names(&t.click(t.at("tg"))), ["tg/change"]);
    assert!(!check::checked(&t.ui, tg));
    // the knob moves with :checked (CSS), so the layout follows the state
    let knob_x = |t: &Test| {
        let track = t.ui.context().node(tg).unwrap().children[0];
        t.rect(t.ui.context().node(track).unwrap().children[0]).x - t.rect(track).x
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
    let mut t = Test::new(FORM);
    let sl = t.node("sl");
    let r = t.rect(sl);
    // 214 px wide with a 14 px thumb: 200 px of travel
    let x_of = |v: f32| r.x + 7.0 + v / 100.0 * 200.0;
    // the thumb shows the value
    let thumb = |t: &Test| t.rect(t.ui.context().node(t.ui.context().node(sl).unwrap().children[1]).unwrap().children[0]);
    assert_eq!(thumb(&t).x, r.x + 100.0);
    // a press jumps (and snaps to the step of 10)
    let actions = t.click((x_of(23.0), r.y + 7.0));
    assert_eq!(Test::names(&actions), ["sl/change"]);
    assert_eq!(slider::value(&t.ui, sl), 20.0);
    assert_eq!(thumb(&t).x, r.x + 40.0);
    // dragging follows the pointer and clamps
    t.drag((x_of(20.0), r.y + 7.0), (x_of(140.0), r.y + 30.0), Modifiers::default());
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
    let mut t = Test::new(FORM);
    let nf = t.node("nf");
    let (x, y) = t.at("nf");
    // step 0.1: 0.025 per pixel
    let actions = t.drag((x, y), (x + 40.0, y), Modifiers::default());
    assert!(Test::names(&actions).iter().all(|n| n == "nf/change") && !actions.is_empty());
    assert_eq!(number::value(&t.ui, nf), 2.0);
    // a drag does not start typing
    assert_eq!(number::editor_text(&t.ui, nf), None);
    // Shift: ten times finer
    t.drag((x, y), (x - 40.0, y), Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(number::value(&t.ui, nf), 1.9);
    // Shift pressed during the drag counts from then on
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    t.press((x, y));
    t.input(Input::PointerMove { x: x + 20.0, y });
    t.ui.set_modifiers(shift);
    t.input(Input::PointerMove { x: x + 40.0, y });
    t.release((x + 40.0, y));
    assert_eq!(number::value(&t.ui, nf), 2.45);
    // clamped to min
    t.drag((x, y), (x - 400.0, y), Modifiers::default());
    assert_eq!(number::value(&t.ui, nf), 0.0);
    assert!(t.ui.dump_tree().contains("text=\"0.00\""));
}

#[test]
fn number_drag_cancel_restores() {
    let mut t = Test::new(FORM);
    let nf = t.node("nf");
    let (x, y) = t.at("nf");
    t.press((x, y));
    t.input(Input::PointerMove { x: x + 20.0, y });
    t.input(Input::PointerMove { x: x + 40.0, y });
    assert_eq!(number::value(&t.ui, nf), 2.0);
    t.key(Key::Escape);
    assert_eq!(number::value(&t.ui, nf), 1.0);
}

#[test]
fn number_arrows_and_keys() {
    let mut t = Test::new(FORM);
    let nf = t.node("nf");
    let r = t.rect(nf);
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
    let mut t = Test::new(FORM);
    let nf = t.node("nf");
    assert!(t.click(t.at("nf")).is_empty());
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
    t.click(t.at("nf"));
    t.input(Input::Text("7".into()));
    assert!(t.key(Key::Escape).is_empty());
    assert_eq!(number::value(&t.ui, nf), 3.46);
    assert_eq!(number::editor_text(&t.ui, nf), None);

    // a click elsewhere keeps it; out of range is clamped; junk is ignored
    t.click(t.at("nf"));
    t.input(Input::Text("99".into()));
    assert_eq!(Test::names(&t.click(t.outside())), ["nf/change"]);
    assert_eq!(number::value(&t.ui, nf), 10.0);
    t.click(t.at("nf"));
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
    let mut t = Test::new(FORM);
    let cp = t.node("cp");
    assert!(t.click(t.at("cp")).is_empty());
    let popup = t.popup().expect("picker open");
    let find = |t: &Test, ty: &str| {
        let ty = t.ui.context().registry().find(t.ui.context().intern(ty)).unwrap();
        t.ui.context().tree().iter().find(|n| n.ty == ty && t.ui.context().tree().is_ancestor(popup, n.id)).map(|n| n.id).unwrap()
    };
    let (sv, hue, hex) = (find(&t, "color-sv"), find(&t, "color-hue"), find(&t, "color-hex"));
    assert_eq!(t.ui.get(hex, "text"), Ok(Value::from("#ff0000")));
    // the middle of the hue strip is cyan
    let h = t.rect(hue);
    let actions = t.click((h.x + h.width / 2.0, h.y + h.height / 2.0));
    assert_eq!(Test::names(&actions), ["cp/change"]);
    assert_eq!(color::value(&t.ui, cp), 0xFF00_FFFF);
    // bottom-left of the square: black; dragging to the top-left: white
    let s = t.rect(sv);
    t.click((s.x, s.y + s.height - 0.5));
    let c = color::value(&t.ui, cp);
    assert!([16, 8, 0].iter().all(|s| (c >> s) & 0xFF <= 2), "{c:08x}");
    t.drag((s.x + 1.0, s.y + s.height - 1.0), (s.x - 20.0, s.y - 20.0), Modifiers::default());
    assert_eq!(color::value(&t.ui, cp), 0xFFFF_FFFF);
    assert_eq!(t.ui.get(hex, "text"), Ok(Value::from("#ffffff")));
    // typing a hex color
    t.click(t.center(hex));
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
    let mut t = Test::new(FORM);
    let (x, y) = t.at("btn");
    t.input(Input::PointerMove { x, y });
    assert!(t.w.tooltip_node().is_none());
    assert_eq!(t.w.wake_at(), Some(rf_widgets::TOOLTIP_DELAY));
    t.ui.set_time(0.6);
    t.update();
    let tip = t.w.tooltip_node().expect("tooltip shows");
    assert!(t.ui.dump_tree().contains("text=\"Help text\""));
    assert!(t.ui.dump_accessibility().contains("tooltip \"Help text\""));
    // under the pointer, with a gap for the cursor
    let r = t.rect(tip);
    assert_eq!((r.x, r.y), (x.round(), y + 18.0));
    // a press hides it, and it stays hidden on the same node
    t.press((x, y));
    t.release((x, y));
    t.ui.set_time(2.0);
    t.update();
    assert!(t.w.tooltip_node().is_none());
    // leaving hides it for good
    t.input(Input::PointerMove { x: 700.0, y: 500.0 });
    assert_eq!(t.w.wake_at(), None);
}

#[test]
fn tooltip_flips_above_the_pointer_near_the_bottom() {
    let mut t = Test::new(r#"<box style="flex-direction: column; justify-content: flex-end">
        <button id="btn" tooltip="Help" style="height: 10"/></box>"#);
    let (x, y) = t.at("btn");
    t.input(Input::PointerMove { x, y });
    t.ui.set_time(1.0);
    t.update();
    let r = t.rect(t.w.tooltip_node().expect("tooltip shows"));
    assert_eq!(r.y + r.height, y - 18.0);
}

// ---- syncing from properties --------------------------------------------------------------

#[test]
fn properties_set_by_the_app_show_after_frame() {
    let mut t = Test::new(FORM);
    let (nf, sl) = (t.node("nf"), t.node("sl"));
    t.ui.set(nf, "value", 4.5).unwrap();
    t.ui.set(sl, "value", 0.0).unwrap();
    t.ui.set(t.node("sel"), "value", "a").unwrap();
    t.update();
    let dump = t.ui.dump_tree();
    assert!(dump.contains("text=\"4.50\"") && dump.contains("text=\"Alpha\""), "{dump}");
    let thumb = t.ui.context().node(t.ui.context().node(sl).unwrap().children[1]).unwrap().children[0];
    assert_eq!(t.rect(thumb).x, t.rect(sl).x);
    // nothing changed: a frame does no work
    assert!(!t.w.frame(&mut t.ui));
}

#[test]
fn widgets_from_the_builder() {
    let mut t = Test::new(r#"<box id="panel" style="flex-direction: column"/>"#);
    let panel = t.node("panel");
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
    let mut t = Test::new(FORM);
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    // Ctrl+N is file.new, with no menu open
    assert_eq!(Test::names(&t.key_with(Key::Char('n'), ctrl)), ["file.new/click"]);
    // a disabled item does nothing; a key without the modifier does nothing
    assert!(Test::names(&t.key(Key::Char('n'))).iter().all(|n| n != "file.new/click"));
}

#[test]
fn time_ruler_scrubs_and_labels() {
    let mut t = Test::new(r#"<box style="flex-direction: column"><time-ruler id="r" start="0" end="100" value="10" format="timecode" fps="25" on-change="frame"/></box>"#);
    let r = t.rect(t.node("r"));
    // labels: time codes, spaced out for the width (800 px / 100 frames)
    let dump = t.ui.dump_tree();
    assert!(dump.contains("ruler-label") && dump.contains("text=\"00:00:20\"") && dump.contains("text=\"00:01:15\""), "{dump}");
    assert!(dump.contains("ruler-badge") && dump.contains("text=\"00:00:10\""), "{dump}");
    // press in the middle: frame 50, an on-change action
    let a = t.press((r.x + r.width * 0.5, r.y + 5.0));
    assert!(Test::names(&a).contains(&"frame/change".to_string()), "{a:?}");
    assert_eq!(t.ui.get(t.node("r"), "value").unwrap().as_f32(), Some(50.0));
    // drag to the right edge: the last frame
    let a = t.input(Input::PointerMove { x: r.x + r.width + 50.0, y: r.y + 5.0 });
    assert!(Test::names(&a).contains(&"frame/change".to_string()), "{a:?}");
    assert_eq!(t.ui.get(t.node("r"), "value").unwrap().as_f32(), Some(100.0));
    t.release((r.x + r.width, r.y + 5.0));
    // keys step one frame
    t.ui.focus(Some(t.node("r")));
    t.key(Key::Left);
    assert_eq!(t.ui.get(t.node("r"), "value").unwrap().as_f32(), Some(99.0));
    // idle: nothing to do
    t.update();
    assert!(!t.w.frame(&mut t.ui), "an idle ruler makes no work");
}

#[test]
fn time_ruler_pans_and_zooms_without_new_ticks() {
    let mut t = Test::new(r#"<box style="flex-direction: column"><time-ruler id="r" start="0" end="100" min="0" max="1000" value="10" format="short" fps="25" on-change="frame"/></box>"#);
    let ruler = t.node("r");
    let ticks = t.ui.context().node(ruler).unwrap().children[0];
    let kids = |t: &Test| t.ui.context().node(ticks).unwrap().children.clone();
    let before = kids(&t);
    // no ticks before `min`; the labels are seconds and frames
    let dump = t.ui.dump_tree();
    assert!(dump.contains("text=\"00f\"") && dump.contains("text=\"01:05f\"") && !dump.contains("text=\"-"), "{dump}");
    // pan by a quarter of the view: the same tick nodes, the box moved
    let x0 = t.rect(before[0]).x;
    t.ui.set(ruler, "start", 25.0).unwrap();
    t.ui.set(ruler, "end", 125.0).unwrap();
    t.update();
    assert_eq!(kids(&t), before, "panning inside the box keeps the ticks");
    assert_eq!(t.rect(before[0]).x, x0 - 200.0);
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
    let r = t.rect(ruler);
    t.press((r.x + r.width - 2.0, r.y + 5.0));
    assert_eq!(t.ui.get(ruler, "value").unwrap().as_f32(), Some(1000.0));
}
