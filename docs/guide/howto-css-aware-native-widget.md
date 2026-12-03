# How to make a CSS-aware native widget

**Goal**: a widget that draws in code, but that CSS styles like any other node: its colors, font, size, states, motion, direction and skin come from CSS, and screen readers, Tab and the checklist of native widgets accept it.

The example is `<dial>` of the app template: a round control for a value from 0 to 1. Its code is `templates/app/src/dial.rs`, its CSS `templates/app/assets/ui.css`, its tests `templates/app/tests/app.rs`. The same widget in C++ is `examples/cpp/dial.cpp`.

Is a native widget the right kind? See [Choose: component, composite or native widget](howto-choose-widget-kind.md) first. The full reference is [native-widgets.md](native-widgets.md).

## The rule

The engine draws the box of the node: `padding`, `background-color`, `border-*`, `border-radius`, `box-shadow`, `outline`, `opacity`, `transform` and `filter`. It also does `:hover`, `:active`, `:focus-visible`, `:disabled`, the cursor, Tab, the focus, `disabled`, `inert` and `pointer-events`. **The widget draws only its content, inside the content box, and reads its look from the computed style and from CSS variables.** Then every CSS feature that changes those values reaches the widget with no code.

## Steps

### 1. Register the type

Give it its properties and defaults. `focusable: true` makes Tab stop at it and a press focus it. The cursor is a default too, so CSS can change it.

```rust
// from: templates/app/src/dial.rs#register
/// Register `<dial>` once per `Ui`: its properties, its defaults (CSS
/// and markup can change each one) and how to make the widget of a node.
pub fn register(ui: &mut Ui) {
    let props = vec![
        prop("value", Kind::Float, 0.0),
        prop("step", Kind::Float, 0.05),
        prop("on-change", Kind::String, ""), // the action the app gets
    ];
    let defaults = [
        ("focusable", Value::Bool(true)), // Tab stops at it; a press focuses it
        ("cursor", Value::from("grab")),
    ];
    ui.register_native("dial", "box", props, &defaults, |cx| Box::new(Dial::new(cx))).expect("dial");
}
```

### 2. Read the skin from CSS variables, with fallbacks

Name the widget's own variables after the widget (`--dial-fill`). Fall back to a theme variable (`--rf-accent`), then to a fixed value, so the widget looks right with no skin at all. `skin::Kept` parses them once and again only when the variables at the node change.

```rust
// from: templates/app/src/dial.rs#skin
/// The look the skin gives the dial, read from CSS variables. Each one has
/// a fallback: the theme's variable, then a fixed value.
struct DialSkin {
    track: u32,
    fill: u32,
    width: f32,
    /// An SVG (inline source or a name given to `ui.add_svg`), drawn in
    /// the CSS `color` (its `currentColor`).
    icon: Option<std::sync::Arc<str>>,
    /// Seconds the arc takes to follow a new value.
    sweep: f64,
}

impl DialSkin {
    fn read(cx: &WidgetCx) -> DialSkin {
        DialSkin {
            track: skin::color_or(cx, &["--dial-track", "--rf-field"], 0xFF2A_2D34),
            fill: skin::color_or(cx, &["--dial-fill", "--rf-accent"], 0xFF4A_8CFF),
            width: skin::px_or(cx, "--dial-width", 6.0),
            icon: skin::icon(cx, "--dial-icon"),
            sweep: cx.var("--dial-sweep").and_then(seconds).unwrap_or(0.15),
        }
    }
}

/// `150ms` or `0.15s` as seconds.
fn seconds(v: &str) -> Option<f64> {
    let v = v.trim();
    if let Some(ms) = v.strip_suffix("ms") {
        return ms.trim().parse::<f64>().ok().map(|n| n / 1000.0);
    }
    v.strip_suffix('s').unwrap_or(v).trim().parse().ok()
}
```

### 3. Measure and paint the content

`measure` gives the size when CSS gives none. Make it follow `font-size`: then `width: fit-content`, a bigger font and a skin's metrics work. `paint` takes the text color and font from `cx.text_style()`: that is the CSS `color` and `font-*` after `:hover`, `:active` and transitions. An icon from the skin is drawn with `p.svg(src, rect, color)`, where `color` is its `currentColor`. `cx.focus_ring` draws the skin's focus ring around a part, only while the focus came from the keyboard.

