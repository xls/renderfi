//! A composite widget written outside rf-widgets, with only its public API
//! (docs/guide/widgets.md, "Composite widgets").
//!
//!   cargo run --release -p renderfi --example guide_composite   # -> out/guide/composite.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::{Action, Error, Key, Kind, Modifiers, NodeId, Ui, atoms};
use rf_widgets::tree::{add, add_type, children, number, part, prop};
use rf_widgets::{Composite, CompositeCx, ListSpec, Widgets, snap};

pub fn main() {
    let said = stepper_demo();
    assert_eq!(said, ["size = 13", "size = 12", "size = 72", "size = 24"]);
}

// region: widget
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
// endregion

// region: register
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
// endregion

// region: use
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
// endregion
