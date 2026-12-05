# App kit: undo, forms, numbers and dates

Most apps need the same few things on top of a UI: undo and redo, forms that check what the user typed, and numbers and dates written the way the user's language writes them.

- **Undo and redo** and **form validation** are in the `rf-app-kit` crate. It uses only the public renderfi API, like `rf-widgets`, so an app that does not need it does not pay for it.
- **Numbers and dates** are in the engine (`renderfi::locale`), because `text-args` placeholders use them.

```toml
[dependencies]
rf-app-kit = { path = "path/to/renderfi/crates/rf-app-kit" }
```

## Undo and redo

### Commands and the stack

A command is one change the user made. It can apply and revert itself, and it has a label for the Edit menu. The stack keeps the commands that were done and the ones that were undone.

The **context** is what commands change; the stack never looks inside it. For a document you own, `UndoStack<Owned<Doc>>` gives every command a `&mut Doc`. When the parts an editor changes live in different variables (a `Ui`, the widgets, a model), name them with the `Context` trait: `type Of<'a> = Parts<'a>`, a struct of borrows made for each `undo(&mut Parts { .. })` call. The modeler does this (`apps/modeler/src/history.rs`).

```rust
// from: crates/renderfi/examples/guide_appkit.rs#command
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
```

| `UndoStack` method | what it does |
|---|---|
| `push(cx, cmd)` | Apply a command and keep it. |
| `record(cmd)` | Keep a command whose change already happened (a widget changed its value itself). |
| `undo(cx)`, `redo(cx)` | Revert the newest step, apply the step undone last. False when there is nothing to do. |
| `undo_label()`, `redo_label()` | `Some("Move Cube")`: for the menu. A label can also be a language key (`undo.move = Move {name}`), with its placeholders from `Command::label_args`; `history::shown_label` and the Edit menu show it in the active language, also after a language switch. |
| `undo_command()`, `redo_command()` | The next step itself. |
| `begin(label)`, `commit()`, `cancel(cx)` | A transaction: the commands in between are one step. `cancel` reverts them. Transactions nest. |
| `seal()` | The newest step takes no more merges (call it when a drag ends). |
| `set_merge_window(d)` | Commands with the same `merge_key` merge when they come within `d` of each other (default 1 s). |
| `set_limit(Limit { steps, bytes })` | Keep at most this many steps and about this many bytes (by `Command::size`). The oldest go first. Default 1000 steps, 64 MiB. |
| `mark_clean()`, `is_dirty()` | After saving: clean. Dirty while the state differs from the saved one, also when undo goes back to it (then it is clean again). |
| `version()` | Grows with every change of the stack: update menus only when it changed. |
| `done_labels()`, `undone_labels()` | The history, for a history panel. |

**Merging.** A drag sends a change per pointer move. Give those commands the same `merge_key` and a `merge` that keeps the start and takes the new end, and the whole drag is one step. A merge that comes back to where it started (`is_noop`) is dropped.

### Undo for a UI, for free

`rf_app_kit::history` makes the user's widget changes undoable with no command code:

- `ValueTracker` watches the widgets with an `on-change` action and remembers their values. For each "change" action it gives a `SetValue` command with the value before and after. The value is an input's `text`, else the `value` property (sliders, number fields, selects, color pickers), else `checked` (checkboxes, toggles).
- A widget bound to data (`value={box.width}`) records the **data path**: the store gets the new value, so every other place bound to it follows, and undo sets the data back.
- The step is named by the widget's accessible name (`ui.accessible_name(node)`), else its tooltip, its `id` or its action. Pass `Some(label)` to name it yourself.
- `UndoMenu` keeps the Edit menu right: the items whose `on-click` is `edit.undo` and `edit.redo` are disabled when there is nothing to do, and otherwise read "Undo Width" (the language key `edit.undo.named`, like `edit.undo.named = Rückgängig: {action}`, with the plain text as the English fallback).
- `history::handle_action` undoes or redoes for the `edit.undo` and `edit.redo` actions. The menu items' shortcuts send them: `shortcut="Ctrl+Z"` and `shortcut="Ctrl+Shift+Z, Ctrl+Y"` (a menu item can have several shortcuts, separated by commas; the menu shows the first).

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

- While a text field is being edited, Ctrl+Z goes to the field's own undo (menu shortcuts are off while typing). When the field is left, its whole edit is one step of the app's stack.
- `SetValue::property(ui, node, prop, value, label)` and `SetValue::data(ui, path, value, label)` are commands you can push yourself. They work with any context whose `Of<'a>` implements `HasUi` (`Owned<Ui>`, or your parts struct that holds the `Ui`).
- After undo, read values again from the UI or the data store: the commands change only those.

