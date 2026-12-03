# Cookbook

Short, complete recipes for common tasks. Every recipe is real code from `crates/renderfi/examples/guide_*.rs`. It compiles, runs in the tests, and renders a picture to `out/guide/<name>.png`.
Run an example file to see its pictures: `cargo run --release -p renderfi --example guide_forms`.

## The start of every recipe

All recipes assume these imports:

```text
use renderfi::{Action, Input, Key, Modifiers, NodeId, PointerButton, Row, Ui, Value, atoms};
use rf_widgets::{Widgets, check, color, number, select, slider};
```

and a `Ui` made by `base_ui()`: the widget and dock types, the default widget look, a dark theme, and a few small classes (`.app`, `.card`, `.row`, `.grow`, `.title`, `.muted`, `.btn`, `.field`, `.label`).
Load your markup into it, make `Widgets::new(&mut ui)`, and run frames.

```rust
// from: crates/renderfi/tests/common/guide.rs#base
/// Colors as variables: a theme is only a set of `--names`. The widgets'
/// default look (`rf_widgets::STYLE`) reads the same names.
pub const THEME_DARK: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-header: #2f3238; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa;
        --rf-accent: #4a8cff; --rf-accent-fg: #ffffff; --rf-button: #383b42; --rf-button-hover: #454953; --rf-field: #1b1d21;
        --rf-danger: #e5534b; --rf-ok: #3fb950 }
"#;

pub const THEME_LIGHT: &str = r#"
:root { --rf-bg: #f2f3f5; --rf-panel: #ffffff; --rf-header: #e4e6ea; --rf-line: #c9cdd4; --rf-fg: #22252a; --rf-muted: #636a75;
        --rf-accent: #2f6fe0; --rf-accent-fg: #ffffff; --rf-button: #e1e4e9; --rf-button-hover: #d3d7de; --rf-field: #ffffff;
        --rf-danger: #cf222e; --rf-ok: #1a7f37 }
"#;

/// Small building blocks the recipes share: `.app`, `.card`, `.row`, `.btn`, `.field`.
pub const BASE_CSS: &str = r#"
.app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 16; gap: 12 }
.card { flex-direction: column; background-color: var(--rf-panel); border-radius: 8; padding: 12; gap: 8; border-width: 1; border-color: var(--rf-line) }
.row { flex-direction: row; align-items: center; gap: 8 }
.grow { flex-grow: 1 }
.title { font-size: 16; font-weight: bold }
.muted { color: var(--rf-muted) }
.btn { height: 26; padding: 0 12; justify-content: center; border-radius: 4; background-color: var(--rf-button) }
.btn:hover { background-color: var(--rf-button-hover) }
.btn.primary { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
.btn:disabled { opacity: 0.45 }
.field { height: 24; padding: 0 8; border-radius: 4; background-color: var(--rf-field); border-width: 1; border-color: var(--rf-line);
         justify-content: center; cursor: text; overflow: hidden }
.field:focus { border-color: var(--rf-accent) }
.label { width: 110; flex-shrink: 0; color: var(--rf-muted) }
"#;

/// A `Ui` with the widget types, the default widget look, a theme and the base classes.
/// Load your markup into it, then make `Widgets::new(&mut ui)`.
pub fn base_ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    ui.set_stylesheet("theme", THEME_DARK).unwrap();
    ui.set_stylesheet("base", BASE_CSS).unwrap();
    ui
}
```

A recipe has two parts: **markup** (a `const` string) and **functions** that read actions and change the UI. The pattern is always the same:

1. the app keeps the truth (a struct, a `Vec`),
2. the UI shows it (`set_data`, `set_list`, `set`, classes),
3. a user action comes back from `input`, and the app changes its truth, and shows it again.

## Forms

### Settings form

A form with a text field, a drop-down, a slider, a number field, a color picker, a checkbox and a toggle. Each widget has an `on-change` name. The app copies the new value into its `Settings` struct.
Reset puts values back with the helper functions. Picture: `settings-form`.

```rust
// from: crates/renderfi/examples/guide_forms.rs#settings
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
```

