//! Form validation, headless: rules, states for CSS, messages in two
//! languages, the accessible description, and submit.

use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Ui, Value, atoms};
use rf_app_kit::{Forms, Message};
use rf_widgets::Widgets;

const FORM: &str = r#"
<box style="padding: 10">
  <style>
    input { height: 20; width: 100 }
    input:valid { width: 99 }
    input:invalid { width: 98 }
    input:user-invalid { width: 97 }
  </style>
  <form id="f" on-submit="signup" style="gap: 4">
    <input id="email" required pattern="[^@ ]+@[^@ ]+\.[a-z]+"/>
    <field-error id="email-error" for="email"/>
    <input id="name" min-length="3" max-length="8"/>
    <field-error for="name"/>
    <input id="age" min="2.5" max="130"/>
    <field-error id="age-error" for="age"/>
    <input id="user" validate="free"/>
    <field-error id="user-error" for="user" message-key="user.taken"/>
    <select id="plan" required><option value="a">A</option></select>
    <checkbox id="terms" required>I agree</checkbox>
    <number-field id="n" value="5" validate="even"/>
    <button id="go" on-click="form:submit"><text>Go</text></button>
  </form>
</box>"#;

struct T {
    ui: Ui,
    w: Widgets,
    forms: Forms,
}

impl T {
    fn new() -> T {
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        rf_app_kit::register(&mut ui).unwrap();
        let root = ui.load_markup(FORM).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(600.0, 600.0);
        let w = Widgets::new(&mut ui).unwrap();
        let mut forms = Forms::new();
        forms.add_validator("free", |v| (v.as_str() == Some("admin")).then(|| Message::new("validation.taken", "", "That name is taken.")));
        forms.add_validator("even", |v| match v {
            Value::Float(f) if f % 2.0 != 0.0 => Some(Message::new("validation.even", "", "Use an even number.")),
            _ => None,
        });
        let mut t = T { ui, w, forms };
        t.frame();
        t
    }

    fn frame(&mut self) {
        for _ in 0..3 {
            self.ui.update(600.0, 600.0);
            self.w.frame(&mut self.ui);
            self.forms.frame(&mut self.ui);
        }
        self.ui.update(600.0, 600.0);
    }

    fn input(&mut self, e: Input) -> Vec<Action> {
        let actions = self.w.input(&mut self.ui, e);
        let out = self.forms.filter(&mut self.ui, actions);
        self.frame();
        out
    }

