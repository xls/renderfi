//! Renders the second widget pack (toolbar, tabs, accordion, radio,
//! segmented, progress, spinner, breadcrumbs, search and password fields)
//! in the dark and the light theme, to look at them without a window.
//! Everything is headless: the input events go only to the `Ui`.
//!
//!   cargo run --release -p rf-widgets --example widget_pack2   # -> out/widget-pack2-*.png

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_widgets::Widgets;

const W: f32 = 940.0;
const H: f32 = 560.0;

const MARKUP: &str = r##"
<box id="root" class="app">
  <toolbar id="tools" class="tools" orientation="vertical" label="Tools" on-change="tool">
    <button group="tool" on-click="tool.select" tooltip="Select"><svg src="select"/></button>
    <button group="tool" checked on-click="tool.move" tooltip="Move"><svg src="move"/></button>
    <button group="tool" on-click="tool.rotate" tooltip="Rotate"><svg src="rotate"/></button>
    <button group="tool" on-click="tool.scale" tooltip="Scale"><svg src="scale"/></button>
    <toolbar-separator/>
    <button on-click="tool.extrude" tooltip="Extrude"><svg src="extrude"/></button>
    <button on-click="tool.knife" tooltip="Knife"><svg src="knife"/></button>
  </toolbar>
  <box class="main">
    <toolbar id="bar" class="bar" label="Edit" on-change="mode">
      <button on-click="file.new" tooltip="New"><text>New</text></button>
      <button on-click="file.open"><text>Open</text></button>
      <button on-click="file.save"><text>Save</text></button>
      <toolbar-separator/>
      <button group="mode" checked on-click="mode.object"><text>Object</text></button>
      <button group="mode" on-click="mode.edit"><text>Edit</text></button>
      <button group="mode" on-click="mode.sculpt"><text>Sculpt</text></button>
      <toolbar-separator/>
      <toggle id="snap" on-change="snap">Snap</toggle>
      <button on-click="view.frame"><text>Frame all</text></button>
      <button on-click="view.render"><text>Render</text></button>
    </toolbar>
    <breadcrumbs id="path" class="path">
      <crumb on-click="go" value="/">Home</crumb>
      <crumb on-click="go" value="/projects">Projects</crumb>
      <crumb on-click="go" value="/projects/renderfi">renderfi</crumb>
      <crumb on-click="go" value="/projects/renderfi/crates">crates</crumb>
      <crumb on-click="go" value="/projects/renderfi/crates/rf-widgets">rf-widgets</crumb>
      <crumb>widgets.css</crumb>
    </breadcrumbs>
    <box class="columns">
      <box class="column">
        <tabs id="tabs" class="card tabs" closable on-change="page" on-close="page.close">
          <tab title="Scene"><text class="muted">Objects, cameras and lights.</text></tab>
          <tab title="Render"><text class="muted">Engine, samples, denoising.</text></tab>
          <tab title="Output"><text class="muted">Resolution and file format.</text></tab>
          <tab title="View Layer"><text class="muted">Passes and filters.</text></tab>
          <tab title="World"><text class="muted">Sky and fog.</text></tab>
          <tab title="Physics"><text class="muted">Rigid bodies.</text></tab>
        </tabs>
        <accordion id="acc" class="card" multiple on-change="section">
          <accordion-section title="Transform" open>
            <box class="row"><text class="label">Location</text><number-field value="1.25" precision="2" unit=" m" class="grow"/></box>
            <box class="row"><text class="label">Rotation</text><number-field value="45" precision="0" unit="°" class="grow"/></box>
          </accordion-section>
          <accordion-section title="Material" open>
            <box class="row"><text class="label">Roughness</text><slider value="0.35" class="grow"/></box>
          </accordion-section>
          <accordion-section title="Modifiers"><checkbox checked>Bevel</checkbox></accordion-section>
        </accordion>
      </box>
      <box class="column">
        <box class="card">
          <text class="title">Shading</text>
          <radio-group id="shading" value="solid" on-change="shading">
            <radio value="wire">Wireframe</radio>
            <radio value="solid">Solid</radio>
            <radio value="rendered">Rendered</radio>
          </radio-group>
          <box class="row">
            <segmented id="view" value="grid" on-change="view">
              <segment value="list"><text>List</text></segment>
              <segment value="grid"><text>Grid</text></segment>
              <segment value="columns"><text>Columns</text></segment>
            </segmented>
            <segmented id="align" value="move">
              <segment value="select" tooltip="Select"><svg src="select"/></segment>
              <segment value="move" tooltip="Move"><svg src="move"/></segment>
              <segment value="rotate" tooltip="Rotate"><svg src="rotate"/></segment>
            </segmented>
          </box>
        </box>
        <box class="card">
          <text class="title">Progress</text>
          <box class="row"><progress id="bake" class="grow" value="0.4"/><text class="muted">40%</text></box>
          <box class="row"><progress class="grow" indeterminate/><spinner/><text class="muted">Baking…</text></box>
        </box>
        <box class="card">
          <text class="title">Fields</text>
          <search-field id="find" placeholder="Search objects…"/>
          <search-field id="find2" placeholder="Search…" text="cube"/>
          <password-field id="pw" placeholder="Password" text="hunter22"/>
          <password-field id="pw2" placeholder="Password" text="hunter22" revealed/>
        </box>
      </box>
    </box>
  </box>
</box>"##;

