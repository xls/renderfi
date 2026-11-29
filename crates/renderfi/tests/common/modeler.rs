//! Loads the markup modeler (examples/modeler). Shared by tests, examples
//! and benchmarks of many crates, and by the modeler app, so there is one
//! copy of this code.
//!
//! The modeler's timeline panel is app code (apps/modeler/crates/timeline).
//! This loader does not know it: the app gives it as a [`Panel`] (see
//! apps/modeler/src/modeler.rs). Without one, the `<timeline>` node of the
//! markup is an empty box.
#![allow(dead_code)]

use renderfi::{NodeId, Ui};
use std::path::{Path, PathBuf};

// The dock and the other widgets (crates/rf-widgets).
use rf_widgets as widgets;

/// The loaded modeler: its root node, and the parts that take input.
pub struct Modeler {
    pub root: NodeId,
    pub widgets: widgets::Widgets,
}

impl Modeler {
    /// One frame as an app runs it: lay out, then let the widgets react
    /// (parts that depend on sizes are made). Returns true if something
    /// changed.
    pub fn frame(&mut self, ui: &mut Ui, width: f32, height: f32) -> bool {
        ui.update(width, height);
        self.widgets.frame(ui)
    }
}

/// A panel that an app adds to the modeler: the modeler app's timeline.
pub struct Panel {
    /// The node type of the panel in the markup (`timeline`). It is also
    /// the name of the panel's stylesheet.
    pub name: &'static str,
    /// Its stylesheet. It goes after the widgets' look and before
    /// modeler.css, so modeler.css can change it.
    pub style: &'static str,
    /// Registers its node types. It is called after the widget types are
    /// registered and before the markup loads.
    pub register: fn(&mut Ui),
}

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modeler")
}

