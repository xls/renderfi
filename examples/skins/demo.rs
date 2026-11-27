//! The skin gallery (examples/skins/skins.rfml): every widget of rf-widgets
//! on one page, in any skin, dark or light. Shared by the window app
//! (apps/skins), the `skins` example of rf-widgets (PNGs) and the tests, so
//! there is one copy of this code.
#![allow(dead_code)]

use renderfi::{Action, Input, Modifiers, NodeId, PointerButton, Ui};
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, VecSource};
use rf_widgets::dock::Dock;
use rf_widgets::property_grid::{Category, Field, PropertySchema};
use rf_widgets::skin::{self, Scheme, Skin};
use rf_widgets::toast::ToastKind;
use rf_widgets::tree_view::{Toggle, TreeModel};
use rf_widgets::{Widgets, check, radio};

/// The text in the code editor.
const CODE: &str = "/// The area of a circle.\nfn area(radius: f64) -> f64 {\n    let pi = 3.14159;\n    pi * radius * radius // r squared\n}\n\nfn main() {\n    println!(\"{}\", area(2.0));\n}\n";

/// The size the pictures of the gallery are made at.
pub const SIZE: (f32, f32) = (1360.0, 860.0);

pub struct Gallery {
    pub widgets: Widgets,
    pub dock: Dock,
    pub skin: Skin,
    pub scheme: Scheme,
}

/// Register the widgets, load the markup with a skin and fill the widgets
/// that show app data (the tree, the property grid, the data grid, the code).
pub fn load(ui: &mut Ui, skin: Skin, scheme: Scheme) -> Gallery {
    rf_widgets::dock::register(ui).expect("dock types");
    rf_widgets::register(ui).expect("widget types");
    rf_widgets::nodegraph::register(ui).expect("node-graph type");
    // the skin first: the page's own rules come after it and win
    skin::set(ui, skin).unwrap_or_else(|e| panic!("skin {}: {e:#?}", skin.name()));
    let markup = match ui.read_asset("skins.rfml") {
        Some(bytes) => String::from_utf8(bytes).expect("skins.rfml is UTF-8"),
        None => include_str!("skins.rfml").to_string(),
    };
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("skins.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    skin::set_scheme(ui, scheme);
    let node = |ui: &Ui, id: &str| ui.find(id).unwrap_or_else(|| panic!("no node #{id}"));
    let dock = Dock::attach(ui, node(ui, "dock")).expect("dock");
    let mut widgets = Widgets::new(ui).expect("widgets");

    // the controls at the top show what is loaded
    radio::set_value(ui, node(ui, "skin"), skin.name()).expect("skin switch");
    check::set_checked(ui, node(ui, "dark"), scheme == Scheme::Dark).expect("scheme switch");

    widgets.set_tree_model(ui, node(ui, "outline"), outline()).expect("tree model");
    let props = node(ui, "props");
    widgets.set_property_schema(ui, props, schema()).expect("schema");
    if let Some(grid) = widgets.property_grid_mut(props) {
        grid.set_value("name", "Lamp");
        grid.set_value("kind", "spot");
        grid.set_value("color", 0xFFFF_D28Au32);
        grid.set_value("power", 650.0);
        grid.set_value("shadows", true);
    }
    datagrid::set_source(ui, node(ui, "grid"), Box::new(orders()));
    rf_widgets::code::set_text(ui, node(ui, "code"), CODE);
    Gallery { widgets, dock, skin, scheme }
}

fn outline() -> TreeModel {
    let mut m = TreeModel::with_toggles(vec![Toggle::visible()]);
    let scene = m.add(None, "Scene");
    let lights = m.add(Some(scene), "Lights");
    let sun = m.add(Some(lights), "Sun");
    m.add(Some(lights), "Lamp");
    let meshes = m.add(Some(scene), "Meshes");
    for name in ["Cube", "Sphere", "Plane"] {
        m.add(Some(meshes), name);
    }
    m.add(Some(scene), "Camera");
    let closed = m.add(None, "Materials");
    m.add(Some(closed), "Copper");
    for id in [scene, lights, meshes] {
        m.set_expanded(id, true);
    }
    m.select_only(sun);
    // everything is visible but the camera
    for id in m.preorder() {
        m.set_flag(id, 0, true);
    }
    if let Some(camera) = m.preorder().into_iter().nth(8) {
        m.set_flag(camera, 0, false);
    }
    m
}

fn schema() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("light", "Light")
                .field(Field::text("name", "Name"))
                .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot")]))
                .field(Field::color("color", "Color"))
                .field(Field::number("power", "Power").range(0.0, 2000.0).step(10.0).precision(0).unit(" W"))
                .field(Field::bool("shadows", "Shadows")),
        )
        .category(Category::new("render", "Render").field(Field::int("samples", "Samples")).collapsed())
}

