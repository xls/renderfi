---
name: add-custom-widget
description: Add a widget of your own to a renderfi app or to renderfi itself. Use when a UI needs a control that the built-in widgets do not have, when you must choose between a markup component, a node type, a composite widget and a native widget (rfRegisterType), or when you write a developer tool as an add-in.
---

# Add a custom widget

## Start with the how-tos

Each is short, step by step, with one tested example. Follow the one that fits, then come back here for the details.

| task | how-to |
|---|---|
| choose the kind of widget (the decision table: markup, component, node type, composite, native, add-in) | [Choose: component, composite or native widget](../../../docs/guide/howto-choose-widget-kind.md) |
| a component in markup: props, slots, scoped style, parts, states, actions | [Make a reusable component in markup](../../../docs/guide/howto-markup-component.md) |
| a native widget that follows every CSS feature: computed color and font, skin variables, states, motion, right to left, screen readers, measure (Rust and C++) | [Make a CSS-aware native widget](../../../docs/guide/howto-css-aware-native-widget.md) |
| restyle or skin a built-in widget | [Style a built-in widget or skin it](../../../docs/guide/howto-style-a-widget.md) |
| a widget in its own repository, for apps in any language | [Ship a widget as a plugin](../../../docs/guide/howto-plugin-repository.md) |

