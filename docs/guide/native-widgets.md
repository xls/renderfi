# Native widgets

Most widgets are boxes and CSS (see [widgets.md](widgets.md) and "A custom widget type" in the [cookbook](cookbook.md)). Some are too much for that: a spreadsheet with a million cells, a code editor with its own text engine, an oscilloscope, a piano roll. Write those as a **native widget**: one node whose measuring, painting, input and accessibility are your code, in Rust, C or C++.

For a control made of a few styled parts (a stepper, a rating), write a composite widget instead: see "Markup, composite or native?" in [widgets.md](widgets.md).

Step by step, with a widget that follows every CSS feature (Rust and C++): [How to make a CSS-aware native widget](howto-css-aware-native-widget.md).

For a large native widget in a real app (a 3D view with a gizmo, picking and undo), see [Building custom widgets: the modeler as an example](custom-widgets-modeler.md).

A native widget is still a normal node:

- markup uses it by name, with typed properties: `<node-graph zoom="1.5"/>`;
- CSS sizes and styles it (flex and grid children, `opacity`, `border-radius`, `transform`, `:hover`, `:focus`);
- data bindings and `set` from any thread change its properties;
- it takes part in z-order, clipping, hit testing, focus and Tab order, tooltips and the accessibility tree;
- what it tells the app comes out of `ui.input` as actions, like every other widget.

## The rules

1. **Local coordinates.** Painting, events and accessibility bounds use logical pixels from the top left of the node's content box. Scrolling and CSS transforms above the node are already undone.
2. **Paint is cached.** `paint` runs once; its commands are kept and reused until the widget asks for a repaint, or its size, pixel scale, opacity, inherited text style, CSS variables or properties change. A frame shows the kept commands in place, as one command, without copying them. A widget that only moved (a scrolling container) is shown at another offset, not painted again. An idle widget costs nothing. Do not count on one `paint` per frame.
3. **Measure is cached** the same way, until a property with the layout flag changes or the widget asks for a new layout. CSS `width` and `height` win over the measured size.
4. **Ask, do not change.** A widget never changes the UI while it runs. It asks through its context (repaint, layout, focus, a property change, an action for the app) and the engine does it when the callback returns.
5. **One thread.** Widget instances live on the UI's owner thread and every callback runs there. Other threads reach a widget through properties (`Remote`, `Transaction`, `DataSender`, `rfSetProperty`): the change lands at the next `update` and arrives as "properties changed".
6. **Paint only what shows.** A grid with a million cells paints the cells in view, and describes the cells in view to screen readers.

## What the engine does for every widget

A widget made of nodes (a button, a list) gets the rules of the engine for free. A native widget paints its own content, but it is a node too, so the engine applies the same rules to it **before the widget sees an event**. A widget cannot forget a rule, and it must not write one again. A new rule of the engine reaches every native widget on the same day.

| rule | the engine does | the widget gives |
|---|---|---|
| `disabled`, `inert`, a modal that is open in front | the widget gets no pointer, wheel, key, text, drop or paste, no edit command and no focus. CSS dims it (`:disabled`) and sets the cursor (`cursor: not-allowed`). Screen readers hear "disabled" | nothing. `cx.is_disabled()` says so in `paint`, to leave out what only a live widget shows (a caret) |
| `pointer-events: none` | the pointer goes to what is behind | nothing |
| Tab and the focus | a press gives the focus to a widget that Tab stops at (`focusable`, or an `on-click` or `on-key` handler), with any mouse button. Tab reaches it and leaves it. The widget is painted again when it gets or loses the focus | the type default `focusable: true`. No `cx.focus()` on a press, no repaint on `FocusIn` and `FocusOut` |
| the focus ring | `:focus-visible` matches the node when the focus came from the keyboard: CSS draws a ring around the node | for a ring around a part (the active cell): `cx.focus_ring(painter, rect, radius)` in `paint`. It draws the skin's ring (`--rf-focus-ring`, else `--rf-accent`; `--rf-focus-ring-width`, else 2) only while the focus shows |
| the edit keys | copy, cut, paste, select all, undo and redo come as `command`, from the keys of the platform (Ctrl+C, Cmd+C, Ctrl+Insert ...), the edit menu and screen readers | `command`, for a widget that edits. No key table |
| selection and copy | `user-select` decides whether the user may select. The engine starts the selection on a press, joins it with the text selection around the widget, paints it (`::selection`) and copies it: Ctrl+C, the edit menu, Select All, the primary selection on Linux, `Ui::copy_selection` | `selectable` (what it offers) and `copy` (the content) |
| the cursor | the node's `cursor`; the text cursor over text the user can select | `cursor(x, y)`, only where a part needs another one |
| drops | `on-drop` and `drop-accept` on the node make it a drop target, with `:drop-target` and the actions of any node | nothing. `Event::DropOver` says where the drag is, to show where a drop would land |
| popups in the top layer | a widget's drawing is cut at its box. rf-widgets makes a popup as nodes in the top layer, places it, keeps it in the window and gives the widget the click on a row | a description of the popup (`rf_widgets::overlay::OverlaySpec`): see [Popups in the top layer](#popups-in-the-top-layer). No drawing of a popup in `paint` |
| screen readers | the node is in the tree with its `role`, its name (`label`) and its states | a `role` and a `label` default, and the parts inside in `access` |

