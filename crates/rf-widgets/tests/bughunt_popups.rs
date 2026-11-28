//! Bug hunt: popups, menus, dialogs and toasts when nodes go away under
//! them. Each `#[ignore]`d test fails because of a real bug.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton};
use rf_widgets::dialog::DialogSpec;
use rf_widgets::toast::ToastKind;

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

const PAGE: &str = r##"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <menu-bar id="bar">
    <menu id="file" title="File">
      <menu-item id="new" on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-item on-click="file.quit">Quit</menu-item>
    </menu>
    <menu id="edit" title="Edit">
      <menu-item on-click="edit.undo">Undo</menu-item>
    </menu>
  </menu-bar>
  <box id="holder"><select id="sel" value="b" on-change="sel" style="width: 120">
    <option value="a">Alpha</option><option value="b">Beta</option><option value="c">Gamma</option>
  </select></box>
  <input id="field" style="width: 100; height: 20"/>
  <button id="btn" on-click="btn" style="width: 50; height: 20"/>
  <context-menu id="ctx"><menu-item on-click="ctx.a">Add</menu-item><menu-item on-click="ctx.b">Delete</menu-item></context-menu>
</box>"##;

fn click(t: &mut Test, at: (f32, f32)) {
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
    t.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
}

fn key(t: &mut Test, k: Key, mods: Modifiers) -> Vec<String> {
    Test::names(&t.input(Input::Key { key: k, pressed: true, mods }))
}

fn alive(t: &Test, n: NodeId) -> bool {
    t.ui.context().node(n).is_some()
}

/// How many `popup` nodes are in the tree.
fn popups(t: &Test) -> usize {
    let ctx = t.ui.context();
    let ty = ctx.registry().find(ctx.intern("popup")).unwrap();
    ctx.tree().iter().filter(|n| n.ty == ty).count()
}

/// BUG: when the owner of an open list goes away (the app removes the
/// row or the panel that holds the select), nobody closes the list: the
/// popup stays on screen with nothing behind it until the next press.
#[test]
#[ignore = "bug: the list of a select stays open after the select is destroyed"]
fn list_closes_when_its_select_is_destroyed() {
    let mut t = Test::open(PAGE);
    let at = t.at("sel");
    click(&mut t, at);
    assert!(t.popup().is_some(), "the list is open");
    let holder = t.by_id("holder");
    t.ui.destroy(holder).unwrap();
    t.update();
    t.advance(0.5);
    assert_eq!(popups(&t), 0, "the select is gone, its list is still on screen");
    assert!(!t.app.popup_open());
}

/// Probe: the popup of a select in a modal dialog goes with the dialog
/// when the app closes it from code; the shortcuts work again after.
#[test]
fn popup_gone_with_its_dialog() {
    let mut t = Test::open(PAGE);
    // the shortcut works
    assert_eq!(key(&mut t, Key::Char('n'), Modifiers { ctrl: true, ..NONE }), ["file.new/click"]);
    let content = t.ui.load_markup(r#"<select id="mode" value="a" on-change="mode" style="width: 120"><option value="a">A</option><option value="b">B</option></select>"#).unwrap();
    let d = t.app.open_dialog(&mut t.ui, &DialogSpec { content: Some(content), ..DialogSpec::new("Mode", "mode.dialog") }).unwrap();
    t.update();
    let at = t.at("mode");
    click(&mut t, at);
    let popup = t.popup().expect("the list opens");
    // the app closes the dialog (a timeout, an answer from a server)
    t.app.close_dialog(&mut t.ui, d, "cancel");
    t.update();
    t.advance(1.0);
    t.advance(1.0);
    assert!(!alive(&t, d) && !alive(&t, popup), "the dialog and the list in it are gone");
    assert!(t.app.open_dialogs().is_empty());
    assert!(!t.app.popup_open(), "Widgets still says a popup is open");
    assert!(key(&mut t, Key::Char('n'), Modifiers { ctrl: true, ..NONE }).contains(&"file.new/click".to_string()), "the shortcut works again");
}

/// Probe: a context menu opened twice, and menus opened over each other,
/// leave one popup, and none after Escape.
#[test]
fn menus_opened_over_each_other() {
    let mut t = Test::open(PAGE);
    let ctx = t.by_id("ctx");
    t.app.open_context_menu(&mut t.ui, ctx, 300.0, 300.0).unwrap();
    t.app.open_context_menu(&mut t.ui, ctx, 320.0, 310.0).unwrap();
    t.update();
    assert_eq!(popups(&t), 1);
    let at = t.at("file");
    click(&mut t, at);
    assert_eq!(popups(&t), 1);
    t.app.open_context_menu(&mut t.ui, ctx, 320.0, 310.0).unwrap();
    t.update();
    assert_eq!(popups(&t), 1);
    key(&mut t, Key::Right, NONE);
    key(&mut t, Key::Left, NONE);
    key(&mut t, Key::Down, NONE);
    key(&mut t, Key::Escape, NONE);
    key(&mut t, Key::Escape, NONE);
    assert_eq!(popups(&t), 0);
    assert!(!t.app.popup_open());
    // the menu bar goes away while one of its menus is open
    click(&mut t, at);
    assert!(t.app.popup_open());
    let bar = t.by_id("bar");
    t.ui.destroy(bar).unwrap();
    t.update();
    for k in [Key::Right, Key::Left, Key::Down, Key::Up, Key::Enter, Key::Escape] {
        key(&mut t, k, NONE);
    }
    t.update();
}

/// Probe: dialogs closed out of order, and a dialog whose opener is gone,
/// leave no modal scope and no focus on a dead node.
#[test]
fn dialogs_closed_out_of_order() {
    let mut t = Test::open(PAGE);
    let field = t.by_id("field");
    t.ui.focus(Some(field));
    t.update();
    let a = t.app.confirm(&mut t.ui, "A", "", "a").unwrap();
    t.update();
    let b = t.app.confirm(&mut t.ui, "B", "", "b").unwrap();
    t.update();
    let c = t.app.prompt(&mut t.ui, "C", "", "text", "c").unwrap();
    t.update();
    // the one in the middle, then the first, then the top
    t.app.close_dialog(&mut t.ui, b, "ok");
    t.update();
    t.app.close_dialog(&mut t.ui, a, "ok");
    t.update();
    // the node that had the focus before goes away
    t.ui.destroy(field).unwrap();
    t.update();
    t.app.close_dialog(&mut t.ui, c, "ok");
    t.app.close_dialog(&mut t.ui, c, "ok");
    t.update();
    t.advance(1.0);
    t.advance(1.0);
    assert!(t.app.open_dialogs().is_empty());
    assert_eq!(t.ui.modal_scope(), None, "no dialog is open, the page takes input again");
    assert!(t.ui.focused().is_none_or(|f| alive(&t, f)), "the focus is on a dead node");
    // the page works
    let at = t.at("btn");
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    t.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: NONE });
    let names = Test::names(&t.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary }));
    assert!(names.contains(&"btn/click".to_string()), "{names:?}");
}

