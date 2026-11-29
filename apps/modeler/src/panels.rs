//! The panels around the 3D views, bound to the document: the outliner
//! (the scene's hierarchy), the Properties panel (transform, mesh numbers,
//! material), the header (mode, tool, pivot, orientation, snapping) and
//! the status bar.
//!
//! Two directions:
//!
//! - [`Panels::sync`] runs once per frame. It does nothing unless the
//!   document's `revision` moved; then it writes what changed into the
//!   widgets (a new tree model only when the hierarchy changed).
//! - The `outliner_*`, `property_*` and `header` functions take what the
//!   user did in a panel and change the document, each as one undo step.

use crate::doc::{Doc, Flag, Mode, Orientation, Pivot, SnapTo, Tool};
use crate::nav::NavPreset;
use mesh::{MapSlot, ObjectId, SelectMode};
use renderfi::schema::PropValue;
use renderfi::{Action, NodeId, Ui, Value, atoms};
use rf_widgets::property_grid::{Category, Field, PropertyChange, PropertySchema};
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel};
use rf_widgets::{Widgets, check, select, toolbar};

/// One object as the outliner shows it: what makes the tree new.
#[derive(Clone, PartialEq)]
struct Row {
    id: ObjectId,
    depth: usize,
    name: String,
    visible: bool,
    selectable: bool,
    /// Hidden by itself or by an object above it: the row is dimmed.
    hidden: bool,
}

pub struct Panels {
    /// The document revision the panels show.
    seen: u64,
    rows: Vec<Row>,
    /// The tree item of each row.
    items: Vec<ItemId>,
    /// The status text the bar shows (to set data only when it changes).
    status: (String, String),
    /// The material names the Properties select lists.
    material_names: Vec<String>,
    /// The image (pointer) each map thumbnail of the Properties panel shows.
    thumbs: [Option<usize>; 5],
}

/// The Properties panel for an object: transform, mesh numbers, material.
pub fn properties_schema() -> PropertySchema {
    let count = |id: &str, label: &str, key: &str| Field::text(id, label).label_key(key).read_only();
    PropertySchema::new()
        .category(
            Category::new("transform", "Transform")
                .title_key("panel.transform")
                .field(Field::vec3("location", "Location").label_key("field.location").unit(" m").step(0.1).precision(3).default([0.0, 0.0, 0.0]))
                .field(Field::vec3("rotation", "Rotation").label_key("field.rotation").unit("°").step(5.0).precision(1).default([0.0, 0.0, 0.0]))
                .field(Field::vec3("scale", "Scale").label_key("field.scale").step(0.1).precision(3).default([1.0, 1.0, 1.0])),
        )
        .category(
            Category::new("mesh", "Mesh")
                .title_key("panel.mesh")
                .field(count("verts", "Vertices", "field.verts"))
                .field(count("edges", "Edges", "field.edges"))
                .field(count("faces", "Faces", "field.faces"))
                .field(count("tris", "Triangles", "field.tris")),
        )
        .category(
            Category::new("material", "Material")
                .title_key("panel.material")
                .slot("prop-mat")
                .field(Field::color("color", "Base Color").label_key("field.color").default(0xFF80_8080u32).doc("Base color"))
                .field(Field::number("metallic", "Metallic").label_key("field.metallic").range(0.0, 1.0).step(0.05).slider().default(0.0))
                .field(Field::number("roughness", "Roughness").label_key("field.roughness").range(0.0, 1.0).step(0.05).slider().default(0.5))
                .field(Field::color("emissive", "Emissive").label_key("field.emissive").default(0xFF00_0000u32))
                .field(Field::choice("alpha-mode", "Alpha Mode", &[("opaque", "Opaque"), ("mask", "Mask"), ("blend", "Blend")]).label_key("field.alpha-mode").default("opaque")),
        )
}

/// A color of a color field (sRGB, 0xAARRGGBB) as a linear glTF factor.
pub fn linear_color(c: u32) -> [f32; 4] {
    let f = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    let lin = |shift: u32| mesh::material::srgb_to_linear(f(shift));
    [lin(16), lin(8), lin(0), f(24)]
}

fn set_select(ui: &mut Ui, id: &str, value: &str) {
    if let Some(n) = ui.find(id)
        && select::value(ui, n) != value
    {
        let _ = select::set_value(ui, n, value);
    }
}

