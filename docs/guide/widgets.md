# Widgets

`rf-widgets` has the form and editor widgets and docking. It is built only on the public `renderfi` API: a widget is a node type plus code that reacts to actions.
You can write widgets like these in your own crate.

## Wiring

One call puts the widgets into a UI: `Widgets::install`. It adds the node types and the default look, and returns the `Widgets` that runs them.

```rust
// from: crates/renderfi/examples/guide_widgets.rs#widgets-wiring
/// What an app does with widgets. `events` are the `Input`s of one frame.
pub fn wiring(events: Vec<Input>) -> Vec<String> {
    let mut ui = Ui::new();
    // one call: the widget types, the default look and the widgets' behaviour
    let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap();
    let root = ui.load_markup(r#"<box><slider id="volume" max="100" step="1" value="50" on-change="volume" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0); // the widgets need a layout before the first input
    widgets.frame(&mut ui);

    let mut app_actions = Vec::new();
    for event in events {
        // Widgets::input is Ui::input plus the widgets' behavior. It returns the actions for the app:
        // value changes and chosen menu items, but not the widgets' own internal actions.
        for action in widgets.input(&mut ui, event) {
            if &*action.name == "volume" {
                app_actions.push(format!("volume = {}", slider::value(&ui, action.node)));
            }
        }
    }
    ui.update(400.0, 100.0);
    widgets.frame(&mut ui); // after every update: new widgets, popups, tooltips. true = draw again
    app_actions
}
```

- `Widgets::install(&mut ui, &WidgetsInfo::default())` adds the node types of every widget group (the form widgets, the dock, the data grid, the code editor) and the default look. `WidgetsInfo` has one switch per group and one for the look (`style`). Call it before you load markup that uses the widgets. Load your own stylesheets after it, so that they can change the look.
- The node types must be there before the markup. The `Widgets` object may come before or after it (`Widgets::new`). Widgets that are in the tree get their parts at once. Widgets that come later get them at the next update.
- Code that only draws (a test, a renderer) needs no `Widgets`: `rf_widgets::install(&mut ui, &info)` adds the types and the look. `Widgets::new(&mut ui)` makes the `Widgets` for a UI that has them.
- Give the input to `widgets.input(&mut ui, event)`. It returns the actions for your app: value changes, chosen menu items, and every action that is not a widget's own (those start with `widget:`).
- A call to `ui.input(event)` does not break the widgets. The widgets' own actions are kept, and the widgets take them at the next `widgets.handle` or `widgets.frame`. But `widgets.input` is the direct way: it also takes the keys that a widget needs first (Escape in a field, menu shortcuts).
- Call `widgets.frame(&mut ui)` after each `ui.update`. It builds parts, follows property changes, places popups and tooltips, and returns true when another frame is needed. Parts that follow the layout (a tab indicator, tab scroll arrows, toolbar items that move into the overflow menu, a segmented control's thumb) are placed in the same call: when they move, `frame` lays the UI out again at the size of the last update. So the next frame never shows them where the size before put them.
- Widgets take part in the core's focus: a click or Tab focuses them, and keys reach them.
- A widget never draws outside its own border box, in any skin, also in a box that is too narrow or too short, with a large font and right to left. The label of a checkbox, toggle, radio, accordion header or menu title that does not fit shows one line, which ends in an ellipsis; a button or a select cuts its text at its border box above and below (`overflow-y: clip`), so the text stays centered beside an icon also when the page gives the control a large padding (a button of a page of the HTML preset does not cut, as in a browser: `--rf-button-overflow-y: visible`); a time-picker cuts what is higher than it is; a slider is never narrower than its thumb (min-width: 24, the widest thumb of the skins); a segmented control clips its segments and scrolls when they do not fit. Only ink that CSS lets go out (`box-shadow`, `outline`, a focus ring) goes past the border. The test `crates/rf-widgets/tests/contained.rs` checks this for every widget.

### The widgets inside the UI

`widgets.attach(&mut ui)` moves the widgets into the UI. Then the app calls only `ui.input` and `ui.update`:

```rust
// from: crates/renderfi/examples/guide_widgets.rs#widgets-attached
/// The same app with the widgets inside the UI: `Ui::input` and `Ui::update` are all it calls.
pub fn wiring_attached(events: Vec<Input>) -> Vec<String> {
    let mut ui = Ui::new();
    Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap().attach(&mut ui);
    let root = ui.load_markup(r#"<box><slider id="volume" max="100" step="1" value="50" on-change="volume" style="width: 200"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0);

    let mut app_actions = Vec::new();
    for event in events {
        for action in ui.input(event) {
            if &*action.name == "volume" {
                app_actions.push(format!("volume = {}", slider::value(&ui, action.node)));
            }
        }
    }
    ui.update(400.0, 100.0);
    // a call that needs the widgets themselves
    let popup_open = Widgets::with(&mut ui, |widgets, _ui| widgets.popup_open());
    assert_eq!(popup_open, Some(false));
    app_actions
}
```

- `ui.input` runs the widgets and returns the actions for the app, as `widgets.input` does.
- `ui.update` ends with the widgets' frame work. When the widgets need one more frame, the UI asks for a redraw. Actions that time made (a search field's late change) come from `ui.take_actions()`.
- `Widgets::with(&mut ui, |widgets, ui| ...)` reaches the widgets for the calls in the table below. `Widgets::detach(&mut ui)` takes them out again.
- The widgets are a hook of the UI (`renderfi::UiHook`). A UI has a short list of hooks. The developer tools of rf-app are another hook, in front: they see the input first.

