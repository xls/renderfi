//! Cookbook recipes: forms and lists (docs/guide/cookbook.md).
//!
//!   cargo run --release -p renderfi --example guide_forms   # -> out/guide/*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Row, Ui, Value, atoms};
use rf_widgets::{check, color, number, select, slider};

pub fn main() {
    settings_form();
    validation();
    search_list();
    master_detail();
    notes_editor();
}

// region: settings
const SETTINGS: &str = r##"
<box class="app">
  <text class="title">Settings</text>
  <box class="card">
    <box class="row"><text class="label">Name</text>
      <input id="name" class="field grow" placeholder="Your name" on-change="name"/></box>
    <box class="row"><text class="label">Theme</text>
      <select id="theme" style="width: 110" value="dark" on-change="theme">
        <option value="dark">Dark</option>
        <option value="light">Light</option>
      </select></box>
    <box class="row"><text class="label">Volume</text>
      <slider id="volume" class="grow" max="100" step="1" value="40" on-change="volume"/></box>
    <box class="row"><text class="label">Font size</text>
      <number-field id="size" style="width: 110" value="13" min="8" max="32" step="1" precision="0" unit=" px" on-change="size"/></box>
    <box class="row"><text class="label">Accent color</text>
      <color-picker id="accent" style="width: 60" value="#4a8cff" on-change="accent"/></box>
    <checkbox id="notify" checked on-change="notify">Show notifications</checkbox>
    <toggle id="autosave" on-change="autosave">Save automatically</toggle>
  </box>
  <box class="row">
    <box class="grow"/>
    <button id="reset" class="btn" on-click="reset"><text>Reset</text></button>
    <button id="save" class="btn primary" on-click="save"><text>Save</text></button>
  </box>
</box>"##;

/// The app's own copy of the values. The UI never holds the truth.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub name: String,
    pub theme: String,
    pub volume: f64,
    pub size: f64,
    pub accent: u32,
    pub notify: bool,
    pub autosave: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { name: String::new(), theme: "dark".into(), volume: 40.0, size: 13.0, accent: 0xFF4A_8CFF, notify: true, autosave: false }
    }
}

