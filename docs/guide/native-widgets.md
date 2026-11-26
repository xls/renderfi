# Native widgets

Most widgets are boxes and CSS (see [widgets.md](widgets.md) and "A custom widget type" in the [cookbook](cookbook.md)). Some are too much for that: a node-graph editor, a spreadsheet with a million cells, a code editor with its own text engine, an oscilloscope, a piano roll. Write those as a **native widget**: one node whose measuring, painting, input and accessibility are your code, in Rust, C or C++.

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
        let accent = cx.color_var("--accent", 0xFF4A_8CFF); // the theme's color
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), 4.0, cx.color_var("--field", 0xFF1B_1D21));
        p.push_clip(Rect::new(0.0, 0.0, s.width, s.height), 4.0);
        p.gradient_rect(Rect::new(0.0, 0.0, s.width * self.value, s.height), 0.0, accent, 0xFF20_4080);
        p.pop_clip();
        p.text(&format!("{:.0}%", self.value * 100.0), &cx.text_style(), 6.0, 4.0);
        if cx.is_focused() {
            p.border(Rect::new(0.0, 0.0, s.width, s.height), 4.0, 1.0, accent);
        }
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
            Event::FocusIn | Event::FocusOut => {
                cx.request_repaint();
                Handled::No
            }
            _ => Handled::No, // Tab, the wheel...: the engine handles them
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
    ui.render_to_png("out/guide/native.png".as_ref(), 360, 140, 1.0).expect("png");
    assert!(ui.take_warnings().is_empty());
    sent
}
```

Run it: `cargo run --release -p renderfi --example guide_native` (writes `out/guide/native.png`).

### The callbacks

| method | called | notes |
|---|---|---|
| `measure(cx, available) -> Option<Size>` | when layout needs the content size | `available` is the room offered: `f32::INFINITY` means as much as wanted. `None`: no size of its own. Used only when the node has no children. |
| `paint(cx, painter)` | when the cached drawing is out of date | required |
| `event(cx, event) -> Handled` | input | see the events below |
| `cursor(x, y) -> Option<&str>` | the pointer is over the widget | a `cursor` keyword; `None` uses the node's `cursor` property |
| `props_changed(cx, changed)` | at `update`, when properties of the node changed | the widget is painted again after it |
| `access(cx, builder)` | the accessibility tree is built | describe the parts inside |
| `Drop` | the node was destroyed | |

### The context: `WidgetCx`

| read | |
|---|---|
| `prop(name)`, `prop_f32`, `prop_bool`, `prop_string`, `prop_color`, `prop_atom(atom)` | the node's properties (what was set, else the type's default) |
| `size()`, `pixel_scale()`, `time()`, `is_focused()` | content box size, device pixels per pixel, the UI clock, focus |
| `style()`, `text_style()` | the computed style: CSS `color`, `font-size`, `font-weight`, `font-family` |
| `var(name)`, `color_var(name, fallback)` | CSS variables in effect at the node: the theme |
| `text_layout(text, style, max_width)` | shaped text: `width()`, `height()`, `hit_test(x, y)`, `caret(offset)` |

| ask | |
|---|---|
| `request_repaint()` | paint again before the next frame |
| `request_layout()` | measure and lay out again |
| `request_frame()` | an `Event::Frame { time }` with the next frame (animation); ask again from that event to keep going. `ui.is_animating()` is true meanwhile. |
| `emit(name, payload)` | an action for the app: event `"emit"`, `Action::payload` |
| `set(name, value)` | set a property of the node (a zoom level the user changed) |
| `focus()`, `blur()`, `capture_pointer()`, `release_pointer()` | keyboard focus and pointer capture |

### The painter

| call | draws |
|---|---|
| `rect`, `rounded_rect`, `gradient_rect`, `border`, `shadow` | boxes; colors are straight alpha `0xAARRGGBB` |
| `text(str, style, x, y)`, `draw_text(layout, x, y, color)` | text shaped with the engine's fonts |
| `path(&Arc<Path>, fill, stroke)`, `fill(verbs, color)`, `stroke(verbs, color, width)`, `line(...)` | vector shapes. Keep the `Arc<Path>` between paints when the shape stays: backends cache shapes by path. |
| `image(name, rect)` | an app image (`ui.set_image`) |
| `drawing(&Drawing, x, y)` | a canvas drawing ([drawing.md](drawing.md)) |
| `push_clip(rect, radius)` / `pop_clip()` | clip |
| `push_transform(matrix)`, `push_translate`, `push_scale` / `pop_transform()` | pan, zoom, rotate what is drawn next |

Moving and scaling through the painter cost nothing extra: rectangles and text are mapped as they are recorded. The output is ordinary display-list commands, so the CPU and the GPU renderer draw the same picture, and 100 000 rectangles are one GPU draw call.

### Events

| event | notes |
|---|---|
| `PointerDown { x, y, button, mods }` | return `Handled::Yes` to **capture** the pointer: moves and the release then arrive also outside the box, until all buttons are up |
| `PointerMove { x, y, buttons, mods }`, `PointerUp`, `PointerEnter`, `PointerLeave` | |
| `Wheel { x, y, dx, dy, mods }` | `Handled::Yes` keeps the container from scrolling |
| `Key { key, pressed, mods }`, `Text(text)`, `ImePreedit(text)` | while the widget has the focus; an unused key goes on to the engine (Tab moves the focus, `on-key`) |
| `FocusIn`, `FocusOut` | a press on the widget focuses it when the type is `focusable` |
| `Frame { time }` | asked for with `request_frame` |
| `AccessAction { id, action }` | a screen reader (or `ui.access_action`) ran an action on a part |

Turn the input method on while a native widget has the focus: `window.set_ime_allowed(ui.editing().is_some() || ui.native_focused())`.

### From the app

- `ui.with_native::<T, _>(node, |widget, cx| ...)` runs code on the widget of a node: the way to hand it data that does not fit in properties (a graph, a table model).
- `ui.native_stats(node)` counts paints and measures, for tests.
- `ui.take_actions()` returns actions a widget made outside `ui.input` (during `update`, or from `with_native`).

### Children

A native widget may have normal child nodes. The engine lays them out by the node's own `display` and paints them over the widget's drawing, and they get their own input. The widget's `measure` is used only when it has no children. A widget cannot place its children itself yet.

## A real one: the node graph

`rf_widgets::nodegraph` is a node editor written this way: nodes with ports, curved wires, drag to move and connect, middle drag to pan, the wheel to zoom. Register it with `rf_widgets::nodegraph::register(&mut ui)`.

```html
<box style="flex-direction: column; height: 300">
  <node-graph id="graph" zoom="1" pan-x="20" pan-y="10" style="flex-grow: 1"
      src="node noise 'Noise' 30 30 in: scale out: value;
           node mix 'Mix' 250 60 in: a b out: color;
           wire noise.value mix.a"/>
