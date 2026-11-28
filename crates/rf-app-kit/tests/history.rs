//! Undo for a UI, headless: widget changes recorded for free, data
//! bindings, the Edit menu labels and the standard shortcuts.

use renderfi::{Action, Input, Key, Modifiers, Ui, Value, atoms};
use rf_app_kit::history::{self, UndoMenu, ValueTracker};
use rf_app_kit::{Owned, SetValue, UndoStack};
use rf_widgets::{Widgets, number, slider};

const APP: &str = r#"
<box style="padding: 10; gap: 6">
  <menu-bar>
    <menu title="Edit" title-key="menu.edit">
      <menu-item id="undo" on-click="edit.undo" shortcut="Ctrl+Z" text-key="edit.undo">Undo</menu-item>
      <menu-item id="redo" on-click="edit.redo" shortcut="Ctrl+Shift+Z, Ctrl+Y" text-key="edit.redo">Redo</menu-item>
    </menu>
  </menu-bar>
  <box style="flex-direction: row; gap: 4">
    <text>Width</text>
    <number-field id="width" value={doc.width} step="1" precision="0" on-change="width"/>
  </box>
  <number-field id="echo" value={doc.width}/>
  <slider id="opacity" label="Opacity" value="0.5" step="0.1" on-change="opacity"/>
  <input id="title" label="Title" on-change="title"/>
</box>"#;

struct T {
    ui: Ui,
    w: Widgets,
    stack: UndoStack<Owned<Ui>>,
    tracker: ValueTracker,
    menu: UndoMenu,
}

impl T {
    fn new() -> T {
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        ui.set_data("doc.width", 10.0);
        let root = ui.load_markup(APP).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(600.0, 400.0);
        let w = Widgets::new(&mut ui).unwrap();
        let mut tracker = ValueTracker::new();
        tracker.watch(&ui, root);
        let menu = UndoMenu::new(&ui);
        let mut t = T { ui, w, stack: UndoStack::new(), tracker, menu };
        t.frame();
        t
    }

    fn frame(&mut self) {
        for _ in 0..2 {
            self.ui.update(600.0, 400.0);
            self.w.frame(&mut self.ui);
            self.tracker.frame(&self.ui);
            self.menu.update(&mut self.ui, &self.stack);
        }
        self.ui.update(600.0, 400.0);
    }

    /// One event through the widgets, then what an app does with the actions.
    fn input(&mut self, e: Input) {
        for a in self.w.input(&mut self.ui, e) {
            self.handle(&a);
        }
        self.frame();
    }

    fn handle(&mut self, a: &Action) {
        if history::handle_action(&mut self.stack, &mut self.ui, a) {
            return;
        }
        if let Some(cmd) = self.tracker.change(&mut self.ui, a, None) {
            self.stack.record(cmd);
        }
    }

    fn key(&mut self, key: Key, mods: Modifiers) {
        self.input(Input::Key { key: key.clone(), pressed: true, mods });
        self.input(Input::Key { key, pressed: false, mods });
    }

    fn node(&self, id: &str) -> renderfi::NodeId {
        self.ui.find(id).unwrap()
    }
}

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };
const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, alt: false, logo: false };