/// Probe: a dialog destroyed by the app (not closed) while it is open,
/// alone and under another one.
#[test]
fn dialog_destroyed_while_open() {
    let mut t = Test::open(PAGE);
    let a = t.app.confirm(&mut t.ui, "A", "", "a").unwrap();
    t.update();
    let b = t.app.confirm(&mut t.ui, "B", "", "b").unwrap();
    t.update();
    t.ui.destroy(a).unwrap();
    t.update();
    key(&mut t, Key::Tab, NONE);
    key(&mut t, Key::Escape, NONE);
    t.advance(1.0);
    t.advance(1.0);
    let _ = b;
    assert!(t.app.open_dialogs().is_empty(), "{:?}", t.app.open_dialogs());
    assert_eq!(t.ui.modal_scope(), None);
    let c = t.app.confirm(&mut t.ui, "C", "", "c").unwrap();
    t.update();
    t.ui.destroy(c).unwrap();
    t.update();
    t.advance(1.0);
    assert!(t.app.open_dialogs().is_empty());
    assert_eq!(t.ui.modal_scope(), None, "the dialog is destroyed, but the page stays inert");
}

/// Probe: toasts with odd timeouts, dismissed twice, with timers that
/// fire after the dismiss.
#[test]
fn toast_timers() {
    let mut t = Test::open(PAGE);
    let a = t.app.toast(&mut t.ui, "a", ToastKind::Info, 0.5).unwrap();
    let b = t.app.toast(&mut t.ui, "b", ToastKind::Error, f64::NAN).unwrap();
    let c = t.app.toast(&mut t.ui, "c", ToastKind::Info, -1.0).unwrap();
    let d = t.app.toast(&mut t.ui, "d", ToastKind::Info, 1e300).unwrap();
    t.update();
    t.app.toast_action(&mut t.ui, a, "Undo", "undo").unwrap();
    t.app.dismiss_toast(&mut t.ui, a);
    t.app.dismiss_toast(&mut t.ui, a);
    assert!(t.app.toast_action(&mut t.ui, a, "Undo", "undo").is_ok());
    t.advance(0.6);
    t.advance(0.6);
    assert!(!alive(&t, a));
    t.app.dismiss_toast(&mut t.ui, a);
    assert!(t.app.toast_action(&mut t.ui, a, "Undo", "undo").is_err());
    assert_eq!(t.app.toasts(), [b, c, d]);
    for n in [b, c, d] {
        t.app.dismiss_toast(&mut t.ui, n);
    }
    t.advance(1.0);
    t.advance(1.0);
    assert!(t.app.toasts().is_empty());
    // many at once: the oldest go
    let made: Vec<NodeId> = (0..30).map(|i| t.app.toast(&mut t.ui, &format!("t{i}"), ToastKind::Info, 0.2).unwrap()).collect();
    t.update();
    t.advance(1.0);
    t.advance(1.0);
    t.advance(1.0);
    assert!(t.app.toasts().is_empty());
    assert!(made.iter().all(|&n| !alive(&t, n)), "a toast node is left");
}
