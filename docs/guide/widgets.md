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

Style it with CSS: `property-grid`, `prop-search`, `prop-category` (class `closed`) with `.prop-twirl` and `prop-title`, `prop-body` (classes `closed`, `nested`), `prop-row` (classes `group`, `closed`, `inline`, `read-only`, `mixed`), `prop-label`, `prop-cells`, `.prop-input`, `.prop-browse`. An editor that shows "—" has the class `mixed`. The menu texts have the language keys `property.copy`, `property.paste`, `property.reset`, and the search box `property.search`.

## data-grid

A table for a lot of data, in the class of a spreadsheet: virtual in both directions, with a sticky header, frozen columns, cell selection, editing in place, sorting, and copy and paste. It has its own page: [data-grid.md](data-grid.md).

```html
<box style="flex-direction: column; height: 200">
  <data-grid id="table" frozen-columns="1" footer on-change="table.edit" style="flex-grow: 1"/>
</box>
```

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
| property-grid | `property-grid`, `prop-category`, `prop-title`, `prop-body`, `prop-row`, `prop-label`, `prop-cells`, `prop-search` |
| time-ruler | `time-ruler`, `ruler-ticks`, `ruler-tick` (`.major`), `ruler-label`, `ruler-badge` |

Theme variables the default look reads (all have fallbacks): `--accent`, `--accent-fg`, `--field`, `--line`, `--fg`, `--muted`, `--button`, `--button-hover`, `--header`, `--panel`, `--popup`, `--tooltip`, `--tooltip-fg`, `--slider-track`, `--slider-thumb`.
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