```rust
// from: templates/app/src/dial.rs#widget
impl NativeWidget for Dial {
    /// The size when CSS gives none: it follows `font-size`, so
    /// `width: fit-content` and a bigger font make a bigger dial.
    fn measure(&mut self, cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        let d = (cx.text_style().font_size * 5.0).round();
        Some(Size::new(d, d))
    }

    /// Local coordinates: (0, 0) is the top left of the content box. The
    /// engine has drawn the background, the border and the padding.
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        // the skin's variables, parsed again only when they changed
        self.skin.refresh(cx, DialSkin::read);
        let Some(skin) = self.skin.get() else { return };
        let size = cx.size();
        let text = cx.text_style(); // CSS color and font, after :hover and transitions
        let rtl = Dial::rtl(cx);
        let radius = size.width.min(size.height) / 2.0 - skin.width / 2.0 - 1.0;
        arc(p, size, radius, 1.0, rtl, skin.track, skin.width);
        if self.shown > 0.0 {
            arc(p, size, radius, self.shown, rtl, skin.fill, skin.width);
        }
        // the value in the middle, in the CSS font and color
        let label = format!("{:.0}%", self.shown * 100.0);
        let layout = cx.text_layout(&label, &text, None);
        let (w, h) = (layout.width(), layout.height());
        let top = size.height / 2.0 - h / 2.0;
        p.draw_text(&layout, size.width / 2.0 - w / 2.0, top, text.color);
        // an icon from the skin, in currentColor
        if let Some(icon) = &skin.icon {
            let s = text.font_size;
            p.svg(icon, Rect::new(size.width / 2.0 - s / 2.0, top - s - 2.0, s, s), text.color);
        }
        // the skin's focus ring around the ring, only while the focus shows
        let d = radius * 2.0 + skin.width;
        cx.focus_ring(p, Rect::new(size.width / 2.0 - d / 2.0, size.height / 2.0 - d / 2.0, d, d), d / 2.0);
    }
```

### 4. Handle input, and follow the direction