The modeler (`apps/modeler`) uses one stack for property edits (each commit of the Properties panel's property grid, and the toolbar's widgets through the tracker), timeline key edits (snapshots of the keys, taken when the timeline reports `KeysChanged` or `ValueChanged`; a key drag merges into one step) and outliner moves (`TreeModel::position` before, `restore_positions` to undo). Its labels are language keys, so Edit > Undo reads "Rückgängig: Camera verschieben" after switching to German. Its tests (`apps/modeler/src/tests.rs`) drive all three with real input, headless.

## Form validation

Rules go in the markup. A `form` checks its fields, CSS shows their state, `field-error` elements show the messages, and the form's `on-submit` action reaches the app only when every field is right.

```html
<form id="signup" on-submit="signup" style="gap: 6; padding: 8">
  <style>
    input:user-invalid { border-color: #e5534b }
    field-error { color: #e5534b; font-size: 12 }
  </style>
  <input id="email" required pattern="[^@ ]+@[^@ ]+\.[a-z]+" style="height: 24; border-width: 1"/>
  <field-error for="email"/>
  <input id="age" min="13" max="130" style="height: 24; border-width: 1"/>
  <field-error for="age" message-key="signup.age"/>
  <select id="plan" required placeholder="Choose a plan"><option value="free">Free</option><option value="pro">Pro</option></select>
  <checkbox id="terms" required>I agree to the terms</checkbox>
  <button on-click="form:submit"><text>Sign up</text></button>
</form>
```

### Rules