const LOOK: &str = r##"
.app { flex-direction: row; background-color: var(--rf-bg); color: var(--rf-fg); font-size: 12; padding: 8; gap: 8 }
.tools { width: 40; padding: 4; gap: 4; border-radius: 6; background-color: var(--rf-panel) }
.tools > button { width: 32; height: 32; border-radius: 6; background-color: var(--rf-button) }
.tools > button:hover { background-color: var(--rf-button-hover) }
.tools > button:checked { background-color: var(--rf-accent) }
.tools > button > svg { width: 18; height: 18 }
.main, .column, .card, .tabs { flex-direction: column }
.main { flex-grow: 1; flex-basis: 0; min-width: 0; gap: 8 }
.bar { width: 400; border-radius: 6; background-color: var(--rf-panel) }
.path { width: 420; padding: 0 4; border-radius: 6; background-color: var(--rf-panel) }
.columns { flex-direction: row; gap: 8; flex-grow: 1; min-height: 0 }
.column { flex-grow: 1; flex-basis: 0; min-width: 0; gap: 8 }
.card { padding: 10; gap: 8; border-radius: 6; background-color: var(--rf-panel) }
.tabs { padding: 0; overflow: hidden; height: 120; width: 400 }
.title { font-weight: bold }
.muted { color: var(--rf-muted) }
.row { flex-direction: row; align-items: center; gap: 8 }
.label { width: 70; color: var(--rf-muted) }
.grow { flex-grow: 1; flex-basis: 0; min-width: 0 }
"##;

const ICONS: &[(&str, &str)] = &[
    ("select", include_str!("../../../examples/modeler/icons/select.svg")),
    ("move", include_str!("../../../examples/modeler/icons/move.svg")),
    ("rotate", include_str!("../../../examples/modeler/icons/rotate.svg")),
    ("scale", include_str!("../../../examples/modeler/icons/scale.svg")),
    ("extrude", include_str!("../../../examples/modeler/icons/extrude.svg")),
    ("knife", include_str!("../../../examples/modeler/icons/knife.svg")),
];

fn main() {
    std::fs::create_dir_all("out").unwrap();
    for theme in ["dark", "light"] {
        shot(theme, "all", |_, _| {});
        // the overflow menu of the toolbar, and the collapsed breadcrumbs' menu
        shot(theme, "toolbar-menu", |ui, w| click(ui, w, last_child(ui, "bar")));
        shot(theme, "crumbs-menu", |ui, w| {
            let more = rf_widgets::tree::children(ui, ui.find("path").unwrap())[2];
            click(ui, w, more)
        });
        // a tooltip at the side of the vertical toolbar
        shot(theme, "tooltip", |ui, w| {
            let rotate = rf_widgets::tree::children(ui, ui.find("tools").unwrap())[2];
            let (x, y) = center(ui, rotate);
            w.input(ui, Input::PointerMove { x, y });
            frame(ui, w);
            ui.set_time(ui.now() + 1.0);
        });
        // keys: focus the tabs, step to the third tab; type in the search field
        shot(theme, "keys", |ui, w| {
            let tabs = ui.find("tabs").unwrap();
            let strip = rf_widgets::tree::children(ui, tabs)[0];
            let list = rf_widgets::tree::children(ui, strip)[1];
            click(ui, w, rf_widgets::tree::children(ui, list)[0]);
            for _ in 0..2 {
                key(ui, w, Key::Right);
            }
            click(ui, w, ui.find("find").unwrap());
            w.input(ui, Input::Text("lamp".into()));
            frame(ui, w);
        });
    }
}

/// Load the demo, do `act`, render to out/widget-pack2-<name>-<theme>.png.
fn shot(theme: &str, name: &str, act: impl FnOnce(&mut Ui, &mut Widgets)) {
    let mut ui = Ui::with_threads(0);
    ui.set_time(0.0);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    for (name, src) in ICONS {
        ui.add_svg(name, src).unwrap();
    }
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let themes = [("dark", include_str!("../../../examples/modeler/themes/dark.css")), ("light", include_str!("../../../examples/modeler/themes/light.css"))];
    ui.set_stylesheet("theme", themes.iter().find(|t| t.0 == theme).unwrap().1).unwrap();
    ui.set_stylesheet("look", LOOK).unwrap();
    let root = ui.load_markup(MARKUP).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    frame(&mut ui, &mut w);
    act(&mut ui, &mut w);
    frame(&mut ui, &mut w);
    // past the transitions and the popups' fade-in
    ui.set_time(ui.now() + 1.0);
    frame(&mut ui, &mut w);
    let path = format!("out/widget-pack2-{name}-{theme}.png");
    ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
    for warning in ui.take_warnings() {
        eprintln!("{name}: {warning}");
    }
    println!("{path}");
}

fn frame(ui: &mut Ui, w: &mut Widgets) {
    for _ in 0..4 {
        ui.update(W, H);
        w.frame(ui);
    }
    ui.update(W, H);
}

fn center(ui: &Ui, n: renderfi::NodeId) -> (f32, f32) {
    let r = ui.layout(n).unwrap().rect;
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn last_child(ui: &Ui, id: &str) -> renderfi::NodeId {
    *rf_widgets::tree::children(ui, ui.find(id).unwrap()).last().unwrap()
}

fn click(ui: &mut Ui, w: &mut Widgets, node: renderfi::NodeId) {
    let (x, y) = center(ui, node);
    w.input(ui, Input::PointerMove { x, y });
    w.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    w.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
    frame(ui, w);
}

fn key(ui: &mut Ui, w: &mut Widgets, key: Key) {
    w.input(ui, Input::Key { key: key.clone(), pressed: true, mods: Modifiers::default() });
    w.input(ui, Input::Key { key, pressed: false, mods: Modifiers::default() });
    frame(ui, w);
}