The checklist test runs every native widget type through these rules: see [The checklist](#the-checklist).

### Selection and copy

A widget says what it offers, with `selectable`:

| `Selectable` | for | what happens |
|---|---|---|
| `None` (the default) | a widget with nothing to copy | nothing |
| `Whole` | a formula, a chip, a picture with a meaning | it is one unit in the text selection, like an image in text. Where `user-select` allows it, a press selects it, a drag over the text around it takes it, and Select All takes it. `copy` is asked with the range `0..1` |
| `Text(text)` | a widget that shows text of its own | the user selects ranges of it like the text of a text node. `select_at(cx, x, y)` gives the byte offset at a point, `select_rects(cx, start, end)` the rectangles of a range (the engine paints them). `copy` gives the bytes of the range by default |
| `Own` | an editor, a grid of cells | the widget keeps its own selection, like a text field: `user-select` does not apply. `copy` is asked with `0..0` and gives the selected part |

`user-select` is opt-in, as for text: with nothing set (or `none`) a press on a `Whole` or `Text` widget selects nothing, and with `text` or `all` on the node or above it (the HTML preset sets `text` on `:root`) it does. See "Selecting text" in [css.md](css.md).

`math` is selected as a whole. This is all its code for selection and copy:

```rust
// from: crates/rf-math/src/widget.rs#select
    /// A formula is selected as a whole, like an image in text. The
    /// engine does it: `user-select` decides whether a press selects, the
    /// selection joins that of the text around the formula, and the
    /// engine paints it and copies it. An editable formula keeps a
    /// selection of its own.
    fn selectable(&self) -> Selectable<'_> {
        if self.live.is_some() { Selectable::Own } else { Selectable::Whole }
    }

    /// For the clipboard: the source as text, MathML as HTML (with
    /// `editable`: the selection, its linear form as text).
    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        if self.live.is_some() { self.selection_clip() } else { Some(self.clip()) }
    }
```

A widget with a selection of its own says `Own` and gives the selected part in `copy` (the text view of [Text](#text) does). Ctrl+C then works with no more code. A widget that also cuts, pastes or undoes handles `command`: copy and cut call `cx.copy_to_clipboard(text)` (or `cx.copy_clip(clip)` with HTML next to the text), paste calls `cx.request_paste()` and the text comes to `paste`. When the app serves the clipboard keys itself (`ui.set_clipboard_keys(false)`), these calls do nothing: the widget only sends its events.

### The checklist

`rf_testkit::check_native_widgets` runs **every native widget type of a `Ui`** through the same checks. A type that breaks a rule gives a problem text that names the type, the rule and what to do. Put the test next to the widget: a new widget type in the `Ui` is checked from then on, also when nobody adds a case for it.

```rust
// from: crates/renderfi/tests/guide.rs#checklist
/// The checklist for the widget of native-widgets.md: every native widget
/// type the UI has is run through the rules of the engine. The case gives
/// the markup; the element with `id="w"` is checked.
#[test]
fn the_level_meter_keeps_the_rules_of_native_widgets() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        guide_native::register(&mut ui);
        Box::new(ui)
    };
    let cases = [NativeCase::new("level-meter").markup(r#"<level-meter id="w" value="0.4"/>"#)];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
```

| rule | what is checked |
|---|---|
| `ScreenReader` | the node, or a part it describes in `access`, has a role and a name |
| `Tab` | a widget that takes the focus is reached by Tab |
| `TabOut` | Tab and Shift+Tab leave the widget: it does not use the Tab key |
| `FocusRing` | with the focus from the keyboard the picture is another one (`cx.focus_ring`, or a `:focus-visible` rule) |
| `Disabled` | with `disabled`, with `inert` and with `pointer-events: none` no input reaches the widget (`ui.native_stats(node).inputs`), no action comes out and nothing reaches the clipboard. The cursor of `:disabled` shows. Screen readers hear "disabled" |
| `UserSelect` | a widget that is selected by `user-select` is not selected without it or with `none`, and is selected with `text` |
| `Copy` | Ctrl+C and the Copy command give what the widget offers. A widget that offers nothing puts nothing on the clipboard. No widget uses the clipboard when the app serves the clipboard keys |
| `Cursor` | `cursor` gives a CSS cursor keyword, and none with `pointer-events: none` |

A `NativeCase` gives a type its markup (`markup`), its data (`setup`) and the rules that do not hold for it, with the reason (`skip`): the code editor keeps the Tab key, because Tab indents. `rf_testkit::widget_cases()` has the cases of the native widgets of rf-widgets, for an app that installs them. A widget made with `rfRegisterType` is checked the same way (`crates/rf-capi/src/native_contract_tests.rs`). The checklist itself is the crate `rf-contract`. The C API runs it too: `rfCheckNativeWidgets` checks widget types of any language. Its setup callback registers the types in each new context, as the app does. A script host runs it on its script widgets and shows the problems in the editor, at the lines of the class (see [help for native widgets](scripting.md#help-for-native-widgets)).

The engine's native widgets each have this test: `math`, `chart`, `markdown`, the node graph and its minimap, the code editor, the data grid, the carousel, the views of the profiler, the 3D view of the modeler and the widgets of the showcase and the mixer.

## Rust

Implement `renderfi::native::NativeWidget`. Only `paint` is required.

```rust
// from: crates/renderfi/examples/guide_native.rs#widget
/// `<level-meter value="0.4"/>`: a bar the user drags; arrow keys move it.
pub struct LevelMeter {
    value: f32,
    value_atom: Atom,
    dragging: bool,
}

impl LevelMeter {
    fn set(&mut self, cx: &mut WidgetCx, value: f32) {
        self.value = value.clamp(0.0, 1.0);
        cx.set("value", self.value as f64); // the property follows: bindings and CSS see it
        cx.emit("level.changed", format!("{}", self.value)); // an action for the app
        cx.request_repaint();
    }
}

impl NativeWidget for LevelMeter {
    /// The size when CSS gives none.
    fn measure(&mut self, cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        let label = cx.text_layout("100%", &cx.text_style(), None);
        Some(Size::new(160.0, label.height() + 8.0))
    }

    /// Local coordinates: (0, 0) is the top left of the content box.
    /// Called only when something changed; the result is kept.
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        let accent = cx.color_var("--rf-accent", 0xFF4A_8CFF); // the theme's color
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), 4.0, cx.color_var("--rf-field", 0xFF1B_1D21));
        p.push_clip(Rect::new(0.0, 0.0, s.width, s.height), 4.0);
        p.gradient_rect(Rect::new(0.0, 0.0, s.width * self.value, s.height), 0.0, accent, 0xFF20_4080);
        p.pop_clip();
        p.text(&format!("{:.0}%", self.value * 100.0), &cx.text_style(), 6.0, 4.0);
        // the skin's focus ring, drawn only while the focus shows (it came
        // from the keyboard); the engine paints the widget again when the
        // focus moves
        cx.focus_ring(p, Rect::new(0.0, 0.0, s.width, s.height), 4.0);
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            // a used press captures the pointer: moves arrive until the release
            Event::PointerDown { x, button: PointerButton::Primary, .. } => {
                self.dragging = true;
                self.set(cx, x / cx.size().width);
                Handled::Yes
            }
            Event::PointerMove { x, .. } if self.dragging => {
                self.set(cx, x / cx.size().width);
                Handled::Yes
            }
            Event::PointerUp { .. } => {
                self.dragging = false;
                Handled::Yes
            }
            Event::Key { key: Key::Right, pressed: true, .. } => {
                self.set(cx, self.value + 0.05);
                Handled::Yes
            }
            Event::Key { key: Key::Left, pressed: true, .. } => {
                self.set(cx, self.value - 0.05);
                Handled::Yes
            }
            // Tab, the wheel, the focus on a press, the edit keys, no input
            // while disabled: the engine does these for every widget
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        Some("ew-resize")
    }

    /// Markup, bindings, `ui.set` and other threads change properties.
    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.value_atom) {
            self.value = cx.prop_f32("value");
        }
    }

    /// What a screen reader sees inside the node.
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        b.begin(1, "slider", "Level", Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.0}%", self.value * 100.0));
        b.end();
    }
}
```

Register the type with a factory. The factory makes one instance per node and may read the node's properties; the instance is dropped when the node is destroyed.

```rust
// from: crates/renderfi/examples/guide_native.rs#register
/// Register the type once per `Ui`: its new properties, new defaults for
/// properties it has from `box`, and how to make the widget of a node.
pub fn register(ui: &mut Ui) {
    let props = vec![prop("value", Kind::Float, 0.0)];
    let defaults = [("focusable", Value::Bool(true))];
    ui.register_native("level-meter", "box", props, &defaults, |cx| {
        Box::new(LevelMeter { value: cx.prop_f32("value"), value_atom: cx.atom("value"), dragging: false })
    })
    .expect("level-meter");
}

const PAGE: &str = r##"
<box class="app">
  <text class="title">Input level</text>
  <box class="row">
    <text>Left</text>
    <level-meter id="left" value="0.4" style="flex-grow: 1"/>
  </box>
  <box class="row">
    <text>Right</text>
    <level-meter id="right" value={mix.right} style="width: 200; height: 30; font-size: 15"/>
  </box>
</box>"##;
```

Use it like any node. Input goes in, actions come out:

```rust
// from: crates/renderfi/examples/guide_native.rs#use
/// The widget in a page: drag it, use the keyboard, change it from the app.
pub fn level_meter() -> Vec<String> {
    let mut ui = common::base_ui();
    register(&mut ui);
    let root = ui.load_markup(PAGE).expect("markup");
    ui.set_root(root).unwrap();
    ui.set_data("mix.right", 0.6); // a binding is a property change: the widget hears it
    ui.update(360.0, 140.0);

    // a press in the middle of the left meter, a drag to three quarters
    let r = ui.layout(ui.find("left").unwrap()).unwrap().rect;
    let at = |part: f32| (r.x + r.width * part, r.y + r.height * 0.5);
    let mut actions = Vec::new();
    let ((x0, y), (x1, _)) = (at(0.5), at(0.75));
    actions.extend(ui.input(Input::PointerMove { x: x0, y }));
    actions.extend(ui.input(Input::PointerDown { x: x0, y, button: PointerButton::Primary, mods: Modifiers::default() }));
    actions.extend(ui.input(Input::PointerMove { x: x1, y: y + 60.0 })); // outside the box: still ours
    actions.extend(ui.input(Input::PointerUp { x: x1, y: y + 60.0, button: PointerButton::Primary }));
    // the press gave it the focus: keys go to the widget
    actions.extend(ui.input(Input::Key { key: Key::Right, pressed: true, mods: Modifiers::default() }));

    // what the widget sent: actions with event "emit" and a payload
    let sent: Vec<String> = actions.iter().filter(|a| a.event == "emit").map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect();
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/native.png", &renderfi::ImageOptions::new(360, 140)).expect("png");
    assert!(ui.take_warnings().is_empty());
    sent
}
```

Run it: `cargo run --release -p renderfi --example guide_native` (writes `out/guide/native.png`).

### The callbacks

| method | called | notes |
|---|---|---|
| `measure(cx, available) -> Option<Size>` | when layout needs the content size | `available` is the room offered: `f32::INFINITY` means as much as wanted. `None`: no size of its own. Used when the node has no children, or when the widget places them itself. |
| `paint(cx, painter)` | when the cached drawing is out of date | required |
| `event(cx, event) -> Handled` | input | see the events below |
| `cursor(x, y) -> Option<&str>` | the pointer is over the widget | a `cursor` keyword; `None` uses the node's `cursor` property |
| `props_changed(cx, changed)` | at `update`, when properties of the node changed | the widget is painted again after it |
| `command(cx, command) -> Handled` | an edit command: copy, cut, paste, select all, undo, redo | from the edit keys of the platform while the widget has the focus, the edit menu, a screen reader or `ui.edit_command`. A key whose command is not used comes as `Event::Key` after it |
| `paste(cx, text) -> Handled` | pasted text arrived (the answer to `cx.request_paste()`) | default: the same as typed text |
| `selectable() -> Selectable` | often: keep it cheap | what the widget offers for selection and copy (see [Selection and copy](#selection-and-copy)) |
| `select_at(cx, x, y) -> usize`, `select_rects(cx, start, end) -> Vec<Rect>` | for `Selectable::Text` | the byte offset at a point, and where a range is |
| `copy(cx, range) -> Option<Clip>` | the selection is copied or read | the text, and HTML when there is a richer form |
| `access(cx, builder)` | the accessibility tree is built | describe the parts inside (`begin`, `value`, `action`, `checked`, `selected`, `focused`, `end`; `table(rows, cols)` and `cell(row, col)` make them a table that counts the rows not in view, as the data grid does) |
| `inspect(cx, builder)` | only when a tool asks for the parts (never in a frame) | describe the parts inside for the inspector, `rf-inspect` and tests (see [Parts for tools](#parts-for-tools)). Default: the nodes of `access` |
| `set_region(cx, path, name, value) -> Result` | a tool changes a part's property | change the data as a user's edit does; `Err` says why not |
| `places_children() -> bool` | once, when the instance is made | `true`: the widget places its child nodes in `layout` (see [Children](#children)) |
| `layout(cx, size, children)` | the widget's layout is computed again | give each child a rectangle |
| `takes_text() -> bool` | when the instance is made, and after its properties change (`editable` on `math` turns it on) | `true`: the widget takes typed text (a code editor, a terminal). While it has the focus, `ui.takes_text()` is true: the app loop passes typed text to it, turns the input method on, and keys are not app shortcuts. Default `false`: a viewport, a graph or a chart, whose letter keys stay shortcuts |
| `baseline() -> Option<f32>` | the widget is a box inside a `text`, after `measure` | how far below the top of the content box the text's baseline goes (a formula, a chip with a label). `None`: the bottom of the box sits on the baseline, or what `vertical-align` says |
| `Drop` | the node was destroyed | |

### The context: `WidgetCx`

| read | |
|---|---|
| `prop(name)`, `prop_f32`, `prop_bool`, `prop_string`, `prop_color`, `prop_atom(atom)` | the node's properties (what was set, else the type's default) |
| `size()`, `pixel_scale()`, `time()`, `is_focused()` | content box size, device pixels per pixel, the UI clock, focus |
| `pixel_size(scale)` | the size in device pixels at which a frame shows the content box (its edges rounded as the GPU rounds them). Make a render target that the widget paints over its box this size: it shows 1:1, sharp at 125, 150 and 200 % |
| `focus_visible()`, `is_disabled()` | the focus shows (it came from the keyboard: CSS `:focus-visible`); the node is `disabled` or `inert` or below such a node |
| `focus_ring(painter, rect, radius) -> bool` | in `paint`: the skin's focus ring around a part, drawn only while the focus shows |
| `style()`, `text_style()` | the computed style: CSS `color`, `font-size`, `font-weight`, `font-family` |
| `var(name)`, `color_var(name, fallback)` | CSS variables in effect at the node: the theme |
| `vars_changed(&mut stamp)` | true when the variables at the node are not the ones the `VarsStamp` remembers. A widget that reads many variables keeps the parsed values and reads them again only then (`rf_widgets::skin::Kept` does it: see [skinning](skinning.md#a-native-widget-of-your-own)) |
| `text_layout(text, style, max_width)` | shaped text: see [Text](#text) |
| `fonts()`, `font(style)` | the UI's fonts (`rf_text::FontCollection`), and the font the engine uses for a text style: for a widget that places glyphs itself |
| `children()`, `measure_child(node, available)` | the child nodes, and the size one wants (in `measure` and `layout` of a widget that places its children) |
| `rect_of(node)` | the border box of a node below the widget, in local coordinates: where layout put it. The anchors of what the widget draws between its children (`None` in `measure` and `layout`) |
| `style_of(node)`, `var_of(node, name)`, `vars_changed_of(node, &mut stamp)` | the computed style and the CSS variables of another node: a child that carries the look of something the widget draws |
| `pointer_target()` | in pointer events: the node under the pointer (this node or one below it) |

| ask | |
|---|---|
| `request_repaint()` | paint again before the next frame |
| `request_layout()` | measure and lay out again |
| `request_frame()` | an `Event::Frame { time }` with the next frame (animation); ask again from that event to keep going. `ui.is_animating()` is true meanwhile. |
| `emit(name, payload)` | an action for the app: event `"emit"`, `Action::payload` |
| `fire(event, payload)` | the action of one of the node's handlers, as the engine's own editors send it: `fire("input", "insertText")` sends what `on-input` names, with the event `"input"` (also `beforeinput`, `selectionchange`, `change`). Nothing when the node has no such handler |
| `set(name, value)` | set a property of the node (a zoom level the user changed) |
| `set_on(node, name, value)` | set a property of another node: a child that is part of the widget, or a widget this one works with |
| `request_repaint_of(node)` | ask another native widget to paint again (one that shows what this widget holds) |
| `focus()`, `blur()`, `capture_pointer()`, `release_pointer()` | keyboard focus and pointer capture. A press focuses the widget by itself; `focus()` is for other moments (an inner editor closed). It is refused for a widget that takes no input |
| `copy_to_clipboard(text)`, `copy_clip(clip)`, `request_paste()`, `request_primary_paste()` | the clipboard, in `command`: the host does it after the event. They do nothing when the app serves the clipboard keys itself (`clipboard_keys()` is false) |
| `selection_changed()` | the widget's own selection changed (for the primary selection on Linux). Cheap: call it at every change |
| `set_ime_area(rect)`, `clear_ime_area()` | where the caret is, for the input method (see [Text](#text)) |

### The painter

| call | draws |
|---|---|
| `rect`, `rounded_rect`, `gradient_rect`, `border`, `shadow` | boxes; colors are straight alpha `0xAARRGGBB` |
| `text(str, style, x, y)`, `draw_text(layout, x, y, color)` | text shaped with the engine's fonts |
| `glyphs(color, [(font, glyph, x, y, size)])` | glyphs the widget placed itself, one draw command: what no text layout gives (the parts of a stretched bracket in `rf-math`, music, a symbol font) |
| `path(&Arc<Path>, fill, stroke)`, `fill(verbs, color)`, `stroke(verbs, color, width)`, `line(...)` | vector shapes. Keep the `Arc<Path>` between paints when the shape stays: backends cache shapes by path. |
| `stroke_path(&Arc<Path>, paint, StrokeStyle)` | a stroke with caps, joins and dashes. One path can hold many lines (a `MoveTo` starts each): a batch of lines is one draw command |
| `image(name, rect)` | an app image (`ui.set_image`) |
| `svg(src, rect, color)` | an SVG fitted into `rect`: a name given to `ui.add_svg`, or inline source. `color` is its `currentColor`. False when there is no such image. For icons a skin hands over in a CSS variable |
| `drawing(&Drawing, x, y)` | a canvas drawing ([drawing.md](drawing.md)) |
| `push_clip(rect, radius)` / `pop_clip()` | clip |
| `push_transform(matrix)`, `push_translate`, `push_scale` / `pop_transform()` | pan, zoom, rotate what is drawn next |

Moving and scaling through the painter cost nothing extra: rectangles and text are mapped as they are recorded. The output is ordinary display-list commands, so the CPU and the GPU renderer draw the same picture, and 100 000 rectangles are one GPU draw call.

### Events

| event | notes |
|---|---|
| `PointerDown { x, y, button, mods }` | return `Handled::Yes` to **capture** the pointer: moves and the release then arrive also outside the box, until all buttons are up. A widget that returns `Handled::No` (a picture, a video) keeps no drag: a finger that starts on it scrolls the page around it, as from any node. With `touch-action: pan-y` (or `pan-x`) on the widget, the scroll container around it takes that pan and the widget keeps the other one |
| `PointerMove { x, y, buttons, mods }`, `PointerUp`, `PointerEnter`, `PointerLeave` | |
| `Wheel { x, y, dx, dy, mods }` | `Handled::Yes` keeps the container from scrolling |
| `Key { key, pressed, mods }`, `Text(text)`, `ImePreedit(text)` | while the widget has the focus; an unused key goes on to the engine (Tab moves the focus, `on-key`). The edit keys come as `command` first |
| `FocusIn`, `FocusOut` | a press on the widget focuses it when the type is `focusable`. The engine paints the widget again: ask for no repaint |
| `DropOver { x, y }`, `DropLeave`, `Drop { x, y, mime, data }` | a drag from outside the window is over the widget, and its node takes it (`on-drop`, `drop-accept`). The app gets the `on-drop` action as for any node |
| `Frame { time }` | asked for with `request_frame` |
| `AccessAction { id, action }` | a screen reader (or `ui.access_action`) ran an action on a part |

A widget that takes no input (`disabled`, `inert`, outside an open modal) gets none of the pointer, wheel, key, text and drop events. A release (`PointerUp`), `PointerLeave` and `FocusOut` still come, so a drag that was running ends.

Turn the input method on while the focus takes text: `window.set_ime_allowed(ui.takes_text())`. It is true for an edited text field, a focused `contenteditable` node and a focused native widget whose `takes_text()` is `true`. A widget that types text must say so, else the app loop drops the typed text.

### From the app

- `ui.with_native::<T, _>(node, |widget, cx| ...)` runs code on the widget of a node: the way to hand it data that does not fit in properties (a graph, a table model).
- `ui.native_stats(node)` counts paints, measures and the input the widget got, for tests.
- `ui.native_types()` gives the names of the native widget types, `ui.native_selectable(node)` what a widget offers for selection: the checklist uses them.
- `ui.take_actions()` returns actions a widget made outside `ui.input` (during `update`, or from `with_native`).

### Children

A native widget may have normal child nodes. By default the engine lays them out by the node's own `display` (flex, grid, block) and paints them over the widget's drawing, and they get their own input. The widget's `measure` is then not used: the size comes from the children.

A widget can also **place its children itself**: a dock, a graph whose nodes are real subtrees, a masonry grid. Return `true` from `places_children` and give each child a rectangle in `layout`:

```rust
// from: crates/renderfi/examples/guide_native.rs#layout
/// `<masonry columns="2">`: each child goes under the shortest column.
pub struct Masonry;

impl Masonry {
    const GAP: f32 = 8.0;

    /// Walk the children for a content box `width` wide: `place` gets the
    /// rectangle of each one; returns the height used.
    fn flow(cx: &WidgetCx, width: f32, mut place: impl FnMut(usize, Rect)) -> f32 {
        let columns = (cx.prop_f32("columns") as usize).max(1);
        let w = (width - Self::GAP * (columns - 1) as f32) / columns as f32;
        let mut heights = vec![0.0f32; columns];
        for (i, &child) in cx.children().iter().enumerate() {
            // the size the child wants in a column: its CSS size, else its content
            let size = cx.measure_child(child, Size::new(w, f32::INFINITY));
            let c = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap();
            place(i, Rect::new(c as f32 * (w + Self::GAP), heights[c], w, size.height));
            heights[c] += size.height + Self::GAP;
        }
        heights.iter().fold(0.0f32, |a, h| a.max(h - Self::GAP))
    }
}

impl NativeWidget for Masonry {
    /// This widget places its child nodes itself.
    fn places_children(&self) -> bool {
        true
    }

    /// The height depends on the children: measure may ask them.
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let width = if available.width.is_finite() { available.width } else { 400.0 };
        Some(Size::new(width, Self::flow(cx, width, |_, _| {})))
    }

    /// Give every child a rectangle in local coordinates. The engine lays
    /// out what is inside each child for that size.
    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        Self::flow(cx, size.width, |i, rect| children.place(i, rect));
    }

    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
}
```

- `children.measure(index, available)` (or `cx.measure_child(node, available)`) is the border-box size a child wants in the room offered: its CSS `width` and `height` where set (percentages are of the room), else the size of its content. `f32::INFINITY` means as much as wanted, 0 as little as possible. Margins of the child are not used.
- `children.place(index, rect)` puts the child's border box at a rectangle in local coordinates. The size given wins over the child's CSS size. The engine then lays out what is inside the child for that size; painting, clipping, hit testing, focus order and accessibility follow, as for any node.
- `children.changed(index)` is true when the child, or a node inside it, changed since the widget last placed it (or it has no box yet). A widget with thousands of children keeps what it knows about each one and reads only these again.
- `children.place_clipped(index, rect, clip)` places it the same way and cuts it (with what is inside it) at `clip`, a rectangle in local coordinates: the rows of a table under its sticky header, the cells under frozen columns. Where the child is cut away, presses and the wheel go to the widget. A child cut away whole is not in the accessibility tree. The data grid's template cells are placed this way.
- A child that is not placed is hidden, like `display: none`. A `display: none` child measures as zero and stays hidden.
- In `access`, `b.embed(child)` puts the accessibility nodes of a child inside the node begun last (a widget inside a table cell). Children no node embeds come after the widget's own nodes.
- The wheel over a child goes to the native widget when the child does not use it and no scroll container is between them.
- `measure` is used for such a widget, and it may ask the children for their sizes. A size that depends on children is measured again in every layout pass; a size that does not is kept as before.
- `layout` runs when the layout around the widget is computed again (a child or a layout property changed, `request_layout`, a new size). `ui.native_stats(node).layouts` counts the calls.
- With `overflow: scroll` on the node, the engine scrolls over the placed children.
- For the layout around it the widget is one box: give it a CSS size, let its parent stretch it, or implement `measure`. Without any of these it is 0 high.
- Every child goes through the widget, also one with `position: absolute`.

### Popups in the top layer

A native widget's drawing is cut at its box and at every scroll container around it. A popup (a completion list, a tooltip) must not be cut, so the widget does not draw it. It describes it as an `rf_widgets::overlay::OverlaySpec`: a place in its own coordinates, rows, text pieces, a doc, a picture. `Widgets::register_overlays` gives a type an `OverlaySource`: `fetch` returns the specs of a node, and `pick` gets a click on a row. The widgets make nodes in the top layer from the specs, place them below the place (or above it when there is no room), keep them inside the window, and make them again when the specs change. The widget keeps the keyboard focus. The code editor's popups work this way ([Code editor](code-editor.md#popups)).

### Children with a transform: a custom carousel

A widget can also say how each child is drawn: with a transform and an opacity. This is what a carousel, a card stack or a cover flow needs. The built-in [`carousel`](widgets.md#carousel) is written this way. Here is a small one of your own:

```rust
// from: crates/renderfi/examples/guide_native.rs#carousel
/// `<deck>`: one child in the middle, its neighbours smaller and paler at
/// the sides. A swipe moves the children; the nearest one snaps into place.
#[derive(Default)]
pub struct Deck {
    /// Where the track is, in children: 1.5 is half way from child 1 to 2.
    pos: f32,
    /// The scroll physics of the engine: drag speed, fling, spring.
    kinetic: Kinetic,
    /// The x of the last pointer event while the button is down.
    drag: Option<f32>,
    width: f32,
    count: usize,
}

impl Deck {
    /// How child `i` is drawn: a transform around the middle of its box, and an opacity.
    fn look(&self, i: usize) -> ([f32; 16], f32) {
        let d = i as f32 - self.pos;
        let away = d.abs().min(1.0);
        let scale = 1.0 - 0.2 * away;
        (matrix::mul(&matrix::translate(d * self.step(), 0.0, 0.0), &matrix::scale(scale, scale, 1.0)), 1.0 - 0.6 * away)
    }

    /// Pixels from one child to the next.
    fn step(&self) -> f32 {
        self.width * 0.8
    }

    /// Show the children where the track is now. This is no layout: the
    /// engine only draws the children in other places.
    fn show(&self, cx: &mut WidgetCx, moving: bool) {
        for i in 0..self.count {
            let (transform, opacity) = self.look(i);
            cx.move_child(i, transform, opacity);
        }
        // moving: the engine keeps the picture of each child and moves it
        cx.set_child_space(ChildSpace { animating: moving, ..ChildSpace::default() });
        if moving && self.drag.is_none() {
            cx.request_tick(); // an Event::Frame with the next frame, no repaint
        }
    }
}

impl NativeWidget for Deck {
    fn places_children(&self) -> bool {
        true
    }

    /// The pointer over a child comes to the deck too: a swipe starts on a card.
    fn sees_child_pointers(&self) -> bool {
        true
    }

    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut Children) {
        (self.width, self.count) = (size.width, children.len());
        let card = Rect::new(size.width * 0.1, 0.0, self.step(), size.height);
        for i in 0..children.len() {
            let (transform, opacity) = self.look(i);
            children.place_with(i, card, transform, opacity);
        }
    }

    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let step = self.step();
        match *event {
            Event::PointerDown { x, .. } => {
                self.kinetic.stop();
                self.drag = Some(x);
            }
            Event::PointerMove { x, buttons, .. } if buttons & 1 != 0 => {
                let Some(last) = self.drag.replace(x) else { return Handled::No };
                self.pos += (last - x) / step;
                self.kinetic.drag(cx.time(), last - x);
                self.show(cx, true);
            }
            Event::PointerUp { .. } if self.drag.take().is_some() => {
                // fling on, and come to rest on a child
                let last = self.count.saturating_sub(1) as f32;
                let rest = self.kinetic.release(cx.time(), self.pos * step, cx.reduced_motion(), |rest| (rest / step).round().min(last).max(0.0) * step);
                if !self.kinetic.is_moving() {
                    self.pos = rest / step;
                }
                self.show(cx, self.kinetic.is_moving());
            }
            Event::Frame { time } => {
                if let Some((px, ended)) = self.kinetic.at(time) {
                    self.pos = px / step;
                    self.show(cx, !ended);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }
}
```

- `children.place_with(index, rect, transform, opacity)` places the child like `place`. It also draws the child through `transform` with `opacity` (0 to 1).
- The transform is a 4 x 4 matrix in the order of CSS `matrix3d()`. Make it with `renderfi::native::matrix`: `translate`, `scale`, `rotate`, `perspective` and `mul`. In `mul(a, b)` the matrix `b` is applied first.
- The transform works around the middle of `rect`, like a CSS `transform` with the default `transform-origin`. It comes on top of the child's own CSS `transform` and `opacity`.
- Nothing is styled or laid out for it. The values go straight to painting and hit testing. `ui.screen_rect` and `ui.node_to_screen_3d` follow them.
- A matrix that stays in the plane takes the fast 2D path. A child that is only moved, and does not move right now, is drawn on the pixel grid with sharp text.
- A child with opacity 0 is not drawn and does not get the pointer.
- `cx.move_child(index, transform, opacity)` changes the values between layouts. It costs no layout and no style work. Neither the widget nor the child is painted again.
- `cx.request_tick()` asks for an `Event::Frame` with the next frame, like `request_frame`. The widget is not painted again for it.
- `cx.request_tick_at(time)` is a timer on the UI clock. The app can sleep until then (`ui.next_frame_in()`).
- `sees_child_pointers` lets the widget see pointer events over its children, after the child handled them. The widget then also counts as under the pointer while a child is.
- `renderfi::scroll::Kinetic` is the scroll physics of the engine for one line of motion: the speed of a drag, a fling that slows down, a spring to a snap point, a glide.
- `cx.transition("transform")` gives the time, the delay and the curve that the node's CSS `transition` has for a property (`None`: no transition for it). A widget that moves a part itself takes its motion from there, so a skin sets it like any transition: `kinetic.glide(cx.time(), from, to, cx.transition("transform"), cx.reduced_motion())`. Without a timing, `glide` is the glide of scroll containers. The carousel does this for its arrows, dots, keys and autoplay.

`ChildSpace` says how the placed children are drawn together. Set it with `children.set_space(space)` in `layout` or with `cx.set_child_space(space)` between layouts.

| field | meaning |
|---|---|
| `perspective` | the distance of the eye from the widget's plane in pixels, for all placed children (CSS `perspective`) |
| `origin` | where the eye looks at, in local coordinates. `None` is the middle of the content box |
| `shared` | the children are in one 3D space. They are painted from back to front. Children whose planes cross are drawn in parts, so each one is in front where it is nearer to the eye, and the one nearest to the eye under the pointer gets it |
| `backface_hidden` | a child that shows its back is not drawn and not hit |
| `order` | the paint order: child indices from back to front. Children that are not listed come first (with `shared`: in the order of the 3D space), the listed ones after them |
| `animating` | the transforms change from frame to frame |

While `animating` is true, each placed child is a kept picture. The engine records it once and then only moves or fades it. A GPU backend keeps its texture. Text in a moving child is gray, as under an animated CSS transform. Set `animating` back to false when the motion ends. The children are then drawn sharp again.

The example in use: a swipe that flings on to the next card (`out/guide/native_deck.png` shows the deck during the swipe).

```rust
// from: crates/renderfi/examples/guide_native.rs#carousel-use
/// Three cards in a deck: swipe from the first to the second. Returns how
/// far the track was when the finger left, and where the second card rests.
pub fn deck() -> (f32, (f32, f32)) {
    let mut ui = common::base_ui();
    ui.register_native("deck", "box", Vec::new(), &[], |_| Box::new(Deck::default())).expect("deck");
    let root = ui
        .load_markup(
            r##"
<box style="background-color: #101214; color: #ffffff">
  <style> .card { border-radius: 10; align-items: center; justify-content: center; font-size: 22 } </style>
  <deck id="deck" style="width: 360; height: 160">
    <box class="card" style="background-color: #c0392b"><text>One</text></box>
    <box id="two" class="card" style="background-color: #2980b9"><text>Two</text></box>
    <box class="card" style="background-color: #27ae60"><text>Three</text></box>
  </deck>
</box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(360.0, 160.0);

    // a swipe to the left, a quarter of the way: the clock runs, so the deck
    // knows the speed and flings on to the second card
    ui.input(Input::PointerMove { x: 300.0, y: 80.0 });
    ui.input(Input::PointerDown { x: 300.0, y: 80.0, button: PointerButton::Primary, mods: Modifiers::default() });
    for (time, x) in [(0.05, 280.0), (0.10, 255.0), (0.15, 225.0)] {
        ui.set_time(time);
        ui.input(Input::PointerMove { x, y: 80.0 });
    }
    ui.update(360.0, 160.0);
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/native_deck.png", &renderfi::ImageOptions::new(360, 160)).expect("png");
    let half_way = ui.with_native::<Deck, _>(ui.find("deck").unwrap(), |d, _| d.pos).unwrap();
    ui.input(Input::PointerUp { x: 225.0, y: 80.0, button: PointerButton::Primary });

    // frames until the deck rests: each one only moves the kept pictures
    let mut time = 0.15;
    while ui.is_animating() {
        time += 1.0 / 60.0;
        ui.set_time(time);
        ui.update(360.0, 160.0);
        assert!(ui.stats().styled == 0 && !ui.stats().relayout, "no style and no layout work");
        ui.display_list(); // the frame is shown
    }
    assert!(ui.take_warnings().is_empty());
    let two = ui.screen_rect(ui.find("two").unwrap()).unwrap();
    (half_way, (two.x.round(), two.width.round()))
}
```

### Text

`cx.text_layout(text, style, max_width)` shapes text with the engine's fonts (`max_width`: wrap there). The result is a `TextLayout`; shaped text is kept by the engine, so asking again for the same text is cheap.

| `TextLayout` | |
|---|---|
| `width()`, `height()`, `size()`, `line_count()`, `text_len()` | the size, the number of lines, the byte length |
| `line(index) -> Option<TextLine>` | a line: `start`, `end` (bytes), `top`, `height`, `baseline`, `width` |
| `caret(offset) -> (x, top, height)` | where a caret at a byte offset goes |
| `hit_test(x, y) -> offset` | the byte offset nearest to a point |
| `selection_rects(start, end) -> Vec<Rect>` | one rectangle per line: what a selection paints |
| `painter.draw_text(&layout, x, y, color)` | paints it |

A widget that edits text tells the input method where its caret is with `cx.set_ime_area(rect)` (local coordinates), again whenever the caret moves. While the widget has the focus, `ui.ime_area()` returns that rectangle in window coordinates (scrolling and CSS transforms applied); the app passes it to the window as it does for text fields (see [app-loop.md](app-loop.md)). The area is forgotten when the widget loses the focus.

```rust
// from: crates/renderfi/examples/guide_native.rs#editor
/// `<name-tag text="..."/>`: text with a selection and a caret, drawn with
/// a text layout. It tells the input method where the caret is.
pub struct NameTag {
    text: String,
    /// The selection in bytes: from the anchor to the caret.
    anchor: usize,
    caret: usize,
}

impl NameTag {
    fn shape(&self, cx: &WidgetCx) -> TextLayout {
        cx.text_layout(&self.text, &cx.text_style(), Some(cx.size().width))
    }

    fn move_caret(&mut self, cx: &mut WidgetCx, to: usize, select: bool) {
        self.caret = to;
        if !select {
            self.anchor = to;
        }
        // the input method opens its candidate window at this rectangle
        let (x, top, height) = self.shape(cx).caret(self.caret);
        cx.set_ime_area(Rect::new(x, top, 2.0, height));
        cx.request_repaint();
    }
}

impl NativeWidget for NameTag {
    // typed text comes here: the app loop passes it on, keys are not shortcuts
    fn takes_text(&self) -> bool {
        true
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let text = self.shape(cx);
        let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        for r in text.selection_rects(a, z) {
            p.rounded_rect(r, 2.0, 0x664A_8CFF); // one rectangle per line
        }
        p.draw_text(&text, 0.0, 0.0, cx.text_style().color);
        if cx.is_focused() {
            let (x, top, height) = text.caret(self.caret);
            p.rect(Rect::new(x, top, 1.5, height), cx.text_style().color);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match event {
            // a point to a byte offset
            Event::PointerDown { x, y, .. } => self.move_caret(cx, self.shape(cx).hit_test(*x, *y), false),
            Event::PointerMove { x, y, buttons: 1, .. } => self.move_caret(cx, self.shape(cx).hit_test(*x, *y), true),
            // committed text (typing or an input method) replaces the selection
            Event::Text(t) => {
                let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
                self.text.replace_range(a..z, t);
                cx.set("text", self.text.clone());
                self.move_caret(cx, a + t.len(), false);
            }
            Event::FocusIn => self.move_caret(cx, self.caret, true),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// The widget keeps a selection of its own, like a text field. With
    /// this and `copy`, Ctrl+C, the edit menu and the primary selection
    /// work: the engine maps the keys and talks to the clipboard.
    fn selectable(&self) -> Selectable<'_> {
        Selectable::Own
    }

    fn copy(&self, _cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        let (a, z) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        (a < z).then(|| Clip { text: self.text[a..z].to_string(), html: None })
    }
}
```

Both widgets in a page (`out/guide/native_layout.png`):

```rust
// from: crates/renderfi/examples/guide_native.rs#layout-use
/// Both in a page: cards in a masonry, one of them with the text view.
pub fn masonry_and_text() -> (Rect, String) {
    let mut ui = common::base_ui();
    ui.register_native("masonry", "box", vec![PropDesc { flags: flags::LAYOUT, ..prop("columns", Kind::Int, 2i64) }], &[], |_| Box::new(Masonry)).expect("masonry");
    let defaults = [("focusable", Value::Bool(true))];
    ui.register_native("name-tag", "box", vec![prop("text", Kind::String, "")], &defaults, |cx| Box::new(NameTag { text: cx.prop_string("text").to_string(), anchor: 0, caret: 0 })).expect("name-tag");
    let root = ui
        .load_markup(
            r##"
<box style="padding: 16; background-color: #101214; color: #c8ccd2; flex-direction: column">
  <style> .card { background-color: #1c2026; border-radius: 6; padding: 10 } </style>
  <masonry columns="2">
    <box class="card" style="height: 64"><text>One</text></box>
    <box class="card"><name-tag id="tag" text="Hello world" style="flex-grow: 1; height: 40"/></box>
    <box class="card"><text>Three: as high as its text, wrapped in the column the widget gave it.</text></box>
    <box class="card"><button>Four</button></box>
  </masonry>
</box>"##,
        )
        .expect("markup");
    ui.set_root(root).unwrap();
    ui.update(420.0, 220.0);

    // select "world" with the pointer, then type over it
    let tag = ui.find("tag").unwrap();
    let r = ui.layout(tag).unwrap().content;
    let x_of = |ui: &mut Ui, byte: usize| ui.with_native::<NameTag, _>(tag, |t, cx| t.shape(cx).caret(byte).0).unwrap();
    let (x0, x1) = (r.x + x_of(&mut ui, 6), r.x + x_of(&mut ui, 11));
    ui.input(Input::PointerMove { x: x0, y: r.y + 5.0 });
    ui.input(Input::PointerDown { x: x0, y: r.y + 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x: x1, y: r.y + 5.0 });
    ui.input(Input::PointerUp { x: x1, y: r.y + 5.0, button: PointerButton::Primary });
    ui.input(Input::Text("there".into()));
    ui.update(420.0, 220.0);
    // the caret area in window coordinates: give it to the platform window
    let ime = ui.ime_area().expect("the focused widget gave its caret");
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/native_layout.png", &renderfi::ImageOptions::new(420, 220)).expect("png");
    assert!(ui.take_warnings().is_empty());
    (ime, ui.get(tag, "text").unwrap().as_str().unwrap_or("").to_string())
}
```

### Parts for tools

To the node tree a native widget is one node. So the inspector, `rf-inspect` and AI agents ask it for its **parts**: what it draws inside (see [inspecting.md](inspecting.md#parts-of-native-widgets)). Each part has a kind, an id, a rectangle in local coordinates, states, properties and the CSS variables that style it. Give the kinds the names of the skin parts and variables you already use: `row`, `cell`, `key`, `port`, `thumb`.

In code these are **regions**: `ui.regions(node)`, `Region`, `NativeWidget::set_region`, and in C `rfDumpRegions` and `rfSetRegionProperty`. The word "part" in code is only the `::part()` node of a component, as on the web. The inspector, `rf-inspect` and the protocol still show regions under the word "parts".

By default the parts are the nodes of `access`, so a widget that serves screen readers can be inspected at once. A widget can describe more, and make some properties editable:

```rust
// from: crates/renderfi/examples/guide_native.rs#parts
use renderfi::native::{InspectBuilder, RegionPath};

struct Mixer {
    levels: Vec<f64>,
}

impl NativeWidget for Mixer {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        for (i, level) in self.levels.iter().enumerate() {
            p.rect(Rect::new(i as f32 * 40.0, (1.0 - *level as f32) * 110.0, 32.0, 10.0), 0xFF80_8080);
        }
    }

    // Called only when a tool asks. Describe what is in view.
    fn inspect(&self, _cx: &WidgetCx, b: &mut InspectBuilder) {
        for (i, level) in self.levels.iter().enumerate() {
            b.begin("fader", i, Rect::new(i as f32 * 40.0, 0.0, 32.0, 120.0)); // kind, id, local rect
            b.label(&format!("Channel {}", i + 1));
            b.edit("level", *level); // a tool can change it
            b.prop("peak", *level * 1.2); // a tool can only read it
            b.var("--mixer-fader"); // the CSS variable that styles it
            b.begin("thumb", "", Rect::new(i as f32 * 40.0, (1.0 - *level as f32) * 110.0, 32.0, 10.0));
            b.end();
            b.end();
        }
    }

    // A tool changed `level` of `fader:<i>`. Do what a drag of the user does.
    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let i = part.index("fader").filter(|&i| i < self.levels.len()).ok_or("no such fader")?;
        let (Value::Float(v), "level") = (value, name) else { return Err(format!("{name} cannot be changed")) };
        cx.emit("mixer.level", format!("{i} {v}")); // the action a drag sends: the app's undo sees it
        self.levels[i] = v.clamp(0.0, 1.0);
        cx.request_repaint();
        Ok(())
    }
}

/// A tool reads the faders and moves one, as the inspector does.
pub fn mixer_parts() -> Vec<String> {
    let mut ui = Ui::new();
    ui.register_native("mixer", "box", vec![], &[], |_| Box::new(Mixer { levels: vec![0.5, 0.25] })).expect("mixer");
    let root = ui.load_markup(r#"<box style="padding: 10"><mixer id="m" style="width: 80; height: 120"/></box>"#).expect("markup");
    ui.set_root(root).expect("root");
    ui.update(200.0, 160.0);
    let m = ui.find("m").expect("the mixer");
    let found = ui.select_regions("#m >> fader[level>0.3]").expect("selector");
    assert_eq!(found, vec![(m, "fader:0".to_string())]);
    ui.set_region_property(m, "fader:1", "level", Value::from("0.8")).expect("a change through the widget");
    ui.take_actions().iter().map(|a| format!("{} {}", a.name, a.payload.as_str().unwrap_or(""))).collect()
}
```

- The builder: `begin(kind, id, rect)` and `end()` make a part. Parts begun before `end` are inside it. Then `label`, `selected`, `hover`, `focused`, `disabled`, `prop`, `edit`, `choice(name, word, words, editable)`, `var` and `vars` (the value is read at the node), `access(id)` (the matching node of `access`), and `node(id)`: a real node inside the widget that belongs to the part (the widget of a template cell, a dropdown in a row). Tools show such a node under its part, and a pick on it gets the node. A child node that `access` puts in a node with `embed` belongs to that part by default. On a child node of a native widget a pick always gets the node: the widget paints under its children. `renderfi::native::access_regions` gives the default parts, for an `inspect` that adds to them.
- The **id** names the part among the parts of its kind beside it. Give one that stays while the data stays (a row's index in the data, a key's id), not its place in view. A part without an id gets its place. The path of a part is its `kind:id` pieces: `row:12/cell:3`. In `set_region`, `part.index("row")` and `part.id("cell")` read it.
- A tool's value comes in the type the property was given with. Text "1.5" becomes a number. A choice is checked against its words.
- **No cost in frames.** Keep nothing for `inspect`. When it needs what `paint` computes (a rect), compute it again with the same function. `Ui::native_stats(node).inspects` counts the calls. A test can check that it stays 0 while no tool asks.
- **A widget made of nodes** by app code (the timeline) is a *part host*. Call `ui.set_region_host(node, true)` once. Then in its frame function: `if ui.regions_wanted(node) { ui.put_regions(node, |ui, b| ...) }` (window rectangles) and `for e in ui.take_region_edits(node) { ... }`. Both cost nothing while no tool asks.
- From code and tests: `ui.regions(node)` (window coordinates), `ui.region_at(node, x, y)`, `ui.select_regions("mixer >> fader[level>0.5]")`, `ui.set_region_property(node, "fader:2", "level", Value::Float(0.8))`, and `renderfi::regions::regions_text` for one line per part.

## A view that pans and zooms, and lines between children

Three small blocks make a widget that shows a large plane with nodes on it and lines between them: a node graph, a diagram, a board, a map.

- `renderfi::native::Viewport` is the pan and the zoom. `to_plane(x, y)` and `to_view(x, y)` convert points. `transform()` is for `Painter::push_transform`, so the widget draws in plane coordinates. `child_matrix(rect)` is for `Children::place_with` and `WidgetCx::move_child`, so child nodes are drawn through the same view. A new view moves the children with no layout. At zoom 1 a child is only moved: it stays on the pixel grid and its text is sharp. `zoom_about` zooms about the pointer and `Viewport::fit` shows a rectangle.
- `renderfi::links` makes lines between two anchors: `link(&mut verbs, from, to, shape)` adds a line to a list of path commands (`LinkShape::Bezier`, `Step`, `Smooth(radius)`, `Straight`; an end is a point and the `Side` it leaves from). Put all lines of one look into one `Path` and draw it with `Painter::stroke_path`: one draw command.
- `links::distance(verbs, x, y)` is how far a point is from a path: the hit test of a line. `links::point_at` and `point_and_direction` give the middle for a label and the end for an arrow head, `links::bounds` the box around a path.

The anchors come from `WidgetCx::rect_of(node)`: where layout put a node below the widget.

The node editor of [rf-nodegraph](node-graph.md) is written with these blocks and nothing else. Its page ends with a small widget of your own made the same way ([Write your own](node-graph.md#write-your-own)).

## C and C++

In C a native widget is a table of callbacks, `RfNativeWidgetInfo`, chained to `RfTypeCreateInfo.pNext` in `rfRegisterType` (see [c-and-bindings.md](c-and-bindings.md) for `rfRegisterType`). All of it is generated from the spec, like the rest of the API.

| callback | |
|---|---|
| `create(userData, widget) -> void*` | a node was made: return its instance pointer |
| `destroy(userData, instance)` | the node was destroyed |
| `measure(instance, widget, availableWidth, availableHeight, pWidth, pHeight) -> RfBool32` | |
| `paint(instance, widget, painter)` | required |
| `event(instance, widget, pEvent) -> RfBool32` | an `RfWidgetEvent` struct; return 1 when used |
| `cursor(instance, x, y) -> RfAtom` | the atom of a cursor keyword, or 0 |
| `propsChanged(instance, widget, pChanged, changedCount)` | |
| `access(instance, widget, builder)` | |
| `layout(instance, widget, width, height, children)` | place the child nodes. Not NULL: the widget places its children itself. |
| `takesText` (a field, not a callback) | 1: the widget takes typed text (a code editor, a terminal). While it has the focus, the app loop passes typed text to it and turns the input method on, and keys are not app shortcuts. 0: letters stay shortcuts (a viewport, a chart) |

The callbacks for tools (the inspector, `rf-inspect`, tests) are in a second struct, `RfNativeWidgetInspectInfo`, chained to `RfNativeWidgetInfo.pNext` (since 0.2.10):

| callback | |
|---|---|
| `inspect(instance, widget, builder)` | describe the parts inside (rows, cells, keys) with the `rfInspect*` functions, in local coordinates. Called only when a tool asks, never in a frame. NULL, or no struct: the parts are the nodes of `access` |
| `setRegion(instance, widget, path, pathLength, name, nameLength, pValue) -> RfResult` | a tool changes an editable property of a part (`path` is `row:12/cell:3`, `pValue` has the property's type). Change the data as a user edit does and ask for a repaint. A negative result says no; `rfWidgetSetRegionError` says why |

What the widget offers for selection and copy is in a third struct, `RfNativeWidgetSelectInfo`, chained the same way:

| field | |
|---|---|
| `kind` | `RF_WIDGET_SELECT_NONE`, `RF_WIDGET_SELECT_WHOLE` (selected as a whole, by `user-select`) or `RF_WIDGET_SELECT_OWN` (the widget keeps its own selection) |
| `copy(instance, widget) -> RfBool32` | give the content with `rfWidgetSetClipboard(widget, &content)` (an `RfClipboardContent`: text, and HTML or NULL). Return 0 for nothing to copy |

The engine's rules hold for a C widget as for one in Rust (see [What the engine does for every widget](#what-the-engine-does-for-every-widget)). An edit command comes as the event `RF_WIDGET_EVENT_COMMAND` with `RfWidgetEvent.command` (an `RfEditCommand`): copy and cut call `rfWidgetSetClipboard`, paste calls `rfWidgetRequestPaste` and the text comes as `RF_WIDGET_EVENT_TEXT`. A drag over a widget whose node is a drop target comes as `RF_WIDGET_EVENT_DROP_OVER`, `RF_WIDGET_EVENT_DROP_LEAVE` and `RF_WIDGET_EVENT_DROP` (the MIME type in `text`, the bytes in `pData`). `RfWidgetState` has `focusVisible` and `disabled`, and `rfWidgetPaintFocusRing(widget, painter, &rect, radius, &drawn)` draws the skin's ring while the focus shows. A widget that shows text of its own for selection by ranges (`Selectable::Text`) is only in Rust for now.

`rfDumpRegions(ctx, node, ...)` gives the parts of a node as text (window coordinates) and `rfSetRegionProperty(ctx, node, path, name, pValue)` changes a property, as a tool does. Tests use them.

Inside a callback use the handles it gets. They are valid until the callback returns.

| handle | functions |
|---|---|
| `RfWidget` | `rfWidgetGetState` (context, node, size, scale, time, focus, focus-visible, disabled, computed text style), `rfWidgetGetProperty`, `rfWidgetGetVariable`, `rfWidgetMeasureText`, `rfWidgetLayoutText`, `rfWidgetRequestRepaint`, `rfWidgetRequestLayout`, `rfWidgetRequestFrame`, `rfWidgetFocus`, `rfWidgetEmit`, `rfWidgetSetProperty`, `rfWidgetSetImeArea`, `rfWidgetGetChildren`, `rfWidgetMeasureChild`, `rfWidgetSetClipboard`, `rfWidgetRequestPaste`, `rfWidgetPaintFocusRing` |
| `RfPainter` | `rfPaintRect`, `rfPaintGradient`, `rfPaintBorder`, `rfPaintText`, `rfPaintTextLayout`, `rfPaintPath` (canvas commands), `rfPaintImage`, `rfPaintPushClip` / `rfPaintPopClip`, `rfPaintPushTransform` / `rfPaintPopTransform` |
| `RfAccessBuilder` | `rfAccessBegin`, `rfAccessSetValue`, `rfAccessAddAction`, `rfAccessEnd` |
| `RfInspectBuilder` (inspect callback) | `rfInspectBegin` (kind, id, rectangle), `rfInspectEnd`, `rfInspectSetLabel`, `rfInspectSetState` (`RfRegionStateFlags`: selected, hover, focused, disabled), `rfInspectAddProperty` (name, `RfValue`, editable), `rfInspectAddChoice` (name, word, the words one per line, editable), `rfInspectAddVariable` (a CSS variable that styles the part), `rfInspectSetAccessId` |
| `RfChildren` (layout callback) | `rfChildrenGetCount`, `rfChildrenGetNode`, `rfChildrenMeasure`, `rfChildrenPlace` |
| `RfTextLayout` (from `rfWidgetLayoutText`) | `rfTextLayoutGetMetrics` (`RfTextMetrics`), `rfTextLayoutGetLine` (`RfTextLine`), `rfTextLayoutGetCaret`, `rfTextLayoutHitTest`, `rfTextLayoutGetSelectionRects` |

**A text layout lives as long as the callback.** An `RfTextLayout` belongs to the `RfWidget` that made it and ends when the callback returns, like the other handles: there is nothing to release and nothing can leak. Make it again in the next callback (the engine keeps shaped text, so that is a lookup). The same holds for strings from `rfWidgetGetProperty`: copy what you keep.

`rfWidgetSetImeArea` gives the caret area (NULL clears it); `rfGetImeArea` returns it in window coordinates while the widget has the focus.

During a callback the context is in use: owner-thread functions such as `rfGetLayout` return `RF_ERROR_BUSY`, and tree changes (`rfSetProperty`, `rfCreateNode`...) are queued for the next `rfUpdate`, as from another thread. `rfIntern` and the other `thread=free` functions work. What the widget sends with `rfWidgetEmit` comes out of `rfNextAction` as `RF_ACTION_EMIT` with `RfAction.payload`.

The C++ wrapper turns the table into a base class, `rf::NativeWidget`, with one virtual method per callback, and the handles into `rf::Widget`, `rf::Painter` and `rf::AccessBuilder`:

```cpp
// from: examples/cpp/scope.cpp#class
// <scope frequency="3" gain="0.8"/>
class Scope : public rf::NativeWidget {
public:
    explicit Scope(rf::Widget w) { read(w); }

    bool measure(rf::Widget, float availableWidth, float, float& width, float& height) override {
        // as wide as offered (320 when there is no limit), 2:1
        width = std::isfinite(availableWidth) && availableWidth > 0 ? availableWidth : 320.0f;
        height = width * 0.5f;
        return true;
    }
```

```cpp
// from: examples/cpp/scope.cpp#event
    bool event(rf::Widget w, const RfWidgetEvent& e) override {
        switch (e.type) {
        case RF_WIDGET_EVENT_POINTER_MOVE:
            cursor_ = e.x;
            w.requestRepaint();
            return false;
        case RF_WIDGET_EVENT_POINTER_LEAVE:
            cursor_ = -1;
            w.requestRepaint();
            return false;
        case RF_WIDGET_EVENT_WHEEL: {
            // the wheel changes the frequency: the property follows, the app hears about it
            frequency_ = std::fmax(0.5f, frequency_ - e.dy * 0.01f);
            RfValue v = rf::value(static_cast<double>(frequency_));
            w.setProperty(frequency_atom_, &v);
            std::string text = std::to_string(frequency_);
            RfValue payload = rf::value(std::string_view(text));
            w.emit("scope.frequency", &payload);
            w.requestRepaint();
            return true;
        }
        default:
            return false;
        }
    }
```

A class that overrides `layout` places its children; `rf::Children` and `rf::TextLayout` wrap the handles (a function that returns a handle returns its class):

```cpp
// from: examples/cpp/board.cpp#layout
// <masonry> puts every child under the shorter of two columns.
class Masonry : public rf::NativeWidget {
public:
    explicit Masonry(rf::Widget) {}

    // The height comes from the children: measure may ask them.
    bool measure(rf::Widget w, float availableWidth, float, float& width, float& height) override {
        width = std::isfinite(availableWidth) ? availableWidth : 400.0f;
        height = flow(w, width, nullptr);
        return true;
    }

    // Overriding layout() makes the widget place its children.
    void layout(rf::Widget w, float width, float, rf::Children children) override { flow(w, width, &children); }

    void paint(rf::Widget, rf::Painter) override {}

private:
    static constexpr float gap = 8;

    float flow(rf::Widget w, float width, rf::Children* place) {
        float column = (width - gap) / 2, heights[2] = {0, 0};
        std::vector<RfNode> nodes = w.getChildren();
        for (uint32_t i = 0; i < nodes.size(); i++) {
            // the size the child wants in a column: its CSS size, else its content
            RfSize size = w.measureChild(nodes[i], column, INFINITY);
            int c = heights[1] < heights[0];
            RfRect r{c * (column + gap), heights[c], column, size.height};
            if (place) place->place(i, &r); // local coordinates
            heights[c] += size.height + gap;
        }
        return std::max(heights[0], heights[1]) - gap;
    }
};
```

```cpp
// from: examples/cpp/board.cpp#text
// <note text="..."/>: wrapped text with a selection and a caret.
class Note : public rf::NativeWidget {
public:
    explicit Note(rf::Widget w) {
        // a property's string is valid during the callback only: copy it
        RfValue v = w.getProperty(rfIntern(w.getState().context, "text", 4));
        text_.assign(v.string, v.stringLength);
    }

    void paint(rf::Widget w, rf::Painter p) override {
        RfWidgetState s = w.getState();
        // a text layout lives until this callback returns: make it where it is used
        rf::TextLayout t = w.layoutText(text(), nullptr, s.width);
        for (const RfRect& r : t.getSelectionRects(start_, end_)) p.rect(&r, 2, 0x664A8CFF);
        p.textLayout(t, 0, 0, s.color);
        if (s.focused) {
            RfRect caret = t.getCaret(end_);
            caret.width = 1.5f;
            p.rect(&caret, 0, s.color);
        }
        lines_ = t.getMetrics().lineCount;
    }

    bool event(rf::Widget w, const RfWidgetEvent& e) override {
        bool down = e.type == RF_WIDGET_EVENT_POINTER_DOWN;
        if (down || (e.type == RF_WIDGET_EVENT_POINTER_MOVE && (e.buttons & 1))) {
            rf::TextLayout t = w.layoutText(text(), nullptr, w.getState().width);
            end_ = t.hitTest(e.x, e.y); // a point to a byte offset
            if (down) start_ = end_;
            // the input method opens its window at the caret
            RfRect caret = t.getCaret(end_);
            caret.width = 2;
            w.setImeArea(&caret);
            w.requestRepaint();
            return true;
        }
        return false;
    }
```

`rf::registerNativeWidget<T>` registers the class: `T` needs a constructor that takes an `rf::Widget`.

```cpp
// from: examples/cpp/scope.cpp#register
    rf::Context ui;
    rf::registerNativeWidget<Scope>(ui, "scope", "box", {number_property("frequency", 2.0), number_property("gain", 1.0)});

    rf::Node root = ui.loadMarkup(R"(
        <box style="flex-direction: column; padding: 20; gap: 12; background-color: #101214; color: #c8ccd2">
          <text style="font-size: 18">Oscilloscope: a native widget in C++</text>
          <box style="flex-direction: row; gap: 12">
            <scope id="a" frequency="3" gain="0.9" style="flex-grow: 1; flex-basis: 0; font-size: 12"/>
            <scope id="b" frequency="7.5" gain="0.5" style="flex-grow: 1; flex-basis: 0; font-size: 12"/>
          </box>
          <text style="color: #7c838e">The wheel over a scope changes its frequency.</text>
        </box>)");
    ui.setRoot(root);
    ui.update(720, 300);
```

Build and run them: `scripts/build_cpp_example.sh` (Windows: `scripts\build_cpp_example.cmd`; writes `out/scope_cpp.png` and `out/board_cpp.png`).

## Python

The generated binding (`bindings/python/renderfi.py`) has a helper for native widgets. Derive from `rf.NativeWidget`, override `paint` and what else the widget needs, and register the class:

```python
# from: examples/python/widget.py#py-widget
class BarChart(rf.NativeWidget):
    """<bar-chart values="3 7 4" labels="Mon Tue Wed" selected="1"/>"""

    def __init__(self, widget):
        self.read(widget)

    def read(self, widget):
        self.values = [float(v) for v in widget.prop("values").split()]
        self.labels = widget.prop("labels").split()
        self.selected = widget.prop("selected")

    def measure(self, widget, available_width, available_height):
        return 60.0 * len(self.values), 160.0  # CSS width and height win over this

    def bars(self, width, height):
        """The rectangle (x, y, width, height) of every bar."""
        n = max(len(self.values), 1)
        step, top = width / n, max(self.values, default=1.0)
        return [(i * step + 6, height - 20 - (height - 44) * v / top, step - 12, (height - 44) * v / top) for i, v in enumerate(self.values)]

    def paint(self, widget, p):
        s = widget.state()
        accent = int(widget.var("--rf-accent")[1:], 16) | 0xFF000000 if widget.var("--rf-accent") else 0xFF4A8CFF
        p.rect(0, 0, s.width, s.height, 0xFF1B1D21, radius=6)
        for i, (x, y, w, h) in enumerate(self.bars(s.width, s.height)):
            if i == self.selected:
                p.gradient(x, y, w, h, accent, 0xFF204080, radius=3)
            else:
                p.rect(x, y, w, h, 0xFF3A3F47, radius=3)
            # text in the node's CSS font: the value over the bar, the label under it
            value = widget.layout_text(f"{self.values[i]:g}")  # shaped once, measured and drawn
            m = value.metrics()
            p.text_layout(value, x + (w - m.width) / 2, y - m.height - 2, s.color)
            label = self.labels[i] if i < len(self.labels) else ""
            lw, _ = widget.measure_text(label)
            p.text(label, x + (w - lw) / 2, s.height - 18, rf.text_style(0xFF8A9099, s.fontSize))
        if s.focused:
            p.border(0, 0, s.width, s.height, accent, radius=6)

    def event(self, widget, e):
        if e.type == rf.RF_WIDGET_EVENT_POINTER_DOWN:
            width, height = widget.size()
            for i, (x, _, w, _) in enumerate(self.bars(width, height)):
                if x <= e.x < x + w:
                    self.selected = i
                    widget.set("selected", i)            # the property follows: bindings and CSS see it
                    widget.emit("chart.select", self.labels[i])  # an action for the app
                    widget.request_repaint()
            return True
        return False

    def props_changed(self, widget, changed):
        self.read(widget)

    def access(self, widget, b):
        width, height = widget.size()
        for i, (x, y, w, h) in enumerate(self.bars(width, height)):
            b.begin(i + 1, "button", self.labels[i], x, y, w, h)
            b.value(f"{self.values[i]:g}")
            b.action("click")
            b.end()
```

```python
# from: examples/python/widget.py#py-register
    rf.register_native_widget(lib, ui.handle, "bar-chart", BarChart, properties={"values": "", "labels": "", "selected": -1}, defaults={"focusable": "true"})

    markup = """
    <box style="flex-direction: column; padding: 20; gap: 12; background-color: #101214; color: #d8dbe0">
      <style> :root { --rf-accent: #ffb43b } </style>
      <text style="font-size: 18">A native widget written in Python</text>
      <bar-chart id="chart" values="3 7 4 9 6" labels="Mon Tue Wed Thu Fri" selected="1" style="height: 180; font-size: 12"/>
    </box>
    """
    ui.set_root(ui.load_markup(markup))
    ui.update(480.0, 280.0)
```

| | |
|---|---|
| `rf.register_native_widget(lib, ctx, name, cls, base="box", properties={...}, defaults={...})` | registers the class. `properties`: new properties by name with their default (a `float`, `int`, `bool` or `str`). `defaults`: CSS text for properties of the base. It wraps the methods in ctypes callbacks and keeps them, and the instances, alive as long as the module. Only methods the class overrides become callbacks. |
| `rf.NativeWidget` | `measure(widget, available_width, available_height) -> (w, h) or None`, `paint(widget, painter)`, `event(widget, event) -> bool` (an `RfWidgetEvent`; `rf.event_text(event)` is its text), `cursor(x, y) -> keyword or None`, `props_changed(widget, names)`, `access(widget, builder)`, `layout(widget, width, height, children)`, `inspect(widget, builder)` (parts for tools), `set_region(widget, path, name, value) -> None or a text that says why not`, `destroy()` |
| `rf.Widget` | `state()`, `size()`, `prop(name)`, `var(name)`, `measure_text`, `layout_text`, `request_repaint()`, `request_layout()`, `request_frame()`, `focus()`, `emit(name, payload)`, `set(name, value)`, `set_ime_area(x, y, w, h)`, `clear_ime_area()`, `children()`, `measure_child(node, w, h)` |
| `rf.Painter` | `rect`, `gradient`, `border`, `text(text, x, y, style)`, `text_layout(layout, x, y, color)`, `path(points, fill, stroke, stroke_width, close)`, `commands(array)`, `image`, `push_clip` / `pop_clip`, `push_transform` / `pop_transform` |
| `rf.TextLayout` | `metrics()`, `line(i)`, `caret(offset)`, `hit_test(x, y)`, `selection_rects(start, end)` |
| `rf.Children`, `rf.AccessBuilder` | `len()`, `node(i)`, `measure(i, w, h)`, `place(i, x, y, w, h)`; `begin`, `value`, `action`, `end` |
| `rf.InspectBuilder` | `begin(kind, id, x, y, w, h)`, `end()`, `label(text)`, `state(selected, hover, focused, disabled)`, `prop(name, value, editable)`, `edit(name, value)`, `choice(name, value, words, editable)`, `var(name)`, `access(id)` |
| `rf.to_value(v)`, `rf.from_value(v)`, `rf.text_style(color, size, bold, monospace)` | Python values to and from `RfValue`; a text style |

An exception in a method is printed and the call does nothing: it never crosses into the engine. The wrapper objects are valid only during the call. Run the example with `python3 examples/python/widget.py` (writes `out/widget_python.png`); `scripts/check_guide.sh` runs it too. A callback in Python costs some microseconds: fine for a chart or a control, since paint is cached; write widgets with many thousands of shapes in Rust, C or C++.

## Typed text in the bindings

A native widget that takes typed text (a code editor, a terminal) must say so. While it has the focus, the app loop passes typed text to it, turns the input method on, and keys are not app shortcuts. Without it, the letters stay shortcuts of the app. Every binding sets the field `RfNativeWidgetInfo.takesText`:

| language | how |
|---|---|
| Rust | `fn takes_text(&self) -> bool { true }` in `NativeWidget` |
| C | `info.takesText = 1;` |
| C++ | `static constexpr bool takesText = true;` in the class |
| Python | `takes_text = True` as a class attribute |
| AngelScript | `bool takesText() { return true; }` in the script class. It is read once, when `registerWidget` runs, from a temporary object of the class. Not there, or it throws: false. A hot reload reads it again |
| Swift | there is no helper class yet: fill the field of the struct, `info.takesText = 1` |

## How fast

Measured at 1600 x 1000 on a Ryzen with a Radeon 8060S (`cargo run --release -p rf-vulkan --example native_stress`):

| case | commands | widget paint | whole GPU frame |
|---|---|---|---|
| sheet of 1000 x 1000 cells with text, scrolling (about 950 cells in view) | 2 000 | 0.1 ms | 0.35 ms |
| 100 000 rectangles, all repainted each frame | 100 000 | 1.1 ms | 2.2 ms |
| any of them, nothing changing | | 0 | no frame (70 ns to find out) |

The frame's display list holds a widget's drawing as one nested command (`Cmd::List`), so a frame that reuses a cached drawing costs the same for 100 commands and for 100 000: nothing is copied. (Before, the copy alone took 0.9 ms for 100 000 commands.) For a graph of 5,000 nodes see [node-graph.md](node-graph.md#how-fast).
