//! The app kit (docs/guide/app-kit.md and cookbook recipes): undo and
//! redo, form validation, numbers and dates per language.
//!
//!   cargo run --release -p renderfi --example guide_appkit   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::locale::{Date, DateTime, Digits, Locale};
use renderfi::{Action, Key, Modifiers, Ui, Value, atoms};
use rf_app_kit::history::{self, UndoMenu, ValueTracker};
use rf_app_kit::{Command, Forms, Limit, Message, Owned, UndoStack};
use std::any::Any;
use std::time::Duration;

pub fn main() {
    commands();
    undo_editor();
    sign_up_form();
    numbers_and_dates();
}

// region: command
/// The app's document: shapes with a position. It knows nothing about the UI.
#[derive(Default)]
pub struct Drawing {
    pub shapes: Vec<(String, f32, f32)>,
}

/// Move one shape. Undo puts it back.
pub struct Move {
    pub shape: usize,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub label: String,
}

impl Move {
    pub fn new(d: &Drawing, shape: usize, to: (f32, f32)) -> Move {
        let (name, x, y) = &d.shapes[shape];
        Move { shape, from: (*x, *y), to, label: format!("Move {name}") }
    }
}

impl Command<Owned<Drawing>> for Move {
    fn apply(&mut self, d: &mut Drawing) {
        (d.shapes[self.shape].1, d.shapes[self.shape].2) = self.to;
    }
    fn revert(&mut self, d: &mut Drawing) {
        (d.shapes[self.shape].1, d.shapes[self.shape].2) = self.from;
    }
    fn label(&self) -> &str {
        &self.label
    }
    // the moves of one shape during a drag merge into one step
    fn merge_key(&self) -> Option<u64> {
        Some(self.shape as u64)
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        match next.downcast_ref::<Move>() {
            Some(n) if n.shape == self.shape => {
                self.to = n.to; // keep where it started, take where it ends
                true
            }
            _ => false,
        }
    }
    fn is_noop(&self) -> bool {
        self.from == self.to
    }
}

pub fn commands() {
    let mut doc = Drawing { shapes: vec![("Cube".into(), 0.0, 0.0), ("Light".into(), 5.0, 5.0)] };
    let mut stack: UndoStack<Owned<Drawing>> = UndoStack::new();
    stack.set_limit(Limit { steps: 200, bytes: 16 << 20 });
    stack.set_merge_window(Duration::from_millis(800));

    // a drag sends many moves; they become one step
    for x in 1..=10 {
        let m = Move::new(&doc, 0, (x as f32, 0.0));
        stack.push(&mut doc, m);
    }
    stack.seal(); // the drag ended: the next move is a new step
    assert_eq!((stack.undo_count(), stack.undo_label()), (1, Some("Move Cube")));

    // a transaction: several commands, one step
    stack.begin("Align All");
    for i in 0..doc.shapes.len() {
        let m = Move::new(&doc, i, (0.0, 9.0));
        stack.push(&mut doc, m);
    }
    stack.commit();
    assert_eq!(stack.undo_label(), Some("Align All"));

    // unsaved changes
    stack.mark_clean(); // after saving the file
    assert!(!stack.is_dirty());
    stack.undo(&mut doc);
    assert!(stack.is_dirty() && doc.shapes[1].2 == 5.0);
    stack.redo(&mut doc);
    assert!(!stack.is_dirty(), "back at the saved state");
}
// endregion

// region: editor
const EDITOR: &str = r##"
<box class="app">
  <menu-bar>
    <menu title="Edit" title-key="menu.edit">
      <menu-item on-click="edit.undo" shortcut="Ctrl+Z" text-key="edit.undo">Undo</menu-item>
      <menu-item on-click="edit.redo" shortcut="Ctrl+Shift+Z, Ctrl+Y" text-key="edit.redo">Redo</menu-item>
    </menu>
  </menu-bar>
  <box class="card">
    <box class="row"><text class="label">Width</text>
      <number-field id="width" class="grow" value={box.width} step="1" precision="0" unit=" px" on-change="box.width"/></box>
    <box class="row"><text class="label">Rounded</text>
      <checkbox id="rounded" on-change="box.rounded">Round corners</checkbox></box>
    <text id="saved" class="muted" text="Saved"/>
  </box>
</box>"##;

/// An editor whose only document is the UI's data and widgets: undo comes for free.
pub struct Editor {
    pub h: Harness,
    pub stack: UndoStack<Owned<Ui>>,
    pub tracker: ValueTracker,
    pub menu: UndoMenu,
}

impl Editor {
    pub fn open() -> Editor {
        let mut ui = base_ui();
        ui.set_data("box.width", 120.0);
        let h = Harness::new(ui, EDITOR, (420.0, 200.0));
        let mut tracker = ValueTracker::new();
        tracker.watch(&h.ui, h.ui.context().root().unwrap()); // every widget with an on-change
        let menu = UndoMenu::new(&h.ui);
        Editor { h, stack: UndoStack::new(), tracker, menu }
    }

