//! Markup components (docs/guide/components.md).
//!
//!   cargo run --release -p renderfi --example guide_components   # -> out/guide/components.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::base_ui;
use renderfi::{Action, ComponentKind, Error, NodeId, Row, Ui, Value};
use rf_widgets::{Composite, CompositeCx, Widgets};

pub fn main() {
    let mut ui = base_ui();
    let root = cards(&mut ui).expect("cards");
    ui.set_root(root).unwrap();
    ui.update(520.0, 240.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
    let mars = ui.find("mars").unwrap();
    assert_eq!(rename(&mut ui, mars), "Mars, fourth planet");
    let more = from_code(&mut ui, root).unwrap();
    assert_eq!(ui.get(more, "title"), Ok(Value::from("Jupiter")));
    let fake = Action { name: "planet.visit".into(), event: "click", node: mars, target: mars, ..Default::default() };
    assert_eq!(on_action(&ui, &fake).as_deref(), Some("visit Mars, fourth planet"));
    stepper();
    assert_eq!(avatars(), (2, vec!["avatar".to_string()], Some(ComponentKind::Open)));
    std::fs::create_dir_all("out/guide").ok();
    ui.render_to_image("out/guide/components.png", &renderfi::ImageOptions::new(520, 240)).unwrap();
}

// region: open
/// A component without `scoped` has no node of its own: a use is the
/// markup of its template, in the place of the use. Props are the
/// caller's expressions, and the page's CSS styles the inside.
const AVATAR: &str = r##"
<component name="avatar" props="initial size:int=40" actions="pick">
  <box class="avatar" style={"width: " + size + "; height: " + size} on-click="@pick">
    <text class="avatar-initial">{initial}</text>
    <slot/>
  </box>
</component>"##;

pub fn avatars() -> (usize, Vec<String>, Option<ComponentKind>) {
    let mut ui = base_ui();
    ui.load_components(AVATAR).unwrap();
    ui.set_list("people", vec![Row::new("ada").with("initial", "A"), Row::new("grace").with("initial", "G")]);
    let root = ui
        .load_markup(
            r##"<box class="people" style="flex-direction: row; gap: 6">
                  <repeat each={people}>
                    <avatar class="round" initial={item.initial} size={32} on-pick={"people.open:" + item.initial}/>
                  </repeat>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    assert!(ui.take_warnings().is_empty());
    // the tree is the markup written out: each row is the box of the template,
    // with the class of the use and the action the use named
    let rows = ui.select(".people > .avatar.round").unwrap();
    assert_eq!(ui.get(rows[1], "on-click").unwrap().as_str(), Some("people.open:G"));
    // which component made a node, and where the use is written
    let uses = ui.component_uses(rows[0]);
    (rows.len(), uses.iter().map(|u| u.component.clone()).collect(), ui.component_kind("avatar"))
}
// endregion

// region: define
/// A component is designed once, in markup, and then used by its name.
/// `load_components` registers the type: from here on `<card>` works in
/// markup, CSS, reflection, `Ui::add` and the C API.
const CARD: &str = r##"
<component name="card" scoped props="title subtitle='' moons:int=0" actions="visit" role="group">
  <style scoped>
    :host { flex-direction: column; gap: 4; padding: 10; border-radius: 8; width: 150; background-color: #2a2d34 }
    .title { font-weight: bold }
    .sub { color: #8a909a }
    .actions { flex-direction: row; gap: 4 }
  </style>
  <text class="title">{title}</text>
  <text class="sub" part="subtitle">{subtitle} · {moons} moons</text>
  <slot><text class="sub">No notes.</text></slot>
  <box class="actions">
    <slot name="actions"/>
    <button on-click="@visit"><text>Visit</text></button>
  </box>
</component>"##;

pub fn cards(ui: &mut Ui) -> Result<NodeId, Vec<renderfi::Diagnostic>> {
    ui.load_components(CARD)?;
    ui.load_markup(
        r##"<box style="flex-direction: row; gap: 10; padding: 10; align-items: flex-start">
              <card id="mercury" title="Mercury" subtitle="Closest to the Sun" on-visit="planet.visit"/>
              <card id="mars" title="Mars" subtitle="The red planet" moons="2" on-visit="planet.visit">
                <text>Olympus Mons is three times as high as Everest.</text>
                <button slot="actions" on-click="planet.photos"><text>Photos</text></button>
              </card>
            </box>"##,
    )
}
// endregion

// region: props
/// Props are properties of the instance. Setting one changes only the
/// nodes that show it, at once; the next update lays out only those.
pub fn rename(ui: &mut Ui, card: NodeId) -> String {
    ui.set(card, "title", "Mars, fourth planet").unwrap();
    ui.set(card, "moons", 2).unwrap(); // an int prop: "2" would work too
    let title = ui.select("#mars .title").unwrap()[0];
    ui.shown_text(title)
}
// endregion

// region: code
/// From code, `Ui::add` makes an instance with its template. A child
/// appended to it goes to the slot its `slot` property names.
pub fn from_code(ui: &mut Ui, parent: NodeId) -> Result<NodeId, Error> {
    let card = ui.add(Some(parent), "card", "")?;
    ui.set(card, "title", "Jupiter")?;
    let photos = ui.add(None, "button", "")?;
    ui.set(photos, "slot", "actions")?;
    ui.append_child(card, photos)?; // into <slot name="actions">
    Ok(card)
}
// endregion

// region: actions
/// `on-click="@visit"` inside the template comes out of the instance: the
/// action is the instance's `on-visit` value and its node is the instance.
/// One handler serves every card; the card says which one it was.
pub fn on_action(ui: &Ui, a: &Action) -> Option<String> {
    match (&*a.name, a.event) {
        ("planet.visit", "click") => Some(format!("visit {}", ui.get(a.node, "title").ok()?.as_str()?)),
        _ => None,
    }
}
// endregion

// region: composite
/// A component's code: the template makes the parts, a `Composite` gives
/// the behavior (`rf_widgets::Widgets::attach_composite`). The template
/// sends `widget:` actions to it; the state is the props.
struct Stepper;

impl Composite for Stepper {
    fn build(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        Ok(()) // not called: the template makes the parts
    }
    fn sync(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        Ok(()) // the template's {value} shows the prop
    }
    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        if &*a.name == "widget:stepper-plus" && a.event == "click" {
            let v = cx.ui.get(cx.node(), "value")?.as_f32().unwrap_or(0.0);
            cx.ui.set(cx.node(), "value", v + 1.0)?;
            cx.changed(); // the instance's on-change action
        }
        Ok(())
    }
}

pub fn stepper_type(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), Error> {
    let types = ui
        .load_components(
            r#"<component name="stepper" scoped props="value:float=0" actions="change" role="spinbutton" style="flex-direction: row; gap: 4">
                 <text class="value">{value}</text>
                 <button on-click="widget:stepper-plus"><text>+</text></button>
               </component>"#,
        )
        .map_err(|_| Error::InvalidArgument("stepper markup"))?;
    widgets.attach_composite(ui, types[0], Stepper)
}
// endregion

fn stepper() {
    let mut ui = base_ui();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let mut widgets = Widgets::new(&mut ui).unwrap();
    stepper_type(&mut ui, &mut widgets).unwrap();
    let root = ui.load_markup(r#"<box><stepper id="s" value="2" on-change="copies"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    widgets.frame(&mut ui);
    let s = ui.find("s").unwrap();
    let plus = ui.select("stepper button").unwrap()[0];
    let a = Action { name: "widget:stepper-plus".into(), event: "click", node: plus, target: plus, ..Default::default() };
    let out = widgets.handle_all(&mut ui, vec![a]);
    assert_eq!(ui.get(s, "value"), Ok(Value::Float(3.0)));
    assert!(out.iter().any(|a| &*a.name == "copies"), "{out:?}");
}