impl Panels {
    /// Give the Properties panel the modeler's schema. The first `sync`
    /// fills everything.
    pub fn new(ui: &mut Ui, widgets: &mut Widgets) -> Panels {
        if let Some(grid) = ui.find("props") {
            widgets.set_property_schema(ui, grid, properties_schema()).expect("properties");
        }
        for slot in MapSlot::ALL {
            let name = format!("prop-map-{}", slot.name());
            ui.set_image(&name, 1, 1, vec![0]);
            if let Some(n) = ui.find(&format!("prop-thumb-{}", slot.name())) {
                let _ = ui.set(n, "src", name);
            }
        }
        Panels { seen: 0, rows: Vec::new(), items: Vec::new(), status: Default::default(), material_names: Vec::new(), thumbs: [None; 5] }
    }

    fn object(&self, item: ItemId) -> Option<ObjectId> {
        self.items.iter().position(|&i| i == item).map(|i| self.rows[i].id)
    }

    /// Show the document in the panels. True when something was written.
    pub fn sync(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &Doc) -> bool {
        if doc.revision == self.seen {
            return false;
        }
        self.seen = doc.revision;
        self.sync_outliner(ui, widgets, doc);
        self.sync_properties(ui, widgets, doc);
        self.sync_header(ui, doc);
        // the status bar: the selection, and the hints of the running tool
        let hint = if doc.status.is_empty() { default_hint(doc).to_string() } else { doc.status.clone() };
        let status = (doc.status_args(), hint);
        if status != self.status {
            ui.set_data("status.args", status.0.clone());
            ui.set_data("status.hint", status.1.clone());
            self.status = status;
        }
        true
    }

    fn sync_outliner(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &Doc) {
        let Some(tree) = ui.find("outliner-tree") else { return };
        let scene = doc.scene();
        let rows: Vec<Row> = scene
            .hierarchy()
            .into_iter()
            .filter_map(|(id, depth)| scene.get(id).map(|o| Row { id, depth, name: o.name.clone(), visible: o.visible, selectable: o.selectable, hidden: !scene.is_visible(id) }))
            .collect();
        if rows != self.rows {
            // the hierarchy, a name or a switch changed: a new model. The
            // objects the user closed stay closed (a new object is open).
            let old = widgets.tree_model(tree);
            let closed: Vec<_> = self.rows.iter().zip(&self.items).filter(|(_, i)| old.is_some_and(|m| m.contains(**i) && !m.item(**i).expanded && !m.item(**i).children().is_empty())).map(|(r, _)| r.id).collect();
            let mut model = TreeModel::with_toggles(vec![Toggle::visible(), Toggle::lock()]);
            let mut items: Vec<ItemId> = Vec::with_capacity(rows.len());
            for (i, row) in rows.iter().enumerate() {
                // the parent is the last row before this one that is one level up
                let parent = (0..i).rev().find(|&p| rows[p].depth + 1 == row.depth).map(|p| items[p]);
                let item = model.add_with_icon(parent, row.name.clone(), "ol-mesh");
                if row.hidden {
                    model.item_mut(item).kind = "hidden".into();
                }
                model.set_flag(item, 0, row.visible);
                model.set_flag(item, 1, !row.selectable);
                model.set_expanded(item, !closed.contains(&row.id));
                items.push(item);
            }
            let _ = widgets.set_tree_model(ui, tree, model);
            (self.rows, self.items) = (rows, items);
        }
        let Some(model) = widgets.tree_model_mut(tree) else { return };
        let wanted: Vec<ItemId> = self.rows.iter().zip(&self.items).filter(|(r, _)| scene.is_selected(r.id)).map(|(_, &i)| i).collect();
        let active = scene.active().and_then(|a| self.rows.iter().position(|r| r.id == a)).map(|i| self.items[i]);
        let mut have = model.selected();
        have.sort();
        let mut sorted = wanted.clone();
        sorted.sort();
        if have != sorted || model.active() != active {
            model.clear_selection();
            wanted.iter().for_each(|&i| _ = model.set_selected(i, true));
            model.set_active(active);
        }
    }