fn orders() -> VecSource {
    let mut source = VecSource::new(vec![
        Column::text("Customer").width(118.0),
        Column::choice("State", &["new", "paid", "sent"]).width(64.0),
        Column::number("Total", 2).width(86.0).prefix("$").thousands().aggregate(Aggregate::Sum),
        Column::bool("Gift").width(44.0),
    ]);
    let rows: [(&str, &str, f64, bool); 7] = [
        ("Ada Lovelace", "paid", 1299.5, false),
        ("Grace Hopper", "new", 49.0, true),
        ("Alan Turing", "sent", 20480.0, false),
        ("Edsger Dijkstra", "paid", 310.25, false),
        ("Barbara Liskov", "new", 742.8, true),
        ("Donald Knuth", "sent", 88.0, false),
        ("Margaret Hamilton", "paid", 1969.0, true),
    ];
    source.extend(rows.map(|(name, state, total, gift)| vec![name.into(), state.into(), total.into(), CellValue::Bool(gift)]));
    source
}

impl Gallery {
    /// Feed one input event; the gallery's own actions are handled here.
    pub fn input(&mut self, ui: &mut Ui, event: renderfi::Input) {
        let actions = self.widgets.input(ui, event);
        self.handle_all(ui, actions);
    }

    /// Actions that did not come from [`Gallery::input`] (a screen reader
    /// asked for them).
    pub fn actions(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        let rest = self.widgets.handle_all(ui, actions);
        self.handle_all(ui, rest);
    }

    /// After every `Ui::update`: popups, tooltips, new widgets, the dock.
    /// True: something changed, draw again.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let widgets = self.widgets.frame(ui);
        let actions = self.widgets.take_actions();
        self.handle_all(ui, actions);
        self.dock.frame(ui) || widgets
    }

    fn handle_all(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        for a in actions {
            if !self.dock.handle(ui, &a) {
                self.handle(ui, &a);
            }
        }
    }

    /// For pictures and tests: frames until the widgets have built their
    /// parts, then past the animations.
    pub fn settle(&mut self, ui: &mut Ui) {
        let (w, h) = SIZE;
        for _ in 0..4 {
            ui.update(w, h);
            self.frame(ui);
        }
        ui.set_time(ui.now() + 2.0);
        for _ in 0..2 {
            ui.update(w, h);
            self.frame(ui);
        }
        ui.update(w, h);
    }

    /// Move the pointer to the middle of `node` and click.
    pub fn click(&mut self, ui: &mut Ui, node: NodeId) {
        let Some(r) = ui.screen_rect(node) else { return };
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        self.input(ui, Input::PointerMove { x, y });
        self.input(ui, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        self.input(ui, Input::PointerUp { x, y, button: PointerButton::Primary });
        self.settle(ui);
    }

    /// The things that lie over the page: the dialog, toasts and the File menu.
    pub fn show_overlays(&mut self, ui: &mut Ui) {
        self.open_dialog(ui);
        self.show_toasts(ui);
        self.settle(ui);
        let menu = node(ui, "menu-file");
        self.click(ui, menu);
    }

    /// Show another skin. The page is not loaded again: only the skin's
    /// stylesheet changes.
    pub fn set_skin(&mut self, ui: &mut Ui, skin: Skin) {
        if skin::set(ui, skin).is_ok() {
            self.skin = skin;
        }
    }

    pub fn set_scheme(&mut self, ui: &mut Ui, scheme: Scheme) {
        skin::set_scheme(ui, scheme);
        self.scheme = scheme;
    }

    /// Open the gallery's dialog.
    pub fn open_dialog(&mut self, ui: &mut Ui) {
        if let Some(d) = ui.find("dialog") {
            let _ = ui.set(d, "open", true);
        }
    }

    /// Show one toast of every kind.
    pub fn show_toasts(&mut self, ui: &mut Ui) {
        let _ = self.widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 0.0);
        if let Ok(t) = self.widgets.toast(ui, "12 objects deleted", ToastKind::Info, 0.0) {
            let _ = self.widgets.toast_action(ui, t, "Undo", "edit.undo");
        }
        let _ = self.widgets.toast(ui, "Render failed: no camera", ToastKind::Error, 0.0);
    }

    fn handle(&mut self, ui: &mut Ui, a: &Action) {
        match (&*a.name, a.event) {
            ("gallery.skin", "change") => {
                let name = radio::value(ui, a.node);
                if let Some(skin) = Skin::ALL.into_iter().find(|s| s.name() == name) {
                    self.set_skin(ui, skin);
                }
            }
            ("gallery.scheme", "change") => {
                let scheme = if check::checked(ui, a.node) { Scheme::Dark } else { Scheme::Light };
                self.set_scheme(ui, scheme);
            }
            ("gallery.toast", "click") => {
                let _ = self.widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 4.0);
            }
            ("gallery.dialog", "click") => self.open_dialog(ui),
            ("gallery.filter", "change") => {
                if let (Some(tree), Ok(text)) = (ui.find("outline"), ui.get(a.node, "value")) {
                    let _ = ui.set(tree, "filter", text);
                }
            }
            _ => {}
        }
    }
}

/// The node with this id (the gallery's markup has it).
pub fn node(ui: &Ui, id: &str) -> NodeId {
    ui.find(id).unwrap_or_else(|| panic!("no node #{id}"))
}