The decision table lives only in the first how-to; this skill and [widgets.md](../../../docs/guide/widgets.md#markup-composite-or-native) link it. Start at the top of it and go down only when the row above cannot do it.

**Every new native widget type gets the checklist test** (`rf_testkit::check_native_widgets` in Rust, `rfCheckNativeWidgets` in C and C++): see [Tests and goldens](#tests-and-goldens). The widget of the how-to and its test are `templates/app/src/dial.rs` and `templates/app/tests/app.rs`.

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

## What the engine does for a native widget, and what you give

A native widget is a node, and the engine applies the rules of nodes to it before the widget sees an event. Do not write these again: a widget with its own code for them misses the next rule of the engine.

| the engine does | you give |
|---|---|
| no input for a widget that is `disabled`, `inert` or behind an open modal; `pointer-events: none`; the cursor and the dimming of `:disabled` | nothing (`cx.is_disabled()` in `paint`, when the picture differs) |
| the focus on a press, Tab to it and away from it, a repaint when the focus moves, `:focus-visible` | the default `focusable: true`. For a ring around a part: `cx.focus_ring(painter, rect, radius)` in `paint`. No `cx.focus()` on a press, no key table for Tab |
| the edit keys of the platform, the edit menu and screen readers, as one call | `command(cx, EditCommand)`, only when the widget edits |
| `user-select`, the selection on a press and a drag, its highlight, Ctrl+C, Select All, the clipboard | `selectable()`: `Whole` (selected as one unit), `Text(text)` (ranges of its text), `Own` (it keeps its own selection) or nothing; and `copy(cx, range)` for the content |
| the node's `cursor` | `cursor(x, y)`, only where a part needs another one |
| drop targets (`on-drop`, `drop-accept`, `:drop-target`) | nothing (`Event::DropOver` says where the drag is) |
| popups in the top layer, not cut at the widget's box (rf-widgets makes them as nodes) | a description of the popup: `rf_widgets::overlay::OverlaySpec` and `Widgets::register_overlays` |
| the node in the accessibility tree | the defaults `role` and `label`, and the parts inside in `access` |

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

In C the same comes through `RfNativeWidgetSelectInfo` (chained to `RfNativeWidgetInfo.pNext`), the event `RF_WIDGET_EVENT_COMMAND`, `rfWidgetSetClipboard`, `rfWidgetRequestPaste` and `rfWidgetPaintFocusRing`. The long form: [native-widgets.md](../../../docs/guide/native-widgets.md#what-the-engine-does-for-every-widget).

## The parts of the work

| part | what to do | read | example |
|---|---|---|---|
| properties | typed props with flags: `LAYOUT` when it changes the size, `PAINT` when it changes the picture | [native-widgets.md](../../../docs/guide/native-widgets.md#rust) | `crates/renderfi/examples/guide_native.rs` |
| events | the widget asks through its context: `cx.emit(action, payload)` sends an action to the app; it never changes the UI itself | [native-widgets.md](../../../docs/guide/native-widgets.md#events) | `crates/renderfi/examples/guide_native.rs` |
| actions | a `Composite` gets actions whose name starts with `widget:`; `cx.changed()` sends the node's `on-change` | [widgets.md](../../../docs/guide/widgets.md#composite-widgets) | `crates/renderfi/examples/guide_composite.rs` |
| accessibility | give the type a `role` and a `label` default; a native widget describes its inner parts in `access` | [native-widgets.md](../../../docs/guide/native-widgets.md#the-callbacks) | `crates/renderfi/examples/guide_native.rs` |
| selection and copy | `selectable` and `copy`; the engine does the rest | [native-widgets.md](../../../docs/guide/native-widgets.md#selection-and-copy) | `crates/rf-math/src/widget.rs`, the text view of `crates/renderfi/examples/guide_native.rs` |
| the checklist | one test per crate runs every native type through the rules | [native-widgets.md](../../../docs/guide/native-widgets.md#the-checklist) | `crates/rf-math/tests/native_contract.rs` |
| inspector regions | `inspect` names the parts inside a native widget, `set_region` lets a tool change one | [inspecting.md](../../../docs/guide/inspecting.md#parts-of-native-widgets) | the region `parts` of `crates/renderfi/examples/guide_native.rs` |
| skin hooks | parts are nodes with a type name or a `part` name, so `widget::part(name)` styles them; a native widget reads CSS variables | [skinning.md](../../../docs/guide/skinning.md#a-native-widget-of-your-own) | the region `native-skin` of `crates/renderfi/examples/guide_skins.rs` |
| C, C++, Python | `rfRegisterType` with the callback table | [native-widgets.md](../../../docs/guide/native-widgets.md#c-and-c) | `examples/cpp/scope.cpp`, `examples/python/widget.py` |
| script | a class with `measure`, `paint`, `event` | [scripting.md](../../../docs/guide/scripting.md#native-widgets-in-script), [typescript.md](../../../docs/guide/typescript.md#native-widgets-in-typescript) | `examples/angelscript/scripts/widget.as`, `examples/quickjs/scripts/widget.ts` |
| an add-in | hooks for events, frames, an overlay and windows of its own | [inspecting.md](../../../docs/guide/inspecting.md#add-ins-of-your-own) | `crates/rf-app/src/add_in.rs` |

## Rules for a native widget

1. Coordinates are logical pixels from the top left of the node's content box.
2. `paint` is cached. It runs again only after `cx.request_repaint()` or a change of size, scale, properties or CSS variables. Do not paint per frame.
3. Paint only what shows. A widget out of view must cost nothing: no work per frame for an invisible subtree.
4. Ask, do not change: repaint, layout, focus, a property change and actions go through the context.
5. Every callback runs on the owner thread.
6. Read the look from CSS variables with a fallback, so skins and themes work (the skill `skin-a-ui`).
7. Describe what is inside for screen readers (`access`). A widget that draws text nobody can read is not done.
8. Do not write a rule of the engine again: no focus call on a press, no table of edit keys, no selection highlight, no test for `disabled`. Say what the widget offers and let the engine do it.
9. Draw only the content. The engine draws the box (`padding`, `background-color`, `border-*`, `border-radius`, `box-shadow`, `outline`). Take the text color and font from `cx.text_style()`, measure from `font-size`, read `direction` from `cx.style()`, and check `cx.reduced_motion()` before you animate. Then `:hover`, transitions, themes and right to left reach the widget with no code ([the how-to](../../../docs/guide/howto-css-aware-native-widget.md)).

## Tests and goldens

- Test with real input and no window: `rf-testkit` (`TestApp`, locators, `click`, `drag`, `expect`). See [testing.md](../../../docs/guide/testing.md) and the skill `test-and-debug`.
- Check the accessibility tree as text: `ui.dump_accessibility()`.
- Run the checklist for a native widget. It checks every native type of the `Ui` (Tab, the focus ring, disabled, `user-select`, copy, the cursor, the screen reader's name), and a widget that breaks a rule fails the test with a text that says what to do:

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
- A golden is a `.txt` file (the tree) and a `.hash` file (the pixels). Never commit a PNG. Never write goldens new (`RF_BLESS=1`) without a review of the difference.
- A widget for renderfi itself goes into an optional crate or a Cargo feature, not into the core (the skill `contribute-to-renderfi`). Its type and properties must be in the guide: the test `every_type_and_property_is_documented` of `crates/renderfi/tests/guide.rs` fails until they are.