    fn sync_properties(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &Doc) {
        let scene = doc.scene();
        let active = scene.active().and_then(|id| Some((id, scene.get(id)?)));
        // no active object: the panel shows nothing (as in Blender), not
        // the numbers of the object that was active before
        if let Some(grid) = ui.find("props") {
            let _ = ui.set_class(grid, "nothing", active.is_none());
        }
        let Some((id, object)) = active else { return };
        self.sync_material_section(ui, doc);
        let Some(grid) = ui.find("props").and_then(|g| widgets.property_grid_mut(g)) else { return };
        if let Some([location, rotation, scale]) = doc.transform_fields(id) {
            grid.set_value("location", location);
            grid.set_value("rotation", rotation);
            grid.set_value("scale", scale);
        }
        let stats = object.mesh.as_deref().map(|m| m.stats());
        for (field, n) in [("verts", stats.map(|s| s.verts)), ("edges", stats.map(|s| s.edges)), ("faces", stats.map(|s| s.faces)), ("tris", stats.map(|s| s.tris))] {
            grid.set_value(field, n.map_or("—".to_string(), |n| n.to_string()).as_str());
        }
        let material = scene.material(object.material);
        grid.set_value("color", crate::shading::srgb_color(material.base_color));
        grid.set_value("metallic", material.metallic as f64);
        grid.set_value("roughness", material.roughness as f64);
        grid.set_value("emissive", crate::materials::emissive_color(material));
        grid.set_value("alpha-mode", material.alpha.name());
    }

    /// The material select, the map thumbnails and their names for the
    /// active object.
    fn sync_material_section(&mut self, ui: &mut Ui, doc: &Doc) {
        let scene = doc.scene();
        let index = scene.active().and_then(|id| scene.get(id)).and_then(|o| o.material).filter(|&m| m < scene.materials.len());
        let names: Vec<String> = scene.materials.iter().enumerate().map(|(i, m)| if m.name.is_empty() { format!("Material {i}") } else { m.name.clone() }).collect();
        if let Some(select) = ui.find("prop-material") {
            if names != self.material_names {
                for o in select::options(ui, select) {
                    let _ = ui.destroy(o);
                }
                for (i, name) in names.iter().enumerate() {
                    if let Ok(option) = rf_widgets::tree::add(ui, select, usize::MAX, "option", "") {
                        let _ = ui.set(option, "value", i.to_string());
                        let _ = ui.set(option, atoms::TEXT, name.as_str());
                    }
                }
                self.material_names = names;
            }
            let value = index.map_or(String::new(), |i| i.to_string());
            if select::value(ui, select) != value {
                let _ = select::set_value(ui, select, &value);
            }
        }
        let material = index.map(|i| &scene.materials[i]);
        for slot in MapSlot::ALL {
            let texture = material.and_then(|m| m.map(slot)).and_then(|t| scene.textures.get(t.image));
            let name = texture.map_or("—".to_string(), |t| if t.name.is_empty() { "image".to_string() } else { t.name.clone() });
            if let Some(n) = ui.find(&format!("prop-file-{}", slot.name())) {
                let _ = ui.set(n, atoms::TEXT, name);
            }
            let key = texture.map(|t| std::sync::Arc::as_ptr(t) as usize);
            let i = MapSlot::ALL.iter().position(|&s| s == slot).unwrap_or(0);
            if self.thumbs[i] != key {
                self.thumbs[i] = key;
                let (w, h, pixels) = texture.map_or((1, 1, vec![0]), |t| crate::materials::thumbnail(t));
                ui.set_image(&format!("prop-map-{}", slot.name()), w, h, pixels);
            }
        }
    }

    /// The Material select of the Properties panel: the active object
    /// gets that material (one undo step).
    pub fn material_picked(&mut self, ui: &Ui, doc: &mut Doc, a: &Action) {
        let Ok(m) = select::value(ui, a.node).parse::<usize>() else { return };
        let Some(id) = doc.scene().active() else { return };
        if m < doc.scene().materials.len() && doc.scene().get(id).is_some_and(|o| o.material != Some(m)) {
            doc.edit("undo.material-switch", |d| {
                if let Some(o) = d.state.scene.get_mut(id) {
                    o.material = Some(m);
                }
            });
        }
    }