</box>
```

| property | |
|---|---|
| `src` | the graph as text: `node <id> '<title>' <x> <y> in: <ports> out: <ports>` and `wire <node>.<output> <node>.<input>`, separated by `;` |
| `zoom`, `pan-x`, `pan-y` | the view; they follow what the user does |

Its actions have event `"emit"` and a text payload: `graph.select`, `graph.move` (`noise 70 80`), `graph.connect` and `graph.disconnect` (`noise.value -> mix.b`), `graph.delete`, `graph.view`. From code: `nodegraph::set_graph(ui, node, graph)` and `nodegraph::graph(ui, node)`. Colors come from the CSS variables `--graph-bg`, `--graph-grid`, `--graph-node`, `--graph-header`, `--graph-text`, `--graph-wire` and `--accent`.

See it: `cargo run --release -p rf-widgets --example nodegraph` (PNGs) and `cargo run --release -p nodegraph` (a window; `RF_NODES=2000` for a large graph).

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

Inside a callback use the handles it gets. They are valid until the callback returns.

| handle | functions |
|---|---|
| `RfWidget` | `rfWidgetGetState` (context, node, size, scale, time, focus, computed text style), `rfWidgetGetProperty`, `rfWidgetGetVariable`, `rfWidgetMeasureText`, `rfWidgetRequestRepaint`, `rfWidgetRequestLayout`, `rfWidgetRequestFrame`, `rfWidgetFocus`, `rfWidgetEmit`, `rfWidgetSetProperty` |
| `RfPainter` | `rfPaintRect`, `rfPaintGradient`, `rfPaintBorder`, `rfPaintText`, `rfPaintPath` (canvas commands), `rfPaintImage`, `rfPaintPushClip` / `rfPaintPopClip`, `rfPaintPushTransform` / `rfPaintPopTransform` |
| `RfAccessBuilder` | `rfAccessBegin`, `rfAccessSetValue`, `rfAccessAddAction`, `rfAccessEnd` |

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

`rf::registerNativeWidget<T>` registers the class: `T` needs a constructor that takes an `rf::Widget`.

```cpp
// from: examples/cpp/scope.cpp#register
    rf::Context ui;
    rf::registerNativeWidget<Scope>(ui, "scope", "box", {number_property("frequency", 2.0), number_property("gain", 1.0)});

    RfNode root = ui.loadMarkup(R"(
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

Build and run it: `scripts/build_cpp_example.sh` (writes `out/scope_cpp.png`).

**Python.** The generated binding has the callback types (`RfWidgetPaintFn = ctypes.CFUNCTYPE(...)`) and `RfNativeWidgetInfo`, so a widget can be written with ctypes: wrap Python functions in those types and keep the objects alive as long as the type is registered. There is no helper class and no tested example yet, and a paint callback in Python is slow for large widgets; write heavy widgets in Rust, C or C++.

## How fast

Measured at 1600 x 1000 on a Ryzen with a Radeon 8060S (`cargo run --release -p rf-vulkan --example native_stress`):

| case | commands | widget paint | whole GPU frame |
|---|---|---|---|
| sheet of 1000 x 1000 cells with text, scrolling (about 950 cells in view) | 2 000 | 0.1 ms | 0.35 ms |
| 100 000 rectangles, all repainted each frame | 100 000 | 1.1 ms | 2.2 ms |
| node graph, 2000 nodes, zoom 1, panning | 1 000 | 0.05 ms | 0.3 ms |
| node graph, all 2000 nodes in view, panning | 15 700 | 0.4 ms | 0.85 ms |
| any of them, nothing changing | | 0 | no frame (70 ns to find out) |

The frame's display list holds a widget's drawing as one nested command (`Cmd::List`), so a frame that reuses a cached drawing costs the same for 100 commands and for 100 000: nothing is copied. (Before, the copy alone took 0.9 ms for 100 000 commands, and the same frames took 0.4, 4.1, 0.3 and 1.0 ms.)
