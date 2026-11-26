# Widgets

`rf-widgets` has the form and editor widgets and docking. It is built only on the public `renderfi` API: a widget is a node type plus code that reacts to actions.
You can write widgets like these in your own crate.

## Wiring

Five steps. Do them in this order.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#widgets-wiring
/// What an app does with widgets, in order. `events` are the `Input`s of one frame.
pub fn wiring(events: Vec<Input>) -> Vec<String> {
    let mut ui = Ui::new();
    rf_widgets::register(&mut ui).unwrap(); // 1. the widget types, before any markup that uses them
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap(); // 2. the default look, before your own sheets
    let root = ui.load_markup(r#"<box><slider id="volume" max="100" step="1" value="50" on-change="volume" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut widgets = Widgets::new(&mut ui).unwrap(); // 3. builds the parts of the widgets that are in the tree
    ui.update(400.0, 100.0); // the parts need a layout before the first input
    widgets.frame(&mut ui);

    let mut app_actions = Vec::new();
    for event in events {
        // 4. Widgets::input is Ui::input plus the widgets' behavior. It returns the actions for the app:
        //    value changes and chosen menu items, but not the widgets' own internal actions.
        for action in widgets.input(&mut ui, event) {
            if &*action.name == "volume" {
                app_actions.push(format!("volume = {}", slider::value(&ui, action.node)));
            }
        }
    }
    ui.update(400.0, 100.0);
    widgets.frame(&mut ui); // 5. after every update: new widgets, popups, tooltips. true = draw again
    app_actions
}
```

- `rf_widgets::register(&mut ui)` adds the node types. `rf_widgets::dock::register(&mut ui)` adds the dock types.
- `rf_widgets::STYLE` is a default look that reads theme variables with fallbacks. Load it before your own sheets so they can change it.
- `Widgets::new` must come **after** the markup is loaded. Widgets added later are built in the next `widgets.frame`.
- Use `widgets.input(&mut ui, event)` instead of `ui.input(event)`. It returns the actions for your app: value changes, chosen menu items, and every action that is not a widget's own (those start with `widget:`).
- Call `widgets.frame(&mut ui)` after each `ui.update`. It builds parts, follows property changes, places popups and tooltips, and returns true when another frame is needed.
- Widgets take part in the core's focus: a click or Tab focuses them, and keys reach them.

| `Widgets` function | what it does |
|---|---|
| `Widgets::new(&mut ui)` | look up the types, build the parts of widgets in the tree |
| `input(&mut ui, Input) -> Vec<Action>` | `Ui::input` plus widget behavior |
| `handle(&mut ui, &Action) -> bool` | for one action from `Ui::input`: true if it was a widget action (use it when you call `Ui::input` yourself) |
| `frame(&mut ui) -> bool` | per frame, after the update |
| `wake_at() -> Option<f64>` | when the next frame must run without input (a tooltip is waiting), in `Ui::now()` seconds |
| `popup_open()`, `popup_node()` | is a list, menu or picker open |
| `close_popup(&mut ui)` | close it |
| `open_context_menu(&mut ui, menu, x, y)` | open a `context-menu` at a point |
| `tooltip_node()` | the tooltip node, if shown |

Every widget keeps its state in properties (`value`, `checked`, `min` ...). So markup, data bindings (`value={obj.x}`) and code (`ui.set`) all set it the same way.
Setting a property from code never sends an action: actions come only from the user.
The parts a widget shows (a thumb, arrows, a label) are child nodes it makes itself.

A change is an action with the widget's `on-change` name and the event `"change"`. Read the new value with the helper functions below.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#widget-values
const WIDGETS: &str = r##"
<box class="app">
  <box class="row"><text class="label">select</text>
    <select id="shading" style="width: 120" value="solid" on-change="shading">
      <option value="solid">Solid</option><option value="wire">Wireframe</option><option value="rendered">Rendered</option>
    </select></box>
  <box class="row"><text class="label">slider</text><slider id="rough" class="grow" min="0" max="1" step="0.05" value="0.35" on-change="rough"/></box>
  <box class="row"><text class="label">number-field</text><number-field id="loc" style="width: 120" value="1.25" step="0.1" precision="2" unit=" m" on-change="loc"/></box>
  <box class="row"><text class="label">color-picker</text><color-picker id="base" style="width: 60" value="#b87333" on-change="base"/></box>
  <checkbox id="smooth" checked on-change="smooth">checkbox</checkbox>
  <toggle id="snap" on-change="snap">toggle</toggle>
</box>"##;

/// Every widget keeps its state in properties. These functions read and write them.
pub fn widget_values(ui: &mut Ui) {
    let id = |ui: &Ui, name: &str| ui.find(name).expect("id in the markup");
    let (shading, rough, loc, base, smooth) = (id(ui, "shading"), id(ui, "rough"), id(ui, "loc"), id(ui, "base"), id(ui, "smooth"));

    // select: the chosen option's value, its place in the list, and a way to choose
    assert_eq!(select::value(ui, shading), "solid");
    assert_eq!(select::index(ui, shading), Some(0));
    assert_eq!(select::options(ui, shading).len(), 3);
    select::set_value(ui, shading, "wire").unwrap();

    // slider and number-field: f64 values, kept inside min and max and snapped to step
    slider::set_value(ui, rough, 0.5).unwrap();
    assert_eq!(slider::value(ui, rough), 0.5);
    number::set_value(ui, loc, 2.0).unwrap();
    assert_eq!(number::value(ui, loc), 2.0);
    assert_eq!(number::format_number(2.0, 2, " m"), "2.00 m"); // how the field shows a number
    assert_eq!(rf_widgets::snap(0.37, 0.0, 1.0, 0.05), 0.35); // the rule behind step

    // color-picker: 0xAARRGGBB, straight alpha
    color::set_value(ui, base, 0xFF33_66CC).unwrap();
    assert_eq!(color::to_hex(color::value(ui, base)), "#3366cc");
    assert_eq!(color::parse_hex("#3366cc"), Some(0xFF33_66CC));

    // checkbox and toggle: the core `checked` property
    check::set_checked(ui, smooth, false).unwrap();
    assert!(!check::checked(ui, smooth));

    // every widget property is also a normal property: ui.set and ui.get work, and so do data bindings
    ui.set(loc, "step", 0.5).unwrap();
    assert_eq!(ui.get(loc, "step"), Ok(Value::Float(0.5)));

    // a shortcut text, as written on a menu-item
    assert_eq!(shortcut::parse("Shift+Ctrl+Z"), Some((Key::Char('z'), Modifiers { shift: true, ctrl: true, ..Default::default() })));
}
```

## button

A `box` that is a row, centers its children vertically (`align-items: center`), has a pointer cursor and the role `button`, and can have a tooltip. Handle it with `on-click`.

```html
<box style="flex-direction: row; gap: 6; padding: 8">
  <button on-click="file.save" tooltip="Save (Ctrl+S)" tooltip-key="tip.save"><text>Save</text></button>
  <button on-click="file.open" disabled><text>Open</text></button>
</box>
```

| attribute | meaning |
|---|---|
| `tooltip`, `tooltip-key` | text shown after the pointer rests on it for 0.5 s (`rf_widgets::TOOLTIP_DELAY`). Every widget has these |

The tooltip is a `tooltip` node at the end of the root. It sits under the pointer, or above when there is no room. A press hides it. Use `widgets.wake_at()` in your loop so it shows without more input.

## select

A drop-down list. A click opens the list under it (above if there is no room). Keys: Up/Down choose, Enter or Space open. In the list: Up/Down, Home/End, Enter, Escape.

```html
<select id="shading" style="width: 140" value="solid" on-change="shading">
  <option value="solid" text-key="shading.solid">Solid</option>
  <option value="wire">Wireframe</option>
  <option value="rendered">Rendered</option>
</select>
```

| attribute | meaning |
|---|---|
| `value` | the `value` of the chosen option |
| `placeholder` | shown when no option has the value |
| `on-change` | action name |
| `option` `value` | what the select stores. Default: the option's text |

Options can come from data:

```html
<select id="mode" style="width: 160" value="orbit" on-change="mode">
  <repeat each={modes}><option value={item.id} text={item.name}/></repeat>
</select>
```

```rust
// from: crates/renderfi/examples/guide_widgets.rs#select-from-data
const MODES: &str = r##"
<box class="app">
  <select id="mode" style="width: 160" value="orbit" on-change="mode">
    <repeat each={modes}><option value={item.id} text={item.name}/></repeat>
  </select>
</box>"##;

/// Options from a list: the options change when the list does.
pub fn show_modes(ui: &mut Ui) {
    let modes = [("orbit", "Orbit"), ("fly", "Fly"), ("walk", "Walk")];
    ui.set_list("modes", modes.iter().map(|(id, name)| Row::new(*id).with("id", *id).with("name", *name)).collect());
}
```

Helpers: `select::value(ui, node) -> String`, `select::index(ui, node) -> Option<usize>`, `select::options(ui, node) -> Vec<NodeId>`, `select::set_value(ui, node, "wire")`.

## slider

A horizontal slider. Press on the track to jump, drag to follow. Keys: Left/Down and Right/Up step, Home/End go to the ends. A key press moves by `step`, or by 1/100 of the range when `step` is 0.

```html
<slider id="roughness" min="0" max="1" step="0.05" value="0.35" on-change="roughness" style="width: 200"/>
```

| attribute | default | meaning |
|---|---|---|
| `value` | 0 | the value |
| `min`, `max` | 0, 1 | the range |
| `step` | 0 | values snap to `min + n * step`. 0: no snapping |

Helpers: `slider::value(ui, node) -> f64`, `slider::set_value(ui, node, v)`, `rf_widgets::snap(v, min, max, step)`.

## number-field

A number like in Blender. Drag left or right to change it (hold Shift for ten times finer), click to type (Enter keeps, Escape cancels), arrows at the sides and Up/Down/Left/Right on a focused field add or take away `step`.

```html
<box style="flex-direction: row; gap: 4">
  <number-field id="x" text="X" value="1.25" step="0.1" precision="2" unit=" m" on-change="loc.x" style="width: 110"/>
  <number-field id="angle" value="45" min="0" max="360" step="5" precision="0" unit="°" speed="0.5" on-change="angle" style="width: 90"/>
</box>
```

| attribute | default | meaning |
|---|---|---|
| `value` | 0 | the value |
| `min`, `max` | very small, very large | limits |
| `step` | 0.1 | change per arrow or key |
| `speed` | 0 | change per pixel of dragging. 0 means `step / 4` |
| `precision` | 3 | digits after the point |
| `unit` | empty | text after the number |
| `text`, `text-key` | empty | a label on the left |

The field has the class `editing` while typing. Helpers: `number::value`, `number::set_value`, `number::format_number(v, precision, unit)`.

## checkbox and toggle

`checked` is the core property, so `:checked` works in CSS. A click, or Space or Enter on a focused one, flips it.

```html
<box style="flex-direction: column; gap: 6">
  <checkbox id="bevel" checked on-change="bevel" text-key="mod.bevel">Bevel</checkbox>
  <toggle id="snap" on-change="snap">Snap to grid</toggle>
</box>
```

Attributes: `text`, `text-key` (or the content), `on-change`, `checked`, `disabled`. Helpers: `check::checked(ui, node) -> bool`, `check::set_checked(ui, node, on)`.
Menu items with `checked` use the same helpers.

## color-picker

A swatch. A click opens a popup with a saturation/value square, a hue strip and a hex field (`#rgb` or `#rrggbb`).

```html
<color-picker id="base-color" value="#b87333" on-change="material.color" style="width: 60"/>
```

Colors are `0xAARRGGBB` with straight alpha. Helpers: `color::value(ui, node) -> u32`, `color::set_value(ui, node, argb)`, `color::to_hex`, `color::parse_hex`, `color::hsv_to_argb`, `color::argb_to_hsv`, `color::hsv_to_rgb`, `color::rgb_to_hsv`.

## dialog

A window inside the window: a title bar, content and a row of buttons. A `modal` dialog has a backdrop that fades in, and it is a core focus scope (see [markup](markup.md#focus-scopes-and-inert)): the rest of the UI is inert, Tab and Shift+Tab stay inside, and the focus goes back where it was when it closes. A dialog that is not modal floats over the UI; drag it by its title. Dialogs scale in when they open and fade out when they close.

```html
<box style="padding: 8">
  <dialog id="settings" title="Settings" modal open on-close="settings.closed">
    <checkbox id="autosave" checked>Save every 5 minutes</checkbox>
    <dialog-buttons>
      <dialog-button value="cancel" cancel text-key="rf.cancel">Cancel</dialog-button>
      <dialog-button value="apply">Apply</dialog-button>
      <dialog-button value="ok" default text-key="rf.ok">OK</dialog-button>
    </dialog-buttons>
  </dialog>
</box>
```

| attribute | meaning |
|---|---|
| `title`, `title-key` | the text of the title bar (and the dialog's accessible name) |
| `open` | the dialog shows. Set it to open the dialog; it is cleared when a button is picked |
| `modal` | a backdrop, the rest inert, Tab trapped inside |
| `on-close` | action sent with the event `"close"` when a button is picked; its `payload` is the button's value |
| `role` | `dialog`, or `alertdialog` for an urgent question |
| `dialog-button` `value` | the result. Default: its text |
| `dialog-button` `default` | Enter picks it (also Enter in a one-line input without its own `on-submit`) |
| `dialog-button` `cancel` | Escape and the close button pick it. Without one, the result is `"cancel"` |

- A dialog in markup is hidden until it opens. Then it moves to the end of the root (in a `dialog-backdrop` when modal), so it paints on top, and it moves back when it closes.
- Enter or Space on a focused `dialog-button` picks it. Keys no widget inside takes go to the dialog.
- Dialogs stack: a dialog opened from a dialog is on top, Escape closes only the top one, and the focus goes back to the first one.
- Popups opened inside a modal dialog (a select's list, a calendar) go inside it, so they still work.

```rust
// from: crates/renderfi/examples/guide_overlays.rs#dialog-markup
const SETTINGS: &str = r##"
<box class="app">
  <button id="open" class="btn" on-click="settings.open"><text>Settings...</text></button>
  <dialog id="settings" title="Settings" modal on-close="settings.closed">
    <checkbox id="autosave" checked>Save every 5 minutes</checkbox>
    <dialog-buttons>
      <dialog-button value="cancel" cancel text-key="rf.cancel">Cancel</dialog-button>
      <dialog-button value="ok" default text-key="rf.ok">OK</dialog-button>
    </dialog-buttons>
  </dialog>
</box>"##;

/// A dialog in markup opens when `open` is set, and clears it when it closes.
pub fn settings_action(ui: &mut Ui, a: &Action) {
    match &*a.name {
        "settings.open" => ui.set(ui.find("settings").unwrap(), "open", true).unwrap(),
        "settings.closed" if dialog::result(a) == &Value::from("ok") => { /* keep the settings */ }
        _ => {}
    }
}
```

Dialogs from code: `open_dialog` takes a `DialogSpec` (title, message, buttons, default, cancel, modal, alert, content nodes, action name). `DialogSpec::new(title, action)` is a modal OK / Cancel dialog. `confirm` and `prompt` are the usual questions. All return the dialog's node at once and never block: the answer comes later as the "close" action. Dialogs made by code are destroyed when they close.

```rust
// from: crates/renderfi/examples/guide_overlays.rs#dialog-api
/// What the app keeps about its questions.
#[derive(Default)]
pub struct Answers {
    pub delete: Option<bool>,
    pub name: Option<String>,
    pub export: Option<String>,
}

/// Ask: each call opens a dialog and returns at once. The answer comes
/// later as a "close" action with the name given here.
pub fn ask(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
    widgets.confirm(ui, "Delete preset?", "This cannot be undone.", "preset.delete")?;
    widgets.prompt(ui, "Rename", "New name:", "Studio light", "preset.rename")?;
    let buttons = [("cancel", "Cancel", "rf.cancel"), ("png", "PNG", ""), ("exr", "OpenEXR", "")];
    let spec = DialogSpec { message: "Export as:", buttons: &buttons, default: "png", ..DialogSpec::new("Export", "export") };
    widgets.open_dialog(ui, &spec)?;
    Ok(())
}

/// Read the answers from the actions.
pub fn answer(a: &Action, answers: &mut Answers) {
    if a.event != "close" {
        return;
    }
    match (&*a.name, dialog::result(a)) {
        ("preset.delete", Value::Bool(yes)) => answers.delete = Some(*yes), // confirm: true or false
        ("preset.rename", Value::String(s)) => answers.name = Some(s.to_string()), // prompt: the text
        ("preset.rename", _) => answers.name = None,                               // prompt: null when cancelled
        ("export", v) => answers.export = v.as_str().map(str::to_string),          // the button's value
        _ => {}
    }
}
```

| `Widgets` function | what it does |
|---|---|
| `open_dialog(&mut ui, &DialogSpec) -> NodeId` | build and open a dialog; payload: the picked button's value |
| `confirm(&mut ui, title, message, action) -> NodeId` | OK / Cancel, role `alertdialog`; payload: `true` or `false` |
| `prompt(&mut ui, title, message, text, action) -> NodeId` | a text field; payload: the text, or null when cancelled |
| `close_dialog(&mut ui, node, value)` | close it as if `value` was picked (sends the action) |
| `open_dialogs() -> Vec<NodeId>` | the open dialogs, the top one last |

`dialog::result(&action)` reads the payload. `rf_widgets::dialog::CLOSE_TIME` is the length of the closing animation. Parts: `dialog-header` (drag it), `dialog-title`, `dialog-close`, `dialog-message` (the message of dialogs made by code), `dialog-buttons`, `dialog-backdrop`.

## Toasts

Short messages that slide in at the bottom right and go away by themselves. `widgets.toast(&mut ui, text, kind, seconds)` shows one (0 seconds: it stays until closed); `toast_action` gives it a button.

```rust
// from: crates/renderfi/examples/guide_overlays.rs#toast-api
/// Tell the user something without stopping them.
pub fn notify(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
    widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 4.0)?; // gone after 4 s
    let t = widgets.toast(ui, "12 objects deleted", ToastKind::Info, 6.0)?;
    widgets.toast_action(ui, t, "Undo", "edit.undo")?; // a click sends edit.undo
    widgets.toast(ui, "Render failed: no camera", ToastKind::Error, 0.0)?; // stays until closed
    Ok(())
}
```

- `ToastKind::Info`, `Success`, `Warning`, `Error` set the class (`info`, `success`, `warning`, `error`), the icon and the role: `status` for info and success (read when the screen reader is idle), `alert` for warnings and errors (read at once).
- The pointer over a toast pauses its timer. Its close button, or its action button, dismisses it; it slides out first (`toast.closing`).
- At most `toast::MAX_TOASTS` (5) show; a new one dismisses the oldest. The newest is at the bottom.
- The time comes from `Ui::now`: tests use `ui.set_time`, apps wake up at `widgets.wake_at()`.
- `dismiss_toast(&mut ui, node)` closes one, `toasts()` lists them. Parts: `toast-stack` (move it with CSS: `toast-stack { left: 0; right: auto }`), `toast`, `.toast-icon`, `toast-text`, `toast-action`, `toast-close`.

## combo-box

A text field with a list of suggestions that follows what you type. The options are `option`s, as in a select.

```html
<combo-box id="font" value="noto" on-change="font" style="width: 200">
  <option value="noto">Noto Sans</option><option value="serif">Noto Serif</option><option value="fira">Fira Code</option>
</combo-box>
```

| attribute | default | meaning |
|---|---|---|
| `value` | empty | the chosen option's value, or the typed text |
| `filter` | `contains` | which options the text suggests: `contains` or `prefix`. Case is ignored |
| `restrict` | false | only options are values: other text goes back. The first suggestion is highlighted |
| `placeholder` | empty | shown while the field is empty |
| `on-change` | | sent when the value changes (Enter, Tab, a click on a suggestion, leaving the field) |
| `on-input` | | sent with the event `"input"` when the typed text changes |

Keys while typing: Down and Up open the list and move through it, Enter takes the highlighted suggestion (or the text), Escape closes the list (a second Escape puts the old text back), Tab completes the text to the highlighted or first suggestion (and moves on when there is nothing to complete). The field has the role `combobox`, `expanded` while the list shows, and its `active-descendant` names the highlighted suggestion.

Suggestions the app looks up (a search, a big list): answer `on-input` with `set_combo_options`.

```rust
// from: crates/renderfi/examples/guide_overlays.rs#combo-async
const FONTS: &str = r##"
<box class="app">
  <combo-box id="font" value="Noto Sans" on-change="font" on-input="font.search" style="width: 200">
    <option>Noto Sans</option><option>Noto Serif</option>
  </combo-box>
</box>"##;

/// Suggestions from the app: look them up when the text changes.
pub fn font_action(ui: &mut Ui, widgets: &mut Widgets, a: &Action, all_fonts: &[&str]) {
    if &*a.name == "font.search" {
        let typed = combo::text(ui, a.node).to_lowercase();
        let found: Vec<(&str, &str)> = all_fonts.iter().filter(|f| f.to_lowercase().contains(&typed)).map(|f| (*f, *f)).collect();
        widgets.set_combo_options(ui, a.node, &found).unwrap();
    }
}
```

Helpers: `combo::value`, `combo::text` (what is typed now), `combo::set_value`, `combo::matches(option, query, prefix)`. Parts: `combo-input`, `combo-arrow`; the list is a popup with the class `combo-popup`.

## date-picker and time-picker

A date field with a popup calendar, and a time of day in fields. Values are ISO 8601 text: `2026-11-26`, `07:30` or `07:30:15` (24 hours).

```html
<box style="flex-direction: column; gap: 8; padding: 8">
  <date-picker id="due" value="2026-11-26" min="2026-01-01" max="2026-12-31" week-start="1" week-numbers on-change="due" style="width: 150"/>
  <time-picker id="start" value="14:05:30" seconds on-change="start"/>
  <time-picker id="alarm" value="07:30" hour12 on-change="alarm"/>
</box>
```

| date-picker attribute | default | meaning |
|---|---|---|
| `value` | empty | the date, `YYYY-MM-DD` |
| `min`, `max` | empty | the first and last date that can be chosen |
| `week-start` | 1 | the first day of a week: 1 Monday ... 7 (or 0) Sunday |
| `week-numbers` | false | ISO week numbers in the calendar |
| `today` | empty | the day marked as today. Empty: the system date (UTC) |
| `placeholder` | `YYYY-MM-DD` | shown while the field is empty |

Type a date (Enter or leaving the field keeps it; text that is not a date in range goes back; empty text clears it), or click the calendar button (or press Down in the field). In the calendar: arrows move a day or a week, Page Up / Page Down a month (with Shift a year), Home / End to the start or end of the week, Enter or Space choose, Escape closes. `widgets.calendar_cursor()` is the day the keys are on.

| time-picker attribute | default | meaning |
|---|---|---|
| `value` | empty | the time, `HH:MM`, or `HH:MM:SS` with `seconds` |
| `seconds` | false | a seconds field |
| `hour12` | false | a 12-hour clock with an AM/PM field (the value stays 24 hours) |

Click a field or Tab to it. Up/Down change it (going round), digits type it (two digits, or one that cannot start two, go on to the next field), Left/Right go to the field before or after, A and P choose on the AM/PM field.

Helpers: `date_picker::value(ui, node) -> Option<Date>`, `date_picker::set_value`, `time_picker::value(ui, node) -> Option<Time>`, `time_picker::set_value`. The calendar math is in `rf_widgets::date`, in plain Rust:

```rust
// from: crates/renderfi/examples/guide_overlays.rs#date-math
/// Calendar math without crates: the Gregorian calendar, ISO 8601 text.
pub fn date_math() {
    let d = Date::parse("2024-02-28").unwrap();
    assert_eq!(d.add_days(1).to_string(), "2024-02-29"); // a leap year
    assert_eq!(d.add_months(1).to_string(), "2024-03-28");
    assert_eq!(Date::new(2024, 1, 31).unwrap().add_months(1).to_string(), "2024-02-29"); // the last day of a shorter month
    assert_eq!(d.weekday(), Weekday::Wed);
    assert_eq!(Date::new(2021, 1, 3).unwrap().iso_week(), (2020, 53)); // ISO week numbers
    let grid = d.month_grid(Weekday::Mon); // the 42 days a calendar shows
    assert_eq!(grid[0].to_string(), "2024-01-29");
    assert_eq!(Time::parse("07:30").unwrap().hour12(), (7, false));
}
```

Month and day names, Today, OK and Cancel come from the language keys `rf.month.1` ... `rf.month.12`, `rf.weekday.short.1` (Monday) ... `rf.weekday.short.7`, `rf.week.short`, `rf.today`, `rf.am`, `rf.pm`, `rf.ok`, `rf.cancel`, `rf.close`. The widgets show English without a table; `rf_widgets::LANG_EN` and `rf_widgets::LANG_DE` are the English and German tables. Add their lines to your own table: `ui.set_language_text("de", &format!("{}\n{my_table}", rf_widgets::LANG_DE))`.

Parts: `date-input`, `date-button`; the calendar is a popup with the class `calendar-popup`: `.calendar-header` with two `calendar-nav` buttons and a `.calendar-title`, a `.calendar-grid` of `.calendar-weekday`, `.calendar-week` and `calendar-day` cells (classes `outside`, `today`, `selected`, `cursor`, and `:disabled` outside `min` and `max`), and a `calendar-today` button. The time-picker's fields are `time-segment`s (classes `hour`, `minute`, `second`, `ampm`) with `time-separator`s.

## menu-bar, menu, menu-item, context-menu

A click on a menu opens its items in a popup. While one is open, moving over another menu of the bar opens that one. Keys: Up/Down, Home/End, Enter, Left/Right (the next menu), Escape.
Choosing an item closes the menu and sends the item's `on-click` action (event `"click"`, node: the item). A click and a shortcut take the same path.

```html
<box style="flex-direction: column">
  <menu-bar>
    <menu title="File" title-key="menu.file">
      <menu-item on-click="file.new" shortcut="Ctrl+N">New</menu-item>
      <menu-item on-click="file.save" shortcut="Ctrl+S">Save</menu-item>
      <menu-separator/>
      <menu-item on-click="file.quit" shortcut="Ctrl+Q">Quit</menu-item>
    </menu>
    <menu title="View">
      <menu-item id="grid" on-click="view.grid" checked>Show grid</menu-item>
      <menu-item on-click="view.reset" disabled>Reset view</menu-item>
    </menu>
  </menu-bar>
  <context-menu id="canvas-menu">
    <menu-item on-click="edit.copy" shortcut="Ctrl+C">Copy</menu-item>
    <menu-item on-click="edit.paste" shortcut="Ctrl+V">Paste</menu-item>
  </context-menu>
</box>
```

| node | attributes |
|---|---|
| `menu` | `title`, `title-key` |
| `menu-item` | `on-click`, `shortcut`, `checked`, `disabled`, `text`, `text-key` (or the content) |
| `menu-separator` | none |
| `context-menu` | holds `menu-item`s. Hidden until the app opens it |

**Shortcuts.** `shortcut="Shift+Ctrl+Z"` shows that text in the menu and triggers the item when the key is pressed, whether its menu is open or not.
Modifiers are `Ctrl`, `Shift`, `Alt`, `Cmd` (also `Super`, `Meta`). Keys are one character or `Enter`, `Tab`, `Space`, `Backspace`, `Delete`, `Escape`, `Left`, `Right`, `Up`, `Down`, `Home`, `End`, `PageUp`, `PageDown`, `F1` to `F24`.
Shortcuts work while no text is typed and no popup is open. Disabled items are skipped. `rf_widgets::widgets::shortcut::parse(text)` shows how a text is read.

**Context menus.** Put `on-press` on the area. When the action has `button == 1` (right click), call `widgets.open_context_menu(&mut ui, menu, a.x, a.y)`. See [the cookbook](cookbook.md#a-context-menu).

## time-ruler

The header of a timeline with time codes. Press or drag to scrub. Keys: Left/Right one frame, Home/End the ends.

```html
<time-ruler id="ruler" start="1" end="250" fps="24" value="48" format="timecode" on-change="frame" style="width: 400"/>
```

| attribute | default | meaning |
|---|---|---|
| `start`, `end` | 1, 250 | the frames at the left and right edge; change them to zoom and pan (they need not be whole frames) |
| `min`, `max` | no limits | the first and last frame of the timeline: no ticks outside, and scrubbing stops there |
| `value` | 1 | the current frame (shown in a badge) |
| `fps` | 24 | frames per second, for time codes |
| `format` | frames | `frames`, `timecode` (`MM:SS:FF`) or `short` (`05f`, `01:00f`: seconds and frames) |

Labels are spaced by the ruler's width. A press or drag sets `value` to the whole frame under the pointer and sends `on-change`.

The ticks sit in one box that covers the view and half a view on each side. Zoom and pan move and size only that box; the ticks are made again when the view leaves it or the zoom needs another step. `rf_widgets::ruler::steps(&ui, ruler)` gives the frames between two labels, for a grid that lines up with the ruler. After you set `start`, `end` or `value` from code, `widgets.sync(&mut ui, ruler)` shows it at once (else the next `widgets.frame` does).

```rust
// from: crates/renderfi/examples/guide_widgets.rs#ruler
const TIMELINE: &str = r##"
<box class="app">
  <time-ruler id="ruler" start="1" end="250" fps="24" value="48" format="timecode" on-change="frame"/>
</box>"##;

/// The playhead moved by code (the ruler sends "frame" actions when the user scrubs it).
pub fn set_frame(ui: &mut Ui, frame: f64) {
    let ruler = ui.find("ruler").unwrap();
    ui.set(ruler, "value", frame).unwrap();
}
```

## timeline

A whole timeline editor in the style of After Effects and Final Cut Pro, from the crate `rf-timeline`: layers with keyframes, a graph editor with bezier handles, audio clips with waveforms and video clips with film strips. It is built on rf-widgets (`select`, `number-field`, `checkbox`, `slider`, `time-ruler`, context menus) and on `canvas` and `image` nodes.

```html
<timeline id="timeline" style="width: 900; height: 300"/>
```

The node is empty in markup. `TimelineView::new` fills it and shows a `Timeline` (the data: tracks, properties, keyframes; it has no UI types):

```text
rf_widgets::register(&mut ui)?;
rf_timeline::register(&mut ui)?;                              // the node types and icons
ui.set_stylesheet("timeline", rf_timeline::STYLE)?;           // after the widgets' style
let mut model = rf_timeline::demo::timeline();                // or your own Timeline
let node = ui.find("timeline").unwrap();
let mut timeline = TimelineView::new(&mut ui, &widgets, node, &model)?;
// events: instead of widgets.input
for action in timeline.input(&mut ui, &mut widgets, &mut model, event) { /* the app's own actions */ }
for e in timeline.take_events() { /* Event::Playhead(frame), KeysChanged, SelectionChanged, ... */ }
// once per frame, after ui.update and widgets.frame
timeline.frame(&mut ui, &model);                              // waveforms, film strips, curves
```

- The view changes the model itself and tells the app with events. After the app changed the model, call `timeline.sync`; for a new playhead frame only (playback) the much cheaper `timeline.set_playhead`.
- `Property::evaluate(frame)` gives the values of an animated property; `TimeAxis` is the zoom and pan math without UI types.
- Mouse and keys: drag in the ruler to scrub; click keys (Shift or Ctrl adds), drag a box around them, drag them (they snap to frames, the playhead and markers); right-click a key for its interpolation; F9 easy ease; Delete; Ctrl+wheel zooms at the pointer, the wheel pans; J and K jump to the previous and next key.

| type | what |
|---|---|
| `timeline` | the editor; `TimelineView::new` fills it |
| `tl-key` | a keyframe in a lane (an `svg`; its icon shows the interpolation); `checked` when selected |
| `tl-graph-key` | a keyframe on a curve of the graph editor; `checked` when selected |
| `tl-graph-handle` | the end of a bezier handle in the graph editor |

Everything else is boxes with `tl-` classes (`tl-row`, `tl-lane`, `tl-bar`, `tl-clip`, `tl-wave`, `tl-playhead`, ...); see `crates/rf-timeline/src/timeline.css`. Theme variables (all with fallbacks to the widget ones): `--tl-row`, `--tl-line`, `--tl-header`, `--tl-accent`, `--tl-key`, `--tl-value`, `--tl-lane`, `--tl-grid`, `--tl-curve-x` ... The colors of what is drawn in code (curves, grid) are the `color` of the nodes `tl-c-grid`, `tl-c-axis`, `tl-c-curve-0` to `tl-c-curve-5`.

## tree-view

An outliner like Blender's: a tree of items that is fast with 100 000 items. Only the rows on screen are nodes (a small pool that moves while you scroll), so a tree of 100 000 items has as many nodes as one of 100.

```html
<tree-view id="outliner" row-height="22" indent="16" filter=""
           on-change="tree.select" on-move="tree.move" on-rename="tree.rename"
           on-toggle="tree.toggle" on-context-menu="tree.menu" style="height: 220"/>
```

| attribute | default | meaning |
|---|---|---|
| `row-height` | 20 | height of every row |
| `indent` | 16 | indent per level |
| `filter` | empty | show only items whose label contains this text (any case), with their parents |
| `on-change` | | action when the selection or the active item changes (`change`) |
| `on-toggle` | | a toggle icon was switched (`toggle`) |
| `on-rename` | | an item was renamed (`rename`) |
| `on-move` | | items were dropped (`move`). The app applies the move |
| `on-context-menu` | | a right click (`context-menu`): open a menu at the action's `x`, `y` |

**The model.** The items live in a `TreeModel` that you own and give to the view with `widgets.set_tree_model(&mut ui, tree, model)`. Change it later through `widgets.tree_model_mut(tree)`: the view follows at the next `widgets.frame`. `tree_model(tree)` reads it, `tree_visible(tree)` lists the rows in order.

| `TreeModel` | what it does |
|---|---|
| `TreeModel::new()`, `with_toggles(vec![Toggle::visible(), Toggle::lock(), Toggle::new(name, on_icon, off_icon)])` | a model, with icons at the right of every row that switch a flag |
| `add(parent, label)`, `add_with_icon(parent, label, svg_name)` | add an item as the last child (`None`: a root). Returns its `ItemId` |
| `remove(id)` | remove an item and everything inside it |
| `item(id)`, `item_mut(id)` | read it, or change `label`, `icon`, `expanded`, `flags` and `data` (a number of yours, like an object id) |
| `roots()`, `children_of(parent)`, `parent(id)`, `depth(id)`, `preorder()`, `len()` | read the structure |
| `set_expanded(id, on)`, `set_expanded_all(id, on)` | open or close one item, or a whole subtree |
| `selected()`, `is_selected(id)`, `set_selected(id, on)`, `select_only(id)`, `clear_selection()`, `active()`, `set_active(id)` | the selection and the active item |
| `flag(id, toggle)`, `set_flag(id, toggle, on)` | the state of a toggle |
| `apply_move(&TreeMove)`, `can_move(&TreeMove)` | do a move asked by the view. False (and nothing changes) if the target is inside a moved item |

**What the user can do.**

- Click selects, Ctrl+click adds or removes, Shift+click selects a range.
- Click the twirl (arrow) to open or close. Shift+click does the whole subtree.
- Keys: Up/Down, Home/End, PageUp/PageDown (Shift extends the selection, Ctrl moves without selecting, Space then selects). Left closes or goes to the parent, Right opens or goes to the first child. Ctrl+A selects all. Typing letters finds the next item that starts with them.
- Double-click or F2 renames in place. Enter keeps the name, Escape throws it away.
- Drag items above, below or into another item. A line or a highlight shows where they go, a closed item opens when the pointer rests on it, and the view scrolls near its edges.
- The toggle icons switch a flag of the row.

**Events.** The view changes selection, open state, toggles and labels in its own model, and sends the action named by the attribute. `widgets.tree_event(tree)` tells the details while you handle the action:

| `TreeEvent` | meaning |
|---|---|
| `Select` | the selection or the active item changed: read them from the model |
| `Toggle { item, toggle, on }` | toggle `toggle` of `item` is now `on` |
| `Rename { item, old }` | `item` has its new label. `old` was the label before |
| `Move(TreeMove)` | items were dropped (`items`, `target`, `position`: `Before`, `After` or `Into`). **Nothing changed yet**: call `model.apply_move(&m)` |
| `ContextMenu { item }` | a right click, on an item (now selected) or on empty space |

Style it with CSS: `tree-body`, `tree-row` (classes `selected`, `active`, `open`, `leaf`, `odd`, `drop-into`), `tree-indent`, `tree-twirl`, `tree-icon`, `tree-label`, `tree-toggle` (class `off`), `tree-drop-line`, `tree-rename`. Rows have the role `treeitem` with `level`, `expanded` and `selected`. Register item icons with `ui.add_svg`.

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

## Your own widget types

A widget is a node type: new properties, plus new defaults for the base type's properties (size, look, cursor, role, **handlers**). Register it with `ctx.add_type(name, base, doc, defaults, props)`. After that markup can use it by name, CSS can still change every default, and its events come back as actions like those of any node. The engine reads type defaults everywhere, so you set a handler once and not on every node. From C the same is `rfRegisterType`.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#custom-widget
/// Your own widget type: a `box` with a `value` property and defaults for its size, look, cursor
/// and handler. Markup can use it by name, CSS can still change every default, and its events come
/// back as actions like those of any node. (From C: `rfRegisterType`.)
pub fn register_knob(ui: &mut Ui) -> Result<(), renderfi::Error> {
    let value = PropDesc { name: "value".into(), kind: Kind::Float, default: Value::Float(0.5), flags: flags::PAINT, doc: "0 to 1".into() };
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

- `ctx.derive_type(name, base, doc, defaults)` is the short form without new properties.
- Parts a widget needs (a thumb, a label) are child nodes: build them when your code first sees the widget (as `Widgets::frame` does for the built-in ones), keep them in sync with its properties, and give them types too.
- For widgets with a lot of content, keep few nodes: pool rows like the tree-view does, or draw with a `canvas`.

## Styling widgets

The widgets set only what they need to work. `STYLE` is the default look. Change it with CSS on the types and parts:

| widget | parts to style |
|---|---|
| select | `select`, `select.open`, `select-text`, `.select-arrow` |
| popups (select, menus, picker) | `popup`, `popup-item`, `popup-item.highlight`, `popup-text`, `popup-separator`, `.popup-check`, `.popup-shortcut` |
| menu | `menu-bar`, `menu`, `menu.open`, `menu-title` |
| checkbox | `checkbox`, `check-box`, `.check-mark`, `check-label` (`checkbox:checked check-box`) |
| toggle | `toggle`, `toggle-track`, `toggle-knob` (`toggle:checked toggle-knob { left: 12 }`) |
| slider | `slider`, `slider-track`, `slider-fill`, `slider-rail`, `slider-thumb` |
| number-field | `number-field`, `number-field.editing`, `number-label`, `number-value`, `number-arrow`, `number-editor` |
| color-picker | `color-picker`, `color-swatch`, `.color-popup`, `color-sv`, `color-hue`, `color-cursor`, `color-hex` |
| tooltip | `tooltip` |
| dialog | `dialog` (`.open`, `.closing`, `.modal`), `dialog-backdrop`, `dialog-header`, `dialog-title`, `dialog-close`, `dialog-message`, `dialog-buttons`, `dialog-button` (`[default]`), `.dialog-input` |
| toasts | `toast-stack`, `toast` (`.info`, `.success`, `.warning`, `.error`, `.closing`), `.toast-icon`, `toast-text`, `toast-action`, `toast-close` |
| combo-box | `combo-box`, `combo-box.open`, `combo-input`, `combo-arrow`, `.combo-popup` |
| date-picker | `date-picker`, `date-input`, `date-button`, `.calendar-popup`, `calendar-nav`, `calendar-day`, `calendar-today` (see above) |
| time-picker | `time-picker`, `time-segment` (`.hour`, `.minute`, `.second`, `.ampm`), `time-separator` |
| time-ruler | `time-ruler`, `ruler-ticks`, `ruler-tick` (`.major`), `ruler-label`, `ruler-badge` |

Theme variables the default look reads (all have fallbacks): `--accent`, `--accent-fg`, `--field`, `--line`, `--fg`, `--muted`, `--button`, `--button-hover`, `--header`, `--panel`, `--popup`, `--tooltip`, `--tooltip-fg`, `--slider-track`, `--slider-thumb`, `--backdrop` (behind modal dialogs), `--ok`, `--warn`, `--danger` (toasts).
When you make a slider thumb wider, set the same width as `right` of `slider-rail`.

Popups are absolutely placed nodes at the end of the root, so they paint on top. An open popup has the keyboard focus and gives it back when it closes. A press outside, or Escape, closes it.

## Docking

Docking is splits, tab groups and panels you can drag around, like Blender or VS Code.

```html
<dock id="dock" style="flex-grow: 1">
  <dock-split axis="row">
    <dock-area size="220">
      <dock-panel id="files" title="Files" title-key="panel.files"><text>main.rs</text></dock-panel>
      <dock-panel id="search" title="Search"><text>No results</text></dock-panel>
    </dock-area>
    <dock-split axis="column">
      <dock-area><dock-panel id="editor" title="Editor"><text>fn main() {}</text></dock-panel></dock-area>
      <dock-area size="120"><dock-panel id="log" title="Log" hide-tab><text>Build finished</text></dock-panel></dock-area>
    </dock-split>
  </dock-split>
</dock>
```

| node | attributes |
|---|---|
| `dock` | the root. It holds one `dock-split` or `dock-area`, or only `dock-panel`s (they become the tabs of one area) |
| `dock-split` | `axis` (`row`: side by side, `column`: stacked), `size` |
| `dock-area` | a tab group. `active` (index of the shown panel), `size` |
| `dock-panel` | your content. `title`, `title-key`, `hide-tab` (no tab strip while it is alone) |

- `size="220"` is a fixed size in pixels along the parent split. Without it the item shares the free space. (`size` becomes `flex-basis` and `flex-grow: 0`.)
- Give every panel an `id`. Saved layouts name panels by `id`, then `title-key`, then `title`.
- `Dock::attach(&mut ui, dock_node)` adds the tab strips (`dock-tabs` with one `dock-tab` per panel and a `dock-max` button) and the bars between children (`dock-handle`).
- Route every action to `dock.handle(&mut ui, &action)` first. It returns true for its own actions (`dock:tab`, `dock:resize`, `dock:max`). Dragging a tab onto the edge of an area splits it, onto the middle adds a tab.
- A panel node is moved, never rebuilt. Everything inside keeps its state.
- Style with CSS: `dock-tabs`, `dock-tab`, `dock-tab.active`, `dock-handle`, `dock-max`, `dock-area.maximized`, `.dock-ghost` (follows the pointer while dragging), `.dock-drop` (shows where the tab lands), `.dock-enter` (put a `transition` on `flex-grow` and `flex-basis` here to animate new areas; give `dock` the class `dock-animate` and call `dock.frame(&mut ui)`).

| `Dock` function | what it does |
|---|---|
| `Dock::attach(&mut ui, root)` | take over a `dock` node |
| `handle(&mut ui, &Action) -> bool` | the dock's actions |
| `frame(&mut ui) -> bool` | after each update, for the `dock-animate` class |
| `areas(&ui)`, `panels(&ui, area)`, `active_panel(&ui, area)` | read the tree |
| `area_of(&ui, node)`, `tab_of(&ui, panel)`, `find_panel(&ui, key)`, `panel_key(&ui, panel)` | look things up |
| `activate(&mut ui, panel)` | show a panel's tab |
| `move_panel(&mut ui, panel, target_area, Zone)` | `Zone::Left`, `Right`, `Top`, `Bottom` (a new area at that side) or `Center` (a new tab). The panel may be a new `dock-panel` |
| `remove_panel(&mut ui, panel)` | remove it. An empty area goes away |
| `toggle_maximize(&mut ui, area)`, `toggle_maximize_hovered(&mut ui)` | fill the dock with one area, and back |
| `maximized()` | the maximized area |
| `save(&ui) -> String`, `restore(&mut ui, &str)` | the layout as text |
| `min_size` | the smallest size a handle drag leaves to a neighbour (default 40) |

A saved layout is one line: `row(150:[files,search] col([editor] 90:[log]))`.
`row(...)` and `col(...)` are splits, `[a,b]` is an area with panels `a` and `b`, `@1` after it shows the second tab, `150:` is a fixed size, `*2:` a share of the free space.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#dock-api
/// The dock model is the node tree. These calls read and change it.
pub fn dock_api(ui: &mut Ui, dock: &mut Dock) {
    // read
    let areas = dock.areas(ui); // every tab group, in tree order
    let first = areas[0];
    let panels = dock.panels(ui, first).to_vec(); // the panels of one area, in tab order
    assert_eq!(dock.panel_key(ui, panels[0]), "files"); // `id`, else `title-key`, else `title`
    let editor = dock.find_panel(ui, "editor").expect("a panel with id editor");
    assert_eq!(dock.active_panel(ui, first), Some(panels[0]));

    // change: the panel nodes are moved, never rebuilt, so what is inside keeps its state
    dock.activate(ui, panels[1]).unwrap(); // show a tab
    let target = dock.area_of(ui, editor).unwrap();
    dock.move_panel(ui, panels[1], target, Zone::Right).unwrap(); // a new area right of the editor
    dock.toggle_maximize(ui, target).unwrap(); // fill the dock with one area (again: back)
    dock.toggle_maximize(ui, target).unwrap();

    // save and restore a layout as one line of text
    let saved = dock.save(ui);
    dock.restore(ui, &saved).unwrap();
    assert_eq!(dock.save(ui), saved);
}
```

A complete dock app with styles is in [the cookbook](cookbook.md#dockable-panels).