    fn sync_header(&mut self, ui: &mut Ui, doc: &Doc) {
        let set = &doc.settings;
        set_select(ui, "mode", if doc.state.mode == Mode::Edit { "edit" } else { "object" });
        set_select(ui, "pivot", pivot_name(set.pivot));
        set_select(ui, "orientation", orientation_name(set.orientation));
        set_select(ui, "snap-to", if set.snap_to == SnapTo::Vertex { "vertex" } else { "grid" });
        set_select(ui, "nav", if set.nav == NavPreset::Maya { "maya" } else { "blender" });
        if let Some(n) = ui.find("snap")
            && check::checked(ui, n) != set.snap.on
        {
            let _ = check::set_checked(ui, n, set.snap.on);
        }
        // the tool buttons (in the toolbar and in the tool column) and the element buttons
        let tool = match set.tool {
            Tool::Select => "tool.select",
            Tool::Move => "tool.move",
            Tool::Rotate => "tool.rotate",
            Tool::Scale => "tool.scale",
        };
        let elem = match doc.state.elem {
            SelectMode::Vert => "elem.vert",
            SelectMode::Edge => "elem.edge",
            SelectMode::Face => "elem.face",
        };
        // the element buttons count only in Edit Mode: in Object Mode they
        // are off and none is lit
        let edit = doc.state.mode == Mode::Edit;
        for class in ["tool", "button"] {
            for n in ui.find_by_class(class) {
                let action = on_click(ui, n);
                if action.as_deref().is_some_and(|a| a.starts_with("elem.")) {
                    let on = edit && action.as_deref() == Some(elem);
                    if ui.get(n, atoms::CHECKED) != Ok(Value::Bool(on)) {
                        let _ = ui.set(n, atoms::CHECKED, on);
                    }
                    if ui.get(n, atoms::DISABLED) != Ok(Value::Bool(!edit)) {
                        let _ = ui.set(n, atoms::DISABLED, !edit);
                    }
                } else if action.as_deref() == Some(tool) {
                    let _ = toolbar::set_checked(ui, n);
                }
            }
        }
        for (id, on) in [("shade-smooth", doc.is_smooth()), ("opt-hidden-line", set.hidden_line), ("opt-matcap", set.matcap), ("opt-normals", set.show_normals)] {
            if let Some(n) = ui.find(id)
                && check::checked(ui, n) != on
            {
                let _ = check::set_checked(ui, n, on);
            }
        }
    }

    // ---- what the user did in the outliner ----------------------------------------------

    /// The outliner's selection changed: the document follows.
    pub fn outliner_select(&mut self, ui: &Ui, widgets: &Widgets, doc: &mut Doc) {
        let Some(model) = ui.find("outliner-tree").and_then(|t| widgets.tree_model(t)) else { return };
        let picked: Vec<ObjectId> = model.selected().into_iter().filter_map(|i| self.object(i)).collect();
        let active = model.active().and_then(|i| self.object(i));
        doc.set_mode(Mode::Object);
        let scene = &mut doc.state.scene;
        scene.clear_selection();
        // a hidden or locked object cannot be selected, also not here
        for id in picked {
            if scene.is_pickable(id) {
                scene.select(id, true);
            }
        }
        if let Some(a) = active.filter(|a| scene.is_selected(*a)) {
            scene.set_active(Some(a));
        }
        doc.touch();
    }

    /// The tree-view has an event for the app: a drop (parenting), a new
    /// name, a switch. Each is one undo step.
    pub fn outliner_event(&mut self, ui: &Ui, widgets: &Widgets, doc: &mut Doc) {
        let Some(tree) = ui.find("outliner-tree") else { return };
        let (Some(event), Some(model)) = (widgets.tree_event(tree).cloned(), widgets.tree_model(tree)) else { return };
        match event {
            TreeEvent::Move(mv) => {
                let Some(target) = self.object(mv.target) else { return };
                let moved: Vec<ObjectId> = mv.items.iter().filter_map(|&i| self.object(i)).collect();
                doc.edit("undo.parent", |d| {
                    let scene = &mut d.state.scene;
                    for id in moved {
                        // into the target, or next to it under its parent
                        let (parent, at) = match mv.position {
                            DropPosition::Into => (Some(target), None),
                            position => {
                                let parent = scene.get(target).and_then(|o| o.parent());
                                let siblings = parent.map_or(scene.roots().to_vec(), |p| scene.get(p).map(|o| o.children().to_vec()).unwrap_or_default());
                                let index = siblings.iter().filter(|&&s| s != id).position(|&s| s == target).unwrap_or(0);
                                (parent, Some(index + (position == DropPosition::After) as usize))
                            }
                        };
                        if scene.reparent(id, parent, true).is_ok()
                            && let Some(i) = at
                        {
                            scene.set_child_index(id, i);
                        }
                    }
                });
            }
            TreeEvent::Rename { item, .. } => {
                let (Some(id), name) = (self.object(item), model.item(item).label.clone()) else { return };
                doc.edit("undo.rename", |d| {
                    if let Some(o) = d.state.scene.get_mut(id) {
                        o.name = name;
                    }
                });
            }
            TreeEvent::Toggle { item, toggle, on } => {
                let Some(id) = self.object(item) else { return };
                // the eye is on while the object is shown, the lock while it is locked
                doc.set_object_flag(id, if toggle == 0 { Flag::Hidden } else { Flag::Locked }, if toggle == 0 { !on } else { on });
            }
            _ => {}
        }
    }

