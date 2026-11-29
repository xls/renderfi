---
name: add-custom-widget
description: Add a widget of your own to a renderfi app or to renderfi itself. Use when a UI needs a control that the built-in widgets do not have, when you must choose between a markup component, a node type, a composite widget and a native widget (rfRegisterType), or when you write a developer tool as an add-in.
---

# Add a custom widget

## Choose the kind

Start at the top. Go down only when the row above cannot do it.

| kind | use it when | how | cost |
|---|---|---|---|
| markup component | the look is boxes and text, and the app does the logic | `<component name=".." props=".." actions="..">` | nothing extra |
| node type with defaults | you want a new name with properties, a default look and a default handler | `ctx.add_type(name, base, doc, defaults, props)` (C: `rfRegisterType`) | nothing extra |
| composite widget | a control made of a few styled parts with its own keys, drags or popup | `impl rf_widgets::Composite`, `widgets.attach_composite` | a few nodes; code runs on input |
| native widget | the content is too much or too free for nodes: thousands of items, curves, a plot | `ui.register_native(name, base, props, defaults, factory)` (C: `rfRegisterType` with `RfNativeWidgetInfo`) | one node; you measure, paint, hit test and describe it yourself |
| add-in | it is a tool around the app, not a control in it (an overlay, a panel, its own window) | `impl rf_app::AddIn`, `rf_app::add_in(&mut ui, tool)` | one branch per event and frame |

The same table with more words: [widgets.md](../../../docs/guide/widgets.md#markup-composite-or-native).

## A node type

A type is a name, new properties and new defaults for the properties of its base type. The engine reads the defaults everywhere, so a handler is set once.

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

## A native widget

Register the type before the markup that uses it is loaded.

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

The widget itself is the region `widget` of `crates/renderfi/examples/guide_native.rs`. Read [native-widgets.md](../../../docs/guide/native-widgets.md) for the callbacks, and [custom-widgets-modeler.md](../../../docs/guide/custom-widgets-modeler.md) for a large one.

## The parts of the work

| part | what to do | read | example |
|---|---|---|---|
| properties | typed props with flags: `LAYOUT` when it changes the size, `PAINT` when it changes the picture | [native-widgets.md](../../../docs/guide/native-widgets.md#rust) | `crates/renderfi/examples/guide_native.rs` |
| events | the widget asks through its context: `cx.emit(action, payload)` sends an action to the app; it never changes the UI itself | [native-widgets.md](../../../docs/guide/native-widgets.md#events) | `crates/renderfi/examples/guide_native.rs` |
| actions | a `Composite` gets actions whose name starts with `widget:`; `cx.changed()` sends the node's `on-change` | [widgets.md](../../../docs/guide/widgets.md#composite-widgets) | `crates/renderfi/examples/guide_composite.rs` |
| accessibility | give the type a `role` default; a native widget describes its inner parts in `access` | [native-widgets.md](../../../docs/guide/native-widgets.md#the-callbacks) | `crates/renderfi/examples/guide_native.rs` |
| inspector regions | `inspect` names the parts inside a native widget, `set_region` lets a tool change one | [inspecting.md](../../../docs/guide/inspecting.md#parts-of-native-widgets) | the region `parts` of `crates/renderfi/examples/guide_native.rs` |
| skin hooks | parts are nodes with a type name or a `part` name, so `widget::part(name)` styles them; a native widget reads CSS variables | [skinning.md](../../../docs/guide/skinning.md#a-native-widget-of-your-own) | the region `native-skin` of `crates/renderfi/examples/guide_skins.rs` |
| C, C++, Python | `rfRegisterType` with the callback table | [native-widgets.md](../../../docs/guide/native-widgets.md#c-and-c) | `examples/cpp/scope.cpp`, `examples/python/widget.py` |
| script | a class with `measure`, `paint`, `event` | [scripting.md](../../../docs/guide/scripting.md#native-widgets-in-script) | `examples/angelscript/scripts/widget.as` |
| an add-in | hooks for events, frames, an overlay and windows of its own | [inspecting.md](../../../docs/guide/inspecting.md#add-ins-of-your-own) | `crates/rf-app/src/add_in.rs` |

## Rules for a native widget

1. Coordinates are logical pixels from the top left of the node's content box.
2. `paint` is cached. It runs again only after `cx.request_repaint()` or a change of size, scale, properties or CSS variables. Do not paint per frame.
3. Paint only what shows. A widget out of view must cost nothing: no work per frame for an invisible subtree.
4. Ask, do not change: repaint, layout, focus, a property change and actions go through the context.
5. Every callback runs on the owner thread.
6. Read the look from CSS variables with a fallback, so skins and themes work (the skill `skin-a-ui`).
7. Describe what is inside for screen readers (`access`). A widget that draws text nobody can read is not done.

## Tests and goldens

- Test with real input and no window: `rf-testkit` (`TestApp`, locators, `click`, `drag`, `expect`). See [testing.md](../../../docs/guide/testing.md) and the skill `test-and-debug`.
- Check the accessibility tree as text: `ui.dump_accessibility()`.
- A golden is a `.txt` file (the tree) and a `.hash` file (the pixels). Never commit a PNG. Never write goldens new (`RF_BLESS=1`) without a review of the difference.
- A widget for renderfi itself goes into an optional crate or a Cargo feature, not into the core (the skill `contribute-to-renderfi`). Its type and properties must be in the guide: the test `every_type_and_property_is_documented` of `crates/renderfi/tests/guide.rs` fails until they are.