    /// The actions of one input event.
    pub fn handle(&mut self, actions: Vec<Action>) {
        for a in actions {
            // Edit > Undo, Edit > Redo and their shortcuts
            if history::handle_action(&mut self.stack, &mut self.h.ui, &a) {
                continue;
            }
            // a widget changed its value: keep the change (it already happened)
            if let Some(cmd) = self.tracker.change(&mut self.h.ui, &a, None) {
                self.stack.record(cmd);
            }
        }
        self.frame();
    }

    /// After each update: the menu labels and the saved state follow the stack.
    pub fn frame(&mut self) {
        self.h.frame();
        self.tracker.frame(&self.h.ui);
        self.menu.update(&mut self.h.ui, &self.stack);
        let saved = self.h.ui.find("saved").unwrap();
        let text = if self.stack.is_dirty() { "Unsaved changes" } else { "Saved" };
        self.h.ui.set(saved, atoms::TEXT, text).unwrap();
        self.h.frame();
    }
}
// endregion

fn undo_editor() {
    let mut e = Editor::open();
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let a = e.h.press_on("width", Key::Up);
    e.handle(a);
    let a = e.h.click("rounded");
    e.handle(a);
    assert_eq!(e.h.ui.data("box.width"), Some(&Value::Float(121.0)));
    assert_eq!(e.stack.undo_label(), Some("Round corners")); // the accessible name
    e.h.ui.focus(None);
    let a = e.h.press(Key::Char('z'), ctrl);
    e.handle(a);
    assert_eq!(e.stack.undo_label(), Some("Width"));
    let undo = e.menu.items().0.unwrap();
    assert_eq!(e.h.ui.shown_text(undo), "Undo Width");
    // open the Edit menu for the picture
    let menu = first_menu(&e.h.ui);
    let a = e.h.click_at(e.h.center_of(menu), renderfi::PointerButton::Primary);
    e.handle(a);
    e.h.png("undo-editor");
}

fn first_menu(ui: &Ui) -> renderfi::NodeId {
    let ctx = ui.context();
    let menu = ctx.registry().find(ctx.intern("menu")).unwrap();
    ctx.tree().iter().find(|n| n.ty == menu).unwrap().id
}

// region: form
const SIGN_UP: &str = r##"
<box class="app">
  <style>
    .field:user-invalid { border-color: var(--danger) }
    field-error { color: var(--danger); font-size: 12 }
  </style>
  <form id="signup" class="card" on-submit="signup">
    <box class="row"><text class="label">Email</text>
      <input id="email" class="field grow" required pattern="[^@ ]+@[^@ ]+\.[a-z]+"/></box>
    <field-error for="email"/>
    <box class="row"><text class="label">User name</text>
      <input id="user" class="field grow" required min-length="3" max-length="16" pattern="[a-z0-9_]+" validate="free-name"/></box>
    <field-error for="user"/>
    <box class="row"><text class="label">Age</text>
      <input id="age" class="field grow" min="13" max="130"/></box>
    <field-error for="age"/>
    <checkbox id="terms" required>I agree to the terms</checkbox>
    <box class="row"><box class="grow"/>
      <button class="btn primary" on-click="form:submit"><text>Sign up</text></button></box>
  </form>
</box>"##;

/// Messages for the rules, in the language table (English is built in).
const GERMAN: &str = "
validation.required = Bitte ausfüllen.
validation.min-length = Mindestens {min} Zeichen.
validation.max-length = Höchstens {max} Zeichen.
validation.pattern = Das Format stimmt nicht.
validation.number = Bitte eine Zahl eingeben.
validation.min = Mindestens {min:number}.
validation.max = Höchstens {max:number}.
validation.taken = Dieser Name ist schon vergeben.
";

pub fn make_forms() -> Forms {
    let mut forms = Forms::new();
    // validate="free-name": the app's own rule
    forms.add_validator("free-name", |v| {
        let taken = ["admin", "root"];
        taken.contains(&v.as_str().unwrap_or("")).then(|| Message::new("validation.taken", "", "That name is taken."))
    });
    forms
}

/// One input event: the widgets, then the forms (a submit of a valid form
/// becomes the form's on-submit action).
pub fn form_input(h: &mut Harness, forms: &mut Forms, actions: Vec<Action>) -> Vec<Action> {
    let out = forms.filter(&mut h.ui, actions);
    form_frame(h, forms);
    out
}

/// A frame: update, widgets, then the forms show their state.
pub fn form_frame(h: &mut Harness, forms: &mut Forms) {
    h.frame();
    if forms.frame(&mut h.ui) {
        h.frame();
    }
}
// endregion