    fn click(&mut self, id: &str) -> Vec<Action> {
        let r = self.ui.layout(self.node(id)).unwrap().rect;
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let mut out = self.input(Input::PointerMove { x, y });
        out.extend(self.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
        out.extend(self.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
        out
    }

    fn node(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap_or_else(|| panic!("#{id}"))
    }

    fn validity(&self, id: &str) -> String {
        match self.ui.get(self.node(id), atoms::VALIDITY).unwrap() {
            Value::Atom(a) => self.ui.context().atom_name(a).unwrap().to_string(),
            v => format!("{v:?}"),
        }
    }

    fn width(&self, id: &str) -> f32 {
        self.ui.layout(self.node(id)).unwrap().rect.width
    }

    /// The error text, or None while it is hidden.
    fn error(&self, id: &str) -> Option<String> {
        let n = self.node(id);
        let shown = self.ui.layout(n).is_some_and(|l| l.rect.height > 0.0);
        shown.then(|| self.ui.shown_text(n))
    }

    fn type_into(&mut self, id: &str, text: &str) {
        let n = self.node(id);
        self.ui.set(n, atoms::TEXT, text).unwrap();
        self.frame();
    }
}

#[test]
fn states_messages_and_submit() {
    let mut t = T::new();
    // before the user did anything: wrong fields are invalid, not user-invalid
    assert_eq!(t.validity("email"), "invalid");
    assert_eq!(t.validity("name"), "valid", "an empty optional field");
    assert_eq!(t.validity("plan"), "invalid");
    assert_eq!(t.validity("terms"), "invalid");
    assert_eq!(t.validity("n"), "invalid", "5 is odd");
    assert_eq!((t.width("email"), t.width("name")), (98.0, 99.0), ":invalid and :valid");
    assert_eq!(t.error("email-error"), None);
    assert!(!t.forms.is_valid(t.node("f")));

    // a submit shows every problem and focuses the first wrong field
    let out = t.click("go");
    assert!(out.is_empty(), "no submit while wrong: {out:?}");
    assert_eq!(t.validity("email"), "user-invalid");
    assert_eq!(t.width("email"), 97.0, ":user-invalid");
    assert_eq!(t.error("email-error").as_deref(), Some("Fill in this field."));
    assert_eq!(t.ui.editing(), Some(t.node("email")));
    // the field is described by its message
    let email = t.node("email");
    assert_eq!(t.ui.get(email, atoms::DESCRIBED_BY).unwrap().as_str(), Some("email-error"));
    assert!(t.ui.dump_accessibility().contains("description=\"Fill in this field.\""), "{}", t.ui.dump_accessibility());

    // typing: the message follows the first broken rule
    t.type_into("email", "me@example");
    assert_eq!(t.error("email-error").as_deref(), Some("Use the format asked for."));
    t.type_into("email", "me@example.com");
    assert_eq!(t.validity("email"), "user-valid"); // (right after the user changed it: also :user-valid)
    assert_eq!(t.error("email-error"), None);
    t.type_into("name", "Al");
    assert_eq!(t.forms.error(t.node("name")).map(|m| m.key.as_str()), Some("validation.min-length"));
    t.type_into("name", "Alexander the Great");
    assert_eq!(t.forms.error(t.node("name")).map(|m| m.args.as_str()), Some("max=8"));
    t.type_into("name", "Alex");
    t.type_into("age", "abc");
    assert_eq!(t.error("age-error").as_deref(), Some("Enter a number."));
    t.type_into("age", "1");
    assert_eq!(t.error("age-error").as_deref(), Some("Enter 2.5 or more."));

    // the language table has the messages; numbers in them are written its way
    t.ui.set_language_text("de", "locale.decimal = ,\nvalidation.min = Mindestens {min:number}.\nuser.taken = Der Name ist vergeben.\n");
    t.frame();
    assert_eq!(t.error("age-error").as_deref(), Some("Mindestens 2,5."));
    t.type_into("age", "2,5"); // German numbers are read too
    assert_eq!(t.validity("age"), "user-valid");

    // custom validators, and message-key on the error element
    t.type_into("user", "admin");
    assert_eq!(t.error("user-error").as_deref(), Some("Der Name ist vergeben."));
    t.type_into("user", "alex");

    // widgets: a select needs a value, a checkbox must be checked
    let (plan, terms, n) = (t.node("plan"), t.node("terms"), t.node("n"));
    t.ui.set(plan, "value", "a").unwrap();
    t.ui.set(terms, atoms::CHECKED, true).unwrap();
    t.ui.set(n, "value", 4.0).unwrap();
    t.frame();
    for id in ["plan", "terms", "n"] {
        assert_eq!(t.validity(id), "user-valid", "{id}");
    }
    assert!(t.forms.is_valid(t.node("f")));

    // now the submit goes through, as the form's own action
    let out = t.click("go");
    let names: Vec<String> = out.iter().map(|a| format!("{}/{}", a.name, a.event)).collect();
    assert_eq!(names, ["signup/submit"]);
    assert_eq!(out[0].node, t.node("f"));

    // Enter in an input submits too
    t.ui.focus(Some(email));
    let out = t.input(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    assert_eq!(out.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["signup"]);

    // reset: fields are untouched again
    let f = t.node("f");
    t.forms.reset(&mut t.ui, f);
    t.type_into("email", "");
    assert_eq!(t.validity("email"), "user-invalid", "changed after the reset");
    assert!(t.forms.take_warnings().is_empty());
    assert!(t.ui.take_warnings().is_empty());
}

#[test]
fn bad_rules_are_reported() {
    let mut ui = Ui::with_threads(1);
    rf_app_kit::register(&mut ui).unwrap();
    let root = ui.load_markup(r#"<form><input id="a" pattern="(ab" text="x"/><input id="b" validate="nope" text="y"/></form>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let mut forms = Forms::new();
    forms.frame(&mut ui);
    let w = forms.take_warnings();
    assert_eq!(w.len(), 2, "{w:#?}");
    assert!(w[0].contains("<input id=\"a\">") && w[0].contains("'(' without ')'"), "{w:#?}");
    assert!(w[1].contains("no validator named 'nope'"), "{w:#?}");
}

const PICKERS: &str = r#"
<box style="padding: 10">
  <form id="f" on-submit="book" style="gap: 4">
    <combo-box id="city" required style="width: 150"><option>Berlin</option><option>Paris</option></combo-box>
    <field-error id="city-error" for="city"/>
    <date-picker id="day" required min="2026-01-01" max="2026-06-30" style="width: 150"/>
    <field-error id="day-error" for="day"/>
    <time-picker id="at" required/>
    <field-error id="at-error" for="at"/>
    <radio-group id="size" required validate="not-xl"><radio value="m">M</radio><radio value="xl">XL</radio></radio-group>
    <field-error id="size-error" for="size"/>
    <button id="go" on-click="form:submit"><text>Go</text></button>
  </form>
</box>"#;

const GERMAN: &str = "
locale.date = dd.MM.yyyy
validation.required = Bitte ausfüllen.
validation.date = Bitte ein Datum eingeben.
validation.date-min = Frühestens am {min:date}.
validation.date-max = Spätestens am {max:date}.
size.xl = XL ist ausverkauft.
";

impl T {
    fn with(markup: &str) -> T {
        let mut ui = Ui::with_threads(1);
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
        rf_app_kit::register(&mut ui).unwrap();
        let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(600.0, 600.0);
        let w = Widgets::new(&mut ui).unwrap();
        let mut forms = Forms::new();
        forms.add_validator("not-xl", |v| (v.as_str() == Some("xl")).then(|| Message::new("size.xl", "", "XL is sold out.")));
        let mut t = T { ui, w, forms };
        t.frame();
        t
    }

    fn set(&mut self, id: &str, value: &str) {
        let n = self.node(id);
        self.ui.set(n, "value", value).unwrap();
        self.frame();
    }
}

#[test]
fn pickers_combo_and_radios_are_fields() {
    let mut t = T::with(PICKERS);
    for id in ["city", "day", "at", "size"] {
        assert_eq!(t.validity(id), "invalid", "{id}: required and empty");
    }
    // a submit shows the messages; the focus goes into the first wrong widget
    assert!(t.click("go").is_empty());
    for id in ["city", "day", "at", "size"] {
        assert_eq!(t.validity(id), "user-invalid", "{id}");
        assert_eq!(t.error(&format!("{id}-error")).as_deref(), Some("Fill in this field."), "{id}");
        assert_eq!(t.ui.get(t.node(id), atoms::DESCRIBED_BY).unwrap().as_str(), Some(format!("{id}-error").as_str()));
    }
    let city_input = rf_widgets::tree::children(&t.ui, t.node("city"))[0];
    assert_eq!(t.ui.focused(), Some(city_input));

    // values make them right; min and max of a date are rules too
    t.set("city", "Paris");
    t.set("at", "09:30");
    t.set("size", "m");
    t.set("day", "2026-12-24");
    assert_eq!(t.error("day-error").as_deref(), Some("Choose 2026-06-30 or earlier."));
    t.set("day", "2025-12-24");
    assert_eq!(t.error("day-error").as_deref(), Some("Choose 2026-01-01 or later."));
    t.set("day", "2026-02-30");
    assert_eq!(t.error("day-error").as_deref(), Some("Enter a date."));
    t.set("size", "xl");
    assert_eq!(t.error("size-error").as_deref(), Some("XL is sold out."));

    // in German: the messages, and the date written the language's way
    t.ui.set_language_text("de", GERMAN);
    t.frame();
    assert_eq!(t.error("day-error").as_deref(), Some("Bitte ein Datum eingeben."));
    t.set("day", "2026-07-01");
    assert_eq!(t.error("day-error").as_deref(), Some("Spätestens am 30.06.2026."));
    assert_eq!(t.error("size-error").as_deref(), Some("XL ist ausverkauft."));
    t.set("city", "");
    assert_eq!(t.error("city-error").as_deref(), Some("Bitte ausfüllen."));

    // all right: the submit goes through
    t.set("city", "Berlin");
    t.set("day", "2026-06-30");
    t.set("size", "m");
    for id in ["city", "day", "at", "size"] {
        assert_eq!(t.validity(id), "user-valid", "{id}");
        assert_eq!(t.error(&format!("{id}-error")), None);
    }
    let out = t.click("go");
    assert_eq!(out.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["book"]);
    assert!(t.forms.take_warnings().is_empty());
}

#[test]
fn fields_added_later_are_found() {
    let mut t = T::new();
    let v = t.ui.context().structure_version();
    // a value change is no new structure
    t.type_into("name", "Alex");
    assert_eq!(t.ui.context().structure_version(), v);
    // a new field in the form is found at the next frame
    let f = t.node("f");
    let more = t.ui.load_markup(r#"<input id="late" required/>"#).unwrap();
    t.ui.append_child(f, more).unwrap();
    t.frame();
    assert_eq!(t.validity("late"), "invalid");
    t.type_into("late", "x");
    assert_eq!(t.validity("late"), "user-valid");
}

// ---- an HTML page (the HTML preset) ---------------------------------------------

const HTML_FORM: &str = r#"<link rel="preset" href="html">
<form id="f" on-submit="signup" on-reset="cleared">
  <label for="email">Email</label> <input id="email" name="email" type="email" required>
  <input id="name" name="name" minlength="3" maxlength="8" value="Ada">
  <input id="qty" name="qty" type="text" min="0" max="10" step="2" value="4">
  <input id="terms" name="terms" type="checkbox" required>
  <button id="go">Sign up</button>
  <button id="clear" type="reset">Clear</button>
</form>"#;

#[test]
fn an_html_form_is_validated_and_submits_its_data() {
    let mut t = T::with(HTML_FORM);
    assert_eq!(t.ui.get(t.node("name"), "min-length").unwrap(), Value::Int(3));
    // a submit button of an HTML form: the form is checked first
    let a = t.click("go");
    assert!(!a.iter().any(|a| a.event == "submit"), "{a:?}");
    assert_eq!(t.validity("email"), "user-invalid");
    assert_eq!(t.forms.error(t.node("email")).map(|m| m.key.as_str()), Some("validation.required"));
    t.type_into("email", "nope");
    assert_eq!(t.forms.error(t.node("email")).map(|m| m.key.as_str()), Some("validation.email"), "type=email has its own rule");
    t.type_into("email", "ada@example.org");
    // step: 4 is 0 + 2 steps, 5 is not
    t.type_into("qty", "5");
    assert_eq!(t.forms.error(t.node("qty")).map(|m| m.key.as_str()), Some("validation.step"));
    t.type_into("qty", "6");
    let terms = t.node("terms");
    rf_widgets::check::set_checked(&mut t.ui, terms, true).unwrap();
    t.frame();
    let a = t.click("go");
    let s = a.iter().find(|a| a.event == "submit").unwrap_or_else(|| panic!("{a:?}"));
    assert_eq!((&*s.name, s.payload.as_str()), ("signup", Some("email=ada%40example.org&name=Ada&qty=6&terms=on")));
    // a reset button: the first values come back
    let a = t.click("clear");
    assert!(a.iter().any(|a| &*a.name == "cleared" && a.event == "reset"), "{a:?}");
    assert_eq!(t.ui.get(t.node("qty"), "text").unwrap(), Value::from("4"));
    assert_eq!(t.ui.get(t.node("email"), "text").unwrap(), Value::from(""));
}