- Read an `input` with `ui.get(node, atoms::TEXT)`. Read the widgets with their helper functions.
- Setting a value from code (`select::set_value`, `ui.set`) sends no action, so Reset cannot loop.
- The widgets need `Widgets::input` in your loop (see [widgets](widgets.md#wiring)).

### Validate input

Show an error and disable the button while the text is wrong. Picture: `validation-bad`, `validation-ok`.

```rust
// from: crates/renderfi/examples/guide_forms.rs#validation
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
```

- `disabled` is a property, so `:disabled` styles it and the node gets no input.
- A class (`hidden`: `display: none`) shows and hides a part. A hidden node costs no layout.

### Check a form with rules

The same checks without app code: rules in the markup, `:user-invalid` for the red border, `field-error` for the message, and the submit action only when all is right. It needs `rf-app-kit` ([App kit](app-kit.md#form-validation)). Pictures: `form-errors`, `form-errors-de` (the messages from a German table), `form-ok`.

```rust
// from: crates/renderfi/examples/guide_appkit.rs#form
const SIGN_UP: &str = r##"
<box class="app">
  <style>
    .field:user-invalid { border-color: var(--rf-danger) }
    field-error { color: var(--rf-danger); font-size: 12 }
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
```

- Register the types once: `rf_app_kit::register(&mut ui)`.
- Pass every input's actions through `forms.filter` and call `forms.frame` after each update.
- A wrong submit focuses the first wrong field. Screen readers read the message as the field's description.

### A multi-line text editor

A `textarea` for notes, and a second one as a code field (`white-space: pre`, `tab-inserts`). Ctrl+Enter submits, Ctrl+Z undoes. Picture: `notes-editor`.

```rust
// from: crates/renderfi/examples/guide_forms.rs#notes-editor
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
```

- Set and read the whole text with the `text` property. Setting it while the user types is fine.
- The field does not grow with its text: give it a height.

## Lists and data

### A list with search

A `repeat` shows the rows of a list. Typing in the search field makes a shorter list. Rows have keys, so the rows that stay keep their nodes. Picture: `search-all`, `search-filtered`.

```rust
// from: crates/renderfi/examples/guide_forms.rs#search-list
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
```

- The row action is a bound handler: `on-click={item.pick}` with the field `pick = "pick:Banana"`. The app learns *which* row from the action name.
- `text={count}` is bound to one data value that the app updates.
- Row keys must be path-safe: letters, digits, `_`, `-`. Use ids.

### Master and detail

Click a row to see its details. The chosen row gets a class that is also bound (`class={item.class}`). The detail texts are bound to `detail.*` paths. Picture: `master-detail`.

```rust
// from: crates/renderfi/examples/guide_forms.rs#master-detail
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
```

### An outliner (tree-view)

A tree of items with selection, rename, toggles (eye and lock), drag to move, a filter and a context menu. The model is yours: the view asks (`move`), you apply. Picture: `tree-view`.

```rust
// from: crates/renderfi/examples/guide_tree.rs#tree-view
const OUTLINER: &str = r##"
<box class="app">
  <input id="filter" class="field" placeholder="Filter..." on-change="tree.filter"/>
  <tree-view id="outliner" class="card grow" row-height="22" indent="16"
             on-change="tree.select" on-move="tree.move" on-rename="tree.rename"
             on-toggle="tree.toggle" on-context-menu="tree.menu"/>
  <context-menu id="tree-menu">
    <menu-item on-click="tree.delete">Delete</menu-item>
  </context-menu>
  <text class="muted" text={tree.status}/>
</box>"##;

/// The items live in a model that you own. Rows have labels, icons, an open
/// state, two toggle icons (the eye and the lock) and a `data` number of
/// your own, for example an index into your scene.
pub fn scene_model() -> TreeModel {
    let mut model = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
    let scene = model.add(None, "Scene");
    model.add(Some(scene), "Camera");
    model.add(Some(scene), "Light");
    let cube = model.add(Some(scene), "Cube");
    model.add(Some(cube), "Bevel");
    model.add(Some(scene), "Suzanne");
    model.set_expanded(scene, true);
    model.set_expanded(cube, true);
    for id in model.preorder() {
        model.set_flag(id, 0, true); // everything is visible
    }
    model
}

/// Call it for every action. The tree changes its own model for selection,
/// open state, toggles and renaming. A move it only asks for: you apply it.
pub fn tree_action(ui: &mut Ui, widgets: &mut Widgets, tree: NodeId, a: &Action) {
    match &*a.name {
        "tree.filter" => {
            let text = ui.get(a.node, renderfi::atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            ui.set(tree, "filter", text).unwrap(); // only matching items and their parents show
        }
        "tree.move" => {
            if let Some(TreeEvent::Move(m)) = widgets.tree_event(tree).cloned() {
                widgets.tree_model_mut(tree).unwrap().apply_move(&m); // false: not allowed (into itself)
            }
        }
        "tree.menu" => {
            let menu = ui.find("tree-menu").unwrap();
            widgets.open_context_menu(ui, menu, a.x, a.y).unwrap();
        }
        "tree.delete" => {
            let model = widgets.tree_model_mut(tree).unwrap();
            for id in model.selected() {
                if model.contains(id) {
                    model.remove(id); // and everything inside it
                }
            }
        }
        _ => {}
    }
    // after any action: show what is selected
    let model = widgets.tree_model(tree).unwrap();
    let names: Vec<&str> = model.selected().iter().map(|&i| model.item(i).label.as_str()).collect();
    ui.set_data("tree.status", format!("selected: {}", names.join(", ")));
}
```

### A very long list

100 000 rows, and only the ones in view are real nodes. `item-size` makes a list virtual with rows of one height; rows of any height are in [virtual-lists.md](virtual-lists.md). Picture: `big-list`.

```rust
// from: crates/renderfi/examples/guide_data.rs#big-list
const BIG_LIST: &str = r##"
<box class="app">
  <text class="muted" text={big.count}/>
  <box id="scroll" class="card grow" style="overflow: scroll; padding: 0">
    <repeat each={lines} item-size="22" style="flex-direction: column">
      <box class="row" style="height: 22; padding: 0 8"><text class="muted" text={item.n} style="width: 70"/><text text={item.name}/></box>
    </repeat>
  </box>
</box>"##;

/// 100 000 rows. Only the rows in view (and a few more) are real nodes.
/// Every row is `item-size` tall: nothing is measured.
pub fn fill_big_list(ui: &mut Ui, count: usize) {
    let rows = (0..count).map(|i| Row::new(i.to_string()).with("n", format!("{:06}", i + 1)).with("name", format!("Object {}", i + 1))).collect();
    ui.set_list("lines", rows);
    ui.set_data("big.count", format!("{count} rows"));
}
```

- Put the `repeat` inside a node with `overflow: scroll`. `item-size` sets the height of every row.
- `ui.set_scroll_offset(node, x, y)` scrolls from code. The wheel scrolls the nearest scroll container under the pointer.

### A list from code

No markup: `ui.build(parent, |b| ...)` describes the children, and the tree is made to match. Keys keep nodes. Call it again when the data changes. Picture: `builder`.

```rust
// from: crates/renderfi/examples/guide_data.rs#builder
/// UI from code, with no markup: describe the children, and `build` makes
/// the tree match. Call it again when the data changes; kept rows keep their
/// nodes, so an unchanged list costs no layout.
pub fn show_files(ui: &mut Ui, parent: NodeId, files: &[(&str, u64)], selected: &str) {
    ui.build(parent, |b| {
        for (name, size) in files {
            let class = if *name == selected { "item selected" } else { "item" };
            b.node("box").key(name).class(class).on_click(&format!("open:{name}")).children(|b| {
                b.text(name).set("flex-grow", 1.0);
                b.text(&format!("{} KB", size / 1024)).class("muted");
            });
        }
    });
}
```

### A property inspector bound to data

The widgets show an object. `value={obj.x}`, `checked={obj.visible}` and friends are bindings, so one `set_data` call changes exactly the widget that shows it. Picture: `inspector`.

```rust
// from: crates/renderfi/examples/guide_data.rs#inspector
const INSPECTOR: &str = r##"
<box class="app">
  <box class="card">
    <text class="title" text={obj.name}/>
    <box class="row"><text class="label">Position X</text><number-field id="x" class="grow" value={obj.x} step="0.1" precision="2" on-change="obj.x"/></box>
    <box class="row"><text class="label">Position Y</text><number-field id="y" class="grow" value={obj.y} step="0.1" precision="2" on-change="obj.y"/></box>
    <box class="row"><text class="label">Opacity</text><slider id="opacity" class="grow" value={obj.opacity} max="1" step="0.05" on-change="obj.opacity"/></box>
    <box class="row"><text class="label">Color</text><color-picker id="color" style="width: 60" value={obj.color} on-change="obj.color"/></box>
    <checkbox id="visible" checked={obj.visible} on-change="obj.visible">Visible</checkbox>
  </box>
  <text class="muted" text={obj.summary}/>
</box>"##;

/// The model. Widgets show it; the app changes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Obj {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub opacity: f64,
    pub color: u32,
    pub visible: bool,
}

/// Push the whole model into the UI. Setting data sends no action, so this
/// cannot loop back into `inspector_action`.
pub fn show_obj(ui: &mut Ui, o: &Obj) {
    ui.set_data("obj.name", o.name.as_str());
    ui.set_data("obj.x", o.x);
    ui.set_data("obj.y", o.y);
    ui.set_data("obj.opacity", o.opacity);
    ui.set_data("obj.color", Color(o.color));
    ui.set_data("obj.visible", o.visible);
    ui.set_data("obj.summary", format!("{} at ({:.2}, {:.2}), {:.0}% opaque{}", o.name, o.x, o.y, o.opacity * 100.0, if o.visible { "" } else { ", hidden" }));
}

/// A widget changed: copy its value into the model and show the model again.
pub fn inspector_action(ui: &mut Ui, o: &mut Obj, a: &Action) {
    match &*a.name {
        "obj.x" => o.x = number::value(ui, a.node),
        "obj.y" => o.y = number::value(ui, a.node),
        "obj.opacity" => o.opacity = slider::value(ui, a.node),
        "obj.color" => o.color = color::value(ui, a.node),
        "obj.visible" => o.visible = check::checked(ui, a.node),
        _ => return,
    }
    show_obj(ui, o);
}
```

- This is the whole "reactive" model: no diffing and no virtual tree.
- Putting the whole model through `show_obj` after each change is cheap and keeps the code simple: setting a property to the value it already has changes nothing.

## Windows, menus and panels

### A modal dialog

A dialog is made when it opens and destroyed when it closes. The scrim covers the window and takes the clicks. `on-dismiss` closes it on a press outside or Escape. Picture: `modal-dialog`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#modal
const FILE_VIEW: &str = r##"
<box class="app">
  <style>
    .scrim { position: absolute; left: 0; top: 0; right: 0; bottom: 0; justify-content: center; align-items: center;
             background-color: #000000aa }
    .dialog { width: 300; box-shadow: 0 8 24 rgba(0, 0, 0, 0.5) }
    .btn.danger { background-color: var(--rf-danger); color: var(--rf-accent-fg) }
  </style>
  <text class="title">notes.txt</text>
  <box class="card grow"><text class="muted">The file is open.</text></box>
  <box class="row"><box class="grow"/><button id="delete" class="btn danger" on-click="file.delete"><text>Delete...</text></button></box>
</box>"##;

/// The dialog is made when it opens and destroyed when it closes, so a hidden
/// dialog costs nothing and cannot get input.
const CONFIRM: &str = r##"
<box id="scrim" class="scrim">
  <box id="dialog" class="card dialog" role="dialog" label="Delete file" on-dismiss="dialog.cancel">
    <text class="title">Delete notes.txt?</text>
    <text class="muted">This cannot be undone.</text>
    <box class="row">
      <box class="grow"/>
      <button id="cancel" class="btn" on-click="dialog.cancel"><text>Cancel</text></button>
      <button id="confirm" class="btn danger" on-click="dialog.confirm"><text>Delete</text></button>
    </box>
  </box>
</box>"##;

pub fn open_confirm(ui: &mut Ui) -> Result<NodeId, Vec<Diagnostic>> {
    let scrim = ui.load_markup(CONFIRM)?;
    let root = ui.context().root().expect("the app has a root");
    ui.append_child(root, scrim).unwrap(); // the last child paints on top
    let cancel = ui.find("cancel").unwrap();
    ui.focus(Some(cancel)); // Enter and Space press the focused button
    Ok(scrim)
}

/// Returns Some(true) when the user confirmed, Some(false) when they backed out.
pub fn modal_action(ui: &mut Ui, a: &Action) -> Option<bool> {
    let answer = match &*a.name {
        "file.delete" => {
            open_confirm(ui).unwrap();
            return None;
        }
        "dialog.confirm" => true,
        "dialog.cancel" => false, // the Cancel button, a press outside the dialog, or Escape
        _ => return None,
    };
    if let Some(scrim) = ui.find("scrim") {
        ui.destroy(scrim).unwrap();
    }
    Some(answer)
}
```

- Do not keep a hidden dialog with `on-dismiss`: it gets a `dismiss` action for every press in the window.
- Put the dialog's `<style>` in the app's stylesheet. A markup loaded later brings its own sheet, which stays after you destroy the nodes.
- `ui.focus(Some(button))` gives the keyboard focus to the safe button, so Enter and Space press it. Tab still moves through the whole window.

### A toolbar with tooltips

Icon buttons with `tooltip`. The tooltip shows after the pointer rests for half a second (the widgets handle this; use `widgets.wake_at()` in your loop). Icons are SVG with `currentColor`. Picture: `toolbar-tooltip`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#toolbar
const TOOLBAR: &str = r##"
<box class="app">
  <style>
    .toolbar { height: 36; padding: 0 6; gap: 4; background-color: var(--rf-panel); border-radius: 6 }
    .tool { width: 28; height: 28; border-radius: 4; justify-content: center; align-items: center }
    .tool:hover { background-color: var(--rf-button-hover) }
    .tool > svg { width: 18; height: 18 }
    .sep { width: 1; height: 18; margin: 0 4; background-color: var(--rf-line) }
  </style>
  <box class="toolbar row">
    <button id="open" class="tool" on-click="file.open" tooltip="Open (Ctrl+O)" label="Open"><svg src="open"/></button>
    <button id="save" class="tool" on-click="file.save" tooltip="Save (Ctrl+S)" label="Save"><svg src="save"/></button>
    <box class="sep"/>
    <button id="undo" class="tool" on-click="edit.undo" tooltip="Undo (Ctrl+Z)" label="Undo"><svg src="undo"/></button>
  </box>
</box>"##;

/// Icons are SVG text. `currentColor` takes the node's `color`.
const ICONS: &[(&str, &str)] = &[
    ("open", r#"<path d="M3 6h6l2 2h10v11H3z"/>"#),
    ("save", r#"<path d="M5 3h11l3 3v15H5z M8 3v6h7V3 M8 21v-7h8v7"/>"#),
    ("undo", r#"<path d="M9 7 4 12l5 5 M4 12h9a5 5 0 0 1 0 10h-4"/>"#),
];

pub fn add_icons(ui: &mut Ui) {
    for (name, body) in ICONS {
        let svg = format!(
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
        );
        ui.add_svg(name, &svg).unwrap();
    }
}
```

- Give icon-only buttons a `label`. A screen reader reads it, and so does `dump_accessibility()`.
- Register icons before the first update.

### A tabbed panel

Tabs are boxes with `on-click="tab:name"`. The app marks the active tab and hides the other pages with a class. Picture: `tabs`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#tabs
const TABS: &str = r##"
<box class="app">
  <style>
    .hidden { display: none }
    .tabs { gap: 2 }
    .tab { height: 28; padding: 0 14; border-radius: 6; align-items: center; color: var(--rf-muted); cursor: pointer }
    .tab:hover { color: var(--rf-fg) }
    .tab.active { background-color: var(--rf-panel); color: var(--rf-fg); font-weight: bold }
    .page { flex-direction: column; gap: 8 }
  </style>
  <box class="tabs row" role="tablist">
    <box id="tab-general" class="tab active" role="tab" on-click="tab:general"><text>General</text></box>
    <box id="tab-editor" class="tab" role="tab" on-click="tab:editor"><text>Editor</text></box>
    <box id="tab-keys" class="tab" role="tab" on-click="tab:keys"><text>Keys</text></box>
  </box>
  <box class="card grow">
    <box id="page-general" class="page" role="tabpanel"><text class="title">General</text><checkbox checked>Check for updates</checkbox></box>
    <box id="page-editor" class="page hidden" role="tabpanel"><text class="title">Editor</text><toggle>Word wrap</toggle></box>
    <box id="page-keys" class="page hidden" role="tabpanel"><text class="title">Keys</text><text class="muted">Ctrl+S saves.</text></box>
  </box>
</box>"##;

const TAB_NAMES: [&str; 3] = ["general", "editor", "keys"];

/// Show one page and mark its tab. Hidden pages (display: none) cost no layout.
pub fn show_tab(ui: &mut Ui, name: &str) {
    for tab in TAB_NAMES {
        let (button, page) = (ui.find(&format!("tab-{tab}")).unwrap(), ui.find(&format!("page-{tab}")).unwrap());
        ui.set_class(button, "active", tab == name).unwrap();
        ui.set_class(page, "hidden", tab != name).unwrap();
    }
}

pub fn tabs_action(ui: &mut Ui, a: &Action) {
    if let Some(name) = a.name.strip_prefix("tab:") {
        show_tab(ui, name);
    }
}
```

For tabs that users can drag around and split, use [docking](#dockable-panels).

### A context menu

A `context-menu` holds `menu-item`s and stays hidden. A right-click on the area (`on-press`, `button == PointerButton::Secondary`) opens it at the pointer. Picture: `context-menu`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#context-menu
const CANVAS: &str = r##"
<box class="app">
  <style> .area { justify-content: center; align-items: center; border-radius: 8; border-width: 1; border-color: var(--rf-line); background-color: var(--rf-panel) } </style>
  <box id="area" class="area grow" on-press="area.press"><text class="muted">Right-click here</text></box>
  <context-menu id="area-menu">
    <menu-item on-click="edit.copy" shortcut="Ctrl+C">Copy</menu-item>
    <menu-item on-click="edit.paste" shortcut="Ctrl+V">Paste</menu-item>
    <menu-separator/>
    <menu-item on-click="edit.delete" shortcut="Delete">Delete</menu-item>
  </context-menu>
</box>"##;

/// Open the menu at the pointer when the area gets a right-click (button 1).
/// The chosen menu item comes back from `Widgets::input` as a normal "click" action.
pub fn context_action(ui: &mut Ui, widgets: &mut Widgets, a: &Action) {
    if &*a.name == "area.press" && a.button == PointerButton::Secondary {
        let menu = ui.find("area-menu").unwrap();
        widgets.open_context_menu(ui, menu, a.x, a.y).unwrap();
    }
}
```

The chosen item comes back from `widgets.input` as a normal `click` action with the item's name (`edit.copy`).

### Keyboard shortcuts through menus

Write `shortcut="Ctrl+S"` on a menu item. The text is shown in the menu, and the key triggers the item's own action. A click and a shortcut take the same path, and the shown text is always true. Picture: `shortcuts-menu`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#shortcuts
const EDITOR: &str = r##"
<box class="app">
  <menu-bar>
    <menu id="file-menu" title="File">
      <menu-item on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-item on-click="file.save" shortcut="Ctrl+S">Save</menu-item>
      <menu-separator/>
      <menu-item on-click="file.quit" shortcut="Ctrl+Q">Quit</menu-item>
    </menu>
    <menu title="Edit">
      <menu-item on-click="edit.undo" shortcut="Ctrl+Z">Undo</menu-item>
      <menu-item on-click="edit.redo" shortcut="Shift+Ctrl+Z, Ctrl+Y">Redo</menu-item>
    </menu>
  </menu-bar>
  <box class="card grow"><text id="log" class="muted">Press Ctrl+S</text></box>
</box>"##;

/// There is no key map in the app: the shortcut text on a menu item is the
/// key map. `Widgets::input` turns the key into the item's own action, so a
/// click and its shortcut take the same path.
pub fn editor_action(ui: &mut Ui, a: &Action) {
    let log = ui.find("log").unwrap();
    ui.set(log, atoms::TEXT, format!("{} ({})", a.name, a.event)).unwrap();
}
```

Shortcuts work when no text field is being edited and no popup is open. For keys that are not menu items, use `on-key` on a focusable node, or handle `Key` events in your loop.

Several shortcuts on one item: `shortcut="Shift+Ctrl+Z, Ctrl+Y"`. Any of them chooses it; the menu shows the first.

### Undo and redo

Edit > Undo and Redo for every widget change, with Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y, and "Undo Width" in the menu. The tracker records what the user changed; the stack keeps the steps; the menu follows the stack. Picture: `undo-editor`.

```rust
// from: crates/renderfi/examples/guide_appkit.rs#editor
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
```

- A number field bound to data (`value={box.width}`) records the data path: undo sets the data back, and every other place bound to it follows.
- Changes of one widget within a second merge into one step (a drag, a run of arrow keys).
- Your own document changes are commands too: see [App kit](app-kit.md#commands-and-the-stack).

### Dockable panels

Panels in tab groups that you can drag onto the edges of other groups, resize and maximize, and save as text. Picture: `dock`.

```rust
// from: crates/renderfi/examples/guide_data.rs#dock
const DOCK_APP: &str = r##"
<box class="app" style="padding: 0; gap: 0">
  <style>
    dock-area { background-color: var(--rf-panel) }
    dock-tabs { height: 24; background-color: var(--rf-header) }
    dock-tab { padding: 0 12; align-items: center; color: var(--rf-muted); cursor: pointer }
    dock-tab.active { background-color: var(--rf-panel); color: var(--rf-fg); font-weight: bold }
    dock-handle { background-color: var(--rf-bg) }
    dock-handle:hover { background-color: var(--rf-accent) }
    dock-max { display: none }
    .pad { padding: 10; gap: 6 }
  </style>
  <dock id="dock" class="grow">
    <dock-split axis="row">
      <dock-area size="150">
        <dock-panel id="files" title="Files" class="pad"><text>main.rs</text><text>lib.rs</text></dock-panel>
        <dock-panel id="search" title="Search" class="pad"><text class="muted">No results</text></dock-panel>
      </dock-area>
      <dock-split axis="column">
        <dock-area><dock-panel id="editor" title="Editor" class="pad"><text class="title">main.rs</text></dock-panel></dock-area>
        <dock-area size="90"><dock-panel id="log" title="Log" class="pad"><text class="muted">Build finished</text></dock-panel></dock-area>
      </dock-split>
    </dock-split>
  </dock>
</box>"##;

/// Make the dock work and route its actions first. Tabs can be clicked and
/// dragged onto other areas, and the bars resized, with no more code.
pub fn dock_actions(ui: &mut Ui, dock: &mut Dock, actions: Vec<Action>) -> Vec<Action> {
    actions.into_iter().filter(|a| !dock.handle(ui, a)).collect()
}
```

- Give every panel an `id`: saved layouts use it. `dock.save(&ui)` gives `row(150:[files,search] col([editor] 90:[log]))`, `dock.restore(&mut ui, text)` rebuilds it.
- More in [widgets](widgets.md#docking).

### A resizable sidebar

A `splitter` resizes the node named by `resizes`, and stops at its `min-width` and `max-width`. No code at all. Picture: `split`. The size follows the pointer in the same frame: a `transition` on the width or height of that node does not run during the drag (it still runs when the app or a class changes the size).

```rust
// from: crates/renderfi/examples/guide_data.rs#split
const SPLIT: &str = r##"
<box class="app" style="padding: 0; gap: 0; flex-direction: row">
  <style>
    .side { flex-shrink: 0; background-color: var(--rf-panel); padding: 12; min-width: 80; max-width: 320 }
    .bar { width: 5; background-color: var(--rf-bg); cursor: ew-resize }
    .bar:hover, .bar:active { background-color: var(--rf-accent) }
  </style>
  <box id="side" class="side" style="width: 160"><text class="title">Sidebar</text></box>
  <splitter class="bar" resizes="side" axis="horizontal"/>
  <box class="grow" style="padding: 12"><text>Drag the bar. The sidebar stops at 80 and 320.</text></box>
</box>"##;
```

## Interaction

### Drag to reorder

Rows have `on-drag`. While the drag runs, the app marks the row under the pointer. On `drag-end` it moves the item and shows the list again. The rows move (none is rebuilt). Picture: `drag-reorder`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#drag-reorder
const TASKS: &str = r##"
<box class="app">
  <style>
    .task { height: 30; padding: 0 10; gap: 8; flex-direction: row; align-items: center; border-radius: 4; border-width: 1;
            border-color: var(--rf-line); background-color: var(--rf-panel); cursor: grab }
    .task.dragging { opacity: 0.5; cursor: grabbing }
    .task.over { border-color: var(--rf-accent) }
    .grip { color: var(--rf-muted) }
  </style>
  <text class="title">Tasks</text>
  <repeat each={tasks} style="flex-direction: column; gap: 4">
    <box class="task" on-drag={item.drag}><text class="grip">::</text><text text={item.title}/></box>
  </repeat>
</box>"##;

/// The order lives in the app. The repeat shows it.
pub struct Tasks {
    pub order: Vec<String>,
}

pub fn show_tasks(ui: &mut Ui, tasks: &Tasks) {
    let rows = tasks.order.iter().map(|t| Row::new(t.replace(' ', "_")).with("title", t.as_str()).with("drag", format!("drag:{t}"))).collect();
    ui.set_list("tasks", rows);
}

/// The index of the row under the pointer.
fn row_at(ui: &Ui, y: f32) -> usize {
    let rows = ui.find_by_class("task");
    rows.iter().position(|&r| ui.layout(r).is_some_and(|l| y < l.rect.y + l.rect.height / 2.0)).unwrap_or(rows.len().saturating_sub(1))
}

pub fn tasks_action(ui: &mut Ui, tasks: &mut Tasks, a: &Action) {
    let Some(title) = a.name.strip_prefix("drag:") else { return };
    let rows = ui.find_by_class("task");
    match a.event {
        "drag-start" => ui.add_class(a.node, "dragging").unwrap(),
        "drag" => {
            // show where it would land
            for (i, &r) in rows.iter().enumerate() {
                ui.set_class(r, "over", i == row_at(ui, a.y)).unwrap();
            }
        }
        "drag-end" | "drag-cancel" => {
            for &r in &rows {
                ui.remove_class(r, "dragging").unwrap();
                ui.remove_class(r, "over").unwrap();
            }
            if a.event == "drag-end" {
                let to = row_at(ui, a.y);
                let from = tasks.order.iter().position(|t| t == title).unwrap();
                let item = tasks.order.remove(from);
                tasks.order.insert(to, item);
                show_tasks(ui, tasks); // the rows move; none is rebuilt
            }
        }
        _ => {}
    }
}
```

- A drag starts after the pointer moves 4 px. The press does not also click.
- `dy` and `dx` of the action are the offset from where the drag started. `x` and `y` are the pointer position.
- Escape sends `drag-cancel`: clean up there too.

### Progress and status bars

A bar is a box whose `width` is bound to a percent text. A transition animates it. An indeterminate bar is a CSS animation. A status bar is bound text. Picture: `progress`.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#progress
const PROGRESS: &str = r##"
<box class="app">
  <style>
    .bar { height: 8; border-radius: 4; background-color: var(--rf-field); overflow: hidden }
    .fill { height: 8; border-radius: 4; background-color: var(--rf-accent); transition: width 250ms ease-out }
    .busy { width: 30%; position: absolute; top: 0; left: 0; animation: slide 1.2s ease-in-out infinite alternate }
    @keyframes slide { from { left: 0% } to { left: 70% } }
    .statusbar { height: 24; padding: 0 10; gap: 12; border-radius: 4; background-color: var(--rf-header); color: var(--rf-muted) }
  </style>
  <box class="card">
    <box class="row"><text class="grow" text={job.name}/><text class="muted" text={job.percent}/></box>
    <box class="bar"><box class="fill" width={job.width}/></box>
    <text class="muted">Waiting for the server...</text>
    <box class="bar"><box class="fill busy"/></box>
  </box>
  <box class="grow"/>
  <box class="statusbar row"><text text={status.left}/><box class="grow"/><text text={status.right}/></box>
</box>"##;

/// Call it whenever the progress changes. Only the bound properties change:
/// no markup is built and no node is created.
pub fn show_progress(ui: &mut Ui, name: &str, done: u32, total: u32) {
    let percent = 100.0 * done as f32 / total.max(1) as f32;
    ui.set_data("job.name", name);
    ui.set_data("job.percent", format!("{percent:.0}%"));
    ui.set_data("job.width", format!("{percent}%")); // a string like "40%" is a valid width
    ui.set_data("status.left", format!("{done} of {total} files"));
}
```

- A transition starts at the first update that sees the new value. Keep calling `needs_render` while `is_animating()` is true.
- The animation runs in the core with no app code.

## Themes, languages and files

### Switch the theme and the language

The theme is a stylesheet of variables, replaced by name. The language is a table of texts. Texts with `text-key` change, with arguments like `{count}`. Picture: `theme-dark-en`, `theme-light-de`.

```rust
// from: crates/renderfi/examples/guide_data.rs#theme-language
const SETTINGS_BAR: &str = r##"
<box class="app">
  <box class="row">
    <text class="title" text-key="title">Library</text>
    <box class="grow"/>
    <button id="theme-btn" class="btn" on-click="theme.toggle"><text text-key="theme">Switch theme</text></button>
    <button id="lang-btn" class="btn" on-click="lang.toggle"><text text-key="lang">Deutsch</text></button>
  </box>
  <box class="card">
    <text text-key="books" text-args={library.args}>0 books</text>
    <input class="field" placeholder="Search..." placeholder-key="search"/>
  </box>
</box>"##;

const EN: &str = "# English\ntitle = Library\ntheme = Switch theme\nlang = Deutsch\nbooks = {count} books on {shelves} shelves\nsearch = Search...\n";
const DE: &str = "# Deutsch\ntitle = Bibliothek\ntheme = Design wechseln\nlang = English\nbooks = {count} Buecher auf {shelves} Regalen\nsearch = Suchen...\n";

pub struct Look {
    pub dark: bool,
    pub german: bool,
}

/// Replace the "theme" sheet. It keeps its place in the cascade, so the
/// widgets and the app sheets stay as they are. Only variables change.
pub fn apply_theme(ui: &mut Ui, dark: bool) {
    ui.set_stylesheet("theme", if dark { THEME_DARK } else { THEME_LIGHT }).unwrap();
}

pub fn apply_language(ui: &mut Ui, german: bool) {
    ui.set_language_text(if german { "de" } else { "en" }, if german { DE } else { EN });
}

pub fn look_action(ui: &mut Ui, look: &mut Look, a: &Action) {
    match &*a.name {
        "theme.toggle" => {
            look.dark = !look.dark;
            apply_theme(ui, look.dark);
        }
        "lang.toggle" => {
            look.german = !look.german;
            apply_language(ui, look.german);
        }
        _ => {}
    }
}
```

### Numbers and dates in the user's language

`locale.*` lines in a language table say how it writes numbers and dates. Placeholders with a format write `text-args` values that way: `{total:currency}`, `{when:date}`, `{part:percent:1}`. Number fields follow too. Pictures: `locale-en`, `locale-de`.

```rust
// from: crates/renderfi/examples/guide_appkit.rs#locale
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
    assert_eq!(d.weekday(), Weekday::Wed);
    assert_eq!(Date::new(2026, 11, 26).unwrap().iso_week(), (2026, 48));
}
```

All formats and keys: [App kit](app-kit.md#numbers-and-dates).

### An app as files

Markup, CSS, themes, languages and icons in a folder, as in `examples/modeler`, read through an [asset source](assets.md): a folder now, the bundle in the binary later, with the same code. Picture: `app-files`.

```rust
// from: crates/renderfi/examples/guide_data.rs#app-files
/// An app kept as files, like examples/modeler: `app.rfml` (markup), `app.css`, `themes/<name>.css`,
/// `lang/<code>.lang` and `icons/<name>.svg` (each becomes `<svg src="name"/>`). `files` is a
/// folder (`DirAssets`) or the bundle in the binary (`BundleAssets`, see assets.md).
pub fn load_app(ui: &mut Ui, files: impl AssetSource, name: &str, theme: &str, lang: &str) -> Result<NodeId, String> {
    ui.set_assets(files);
    for path in ui.asset_list("icons") {
        let icon_name = path.trim_start_matches("icons/").trim_end_matches(".svg").to_string();
        let svg = String::from_utf8(ui.read_asset(&path).unwrap_or_default()).map_err(|e| format!("{path}: {e}"))?;
        ui.add_svg(&icon_name, &svg).map_err(|e| format!("{path}: {e:?}"))?;
    }
    // sheets apply in the order they were added: widgets, then the app, then the theme variables
    // (variables work from any sheet, but a theme is easy to swap when it has its own slot)
    ui.set_stylesheet("widgets", rf_widgets::STYLE).map_err(|e| format!("{e:?}"))?;
    ui.set_stylesheet_file("app", &format!("{name}.css"))?;
    ui.set_stylesheet_file("theme", &format!("themes/{theme}.css"))?;
    ui.load_language_file(lang, &format!("lang/{lang}.lang"))?;
    let root = ui.load_markup_file(&format!("{name}.rfml")).map_err(|problems| problems.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"))?;
    ui.set_root(root).map_err(|e| e.to_string())?;
    Ok(root)
}
```

### Hot reload

Files from a folder reload by themselves. Markup loaded with `load_markup_file` is built again and replaces the UI when it changes; a bad edit shows its problems and keeps the old UI. Picture: `hot-reload`.

```rust
// from: crates/renderfi/examples/guide_data.rs#hot-reload
/// Files from a folder (`DirAssets`) reload by themselves when they change:
/// stylesheets, languages, SVGs and images in place, and markup loaded with
/// `load_markup_file` is built again and put in place of the old tree.
pub fn load_watched(ui: &mut Ui, dir: &Path) -> Result<NodeId, Vec<Diagnostic>> {
    ui.set_assets(DirAssets::new(dir));
    let root = ui.load_markup_file("main.rfml")?;
    ui.set_root(root).unwrap();
    Ok(root)
}

/// After each `update`: node ids from a rebuilt tree are stale, so find
/// the nodes you keep again. A bad edit keeps the old tree and warns.
pub fn after_update(ui: &mut Ui, title: &mut Option<NodeId>) {
    for event in ui.asset_events() {
        match event {
            AssetEvent::MarkupReplaced { .. } => *title = ui.find("title"),
            AssetEvent::Changed { path } => println!("{path} changed"),
            _ => {}
        }
    }
    for w in ui.take_warnings() {
        eprintln!("{w}"); // "main.rfml:1:18: unknown element <nope>"
    }
}
```

### Ship a single binary

Put the UI's files in the program, and keep editing them live during development. Details: [files, bundles and hot reload](assets.md).

1. Keep the files in a folder (`ui/`): markup, CSS, `lang/*.lang`, `icons/*.svg`, images, fonts.
2. Add `rf-bundle` under `[build-dependencies]` and embed the folder in `build.rs`:

```rust
// from: apps/modeler/build.rs#build-rs
// build.rs: embed the modeler's markup, CSS, languages and icons
// (examples/modeler), so the binary runs from any folder with no files
// next to it. Cargo.toml has `rf-bundle` under [build-dependencies].
fn main() {
    rf_bundle::embed("../../examples/modeler", "assets.rs").expect("embed examples/modeler");
}
```

3. Include the table it writes, and give it to the Ui. `rf_app::use_assets` also takes `RF_ASSETS_DIR` into account and wakes the event loop when files change:

```rust
// from: apps/modeler/src/main.rs#include-assets
// The files of examples/modeler, embedded by build.rs (rf-bundle): `static ASSETS`.
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
```

```rust
// from: apps/modeler/src/main.rs#use-assets
        // examples/modeler is in the binary (build.rs); RF_ASSETS_DIR=examples/modeler
        // reads the files from disk instead and reloads CSS, languages and icons live
        rf_app::use_assets(&mut ui, platform, renderfi::BundleAssets::new(ASSETS));
```

4. Load everything by path: `load_markup_file`, `set_stylesheet_file`, `load_language_file`, `<link>`, `<include>`, `src="icons/save.svg"`.

```rust
// from: crates/renderfi/examples/guide_assets.rs#sources
/// Where the files come from: the bundle in the binary for users, or the
/// folder named by RF_ASSETS_DIR during development (with hot reload).
pub fn use_files(ui: &mut Ui, bundle: BundleAssets) -> Result<(), String> {
    ui.set_assets_or_env(bundle);
    let root = ui.load_markup_file("main.rfml").map_err(|e| format!("{e:?}"))?;
    ui.set_root(root).map_err(|e| e.to_string())
}
```

5. `cargo build --release`: the binary needs no files next to it. During development run it with `RF_ASSETS_DIR=ui` and save a CSS file to see the change.

In C or C++, `cargo run -p rf-bundle -- pack ui -o assets.c` writes the files as a C array for `rfSetAssetBundle` (see `examples/c/assets.c`). Picture: `assets-bundle`.

## Drawing

### A live chart

A `canvas` with a drawing that you replace on every sample. It repaints without layout. Picture: `chart`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#chart
const CHART: &str = r##"
<box class="app">
  <style> .chart { height: 140; border-radius: 6; background-color: var(--rf-field) } </style>
  <box class="row"><text class="title">CPU load</text><box class="grow"/><text class="muted" text={cpu.now}/></box>
  <canvas id="chart" src="cpu" class="chart"/>
</box>"##;

/// The last samples, 0.0 to 1.0.
pub struct Series {
    pub samples: VecDeque<f32>,
    pub max: usize,
}

/// Make the drawing for a canvas `w` by `h` pixels. A drawing is plain data:
/// path commands, then `fill` or `stroke`. Coordinates start at the top left
/// of the canvas.
pub fn chart_drawing(s: &Series, w: f32, h: f32) -> Drawing {
    let mut d = Drawing::new();
    for i in 1..4 {
        let y = h * i as f32 / 4.0;
        d.move_to(0.0, y).line_to(w, y).stroke(0xFF3A_3D44, 1.0);
    }
    let step = w / (s.max - 1) as f32;
    let x0 = w - (s.samples.len() - 1) as f32 * step; // newest sample at the right edge
    let points: Vec<(f32, f32)> = s.samples.iter().enumerate().map(|(i, v)| (x0 + i as f32 * step, h - v * h)).collect();
    // the area under the line, then the line itself
    d.move_to(x0, h);
    for &(x, y) in &points {
        d.line_to(x, y);
    }
    d.line_to(w, h).close().fill(0x334A_8CFF);
    d.polyline(&points).stroke(0xFF4A_8CFF, 2.0);
    d
}

/// Add a sample and draw again. `set_drawing` repaints only: no layout.
pub fn push_sample(ui: &mut Ui, s: &mut Series, value: f32) {
    s.samples.push_back(value);
    if s.samples.len() > s.max {
        s.samples.pop_front();
    }
    let chart = ui.find("chart").expect("a canvas with id chart");
    let size = ui.layout(chart).map(|l| l.content).expect("update the UI once before drawing");
    ui.set_drawing("cpu", &chart_drawing(s, size.width, size.height));
    ui.set_data("cpu.now", format!("{:.0}%", value * 100.0));
}
```

### An image viewer

Decode an image **file** (PNG, JPEG, BMP, ICO, TGA, QOI, PSD, HDR, DDS) into an `image` with a `fit` that a drop-down changes. The recipe writes its own PNG first, so it needs no fixture. Picture: `image-viewer`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#image
const VIEWER: &str = r##"
<box class="app">
  <box class="row">
    <text class="muted">Fit</text>
    <select id="fit" style="width: 110" value="contain" on-change="fit">
      <option value="contain">contain</option>
      <option value="cover">cover</option>
      <option value="fill">fill</option>
      <option value="none">none</option>
    </select>
  </box>
  <box class="card grow" style="padding: 0; overflow: hidden">
    <image id="photo" src="photo" fit="contain" class="grow"/>
  </box>
</box>"##;

/// A small PNG file, so this recipe needs no fixture. A real app has its own files.
pub fn write_test_png(path: &Path) {
    let (w, h) = (160u32, 90u32);
    let mut surface = Surface::new(w, h);
    let (pixels, stride) = surface.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            let (r, g) = ((x * 255 / w).saturating_sub(checker), (y * 255 / h).saturating_sub(checker));
            pixels[(y * stride + x) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | 160;
        }
    }
    surface.save(path).unwrap();
}

/// Decode a file and show it in `<image src="photo"/>`. PNG, JPEG, GIF, WebP, TIFF, BMP, ICO,
/// TGA, QOI, PSD, HDR and DDS work; animated files play. On an error the image stays as it
/// was, and you get the reason.
pub fn show_picture(ui: &mut Ui, path: &Path) -> Result<(), rf_image::Error> {
    ui.load_image_file("photo", path) // from memory: ui.load_image("photo", &bytes)
}

pub fn viewer_action(ui: &mut Ui, a: &Action) {
    if &*a.name == "fit" {
        let photo = ui.find("photo").unwrap();
        ui.set(photo, "fit", select::value(ui, a.node)).unwrap();
    }
}
```

### Load images in the background, and add a format

Big files decode on worker threads, so the window does not stall. A new file format is a `DecoderProvider`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#image-async
/// Big files decode on worker threads, so the window does not stall. The image
/// shows at the first `update` after its decode ends. Put a placeholder first.
pub fn load_in_background(ui: &mut Ui, path: PathBuf, wake: impl Fn() + Send + Sync + 'static) {
    ui.set_image("photo", 1, 1, vec![0xFF20_2226]);
    ui.set_image_loaded_callback(wake); // runs on a worker: wake the event loop (rf_platform::Waker)
    ui.load_image_file_async("photo", path); // or load_image_async(name, bytes)
    // ui.images_loading() is the number of loads not shown yet. A later load or set_image of the same name wins.
}
```

```rust
// from: crates/renderfi/examples/guide_draw.rs#image-decoder
/// A new file format is a `DecoderProvider`. This one reads "RFPX": the four letters, width and height
/// as u16 (little endian), then RGB bytes.
pub struct RfpxDecoder;

impl DecoderProvider for RfpxDecoder {
    fn id(&self) -> &'static str {
        "rfpx"
    }
    fn name(&self) -> &'static str {
        "RFPX image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rfpx"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"RFPX") // formats without a signature return false and match by extension
    }
    fn decode(&self, source: &Source<'_>, _options: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let b = source.bytes();
        let (w, h) = (u16::from_le_bytes([b[4], b[5]]) as u32, u16::from_le_bytes([b[6], b[7]]) as u32);
        let pixels = b[8..].chunks(3).filter(|c| c.len() == 3).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
        ImageBuf::new(w, h, pixels) // premultiplied 0xAARRGGBB, rows from the top, upright
    }
}

/// Decoders are tried in order: put yours before the built-in ones to replace a format.
pub fn add_rfpx(ui: &mut Ui) {
    ui.image_codecs_mut().add_decoder_first(Arc::new(RfpxDecoder));
}
```

### Render targets: a thumbnail and a 3D scene

A panel drawn into a texture and shown by an `image`, and a `Scene3d` that the GPU or the CPU draws. Picture: `targets`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#targets
/// A render target is a named texture that the renderer fills. `<image src="thumb"/>` shows it
/// like any image (fit, clip, radius). Sizes are in device pixels.
pub fn thumbnail(ui: &mut Ui, panel: NodeId) {
    ui.create_target("thumb", 160, 100); // before the first update that shows it
    // UI to texture: draw a node and its subtree (a thumbnail, a cached panel).
    // The CPU renderer does it in render_into; a GPU app gives ui.take_target_jobs() to its backend.
    ui.render_node_to_target("thumb", panel, 1.0, 0xFF00_0000).unwrap();
}

/// A 3D view described once as a `Scene3d`. With a GPU renderer the scene goes to a target (4x MSAA, no
/// pixels copied). Without one, the CPU draws the same scene into image pixels.
pub fn show_scene<R: RenderTargets>(ui: &mut Ui, name: &str, scene: &Scene3d, size: (u32, u32), gpu: Option<&mut R>, soft: &mut Soft3d) {
    match gpu {
        Some(gpu) => {
            ui.create_target(name, size.0, size.1);
            gpu.set_target_scene(name, scene.clone());
        }
        None => {
            soft.resize(size.0, size.1);
            soft.render(scene);
            ui.set_image(name, size.0, size.1, soft.pixels());
        }
    }
}

/// Bring your own engine: the callback gets the native Vulkan handles (device, the frame's command
/// buffer, the target's image and view, size, frame index) in each frame that shows the target
/// while it is dirty. Rust only for now: the C API has no GPU backend yet.
pub fn custom_renderer(gpu: &mut VulkanRenderer) {
    gpu.set_target_renderer("engine", Some(Box::new(|pass: &TargetPass| {
        let _ = (pass.command_buffer, pass.image, pass.view, pass.width, pass.height, pass.frame_index);
        // record your commands into pass.command_buffer
    })));
    gpu.mark_target_dirty("engine"); // draw again in the next frame
}
```

### A 3D view in a panel

An `image` filled by the CPU 3D renderer. Dragging orbits. Picture: `view3d`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#view3d
const VIEW: &str = r##"
<box class="app">
  <style> .frame { border-radius: 6; overflow: hidden; border-width: 1; border-color: var(--rf-line) } </style>
  <box class="row"><text class="title">Perspective</text><box class="grow"/><text class="muted">drag to orbit</text></box>
  <box class="frame grow">
    <image id="view" src="view" fit="fill" class="grow" on-drag="view.drag"/>
  </box>
</box>"##;

/// A 3D view is an `image` that the app fills. Soft3d draws on the CPU;
/// a GPU renderer can fill the same node later.
pub struct View3d {
    r3d: Soft3d,
    mesh: Mesh,
    pub yaw: f32,
    pub pitch: f32,
    /// Where the last drag step ended: drag actions give the offset from the start.
    last: (f32, f32),
}

impl View3d {
    /// Call it before the first `Ui::update`: an `image` needs pixels from the start.
    pub fn new(ui: &mut Ui) -> View3d {
        ui.set_image("view", 1, 1, vec![0xFF2C_2F36]);
        View3d { r3d: Soft3d::new(1, 1), mesh: Mesh::cube(1.0), yaw: 0.6, pitch: 0.4, last: (0.0, 0.0) }
    }

    /// Draw the scene at the size of the node, in device pixels (`scale` is 2.0 on a HiDPI screen).
    pub fn render(&mut self, ui: &mut Ui, scale: f32) {
        let Some(node) = ui.find("view") else { return };
        let Some(rect) = ui.layout(node).map(|l| l.rect) else { return };
        let (w, h) = ((rect.width * scale).round().max(1.0) as u32, (rect.height * scale).round().max(1.0) as u32);
        self.r3d.resize(w, h); // no work when the size is the same
        let eye = [4.0 * self.yaw.cos(), 2.2 + self.pitch, 4.0 * self.yaw.sin()];
        self.r3d.begin(0xFF2C_2F36, &look_at(eye, [0.0, 0.8, 0.0], [0.0, 1.0, 0.0]), &perspective(0.8, w as f32 / h as f32, 0.1, 50.0));
        self.r3d.draw_unlit(&Mesh::grid(3.0, 1.0, 0.02), &IDENTITY4, 0xFF4A_4F5A);
        let mut model = rotate_yx(0.3, 0.0);
        model[13] = 1.0; // move the cube up: it stands on the grid
        self.r3d.draw(&self.mesh, &model, 0xFFCC_8844, [-0.4, -1.0, -0.7]);
        ui.set_image("view", w, h, self.r3d.pixels());
    }

    /// Orbit while the user drags the view.
    pub fn action(&mut self, a: &Action) -> bool {
        if &*a.name != "view.drag" {
            return false;
        }
        if a.event == "drag-start" {
            self.last = (0.0, 0.0);
        }
        self.yaw -= (a.dx - self.last.0) * 0.01;
        self.pitch = (self.pitch + (a.dy - self.last.1) * 0.01).clamp(-1.0, 1.5);
        self.last = (a.dx, a.dy);
        true
    }
}
```

## Your own widgets

### A custom widget type

A `knob`: a node type with a `value` property and default size, look and drag handler, usable in markup by name. The app turns the value from the drag actions. From C: `rfRegisterType`.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#custom-widget
/// Your own widget type: a `box` with a `value` property and defaults for its size, look, cursor
/// and handler. Markup can use it by name, CSS can still change every default, and its events come
/// back as actions like those of any node. (From C: `rfRegisterType`.)
pub fn register_knob(ui: &mut Ui) -> Result<(), renderfi::Error> {
    let value = PropDesc::new("value", Kind::Float, 0.5).with_flags(flags::PAINT).with_doc("0 to 1");
    let defaults: [(&str, Value); 6] = [
        ("width", "24px".into()),
        ("height", "24px".into()),
        ("border-radius", "12".into()),
        ("background-color", "#4a8cff".into()),
        ("on-drag", "knob.turn".into()), // a default handler: every knob sends this action when dragged
        ("role", "slider".into()),
    ];
    ui.context_mut().add_type("knob", "box", "A round knob you drag up and down.", &defaults, vec![value])?;
    Ok(())
}

/// The app turns the value. The knob has no code of its own: it is a node type.
pub fn knob_action(ui: &mut Ui, a: &renderfi::Action, start: &mut f32) {
    if &*a.name != "knob.turn" {
        return;
    }
    if a.event == "drag-start" {
        *start = ui.get(a.node, "value").ok().and_then(|v| v.as_f32()).unwrap_or(0.5);
    }
    let v = (*start - a.dy * 0.01).clamp(0.0, 1.0);
    ui.set(a.node, "value", v).unwrap();
    ui.set(a.node, "opacity", 0.3 + 0.7 * v).unwrap(); // show it
}
```

## Threads and tests

### Work on a background thread

A worker writes signals with a `SignalSender` and makes nodes with a `Transaction`. The UI thread applies them at the next update. The `wake` function wakes a sleeping event loop. Picture: `worker`.

```rust
// from: crates/renderfi/examples/guide_data.rs#worker
const JOBS: &str = r##"
<box class="app">
  <box class="card">
    <text text={job.percent}/>
    <box id="log" style="flex-direction: column; gap: 2"/>
  </box>
</box>"##;

/// Work on another thread. Nothing here touches the `Ui` directly:
/// `SignalSender` and `Remote` queue their changes, and the next `Ui::update`
/// on the UI thread applies them in order. `wake` makes a sleeping event
/// loop run that update (with rf-platform: `platform.waker()`).
pub fn spawn_worker(ui: &Ui, log: NodeId, wake: impl Fn() + Send + 'static) -> std::thread::JoinHandle<()> {
    let data = ui.signal_sender();
    let remote = ui.remote();
    std::thread::spawn(move || {
        for step in 1..=4 {
            std::thread::sleep(std::time::Duration::from_millis(5)); // the real work
            data.set("job.percent", format!("{}% done", step * 25));
            // a transaction applies as one unit: no frame shows half of it
            let mut tx = remote.transaction();
            let line = tx.create("text");
            tx.set(line, "text", format!("step {step} finished"));
            tx.append_child(log, line);
            tx.commit();
            wake();
        }
    })
}
```

### Test your UI without a window

Load, update, send input, read the result. `dump_tree()` and `dump_accessibility()` show the UI as text, so a test (or an AI) can check it without pixels.

```rust
// from: crates/renderfi/examples/guide_data.rs#testing
/// A UI test needs no window: load, update, send input, read the result.
/// `dump_tree` and `dump_accessibility` show the UI as text.
pub fn counter_test() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: row; gap: 8; padding: 8">
                  <box id="inc" on-click="inc" style="padding: 4 10; background-color: #383b42"><text>Add one</text></box>
                  <text id="count" text={count}/>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("count", "0");
    ui.update(300.0, 60.0);

    // the accessibility tree shows what a screen reader (or an AI) sees
    let access = ui.dump_accessibility();
    assert!(access.contains(r#"button "Add one""#), "{access}");

    // click the button like a user: move, press, release
    let r = ui.layout(ui.find("inc").unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Default::default() });
    let actions = ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    assert_eq!(actions.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["inc"]);

    // the app reacts; the tree dump shows the new text
    ui.set_data("count", "1");
    ui.update(300.0, 60.0);
    assert!(ui.dump_tree().contains(r#"text="1""#));
    assert!(ui.take_warnings().is_empty(), "styling problems show up here");
}
```

Also useful in tests: `ui.set_time(0.0)` (a fixed clock), `ui.render_to_image(...)`, and `assert!(ui.take_warnings().is_empty())`. For whole apps, [rf-testkit](testing.md) finds elements by role, text or selector, clicks and types like a user, waits, and compares screenshots.

### A window app

The full loop with widgets, the GPU renderer with a CPU fallback, the clipboard and input methods is in [the app loop](app-loop.md). The smallest one is in the [quick start](README.md#quick-start).
