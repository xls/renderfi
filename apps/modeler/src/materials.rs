//! The Materials panel (a tab of the bottom dock area): the scene's
//! materials, the values of one, and its five texture maps.
//!
//! - The list on the left has a row per material: a swatch of its base
//!   color, its name and how many objects use it. A click shows the
//!   material in the editor. New, Duplicate, Delete and Assign (give it to
//!   the selected objects) are buttons above the list.
//! - The editor shows the material of the active object until a row is
//!   clicked. Its values are a property-grid; a drag is one undo step.
//! - Each map (base color, metallic-roughness, normal, occlusion,
//!   emissive) has a thumbnail, the image's name, Load… (a file dialog)
//!   and Clear. An image file dropped on a map is loaded into it. The
//!   images are read on a thread (files.rs) and decoded with rf-image.
//!
//! Every change is one undo step of the document.

use crate::doc::Doc;
use crate::files::{Dialogs, Loader};
use crate::panels::linear_color;
use crate::shading::srgb_color;
use mesh::{AlphaMode, MapSlot, Material, ObjectId, TexRef, Texture, Wrap};
use renderfi::schema::PropValue;
use renderfi::{Action, NodeId, Ui, atoms};
use rf_widgets::property_grid::{Category, Field, PropertyChange, PropertyEvent, PropertySchema};
use rf_widgets::{Widgets, tree};
use std::path::Path;
use std::sync::Arc;

/// The size of a map's thumbnail, in pixels.
const THUMB: u32 = 56;

/// A row of the list as it is shown: what makes the list new.
#[derive(Clone, PartialEq)]
struct Row {
    name: String,
    color: u32,
    users: usize,
}

pub struct Materials {
    /// The document revision the panel shows.
    seen: u64,
    /// The material in the editor.
    pub current: Option<usize>,
    /// The active object the editor followed last.
    followed: Option<ObjectId>,
    rows: Vec<Row>,
    shown_current: Option<usize>,
    row_nodes: Vec<NodeId>,
    /// The image (pointer) each map's thumbnail shows.
    thumbs: [Option<usize>; 5],
}

/// The values of a material as the editor shows them.
pub fn schema() -> PropertySchema {
    let wrap = [("repeat", "Repeat"), ("clamp", "Clamp"), ("mirror", "Mirror")];
    PropertySchema::new()
        .category(
            Category::new("surface", "Surface")
                .title_key("mat.cat.surface")
                .field(Field::text("name", "Name").label_key("mat.field.name"))
                .field(Field::color("color", "Base Color").label_key("mat.field.color").default(0xFFCC_CCCCu32))
                .field(Field::number("metallic", "Metallic").label_key("mat.field.metallic").range(0.0, 1.0).step(0.05).slider().default(0.0))
                .field(Field::number("roughness", "Roughness").label_key("mat.field.roughness").range(0.0, 1.0).step(0.05).slider().default(0.5))
                .field(Field::color("emissive", "Emissive").label_key("mat.field.emissive").default(0xFF00_0000u32))
                .field(Field::number("emissive-strength", "Strength").label_key("mat.field.emissive-strength").range(0.0, 100.0).step(0.1).default(0.0))
                .field(Field::number("normal-scale", "Normal Strength").label_key("mat.field.normal-scale").range(0.0, 10.0).step(0.1).default(1.0))
                .field(Field::number("occlusion-strength", "Occlusion Strength").label_key("mat.field.occlusion-strength").range(0.0, 1.0).step(0.05).slider().default(1.0)),
        )
        .category(
            Category::new("alpha", "Alpha")
                .title_key("mat.cat.alpha")
                .field(Field::number("alpha", "Opacity").label_key("mat.field.alpha").range(0.0, 1.0).step(0.05).slider().default(1.0))
                .field(Field::choice("alpha-mode", "Alpha Mode", &[("opaque", "Opaque"), ("mask", "Mask"), ("blend", "Blend")]).label_key("mat.field.alpha-mode").default("opaque"))
                .field(Field::number("cutoff", "Cutoff").label_key("mat.field.cutoff").range(0.0, 1.0).step(0.05).slider().default(0.5).visible_when("alpha-mode", "mask"))
                .field(Field::bool("double-sided", "Double-Sided").label_key("mat.field.double-sided").default(false)),
        )
        .category(
            Category::new("maps", "Map Settings")
                .title_key("mat.cat.maps")
                .field(Field::vec2("offset", "UV Offset").label_key("mat.field.offset").step(0.05).precision(3).default([0.0, 0.0]))
                .field(Field::number("rotation", "UV Rotation").label_key("mat.field.rotation").unit("°").step(5.0).precision(1).default(0.0))
                .field(Field::vec2("scale", "UV Scale").label_key("mat.field.scale").step(0.1).precision(3).default([1.0, 1.0]))
                .field(Field::choice("wrap-u", "Wrap U", &wrap).label_key("mat.field.wrap-u").default("repeat"))
                .field(Field::choice("wrap-v", "Wrap V", &wrap).label_key("mat.field.wrap-v").default("repeat"))
                .field(Field::bool("nearest", "Sharp Texels").label_key("mat.field.nearest").default(false)),
        )
}