#[test]
fn widget_changes_undo_with_the_shortcuts() {
    let mut t = T::new();
    let (undo, redo) = t.menu.items();
    let (undo, redo) = (undo.unwrap(), redo.unwrap());
    assert_eq!(t.ui.get(undo, atoms::DISABLED).unwrap(), Value::Bool(true), "nothing to undo yet");

    // the number field is bound to doc.width: arrow keys change it
    let width = t.node("width");
    t.ui.focus(Some(width));
    t.key(Key::Up, Modifiers::default());
    t.key(Key::Up, Modifiers::default());
    assert_eq!(number::value(&t.ui, width), 12.0);
    assert_eq!(t.ui.data("doc.width"), Some(&Value::Float(12.0)), "the store follows the widget");
    assert_eq!(number::value(&t.ui, t.node("echo")), 12.0, "and so does everything bound to it");
    assert_eq!(t.stack.undo_count(), 1, "two quick steps merge");
    assert_eq!(t.stack.undo_label(), Some("Width"), "named by the label next to it");
    assert_eq!(t.ui.shown_text(undo), "Undo Width");
    assert_eq!(t.ui.get(undo, atoms::DISABLED).unwrap(), Value::Bool(false));
    assert_eq!(t.ui.get(redo, atoms::DISABLED).unwrap(), Value::Bool(true));

    // the slider is not bound: its property is recorded
    t.stack.seal();
    let opacity = t.node("opacity");
    t.ui.focus(Some(opacity));
    t.key(Key::Right, Modifiers::default());
    assert!((slider::value(&t.ui, opacity) - 0.6).abs() < 1e-9);
    assert_eq!(t.stack.undo_label(), Some("Opacity"));

    // Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z: the menu items' shortcuts
    t.ui.focus(None);
    t.key(Key::Char('z'), CTRL);
    assert!((slider::value(&t.ui, opacity) - 0.5).abs() < 1e-9);
    assert_eq!(t.ui.shown_text(redo), "Redo Opacity");
    t.key(Key::Char('z'), CTRL);
    assert_eq!(number::value(&t.ui, width), 10.0);
    assert_eq!(t.ui.data("doc.width"), Some(&Value::Float(10.0)));
    assert_eq!(number::value(&t.ui, t.node("echo")), 10.0);
    assert_eq!(t.ui.get(undo, atoms::DISABLED).unwrap(), Value::Bool(true));
    assert_eq!(t.ui.shown_text(undo), "Undo");
    t.key(Key::Char('y'), CTRL);
    assert_eq!(number::value(&t.ui, width), 12.0);
    t.key(Key::Char('z'), CTRL_SHIFT);
    assert!((slider::value(&t.ui, opacity) - 0.6).abs() < 1e-9);
    assert!(!t.stack.can_redo());

    // labels in another language
    t.ui.set_language_text("de", "edit.undo = Rückgängig\nedit.undo.named = Rückgängig: {action}\n");
    t.frame();
    assert_eq!(t.ui.shown_text(undo), "Rückgängig: Opacity");

    // text typed into an input is undone by the app's stack once the field is left
    let title = t.node("title");
    t.ui.focus(Some(title));
    t.input(Input::Text("Hi".into()));
    t.ui.focus(None);
    assert_eq!(t.stack.undo_label(), Some("Title"));
    t.key(Key::Char('z'), CTRL);
    assert_eq!(t.ui.get(title, atoms::TEXT).unwrap().as_str().unwrap_or(""), "");

    // a value the app sets from code is not a step, and the next step starts from it
    t.ui.set(opacity, "value", 0.9).unwrap();
    t.frame();
    t.stack.seal();
    t.ui.focus(Some(opacity));
    t.key(Key::Left, Modifiers::default());
    t.ui.focus(None);
    t.key(Key::Char('z'), CTRL);
    assert!((slider::value(&t.ui, opacity) - 0.9).abs() < 1e-9);
}

#[test]
fn set_value_commands_merge_and_save() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><text id="t" text={doc.name}/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let t = ui.find("t").unwrap();
    let mut stack: UndoStack<Owned<Ui>> = UndoStack::new();
    let a = SetValue::data(&ui, "doc.name", "Cube", "Rename");
    stack.push(&mut ui, a);
    stack.mark_clean();
    let b = SetValue::property(&ui, t, atoms::TEXT, "Sphere", "Rename");
    stack.push(&mut ui, b);
    assert!(stack.is_dirty());
    assert_eq!(ui.get(t, atoms::TEXT).unwrap().as_str(), Some("Sphere"));
    stack.undo(&mut ui);
    assert!(!stack.is_dirty());
    assert_eq!(ui.get(t, atoms::TEXT).unwrap().as_str(), Some("Cube"));
    stack.undo(&mut ui);
    assert_eq!(ui.data("doc.name"), Some(&Value::Null));
    // two changes of one property merge, and a change back to the start disappears
    stack.clear();
    let start = ui.get(t, atoms::TEXT).unwrap();
    let c = SetValue::property(&ui, t, atoms::TEXT, "A", "Edit");
    stack.push(&mut ui, c);
    let d = SetValue::property(&ui, t, atoms::TEXT, "B", "Edit");
    stack.push(&mut ui, d);
    assert_eq!(stack.undo_count(), 1);
    let back = SetValue::property(&ui, t, atoms::TEXT, start, "Edit");
    stack.push(&mut ui, back);
    assert_eq!(stack.undo_count(), 0);
}