/// The text of an `input`.
pub fn input_text(ui: &Ui, node: NodeId) -> String {
    match ui.get(node, atoms::TEXT) {
        Ok(Value::String(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// Apply one action to the settings. Returns true when the user chose Save.
pub fn settings_action(ui: &mut Ui, s: &mut Settings, a: &Action) -> bool {
    match &*a.name {
        "name" => s.name = input_text(ui, a.node),
        "theme" => s.theme = select::value(ui, a.node),
        "volume" => s.volume = slider::value(ui, a.node),
        "size" => s.size = number::value(ui, a.node),
        "accent" => s.accent = color::value(ui, a.node),
        "notify" => s.notify = check::checked(ui, a.node),
        "autosave" => s.autosave = check::checked(ui, a.node),
        "reset" => {
            *s = Settings::default();
            show_settings(ui, s);
        }
        "save" => return true,
        _ => {}
    }
    false
}

/// Put the values into the widgets (at start, and after Reset).
pub fn show_settings(ui: &mut Ui, s: &Settings) {
    let by_id = |ui: &Ui, id: &str| ui.find(id).expect("id in the markup");
    let (name, theme, volume) = (by_id(ui, "name"), by_id(ui, "theme"), by_id(ui, "volume"));
    let (size, accent) = (by_id(ui, "size"), by_id(ui, "accent"));
    let (notify, autosave) = (by_id(ui, "notify"), by_id(ui, "autosave"));
    ui.set(name, atoms::TEXT, s.name.as_str()).unwrap();
    select::set_value(ui, theme, &s.theme).unwrap();
    slider::set_value(ui, volume, s.volume).unwrap();
    number::set_value(ui, size, s.size).unwrap();
    color::set_value(ui, accent, s.accent).unwrap();
    check::set_checked(ui, notify, s.notify).unwrap();
    check::set_checked(ui, autosave, s.autosave).unwrap();
}
// endregion

fn settings_form() {
    let mut h = Harness::new(base_ui(), SETTINGS, (520.0, 400.0));
    let mut s = Settings::default();
    let mut saved = false;
    let mut handle = |h: &mut Harness, actions: Vec<Action>| {
        for a in actions {
            saved |= settings_action(&mut h.ui, &mut s, &a);
        }
    };
    let a = h.type_into("name", "Ada");
    handle(&mut h, a);
    let a = h.click("autosave");
    handle(&mut h, a);
    let a = h.press_on("volume", Key::Right);
    handle(&mut h, a);
    assert_eq!((s.name.as_str(), s.autosave, s.volume), ("Ada", true, 41.0));
    for a in h.click("reset") {
        saved |= settings_action(&mut h.ui, &mut s, &a);
    }
    assert!(!saved);
    assert_eq!(s, Settings::default());
    show_settings(&mut h.ui, &Settings { name: "Ada".into(), volume: 65.0, autosave: true, ..Settings::default() });
    h.png("settings-form");
}

// region: validation
const SIGN_UP: &str = r##"
<box class="app">
  <style>
    .hidden { display: none }
    .error { color: var(--rf-danger); font-size: 12 }
    .field.bad { border-color: var(--rf-danger) }
  </style>
  <text class="title">Sign up</text>
  <box class="card">
    <input id="email" class="field" placeholder="you@example.com" on-change="email"/>
    <text id="email-error" class="error hidden">That does not look like an email address.</text>
    <button id="submit" class="btn primary" on-click="submit" disabled><text>Create account</text></button>
  </box>
</box>"##;

pub fn email_ok(text: &str) -> bool {
    matches!(text.split_once('@'), Some((user, host)) if !user.is_empty() && host.contains('.') && !host.ends_with('.'))
}

/// Call it for every action. Shows or hides the error and enables the button.
pub fn validation_action(ui: &mut Ui, a: &Action) {
    if &*a.name != "email" {
        return;
    }
    let text = input_text(ui, a.node);
    let ok = email_ok(&text);
    let (error, submit) = (ui.find("email-error").unwrap(), ui.find("submit").unwrap());
    // show the error only when something is typed and it is wrong
    ui.set_class(error, "hidden", ok || text.is_empty()).unwrap();
    ui.set_class(a.node, "bad", !ok && !text.is_empty()).unwrap();
    ui.set(submit, atoms::DISABLED, !ok).unwrap();
}
// endregion

fn validation() {
    let mut h = Harness::new(base_ui(), SIGN_UP, (520.0, 220.0));
    for a in h.type_into("email", "ada@") {
        validation_action(&mut h.ui, &a);
    }
    h.frame();
    let submit = h.ui.find("submit").unwrap();
    assert_eq!(h.ui.get(submit, atoms::DISABLED), Ok(Value::Bool(true)));
    h.png("validation-bad");
    for a in h.type_into("email", "ada@example.com") {
        validation_action(&mut h.ui, &a);
    }
    assert_eq!(h.ui.get(submit, atoms::DISABLED), Ok(Value::Bool(false)));
    h.png("validation-ok");
}

// region: search-list
const FRUIT_LIST: &str = r##"
<box class="app">
  <style>
    .item { flex-direction: row; gap: 8; height: 26; padding: 0 8; align-items: center; border-radius: 4; cursor: pointer }
    .item:hover { background-color: var(--rf-button-hover) }
  </style>
  <input id="search" class="field" placeholder="Search fruit..." on-change="search"/>
  <box class="card grow" style="overflow: scroll">
    <repeat each={fruit} style="flex-direction: column; gap: 2">
      <box class="item" on-click={item.pick}>
        <text class="grow" text={item.name}/>
        <text class="muted" text={item.kind}/>
      </box>
    </repeat>
  </box>
  <text class="muted" text={count}/>
</box>"##;

const FRUIT: &[(&str, &str)] =
    &[("Apple", "pome"), ("Apricot", "stone"), ("Banana", "berry"), ("Blueberry", "berry"), ("Cherry", "stone"), ("Grape", "berry"), ("Lemon", "citrus"), ("Mango", "stone"), ("Orange", "citrus"), ("Pear", "pome")];

/// Show the rows whose name contains `query`. Rows are keyed by name, so the
/// rows that stay keep their nodes.
pub fn show_fruit(ui: &mut Ui, query: &str) {
    let query = query.to_lowercase();
    let rows: Vec<Row> = FRUIT
        .iter()
        .filter(|(name, _)| name.to_lowercase().contains(&query))
        .map(|(name, kind)| Row::new(*name).with("name", *name).with("kind", *kind).with("pick", format!("pick:{name}")))
        .collect();
    let count = rows.len();
    ui.set_list("fruit", rows);
    ui.set_data("count", format!("{count} of {} shown", FRUIT.len()));
}

/// Returns the fruit the user picked, if the action is a pick.
pub fn search_action(ui: &mut Ui, a: &Action) -> Option<String> {
    if &*a.name == "search" {
        let query = input_text(ui, a.node);
        show_fruit(ui, &query);
    }
    a.name.strip_prefix("pick:").map(str::to_string)
}
// endregion

fn search_list() {
    let mut h = Harness::new(base_ui(), FRUIT_LIST, (520.0, 340.0));
    show_fruit(&mut h.ui, "");
    h.frame();
    h.png("search-all");
    for a in h.type_into("search", "an") {
        search_action(&mut h.ui, &a);
    }
    h.frame();
    assert_eq!(h.ui.list_keys("fruit"), ["Banana", "Mango", "Orange"].map(String::from));
    h.png("search-filtered");
    // a click on a row names the row in its action
    let row = h.ui.find_by_class("item")[0];
    let at = h.center_of(row);
    let actions = h.click_at(at, PointerButton::Primary);
    let picked: Vec<String> = actions.iter().filter_map(|a| search_action(&mut h.ui, a)).collect();
    assert_eq!(picked, ["Banana"]);
}

// region: master-detail
const MASTER_DETAIL: &str = r##"
<box class="app" style="flex-direction: row">
  <style>
    .person { flex-direction: row; gap: 8; height: 30; padding: 0 8; align-items: center; border-radius: 4; cursor: pointer }
    .person:hover { background-color: var(--rf-button-hover) }
    .person.selected { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
    .avatar { width: 20; height: 20; border-radius: 10; background-color: var(--rf-line) }
  </style>
  <box class="card" style="width: 190">
    <repeat each={people} style="flex-direction: column; gap: 2">
      <box class={item.class} on-click={item.pick}>
        <box class="avatar"/>
        <text text={item.name}/>
      </box>
    </repeat>
  </box>
  <box class="card grow">
    <text class="title" text={detail.name}/>
    <text class="muted" text={detail.role}/>
    <text text={detail.bio}/>
  </box>
</box>"##;

pub struct Person {
    pub name: &'static str,
    pub role: &'static str,
    pub bio: &'static str,
}

pub const PEOPLE: &[Person] = &[
    Person { name: "Ada Lovelace", role: "Mathematician", bio: "Wrote the first program for a machine that was never built." },
    Person { name: "Grace Hopper", role: "Rear admiral", bio: "Made the first compiler and found a real bug in a relay." },
    Person { name: "Alan Turing", role: "Logician", bio: "Defined what a computer can compute." },
];

/// Fill the list and the detail. `selected` is the index of the chosen person.
pub fn show_people(ui: &mut Ui, selected: usize) {
    let rows: Vec<Row> = PEOPLE
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // `class` is bound too, so the chosen row looks chosen
            let class = if i == selected { "person selected" } else { "person" };
            Row::new(format!("p{i}")).with("name", p.name).with("class", class).with("pick", format!("pick:{i}"))
        })
        .collect();
    ui.set_list("people", rows);
    let p = &PEOPLE[selected];
    ui.set_data("detail.name", p.name);
    ui.set_data("detail.role", p.role);
    ui.set_data("detail.bio", p.bio);
}

pub fn people_action(ui: &mut Ui, a: &Action) {
    if let Some(i) = a.name.strip_prefix("pick:").and_then(|i| i.parse().ok()) {
        show_people(ui, i);
    }
}
// endregion

fn master_detail() {
    let mut h = Harness::new(base_ui(), MASTER_DETAIL, (520.0, 220.0));
    show_people(&mut h.ui, 0);
    h.frame();
    let second = h.ui.find_by_class("person")[1];
    let at = h.center_of(second);
    for a in h.click_at(at, PointerButton::Primary) {
        people_action(&mut h.ui, &a);
    }
    h.frame();
    assert_eq!(h.ui.data("detail.name"), Some(&Value::from("Grace Hopper")));
    h.png("master-detail");
}

// region: notes-editor
const NOTES_EDITOR: &str = r##"
<box class="app">
  <style>
    textarea { padding: 8 10; border-radius: 6; background-color: var(--rf-field); border-width: 1; border-color: var(--rf-line); cursor: text }
    textarea:focus { border-color: var(--rf-accent) }
    .code { font-family: mono; font-size: 12; white-space: pre }
  </style>
  <text class="title">Notes</text>
  <textarea id="notes" style="height: 110" placeholder="Write something" on-change="notes.edit" on-submit="notes.save"/>
  <text class="muted">A code field: Tab types a tab, lines do not wrap.</text>
  <textarea id="code" class="code" style="height: 70" tab-inserts/>
  <text class="muted" text={notes.status}/>
</box>"##;

/// A textarea is an `input` with many lines. Its `text` is the whole text with `\n` line breaks.
/// Enter makes a new line and Ctrl+Enter sends `on-submit`. Up/Down, Home/End, PageUp/PageDown,
/// Ctrl+arrows (by word), double and triple click, and Ctrl+Z / Ctrl+Y (undo, redo) work.
/// It does not grow with its text: give it a height. `tab-inserts` makes Tab type a tab
/// (Escape, then Tab, still leaves the field). `white-space: pre` keeps each line on one line.
/// Returns the text when the user pressed Ctrl+Enter.
pub fn notes_action(ui: &mut Ui, a: &Action) -> Option<String> {
    let text = input_text(ui, a.node);
    match &*a.name {
        "notes.edit" => {
            ui.set_data("notes.status", format!("{} lines, {} characters", text.lines().count().max(1), text.chars().count()));
            None
        }
        "notes.save" => Some(text),
        _ => None,
    }
}
// endregion

fn notes_editor() {
    let mut h = Harness::new(base_ui(), NOTES_EDITOR, (520.0, 330.0));
    h.ui.set_data("notes.status", "0 lines");
    let notes = h.ui.find("notes").unwrap();
    h.ui.set(notes, "text", "Shopping\n- oat milk\n- bread").unwrap(); // set the whole text from code
    h.frame();
    h.ui.focus(Some(notes));
    let (none, ctrl) = (Modifiers::default(), Modifiers { ctrl: true, ..Modifiers::default() });
    h.press(Key::End, ctrl); // the end of the text
    let mut saved = None;
    for a in h.press(Key::Enter, none).into_iter().chain(h.input(Input::Text("- coffee".into()))) {
        notes_action(&mut h.ui, &a);
    }
    assert_eq!(input_text(&h.ui, notes), "Shopping\n- oat milk\n- bread\n- coffee");
    for a in h.press(Key::Char('z'), ctrl) {
        notes_action(&mut h.ui, &a); // undo: the typing run, then the line break, are separate steps
    }
    assert_eq!(input_text(&h.ui, notes), "Shopping\n- oat milk\n- bread\n");
    for a in h.press(Key::Enter, ctrl) {
        saved = saved.or(notes_action(&mut h.ui, &a));
    }
    assert_eq!(saved.as_deref(), Some("Shopping\n- oat milk\n- bread\n"));
    let code = h.ui.find("code").unwrap();
    h.ui.set(code, "text", "fn main() {\n\tprintln!(\"a very long line that does not wrap because white-space is pre\");\n}").unwrap();
    h.png("notes-editor");
}