Return `Handled::No` for what the widget does not use: Tab, the edit keys and presses outside its shape then go on. A press that returns `Handled::Yes` captures the pointer. Read `direction` from the computed style (`s.text.rtl`) and turn the arrow keys and the drawing around. Change the value through `cx.set` (bindings and CSS see it) and tell the app with `cx.fire("change", ..)` (the node's `on-change` action).

```rust
// from: templates/app/src/dial.rs#event
    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let step = Dial::step(cx);
        // right to left: the left arrow goes up
        let (more, less) = if Dial::rtl(cx) { (Key::Left, Key::Right) } else { (Key::Right, Key::Left) };
        match event {
            // only a press on the ring: the corners of the box stay free
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                let s = cx.size();
                let (dx, dy) = (x - s.width / 2.0, y - s.height / 2.0);
                if dx * dx + dy * dy > (s.width.min(s.height) / 2.0).powi(2) {
                    return Handled::No;
                }
                self.drag = Some((*y, self.value));
                Handled::Yes // a used press captures the pointer
            }
            Event::PointerMove { y, .. } if self.drag.is_some() => {
                let (y0, v0) = self.drag.unwrap();
                self.change(cx, v0 + (y0 - y) / 150.0);
                Handled::Yes
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                Handled::Yes
            }
            Event::Wheel { dy, .. } => {
                self.change(cx, self.value - dy.signum() * step);
                Handled::Yes
            }
            Event::Key { key, pressed: true, .. } => {
                let to = match key {
                    k if *k == more || *k == Key::Up => self.value + step,
                    k if *k == less || *k == Key::Down => self.value - step,
                    Key::Home => 0.0,
                    Key::End => 1.0,
                    _ => return Handled::No, // Tab and the rest go on
                };
                self.change(cx, to);
                Handled::Yes
            }
            Event::Frame { time } => {
                if let (Some((from, start)), Some(skin)) = (self.glide, self.skin.get()) {
                    let t = ((time - start) / skin.sweep).clamp(0.0, 1.0) as f32;
                    let eased = 1.0 - (1.0 - t) * (1.0 - t); // ease-out
                    self.shown = from + (self.value - from) * eased;
                    if t < 1.0 {
                        cx.request_frame(); // paints again, and asks for the next frame
                    } else {
                        self.glide = None;
                    }
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    /// The CSS `cursor` of the node, but `grabbing` during a drag.
    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        self.drag.map(|_| "grabbing")
    }

    /// Markup, bindings, `ui.set` and other threads change the value.
    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        if changed.contains(&self.value_atom) {
            let value = cx.prop_f32("value").clamp(0.0, 1.0);
            if value != self.value {
                self.value = value;
                self.glide_to(cx);
            }
        }
    }
```

### 5. Animate your own drawing, and respect reduced motion

CSS transitions and animations of the node's own properties (`color`, `background-color`, `opacity`, `transform`) run with no code: the engine paints the widget again at each step. What the widget draws itself (the arc) it animates itself: ask for `Event::Frame` with `cx.request_frame()` and take the time from a skin variable (`--dial-sweep`). With `cx.reduced_motion()` jump to the end. A widget that moves a part as a CSS property would can read the timing of the node's `transition` with `cx.transition(property)` (see [Children with a transform](native-widgets.md#children-with-a-transform-a-custom-carousel)).

The state and the glide are in the region `state` of `templates/app/src/dial.rs`; the frames are the `Event::Frame` arm above.

### 6. Describe it to screen readers

```rust
// from: templates/app/src/dial.rs#access
    /// Screen readers: a slider with the node's `label` and the value.
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        let label = cx.prop_string("label");
        b.begin(1, "slider", if label.is_empty() { "Dial" } else { &label }, Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.0}%", self.value * 100.0));
        b.end();
    }
}
```

### 7. Style it with CSS

States are plain CSS: pseudo-classes, a class the app sets (`dial.warn`), a variable for each piece, and a block for reduced motion. The dark and the light side of the theme are two sets of variables.

```css
/* from: templates/app/assets/ui.css#dial */
/* The engine draws the box (padding, background, border, radius, shadow);
   the dial draws the ring, the value and the icon inside it. */
dial { padding: 4; border-radius: 50%; color: var(--rf-fg); transition: color 150ms, background-color 150ms;
       --dial-icon: '<svg viewBox="0 0 16 16"><path d="M2 6h3l4-3v10l-4-3H2z" fill="currentColor"/></svg>' }
dial:hover { background-color: var(--rf-hover); color: var(--rf-accent) }
dial:active { --dial-width: 8 }
dial:disabled { opacity: 0.45 }
dial.big { font-size: 16 }
dial.warn { --dial-fill: var(--rf-danger) }
.light dial { --dial-track: #d5d9e0 }
@media (prefers-reduced-motion: reduce) {
  dial { transition: none; --dial-sweep: 0s }
}
```

### 8. Pieces that need `::part()`

A native widget is one node, so the pieces it draws have no nodes, and `::part()` cannot reach them. Give each piece variables (`--dial-track`, `--dial-fill`), as the data grid and the code editor do ([skinning.md](skinning.md#native-widgets)). When a piece must take any CSS property (a border, a shadow, a font of its own), make it a node: a [composite widget](widgets.md#composite-widgets) whose parts have `::part()` names, or child nodes whose style the widget reads with `cx.style_of(node)` and `cx.var_of(node, name)` (the node graph does this for its edges).

## Check it works

Put the checklist next to the widget. It runs every native widget type of the UI through the rules of the engine: screen readers, Tab in and out, the focus ring, `disabled`, `inert`, `pointer-events: none`, selection, copy and the cursor.

```rust
// from: templates/app/tests/app.rs#checklist
/// Every native widget type of the UI keeps the rules of the engine:
/// screen readers, Tab in and out, the focus ring, disabled and inert,
/// selection, copy and the cursor. A new type is checked from then on.
#[test]
fn the_dial_keeps_the_rules_of_native_widgets() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        my_app::dial::register(&mut ui);
        Box::new(ui)
    };
    let cases = [NativeCase::new("dial").markup(r#"<dial id="w" value="0.4" label="Level"/>"#)];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
```

Then test what CSS does to it: the size from `font-size`, the colors from variables, a class, the light side.

```rust
// from: templates/app/tests/app.rs#css
/// CSS reaches the drawing: the size follows `font-size`, the fill
/// follows `--dial-fill` (set by a class) and else `--rf-accent`, the track
/// follows the light side of the theme.
#[test]
fn css_styles_the_dial() {
    let mut ui = my_app::ui();
    ui.update(W as f32, H as f32);
    let (volume, bass) = (ui.find("volume").unwrap(), ui.find("bass").unwrap());
    // measure: font-size 13 gives 65, font-size 16 (.big) 80; the padding is the engine's
    assert_eq!(ui.layout(volume).unwrap().rect.width, 65.0 + 8.0);
    assert_eq!(ui.layout(bass).unwrap().rect.width, 80.0 + 8.0);

    assert_eq!(ring_pixel(&mut ui, volume, 0.05), 0xFF4A_8CFF, "the fill is --rf-accent");
    ui.set_class(volume, "warn", true).unwrap();
    assert_eq!(ring_pixel(&mut ui, volume, 0.05), 0xFFE5_534B, "dial.warn sets --dial-fill");
    assert_eq!(ring_pixel(&mut ui, volume, 0.95), 0xFF2F_333B, "the track is --rf-field");
    let app = ui.find("app").unwrap();
    ui.set_class(app, "light", true).unwrap();
    assert_eq!(ring_pixel(&mut ui, volume, 0.95), 0xFFD5_D9E0, ".light dial sets --dial-track");
    assert!(ui.take_warnings().is_empty());
}
```

The tests of input, right to left, `disabled` and motion are the regions `input` and `motion` of `templates/app/tests/app.rs`. Run them with `scripts/check_templates.sh`. The test `pictures` writes `templates/app/out/my-app-dark.png` and `my-app-light.png`.

## The same in C++

The C API gives the computed `color`, `fontSize` and `bold` in `RfWidgetState`, CSS variables as text with `rfWidgetGetVariable`, and the focus ring with `rfWidgetPaintFocusRing`. The checklist is `rfCheckNativeWidgets`: its setup registers the type in each new context.

```cpp
// from: examples/cpp/dial.cpp#class
// <dial value="0.6" label="Volume"/>
class Dial : public rf::NativeWidget {
public:
    explicit Dial(rf::Widget w) {
        RfContext ctx = w.getState().context;
        value_atom_ = rfIntern(ctx, "value", 5);
        label_atom_ = rfIntern(ctx, "label", 5);
        value_ = static_cast<float>(w.getProperty(value_atom_).number[0]);
    }

    // The size when CSS gives none: it follows font-size.
    bool measure(rf::Widget w, float, float, float& width, float& height) override {
        width = height = std::round(w.getState().fontSize * 5);
        return true;
    }

    void paint(rf::Widget w, rf::Painter p) override {
        RfWidgetState s = w.getState();  // the computed color and font size, after :hover
        // the skin's variables, with the theme's names and fixed colors as fallbacks
        uint32_t track = color_var(w, {"--dial-track", "--rf-field"}, 0xFF2A2D34);
        uint32_t fill = color_var(w, {"--dial-fill", "--rf-accent"}, 0xFF4A8CFF);
        float width = 6, radius = std::fmin(s.width, s.height) / 2 - width / 2 - 1;
        arc(p, s, radius, 1.0f, track, width);
        if (value_ > 0) arc(p, s, radius, value_, fill, width);
        // the value in the middle, in the CSS color and size
        char label[16];
        std::snprintf(label, sizeof label, "%.0f%%", value_ * 100);
        RfTextStyle text = rf::init<RfTextStyle>();
        text.color = s.color;
        text.fontSize = s.fontSize;
        text.bold = s.bold;
        float tw = 0, th = 0;
        rfWidgetMeasureText(w, label, std::strlen(label), &text, INFINITY, &tw, &th);
        p.text(label, &text, s.width / 2 - tw / 2, s.height / 2 - th / 2);
        // the skin's focus ring, only while the focus shows (from the keyboard)
        float d = radius * 2 + width;
        RfRect ring{s.width / 2 - d / 2, s.height / 2 - d / 2, d, d};
        w.paintFocusRing(p, &ring, d / 2);
    }
```

```cpp
// from: examples/cpp/dial.cpp#register
static void register_dial(rf::Context& ui) {
    RfPropertyDesc value = rf::PropertyDesc{.name = "value", .valueType = RF_VALUE_TYPE_FLOAT, .flags = RF_PROPERTY_PAINT_BIT,
                                            .defaultValue = rf::value(0.0)};
    RfValue yes = rf::value(std::string_view("true"));
    RfField focusable = rf::Field{.name = "focusable", .value = yes};  // Tab stops at it
    rf::registerNativeWidget<Dial>(ui, "dial", "box", {value}, {focusable});
}

// The checklist of native widgets: each check makes a new context and
// registers the types in it, as the app does.
static RfResult RF_CALL setup(void*, RfContext fresh) {
    rf::Context ui = rf::Context::borrow(fresh);  // the check owns it
    register_dial(ui);
    return RF_SUCCESS;
}
```

`scripts/build_cpp_example.sh` builds and runs it. Python is the same through `examples/python/widget.py` ([native-widgets.md](native-widgets.md#python)).

## Common mistakes

- **Drawing the background or the border yourself.** CSS then cannot change them, and `border-radius` and `box-shadow` do not match. Let the engine draw the box.
- **Fixed colors and sizes.** Read `cx.text_style()` and variables with fallbacks, else no skin and no dark side reaches the widget.
- **Reading variables at every paint.** Keep them in `skin::Kept`: it parses again only when they changed.
- **Focusing on a press, or using Tab.** The engine does both. Return `Handled::No` for keys you do not use.
- **A key table of your own for copy and paste.** Use `command`: the engine maps the keys of each platform.
- **A size that ignores the font.** `measure` from `font-size`, so `fit-content` and zoom work.
- **An animation that ignores reduced motion.** Check `cx.reduced_motion()`; give CSS a `@media (prefers-reduced-motion: reduce)` block.
- **No checklist test.** Every new native widget type gets `check_native_widgets` (Rust) or `rfCheckNativeWidgets` (C, C++).
