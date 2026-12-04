//! Gap 181: `aria-modal="true"` changes the keyboard and the accessibility
//! tree only, as in a browser. Tab stays inside the scope and screen
//! readers see only it, but a press outside it still reaches what is
//! there: the scrim beside a drawer's panel closes the drawer. A modal
//! `<dialog>` (`modal`, `showModal()`) and `inert` still make the rest of
//! the page take no pointer. Chromium's numbers are in the web probe
//! `aria-modal-scrim.rfml`.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Ui};

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 14px/20px sans-serif">
  <button id="outside" on-click="outside" style="position: absolute; left: 0; top: 0; width: 100px; height: 40px">Out</button>
  <div id="frozen" inert style="position: absolute; left: 0; top: 50px; width: 100px; height: 40px"><button id="cold" on-click="cold" style="width: 100px; height: 40px">Cold</button></div>
  <div id="sheet" class={sheet} style="position: absolute; left: 0; top: 100px; width: 300px; height: 200px">
    <div id="scrim" on-click="scrim" style="position: absolute; inset: 0"></div>
    <div id="panel" role="dialog" aria-modal="true" tabindex="-1" style="position: absolute; left: 0; bottom: 0; width: 300px; height: 80px; display: flex">
      <button id="a" on-click="a" style="width: 100px; height: 40px">A</button>
      <button id="b" on-click="b" style="width: 100px; height: 40px">B</button>
    </div>
  </div>
  <dialog id="dlg" class={dlg} open modal style="position: absolute; left: 400px; top: 0; transform: none; width: 100px; height: 100px; margin: 0; padding: 0">
    <button id="in" on-click="in" style="width: 100px; height: 40px">In</button>
  </dialog>
  <style>.closed { display: none }</style>
</body>"#;

fn page(sheet: bool, dlg: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("sheet", if sheet { "" } else { "closed" });
    ui.set_data("dlg", if dlg { "" } else { "closed" });
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    ui
}

fn id(ui: &Ui, name: &str) -> renderfi::NodeId {
    ui.find(name).unwrap()
}

/// A click at (x, y): the names of the actions it sends.
fn click(ui: &mut Ui, x: f32, y: f32) -> Vec<String> {
    let mut out: Vec<Action> = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    out.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.update(600.0, 400.0);
    out.iter().filter(|a| a.event == "click").map(|a| a.name.to_string()).collect()
}

fn tab(ui: &mut Ui) -> Option<renderfi::NodeId> {
    ui.input(Input::Key { key: Key::Tab, pressed: true, mods: Modifiers::default() });
    ui.update(600.0, 400.0);
    ui.focused()
}

#[test]
fn a_press_on_the_scrim_beside_an_aria_modal_panel_reaches_the_scrim() {
    let mut ui = page(true, false);
    let panel = id(&ui, "panel");
    assert_eq!(ui.modal_scope(), Some(panel), "aria-modal makes a focus scope");
    assert_eq!(ui.focused(), Some(panel), "the panel (tabindex -1) takes the focus");
    assert_eq!(ui.hit_test(150.0, 150.0), Some(id(&ui, "scrim")));
    assert_eq!(click(&mut ui, 150.0, 150.0), ["scrim"]);
    assert_eq!(click(&mut ui, 50.0, 20.0), ["outside"], "the rest of the page takes the pointer too");
    assert_eq!(click(&mut ui, 50.0, 70.0), Vec::<String>::new(), "an inert node takes none");
    assert_eq!(click(&mut ui, 50.0, 240.0), ["a"]);
}

#[test]
fn tab_stays_inside_an_aria_modal_panel() {
    let mut ui = page(true, false);
    let (a, b) = (id(&ui, "a"), id(&ui, "b"));
    assert_eq!([tab(&mut ui), tab(&mut ui), tab(&mut ui)], [Some(a), Some(b), Some(a)]);
    // screen readers see only the panel
    let dump = ui.dump_accessibility();
    assert!(dump.contains("[0 220 100x40]") && !dump.contains("[0 0 100x40]"), "{dump}");
}

#[test]
fn aria_modal_is_not_the_modal_pseudo_class() {
    let ui = page(true, false);
    assert!(!ui.select(":modal").unwrap().contains(&id(&ui, "panel")));
    let ui = page(false, true);
    assert_eq!(ui.select(":modal").unwrap(), [id(&ui, "dlg")]);
}

#[test]
fn a_modal_dialog_still_makes_the_rest_of_the_page_take_no_pointer() {
    let mut ui = page(false, true);
    assert_eq!(ui.modal_scope(), Some(id(&ui, "dlg")));
    assert_eq!(ui.hit_test(50.0, 20.0), None);
    assert_eq!(click(&mut ui, 450.0, 20.0), ["in"]);
    // (a press outside does not close the preset's modal dialog, as with showModal)
    assert_eq!(click(&mut ui, 50.0, 20.0), Vec::<String>::new());
    assert_eq!(ui.get(id(&ui, "dlg"), "open").unwrap(), renderfi::Value::Bool(true));
    // an aria-modal panel under the modal dialog takes none either
    let mut ui = page(true, true);
    assert_eq!(ui.modal_scope(), Some(id(&ui, "dlg")), "the dialog is later in tree order");
    assert_eq!((ui.hit_test(150.0, 150.0), ui.hit_test(50.0, 240.0)), (None, None));
    assert_eq!(click(&mut ui, 50.0, 240.0), Vec::<String>::new());
    // Escape closes the dialog: the aria-modal panel holds the focus, not the pointer
    ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    ui.update(600.0, 400.0);
    assert_eq!(ui.get(id(&ui, "dlg"), "open").unwrap(), renderfi::Value::Bool(false));
    assert_eq!(ui.modal_scope(), Some(id(&ui, "panel")));
    assert_eq!(click(&mut ui, 150.0, 150.0), ["scrim"]);
}

#[test]
fn aria_modal_set_to_false_ends_the_scope() {
    let mut ui = page(true, false);
    let panel = id(&ui, "panel");
    ui.set(panel, "aria-modal", "false").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.modal_scope(), None);
    ui.set(panel, "aria-modal", "true").unwrap();
    ui.update(600.0, 400.0);
    assert_eq!(ui.modal_scope(), Some(panel));
}