    // ---- what the user did in the Properties panel ---------------------------------------

    /// A value changed in the Properties panel. A drag shows live and
    /// becomes one undo step when it ends (`commit`).
    pub fn property_change(&mut self, widgets: &Widgets, grid: NodeId, doc: &mut Doc, change: &PropertyChange) {
        let Some(id) = doc.scene().active() else { return };
        // the whole value of the field as the grid has it now
        let Some(value) = widgets.property_grid(grid).and_then(|g| g.value(&change.field)).cloned() else { return };
        doc.begin_edit();
        match (change.field.as_str(), value) {
            ("location", PropValue::Vec3(v)) => doc.set_transform_field(id, 0, v),
            ("rotation", PropValue::Vec3(v)) => doc.set_transform_field(id, 1, v),
            ("scale", PropValue::Vec3(v)) => doc.set_transform_field(id, 2, v),
            (field, value) => {
                if let Some(m) = doc.material_of_mut(id) {
                    crate::materials::set_field(m, field, &value);
                }
                doc.touch();
            }
        }
        if change.commit {
            doc.commit(match change.field.as_str() {
                "location" | "rotation" | "scale" => "undo.transform",
                _ => "undo.material",
            });
        }
    }
}

/// A header widget changed (`on-change` of the mode, pivot, orientation
/// and snap controls) or a header button was clicked. True: it was one.
pub fn header(ui: &Ui, doc: &mut Doc, a: &Action) -> bool {
    let name = &*a.name;
    let value = || select::value(ui, a.node);
    match (name, a.event) {
        ("mode", "change") => {
            let mode = if value() == "edit" { Mode::Edit } else { Mode::Object };
            doc.set_mode(mode);
        }
        ("pivot", "change") => doc.settings.pivot = [Pivot::Median, Pivot::Active, Pivot::Individual, Pivot::Cursor].into_iter().find(|p| pivot_name(*p) == value()).unwrap_or_default(),
        ("orientation", "change") => doc.settings.orientation = [Orientation::Global, Orientation::Local, Orientation::View].into_iter().find(|o| orientation_name(*o) == value()).unwrap_or_default(),
        ("snap-to", "change") => doc.settings.snap_to = if value() == "vertex" { SnapTo::Vertex } else { SnapTo::Grid },
        ("nav", "change") => doc.settings.nav = if value() == "maya" { NavPreset::Maya } else { NavPreset::Blender },
        ("snap", "change") => doc.settings.snap.on = check::checked(ui, a.node),
        ("tool.select", "click") => doc.settings.tool = Tool::Select,
        ("tool.move", "click") => doc.settings.tool = Tool::Move,
        ("tool.rotate", "click") => doc.settings.tool = Tool::Rotate,
        ("tool.scale", "click") => doc.settings.tool = Tool::Scale,
        ("elem.vert", "click") => doc.set_elem(SelectMode::Vert),
        ("elem.edge", "click") => doc.set_elem(SelectMode::Edge),
        ("elem.face", "click") => doc.set_elem(SelectMode::Face),
        _ => return false,
    }
    doc.touch();
    true
}

fn pivot_name(p: Pivot) -> &'static str {
    match p {
        Pivot::Median => "median",
        Pivot::Active => "active",
        Pivot::Individual => "individual",
        Pivot::Cursor => "cursor",
    }
}

fn orientation_name(o: Orientation) -> &'static str {
    match o {
        Orientation::Global => "global",
        Orientation::Local => "local",
        Orientation::View => "view",
    }
}

/// The hints the status bar shows while no tool runs.
fn default_hint(doc: &Doc) -> &'static str {
    if doc.state.mode == Mode::Edit {
        "1 2 3: vertices, edges, faces · G R S: move, turn, scale · E: extrude · I: inset · Ctrl+B: bevel · Ctrl+R: loop cut · Tab: object mode"
    } else {
        "Click: select · G R S: move, turn, scale · Shift+D: duplicate · X: delete · Tab: edit mode · Z: shading · F: focus"
    }
}

pub fn on_click(ui: &Ui, n: NodeId) -> Option<String> {
    match ui.context().get_set(n, atoms::ON_CLICK) {
        Some(renderfi::Value::String(s)) => Some(s.to_string()),
        _ => None,
    }
}