| `Widgets` function | what it does |
|---|---|
| `Widgets::install(&mut ui, &info)` | add the node types and the default look, and make the `Widgets` |
| `attach(self, &mut ui)`, `Widgets::with(&mut ui, f)`, `Widgets::detach(&mut ui)` | [the widgets inside the UI](#the-widgets-inside-the-ui) |
| `input(&mut ui, Input) -> Vec<Action>` | `Ui::input` plus widget behavior |
| `handle(&mut ui, &Action) -> bool` | for one action from `Ui::input`: true if it was a widget action (use it when you call `Ui::input` yourself) |
| `frame(&mut ui) -> bool` | per frame, after the update |
| `wake_at() -> Option<f64>` | when the next frame must run without input (a tooltip or a search-field's change is waiting), in `Ui::now()` seconds |
| `take_actions() -> Vec<Action>` | actions that came from time passing, after `frame` (a search-field's debounced change) |
| `popup_open()`, `popup_node()` | is a list, menu or picker open |
| `close_popup(&mut ui)` | close it |
| `open_context_menu(&mut ui, menu, x, y)` | open a `context-menu` at a point |
| `set_edit_menu(on)` | the [edit menu](#the-edit-menu) of text fields and code editors on a right click (on by default) |
| `tooltip_node()` | the tooltip node, if shown |
| `sync(&mut ui, node)` | show one widget's properties in its parts now (after `ui.set`), which saves a second layout |
| `wants_key(&ui, &key, mods) -> bool` | the focused widget takes this key itself: do not use it as a shortcut |
| `register_composite(...)` | add a widget type of your own: see "Composite widgets" |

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
| `group` | in a [toolbar](#toolbar): buttons with the same group are exclusive |

The tooltip is a `tooltip` node in the top layer, near its widget in the tree (see the end of [Styling each widget](#styling-each-widget)). It sits under the pointer, or above when there is no room. A press hides it. Use `widgets.wake_at()` in your loop so it shows without more input.
In an HTML page (the HTML preset), the `title` attribute of any element is its tooltip too.

## select

A drop-down list. A click opens the list under it (above if there is no room). Keys: Up/Down choose, Enter or Space open. In the list: Up/Down, Home/End, Enter, Escape.

Without a width, a select is as wide as its widest option, whichever option is chosen, as in browsers: its `select-text` part has the texts of all options in `size-text`, and is measured with them. So a select in a grid or flex row with `fr` columns gets the room of its longest option.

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
| `required`, `validate` | form validation: an option must be chosen; app validators by name ([App kit](app-kit.md#form-validation)) |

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

With the keyboard it works like a number input in a browser: Tab or Shift+Tab into the field starts typing, with the whole number selected, so a new number takes its place at once; the next Tab keeps it and goes on. The field and its text field are one Tab stop. After Enter or Escape the field itself has the focus: a digit, a sign or a decimal separator starts a new number (letters stay free for the app's shortcuts, and `Widgets::wants_key` tells which keys the field takes).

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
| `validate` | empty | form validation: app validators by name ([App kit](app-kit.md#form-validation)) |
| `readonly` | false | like a readonly input: the number shows and its text can be selected and copied, but there is no dragging, typing, arrows or keys. The field has the class `readonly` |

The number is written the active language's way: `1,25 m` when the language table has `locale.decimal = ,` (see [App kit](app-kit.md#numbers-and-dates)). Typed numbers can use a point or a comma.

The arrows have a room of their own at the two ends, so the label and the number never lie under them. They show on hover and hide while typing. The field has the class `editing` while typing. Helpers: `number::value`, `number::set_value`, `number::format_number(v, precision, unit)` (English), `number::format_number_in(&ui.locale(), v, precision, unit)`.

## checkbox and toggle

`checked` is the core property, so `:checked` works in CSS. A click, or Space or Enter on a focused one, flips it.

```html
<box style="flex-direction: column; gap: 6">
  <checkbox id="bevel" checked on-change="bevel" text-key="mod.bevel">Bevel</checkbox>
  <toggle id="snap" on-change="snap">Snap to grid</toggle>
</box>
```

Attributes: `text`, `text-key` (or the content), `on-change`, `checked`, `disabled`, and for forms `required` (it must be checked, like "I agree") and `validate`. Helpers: `check::checked(ui, node) -> bool`, `check::set_checked(ui, node, on)`.
Menu items with `checked` use the same helpers.

## color-picker

A swatch. A click opens a popup with a saturation/value square, a hue strip and a text field. The field takes hex (`#rgb` or `#rrggbb`), `rgb()`, `hsl()`, `hwb()`, `oklch()`, a color name, and `hsb(h s% b%)`.

```html
<color-picker id="base-color" value="#b87333" on-change="material.color" style="width: 60"/>
```

With no width, the picker is as wide as its swatch: `color-swatch` has `min-width: 24`, so the picker does not shrink to a thin line in a row or a toolbar. A `width` makes it wider.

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

- A dialog in markup is hidden until it opens. It stays where it is in the tree, so the rules and variables of its part of the page style it, and it shows in the top layer, above everything: a modal one in a `backdrop` that takes its place (style it with `dialog::backdrop`), which it leaves again when it closes.
- Enter or Space on a focused `dialog-button` picks it. Keys no widget inside takes go to the dialog.
- Dialogs stack: a dialog opened from a dialog is on top, Escape closes only the top one, and the focus goes back to the first one.
- Popups opened inside a modal dialog (a select's list, a calendar) go inside it, so they still work, and lie over it (the newer one in the top layer is on top).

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

`dialog::result(&action)` reads the payload. `rf_widgets::dialog::CLOSE_TIME` is the length of the closing animation. Parts: `dialog-header` (drag it), `dialog-title`, `dialog-close`, `dialog-message` (the message of dialogs made by code), `dialog-buttons`; the `backdrop` around a modal dialog is `dialog::backdrop`. A child with the class `dialog-icon` (an `svg` or an image: the app icon of an alert) goes below the title bar, at the start: the icon stands in a column of its own, the message and the fields beside it, the buttons below both (an open dialog with an icon is a grid). In the Liquid Glass skin a modal dialog with a `dialog-message` and `dialog-buttons` is an alert: it has no title bar and the icon is on top, above the title. Every other dialog keeps its title bar, and a drag of the title bar moves a dialog that is not modal. A `dialog-button` with the class `destructive` is red in the Liquid Glass skin.

## drawer

A panel that slides in from an edge (also called a sheet): navigation, filters, details. It works like a [dialog](#dialog) without a title bar or buttons, and uses the same machinery (opening and closing, the backdrop, the focus scope, the top layer).

```html
<drawer id="nav" side="left" modal title="Navigation" on-open="nav" on-close="nav" style="width: 260">
  <button><text>Home</text></button>
</drawer>
```

| attribute | default | meaning |
|---|---|---|
| `open` | false | it shows. Set it to open the drawer; it is cleared when the drawer closes |
| `side` | `left` | the edge it comes from: `left`, `right`, `top` or `bottom` |
| `modal` | false | a backdrop in the top layer covers the window, the rest is inert, Tab stays inside, the focus goes back when it closes, a press on the backdrop closes it |
| `mode` | `overlay` | not modal: `overlay` lies over its parent's content at the parent's edge (put it in the root for the window's edge); `push` takes room in its parent's flex row or column, so the content next to it gets narrower |
| `swipe` | true | a drag towards its edge closes it (not for `push`) |
| `handle` | false | show a grip (`drawer-handle`), as on a bottom sheet |
| `title`, `title-key` | | its accessible name |
| `on-open` | | action sent with the event `"open"` when it opens |
| `on-close` | | action sent with the event `"close"` when it closes; its `payload` says why: `"escape"`, `"backdrop"`, `"swipe"` or `"app"` (the app cleared `open`) |

- Escape closes it while the focus is inside. A modal drawer gives the focus to its first control when it opens; with none, keys go to the drawer itself, so Escape still closes it.
- A swipe: the drawer follows the pointer (or a finger) towards its edge only. It closes when it moved more than half its size, or when the last move was a fling faster than `--rf-drawer-fling-speed` (500 px/s by default); else it springs back. The swipe is a pan recognizer of the core (`on-pan` with `gesture-axis` along its side), so a list inside a left drawer still scrolls up and down; the drawer moves by [motion values](markup.md#motion-values), with no style or layout work per move.
- Size it with CSS: `width` (left and right) or `height` (top and bottom), `max-width`, `@media` and `@container` rules. The widget sets its `position` and edges while it is open; keep a gap with a margin.
- The default look slides it with CSS animations: `drawer.open` slides in, `drawer.closing` slides out (from where a swipe left it).
- A `push` drawer keeps its size while it slides, so the text in it does not wrap again and its content is not laid out again in any frame. Its margin at the edge of the parent it lies at goes from minus its size to 0: it comes in from beyond that edge, and the content next to it moves aside. The widget gives it the class `edge-left`, `edge-right`, `edge-top` or `edge-bottom` (the edge it lies at, from the layout: in a right-to-left row the first child lies at the right) and sets `--rf-drawer-push` to minus its size. Give its parent `overflow: hidden`, else the drawer shows beyond the parent's edge while it slides.
- `--rf-drawer-time` is the length of the slide and `--rf-drawer-close-time` the time the widget waits before it hides the drawer; with reduced motion both are 0. While a swipe runs, the drawer has the class `dragging`.
- Roles: `dialog` when modal, `complementary` when not.
- Parts: `drawer-handle`; the `backdrop` of a modal drawer has the class `drawer-backdrop` and is `drawer::backdrop` (also `drawer::part(backdrop)`).

| `Widgets` function | what it does |
|---|---|
| `set_drawer_open(&mut ui, node, open)` | open or close it now (the focus moves at once, `on-open` or `on-close` with `"app"` is sent) |
| `open_drawers() -> Vec<NodeId>` | the open drawers, oldest first |

`drawer::is_open(&ui, node)` and `drawer::side(&ui, node)` read its state; `drawer::CLOSE_TIME` and `drawer::FLING_SPEED` are the defaults. From C: `rfSetDrawerOpen(context, node, open)`.

## sortable

A list or grid whose items the user reorders by drag and drop or with the keys, and moves to the other sortables of its group (the columns of a kanban board). It is made of the building blocks of the core only: [drag and drop inside the app](markup.md#drag-and-drop-inside-the-app) and [motion values](markup.md#motion-values). The showcase demo `widgets/kanban` is a board.

```html
<box style="flex-direction: row; gap: 12">
  <sortable id="todo" group="cards" on-reorder="board.move" style="width: 180; flex-direction: column; gap: 6">
    <box style="height: 32; background-color: #383b42"><text>Write the docs</text></box>
    <box style="height: 32; background-color: #383b42"><text>Fix the bug</text></box>
  </sortable>
  <sortable id="done" group="cards" on-reorder="board.move" style="width: 180; flex-direction: column; gap: 6"/>
</box>
```

| attribute | default | meaning |
|---|---|---|
| `group` | | sortables with the same group take each other's items. Empty: only its own |
| `axis` | `y` | how the items are laid out: `y` (a column), `x` (a row) or `grid` (rows of items, in reading order) |
| `on-reorder` | | the action sent after a move (event `reorder`): `target` is the moved item, the payload is `"from to"` (two indexes), or `"from to source-id"` when it came from another sortable (`source-id` is that sortable's `id`, or its node handle as a number) |

- Every child is an item: the sortable makes it a drag source of its group (`draggable`, `drag-data`, `on-drag`) and focusable, and itself the drop target (`on-drop`, `drop-accept`). The core draws the dragged item under the pointer, scrolls a list near its edge and cancels the drag with Escape. An item with an `on-drag` of its own keeps it and is not sorted.
- While an item moves, the other items glide aside with spring motion values (no style and no layout work), so the gap shows where it would go. Over another sortable, its old list closes the gap and the new one opens one.
- On the drop the sortable moves the node and sends `on-reorder`. An app that keeps a model moves its item the same way.
- **Keys.** On a focused item: Space or Enter lifts it (it matches `:dragging`), the arrows along the list move it one place, the other arrows move it to the sortable before or after this one in the group, Space or Enter drops it and Escape puts it back.
- Style the dragged item with `:dragging` (it keeps its place, as the item's slot) and the list under the drag with `:drop-target`.

## Toasts

Short messages that slide in at a corner of the window and go away by themselves. `widgets.toast(&mut ui, text, kind, seconds)` shows one. With 0 seconds it stays until it is closed. `toast_action` gives it a button.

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

`widgets.show_toast(&mut ui, &ToastSpec { .. })` takes more:

- `title`: a bold title. A time stamp ("now", "2m ago") shows at its right.
- `group`: the key of its pile.
- `sticky`: it stays until it is closed.
- `icon`: a registered svg, or a picture file such as the app's icon.
- `action_label` and `action`: an action button.
- `on_event`: the toast's own action.

```rust
// from: crates/renderfi/examples/guide_overlays.rs#toast-pile
/// New mail: one pile for all of it, at the top right, with a title and
/// a time stamp. A click on a toast of an open pile sends mail.toast
/// "click"; a toast that closes sends "close" and why.
pub fn new_mail(ui: &mut Ui, widgets: &mut Widgets, from: &str) -> Result<(), renderfi::Error> {
    widgets.set_toast_placement(ui, Some(ToastPlacement::TopRight))?;
    let text = format!("New message from {from}");
    let spec = ToastSpec { title: "Mail", text: &text, group: "mail", timeout: 8.0, on_event: "mail.toast", ..Default::default() };
    widgets.show_toast(ui, &spec)?;
    Ok(())
}
```

- **Kinds.** `ToastKind::Info`, `Success`, `Warning` and `Error` set the class (`info`, `success`, `warning`, `error`), the icon and the role. Info and success have the role `status`: when a screen reader is idle, it reads them. Warnings and errors have the role `alert`: a screen reader reads them at once.
- **Piles.** Toasts with the same group key lie in one `toast-group`. The key is `group`, else the `title`. In a closed pile the newest toast lies on top. The next two peek out below it as thin edges (`toast.behind`, `.behind-2`). A `toast-count` shows how many toasts the pile holds.
- **Open a pile.** A click (or Enter) opens a pile into a list, with the newest toast first. The list has a header with its title, `Show less` (`toast-less`) and `Clear all` (`toast-clear`). The close button of a closed pile clears the whole pile. From code: `expand_toast_group`, `clear_toasts(&mut ui, Some("mail"))` (None clears every toast) and `toast_group_of`.
- **Close a toast.** These close a toast: its close button, Escape on a focused toast, a swipe towards the edge and its action button. The toast slides out first (`toast.closing`, and `.swiped` after a swipe).
- **Swipe.** The swipe is a pan recognizer of the core: `on-pan` with `gesture-axis` along the way out. At the right the way out is to the right. At the top center it is up. The toast follows the finger, pen or mouse with motion values. If it moved more than 40 % of its size, it closes. A fling faster than `--rf-toast-fling-speed` (500 px/s) also closes it. A closed pile goes as one.
- **Events.** If a toast has `on_event`, a click on it (or Enter) sends that action with the event `click`. A click on a closed pile opens the pile and sends nothing. A toast that closes sends `close`. The payload says why: `close`, `escape`, `swipe`, `timeout`, `clear`, `action`, `limit` (too many toasts) or `app` (`dismiss_toast`).
- **Timers.** These pause the timers: the pointer over a toast, a drag, and an open pile. With `sticky` (or a timeout of 0) a toast stays until it is closed. The time comes from `Ui::now`. Tests use `ui.set_time`. Apps wake up at `widgets.wake_at()`, also once a minute for the time stamps.
- **Motion.** When a toast comes or goes, or a pile opens or closes, the toasts and piles move to their new places with a spring. The widget draws each one at its old place and springs it to the new one with a motion value (FLIP), so no frame jumps and no frame costs style or layout work. A toast that leaves stays where it was while it fades, and the others move into the gap. The cards behind a pile grow into the list and shrink back with a transition of `transform`, and the header fades. Clear all lets the cards go one after the other, the newest first (`toast::CLEAR_STAGGER`). A skin sets `--rf-toast-spring-stiffness` and `--rf-toast-spring-damping` (260 and 33), and `--rf-toast-move-time` and `--rf-toast-move-easing` for the cards behind a pile. `Harbor` and `Liquid Glass` use the timing of macOS. With `prefers-reduced-motion` every toast is at its place at once and a closing toast goes at once.
- **The header of an open pile.** Its title, `Show less` and `Clear all` are pills with the skin's surface or glass, so they are readable over any background. The header lies above the pile, clear of the close button of the newest toast.
- **Limits.** At most `toast::MAX_TOASTS` (5) toasts and piles show. A new one closes the oldest. A pile holds at most `toast::MAX_PILE` (20) toasts.
- **The toaster.** The toasts lie in a `toast-stack`. The first toast makes it at the root, or you put one in the markup: `<toast-stack placement="top-left"/>`.
- **Placement.** The `placement` of the toaster is `top-left`, `top-center`, `top-right`, `bottom-left`, `bottom-center` or `bottom-right`. Set it with `set_toast_placement` (C: `rfSetToastPlacement`). Without it, the CSS variable `--rf-toast-placement` gives the placement. So a skin and a media query pick the default. Most skins use the bottom right. `Harbor` uses the top right, below the title bar and the safe area. The newest toast is nearest to the edge, and toasts slide in from that edge.
- **Narrow windows.** Up to 480 px wide, the default is the bottom center, as wide as the window. In `Harbor` it is the top center, up to 600 px wide.
- **Parts.** `dismiss_toast(&mut ui, node)` closes one toast, and `toasts()` lists them. The parts of the toaster and the piles are `toast-stack`, `toast-group` (classes `stacked`, `deep`, `expanded`), `toast-count`, `toast-group-head`, `toast-group-title`, `toast-less` and `toast-clear`. The parts of a toast are `toast`, `.toast-icon` (`.app` for an icon of the app), `toast-body`, `toast-head`, `toast-title`, `toast-time`, `toast-text`, `toast-action` and `toast-close`.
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

Helpers: `date_picker::value(ui, node) -> Option<Date>`, `date_picker::set_value`, `time_picker::value(ui, node) -> Option<Time>`, `time_picker::set_value`. The calendar math is in `rf_widgets::date`, in plain Rust (it is `renderfi::locale::date`, the same code the `{when:date}` placeholders use, see [App kit](app-kit.md#numbers-and-dates)):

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

Today, OK and Cancel come from the language keys `rf.week.short`, `rf.today`, `rf.ok`, `rf.cancel` and `rf.close`. They follow the app's language by themselves: the widgets' tables sit under the app's tables ([The widgets' words](themes-and-languages.md#the-widgets-words)). Month and day names and AM/PM are the same keys that `{d:date}` placeholders use: `locale.months-standalone` (the calendar's title), `locale.days-min` (its columns), `locale.am` and `locale.pm` (see [Numbers and dates](app-kit.md#numbers-and-dates)). They come from CLDR for the language, and a line of the app's table changes both. Without a language the widgets show English.

Parts: `date-input`, `date-button`; the calendar is a popup with the classes `calendar-popup` and `ui-font` (the skin's font, not the page's; it is as wide as its days): `.calendar-header` with two `calendar-nav` buttons and a `.calendar-title`, a `.calendar-grid` of `.calendar-weekday`, `.calendar-week` and `calendar-day` cells (classes `outside`, `today`, `selected`, `cursor`, and `:disabled` outside `min` and `max`), and a `calendar-today` button. The time-picker's fields are `time-segment`s (classes `hour`, `minute`, `second`, `ampm`) with `time-separator`s.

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
| `menu-item` | `on-click`, `shortcut`, `checked`, `disabled`, `text`, `text-key` (or the content); `menu-item`s inside it make a submenu |
| `menu-separator` | none |
| `context-menu` | holds `menu-item`s. Hidden until the app opens it |

**Submenus.** A `menu-item` with `menu-item`s (and `menu-separator`s) inside it is a submenu. Give it a `text` or `text-key`, not text content. Its row shows an arrow. Hovering the row, a click, Enter, Space or the Right arrow opens the submenu in a popup next to the row. The Left arrow, or Escape, closes the innermost submenu; the arrows swap in a right-to-left page (Left opens, Right closes). Up and Down move in the innermost submenu. A press outside closes the whole menu. Submenus nest, and they look like the menu: the rows are `popup-item`s (class `submenu` and an `.popup-arrow` on a row that has one) in a `popup` with the classes `menu-popup` and `submenu-popup`. Choosing an item of a submenu sends its `on-click` and closes the menu. A checked item shows a check mark, so a group of checked items works as radio items.

```html
<menu title="View">
  <menu-item text="Layout">
    <menu-item on-click="layout.one" checked>One view</menu-item>
    <menu-item on-click="layout.two">Two views</menu-item>
  </menu-item>
</menu>
```

**Shortcuts.** `shortcut="Shift+Ctrl+Z"` shows that text in the menu and triggers the item when the key is pressed, whether its menu is open or not.
An item can have several, separated by commas: `shortcut="Shift+Ctrl+Z, Ctrl+Y"`. Any of them triggers it; the menu shows the first (`Ctrl+,` is the comma key).
Modifiers are `Ctrl`, `Shift`, `Alt`, `Cmd` (also `Super`, `Meta`). Keys are one character or `Enter`, `Tab`, `Space`, `Backspace`, `Delete`, `Escape`, `Left`, `Right`, `Up`, `Down`, `Home`, `End`, `PageUp`, `PageDown`, `F1` to `F24`.
Shortcuts work while no text is typed and no popup is open. Disabled items are skipped. `rf_widgets::widgets::shortcut::parse(text)` shows how a text is read.

**Context menus.** Put `on-press` on the area. When the action has `button == PointerButton::Secondary` (right click), call `widgets.open_context_menu(&mut ui, menu, a.x, a.y)`. See [the cookbook](cookbook.md#a-context-menu).

### The edit menu

A right click on a text field (`input`), a text area (`textarea`, rich or plain) or a `code-editor` opens the edit menu by itself: Undo, Redo, Cut, Copy, Paste and Select All. In a `readonly` field only Copy and Select All are on. A right click on plain text that can be selected (a label, a value, a message) opens a short menu: Copy (the selected text; off when nothing is selected) and Select All (all text of the UI, or of the `user-select: contain` box around the click). The field gets the focus; a click outside its selection moves the caret there first. Cut and Copy are off when nothing is selected (and always in a password). Each item shows the keys of the platform (`Ctrl+C`, or `Cmd+C` on macOS), and a chosen item does what those keys do (`Ui::edit_command`): the clipboard goes through the window, as for the keys (see [the app loop](app-loop.md#clipboard)).

It opens only when the app does not take the right click itself:

- an `on-press` on the field or around it that gets the right click (`PointerButton::Secondary`) is the app's menu, so the edit menu stays closed;
- a widget that opens its own menu (a property grid) wins;
- `widgets.set_edit_menu(false)` turns it off for an app with menus of its own.

A property grid's menu has Copy and Select All first when the click was on text (a read-only value, a text field), and then its own items (Copy value, Paste value, Reset to default).

The items have the language keys `rf.edit.undo`, `rf.edit.redo`, `rf.edit.cut`, `rf.edit.copy`, `rf.edit.paste` and `rf.edit.select-all`. The widgets' tables have them in every language of rf-intl, so the menu speaks the app's language ([The widgets' words](themes-and-languages.md#the-widgets-words)). The menu is a `context-menu` with the id `rf-edit-menu`, made at the first right click, so skins style it like every menu.

### Selecting text

Text selection is opt-in: plain text can be selected with the mouse and copied (Ctrl+C or Cmd+C, or the edit menu) where a stylesheet allows it with `user-select: text` (or `all`, `contain`) on the text or a node above it, for example `.log, .details { user-select: text }`. Without it nothing is selected. With the HTML preset, `:root` has `user-select: text`, so a ported page selects as in a browser. The mouse shows the text cursor over it. Widget chrome is left out, the way browsers leave out the text of buttons and controls: these types have `user-select: none` as a type default (`rf_widgets::tree::NO_TEXT_SELECT`):

- buttons: `button`, `dialog-button`, `toast-action`, `search-clear`, `password-toggle`, `crumb`, `crumb-more`, `carousel-arrow`, `carousel-dots`;
- controls with their labels: `select`, `checkbox`, `toggle`, `radio`, `segmented`, `slider`, `number-field` (unless `readonly`), `color-picker`, `time-picker`;
- menus and popups: `menu-bar`, `menu`, `menu-item`, `context-menu`, `popup`, `tooltip`;
- strips, bars and headers: `tab-strip`, `toolbar`, `accordion-header`, `prop-category`, the group rows of a property grid, `dialog-header` (the title bar), `dock-tabs`, `dock-handle` (the splitters), `time-ruler`;
- rows that a press selects: `tree-row`, `tree-columns`;
- the calendar: `calendar-day`, `calendar-nav`, `calendar-today`.

A stylesheet can turn it on for these too (`button { user-select: text }`), or off again inside a selectable part (`.toolbar-label { user-select: none }`). Widgets that paint in code (the data grid, the code editor, the node graph, the 3D views) keep their own behavior. A press that starts a drag never selects: a node with `on-drag` (a slider, a dock tab, the node graph, the timeline's keys) or `draggable`, and a `scroll-drag: mouse` container (a carousel). Text fields always have their own selection. The property grid shows a read-only number as a `readonly` number-field and a read-only text as a `readonly` input, so their values can be selected and copied; other read-only editors (a checkbox, a select, a color) are disabled.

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
| `filter` | empty | show only items whose label contains this text (any case), with their parents. The matching part of each label is a `tree-match` span |
| `guides` | `false` | draw indentation guides: one `tree-guide` line per level |
| `folders-first` | `false` | a click on a column puts folders before the other items, in both directions (below) |
| `loading-text` | `Loading…` | the text of the loading row of a lazy item |
| `on-change` | | action when the selection or the active item changes (`change`) |
| `on-expand` | | the user opened (`expand`) or closed (`collapse`) an item; the payload is the item id |
| `on-activate` | | Enter or a double-click on an item (`activate`); the payload is the item id. When it is set, a double-click does not rename |
| `on-load` | | a lazy item was opened and needs its children (`load`); the payload is the item id |
| `on-toggle` | | a toggle icon was switched (`toggle`) |
| `on-rename` | | an item was renamed (`rename`) |
| `on-move` | | items were dropped (`move`). The app applies the move |
| `on-context-menu` | | a right click (`context-menu`): open a menu at the action's `x`, `y` |
| `on-edit` | | the user changed a widget in a template row (`edit`); the payload is the item id |
| `on-sort` | | the user clicked a column with a `sort` key (`sort`); the payload is the key. The view has sorted the model already |

**The model.** The items live in a `TreeModel` that you own and give to the view with `widgets.set_tree_model(&mut ui, tree, model)`. Change it later through `widgets.tree_model_mut(tree)`: the view follows at the next `widgets.frame`. `tree_model(tree)` reads it, `tree_visible(tree)` lists the rows in order.

| `TreeModel` | what it does |
|---|---|
| `TreeModel::new()`, `with_toggles(vec![Toggle::visible(), Toggle::lock(), Toggle::new(name, on_icon, off_icon)])` | a model, with icons at the right of every row that switch a flag |
| `add(parent, label)`, `add_with_icon(parent, label, svg_name)`, `add_kind(parent, label, kind)`, `add_lazy(parent, label)` | add an item as the last child (`None`: a root). Returns its `ItemId` |
| `item_mut(id).kind` | the kind of an item (`"folder"`): its row is built from the template of that kind, and has the kind as a class |
| `item_mut(id).lazy`, `set_loaded(id)` | the children come later (below) |
| `remove(id)` | remove an item and everything inside it |
| `item(id)`, `item_mut(id)` | read it, or change `label`, `icon`, `expanded`, `flags` and `data` (a number of yours, like an object id) |
| `set_field(id, name, value)`, `item(id).field(name)` | named values of an item, for the bindings of a row template (below) |
| `set_sort(Some(TreeSort { key, descending, folders_first }))`, `set_sort(None)`, `sorting()` | sort the children of every item by `label` or a field, and keep them so (below). A click on a column header calls it |
| `sort_by(\|a, b\| ...)` | sort the children of every item once with your own order. It ends the order of `set_sort` |
| `roots()`, `children_of(parent)`, `parent(id)`, `depth(id)`, `preorder()`, `len()` | read the structure |
| `set_expanded(id, on)`, `set_expanded_all(id, on)` | open or close one item, or a whole subtree |
| `selected()`, `is_selected(id)`, `set_selected(id, on)`, `select_only(id)`, `clear_selection()`, `active()`, `set_active(id)` | the selection and the active item |
| `flag(id, toggle)`, `set_flag(id, toggle, on)` | the state of a toggle |
| `apply_move(&TreeMove)`, `can_move(&TreeMove)` | do a move asked by the view. False (and nothing changes) if the target is inside a moved item |

**What the user can do.**

- Click selects, Ctrl+click adds or removes, Shift+click selects a range.
- Click the twirl (arrow) to open or close. Shift+click does the whole subtree.
- Keys, as in the WAI-ARIA tree pattern: Up/Down, Home/End, PageUp/PageDown (Shift extends the selection, Ctrl moves without selecting, Space then selects). Left closes or goes to the parent, Right opens or goes to the first child. `*` opens every sibling of the active item. Enter activates it (`on-activate`). Ctrl+A selects all. Typing letters finds the next item that starts with them.
- F2 renames in place. Enter keeps the name, Escape throws it away. A double-click renames too, unless `on-activate` is set: then it activates.
- Drag items above, below or into another item. A line or a highlight shows where they go, a closed item opens when the pointer rests on it, and the view scrolls near its edges.
- The toggle icons switch a flag of the row.

**Opening and closing slide.** When an item opens or closes, a gap opens or shuts below it. That is so however it happens: a click, Left, Right or `*`, Shift for the whole subtree, a drag that rests on it, `widgets.tree_expand`, `tree_reveal`, or your code changing `expanded` in `tree_model_mut` (for the items whose rows are on screen). The rows after the item move with the edge of the gap, and the item's rows fade in or out as the edge passes them. The model changes at once: `tree_visible` and the events see the new rows in the first frame; only the picture slides.

- Only the rows on screen move, by a CSS `transform` and an `opacity`. No row is laid out again, but the rows that come into view. Opening an item with 10,000 children costs no more per frame than opening one with ten: the gap is at most as tall as the view.
- Opened or closed again while it slides, it turns where it is. Slides that overlap (a second folder opened while the first one slides, a parent closed while a child opens) add up: every slide starts from the picture of the last frame, so nothing jumps.
- At the end of a scrolled view, the scroll height shrinks with a closing gap: the view scrolls back smoothly instead of jumping when the gap is gone. When rows go away at once (a filter), the view is never left scrolled past them.
- Under a `filter`, an item you close stays closed when the model changes, until the filter text changes.
- `--rf-tree-expand-time` (default `150ms`) and `--rf-tree-expand-easing` (default `ease-out`) on the tree-view, or on `:root`, set the slide. `0` turns it off. With reduced motion (`ui.set_reduced_motion(true)`) it does not slide. It does not slide while rows are dragged.
- Measured with `cargo run --release -p rf-widgets --example tree_bench` (100,000 items, 90,000 inside the first one): a frame of the slide takes about 50 µs with the built-in rows and 130 µs with a row template of four widgets (90 and 240 µs at worst).

**Events.** The view changes selection, open state, toggles and labels in its own model, and sends the action named by the attribute. `widgets.tree_event(tree)` tells the details while you handle the action:

| `TreeEvent` | meaning |
|---|---|
| `Select` | the selection or the active item changed: read them from the model |
| `Expand { item, open }` | the user opened or closed `item` |
| `Activate { item }` | Enter or a double-click on `item` |
| `Load { item }` | the lazy `item` was opened: add its children |
| `Toggle { item, toggle, on }` | toggle `toggle` of `item` is now `on` |
| `Rename { item, old }` | `item` has its new label. `old` was the label before |
| `Move(TreeMove)` | items were dropped (`items`, `target`, `position`: `Before`, `After` or `Into`). **Nothing changed yet**: call `model.apply_move(&m)` |
| `ContextMenu { item }` | a right click, on an item (now selected) or on empty space |
| `Edit { item, field }` | a widget in a template row was changed: `field` of `item` has the new value |
| `Sort { column, key, descending }` | a click on column number `column`. The model is sorted already; sort it again with `sort_by` for another order |

Style it with CSS (each part is also `tree-view::part(name)`, for example `tree-view::part(twirl)`):

| part | what it is | states and variables |
|---|---|---|
| `tree-row` | a row | classes `selected`, `active`, `open`, `leaf`, `odd`, `drop-into`, `loading`, and the item's kind. `--rf-tree-odd`, `--rf-tree-hover`, `--rf-tree-active`, `--rf-selection`, `--rf-selection-fg` |
| `tree-indent` | the space before the twirl, as wide as the level | |
| `tree-guide` | an indentation line, one per level, in `tree-indent` (with `guides="true"`) | its `background-color` is the line (`--rf-tree-guide`). `--rf-tree-guide-width` (1) and `--rf-tree-guide-offset` (7: under the middle of the parent's twirl) on the tree-view |
| `tree-twirl` | the arrow | replace it with the CSS `icon` property; `tree-row.open tree-twirl` for the open one |
| `tree-icon` | the item's icon | `--rf-tree-icon` |
| `tree-label` | the label | |
| `tree-match` | the part of a label that matches the filter | `--rf-tree-match` |
| `tree-toggle` | a toggle icon | class `off` |
| `tree-drop-line` | where dropped rows go | class `before` or `after`. A drop into an item is `tree-row.drop-into` |
| `tree-rename` | the field for renaming | |

Rows have the role `treeitem` with `level`, `expanded` and `selected`. Register item icons with `ui.add_svg`.

```css
/* a skin for the tree: chevrons, guides, a rounded selection */
tree-view { --rf-tree-guide: #ffffff18; --rf-tree-expand-time: 180ms }
tree-twirl { icon: '<svg viewBox="0 0 16 16"><path d="M6 4 L10 8 L6 12" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>' }
tree-row.open tree-twirl { icon: '<svg viewBox="0 0 16 16"><path d="M4 6 L8 10 L12 6" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>' }
tree-row.selected { border-radius: 4 }
tree-match { color: #ffd24a; font-weight: 700 }
```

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

### Row templates and columns: widgets in every row

Put a `tree-template` in the tree-view and every row is built from its markup instead of the fixed twirl, icon, label and toggles. It takes any markup and widgets. `{item.x}` binds a property to field `x` of the row's item: `label`, `icon` and `id` are the item's own, every other name is a field you set with `model.set_field(id, name, value)`. A missing field leaves the widget at its default.

```rust
// from: crates/renderfi/examples/guide_tree.rs#tree-table
/// A layer panel: every row is built from the template. `{item.x}` shows
/// field `x` of the row's item; the k-th `tree-cell` is under the k-th column.
const LAYERS: &str = r##"
<box class="app">
  <tree-view id="layers" class="card grow" row-height="26" on-edit="layer.edit" on-sort="layer.sort">
    <tree-columns>
      <tree-column sort="label">Layer</tree-column>
      <tree-column width="34">On</tree-column>
      <tree-column width="96">Blend</tree-column>
      <tree-column id="by-opacity" width="84" sort="opacity">Opacity</tree-column>
    </tree-columns>
    <tree-template>
      <tree-cell><tree-indent/><tree-twirl/><tree-icon/><tree-label/></tree-cell>
      <tree-cell><checkbox checked={item.visible}/></tree-cell>
      <tree-cell><select class="grow" value={item.blend}>
        <option value="normal">Normal</option><option value="add">Add</option><option value="multiply">Multiply</option>
      </select></tree-cell>
      <tree-cell><number-field class="grow" value={item.opacity} min="0" max="100" step="5" precision="0" unit=" %"/></tree-cell>
    </tree-template>
  </tree-view>
</box>"##;

/// The fields of an item are what the bindings of its row show.
pub fn layer_model() -> TreeModel {
    let mut model = TreeModel::new();
    let comp = model.add(None, "Comp 1");
    model.set_expanded(comp, true);
    for (name, blend, opacity) in [("Comp 1", "normal", 100.0), ("Title", "normal", 100.0), ("Glow", "add", 60.0), ("Footage", "normal", 100.0), ("Shadow", "multiply", 35.0)] {
        let id = if name == "Comp 1" { comp } else { model.add(Some(comp), name) };
        model.set_field(id, "visible", true);
        model.set_field(id, "blend", blend);
        model.set_field(id, "opacity", opacity);
    }
    model
}

/// The view writes an edit into the item's field before the app sees the
/// action. The action's payload is the item id; the event has the field.
pub fn layer_action(widgets: &mut Widgets, tree: NodeId, a: &Action) -> Option<String> {
    match (&*a.name, widgets.tree_event(tree).cloned()) {
        ("layer.edit", Some(TreeEvent::Edit { item, field })) => {
            let item = widgets.tree_model(tree)?.item(item);
            let value = match item.field(&field)? {
                Value::Bool(b) => b.to_string(),
                Value::Float(f) => f.to_string(),
                other => other.as_str()?.to_string(),
            };
            Some(format!("{}: {field} = {value}", item.label))
        }
        ("layer.sort", Some(TreeEvent::Sort { key, descending, .. })) => {
            // the view has sorted the model by the field already: numbers
            // by value, text as people read it
            Some(format!("sort by {key}, descending: {descending}"))
        }
        _ => None,
    }
}
```

- **The parts the view fills.** `tree-indent`, `tree-twirl`, `tree-icon`, `tree-label` and `tree-toggle` (the k-th one is toggle k of the model) work in a template as they do in the built-in row: the view sets them from the item. Leave out what you do not want. Renaming in place needs a `tree-label`.
- **Rows are reused.** The template is built once per row node, about as many as fit on screen. While scrolling, a row node shows another item: the view sets only the fields that differ. This is the same data binding as `repeat`, so no node is built or destroyed.
- **Edits go back.** When the user changes a bound property (checks the box, chooses in the select, types a number), the view writes the new value into the item's field and sends `on-edit` (event `"edit"`, payload: the item id, `TreeEvent::Edit { item, field }`). The model has the value before your code sees any action of that input. A widget's own action (its `on-change`) still comes; `widgets.tree_item_at(&ui, action.node)` gives the tree-view and the item of the row it is in. Changes you make to the model are not edits.
- **Pointer.** A press on a widget in a row (anything that can take the focus) belongs to the widget: it does not select the row, start a drag or rename.
- **Keys.** With the focus on the tree-view the arrow keys move between rows as before. Tab goes into the widgets of the active item's row, then through them; Tab after the last one leaves the tree-view, Shift+Tab before the first one goes back to it. Escape in a row widget also goes back to the tree-view. Keys in a row widget are the widget's: typing in a field does not search items. Do not put an `id` on nodes in a template (it would be there once per row).
- **Popups.** A select or color picker opened from a row closes when the tree-view scrolls. When a row node gets another item (a far scroll, a changed model), a popup from it closes and the focus goes from its widgets to the tree-view.

**Columns.** A `tree-columns` child is a header that stays at the top while the rows scroll. Each `tree-column` in it sizes one `tree-cell` of every row: the k-th cell is as wide as the k-th column. A column with a `width` has that width; one without takes the room that is left. The user drags the right edge of a column to resize it (your code may also set `width`). 

**Sorting.** A click on a column with a `sort` key sorts the rows by that key: ascending at the first click, then the other way at each click. An arrow in the header shows the order (`order` becomes `asc` or `desc`; the other columns lose theirs). Then the view sends `on-sort`.

- The key is `label` (the item's label) or the name of a field of the items. Values compare by their type: numbers by value, text as people read it (any case, "file 9" before "file 10"), false before true. Items without the field come last, in both directions. To sort sizes shown as "12 kB", keep the number in a second field (`bytes`) and sort by it: `<tree-column sort="bytes">Size</tree-column>`.
- The children of each item are sorted among themselves, so the tree stays a tree. Open items stay open, the selection and the active item stay, and the view keeps its scroll position.
- With `folders-first="true"` on the tree-view, folders come before the other items in both directions. A folder is an item with children, a lazy item or an item of kind `folder`.
- The model keeps the order: items that you add or move later, and items whose sort field you change with `set_field`, go to their place before the view shows them (lazy children too). A user's edits and renames stay where they are until the next sort. After changes through `item_mut`, call `set_sort` again.
- From code: `model.set_sort(Some(TreeSort::by("bytes")))` sorts and shows the arrow on the column with that key; `set_sort(None)` ends it. A column with `order="asc"` in markup sorts each new model it gets.
- Your own order: sort again in the `on-sort` handler with `sort_by(|a, b| ...)`. `TreeSort::compare`, `rf_widgets::sort::value_cmp` and `natural_cmp` help. The data grid compares text the same way.

| | attribute | meaning |
|---|---|---|
| `tree-column` | `width` | pixels. Not set: the room that is left |
| | `sort` | what a click sorts by: `label` or a field name. Empty: a click does nothing |
| | `order` | `asc` or `desc` while the rows are sorted by this column. The view sets it from the model's order. Set in markup, it sorts a new model |

Style them with CSS: `tree-columns`, `tree-column` (class `asc` or `desc` while it sorts: `tree-column.desc .tree-column-arrow { icon: '<svg ...>' }` gives another arrow), `.tree-column-arrow`, `tree-column-grip`, `tree-cell`, and `tree-template` (never shown). Give `tree-columns` the padding and gap of `tree-row` so the header lines up with the cells; the default look does.

**A template per kind.** Give `tree-template` a `kind` to build the rows of items of that `Item::kind` from it; the template without a kind builds the other rows (with no such template they get the built-in row). `kind="loading"` builds the loading row of lazy items. Each kind has its own pooled rows, so a folder row with a checkbox and a file row with a size and a progress bar can sit in one tree. Templates can hold any widget or component (`<component>` from `ui.load_components`, with slots).

```html
<tree-view id="files" guides="true" on-load="files.load" on-activate="files.open">
  <tree-template kind="folder">
    <tree-indent/><tree-twirl/><tree-icon/><tree-label/><checkbox checked={item.synced}/>
  </tree-template>
  <tree-template>
    <tree-indent/><tree-twirl/><tree-icon/><tree-label/><text class="badge" text={item.size}/>
    <progress style="width: 40" value={item.upload}/>
  </tree-template>
  <tree-template kind="loading"><tree-indent/><tree-label/><spinner/></tree-template>
</tree-view>
```

**Lazy children.** An item with `lazy` set (`model.add_lazy(parent, label)`) has a twirl before it has children. When it opens, a loading row shows (class `loading`, the text of `loading-text`) and the view asks for the children once:

- `widgets.set_tree_loader(tree, |model, item| { ...; model.set_loaded(item) })`: the loader adds them at once (from your data);
- else the view sends `on-load` (payload: the item id). Add the children through `tree_model_mut` and call `set_loaded(item)` when they come, from a file or the network. They replace the loading row. No children: just `set_loaded`.
- A tree with neither a loader nor `on-load` has nobody to bring the children. The view then logs a warning that names the tree and the item (`ui.take_warnings()`: `tree-view #files: the lazy item 'Disk' (item 3) was opened, but the tree has no loader ...`) and shows the item as empty. It does not show the loading row for ever.

**From code.** `widgets.tree_expand(&mut ui, tree, item, open, all)` opens or closes an item as the user does (it slides and sends `on-expand`); `tree_reveal(&mut ui, tree, item)` opens its closed parents and scrolls to it. `tree_rename(&mut ui, tree, item)` starts renaming.

From C, the same model is reached with the `rfTree*` functions (`rfTreeAddItem`, `rfTreeSetItem`, `rfTreeGetEvent`, ... in [C and bindings](c-and-bindings.md)).

Speed: with 100 000 items and four widgets per row a wheel step costs about 0.8 ms (0.15 ms with the built-in rows); nearly all of it is the style and layout pass over the row nodes (`cargo run --release -p rf-widgets --example tree_bench`).
## toolbar

A row (or column) of buttons and other widgets. It has one Tab stop, arrow keys, exclusive groups and an overflow menu.

```html
<toolbar label="Edit" on-change="mode" style="width: 420">
  <button on-click="file.new" tooltip="New"><text>New</text></button>
  <button on-click="file.save"><text>Save</text></button>
  <toolbar-separator/>
  <button group="mode" checked on-click="mode.object"><text>Object</text></button>
  <button group="mode" on-click="mode.edit"><text>Edit</text></button>
  <toolbar-separator/>
  <toggle on-change="snap">Snap</toggle>
</toolbar>
```

| attribute | meaning |
|---|---|
| `orientation` | `horizontal` (a row, the default) or `vertical` (a column). A vertical toolbar has the class `vertical` |
| `on-change` | sent when a button of a group gets checked. `node`: the toolbar, `target`: the button |
| `button` `group` | buttons with the same group are exclusive: a click checks one (`checked`, so CSS can use `:checked`) and unchecks the others |

- **Keys.** Tab stops at one item only (roving focus): the item used last, at first the checked button or the first item. The arrow keys move between the items (Left/Right in a row, Up/Down in a column), Home and End go to the ends, Enter or Space press a button. A widget in the toolbar keeps the keys it uses: a select keeps Up/Down, and Left/Right still move on.
- **Groups.** The buttons' own `on-click` actions are sent as usual; the toolbar's `on-change` comes after. A button of a group needs no `on-click`.
- **Overflow.** Items that do not fit are hidden from the end, and a » button (`toolbar-overflow`) opens a menu of them (the popup list of menus): buttons, checkboxes and toggles. A select or a slider is not listed: put those early in the toolbar. A separator hides with the item after it.
  The toolbar measures its room from its own size, so let it fill the space (stretch, or `flex-grow: 1` in the direction it runs). A toolbar that sizes itself to its items never overflows.
- **Tooltips** of the items of a vertical toolbar show at its side, not under the pointer.
- Roles: `toolbar` (named by `label`), `separator`.

A vertical tool column, like the modeler's:

```html
<toolbar orientation="vertical" label="Tools" on-change="tool" style="width: 40; height: 200">
  <button group="tool" checked on-click="tool.move" tooltip="Move"><svg src="move"/></button>
  <button group="tool" on-click="tool.rotate" tooltip="Rotate"><svg src="rotate"/></button>
  <toolbar-separator/>
  <button on-click="tool.knife" tooltip="Knife"><svg src="knife"/></button>
</toolbar>
```

Helpers: `toolbar::checked(ui, toolbar, "mode") -> Option<NodeId>`, `toolbar::set_checked(ui, button)` (it unchecks the rest of its group; sends no action).

## tabs

Pages with a strip of tabs above them, outside the dock.

```html
<tabs active="0" closable on-change="page" on-close="page.close" style="width: 360; height: 120">
  <tab title="Scene" title-key="tab.scene"><text>Objects, cameras and lights.</text></tab>
  <tab title="Render"><text>Engine and samples.</text></tab>
  <tab title="Output"><text>Resolution and file format.</text></tab>
</tabs>
```

| attribute | meaning |
|---|---|
| `active` | index of the page that shows (default 0) |
| `closable` | on `tabs`: every tab has a close button. On one `tab`: only it |
| `on-change` | sent when the user shows another page |
| `on-close` | sent when the user closes a tab: `target` is the `tab`. The app removes it (`ui.destroy`) or keeps it |
| `tab` `title`, `title-key` | the text of the tab |
| `tab` `icon` | an icon before the title (`tab-icon`): the name of an svg of the app or an svg file, as the `src` of an `svg` |

- A click on a tab shows its page. Keys on the focused tab: Left/Right show the tab before or after, Home/End the first and last, Delete closes a closable tab. Tab stops at the active tab only.
- When the tabs do not fit, arrows at the ends scroll them (`tab-scroll`, class `off` at an end), and a newly active tab scrolls into view.
- An indicator line (`tab-indicator`) slides to the active tab: the widget sets its `left` and `right`, and it has a `transition` on both in the default look. After a move it has the class `forward` (it went right) or `backward` (left), so a skin can give its two edges other times.
- A press on the strip lifts the indicator to the pressed tab (class `lifted`), and a drag along it holds the indicator under the pointer (class `dragging`; the tab under it has the class `lensed`); the release shows the tab under it and sends `on-change`. The Liquid Glass skin makes this the lens of an iOS 26 tab bar (see [Liquid Glass in motion](skinning.md#liquid-glass-in-motion)). A strip whose tabs do not fit scrolls instead.
- Roles: `tablist`, `tab` (selected), `tabpanel`.

Helpers: `tabs::active(ui, tabs)`, `tabs::set_active(ui, tabs, 2)`, `tabs::pages(ui, tabs)`.

## accordion

Sections that open and shut, like the modeler's property panels.

```html
<accordion multiple on-change="section" style="width: 280">
  <accordion-section title="Transform" title-key="panel.transform" open>
    <number-field value="1.25" unit=" m"/>
  </accordion-section>
  <accordion-section title="Material">
    <slider value="0.35"/>
  </accordion-section>
</accordion>
```

| attribute | meaning |
|---|---|
| `accordion` `multiple` | more than one section may be open. Without it, opening one shuts the others |
| `accordion` `on-change` | sent when the user opens or shuts a section: `target` is the section |
| `accordion-section` `title`, `title-key` | the header text |
| `accordion-section` `open` | the body shows |

- A click on a header, or Enter or Space on the focused header, opens or shuts it. Up/Down move between headers, Home/End go to the ends.
- The body slides: the widget sets its `height` to 0 when shut and back to `auto` when open, so a `transition` on `height` animates both ways (the default look has one; see [CSS](css.md)). The slide ends at the body's full height, also when its `padding` slides too, its text wraps or a section inside it is open. A shut section has the class `closed`.
- The content of a section moves into its `accordion-body`, also content added later.
- Roles: the header is a `button` with `expanded`; the body is a `region` named by the title.

Helpers: `accordion::is_open(ui, section)`, `accordion::set_open(ui, section, true)` (no action, other sections stay).

## radio and radio-group

Radios of which one is chosen.

```html
<radio-group value="solid" on-change="shading">
  <radio value="wire">Wireframe</radio>
  <radio value="solid">Solid</radio>
  <radio value="rendered" disabled>Rendered</radio>
</radio-group>
```

| attribute | meaning |
|---|---|
| `radio-group` `value` | the `value` of the chosen radio |
| `radio-group` `on-change` | sent when the user chooses another radio |
| `radio` `value` | stored in the group when chosen. Default: its text |
| `radio` `text`, `text-key` | the label (or the content) |
| `radio` `on-change` | for a radio outside a group: it only checks itself |

- The chosen radio is `checked` (`:checked` in CSS). A click chooses. The arrow keys (any direction) choose the radio before or after, skipping disabled ones, and wrap around. Tab stops at the chosen radio only.
- Radios may sit in rows inside the group.
- Roles: `radiogroup`, `radio` (checked).

## segmented

A row of buttons of which one is chosen. It works like a radio-group; a thumb (`segmented-thumb`) slides under the chosen segment.

```html
<box style="flex-direction: row; gap: 8">
  <segmented value="grid" on-change="view">
    <segment value="list"><text>List</text></segment>
    <segment value="grid"><text>Grid</text></segment>
  </segmented>
  <segmented value="move">
    <segment value="select" tooltip="Select"><svg src="select"/></segment>
    <segment value="move" tooltip="Move"><svg src="move"/></segment>
  </segmented>
</box>
```

`segmented` has `value` and `on-change`; `segment` has `value`, `tooltip` and `tooltip-key`. Put a text or an icon in a segment. Roles: `radiogroup` and `radio`.

A segmented control can get narrower than its segments (it has `min-width: 0`), for example in a header that has less room than the control needs. Then it does what the tab bars of phones do: it scrolls sideways and shows no scroll bar. A finger, a touchpad and a mouse wheel scroll it (a wheel turned up or down moves it sideways). An edge fades out where more segments are hidden. The chosen segment scrolls into view when the control first shows and each time the choice changes, also by the arrow keys. The segments never show past the sides of the control, also when it does not scroll (`overflow-x: clip; overflow-clip-margin: border-box` in the default look). For this the widget sets classes on the `segmented`: `scrolls` while the segments do not fit (the default look gives it `overflow-x: auto; scrollbar-width: none`), and `more-left` and `more-right` while segments are hidden at that side (the default look gives it a `mask-image` that fades that edge over `--rf-seg-fade`, 24 px). When everything fits, it has none of these classes and looks as before. Right to left, a control that does not fit clips its segments but does not scroll yet (the core has no scroll range to the left of a box). In a row, give the control the room that is left: let the other texts give up their room first (for example `flex: 1 1 0; min-width: 0` on a tagline).

Helpers for both: `radio::value(ui, group)`, `radio::set_value(ui, group, "grid")`, `radio::items(ui, group)`, `radio::item_value(ui, item)`.

## progress and spinner

A progress bar, and a turning arc for "busy".

```html
<box style="flex-direction: column; gap: 8; width: 240">
  <progress value="0.4"/>
  <progress value="30" max="60"/>
  <progress indeterminate/>
  <spinner/>
</box>
```

| attribute | default | meaning |
|---|---|---|
| `value` | 0 | how far, from 0 to `max` |
| `max` | 1 | the value when done |
| `indeterminate` | false | unknown progress: the bar gets the class `indeterminate` and its fill runs along it (a `@keyframes` animation in the default look) |

- The fill (`progress-fill`) is `value / max` of the width, set in percent: a new value needs no layout of its own, and a `transition` on `width` makes it glide.
- A `spinner` is an `svg` with an arc; the default look turns it with `@keyframes` and `transform: rotate`. Size and color it with CSS (`width`, `height`, `color`).
- Roles: `progressbar`. A bar's accessible value is like "40%"; a spinner is named "Busy" (set `label` to say more).
- A running animation keeps `ui.is_animating()` true: the app draws frames while a spinner shows.

Helpers: `progress::value(ui, bar)`, `progress::set_value(ui, bar, 0.75)`, `progress::fraction(ui, bar)`.

## breadcrumbs

The path to where the user is, as links.

```html
<breadcrumbs style="width: 360">
  <crumb on-click="go" value="/">Home</crumb>
  <crumb on-click="go" value="/projects">Projects</crumb>
  <crumb on-click="go" value="/projects/renderfi">renderfi</crumb>
  <crumb>widgets.css</crumb>
</breadcrumbs>
```

- Every `crumb` is a link with its own `on-click` (tell them apart by `value` or `id`). The last one is where the user is: class `current`, `selected`.
- The crumbs must be children of `breadcrumbs`. The widget puts a `crumb-separator` before every crumb but the first.
- When the path does not fit, the crumbs after the first collapse into a … button (`crumb-more`) that opens a menu of them; choosing one sends its `on-click`. The first and the last crumb always show.
- Keys: Enter or Space on a focused crumb clicks it; Left/Right move along the path.
- Roles: `navigation`, `link`.

Helpers: `breadcrumbs::crumbs(ui, bar)`.

## search-field

A text field with a search icon and a clear button. Its change is debounced: it comes once typing stops.

```html
<search-field placeholder="Search objects…" delay="0.3" on-change="find" on-submit="find.go" style="width: 240"/>
```

| attribute | default | meaning |
|---|---|---|
| `text` | empty | the typed text, as on an `input` (set it to change the text; no action) |
| `placeholder`, `placeholder-key` | empty | shown while empty |
| `delay` | 0.3 | seconds without typing before `on-change` is sent. 0: after every edit |
| `on-change` | | the search should run: after the pause, or at once when cleared |
| `on-submit` | | Enter. A waiting change is sent first |

- `text` follows every edit at once; only the action waits.
- **A debounced change comes from time passing, not from an input event.** Read it with `widgets.take_actions()` after `widgets.frame()` (the next `widgets.input` also returns it), and wake up at `widgets.wake_at()`.
- The clear button (`search-clear`) shows while there is text. A click on the field outside the text types in it. The field has the class `focused` while its input has the focus (CSS has no `:focus-within`).
- Roles: the input is a `searchbox`.

Helpers: `search::text(ui, field)`, `search::set_text(ui, field, "cube")`.

## password-field

A text field that shows dots, with a button that shows the text.

```html
<password-field placeholder="Password" on-change="pw" on-submit="login" style="width: 240"/>
```

| attribute | meaning |
|---|---|
| `text` | the typed text, as on an `input` |
| `placeholder`, `placeholder-key` | shown while empty |
| `revealed` | the text shows instead of dots |
| `on-change` | sent after every edit |
| `on-submit` | Enter |

- The input has the core `password` flag ([markup](markup.md)): a dot per character, the text cannot be copied, and screen readers hear dots.
- The eye button (`password-toggle`, `checked` while revealed, named "Show password" or "Hide password") flips `revealed`; a click keeps typing in the field, Enter or Space on the focused button keep the focus there.

Helpers: `password::text(ui, field)`, `password::set_text(ui, field, "")`, `password::set_revealed(ui, field, true)`.

## property-grid

An inspector: the properties of the selected objects as rows of labels and editors, in categories that slide open and shut. It edits app objects described by a schema, or UI nodes through reflection.

```html
<property-grid id="props" schema="lamp" search filter="" on-change="props" style="height: 300"/>
```

| attribute | default | meaning |
|---|---|---|
| `schema` | empty | the name of a schema kept in the `Ui` (`ui.set_schema(name, schema)`, or `rfSetPropertySchema` from C). The grid follows when the name gets another schema |
| `filter` | empty | show only rows whose label or id contains this text (any case). Closed categories show open while it is set |
| `search` | false | show a search box at the top that sets `filter` |
| `on-change` | | action name for every event of the grid. The action's `event` is `preview`, `change`, `browse`, `copy` or `paste` |

**The schema.** A `PropertySchema` is categories with fields. It is plain data with builder functions (no macros). The grid never sees your objects: it knows fields by their id.

| `Field` | editor | value |
|---|---|---|
| `Field::number(id, label)` | `number-field` (drag, type, arrows); `.slider()` makes it a `slider` | `PropValue::Number` |
| `Field::int(id, label)` | `number-field` with whole numbers | `PropValue::Int` |
| `Field::angle(id, label)` | `number-field` in degrees | `PropValue::Number` |
| `Field::bool(id, label)` | `checkbox`; `.inline()` puts the label in the checkbox and uses the whole row | `PropValue::Bool` |
| `Field::choice(id, label, &[(value, label)])` | `select` | `PropValue::Text` (the option's value) |
| `Field::color(id, label)` | `color-picker` | `PropValue::Color` |
| `Field::text(id, label)` | `input` | `PropValue::Text` |
| `Field::path(id, label)` | `input` and a browse button (the app opens the file dialog) | `PropValue::Text` |
| `Field::vec2`, `vec3`, `vec4` | a row of number fields; `.labels(&["X", "Y", "Z"])` | `PropValue::Vec2`, `Vec3`, `Vec4` |
| `Field::group(id, label, fields)`, `Field::array(id, label, len, item)` | a row with a twirl; its fields are under it | none |

**Your own content in a category.** `Category::new(..).slot("node-id")` names a node of your markup. The grid moves that node into the category's body, after the rows. It opens and closes with the category (it is hidden while the category is closed). Put the node beside the grid in the markup, not inside it: the grid makes its own nodes again when it gets a new schema, and it keeps your node safe.

| option | meaning |
|---|---|
| `.range(min, max)`, `.step(s)`, `.precision(digits)`, `.unit(" m")` | for numbers (each number of a vector) |
| `.default(value)` | the value "Reset to default" goes back to |
| `.read_only()`, `.hidden()` | shown but not editable; not shown |
| `.visible_when(id, value)` | show the field only while the field `id` has this value |
| `.label_key(key)`, `Category::title_key(key)` | labels from the language table |
| `.doc(text)` | a tooltip on the row |
| `Category::new(id, title)`, `.field(f)`, `.collapsed()` | a section; `collapsed` starts closed |

```rust
// from: crates/renderfi/examples/guide_propgrid.rs#schema
/// What the app edits. The grid never sees this type: it knows fields by id.
#[derive(Clone, Debug, PartialEq)]
pub struct Lamp {
    pub name: String,
    pub position: [f64; 3],
    pub kind: String,
    pub color: u32,
    pub power: f64,
    pub cone: f64,
    pub shadows: bool,
}

/// The rows of the inspector: categories with fields. A field has an id
/// (yours), a label, a kind and options.
pub fn lamp_schema() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("object", "Object")
                .field(Field::text("name", "Name"))
                .field(Field::vec3("position", "Position").unit(" m").step(0.1).precision(2).labels(&["X", "Y", "Z"]).default([0.0, 0.0, 0.0])),
        )
        .category(
            Category::new("light", "Light")
                .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot")]).default("point"))
                .field(Field::color("color", "Color").default(0xFFFF_FFFFu32))
                .field(Field::number("power", "Power").range(0.0, 2000.0).step(10.0).precision(0).unit(" W").slider().default(100.0))
                // shown only while Type is Spot
                .field(Field::angle("cone", "Cone").range(1.0, 180.0).default(45.0).visible_when("kind", "spot"))
                .field(Field::bool("shadows", "Shadows").default(true)),
        )
}

/// How the grid reads an object: one value per field id.
impl PropertyObject for Lamp {
    fn property(&self, id: &str) -> Option<PropValue> {
        Some(match id {
            "name" => self.name.as_str().into(),
            "position" => self.position.into(),
            "kind" => self.kind.as_str().into(),
            "color" => self.color.into(),
            "power" => self.power.into(),
            "cone" => self.cone.into(),
            "shadows" => self.shadows.into(),
            _ => return None,
        })
    }
}

impl Lamp {
    /// Apply a change from the grid. `component`: one number of a vector.
    pub fn set(&mut self, id: &str, component: Option<usize>, value: &PropValue) {
        match (id, component, value) {
            ("name", _, PropValue::Text(s)) => self.name = s.clone(),
            ("position", Some(i), PropValue::Number(x)) => self.position[i] = *x,
            ("position", None, PropValue::Vec3(v)) => self.position = *v,
            ("kind", _, PropValue::Text(s)) => self.kind = s.clone(),
            ("color", _, PropValue::Color(c)) => self.color = *c,
            ("power", _, PropValue::Number(x)) => self.power = *x,
            ("cone", _, PropValue::Number(x)) => self.cone = *x,
            ("shadows", _, PropValue::Bool(b)) => self.shadows = *b,
            _ => {}
        }
    }
}
```

**Values.** Give the schema with `widgets.set_property_schema(&mut ui, grid, schema)` (or by name). Then tell the grid the values through `widgets.property_grid_mut(grid)`:

| `PropertyGrid` | what it does |
|---|---|
| `set_value(id, value)` | show a value. False when the value does not fit the field's kind |
| `set_values(id, &[values])` | the values of several objects: the first one shows, and "—" where they differ (each number of a vector on its own) |
| `show(&[&dyn PropertyObject])` | read every field from your objects (`PropertyObject::property(id)`) |
| `value(id)`, `is_mixed(id)`, `field(id)`, `fields()`, `len()` | read back |
| `set_collapsed(id, closed)`, `is_collapsed(id)` | a category or a group |
| `set_schema(schema)` | another schema (the rows are made at the next `widgets.frame`) |
| `editors(id)`, `row_node(id)`, `category_node(id)`, `built_rows()` | the nodes, for tests and tools |

Setting a value that is already shown costs nothing, and a new value touches only its own row. So after any change in your objects, call `show` again.

**Events.** The grid never changes your objects. It queues `PropertyEvent`s and sends the `on-change` action; read them with `widgets.property_events(grid)`. A change comes in two steps, so one drag is one undo step:

| `PropertyEvent` | action event | meaning |
|---|---|---|
| `Change(c)` with `c.commit == false` | `preview` | the user is dragging or typing: show the value live |
| `Change(c)` with `c.commit == true` | `change` | the change is done: record one undo step. `c.old` is the value before the drag |
| `Browse { field }` | `browse` | the browse button of a file path: open a dialog, then set the value |
| `Copy { field, text }` | `copy` | "Copy value": put `text` on the clipboard |
| `Paste { field }` | `paste` | "Paste value": call `widgets.paste_property(&mut ui, grid, field, clipboard_text)` |

`PropertyChange` has `field`, `component`, `value`, `old` and `commit`. With `component: None` the `value` is the whole value. With `Some(i)` the user edited number `i` of a vector and `value` is that number: with several objects selected, set only that number in each of them. A click, a key or a list choice sends only the commit. Escape while typing in a text field brings the old text back (a commit with the old value). The widgets must get their input through `widgets.input`.

```rust
// from: crates/renderfi/examples/guide_propgrid.rs#events
const INSPECTOR: &str = r##"
<box class="app">
  <property-grid id="props" class="card grow" search on-change="props" style="padding: 6; min-height: 0"/>
  <text class="muted" text={props.status}/>
</box>"##;

/// The selected lamps and the undo stack: the app owns both.
pub struct Scene {
    pub lamps: Vec<Lamp>,
    pub selected: Vec<usize>,
    /// One entry per finished change: the lamps as they were before it.
    pub undo: Vec<Vec<Lamp>>,
    /// The lamps before the change in progress (a drag, typing).
    before: Option<Vec<Lamp>>,
    /// What "Copy value" put on the clipboard (a real app calls the window's clipboard).
    pub clipboard: String,
}

/// Show the selected lamps: values that differ between them show as "—".
pub fn show_selection(widgets: &mut Widgets, grid: NodeId, scene: &Scene) {
    let lamps: Vec<&dyn PropertyObject> = scene.selected.iter().map(|&i| &scene.lamps[i] as &dyn PropertyObject).collect();
    widgets.property_grid_mut(grid).unwrap().show(&lamps);
}

/// Call it for every action named "props". The grid changed nothing in
/// the scene: the app applies each change to every selected lamp.
pub fn props_action(ui: &mut Ui, widgets: &mut Widgets, grid: NodeId, scene: &mut Scene) {
    for event in widgets.property_events(grid) {
        match event {
            PropertyEvent::Change(c) => {
                // the first step of a change remembers the scene for undo
                let before = scene.before.take().unwrap_or_else(|| scene.lamps.clone());
                for &i in &scene.selected {
                    scene.lamps[i].set(&c.field, c.component, &c.value);
                }
                if c.commit {
                    scene.undo.push(before); // one undo step per drag
                } else {
                    scene.before = Some(before); // a live preview: more will follow
                }
            }
            PropertyEvent::Copy { text, .. } => scene.clipboard = text,
            PropertyEvent::Paste { field } => {
                // the grid sends a Change if the text fits the field
                widgets.paste_property(ui, grid, &field, &scene.clipboard);
            }
            PropertyEvent::Browse { .. } => {} // open a file dialog, then set the value
        }
    }
    ui.set_data("props.status", format!("{} undo steps", scene.undo.len()));
}
```

**What the user can do.**

- Click a category header or the row of a group to open and close it (Enter or Space when it has the focus).
- Tab goes through the editors. Up and Down go to the row above and below, also while typing; Left and Right change a focused number.
- Right-click a row: Copy value, Paste value, Reset to default. From code: `widgets.reset_property(&mut ui, grid, field)` and `paste_property`. Text forms: `1.25`, `1 2 3` for a vector, `true`, `#b87333`, an option's value or label (`PropValue::to_text`, `Field::parse`).
- Type in the search box.

**UI nodes.** `widgets.inspect(&mut ui, grid, &[nodes])` shows the reflected properties of nodes of one type, grouped by the category of each property (`Layout`, `Flex`, `Text`... for the built-in ones; a property without a category goes under the name of the type that declared it). The grid reads the values from the nodes and sets them itself when the user edits; the events still come. Give your own properties a category with `PropDesc::new(name, kind, default).with_category("Material")`.

```rust
// from: crates/renderfi/examples/guide_propgrid.rs#nodes
const NODE_PAGE: &str = r##"
<box class="app" style="flex-direction: row">
  <box class="card" style="width: 150"><slider id="volume" max="10" value="4"/></box>
  <property-grid id="inspect" class="card grow" filter="m" style="padding: 6; min-height: 0"/>
</box>"##;

/// Show the reflected properties of a UI node. The grid reads the values
/// from the node and sets them when the user edits.
pub fn inspect_node(ui: &mut Ui, widgets: &mut Widgets) {
    let (grid, volume) = (ui.find("inspect").unwrap(), ui.find("volume").unwrap());
    widgets.inspect(ui, grid, &[volume]).unwrap();
}
```

**Fast with many fields.** A row is one empty node until it comes into view; only then its label and editors are made. A schema of 500 fields builds in about 0.2 ms and shows after a first layout of about 1.5 ms (`cargo run --release -p rf-widgets --example grids`).

Style it with CSS: `property-grid`, `prop-search`, `prop-category` (class `closed`) with `.prop-twirl` and `prop-title`, `prop-body` (classes `closed`, `nested`), `prop-row` (classes `group`, `closed`, `inline`, `read-only`, `mixed`), `prop-label`, `prop-cells`, `.prop-input`, `.prop-browse`. An editor that shows "—" has the class `mixed`. The menu texts have the language keys `rf.property.copy`, `rf.property.paste`, `rf.property.reset`, and the search box `rf.property.search`.

## data-grid

A table for a lot of data, in the class of a spreadsheet: virtual in both directions, with a sticky header, frozen columns, cell selection, editing in place, sorting, and copy and paste. It has its own page: [data-grid.md](data-grid.md).

Cells can be widgets and components: a `grid-template` child (or `Column::template` in Rust) makes the cells in view of one column real nodes, each with the class `grid-cell` (markup of your own sits in a `grid-cell` node). See [Widgets and components in cells](data-grid.md#widgets-and-components-in-cells).

```html
<box style="flex-direction: column; height: 200">
  <data-grid id="table" frozen-columns="1" footer on-change="table.edit" style="flex-grow: 1"/>
</box>
```

## code-editor

A code editor for IDEs and shader editors: syntax colors, folding, many carets, a find and replace bar with regexes, go to line, word wrap, a minimap, diagnostics, and editor services for language servers. A million lines stay fast. It has its own page: [code-editor.md](code-editor.md).

The widgets make two kinds of nodes for it. The find bar (Ctrl+F) is a child of the editor: `code-find-bar` with the rows `code-find-row`, `code-replace-row` and `code-goto-row`, the fields `code-find-input`, `code-replace-input` and `code-goto-input`, the buttons `code-find-button`, `code-find-toggle` and `code-find-expand`, and the count `code-find-count` ([Find and replace](code-editor.md#find-and-replace)). The popups are in the top layer: `native-popup` with `native-popup-list`, `native-popup-row`, `native-popup-icon`, `native-popup-swatch`, `native-popup-label`, `native-popup-detail`, `native-popup-line`, `native-popup-text`, `native-popup-doc`, `native-popup-para`, `native-popup-code` and `native-popup-picture`, and the doc window beside a list, `native-popup-details` ([Popups](code-editor.md#popups)). Any native widget can have such popups (`rf_widgets::overlay`).

```html
<box style="flex-direction: column; height: 200">
  <code-editor id="code" language="glsl" on-change="code.edit" style="flex-grow: 1"/>
</box>
```

## carousel

One slide at a time. The user moves on with a swipe, the arrow keys, the arrows or the dots. The carousel can also move by itself.

```html
<carousel loop="true" autoplay="5" on-change="hero.slide" style="width: 480; height: 220">
  <box style="background-color: #c0392b"><text>One</text></box>
  <box style="background-color: #2980b9"><text>Two</text></box>
  <box style="background-color: #27ae60"><button>Any node is a slide</button></box>
</carousel>
```

| attribute | default | meaning |
|---|---|---|
| `index` | 0 | the current slide, from 0. Set it from code or a binding and the carousel glides there |
| `loop` | false | after the last slide comes the first one |
| `autoplay` | 0 | seconds between slides. 0 is off |
| `pause-on-hover` | true | autoplay waits while the pointer is over the carousel |
| `effect` | | `slide`, `fade`, `coverflow` or `cube`. Empty: the CSS variable `--rf-carousel-effect` decides. `mode` is another name for it |
| `arrows` | true | show the two arrows |
| `dots` | true | show one dot per slide |
| `indicator` | | how the dots show where the slides are: `dots` or `worm` (`blob` is another name). Empty: the CSS variable `--rf-carousel-indicator` decides, else `dots` |
| `lazy` | 1 | how many slides on each side of the current one have a place |
| `on-change` | | the action sent when the current slide changes (event `emit`, the payload is the index) |

- Every child is a slide: a normal node with its own style and input. The carousel gives it the size of its content box.
- **Effects come from CSS.** Set `--rf-carousel-effect` on the carousel or above it: a skin or a media query can change it. `slide` moves the slides. `fade` lets the next slide come in over the current one. `coverflow` shows narrower slides, with the neighbours turned at the sides. `cube` turns the slides like the sides of a cube.
- The 3D effects take the eye distance from CSS `perspective` on the carousel. Without it the distance is three slide widths.
- **Swipe.** A drag moves the slides with the pointer. On release they fling on with the speed of the drag and rest on a slide. This is the scroll physics of the engine ([scrolling.md](scrolling.md)). A sideways wheel or a two finger swipe works the same way. A vertical wheel scrolls the page. The swipe is the core's pan recognizer locked to x (`renderfi::gesture::Pan`), and the carousel has `touch-action: pan-y`: a drag up or down goes to the scroll container around it ([Gestures](markup.md#gestures)).
- **Keys.** Left and Right (also Page Up and Page Down) go one slide. Home and End go to the first and the last slide. Space pauses and resumes autoplay.
- **The glide comes from CSS.** When the arrows, the dots, the keys, autoplay or `index` from code move to another slide, the glide takes its time and its curve from the `transition` of the carousel (the entry for `transform`). The built-in sheet has `carousel { transition: transform 300ms cubic-bezier(0.215, 0.61, 0.355, 1) }`. A skin changes it with `transition-duration` and `transition-timing-function`. A swipe does not use it: the slides follow the finger, then fling and spring to rest. `autoplay` is only the time between two slides.
- **Autoplay waits** while the pointer is over the carousel (not with `pause-on-hover="false"`), while the keyboard focus is in it, and after Space paused it. It never runs when the user asked for less motion (`ui.set_reduced_motion`). Then glides also jump. The app can sleep between slides: `ui.next_frame_in()` gives the time of the next one.
- **Lazy slides.** Only the slides near the current one have a place. The others are hidden and their images are not loaded or decoded. "Near" is `lazy` slides on each side (two for `coverflow`), counted from the current slide and from the slide a motion goes to.
- **Parts.** The arrows are `carousel-arrow` nodes with the class `prev` or `next`. The dots are `carousel-dot` nodes in a `carousel-dots` row. The dot of the current slide has the class `selected`. The lit dot is three `carousel-blob` nodes over the dots (the classes `tail`, `bridge` and `head`). `Widgets` makes the parts. An app without `Widgets` calls `carousel::sync(ui, node)`.
- **The lit dot follows the slides in the same frame.** A drag, a fling, a glide, a key or a change from code moves it at once. It does not wait until the slides come to rest. `indicator: dots` moves the light from one dot over to the next one: the lit dot fades out and gets smaller, the next one fades in and grows. `indicator: worm` stretches one blob from the dot to the next one like a drop of liquid: in the first half of the way the head moves on, in the second half the tail follows. Fully stretched, the middle is thinner. From the last dot to the first one (with `loop`) the light fades over. When the user asks for less motion, the nearest dot is lit and nothing stretches.
- **Style the dots** with the variables `--rf-carousel-dot-size` (8), `--rf-carousel-dot-gap` (6), `--rf-carousel-dot-color` (the dots), `--rf-carousel-dot-active-color` (the lit dot) and `--rf-carousel-dots` (the row behind them). The carousel reads the size and the gap to place the lit dot, so set them with the variables, not with `width` on `carousel-dot`.
- **Tools.** The inspector shows the part `indicator` with its `progress` (2.37: a bit past the third dot) and one `blob` part per piece. `carousel::indicator(ui, node)` gives the same to tests.
- **Screen readers** find the buttons "Previous slide" and "Next slide", one tab per slide ("Slide 2 of 5", the current one selected) and the slides in view as groups with the same names. Give a slide a `label` of its own to name it.
- **Cost.** While the slides move, each one is a kept picture. A frame of a swipe or a glide does no style and no layout work, and records no slide again. The lit dot is moved the same way. At rest the current slide is drawn in place with sharp text.

```css
carousel { --rf-carousel-effect: coverflow; --rf-carousel-indicator: worm; perspective: 900 }
carousel { --rf-carousel-dot-size: 10; --rf-carousel-dot-gap: 8; --rf-carousel-dot-active-color: #ffcc00 }
carousel.calm { transition-duration: 900ms; transition-timing-function: ease-in-out }
carousel-arrow { background-color: #00000080; border-radius: 4 }
carousel::part(dots) { background-color: transparent }
```

Helpers: `carousel::index(ui, node)`, `carousel::go_to(ui, node, 2)`, `carousel::next(ui, node)`, `carousel::previous(ui, node)`, `carousel::position(ui, node)`, `carousel::indicator(ui, node)`.

Limits: a drag that ends over the node it started on still counts as a click on that node. There is no live region yet.

To write a carousel of your own, see [Children with a transform](native-widgets.md#children-with-a-transform-a-custom-carousel).

## node-graph

A node editor: nodes that hold any markup, ports, wires, pan and zoom. It is not in rf-widgets: it has its own optional crate, `rf-nodegraph`, with its own page: [node-graph.md](node-graph.md). Call `rf_nodegraph::install(&mut ui)` next to the widgets.

## terminal

A terminal: `<terminal command="bash"/>` runs a program on a pseudo terminal, and `<terminal/>` without a command shows the bytes of a transport the app owns (SSH, a serial port, a container), with the user's keys coming out as `term.input` actions. It is not in rf-widgets: it has its own optional crate, `rf-terminal`, with its own page: [terminal.md](terminal.md). Call `rf_terminal::install(&mut ui)` before the markup (from C: `rfEnableTerminal`).

## chart and markdown

Two content widgets live in their own crates, with their own page: [charts and Markdown](charts-and-markdown.md).

- `rf-charts` adds `chart`: line, area, bar, stacked bar, scatter, pie, donut and sparkline charts (`rf_charts::register(&mut ui)`).
- `rf-markdown` adds `markdown` and the nodes it makes: `md-chunk`, `md-heading`, `md-p`, `md-span`, `md-code`, `md-code-text`, `md-quote`, `md-quote-bar`, `md-quote-body`, `md-list`, `md-item`, `md-marker`, `md-task`, `md-item-body`, `md-table`, `md-cell`, `md-hr`, `md-image` (`rf_markdown::Markdown::register(&mut ui)`).

## Your own widget types

A widget is a node type: new properties, plus new defaults for the base type's properties (size, look, cursor, role, **handlers**). Register it with `ctx.add_type(name, base, doc, defaults, props)`. After that markup can use it by name, CSS can still change every default, and its events come back as actions like those of any node. The engine reads type defaults everywhere, so you set a handler once and not on every node. From C the same is `rfRegisterType`.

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

- `ctx.derive_type(name, base, doc, defaults)` is the short form without new properties.
- Parts a widget needs (a thumb, a label) are child nodes. A widget with parts and code of its own is a composite widget: see the next section.
- For widgets with a lot of content, keep few nodes: pool rows like the tree-view does, or draw with a `canvas`.

## Composite widgets

A node type alone has no code: the app turns the knob above. When a widget needs parts and behavior of its own (a thumb that follows a value, keys, a popup), write it as a **composite widget**: implement `rf_widgets::Composite` and register it in `Widgets`. It then lives like the built-in widgets, which work the same way:

| step | what happens |
|---|---|
| `build(ui, node)` | once per node, when `Widgets` first sees it (at `Widgets::new` or the next `widgets.frame`): add the parts as child nodes |
| `sync(ui, node)` | after `build`, after every change of the UI (markup, bindings, `ui.set`) and from `Widgets::sync(ui, node)`: show the properties in the parts |
| `action(cx, action)` | an action of the node, one of its parts or a node in its popup, when its name starts with `widget:` |
| `key(cx, key, mods) -> bool` | a key while the widget, a part or its popup has the focus; true when used |
| `picked(cx, source)` | the user chose a row of a list opened with `cx.open_list` |
| `wants_key(ui, node, key, mods) -> bool` | the focused widget takes this key itself: `Widgets::wants_key` tells the app not to use it as a shortcut |
| `frame(ui, widgets, nodes) -> bool` | once per `widgets.frame` with all nodes of the type: work that needs the layout; true asks for another frame |
| `wake_at() -> Option<f64>` | when a frame must run without input |

Only `build` and `sync` are required. One object serves all nodes of the type; a widget's state is in its node's properties, so bindings, CSS and undo see it.

```rust
// from: crates/renderfi/examples/guide_composite.rs#widget
/// `<stepper value="12" min="6" max="72">`: a number between a minus and a
/// plus button. Left/Right step it, Home/End go to the ends. A click on the
/// number opens a list of the `option` children (presets).
pub struct Stepper;

fn value(ui: &Ui, node: NodeId) -> f64 {
    number(ui, node, ui.context().intern("value"))
}

fn range(ui: &Ui, node: NodeId) -> (f64, f64) {
    (number(ui, node, ui.context().intern("min")), number(ui, node, ui.context().intern("max")))
}

impl Stepper {
    /// A change by the user: keep the value in range, show it, tell the app.
    fn set(&self, cx: &mut CompositeCx, v: f64) -> Result<(), Error> {
        let (min, max) = range(cx.ui, cx.node());
        let v = snap(v, min, max, 1.0);
        if v != value(cx.ui, cx.node()) {
            cx.ui.set(cx.node(), "value", v)?;
            self.sync(cx.ui, cx.node())?; // show it now, not at the next frame
            cx.changed(); // the node's on-change action
        }
        Ok(())
    }
}

impl Composite for Stepper {
    /// Once per node: the parts. They go before the children from markup.
    fn build(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        for (i, (ty, text)) in [("stepper-button", "−"), ("stepper-value", ""), ("stepper-button", "+")].into_iter().enumerate() {
            let p = add(ui, node, i, ty, "")?;
            ui.set(p, atoms::TEXT, text)?;
        }
        Ok(())
    }

    /// After every change: the properties shown in the parts.
    fn sync(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        let (v, (min, max)) = (value(ui, node), range(ui, node));
        ui.set(part(ui, node, 0)?, atoms::DISABLED, v <= min)?;
        ui.set(part(ui, node, 1)?, atoms::TEXT, format!("{v}"))?;
        ui.set(part(ui, node, 2)?, atoms::DISABLED, v >= max)?;
        ui.set(node, atoms::VALUE_TEXT, format!("{v}")) // for screen readers
    }

    /// `widget:` actions of the node and its parts. `a.node` is the part.
    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        let node = cx.node();
        match (&*a.name, a.event) {
            ("widget:stepper-step", "click") => {
                let up = part(cx.ui, node, 2)? == a.node;
                self.set(cx, value(cx.ui, node) + if up { 1.0 } else { -1.0 })
            }
            ("widget:stepper-presets", "click") => {
                let sources: Vec<NodeId> = children(cx.ui, node)[3..].to_vec();
                cx.open_list(ListSpec { sources: &sources, class: "select-popup", role: "listbox", item_role: "option", current: None, keep_focus: false })
            }
            _ => Ok(()),
        }
    }

    /// Keys while the stepper has the focus. True: the key was used.
    fn key(&mut self, cx: &mut CompositeCx, key: &Key, _mods: Modifiers) -> Result<bool, Error> {
        let (v, (min, max)) = (value(cx.ui, cx.node()), range(cx.ui, cx.node()));
        let to = match key {
            Key::Left | Key::Down => v - 1.0,
            Key::Right | Key::Up => v + 1.0,
            Key::Home => min,
            Key::End => max,
            _ => return Ok(false),
        };
        self.set(cx, to).map(|_| true)
    }

    /// A row of the list was chosen: `source` is the `option` it shows.
    fn picked(&mut self, cx: &mut CompositeCx, source: NodeId) -> Result<(), Error> {
        let text = cx.ui.get(source, atoms::TEXT)?;
        match text.as_str().and_then(|s| s.parse().ok()) {
            Some(v) => self.set(cx, v),
            None => Ok(()),
        }
    }
}
```

Register the type with `widgets.register_composite(ui, name, base, props, defaults, widget)`. Like `add_type`, `defaults` are CSS text for properties of the base. The type also gets `tooltip`, `tooltip-key` and `on-change` properties, a `parts-built` flag that `Widgets` sets, and `on-key` and `on-hover` defaults that bring its keys and tooltips to `Widgets`. Give the parts their own types, with `widget:` handler names as defaults.

```rust
// from: crates/renderfi/examples/guide_composite.rs#register
/// Register the type in `Widgets`, and the types of its parts. What every
/// stepper has (layout, role, handlers) is a default of the types.
pub fn register(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), Error> {
    let f = |name: &str, v: f64, doc: &str| prop(name, Kind::Float, v, doc);
    let props = vec![f("value", 0.0, "The number."), f("min", 0.0, "Smallest value."), f("max", 100.0, "Largest value.")];
    let defaults = [("flex-direction", "row"), ("align-items", "center"), ("focusable", "true"), ("role", "spinbutton")];
    widgets.register_composite(ui, "stepper", "box", props, &defaults, Stepper)?;
    let ctx = ui.context_mut();
    let button = [("on-click", "widget:stepper-step"), ("focusable", "false"), ("cursor", "pointer"), ("width", "22"), ("text-align", "center")];
    add_type(ctx, "stepper-button", "text", "The minus or plus of a stepper. Made by the widget.", &button, vec![])?;
    let number = [("on-click", "widget:stepper-presets"), ("cursor", "pointer"), ("flex-grow", "1"), ("text-align", "center")];
    add_type(ctx, "stepper-value", "text", "The number of a stepper. Made by the widget.", &number, vec![])?;
    Ok(())
}

const STYLE: &str = r#"
stepper { height: 24; border-radius: 4; background-color: var(--rf-field); border-width: 1; border-color: var(--rf-line) }
stepper:focus { border-color: var(--rf-accent) }
stepper-button:hover { color: var(--rf-accent) }
stepper-button:disabled { opacity: 0.35 }
"#;

const PAGE: &str = r##"
<box class="app">
  <text class="title">Text</text>
  <box class="row"><text class="label">Font size</text>
    <stepper id="size" style="width: 110" value="12" min="6" max="72" on-change="size" tooltip="Size in points">
      <option>12</option><option>24</option><option>48</option>
    </stepper></box>
  <box class="row"><text class="label">Columns</text><stepper id="cols" style="width: 110" value={page.columns} min="1" max="4"/></box>
</box>"##;
```

`Widgets` must exist before the type is registered, and the type before markup uses it. So make `Widgets` first here; `widgets.frame` builds the parts of widgets loaded later.

```rust
// from: crates/renderfi/examples/guide_composite.rs#use
/// The widget in a page. Make `Widgets` first, register, then load markup.
pub fn stepper_demo() -> Vec<String> {
    let mut ui = common::base_ui();
    let mut widgets = Widgets::new(&mut ui).unwrap();
    register(&mut ui, &mut widgets).unwrap();
    ui.set_stylesheet("stepper", STYLE).unwrap();
    ui.set_data("page.columns", 2.0); // a binding is a property change: `sync` shows it
    let mut h = Harness::with_widgets(ui, widgets, PAGE, (300.0, 150.0));
    let (size, cols) = (h.ui.find("size").unwrap(), h.ui.find("cols").unwrap());
    assert_eq!(h.ui.get(part(&h.ui, cols, 1).unwrap(), "text").unwrap().as_str(), Some("2"));

    let mut said = Vec::new();
    let mut hear = |ui: &Ui, actions: Vec<Action>| {
        // the app sees only its own action; `widget:` actions stay inside
        said.extend(actions.iter().filter(|a| &*a.name == "size").map(|a| format!("size = {}", value(ui, a.node))));
    };
    let plus = h.center_of(part(&h.ui, size, 2).unwrap());
    let a = h.click_at(plus, renderfi::PointerButton::Primary);
    hear(&h.ui, a);
    let a = h.press_on("size", Key::Left);
    hear(&h.ui, a);
    let a = h.press_on("size", Key::End);
    hear(&h.ui, a);
    // a click on the number opens the presets; the second row is 24
    let number = h.center_of(part(&h.ui, size, 1).unwrap());
    h.click_at(number, renderfi::PointerButton::Primary);
    let popup = h.widgets.popup_node().expect("the list is open");
    h.png("composite");
    let row = h.center_of(children(&h.ui, popup)[1]);
    let a = h.click_at(row, renderfi::PointerButton::Primary);
    hear(&h.ui, a);
    assert_eq!(h.ui.focused(), Some(size)); // the popup gave the focus back
    said
}
```

Run it: `cargo run --release -p renderfi --example guide_composite` (writes `out/guide/composite.png`).

The context `CompositeCx` has `ui`, `widgets` and `node()`, and:

| call | |
|---|---|
| `changed()` | send the node's `on-change` action (event `"change"`) to the app |
| `send(action)` | send any action to the app |
| `open_popup(class, role) -> NodeId` | an empty popup under the widget, with the focus; fill it with any nodes. Their `widget:` actions and keys come to `action` and `key` |
| `open_list(ListSpec { sources, class, role, item_role, current })` | a popup list with one row per source node (`option`, `menu-item`, `menu-separator`); the choice comes to `picked` |
| `popup()`, `close_popup()` | the widget's open popup |

A popup closes on a press outside or Escape and gives the focus back to the widget. While it shows, the widget has the class `.open` and `expanded` is true, so CSS `:open` matches it (as a `<select>` with its list open in a browser). `Widgets::open_popup` and `Widgets::open_list` do the same with an `Anchor` (`Below(rect)` or `Point(x, y)`).

A UI with no composite widget pays one test per frame for all this. With them, `sync` runs only after something changed, and `frame` once per type, not per node.

### Markup, composite or native?

Plain markup and CSS, a node type, a markup component, a composite widget, a native widget or an add-in: the table that decides, with the cost of each, is [How to choose: component, composite or native widget](howto-choose-widget-kind.md). Start at the top and go down only when the row above cannot do it.

## Styling each widget

Right-to-left UIs: the widgets mirror with `dir="rtl"` on the root. See [right-to-left languages](themes-and-languages.md#right-to-left-languages).

The widgets set only what they need to work. `STYLE` is the default look. A whole other look is a skin: see [Skinning widgets](skinning.md) for the built-in skins and how to write one.

**Disabled and wrong values.** Every skin dims a `disabled` widget, and the pointer over it is `not-allowed`; it is never hovered or pressed. A wrong value is styled with `:user-invalid` (the `validity` property). Inside a `form`, rf-app-kit sets `validity` after every change. Outside a form, a widget with `required` whose `validity` you set yourself follows its value from then on: it is `valid` as soon as it is checked or has a value, and `user-invalid` when it is empty again.

**What CSS reaches.** Most widgets are made of nodes. Each node is a **part** with a type name (`slider-thumb`) or a class (`.check-mark`). Every [CSS property](css.md#properties) works on every part:

- layout and size;
- `background-color` and the gradient, `border-*`, `border-radius`, `box-shadow`, `opacity`, `transform`;
- transitions and animations;
- all text properties: `font-family`, `font-size`, `font-weight`, `font-style`, `color`, `letter-spacing`, `line-height`.

Text properties are inherited. A font set on the widget, or on the root, reaches its labels, its popup and its tooltip.

Two widgets paint in code: `data-grid` and `code-editor`. They take the CSS font and `color` of their node and the box properties of their node. The rest is CSS variables.

The part names are a public interface: they do not change. A part has two spellings in a stylesheet:

- its type name or class, as in the tables below: `slider-thumb`, `.check-mark`;
- `widget::part(name)`: `slider::part(thumb)`, `checkbox::part(mark)`. The name is the type name or the class without its first word. A part with a class has both names: `number-field::part(arrow)` and `number-field::part(dec)`. An icon without a class is `part(icon)`.

A `::part()` rule wins over a rule with the type name or the class, whatever their specificity, as for [components](components.md#scoped-style). In a `::part()` selector, a state is a state of the widget: `checkbox:checked::part(box)`. For a state of the part itself (`tree-row.open`), or of a node between the widget and the part, use the type name.

**Icons and room.** Every icon part is a slot of `--rf-icon-size` (`1em` by default): the picture is fitted into it, so a large SVG never makes a control larger. The fixed parts of a field (icons, arrows, buttons) keep their size, the text part gets narrower and ends with an ellipsis, and no two parts lie on each other. See [icon slots](skinning.md#icons).

The tables below list the parts per widget. The columns are:

- **parts**: the selectors;
- **states**: what a selector can add;
- **icons**: the icon parts with their built-in picture. The `icon` property replaces each one;
- **metrics and variables**: what a skin sets with a property of the widget or a variable. "All CSS" means that rules on the parts are enough;
- **fixed in code**: what a skin cannot change.

### Widgets made of nodes

| widget | parts | states | icons | metrics and variables | fixed in code |
|---|---|---|---|---|---|
| `button` | `button` (the default look styles it only inside a toolbar. the skins style it) | `:hover`, `:active`, `:focus-visible`, `:disabled`, `:checked` (with `group`) | your own `svg` children | all CSS | nothing |
| `select` | `select`, `select-text`, `.select-arrow`. the list is a `popup` | `:hover`, `:focus`, `:focus-visible`, `:disabled`, `.open` | `.select-arrow` (`rf-down`) | all CSS. the list is at least as wide as the select | the order of the parts |
| popups (lists of select and combo-box, menus, the color picker, the calendar) | `popup` (classes `.color-popup`, `.combo-popup`, `.calendar-popup`), `popup-item`, `popup-text`, `popup-separator`, `.popup-check`, `.popup-icon`, `.popup-shortcut` | `popup-item:hover`, `.highlight`, `:disabled` | `.popup-check` (`rf-check`) | `--rf-popup-gap`, `--rf-popup-shadow` | placed next to the owner, inside the window |
| `menu-bar`, `menu`, `context-menu` | `menu-bar`, `menu`, `menu-title`. the items are `popup-item` rows | `menu:hover`, `.open` | none | all CSS | nothing |
| `checkbox` | `checkbox`, `check-box`, `.check-mark`, `check-label` | `:hover`, `:focus-visible`, `:checked`, `:disabled`, `.mixed` | `.check-mark` (`rf-check`) | all CSS (the default look shows the mark with `opacity`) | nothing |
| `toggle` | `toggle`, `toggle-track`, `toggle-knob`, `check-label` | `:hover`, `:focus-visible`, `:checked`, `:disabled` | none | all CSS. move the knob with `toggle:checked toggle-knob { left: ... }` | nothing |
| `radio`, `radio-group` | `radio-group`, `radio`, `radio-circle`, `radio-dot`, `radio-label` | `:hover`, `:focus`, `:focus-visible`, `:checked`, `:disabled` | none (the dot is a box) | all CSS | nothing |
| `segmented` | `segmented`, `segment`, `segmented-thumb` | `segment:hover`, `:checked`, `:focus-visible`, `:disabled`; classes `scrolls`, `more-left`, `more-right` on a control that scrolls | your own `svg` children | all CSS. the thumb's `left` and `right` follow the chosen segment; classes `forward`, `backward`, `lifted`, `dragging` on the thumb and `lensed` on a segment (the lens) | the thumb is behind the segments |
| `slider` | `slider`, `slider-track`, `slider-fill`, `slider-rail`, `slider-thumb` | `:hover`, `:active`, `:focus`, `:focus-visible`, `:disabled`, `.mixed` | none | all CSS. `slider-rail { right: <thumb width> }`. `--rf-slider-halo`, `--rf-slider-halo-active`, `--rf-slider-thumb-hover`, `--rf-slider-thumb-shadow` | horizontal only. fill and thumb are placed in percent |
| `number-field` | `number-field`, `number-label`, `number-value`, `number-arrow` (`.dec`, `.inc`), `number-editor` | `:hover`, `:focus`, `:disabled`, `.editing` | `number-arrow.dec > svg` (`rf-left`), `number-arrow.inc > svg` (`rf-right`) | all CSS | the arrows have their own room at the ends |
| `color-picker` | `color-picker`, `color-swatch`. in the popup `.color-main`, `color-sv`, `color-hue`, `color-cursor` (`.sv`, `.hue`), `.color-bottom`, `.color-preview`, `color-hex` | `:hover`, `:focus-visible`, `.open`, `.mixed` | none | all CSS (sizes of `color-sv` and `color-hue` too). `--rf-color-cursor`, `--rf-color-cursor-shadow` | the colors of the square and the strip are the picked color |
| `combo-box` | `combo-box`, `combo-input`, `combo-arrow`. the list is a `popup.combo-popup` | `:hover`, `.open`, `:disabled` | `combo-arrow` (`rf-down`) | all CSS | nothing |
| `date-picker` | `date-picker`, `date-input`, `date-button`. in the popup `.calendar-header`, `calendar-nav` (`.prev`, `.next`), `.calendar-title`, `.calendar-grid`, `.calendar-weekday`, `.calendar-week`, `calendar-day`, `calendar-today` | `:hover`, `.open`. `calendar-day:hover`, `.today`, `.selected`, `.cursor`, `.outside`, `:disabled` | `date-button` (`rf-calendar`), `calendar-nav.prev` (`rf-left`), `calendar-nav.next` (`rf-right`) | all CSS | seven days per row |
| `time-picker` | `time-picker`, `time-segment` (`.hour`, `.minute`, `.second`, `.ampm`), `time-separator` | `:hover`, `time-picker:focus`, `time-segment.focused` (the segment with the focus) | none | all CSS | nothing |
| `search-field` | `search-field`, `search-icon`, `search-input`, `search-clear` | `.focused`, `search-clear:hover` | `search-icon` (`rf-search`), `search-clear > svg` (`rf-close`) | all CSS | nothing |
| `password-field` | `password-field`, `password-input`, `password-toggle` | `.focused`, `password-toggle:checked` | `password-toggle > svg` (`rf-eye`. `rf-eye-slash` while shown) | all CSS | nothing |
| `progress`, `spinner` | `progress`, `progress-fill`. `spinner` | `.indeterminate` | `spinner` (`rf-spinner`) | all CSS. the speed is the `animation` of the rule | the fill's width is the value in percent |
| `tooltip` | `tooltip` and the `text` in it | none | none | `--rf-tooltip-delay`, `--rf-tooltip-gap`, `--rf-tooltip-shadow` | nothing |
| `toolbar` | `toolbar`, your `button`s, `toolbar-separator`, `toolbar-overflow` | `.vertical`, `[orientation=vertical]`. `button:checked`. `toolbar-overflow.open` | `toolbar-overflow > svg` (`rf-more`), `.popup-icon` in its menu | all CSS | what does not fit goes into the overflow menu |
| `tabs` | `tabs`, `tab`, `tab-strip`, `tab-list`, `tab-button`, `tab-title`, `tab-icon`, `tab-close`, `tab-indicator`, `tab-scroll` (`.left`, `.right`) | `tab-button:hover`, `:focus`, `:focus-visible`, `.active`. `tab-scroll.off` | `tab-close` (`rf-close`), `tab-scroll.left > svg` (`rf-left`), `tab-scroll.right > svg` (`rf-right`) | all CSS. the indicator's `left` and `right` follow the active tab; classes `forward`, `backward`, `lifted`, `dragging` on the indicator and `lensed` on a tab (the lens) | the indicator is in front of the tabs |
| `accordion` | `accordion`, `accordion-section`, `accordion-header`, `accordion-arrow`, `accordion-title`, `accordion-body` | `accordion-section.closed`. `accordion-header:hover` | `accordion-arrow` (`rf-down`, turned by the default look when closed) | all CSS. the slide is the `transition` of `accordion-body` | nothing |
| `breadcrumbs` | `breadcrumbs`, `crumb`, `crumb-separator` (`.more`), `crumb-more` | `crumb:hover`, `:focus`, `.current`. `crumb-more.open` | `crumb-separator` (`rf-right`) | all CSS | crumbs that do not fit go into the `crumb-more` menu |
| `time-ruler` | `time-ruler`, `ruler-ticks`, `ruler-tick` (`.major`), `ruler-label`, `ruler-badge` | none | none | all CSS. `time-ruler { label-room: 64. tick-room: 7 }` | ticks are placed in percent |
| `dialog` | `dialog`, `dialog::backdrop`, `dialog-header`, `dialog-title`, `dialog-close`, `dialog-message`, `dialog-buttons`, `dialog-button`, `.dialog-input`, `.dialog-icon` | `.open`, `.closing`, `.modal`. `dialog-button[default]`, `:focus`, `:focus-visible` | `dialog-close` (`rf-close`) | all CSS. `--rf-dialog-close-time`, `--rf-dialog-shadow`, `--rf-backdrop` | a modal dialog is in the middle of the window |
| toasts | `toast-stack`, `toast` (`.info`, `.success`, `.warning`, `.error`), `.toast-icon`, `toast-text`, `toast-action`, `toast-close` | `.closing` | `.toast-icon` (`rf-info`, `rf-ok`, `rf-warn`, `rf-error`), `toast-close` (`rf-close`) | all CSS. `--rf-toast-close-time`, `--rf-toast-shadow` | at most 5 show |
| `tree-view` | `tree-view`, `tree-body`, `tree-row`, `tree-indent`, `tree-guide`, `tree-twirl`, `tree-icon`, `tree-label`, `tree-match`, `tree-toggle`, `tree-drop-line` (`.before`, `.after`), `tree-rename`. with columns `tree-columns`, `tree-column`, `.tree-column-arrow`, `tree-column-grip`, `tree-cell` | `tree-row:hover`, `.selected`, `.active`, `.open`, `.leaf`, `.odd`, `.drop-into`, `.loading`, the item's kind. `tree-toggle.off`. `tree-column[order=asc]`, `[order=desc]` | `tree-twirl` (`rf-right`. `rf-down` in `tree-row.open`), `tree-toggle` (the model's icons), `tree-icon` (the model's icons), `.tree-column-arrow` (`rf-up`, `rf-down`) | `tree-view { row-height: 20. indent: 16 }` (an attribute wins). all CSS on the parts | every row has one height. rows are placed with `top` |
| `property-grid` | `property-grid`, `prop-search`, `prop-category`, `prop-title`, `.prop-twirl`, `prop-body` (`.nested`), `prop-row` (`.group`, `.read-only`), `prop-label`, `prop-cells`, `.prop-input`, `.prop-browse`. the editors are the widgets above | `.closed`, `.mixed`. `prop-category:focus` | `.prop-twirl` (`rf-down`, turned when closed) | all CSS (the row height is `prop-row { height }`) | which editor a field kind gets |
| dock | `dock`, `dock-split`, `dock-area`, `dock-panel`, `dock-tabs`, `dock-tab`, `dock-max`, `dock-handle`. while dragging `.dock-ghost`, `.dock-drop`. `.dock-enter` | `dock-tab:hover`, `.active`. `dock-area.maximized`. `dock-handle:hover`, `:active` | none (`dock-max` is a box) | all CSS (the handle's thickness is its `flex-basis`). `--rf-dock-ghost-offset` | nothing. The default look has no rules for the dock: the skins and the app style it |

Scroll bars of every scroll container (`tree-view`, `property-grid`, popups): the variables `--rf-scrollbar-color`, `--rf-scrollbar-size`, `--rf-scrollbar-radius`, and for the pointer over the bar or holding it `--rf-scrollbar-hover-size`, `--rf-scrollbar-hover-color`, `--rf-scrollbar-active-color`, `--rf-scrollbar-track-color` ([skinning](skinning.md#scroll-bars)). The `tab-list` has no bar (`--rf-scrollbar-size: 0`): its arrows and the wheel scroll it.

### Widgets that paint in code

| widget | CSS on the node | variables (see [Skinning widgets](skinning.md#native-widgets)) | icons | fixed in code |
|---|---|---|---|---|
| `data-grid` | the font, `color`, the box. The cell editor is a node: `.grid-editor` | colors of cells, header, lines, stripes, selection (`--rf-grid-*`). `--rf-grid-selection-radius`. `--rf-grid-row-height`, `--rf-grid-header-height`, `--rf-grid-cell-padding`, `--rf-grid-check-size`, `--rf-grid-check-radius`, `--rf-grid-header-font-weight`. scroll bars `--rf-grid-scrollbar-*` | `--rf-grid-icon-check`, `--rf-grid-icon-sort-asc`, `--rf-grid-icon-sort-desc`, `--rf-grid-icon-group-open`, `--rf-grid-icon-group-closed` | cell lines are 1 px. the active cell's outline is 2 px. the smaller font of row numbers is 1 px less |
| `terminal` | the font (`font-family`, `font-size`), `padding`, the box. Its cells are nodes inside it: `.term-grid`, `.term-row`, `.term-cursor`, `.term-scrollbar`, `.term-thumb` | `--rf-term-bg`, `--rf-term-fg`, `--rf-term-cursor`, `--rf-term-cursor-text`, `--rf-term-selection-bg`, `--rf-term-selection-fg`, `--rf-term-ansi-0` .. `--rf-term-ansi-15`, `--rf-term-font-family`, `--rf-term-font-size` (points), `--rf-term-cursor-style`, `--rf-term-scrollbar`, `--rf-term-scrollbar-width` | none | 256-color and truecolor values. box drawing and underline shapes. the cell size from the font ([terminal.md](terminal.md#css)) |
| `code-editor` | the font (`font-family`, `font-size`), the box | every color is a `--rf-code-*` variable. columns `--rf-code-marker-width`, `--rf-code-fold-width`, `--rf-code-change-width`. `--rf-code-scrollbar-size`, `--rf-code-scrollbar-radius`, `--rf-code-popup-radius` | `--rf-code-icon-fold-open`, `--rf-code-icon-fold-closed` | marker shapes (breakpoints, bookmarks). the minimap's width. squiggles |

Theme variables the default look reads (all have fallbacks): `--rf-accent`, `--rf-accent-fg`, `--rf-field`, `--rf-line`, `--rf-fg`, `--rf-muted`, `--rf-button`, `--rf-button-hover`, `--rf-header`, `--rf-panel`, `--rf-popup`, `--rf-tooltip`, `--rf-tooltip-fg`, `--rf-slider-track`, `--rf-slider-thumb`, `--rf-backdrop` (behind modal dialogs), `--rf-ok`, `--rf-warn`, `--rf-danger` (toasts), `--rf-tab-hover`, `--rf-tab-indicator`, `--rf-progress-track`, `--rf-selection`, `--rf-selection-fg`, `--rf-tree-odd`, `--rf-tree-hover`, `--rf-tree-active`, `--rf-tree-icon`, `--rf-tree-guide`, `--rf-tree-match`.

Popups, tooltips and dialogs are in the **top layer** (the core property `top-layer`, as browsers show popovers and modal dialogs): drawn above everything else, placed against the window, not clipped or moved by the nodes they lie in, and hit by the pointer first; the newest one is on top. They stay near their widget in the tree: a popup goes into the nearest plain box at or above its widget (not into a widget that keeps its own children, like a select or a toolbar, and not into text). So a skin or theme scoped to a part of the page (`.panel select`, `.panel popup-item`, variables, `dark` or `light` on a node) styles them as if they were in place. The actions of a node in the top layer go to its own handlers, then to the root's (a click on a list does not reach its select). A widget of a sandboxed document whose policy keeps popups inside gets its popup in the document's container instead. An open popup has the keyboard focus and gives it back when it closes. A press outside, or Escape, closes it.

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
      <dock-area><dock-panel id="editor" title="Editor"><text>fn main() &#123;&#125;</text></dock-panel></dock-area>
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
| `dock-panel` | your content. `title`, `title-key`, `hide-tab` (no tab strip while it is alone), `header-slot` (the id of a node inside the panel: the dock moves it into the tab strip, right of the tabs and before the maximize button, while the panel is the active one; use it for a small select or button that needs no row of its own) |
| `dock-float` | a floating group over the dock, after the docked part: `left`, `top`, `width` and `height` in pixels from the dock's corner. It holds one `dock-area` or `dock-split` |

- `size="220"` is a fixed size in pixels along the parent split. Without it the item shares the free space. (`size` becomes `flex-basis` and `flex-grow: 0`.)
- Give every panel an `id`. Saved layouts name panels by `id`, then `title-key`, then `title`.
- `Dock::attach(&mut ui, dock_node)` adds the tab strips (`dock-tabs` with one `dock-tab` per panel and a `dock-max` button) and the bars between children (`dock-handle`).
- Route every action to `dock.handle(&mut ui, &action)` first. It returns true for its own actions (`dock:tab`, `dock:resize`, `dock:max`). Dragging a tab onto the edge of an area splits it, onto the middle adds a tab.
- A panel node is moved, never rebuilt. Everything inside keeps its state.
- A tab dropped with Shift held floats its panel at the pointer, in a `dock-float` over the dock. Drag the empty part of a floating tab strip to move the group; its tabs dock again like any other tab, and a group whose last panel leaves goes away. Floating groups never maximize.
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
| `float_panel(&mut ui, panel, Rect)`, `floats(&ui)`, `float_of(&ui, node)` | float a panel in a new group (kept inside the dock), list the groups, find a node's group |
| `float_rect(&ui, float)`, `set_float_rect(&mut ui, float, Rect)` | where a group is and how large |
| `save(&ui) -> String`, `restore(&mut ui, &str)` | the layout as text |
| `min_size` | the smallest size a handle drag leaves to a neighbour (default 40) |

A saved layout is one line: `row(150:[files,search] col([editor] 90:[log]))`.
`row(...)` and `col(...)` are splits, `[a,b]` is an area with panels `a` and `b`, `@1` after it shows the second tab, `150:` is a fixed size, `*2:` a share of the free space. Floating groups come after the docked part: `float(40,60,320,240 [console])` is a group at x 40, y 60, 320 x 240 pixels large. To keep the layout from one run to the next, put the text in an `rf_app::SavedState` ([the app lifecycle](app-lifecycle.md#window-places-and-dock-layouts)).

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