/// A thumbnail of a texture: at most `THUMB` pixels wide and high,
/// premultiplied as images in the UI are.
pub fn thumbnail(t: &Texture) -> (u32, u32, Vec<u32>) {
    if t.width == 0 || t.height == 0 || t.pixels.len() != (t.width * t.height) as usize {
        return (1, 1, vec![0]);
    }
    let scale = (THUMB as f32 / t.width.max(t.height) as f32).min(1.0);
    let (w, h) = (((t.width as f32 * scale).round() as u32).max(1), ((t.height as f32 * scale).round() as u32).max(1));
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let sx = (x * t.width / w).min(t.width - 1);
            let sy = (y * t.height / h).min(t.height - 1);
            let p = t.pixels[(sy * t.width + sx) as usize];
            let a = p >> 24;
            let ch = |shift: u32| (((p >> shift) & 0xFF) * a + 127) / 255;
            out.push((a << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0));
        }
    }
    (w, h, out)
}

fn slot_index(slot: MapSlot) -> usize {
    MapSlot::ALL.iter().position(|&s| s == slot).unwrap_or(0)
}

impl Materials {
    pub fn new(ui: &mut Ui, widgets: &mut Widgets) -> Materials {
        if let Some(grid) = ui.find("mat-props") {
            widgets.set_property_schema(ui, grid, schema()).expect("material schema");
        }
        // the thumbnails: pictures of the app, named here
        for slot in MapSlot::ALL {
            let name = format!("mat-map-{}", slot.name());
            ui.set_image(&name, 1, 1, vec![0]);
            if let Some(n) = ui.find(&format!("map-thumb-{}", slot.name())) {
                let _ = ui.set(n, "src", name);
            }
        }
        Materials { seen: 0, current: None, followed: None, rows: Vec::new(), shown_current: None, row_nodes: Vec::new(), thumbs: [None; 5] }
    }

    /// Show the document in the panel. Cheap when it did not change.
    pub fn sync(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &Doc) {
        if doc.revision == self.seen {
            return;
        }
        self.seen = doc.revision;
        let scene = doc.scene();
        // the editor follows the active object
        let active = scene.active();
        if active != self.followed {
            self.followed = active;
            if let Some(m) = active.and_then(|id| scene.get(id)?.material) {
                self.current = Some(m);
            }
        }
        if self.current.is_some_and(|m| m >= scene.materials.len()) {
            self.current = scene.materials.len().checked_sub(1);
        }
        self.sync_list(ui, doc);
        self.sync_editor(ui, widgets, doc);
    }