| rule | on | the field is right when |
|---|---|---|
| `required` | `input`, `textarea`, `select`, `combo-box`, `radio-group`, `date-picker`, `time-picker`, `checkbox`, `toggle` | it is not empty (a select, combo-box or picker has a value, a radio is chosen, a checkbox is checked) |
| `min-length`, `max-length` | `input`, `textarea` | it has at least / at most this many characters (typing and pasting stop at `max-length`) |
| `pattern` | `input`, `textarea` | the whole text matches the pattern (see below) |
| `min`, `max` | `input`, `textarea` | the text is a number in this range (written the user's way, `2,5` in German, or with a point) |
| `step` | `input`, `textarea` | the number is `min` (or 0) plus a whole number of steps (`any` or empty: no step); message `validation.step` (`{step}`) |
| `min`, `max` as dates (`2026-01-01`) | `date-picker`, `input` | the value is a date (`YYYY-MM-DD`) in this range |
| `validate` | every field above, and `number-field` | every validator named here (separated by spaces) says so |

An empty field that is not `required` is right; the other rules are not checked. A `number-field` keeps its own `min` and `max` (it clamps), so it only has `validate`. A `date-picker` keeps typed and chosen dates inside its `min` and `max` too, but code (or a binding) can set any date; in a form that date is wrong. Widgets made of parts (combo-box, date-picker, time-picker, radio-group) carry the state themselves: style `date-picker:user-invalid date-input`, for example. On a failed submit the focus goes to the widget's first part.

Validators are app code, registered by name with `forms.add_validator("free-name", |value| ...)` (see `make_forms` in [Submit](#submit)). The value is an input's text (`Value::String`), a number-field's number (`Value::Float`), the `value` of a select, combo-box, radio-group or picker (`Value::String`; dates `YYYY-MM-DD`, times `HH:MM`) or a checkbox's `checked` (`Value::Bool`).

### Patterns

`pattern` is a small, safe regex subset. Like HTML, the **whole text** must match.

| syntax | means |
|---|---|
| `abc` | these characters |
| `.` | any character but a line break |
| `[abc]`, `[a-z0-9_]`, `[^...]` | one character of a class, or one that is not in it |
| `\d`, `\w`, `\s` | a digit, a word character (`a-z A-Z 0-9 _`), a space; `\D`, `\W`, `\S` are the opposite |
| `\.`, `\\`, `\(` ... | the character itself (any punctuation can be escaped) |
| `\n`, `\t` | a line break, a tab |
| `*`, `+`, `?` | 0 or more, 1 or more, 0 or 1 of what is before |
| `{n}`, `{n,}`, `{n,m}` | n, n or more, n to m (at most 1000) |
| `a\|b` | either side |
| `(...)`, `(?:...)` | a group |
| `^`, `$` | the start, the end |

Not supported: back references, look-around, named groups, flags and Unicode classes. Lazy repeats (`*?`) mean the same as greedy ones. Any pattern is safe: matching runs all paths at once, so it takes time in proportion to the text length times the pattern size, never more (`(a+)+$` on 10,000 letters is instant). A pattern that does not compile is reported by `forms.take_warnings()` (`<input id="zip">: pattern, character 3: '(' without ')'`), and the rule is skipped. `rf_app_kit::Pattern` is the same matcher for your own code (it is `renderfi::pattern::Pattern`; the rules themselves are `Ui::field_rule`, which the HTML preset uses too).

### State and styles

Every field in a form gets the `validity` property, which CSS reads:

| `validity` | matches | when |
|---|---|---|
| `valid` | `:valid` | every rule holds |
| `invalid` | `:invalid` | a rule is broken, but the user has not changed the field yet |
| `user-invalid` | `:invalid`, `:user-invalid` | a rule is broken and the user changed the field, or tried to submit |

Style `:user-invalid`: then a new, empty form shows no red, like `:user-invalid` in browsers.

### Messages

A `field-error` with `for="<field id>"` shows the message of the first broken rule while the field is `user-invalid`, and is hidden otherwise. The field's `described-by` names it, so screen readers read the message after the field's name (`dump_accessibility` shows `description="..."`).

The messages come from the language table. English is built in:

| key | placeholders | English |
|---|---|---|
| `validation.required` | | Fill in this field. |
| `validation.min-length` | `{min}` | Use at least {min} characters. |
| `validation.max-length` | `{max}` | Use at most {max} characters. |
| `validation.email` | | Enter an email address. |
| `validation.url` | | Enter a URL. |
| `validation.pattern` | | Use the format asked for. |
| `validation.number` | | Enter a number. |
| `validation.min` | `{min}` | Enter {min:number} or more. |
| `validation.max` | `{max}` | Enter {max:number} or less. |
| `validation.date` | | Enter a date. |
| `validation.date-min` | `{min}` | Choose {min:date} or later. |
| `validation.date-max` | `{max}` | Choose {max:date} or earlier. |

`message-key` on a `field-error` replaces the key for every rule of its field (a pattern deserves its own words: `signup.zip = Five digits, like 12345.`). A validator's `Message` has its own key, placeholders and English text.

### Submit

`<button on-click="form:submit">` (any node inside the form with the action `form:submit`), and Enter in an input of the form that has no `on-submit` of its own, submit it. Then every field is checked and shows its state. If one is wrong, the first wrong field gets the focus and nothing else happens. If all are right, the app gets the form's `on-submit` action (event `submit`, node: the form, payload: the form's data URL-encoded, `name=Ada&plan=pro`; `ui.form_data(form)` gives the pairs, from each field's `name`).

An HTML page (the [HTML preset](porting-from-the-web.md#forms)) needs no `on-click`: its submit buttons send `form:submit` and its reset buttons `form:reset`. A reset gives every field its first value back, counts them as untouched, and sends the form's `on-reset` action when it has one. HTML's `maxlength` and `minlength` become `max-length` and `min-length`; `type="email"` and `"url"` are checked by their type (`validation.email`, `validation.url`).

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

| `Forms` method | what it does |
|---|---|
| `filter(ui, actions)` | Handles `form:submit` actions; passes the others on. |
| `frame(ui)` | After each update: finds forms and fields, checks the changed ones, shows their state. True when it changed the UI. |
| `validate(ui, form)`, `submit(ui, form)` | The same from code. |
| `error(field)`, `is_valid(form)` | What is wrong. |
| `reset(ui, form)` | Fields count as untouched again (after a successful submit). |
| `add_validator(name, f)`, `take_warnings()` | Custom rules; problems in the markup. |

## Numbers and dates

A language table says how its language writes numbers and dates, in `locale.*` lines. Every key is optional; a missing one keeps the English default. The names of months and days and AM/PM come from CLDR (rf-intl) for the language on show, so a table needs them only to change them. `locale.months-standalone` and `locale.months-standalone-short` are the names of a month that stands alone (a calendar's title: Russian `ноябрь`, but `26 ноября`); the pattern letters `LLL` and `LLLL` show them, and a table that sets only `locale.months` uses those names for both. `locale.days-min` is the shortest name of a day (`Mo`, the columns of a calendar, pattern `EEEEEE`); without it `locale.days-short` is used.

```text
locale.decimal = ,
locale.group = .
locale.currency = €
locale.currency-format = # ¤
locale.percent-format = # %
locale.date = dd.MM.yyyy
locale.time = HH:mm
locale.datetime = dd.MM.yyyy HH:mm
locale.first-day = 1
locale.months = Januar, Februar, März, April, Mai, Juni, Juli, August, September, Oktober, November, Dezember
locale.months-short = Jan., Feb., März, Apr., Mai, Juni, Juli, Aug., Sept., Okt., Nov., Dez.
locale.days = Montag, Dienstag, Mittwoch, Donnerstag, Freitag, Samstag, Sonntag
locale.days-short = Mo., Di., Mi., Do., Fr., Sa., So.
locale.am = AM
locale.pm = PM
```

| key | default | meaning |
|---|---|---|
| `locale.decimal` | `.` | between the whole part and the fraction |
| `locale.group` | `,` | between groups of digits (`""`: none; `" "` in quotes keeps a space) |
| `locale.group-size` | `3` | digits per group |
| `locale.currency`, `locale.currency-format` | `$`, `¤#` | the symbol, and where it goes (`¤` symbol, `#` number) |
| `locale.percent-format` | `#%` | where the percent sign goes |
| `locale.date`, `locale.time`, `locale.datetime` | `yyyy-MM-dd`, `HH:mm`, `yyyy-MM-dd HH:mm` | date and time patterns |
| `locale.months`, `locale.months-short`, `locale.days`, `locale.days-short` | CLDR's names of the language (English without a language) | names, separated by commas (days from Monday) |
| `locale.months-standalone`, `locale.months-standalone-short`, `locale.days-min` | CLDR's names; else `locale.months`... | a month's name alone and the shortest day names: the date picker's calendar shows them |
| `locale.am`, `locale.pm` | CLDR's text (`AM`, `PM`) | for the 12-hour clock (and the time picker) |
| `locale.first-day` | `1` | the first day of the week in calendars: 1 Monday ... 7 Sunday (ISO 8601) |

### In text: placeholders with a format

A `text-args` placeholder can say how to write its value: `{name:kind}` or `{name:kind:arg}`. Values in `text-args` are written the plain way (a point for decimals; dates as `yyyy-MM-dd`, `yyyy-MM-ddTHH:mm[:ss]`, or Unix seconds), and the text shows them the language's way.

| placeholder | value | English (modeler) | German (modeler) |
|---|---|---|---|
| `{n:number}` | `1234.5` | 1,234.5 | 1.234,5 |
| `{n:number:2}` | `1234.5` | 1,234.50 | 1.234,50 |
| `{n:number:~2}` | `1234.5` | 1,200 | 1.200 |
| `{p:percent}` | `0.25` | 25% | 25 % |
| `{c:currency}` | `9.5` | $9.50 | 9,50 € |
| `{d:date}` | `2026-11-26` | 11/26/2026 | 26.11.2026 |
| `{d:time}` | `2026-11-26T14:05` | 2:05 PM | 14:05 |
| `{d:datetime}` | `2026-11-26T14:05` | 11/26/2026 2:05 PM | 26.11.2026 14:05 |
| `{d:date:EEEE, d MMMM}` | `2026-11-26` | Thursday, 26 November | Donnerstag, 26 November |

`number` shows up to 3 decimals without trailing zeros; `:2` exactly 2; `:~3` at most 3 significant digits. `currency` shows 2 decimals unless told. A value that does not read as its kind is shown as it is.

```html
<box style="flex-direction: column; gap: 4; padding: 8">
  <text text-key="order" text-args="n=3; total=1234.5; when=2026-11-26T14:05">Order of {n} items: {total:currency} on {when:date}</text>
  <text text-args="part=0.256">Share: {part:percent:1}</text>
</box>
```

Date patterns:

| pattern | part |
|---|---|
| `yyyy`, `yy` | year (2026, 26) |
| `M`, `MM`, `MMM`, `MMMM` | month (3, 03, Mar, March) |
| `d`, `dd` | day of the month |
| `EEE`, `EEEE` | day of the week (Thu, Thursday) |
| `H`, `HH` | hour, 0 to 23 |
| `h`, `hh`, `a` | hour, 1 to 12, and AM or PM |
| `m`, `mm`, `s`, `ss` | minute, second |
| `'text'` | text as it is (`''` is a quote) |

The `number-field` widget writes its number with the language's decimal separator (`1,25 m` in German) and reads typed numbers with a point or a comma.

### In code

`ui.locale()` is the active language's `Locale` (English without a language). `renderfi::locale::Date` and `DateTime` are the calendar math (Gregorian, no time zones) that date pickers share.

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

| | |
|---|---|
| `format_number(v, digits)`, `format_plain(v, digits)` | with and without group separators; `Digits::Auto`, `Fixed(n)`, `Significant(n)` |
| `format_percent`, `format_currency` | 0.25 is 25% |
| `parse_number(text)` | reads `1.234,5` in German |
| `format_date(&datetime, pattern)` | the patterns above |
| `month_name(m, short)`, `day_name(d, short)`, `first_day` | for calendars |
| `Date::new`, `parse`, `add_days`, `add_months`, `weekday`, `iso_week`, `month_grid`, `days_in_month`, `is_leap_year`, `Time` | calendar math (the date and time pickers use the same code: `rf_widgets::date` is this module) |
| `DateTime::parse`, `from_unix`, `unix`, `to_string` | reading and writing times |
| `renderfi::locale::fill(template, args, &locale)` | what `text-args` does, for your own strings |