/// A file of the modeler's assets: the app's bundle, or examples/modeler
/// on disk when the Ui has no assets yet (tests).
fn read(ui: &Ui, rel: &str) -> String {
    let bytes = ui.read_asset(rel).unwrap_or_else(|| panic!("{rel}: not in the assets"));
    String::from_utf8(bytes).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Build the modeler with a theme ("dark", "light") and a language ("en", "de").
/// Without the [`Modeler`] parts nothing reacts to sizes: use [`open`] or
/// [`load_sized`] for a complete picture.
pub fn load(ui: &mut Ui, theme: &str, lang: &str) -> NodeId {
    open(ui, theme, lang).root
}

/// Load, lay out at `width x height` and let the widgets react (like an
/// app's first frames): parts that depend on sizes are made.
#[allow(dead_code)]
pub fn load_sized(ui: &mut Ui, theme: &str, lang: &str, width: f32, height: f32) -> NodeId {
    let mut m = open(ui, theme, lang);
    for _ in 0..3 {
        m.frame(ui, width, height);
    }
    m.root
}

/// Build the modeler and give back its parts, for apps that take input.
pub fn open(ui: &mut Ui, theme: &str, lang: &str) -> Modeler {
    open_with(ui, theme, lang, None)
}

/// [`open`] with the app's own panel. The app fills the panel's node after
/// this returns.
pub fn open_with(ui: &mut Ui, theme: &str, lang: &str, panel: Option<&Panel>) -> Modeler {
    if !ui.has_assets() {
        ui.set_assets(renderfi::DirAssets::new(dir()));
    }
    set_theme(ui, theme);
    // every icons/<name>.svg becomes <svg src="name"/>
    for p in ui.asset_list("icons") {
        let name = p.trim_start_matches("icons/").trim_end_matches(".svg").to_string();
        let svg = read(ui, &p);
        ui.add_svg(&name, &svg).unwrap_or_else(|e| panic!("{p}: {e:?}"));
    }
    // the widgets' default look first, so modeler.css can change it
    ui.set_stylesheet("widgets", widgets::STYLE).unwrap_or_else(|e| panic!("widgets: {e:?}"));
    if let Some(p) = panel {
        ui.set_stylesheet(p.name, p.style).unwrap_or_else(|e| panic!("{}: {e:?}", p.name));
    }
    // from files: with RF_ASSETS_DIR they reload when edited
    ui.set_stylesheet_file("modeler", "modeler.css").unwrap_or_else(|e| panic!("{e}"));
    // every language of lang/ is known with its file (the inspector shows
    // them side by side, and the layout editor writes their changes back);
    // `lang` is the one on show
    let mut files: Vec<String> = ui.asset_list("lang").into_iter().filter(|p| p.ends_with(".lang")).collect();
    files.sort();
    for p in files {
        let code = p.trim_start_matches("lang/").trim_end_matches(".lang").to_string();
        if code != lang {
            ui.add_language_file(&code, &p).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    ui.load_language_file(lang, &format!("lang/{lang}.lang")).unwrap_or_else(|e| panic!("{e}"));
    ui.set_data("status.args", "name=Cube; verts=8");
    ui.set_data("status.hint", "");
    ui.set_data("status.backend", "backend: fatmap (CPU)");
    // the 3D views show app pixels; the app renders them (apps/modeler/src/views.rs)
    for v in ["top", "front", "right", "persp"] {
        ui.set_image(&format!("view-{v}-3d"), 1, 1, vec![0xFF2A_2D33]);
    }
    // the thumbnails of the Materials panel's maps (apps/modeler/src/materials.rs)
    for map in ["base", "metal-rough", "normal", "occlusion", "emissive"] {
        ui.set_image(&format!("mat-map-{map}"), 1, 1, vec![0]);
    }
    register_view_stand_in(ui);
    // the markup uses the dock and widget node types
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::unstyled()).expect("widget types");
    match panel {
        Some(p) => (p.register)(ui),
        None => register_timeline_stand_in(ui),
    }
    // not load_markup_file: the app keeps node ids, so a changed file needs
    // a restart. The nodes know their file all the same: the inspector
    // shows modeler.rfml:42, and the layout editor (View > Edit Layout)
    // changes the nodes in place and writes the file.
    let root = ui.load_markup_as(&read(ui, "modeler.rfml"), "modeler.rfml").unwrap_or_else(|e| panic!("modeler.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    // add the tab strips and the handles. This `Dock` is dropped: an app that
    // takes input makes its own with `Dock::attach` (see apps/modeler).
    widgets::dock::Dock::attach(ui, dock_node(ui)).unwrap_or_else(|e| panic!("dock: {e}"));
    // build the widgets' parts (arrows, thumbs, ...)
    let mut widgets = widgets::Widgets::new(ui).unwrap_or_else(|e| panic!("widgets: {e}"));
    fill_outliner(ui, &mut widgets);
    fill_properties(ui, &mut widgets);
    Modeler { root, widgets }
}

/// The markup's `<timeline>` is the modeler app's timeline panel. Tests
/// and examples without it get an empty box in its place.
fn register_timeline_stand_in(ui: &mut Ui) {
    if widgets::tree::type_id(ui, "timeline").is_err() {
        widgets::tree::add_type(ui.context_mut(), "timeline", "box", "A stand-in for the modeler app's timeline panel.", &[], vec![]).expect("timeline stand-in");
    }
}

/// A stand-in for the modeler's 3D view widget: it shows the image
/// `<id>-3d` and nothing else.
struct ViewStandIn(String);

impl renderfi::NativeWidget for ViewStandIn {
    fn paint(&mut self, cx: &mut renderfi::WidgetCx, p: &mut renderfi::native::Painter) {
        let s = cx.size();
        p.image(&self.0, renderfi::native::Rect::new(0.0, 0.0, s.width, s.height));
    }
}

/// The markup's `<viewport-3d>` is a native widget of the modeler app
/// (apps/modeler/src/viewport.rs), registered by the app before it loads
/// the markup. Tests and examples that only show the UI have no such
/// type: they get a stand-in that shows the view's image.
fn register_view_stand_in(ui: &mut Ui) {
    let ctx = ui.context();
    if ctx.lookup_atom("viewport-3d").is_some_and(|name| ctx.registry().find(name).is_some()) {
        return;
    }
    let props = vec![renderfi::native::prop("view", renderfi::Kind::String, "persp"), renderfi::native::prop("shading", renderfi::Kind::String, "solid")];
    ui.register_native("viewport-3d", "box", props, &[], |cx| Box::new(ViewStandIn(format!("{}-3d", cx.prop_string("id"))))).expect("viewport-3d");
}

/// The outliner's tree-view.
pub fn outliner_node(ui: &Ui) -> NodeId {
    ui.find("outliner-tree").expect("modeler.rfml has a #outliner-tree")
}

/// Give the outliner its demo scene. Each `Widgets` keeps its own models,
/// so an app that makes its own `Widgets` calls this again.
pub fn fill_outliner(ui: &mut Ui, w: &mut widgets::Widgets) {
    let tree = outliner_node(ui);
    w.set_tree_model(ui, tree, outliner_model()).unwrap_or_else(|e| panic!("outliner: {e}"));
}

/// Scene Collection > Camera, Light, Cube > Bevel modifier, Suzanne, and a
/// "Big collection" of 10,000 items (100 groups of 99 objects) to show
/// that a large scene stays fast. Cube is selected.
pub fn outliner_model() -> widgets::tree_view::TreeModel {
    use widgets::tree_view::{Toggle, TreeModel};
    let mut m = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
    let scene = m.add_with_icon(None, "Scene Collection", "ol-collection");
    m.add_with_icon(Some(scene), "Camera", "ol-camera");
    m.add_with_icon(Some(scene), "Light", "ol-light");
    let cube = m.add_with_icon(Some(scene), "Cube", "ol-mesh");
    m.add_with_icon(Some(cube), "Bevel modifier", "ol-modifier");
    m.add_with_icon(Some(scene), "Suzanne", "ol-mesh");
    let big = m.add_with_icon(Some(scene), "Big collection", "ol-collection");
    for g in 0..100 {
        let group = m.add_with_icon(Some(big), format!("Group {g:02}"), "ol-collection");
        for o in 0..99 {
            m.add_with_icon(Some(group), format!("Object {:04}", g * 99 + o), "ol-mesh");
        }
    }
    m.set_expanded(scene, true);
    m.set_expanded(cube, true);
    // everything is visible; nothing is locked
    for id in m.preorder() {
        m.set_flag(id, 0, true);
    }
    m.select_only(cube);
    m
}

/// The Properties panel's property-grid.
pub fn properties_node(ui: &Ui) -> NodeId {
    ui.find("props").expect("modeler.rfml has a #props")
}

/// Give the Properties panel its schema and the values of the selected
/// object. Each `Widgets` keeps its own grids, so an app that makes its
/// own `Widgets` calls this again.
pub fn fill_properties(ui: &mut Ui, w: &mut widgets::Widgets) {
    let grid = properties_node(ui);
    w.set_property_schema(ui, grid, properties_schema()).unwrap_or_else(|e| panic!("properties: {e}"));
    let g = w.property_grid_mut(grid).expect("the grid was just made");
    g.set_value("location", [0.0, 1.25, 0.0]);
    g.set_value("rotation", [0.0, 45.0, 0.0]);
    g.set_value("scale", [1.0, 1.0, 1.0]);
    g.set_value("color", 0xFFB8_7333u32);
    g.set_value("metallic", 1.0);
    g.set_value("roughness", 0.35);
    g.set_value("bevel", true);
    g.set_value("subdivision", false);
}

/// What the Properties panel shows for a mesh object: Transform, Material
/// and Modifiers. The labels come from the language tables.
pub fn properties_schema() -> widgets::property_grid::PropertySchema {
    use widgets::property_grid::{Category, Field, PropertySchema};
    PropertySchema::new()
        .category(
            Category::new("transform", "Transform")
                .title_key("panel.transform")
                .field(Field::vec3("location", "Location").label_key("field.location").unit(" m").step(0.1).precision(2).default([0.0, 0.0, 0.0]))
                .field(Field::vec3("rotation", "Rotation").label_key("field.rotation").unit("°").step(5.0).precision(0).default([0.0, 0.0, 0.0]))
                .field(Field::vec3("scale", "Scale").label_key("field.scale").step(0.1).default([1.0, 1.0, 1.0])),
        )
        .category(
            Category::new("material", "Material")
                .title_key("panel.material")
                .field(Field::color("color", "Base Color").label_key("field.color").default(0xFF80_8080u32).doc("Base color"))
                .field(Field::number("metallic", "Metallic").label_key("field.metallic").range(0.0, 1.0).step(0.05).slider().default(0.0))
                .field(Field::number("roughness", "Roughness").label_key("field.roughness").range(0.0, 1.0).step(0.05).slider().default(0.5)),
        )
        .category(
            Category::new("modifiers", "Modifiers")
                .title_key("panel.modifiers")
                .field(Field::bool("bevel", "Bevel").label_key("mod.bevel").inline().default(false))
                .field(Field::bool("subdivision", "Subdivision").label_key("mod.subdivision").inline().default(false)),
        )
}

/// The `<dock>` of the work area.
pub fn dock_node(ui: &Ui) -> NodeId {
    ui.find("dock").expect("modeler.rfml has a #dock")
}

/// Swap the theme. The theme slot keeps its place in the cascade.
pub fn set_theme(ui: &mut Ui, theme: &str) {
    ui.set_stylesheet_file("theme", &format!("themes/{theme}.css")).unwrap_or_else(|e| panic!("{e}"));
}