    fn sync_list(&mut self, ui: &mut Ui, doc: &Doc) {
        let scene = doc.scene();
        // how many objects use each material: one pass over the objects
        let mut users = vec![0; scene.materials.len()];
        for m in scene.iter().filter_map(|(_, o)| o.material) {
            if let Some(n) = users.get_mut(m) {
                *n += 1;
            }
        }
        let rows: Vec<Row> = scene
            .materials
            .iter()
            .zip(users)
            .map(|(m, users)| Row { name: m.name.clone(), color: srgb_color(m.base_color) | 0xFF00_0000, users })
            .collect();
        if rows == self.rows && self.current == self.shown_current {
            return;
        }
        let Some(list) = ui.find("mat-list") else { return };
        if rows.len() != self.rows.len() {
            for n in self.row_nodes.drain(..) {
                let _ = ui.destroy(n);
            }
            for i in 0..rows.len() {
                let Ok(row) = tree::add(ui, list, usize::MAX, "box", "mat-row") else { continue };
                let _ = ui.set(row, atoms::ON_CLICK, format!("mat.pick.{i}"));
                let _ = tree::add(ui, row, usize::MAX, "box", "mat-swatch");
                let _ = tree::add(ui, row, usize::MAX, "text", "mat-name");
                let _ = tree::add(ui, row, usize::MAX, "text", "mat-users");
                self.row_nodes.push(row);
            }
        }
        for (i, (row, &node)) in rows.iter().zip(&self.row_nodes).enumerate() {
            let kids = tree::children(ui, node).to_vec();
            if let [swatch, name, users] = kids[..] {
                let _ = ui.set(swatch, atoms::BACKGROUND_COLOR, renderfi::Color(row.color));
                let shown = if row.name.is_empty() { format!("Material {i}") } else { row.name.clone() };
                let _ = ui.set(name, atoms::TEXT, shown);
                let _ = ui.set(users, atoms::TEXT, row.users.to_string());
            }
            let _ = ui.set_class(node, "current", self.current == Some(i));
        }
        self.rows = rows;
        self.shown_current = self.current;
    }

    fn sync_editor(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &Doc) {
        let scene = doc.scene();
        let m = scene.material(self.current).clone();
        if let Some(grid) = ui.find("mat-props").and_then(|g| widgets.property_grid_mut(g)) {
            let strength = m.emissive.iter().copied().fold(0.0f32, f32::max);
            grid.set_value("name", m.name.as_str());
            grid.set_value("color", srgb_color([m.base_color[0], m.base_color[1], m.base_color[2], 1.0]));
            grid.set_value("alpha", m.base_color[3] as f64);
            grid.set_value("metallic", m.metallic as f64);
            grid.set_value("roughness", m.roughness as f64);
            grid.set_value("emissive", emissive_color(&m));
            grid.set_value("emissive-strength", strength as f64);
            grid.set_value("normal-scale", m.normal_scale as f64);
            grid.set_value("occlusion-strength", m.occlusion_strength as f64);
            grid.set_value("alpha-mode", m.alpha.name());
            grid.set_value("cutoff", if let AlphaMode::Mask(c) = m.alpha { c as f64 } else { 0.5 });
            grid.set_value("double-sided", m.double_sided);
            let first = m.maps().next().map(|(_, t)| *t).unwrap_or(TexRef::new(0));
            let t = first.transform;
            grid.set_value("offset", PropValue::Vec2([t.offset[0] as f64, t.offset[1] as f64]));
            grid.set_value("rotation", (t.rotation as f64).to_degrees());
            grid.set_value("scale", PropValue::Vec2([t.scale[0] as f64, t.scale[1] as f64]));
            grid.set_value("wrap-u", first.sampler.wrap[0].name());
            grid.set_value("wrap-v", first.sampler.wrap[1].name());
            grid.set_value("nearest", first.sampler.nearest);
        }
        for slot in MapSlot::ALL {
            let texture = m.map(slot).and_then(|t| scene.textures.get(t.image));
            let name = texture.map_or("—".to_string(), |t| if t.name.is_empty() { "image".to_string() } else { t.name.clone() });
            if let Some(n) = ui.find(&format!("map-file-{}", slot.name())) {
                let _ = ui.set(n, atoms::TEXT, name);
            }
            let key = texture.map(|t| Arc::as_ptr(t) as usize);
            if self.thumbs[slot_index(slot)] != key {
                self.thumbs[slot_index(slot)] = key;
                let (w, h, pixels) = texture.map_or((1, 1, vec![0]), |t| thumbnail(t));
                ui.set_image(&format!("mat-map-{}", slot.name()), w, h, pixels);
            }
        }
    }

