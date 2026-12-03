//! `<dial value="0.6" label="Volume"/>`: a round control, a native widget
//! that follows CSS. docs/guide/howto-css-aware-native-widget.md explains
//! it step by step.
//!
//! What CSS gives it:
//! - `color`, `font-size`, `font-family`: the text in the middle and the
//!   icon (`currentColor`). `font-size` also sets its size (measure).
//! - `background-color`, `border-*`, `border-radius`, `padding`,
//!   `box-shadow`, `outline`, `opacity`, `transform`: the engine draws
//!   them around the widget. The widget draws only its content.
//! - `--dial-track`, `--dial-fill`, `--dial-width`, `--dial-icon`,
//!   `--dial-sweep`: its own skin variables, with theme fallbacks.
//! - `:hover`, `:active`, `:focus-visible`, `:disabled`, classes and
//!   `:state()`: rules that change the properties and variables above.
//! - `cursor`, `direction`, `@media (prefers-reduced-motion)`.

use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx, prop};
use renderfi::{Atom, Key, Kind, PointerButton, Ui, Value};
use rf_widgets::skin::{self, Kept};

// region: skin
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
// endregion

// region: state
/// One dial. `value` is the property; `shown` is what the arc shows while
/// it moves to `value`.
#[derive(Default)]
pub struct Dial {
    value: f32,
    shown: f32,
    /// A move of the arc: where it started and when.
    glide: Option<(f32, f64)>,
    /// A drag: the pointer's y and the value at the press.
    drag: Option<(f32, f32)>,
    skin: Kept<DialSkin>,
    value_atom: Atom,
}

impl Dial {
    fn new(cx: &WidgetCx) -> Dial {
        let value = cx.prop_f32("value").clamp(0.0, 1.0);
        Dial { value, shown: value, value_atom: cx.atom("value"), ..Dial::default() }
    }

    /// The user changed the value: the property follows (bindings and CSS
    /// see it), the app gets the `on-change` action, the arc glides.
    fn change(&mut self, cx: &mut WidgetCx, value: f32) {
        let value = value.clamp(0.0, 1.0);
        if value == self.value {
            return;
        }
        self.value = value;
        cx.set("value", value as f64);
        cx.fire("change", value as f64);
        self.glide_to(cx);
    }

    /// Move the arc to `value`: at once with reduced motion or no sweep
    /// time, else one frame at a time (`Event::Frame`).
    fn glide_to(&mut self, cx: &mut WidgetCx) {
        let sweep = self.skin.get().map_or(0.15, |s| s.sweep);
        if cx.reduced_motion() || sweep <= 0.0 || self.drag.is_some() {
            self.shown = self.value;
            self.glide = None;
            cx.request_repaint();
        } else {
            self.glide = Some((self.shown, cx.time()));
            cx.request_frame();
        }
    }

    /// The step of a key: the `step` property.
    fn step(cx: &WidgetCx) -> f32 {
        cx.prop_f32("step").max(0.001)
    }

    fn rtl(cx: &WidgetCx) -> bool {
        cx.style().is_some_and(|s| s.text.rtl)
    }
}
// endregion

impl Dial {
    /// The value the arc shows now (for tests).
    pub fn shown(&self) -> f32 {
        self.shown
    }
}

/// The ring: 270 degrees from the bottom left, clockwise. A point at
/// `part` (0 to 1) of the ring; right to left mirrors it.
fn ring_point(size: Size, radius: f32, part: f32, rtl: bool) -> (f32, f32) {
    let angle = (135.0 + 270.0 * part).to_radians();
    let (x, y) = (radius * angle.cos(), radius * angle.sin());
    (size.width / 2.0 + if rtl { -x } else { x }, size.height / 2.0 + y)
}

fn arc(p: &mut Painter, size: Size, radius: f32, to: f32, rtl: bool, color: u32, width: f32) {
    use renderfi::PathVerb;
    let steps = ((to * 48.0).ceil() as usize).max(1);
    let mut verbs = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let (x, y) = ring_point(size, radius, to * i as f32 / steps as f32, rtl);
        verbs.push(if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) });
    }
    p.stroke(verbs, color, width); // round caps and joins
}

// region: widget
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
    // endregion

    // region: event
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
    // endregion

    // region: access
    /// Screen readers: a slider with the node's `label` and the value.
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let s = cx.size();
        let label = cx.prop_string("label");
        b.begin(1, "slider", if label.is_empty() { "Dial" } else { &label }, Rect::new(0.0, 0.0, s.width, s.height));
        b.value(&format!("{:.0}%", self.value * 100.0));
        b.end();
    }
}
// endregion

// region: register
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
// endregion