fn sign_up_form() {
    let mut ui = base_ui();
    rf_app_kit::register(&mut ui).unwrap();
    let mut h = Harness::new(ui, SIGN_UP, (460.0, 300.0));
    let mut forms = make_forms();
    form_frame(&mut h, &mut forms);
    let a = h.type_into("user", "admin");
    form_input(&mut h, &mut forms, a);
    let a = h.type_into("age", "9");
    form_input(&mut h, &mut forms, a);
    let a = h.click("signup"); // a click on the card does nothing
    assert!(form_input(&mut h, &mut forms, a).is_empty());
    let submit = h.ui.find_by_class("primary")[0];
    let a = h.click_at(h.center_of(submit), renderfi::PointerButton::Primary);
    assert!(form_input(&mut h, &mut forms, a).is_empty(), "wrong fields: no submit");
    assert_eq!(h.ui.editing(), h.ui.find("email"), "the first wrong field has the focus");
    h.ui.stop_edit();
    h.png("form-errors");
    h.ui.set_language_text("de", GERMAN);
    form_frame(&mut h, &mut forms);
    h.png("form-errors-de");
    h.ui.clear_language();
    for (id, text) in [("email", "ada@example.com"), ("user", "ada"), ("age", "36")] {
        let a = h.type_into(id, text);
        form_input(&mut h, &mut forms, a);
    }
    let terms = h.ui.find("terms").unwrap();
    h.ui.set(terms, atoms::CHECKED, true).unwrap();
    form_frame(&mut h, &mut forms);
    let a = h.click_at(h.center_of(submit), renderfi::PointerButton::Primary);
    let out = form_input(&mut h, &mut forms, a);
    assert_eq!(out.iter().map(|a| (&*a.name, a.event)).collect::<Vec<_>>(), [("signup", "submit")]);
    h.png("form-ok");
    assert!(forms.take_warnings().is_empty());
}

// region: locale
const PRICES: &str = r##"
<box class="app">
  <box class="card">
    <text text-key="order" text-args="n=3; total=1234.5; when=2026-11-26T14:05">Order of {n} items: {total:currency} on {when:date} at {when:time}</text>
    <text text-key="share" text-args="part=0.256">Share: {part:percent:1}</text>
    <text text-args="big=1234567.891">Plain: {big:number} or {big:number:~3}</text>
    <number-field style="width: 120" value="1.25" precision="2" unit=" m"/>
  </box>
</box>"##;

/// The `locale.*` keys say how a language writes numbers and dates.
const GERMAN_LOCALE: &str = "
locale.decimal = ,
locale.group = .
locale.currency = €
locale.currency-format = # ¤
locale.percent-format = # %
locale.date = dd.MM.yyyy
locale.time = HH:mm
locale.months = Januar, Februar, März, April, Mai, Juni, Juli, August, September, Oktober, November, Dezember
locale.days = Montag, Dienstag, Mittwoch, Donnerstag, Freitag, Samstag, Sonntag
order = {n} Artikel für {total:currency} am {when:date} um {when:time}
share = Anteil: {part:percent:1}
";

pub fn locale_in_code(ui: &mut Ui) {
    ui.set_language_text("de", GERMAN_LOCALE);
    let de = ui.locale();
    assert_eq!(de.format_number(1234.5, Digits::Fixed(2)), "1.234,50");
    assert_eq!(de.format_currency(9.5, Digits::Auto), "9,50 €");
    assert_eq!(de.parse_number("1.234,5"), Some(1234.5));
    let when = DateTime::parse("2026-11-26T14:05").unwrap();
    assert_eq!(de.format_date(&when, "EEEE, d. MMMM yyyy"), "Donnerstag, 26. November 2026");
    // English is the default
    let en = Locale::ENGLISH;
    assert_eq!(en.format_number(0.012345, Digits::Significant(2)), "0.012");
    assert_eq!(en.format_date(&when, "MMM d, h:mm a"), "Nov 26, 2:05 PM");
    // calendar math, shared with the date pickers
    let d = Date::new(2024, 1, 31).unwrap();
    assert_eq!(d.add_months(1), Date::new(2024, 2, 29).unwrap()); // the last day of a shorter month
    assert_eq!(d.weekday(), 2); // 0 = Monday: a Wednesday
    assert_eq!(Date::new(2026, 11, 26).unwrap().iso_week(), (2026, 48));
}
// endregion

fn numbers_and_dates() {
    let mut h = Harness::new(base_ui(), PRICES, (460.0, 160.0));
    h.png("locale-en");
    locale_in_code(&mut h.ui);
    h.frame();
    let first = h.ui.find_by_class("card")[0];
    let order = h.ui.context().node(first).unwrap().children[0];
    assert_eq!(h.ui.shown_text(order), "3 Artikel für 1.234,50 € am 26.11.2026 um 14:05");
    h.png("locale-de");
}