    /// Show material `m` in the editor (the Properties panel's "Edit in Materials").
    pub fn show(&mut self, m: usize) {
        self.current = Some(m);
        self.seen = 0;
    }

    /// An action of the panel (`mat.*`). True when it was one.
    pub fn action(&mut self, ui: &mut Ui, widgets: &mut Widgets, doc: &mut Doc, loader: &mut Loader, dialogs: Option<&mut Dialogs>, a: &Action) -> bool {
        let Some(name) = a.name.strip_prefix("mat.") else { return false };
        match (name, a.event) {
            ("props", _) => {
                let Some(grid) = ui.find("mat-props") else { return true };
                for e in widgets.property_events(grid) {
                    if let PropertyEvent::Change(c) = e {
                        self.change(widgets, grid, doc, &c);
                    }
                }
            }
            (_, "click") if name.starts_with("pick.") => {
                self.current = name["pick.".len()..].parse().ok();
                self.seen = 0;
            }
            ("new", "click") => self.current = Some(new_material(doc)),
            ("duplicate", "click") => {
                if let Some(m) = self.current {
                    self.current = doc.edit("undo.material-duplicate", |d| d.state.scene.duplicate_material(m)).or(self.current);
                }
            }
            ("delete", "click") => {
                if let Some(m) = self.current {
                    doc.edit("undo.material-delete", |d| d.state.scene.remove_material(m));
                    self.current = m.checked_sub(1).or((!doc.scene().materials.is_empty()).then_some(0));
                }
            }
            ("assign", "click") => {
                if let Some(m) = self.current {
                    assign(doc, m);
                }
            }
            _ => {
                let (verb, slot) = name.split_once('.').unwrap_or((name, ""));
                let Some(slot) = MapSlot::from_name(slot) else { return true };
                match (verb, a.event) {
                    ("clear", "click") => {
                        if let Some(m) = self.current {
                            doc.edit("undo.material-clear-map", |d| {
                                if let Some(mat) = d.state.scene.materials.get_mut(m) {
                                    *mat.map_mut(slot) = None;
                                }
                            });
                        }
                    }
                    ("load", "click") => {
                        let m = self.current_or_new(doc);
                        if let Some(d) = dialogs {
                            d.open_image(m, slot);
                        }
                    }
                    ("drop", "drop") => {
                        let m = self.current_or_new(doc);
                        if let Some(path) = a.payload.as_str().and_then(|p| p.lines().next()) {
                            loader.open_image(ui, Path::new(path), m, slot);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.seen = 0;
        true
    }

    /// The material in the editor; a new one for the selection when there
    /// is none.
    fn current_or_new(&mut self, doc: &mut Doc) -> usize {
        match self.current.filter(|&m| m < doc.scene().materials.len()) {
            Some(m) => m,
            None => {
                let m = new_material(doc);
                self.current = Some(m);
                m
            }
        }
    }

    /// A value changed in the editor: live while dragged, one undo step
    /// when it ends.
    fn change(&mut self, widgets: &Widgets, grid: NodeId, doc: &mut Doc, change: &PropertyChange) {
        let Some(value) = widgets.property_grid(grid).and_then(|g| g.value(&change.field)).cloned() else { return };
        let index = self.current_or_new(doc);
        doc.begin_edit();
        if let Some(m) = doc.state.scene.materials.get_mut(index) {
            set_field(m, &change.field, &value);
        }
        doc.touch();
        if change.commit {
            doc.commit("undo.material");
        }
    }
}

/// The color of the emissive color field: the emissive factor without its strength.
pub fn emissive_color(m: &Material) -> u32 {
    let strength = m.emissive.iter().copied().fold(0.0f32, f32::max);
    let e = if strength > 0.0 { m.emissive.map(|c| c / strength) } else { [0.0; 3] };
    srgb_color([e[0], e[1], e[2], 1.0])
}

/// Set one field of the editor on a material.
pub fn set_field(m: &mut Material, field: &str, value: &PropValue) {
    let number = || value.as_f64().unwrap_or(0.0) as f32;
    match field {
        "name" => m.name = value.to_text(),
        "color" => {
            if let Some(c) = value.as_color() {
                let lin = linear_color(c);
                m.base_color = [lin[0], lin[1], lin[2], m.base_color[3]];
            }
        }
        "alpha" => m.base_color[3] = number().clamp(0.0, 1.0),
        "metallic" => m.metallic = number(),
        "roughness" => m.roughness = number(),
        "emissive" => {
            if let Some(c) = value.as_color() {
                let lin = linear_color(c);
                let strength = m.emissive.iter().copied().fold(0.0f32, f32::max);
                let strength = if strength > 0.0 { strength } else { 1.0 };
                m.emissive = [lin[0] * strength, lin[1] * strength, lin[2] * strength];
            }
        }
        "emissive-strength" => {
            let old = m.emissive.iter().copied().fold(0.0f32, f32::max);
            let color = if old > 0.0 { m.emissive.map(|c| c / old) } else { [1.0; 3] };
            m.emissive = color.map(|c| c * number().max(0.0));
        }
        "normal-scale" => m.normal_scale = number(),
        "occlusion-strength" => m.occlusion_strength = number(),
        "alpha-mode" => {
            let cutoff = if let AlphaMode::Mask(c) = m.alpha { c } else { 0.5 };
            m.alpha = match value.as_str() {
                Some("mask") => AlphaMode::Mask(cutoff),
                Some("blend") => AlphaMode::Blend,
                _ => AlphaMode::Opaque,
            };
        }
        "cutoff" => m.alpha = AlphaMode::Mask(number()),
        "double-sided" => m.double_sided = value.as_bool().unwrap_or(false),
        // the map settings are the same for every map of the material
        "offset" | "scale" => {
            let c = value.components();
            if let [x, y] = c[..] {
                for t in m.maps_mut() {
                    let v = [x as f32, y as f32];
                    if field == "offset" {
                        t.transform.offset = v;
                    } else {
                        t.transform.scale = v;
                    }
                }
            }
        }
        "rotation" => m.maps_mut().for_each(|t| t.transform.rotation = number().to_radians()),
        "wrap-u" | "wrap-v" => {
            let wrap = value.as_str().and_then(Wrap::from_name).unwrap_or_default();
            let axis = (field == "wrap-v") as usize;
            m.maps_mut().for_each(|t| t.sampler.wrap[axis] = wrap);
        }
        "nearest" => {
            let on = value.as_bool().unwrap_or(false);
            m.maps_mut().for_each(|t| t.sampler.nearest = on);
        }
        _ => {}
    }
}

/// A new material, given to the selected objects; returns its index.
pub fn new_material(doc: &mut Doc) -> usize {
    doc.edit("undo.material-new", |d| {
        let scene = &mut d.state.scene;
        let name = scene.unique_material_name("Material");
        let m = scene.add_material(Material::named(name));
        for id in scene.selected().to_vec() {
            if let Some(o) = scene.get_mut(id) {
                o.material = Some(m);
            }
        }
        m
    })
}

/// Give material `m` to the selected objects.
pub fn assign(doc: &mut Doc, m: usize) {
    doc.edit("undo.material-assign", |d| {
        let scene = &mut d.state.scene;
        for id in scene.selected().to_vec() {
            if let Some(o) = scene.get_mut(id) {
                o.material = Some(m);
            }
        }
    });
}

/// Put an image (a decoded texture) into a map of material `m`. The map
/// keeps its sampler and UV transform, if it had one. One undo step.
pub fn set_map(doc: &mut Doc, m: usize, slot: MapSlot, texture: Texture) {
    doc.edit("undo.material-map", |d| {
        let scene = &mut d.state.scene;
        if m >= scene.materials.len() {
            return;
        }
        let image = scene.add_texture(texture);
        let mat = &mut scene.materials[m];
        // a new map reads like the other maps of the material
        let like = mat.map(slot).or_else(|| mat.maps().next().map(|(_, t)| t)).copied();
        *mat.map_mut(slot) = Some(match like {
            Some(t) => TexRef { image, ..t },
            None => TexRef::new(image),
        });
    });
}
