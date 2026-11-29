//! The scene: a tree of objects with transforms, meshes, materials and
//! textures, plus the 3D cursor and the object selection.
//!
//! A `Scene` is cheap to clone: meshes and textures sit behind `Arc`, so a
//! clone copies only the small per-object data. The app keeps whole scenes
//! for undo, and compares `Arc::ptr_eq` to see which meshes changed. Edit a
//! mesh through [`Object::mesh_mut`], which copies it only when another
//! scene still shares it.

use crate::animation::{Animation, Interp, Key, Property, Skin, SkinBinding, SkinWeights, Target};
use crate::material::{AlphaMode, MapSlot, Material, Sampler, TexRef, UvTransform, Wrap};
use crate::math::{Mat4, Quat, Transform, Vec3};
use crate::polymesh::PolyMesh;
use crate::util::{base64_decode, base64_encode};
use std::fmt::Write as _;
use std::sync::Arc;

/// The id of an object. It is stable, and a scene never uses an id again
/// after the object is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(pub u32);

/// An image. Importers fill `encoded` and `mime` (the file bytes, for
/// example a PNG); the app decodes them into `pixels` and sets the size.
/// Saving a scene keeps the encoded bytes, not the pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texture {
    pub name: String,
    /// The size in pixels; 0 while the image is not decoded.
    pub width: u32,
    pub height: u32,
    /// Decoded pixels, row by row from the top: `0xAARRGGBB`, alpha not
    /// premultiplied.
    pub pixels: Vec<u32>,
    /// The image file bytes.
    pub encoded: Vec<u8>,
    /// The type of `encoded`, for example `image/png`.
    pub mime: String,
}

/// One object of the scene.
#[derive(Clone, Debug)]
pub struct Object {
    pub name: String,
    /// The transform relative to the parent.
    pub transform: Transform,
    pub visible: bool,
    pub selectable: bool,
    pub mesh: Option<Arc<PolyMesh>>,
    /// An index into `Scene::materials`; `None`: the default material.
    pub material: Option<usize>,
    /// Joints and weights that bend the mesh (see `animation::Skin`).
    pub skin: Option<SkinBinding>,
    parent: Option<ObjectId>,
    children: Vec<ObjectId>,
}

/// True when both hold the same value; the same pointer is the fast path.
fn same<T: PartialEq>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

impl PartialEq for Object {
    fn eq(&self, o: &Object) -> bool {
        self.name == o.name
            && self.transform == o.transform
            && self.visible == o.visible
            && self.selectable == o.selectable
            && self.material == o.material
            && self.skin == o.skin
            && self.parent == o.parent
            && self.children == o.children
            && match (&self.mesh, &o.mesh) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Object {
    /// An empty object (no mesh), visible and selectable.
    pub fn new(name: impl Into<String>) -> Object {
        Object {
            name: name.into(),
            transform: Transform::IDENTITY,
            visible: true,
            selectable: true,
            mesh: None,
            material: None,
            skin: None,
            parent: None,
            children: Vec::new(),
        }
    }

    pub fn with_mesh(name: impl Into<String>, mesh: PolyMesh) -> Object {
        Object {
            mesh: Some(Arc::new(mesh)),
            ..Object::new(name)
        }
    }

    pub fn parent(&self) -> Option<ObjectId> {
        self.parent
    }

    /// The children in their order.
    pub fn children(&self) -> &[ObjectId] {
        &self.children
    }

    /// The mesh for editing. If another scene (an undo step) shares the
    /// mesh, it is copied first, so the other scene keeps the old one.
    pub fn mesh_mut(&mut self) -> Option<&mut PolyMesh> {
        self.mesh.as_mut().map(Arc::make_mut)
    }
}

/// The object tree. See the module docs.
#[derive(Clone, Debug)]
pub struct Scene {
    /// Slot `i` holds the object with id `i`; removed objects leave `None`.
    objects: Vec<Option<Object>>,
    roots: Vec<ObjectId>,
    /// The images that materials use.
    pub textures: Vec<Arc<Texture>>,
    pub materials: Vec<Material>,
    pub animations: Vec<Animation>,
    /// The animation the timeline shows and plays.
    pub active_animation: Option<usize>,
    pub skins: Vec<Skin>,
    /// Frames per second of the timeline.
    pub fps: f32,
    /// The 3D cursor in world space.
    pub cursor: Vec3,
    selected: Vec<ObjectId>,
    active: Option<ObjectId>,
}

impl PartialEq for Scene {
    fn eq(&self, o: &Scene) -> bool {
        self.objects == o.objects
            && self.roots == o.roots
            && self.cursor == o.cursor
            && self.materials == o.materials
            && self.animations == o.animations
            && self.active_animation == o.active_animation
            && self.skins == o.skins
            && self.fps == o.fps
            && self.selected == o.selected
            && self.active == o.active
            && self.textures.len() == o.textures.len()
            && self
                .textures
                .iter()
                .zip(&o.textures)
                .all(|(a, b)| same(a, b))
    }
}

/// The frame rate of a new scene.
pub const DEFAULT_FPS: f32 = 24.0;

impl Default for Scene {
    fn default() -> Scene {
        Scene {
            objects: Vec::new(),
            roots: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            animations: Vec::new(),
            active_animation: None,
            skins: Vec::new(),
            fps: DEFAULT_FPS,
            cursor: Vec3::ZERO,
            selected: Vec::new(),
            active: None,
        }
    }
}

impl Scene {
    pub fn new() -> Scene {
        Scene::default()
    }

    // ----- objects -----

    /// Adds an object as the last child of `parent` (or as the last root).
    /// A parent that does not exist means root.
    pub fn add(&mut self, mut object: Object, parent: Option<ObjectId>) -> ObjectId {
        let id = ObjectId(self.objects.len() as u32);
        object.parent = parent.filter(|&p| self.contains(p));
        object.children.clear();
        self.siblings_mut(object.parent).push(id);
        self.objects.push(Some(object));
        id
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        self.objects.get(id.0 as usize)?.as_ref()
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.objects.get_mut(id.0 as usize)?.as_mut()
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.get(id).is_some()
    }

    /// The number of objects.
    pub fn len(&self) -> usize {
        self.objects.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// All objects in id order (the order they were added).
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, &Object)> + '_ {
        self.objects
            .iter()
            .enumerate()
            .filter_map(|(i, o)| Some((ObjectId(i as u32), o.as_ref()?)))
    }

    /// The objects without a parent, in their order.
    pub fn roots(&self) -> &[ObjectId] {
        &self.roots
    }

    /// The child list of a parent, or the root list.
    fn siblings_mut(&mut self, parent: Option<ObjectId>) -> &mut Vec<ObjectId> {
        match parent {
            Some(p) if self.contains(p) => {
                &mut self.objects[p.0 as usize].as_mut().unwrap().children
            }
            _ => &mut self.roots,
        }
    }

    /// All objects in tree order (a parent, then its children, depth
    /// first), each with its depth (0 for a root). This is the order of an
    /// outliner.
    pub fn hierarchy(&self) -> Vec<(ObjectId, usize)> {
        let mut out = Vec::with_capacity(self.objects.len());
        let mut stack: Vec<(ObjectId, usize)> = self.roots.iter().rev().map(|&r| (r, 0)).collect();
        while let Some((id, depth)) = stack.pop() {
            let Some(object) = self.get(id) else { continue };
            out.push((id, depth));
            stack.extend(object.children.iter().rev().map(|&c| (c, depth + 1)));
        }
        out
    }

    /// The ids of an object and everything below it, in tree order.
    pub fn subtree(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            if let Some(object) = self.get(id) {
                out.push(id);
                stack.extend(object.children.iter().rev());
            }
        }
        out
    }

    /// Removes an object and everything below it. Returns the removed ids.
    pub fn remove(&mut self, id: ObjectId) -> Vec<ObjectId> {
        let removed = self.subtree(id);
        if removed.is_empty() {
            return removed;
        }
        let parent = self.get(id).and_then(|o| o.parent);
        self.siblings_mut(parent).retain(|&c| c != id);
        for &r in &removed {
            self.objects[r.0 as usize] = None;
        }
        self.selected.retain(|s| !removed.contains(s));
        if self.active.is_some_and(|a| removed.contains(&a)) {
            self.active = self.selected.last().copied();
        }
        removed
    }

    /// True when `ancestor` is above `id` in the tree (not the same object).
    pub fn is_ancestor(&self, ancestor: ObjectId, id: ObjectId) -> bool {
        let mut at = self.get(id).and_then(|o| o.parent);
        while let Some(p) = at {
            if p == ancestor {
                return true;
            }
            at = self.get(p).and_then(|o| o.parent);
        }
        false
    }

    /// Is the object shown? It is when it and all objects above it are
    /// visible: hiding an object hides everything below it.
    pub fn is_visible(&self, id: ObjectId) -> bool {
        let mut at = Some(id);
        while let Some(i) = at {
            let Some(o) = self.get(i) else { return false };
            if !o.visible {
                return false;
            }
            at = o.parent;
        }
        true
    }

    /// Can the object be picked and selected in the views? It must be
    /// shown (see [`Scene::is_visible`]) and not locked.
    pub fn is_pickable(&self, id: ObjectId) -> bool {
        self.get(id).is_some_and(|o| o.selectable) && self.is_visible(id)
    }

    /// Takes the objects that are hidden or locked out of the selection.
    /// True: the selection changed.
    pub fn drop_unpickable(&mut self) -> bool {
        let before = self.selected.len();
        let keep: Vec<ObjectId> = self.selected.iter().copied().filter(|&id| self.is_pickable(id)).collect();
        self.selected = keep;
        if self.active.is_some_and(|a| !self.selected.contains(&a)) {
            self.active = self.selected.last().copied();
        }
        before != self.selected.len()
    }

    /// Moves an object below a new parent (`None` makes it a root), as the
    /// last child. With `keep_world`, the local transform changes so that
    /// the object stays where it is in the world (shear cannot be kept).
    /// Refuses a parent that is the object itself or below it.
    pub fn reparent(
        &mut self,
        id: ObjectId,
        new_parent: Option<ObjectId>,
        keep_world: bool,
    ) -> Result<(), &'static str> {
        let Some(old_parent) = self.get(id).map(|o| o.parent) else {
            return Err("no such object");
        };
        if let Some(p) = new_parent {
            if !self.contains(p) {
                return Err("no such parent");
            }
            if p == id || self.is_ancestor(id, p) {
                return Err("an object cannot be below itself");
            }
        }
        let world = self.world_matrix(id);
        self.siblings_mut(old_parent).retain(|&c| c != id);
        self.siblings_mut(new_parent).push(id);
        let parent_world = new_parent.map_or(Mat4::IDENTITY, |p| self.world_matrix(p));
        let object = self.get_mut(id).expect("checked above");
        object.parent = new_parent;
        if keep_world && let Some(inverse) = parent_world.inverse() {
            object.transform = inverse.mul(&world).decompose();
        }
        Ok(())
    }

    /// Moves an object to position `index` among its siblings (clamped to
    /// the end).
    pub fn set_child_index(&mut self, id: ObjectId, index: usize) {
        let Some(parent) = self.get(id).map(|o| o.parent) else {
            return;
        };
        let siblings = self.siblings_mut(parent);
        siblings.retain(|&c| c != id);
        siblings.insert(index.min(siblings.len()), id);
    }

    /// Copies an object and everything below it. The copy sits right after
    /// the original and gets a new name ("Cube" gives "Cube.001"). Meshes
    /// are shared until one of them is edited. Returns the id of the copy.
    pub fn duplicate(&mut self, id: ObjectId) -> Option<ObjectId> {
        let source = self.get(id)?;
        let parent = source.parent;
        let name = self.unique_name(&source.name);
        // Old id -> new id, for the parents of the copied children.
        let mut copies: Vec<(ObjectId, ObjectId)> = Vec::new();
        for old in self.subtree(id) {
            let mut object = self.get(old)?.clone();
            let new_parent = if old == id {
                parent
            } else {
                copies
                    .iter()
                    .find(|c| Some(c.0) == object.parent)
                    .map(|c| c.1)
            };
            if old == id {
                object.name.clone_from(&name);
            }
            copies.push((old, self.add(object, new_parent)));
        }
        let copy = copies[0].1;
        let siblings = self.siblings_mut(parent);
        siblings.pop();
        let at = siblings
            .iter()
            .position(|&c| c == id)
            .map_or(siblings.len(), |i| i + 1);
        siblings.insert(at, copy);
        Some(copy)
    }

    /// A name that no object has: `name`, or the name with a number like
    /// ".001" at the end.
    pub fn unique_name(&self, name: &str) -> String {
        unique(name, |n| self.iter().any(|(_, o)| o.name == n))
    }

    // ----- transforms -----

    /// The matrix from the object's space to world space: the transforms of
    /// all its parents and its own. Identity for an id that does not exist.
    pub fn world_matrix(&self, id: ObjectId) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        let mut at = Some(id);
        // The step limit guards against a broken parent chain.
        for _ in 0..=self.objects.len() {
            let Some(object) = at.and_then(|i| self.get(i)) else {
                break;
            };
            m = object.transform.matrix().mul(&m);
            at = object.parent;
        }
        m
    }

    /// The world matrix of every object, in tree order. This is one pass
    /// over the tree; use it to draw the scene.
    pub fn world_matrices(&self) -> Vec<(ObjectId, Mat4)> {
        let mut out: Vec<(ObjectId, Mat4)> = Vec::with_capacity(self.objects.len());
        // The world matrix of the last object seen at each depth.
        let mut chain: Vec<Mat4> = Vec::new();
        for (id, depth) in self.hierarchy() {
            let local = self
                .get(id)
                .map_or(Mat4::IDENTITY, |o| o.transform.matrix());
            let world = if depth == 0 {
                local
            } else {
                chain[depth - 1].mul(&local)
            };
            chain.truncate(depth);
            chain.push(world);
            out.push((id, world));
        }
        out
    }

    // ----- selection -----

    /// Selects an object and makes it the active one. Without `extend`, the
    /// old selection is dropped first.
    pub fn select(&mut self, id: ObjectId, extend: bool) {
        if !self.contains(id) {
            return;
        }
        if !extend {
            self.selected.clear();
        }
        if !self.selected.contains(&id) {
            self.selected.push(id);
        }
        self.active = Some(id);
    }

    pub fn deselect(&mut self, id: ObjectId) {
        self.selected.retain(|&s| s != id);
        if self.active == Some(id) {
            self.active = self.selected.last().copied();
        }
    }

    /// Selects every object that is visible and selectable.
    pub fn select_all(&mut self) {
        self.selected = self.iter().map(|(id, _)| id).filter(|&id| self.is_pickable(id)).collect();
        if self.active.is_none_or(|a| !self.selected.contains(&a)) {
            self.active = self.selected.last().copied();
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.active = None;
    }

    pub fn is_selected(&self, id: ObjectId) -> bool {
        self.selected.contains(&id)
    }

    /// The selected objects in the order they were selected.
    pub fn selected(&self) -> &[ObjectId] {
        &self.selected
    }

    /// The active object: the one that was selected last.
    pub fn active(&self) -> Option<ObjectId> {
        self.active
    }

    /// Sets the active object without a change to the selection.
    pub fn set_active(&mut self, id: Option<ObjectId>) {
        self.active = id.filter(|&i| self.contains(i));
    }

    /// Adds a texture and returns its index for a map (`TexRef::image`).
    pub fn add_texture(&mut self, texture: Texture) -> usize {
        self.textures.push(Arc::new(texture));
        self.textures.len() - 1
    }

    // ----- materials -----

    /// Material `index`, or the default material for `None` or an index
    /// that does not exist.
    pub fn material(&self, index: Option<usize>) -> &Material {
        static DEFAULT: Material = Material::DEFAULT;
        index.and_then(|i| self.materials.get(i)).unwrap_or(&DEFAULT)
    }

    /// The material of an object (the default one when it has none).
    pub fn object_material(&self, id: ObjectId) -> &Material {
        self.material(self.get(id).and_then(|o| o.material))
    }

    /// Adds a material and returns its index for `Object::material`.
    pub fn add_material(&mut self, material: Material) -> usize {
        self.materials.push(material);
        self.materials.len() - 1
    }

    /// A material name no material has: `name`, or `name.001` and so on.
    pub fn unique_material_name(&self, name: &str) -> String {
        unique(name, |n| self.materials.iter().any(|m| m.name == n))
    }

    /// Copies material `index` with a new name; returns the copy's index.
    pub fn duplicate_material(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.materials.get(index)?.clone();
        copy.name = self.unique_material_name(&copy.name);
        Some(self.add_material(copy))
    }

    /// Removes material `index`. Objects that used it get the default
    /// material, its animation channels go, and later indices move down.
    pub fn remove_material(&mut self, index: usize) -> Option<Material> {
        if index >= self.materials.len() {
            return None;
        }
        let shift = |i: usize| if i > index { i - 1 } else { i };
        for o in self.objects.iter_mut().flatten() {
            o.material = o.material.filter(|&m| m != index).map(shift);
        }
        for a in &mut self.animations {
            a.channels.retain(|c| c.target != Target::Material(index));
            for c in &mut a.channels {
                if let Target::Material(m) = &mut c.target {
                    *m = shift(*m);
                }
            }
        }
        Some(self.materials.remove(index))
    }

    // ----- animations -----

    /// The animation the timeline shows.
    pub fn active_animation(&self) -> Option<&Animation> {
        self.animations.get(self.active_animation?)
    }

    pub fn active_animation_mut(&mut self) -> Option<&mut Animation> {
        self.animations.get_mut(self.active_animation?)
    }

    /// An animation name no animation has.
    pub fn unique_animation_name(&self, name: &str) -> String {
        unique(name, |n| self.animations.iter().any(|a| a.name == n))
    }

    // ----- text format -----

    /// Writes the scene as text. Everything is kept except decoded texture
    /// pixels (the encoded image bytes are kept). Numbers are written so
    /// that [`Scene::load`] gives back the same values.
    pub fn save(&self) -> String {
        let mut s = String::from("modeler-scene 2\n");
        let _ = writeln!(s, "fps {}", self.fps);
        let _ = writeln!(s, "cursor {}", floats(&self.cursor.to_array()));
        let _ = writeln!(s, "slots {}", self.objects.len());
        for texture in &self.textures {
            let _ = writeln!(s, "texture {} {}", texture.width, texture.height);
            let _ = writeln!(s, " name {}", escape(&texture.name));
            let _ = writeln!(s, " mime {}", escape(&texture.mime));
            if !texture.encoded.is_empty() {
                let _ = writeln!(s, " data {}", base64_encode(&texture.encoded));
            }
        }
        for m in &self.materials {
            save_material(&mut s, m);
        }
        for skin in &self.skins {
            let _ = writeln!(s, "skin");
            let _ = writeln!(s, " name {}", escape(&skin.name));
            for (j, ibm) in skin.joints.iter().zip(&skin.inverse_bind) {
                let _ = writeln!(s, " joint {} {}", j.0, floats(&ibm.0));
            }
        }
        for (id, _) in self.hierarchy() {
            let Some(o) = self.get(id) else { continue };
            let parent = o.parent.map_or("-".to_string(), |p| p.0.to_string());
            let _ = writeln!(s, "object {} {parent}", id.0);
            let _ = writeln!(s, " name {}", escape(&o.name));
            let t = &o.transform;
            let (p, r, k) = (t.translation, t.rotation, t.scale);
            let _ = writeln!(
                s,
                " transform {}",
                floats(&[p.x, p.y, p.z, r.x, r.y, r.z, r.w, k.x, k.y, k.z])
            );
            let _ = writeln!(s, " flags {} {}", o.visible as u8, o.selectable as u8);
            if let Some(m) = o.material {
                let _ = writeln!(s, " material {m}");
            }
            if let Some(skin) = &o.skin {
                let w = &skin.weights;
                let _ = writeln!(s, " skin {} {}", skin.skin, w.joints.len().min(w.weights.len()));
                for (j, w) in w.joints.iter().zip(&w.weights) {
                    let _ = writeln!(s, "w {} {} {} {} {}", j[0], j[1], j[2], j[3], floats(w));
                }
            }
            if let Some(mesh) = &o.mesh {
                let _ = writeln!(
                    s,
                    " mesh {} {} {}",
                    mesh.vertex_count(),
                    mesh.face_count(),
                    mesh.has_uvs() as u8
                );
                for p in mesh.positions() {
                    let _ = writeln!(s, "v {}", floats(&p.to_array()));
                }
                for f in 0..mesh.face_count() as u32 {
                    s.push('f');
                    for v in mesh.face(f) {
                        let _ = write!(s, " {v}");
                    }
                    s.push('\n');
                    if let Some(uvs) = mesh.face_uvs(f) {
                        s.push('t');
                        for uv in uvs {
                            let _ = write!(s, " {} {}", uv[0], uv[1]);
                        }
                        s.push('\n');
                    }
                }
            }
        }
        for a in &self.animations {
            let _ = writeln!(s, "animation");
            let _ = writeln!(s, " name {}", escape(&a.name));
            let _ = writeln!(s, " range {} {}", a.range.0, a.range.1);
            for c in &a.channels {
                let (kind, index) = match c.target {
                    Target::Object(id) => ("object", id.0 as usize),
                    Target::Material(m) => ("material", m),
                };
                let _ = writeln!(s, " channel {kind} {index} {} {}", c.property.name(), c.keys.len());
                for k in &c.keys {
                    let _ = writeln!(
                        s,
                        "k {} {} {} {} {}",
                        k.time,
                        k.interp.name(),
                        floats(&k.value),
                        floats(&k.in_tangent),
                        floats(&k.out_tangent)
                    );
                }
            }
        }
        if let Some(a) = self.active_animation {
            let _ = writeln!(s, "active_animation {a}");
        }
        let ids = |list: &[ObjectId]| {
            list.iter()
                .map(|i| i.0.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let _ = writeln!(s, "selected {}", ids(&self.selected));
        if let Some(active) = self.active {
            let _ = writeln!(s, "active {}", active.0);
        }
        s
    }

    /// Reads a scene written by [`Scene::save`]. The error text names the
    /// line.
    pub fn load(text: &str) -> Result<Scene, String> {
        Loader::new(text).load()
    }
}

/// Writes a `material` block.
fn save_material(s: &mut String, m: &Material) {
    let _ = writeln!(s, "material");
    let _ = writeln!(s, " name {}", escape(&m.name));
    let _ = writeln!(s, " color {}", floats(&m.base_color));
    let _ = writeln!(s, " pbr {} {}", m.metallic, m.roughness);
    let _ = writeln!(s, " emissive {}", floats(&m.emissive));
    match m.alpha {
        AlphaMode::Mask(cutoff) => {
            let _ = writeln!(s, " alpha mask {cutoff}");
        }
        other => {
            let _ = writeln!(s, " alpha {}", other.name());
        }
    }
    let _ = writeln!(s, " double_sided {}", m.double_sided as u8);
    let _ = writeln!(s, " normal_scale {}", m.normal_scale);
    let _ = writeln!(s, " occlusion_strength {}", m.occlusion_strength);
    for (slot, t) in m.maps() {
        let tr = &t.transform;
        let _ = writeln!(
            s,
            " map {} {} {} {} {} {} {}",
            slot.name(),
            t.image,
            t.sampler.wrap[0].name(),
            t.sampler.wrap[1].name(),
            t.sampler.nearest as u8,
            t.uv_set,
            floats(&[tr.offset[0], tr.offset[1], tr.rotation, tr.scale[0], tr.scale[1]])
        );
    }
}

/// `name`, or the name with a number like ".001" at the end, so that
/// `taken` is false for it.
fn unique(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    // Drop an old ".123" ending, so "Cube.001" gives "Cube.002".
    let base = match name.rsplit_once('.') {
        Some((base, digits)) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    };
    (1..)
        .map(|i| format!("{base}.{i:03}"))
        .find(|n| !taken(n))
        .expect("the list of numbers does not end")
}

/// Numbers with spaces between them. Rust prints the shortest text that
/// parses back to the same `f32`.
fn floats(values: &[f32]) -> String {
    values
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Makes a name fit on one line.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match (c, c == '\\') {
            (_, false) => c,
            (_, true) => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some(other) => other,
                None => c,
            },
        });
    }
    out
}

/// The largest object count a file may ask for; it guards the memory.
const MAX_SLOTS: usize = 1 << 24;

/// What the lines after a header line belong to.
enum Block {
    None,
    Texture,
    Material,
    Skin,
    Animation,
    Object(ObjectId),
}

struct Loader<'a> {
    /// (line number, text) of the lines that are not empty.
    lines: std::iter::Peekable<Box<dyn Iterator<Item = (usize, &'a str)> + 'a>>,
    line: usize,
}

impl<'a> Loader<'a> {
    fn new(text: &'a str) -> Loader<'a> {
        let lines = text
            .lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l.trim_start_matches([' ', '\t'])))
            .filter(|(_, l)| !l.is_empty());
        let lines: Box<dyn Iterator<Item = (usize, &'a str)> + 'a> = Box::new(lines);
        Loader {
            lines: lines.peekable(),
            line: 0,
        }
    }

    fn err<T>(&self, what: impl AsRef<str>) -> Result<T, String> {
        Err(format!("scene line {}: {}", self.line, what.as_ref()))
    }

    /// The next line as (keyword, rest).
    fn next_line(&mut self) -> Option<(&'a str, &'a str)> {
        let (n, text) = self.lines.next()?;
        self.line = n;
        Some(text.split_once(' ').unwrap_or((text, "")))
    }

    /// The next line, which must start with `key`.
    fn expect(&mut self, key: &str) -> Result<&'a str, String> {
        match self.next_line() {
            Some((k, rest)) if k == key => Ok(rest),
            _ => self.err(format!("expected a '{key}' line")),
        }
    }

    fn numbers<T: std::str::FromStr>(&self, text: &str) -> Result<Vec<T>, String> {
        let parsed: Result<Vec<T>, _> = text.split_ascii_whitespace().map(str::parse).collect();
        parsed.or_else(|_| self.err("bad number"))
    }

    /// Exactly `N` floats.
    fn floats<const N: usize>(&self, text: &str) -> Result<[f32; N], String> {
        self.numbers::<f32>(text)?
            .try_into()
            .or_else(|_| self.err(format!("expected {N} numbers")))
    }

    fn load(mut self) -> Result<Scene, String> {
        if self.next_line() != Some(("modeler-scene", "2")) {
            return self.err("not a modeler scene (version 2)");
        }
        let mut scene = Scene::new();
        let mut block = Block::None;
        while let Some((key, rest)) = self.next_line() {
            match (key, &block) {
                ("active_animation", _) => {
                    scene.active_animation = self.numbers::<usize>(rest)?.first().copied();
                }
                ("selected", _) => {
                    for id in self.numbers::<u32>(rest)? {
                        if scene.contains(ObjectId(id)) && !scene.is_selected(ObjectId(id)) {
                            scene.selected.push(ObjectId(id));
                        }
                    }
                }
                ("active", _) => {
                    let id = self.numbers::<u32>(rest)?.first().copied().map(ObjectId);
                    scene.set_active(id);
                }
                ("fps", _) => scene.fps = self.floats::<1>(rest)?[0],
                ("cursor", _) => scene.cursor = Vec3::from(self.floats::<3>(rest)?),
                ("slots", _) => {
                    let n = self.numbers::<usize>(rest)?.first().copied().unwrap_or(0);
                    if n > MAX_SLOTS {
                        return self.err("too many objects");
                    }
                    if n > scene.objects.len() {
                        scene.objects.resize(n, None);
                    }
                }
                ("texture", _) => {
                    let size = self.numbers::<u32>(rest)?;
                    let &[width, height] = size.as_slice() else {
                        return self.err("expected width and height");
                    };
                    scene.add_texture(Texture {
                        width,
                        height,
                        ..Texture::default()
                    });
                    block = Block::Texture;
                }
                ("material", Block::Object(id)) => {
                    let index = self.numbers::<usize>(rest)?.first().copied();
                    scene.get_mut(*id).expect("the object of this block").material = index;
                }
                ("material", _) => {
                    scene.materials.push(Material::default());
                    block = Block::Material;
                }
                ("skin", Block::Object(id)) => {
                    let id = *id;
                    let skin = self.skin_weights(rest)?;
                    scene.get_mut(id).expect("the object of this block").skin = Some(skin);
                }
                ("skin", _) => {
                    scene.skins.push(Skin { name: String::new(), joints: Vec::new(), inverse_bind: Vec::new() });
                    block = Block::Skin;
                }
                ("animation", _) => {
                    scene.animations.push(Animation::new("", 0.0));
                    block = Block::Animation;
                }
                ("object", _) => block = Block::Object(self.object(&mut scene, rest)?),
                ("name" | "mime" | "data", Block::Texture) => {
                    let texture =
                        Arc::make_mut(scene.textures.last_mut().expect("a texture block"));
                    match key {
                        "name" => texture.name = unescape(rest),
                        "mime" => texture.mime = unescape(rest),
                        _ => match base64_decode(rest) {
                            Ok(bytes) => texture.encoded = bytes,
                            Err(e) => return self.err(e),
                        },
                    }
                }
                (_, Block::Material) => {
                    let mut m = scene.materials.pop().expect("a material block");
                    self.material_line(&mut m, key, rest)?;
                    scene.materials.push(m);
                }
                ("name", Block::Skin) => scene.skins.last_mut().expect("a skin block").name = unescape(rest),
                ("joint", Block::Skin) => {
                    let f = self.numbers::<f32>(rest)?;
                    let (Some(&id), Ok(m)) = (f.first(), <[f32; 16]>::try_from(f.get(1..).unwrap_or(&[]))) else {
                        return self.err("expected a joint id and 16 numbers");
                    };
                    let skin = scene.skins.last_mut().expect("a skin block");
                    skin.joints.push(ObjectId(id as u32));
                    skin.inverse_bind.push(Mat4(m));
                }
                ("name", Block::Animation) => scene.animations.last_mut().expect("an animation block").name = unescape(rest),
                ("range", Block::Animation) => {
                    let r = self.floats::<2>(rest)?;
                    scene.animations.last_mut().expect("an animation block").range = (r[0], r[1]);
                }
                ("channel", Block::Animation) => {
                    let channel = self.channel(rest)?;
                    scene.animations.last_mut().expect("an animation block").channels.push(channel);
                }
                (_, &Block::Object(id)) => {
                    let mesh = if key == "mesh" {
                        Some(self.mesh(rest)?)
                    } else {
                        None
                    };
                    let object = scene.get_mut(id).expect("the object of this block");
                    match key {
                        "name" => object.name = unescape(rest),
                        "transform" => {
                            let f = self.floats::<10>(rest)?;
                            object.transform = Transform {
                                translation: Vec3::new(f[0], f[1], f[2]),
                                rotation: Quat::new(f[3], f[4], f[5], f[6]),
                                scale: Vec3::new(f[7], f[8], f[9]),
                            };
                        }
                        "flags" => {
                            let flags = self.numbers::<u8>(rest)?;
                            let &[visible, selectable] = flags.as_slice() else {
                                return self.err("expected two flags");
                            };
                            (object.visible, object.selectable) = (visible != 0, selectable != 0);
                        }
                        "mesh" => object.mesh = mesh.map(Arc::new),
                        _ => return self.err(format!("unknown line '{key}'")),
                    }
                }
                _ => return self.err(format!("unknown line '{key}'")),
            }
        }
        Ok(scene)
    }

    /// One line of a `material` block.
    fn material_line(&self, m: &mut Material, key: &str, rest: &str) -> Result<(), String> {
        match key {
            "name" => m.name = unescape(rest),
            "color" => m.base_color = self.floats::<4>(rest)?,
            "pbr" => [m.metallic, m.roughness] = self.floats::<2>(rest)?,
            "emissive" => m.emissive = self.floats::<3>(rest)?,
            "alpha" => {
                m.alpha = match rest.split_once(' ') {
                    Some(("mask", cutoff)) => AlphaMode::Mask(self.floats::<1>(cutoff)?[0]),
                    None if rest == "opaque" => AlphaMode::Opaque,
                    None if rest == "blend" => AlphaMode::Blend,
                    _ => return self.err("bad alpha mode"),
                }
            }
            "double_sided" => m.double_sided = rest.trim() == "1",
            "normal_scale" => m.normal_scale = self.floats::<1>(rest)?[0],
            "occlusion_strength" => m.occlusion_strength = self.floats::<1>(rest)?[0],
            "map" => {
                let parts: Vec<&str> = rest.split_ascii_whitespace().collect();
                let [slot, image, wrap_u, wrap_v, nearest, uv_set, ..] = parts[..] else {
                    return self.err("a map line is too short");
                };
                let (Some(slot), Some(wu), Some(wv)) = (MapSlot::from_name(slot), Wrap::from_name(wrap_u), Wrap::from_name(wrap_v)) else {
                    return self.err("bad map line");
                };
                let t = self.floats::<5>(&parts[6..].join(" "))?;
                *m.map_mut(slot) = Some(TexRef {
                    image: self.numbers::<usize>(image)?[0],
                    sampler: Sampler { wrap: [wu, wv], nearest: nearest == "1" },
                    uv_set: self.numbers::<u32>(uv_set)?[0],
                    transform: UvTransform { offset: [t[0], t[1]], rotation: t[2], scale: [t[3], t[4]] },
                });
            }
            _ => return self.err(format!("unknown line '{key}'")),
        }
        Ok(())
    }

    /// A `skin <index> <count>` line of an object and its `w` lines.
    fn skin_weights(&mut self, rest: &str) -> Result<SkinBinding, String> {
        let header = self.numbers::<usize>(rest)?;
        let &[skin, count] = header.as_slice() else {
            return self.err("expected a skin index and a count");
        };
        if count > MAX_SLOTS {
            return self.err("too many weights");
        }
        let mut weights = SkinWeights::default();
        for _ in 0..count {
            let line = self.expect("w")?;
            let f = self.numbers::<f32>(line)?;
            let Ok(f) = <[f32; 8]>::try_from(f) else {
                return self.err("expected 8 numbers");
            };
            weights.joints.push([f[0] as u16, f[1] as u16, f[2] as u16, f[3] as u16]);
            weights.weights.push([f[4], f[5], f[6], f[7]]);
        }
        Ok(SkinBinding { skin, weights: Arc::new(weights) })
    }

    /// A `channel <object|material> <index> <property> <count>` line and
    /// its `k` lines.
    fn channel(&mut self, rest: &str) -> Result<crate::animation::Channel, String> {
        let parts: Vec<&str> = rest.split_ascii_whitespace().collect();
        let [kind, index, property, count] = parts[..] else {
            return self.err("a channel line needs 4 parts");
        };
        let index = self.numbers::<usize>(index)?[0];
        let target = match kind {
            "object" => Target::Object(ObjectId(index as u32)),
            "material" => Target::Material(index),
            _ => return self.err("bad channel target"),
        };
        let Some(property) = Property::from_name(property) else {
            return self.err("bad channel property");
        };
        let count = self.numbers::<usize>(count)?[0];
        if count > MAX_SLOTS {
            return self.err("too many keys");
        }
        let mut channel = crate::animation::Channel::new(target, property);
        for _ in 0..count {
            let line = self.expect("k")?;
            let (time, line) = line.split_once(' ').unwrap_or((line, ""));
            let (interp, line) = line.split_once(' ').unwrap_or((line, ""));
            let Some(interp) = Interp::from_name(interp) else {
                return self.err("bad interpolation");
            };
            let f = self.floats::<12>(line)?;
            let four = |at: usize| [f[at], f[at + 1], f[at + 2], f[at + 3]];
            channel.keys.push(Key { time: self.floats::<1>(time)?[0], value: four(0), interp, in_tangent: four(4), out_tangent: four(8) });
        }
        Ok(channel)
    }

    /// Reads an `object <id> <parent or ->` line and adds the empty object.
    fn object(&mut self, scene: &mut Scene, rest: &str) -> Result<ObjectId, String> {
        let (id, parent) = rest.split_once(' ').unwrap_or((rest, "-"));
        let id = self
            .numbers::<usize>(id)?
            .first()
            .copied()
            .unwrap_or(usize::MAX);
        if id >= MAX_SLOTS {
            return self.err("bad object id");
        }
        let parent = match parent {
            "-" => None,
            text => {
                let p = ObjectId(self.numbers::<u32>(text)?[0]);
                if !scene.contains(p) {
                    return self.err("the parent must come before its children");
                }
                Some(p)
            }
        };
        if id >= scene.objects.len() {
            scene.objects.resize(id + 1, None);
        }
        if scene.objects[id].is_some() {
            return self.err("the object id is used twice");
        }
        let id = ObjectId(id as u32);
        scene.objects[id.0 as usize] = Some(Object {
            parent,
            ..Object::new("")
        });
        scene.siblings_mut(parent).push(id);
        Ok(id)
    }

    /// Reads the `v`, `f` and `t` lines after a `mesh` line.
    fn mesh(&mut self, rest: &str) -> Result<PolyMesh, String> {
        let header = self.numbers::<usize>(rest)?;
        let &[verts, faces, has_uvs] = header.as_slice() else {
            return self.err("expected vertex count, face count and UV flag");
        };
        let mut mesh = if has_uvs != 0 {
            PolyMesh::with_uvs()
        } else {
            PolyMesh::new()
        };
        for _ in 0..verts {
            let line = self.expect("v")?;
            mesh.add_vertex(Vec3::from(self.floats::<3>(line)?));
        }
        for _ in 0..faces {
            let line = self.expect("f")?;
            let face = self.numbers::<u32>(line)?;
            let added = if has_uvs != 0 {
                let line = self.expect("t")?;
                let flat = self.numbers::<f32>(line)?;
                let uvs = flat.as_chunks::<2>().0;
                mesh.add_face_uv(&face, uvs)
            } else {
                mesh.add_face(&face)
            };
            if added.is_none() {
                return self.err("bad face");
            }
        }
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    /// root (moved) > arm (rotated) > hand, and a second root.
    fn sample() -> (Scene, [ObjectId; 4]) {
        let mut scene = Scene::new();
        let mut root = Object::with_mesh("root", primitives::cube(2.0));
        root.transform.translation = Vec3::new(1.0, 0.0, 0.0);
        let root = scene.add(root, None);
        let mut arm = Object::new("arm");
        arm.transform.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
        let arm = scene.add(arm, Some(root));
        let mut hand = Object::with_mesh("hand", primitives::plane(1.0));
        hand.transform.translation = Vec3::new(0.0, 0.0, 2.0);
        let hand = scene.add(hand, Some(arm));
        let other = scene.add(Object::new("other"), None);
        (scene, [root, arm, hand, other])
    }

    #[test]
    fn hierarchy_and_world_matrices() {
        let (scene, [root, arm, hand, other]) = sample();
        assert_eq!(scene.len(), 4);
        assert_eq!(scene.roots(), &[root, other]);
        assert_eq!(
            scene.hierarchy(),
            vec![(root, 0), (arm, 1), (hand, 2), (other, 0)]
        );
        assert_eq!(scene.get(arm).unwrap().parent(), Some(root));
        assert_eq!(scene.get(root).unwrap().children(), &[arm]);
        // hand: +2 z, turned a quarter around y to +2 x, then moved +1 x.
        let world = scene.world_matrix(hand);
        assert!(close(
            world.transform_point(Vec3::ZERO),
            Vec3::new(3.0, 0.0, 0.0)
        ));
        let all = scene.world_matrices();
        assert_eq!(all.len(), 4);
        assert_eq!(all[2], (hand, world));
        assert_eq!(all[3].1, Mat4::IDENTITY);
        assert!(scene.is_ancestor(root, hand) && !scene.is_ancestor(hand, root));
        assert_eq!(scene.world_matrix(ObjectId(99)), Mat4::IDENTITY);
    }

    #[test]
    fn reparent_refuses_cycles_and_keeps_world() {
        let (mut scene, [root, arm, hand, other]) = sample();
        assert!(scene.reparent(root, Some(hand), false).is_err());
        assert!(scene.reparent(root, Some(root), false).is_err());
        assert!(scene.reparent(root, Some(ObjectId(50)), false).is_err());
        assert!(scene.reparent(ObjectId(50), None, false).is_err());

        let before = scene.world_matrix(hand).transform_point(Vec3::X);
        scene.reparent(hand, Some(other), true).unwrap();
        assert_eq!(scene.get(hand).unwrap().parent(), Some(other));
        assert!(scene.get(arm).unwrap().children().is_empty());
        assert!(close(
            scene.world_matrix(hand).transform_point(Vec3::X),
            before
        ));

        // Without the flag the local transform stays.
        let local = scene.get(hand).unwrap().transform;
        scene.reparent(hand, None, false).unwrap();
        assert_eq!(scene.get(hand).unwrap().transform, local);
        assert_eq!(scene.roots(), &[root, other, hand]);
        scene.set_child_index(hand, 0);
        assert_eq!(scene.roots(), &[hand, root, other]);
    }

    #[test]
    fn remove_takes_children_and_ids_are_not_reused() {
        let (mut scene, [root, arm, hand, other]) = sample();
        scene.select(hand, false);
        scene.select(other, true);
        assert_eq!(scene.remove(arm), vec![arm, hand]);
        assert!(!scene.contains(hand) && scene.contains(root));
        assert_eq!(scene.selected(), &[other]);
        assert_eq!(scene.active(), Some(other));
        assert!(scene.get(root).unwrap().children().is_empty());
        assert!(scene.remove(arm).is_empty());
        let new = scene.add(Object::new("new"), Some(arm));
        assert_eq!(new, ObjectId(4));
        // The parent was gone, so the object is a root.
        assert_eq!(scene.get(new).unwrap().parent(), None);
        assert_eq!(scene.len(), 3);
    }

    #[test]
    fn duplicate_is_deep_and_shares_meshes() {
        let (mut scene, [root, arm, hand, other]) = sample();
        let copy = scene.duplicate(root).unwrap();
        assert_eq!(scene.roots(), &[root, copy, other]);
        assert_eq!(scene.get(copy).unwrap().name, "root.001");
        assert_eq!(scene.len(), 7);
        let copy_arm = scene.get(copy).unwrap().children()[0];
        let copy_hand = scene.get(copy_arm).unwrap().children()[0];
        assert!(copy_arm != arm && copy_hand != hand);
        assert_eq!(scene.get(copy_hand).unwrap().name, "hand");
        assert_eq!(scene.world_matrix(copy_hand), scene.world_matrix(hand));
        // The mesh is shared until it is edited.
        let shared = |scene: &Scene| {
            Arc::ptr_eq(
                scene.get(root).unwrap().mesh.as_ref().unwrap(),
                scene.get(copy).unwrap().mesh.as_ref().unwrap(),
            )
        };
        assert!(shared(&scene));
        scene
            .get_mut(copy)
            .unwrap()
            .mesh_mut()
            .unwrap()
            .positions_mut()[0] = Vec3::ZERO;
        assert!(!shared(&scene));
        assert_eq!(
            scene.get(root).unwrap().mesh.as_deref(),
            Some(&primitives::cube(2.0))
        );
        let again = scene.duplicate(copy).unwrap();
        assert_eq!(scene.get(again).unwrap().name, "root.002");
        assert_eq!(scene.duplicate(ObjectId(77)), None);
    }

    #[test]
    fn clone_is_cheap_and_compares_equal() {
        let (mut scene, [root, ..]) = sample();
        scene.add_texture(Texture {
            name: "t".into(),
            ..Texture::default()
        });
        let undo = scene.clone();
        assert_eq!(undo, scene);
        let mesh = |s: &Scene| s.get(root).unwrap().mesh.clone().unwrap();
        assert!(Arc::ptr_eq(&mesh(&undo), &mesh(&scene)));
        assert!(Arc::ptr_eq(&undo.textures[0], &scene.textures[0]));
        // An edit copies the mesh for this scene only.
        scene
            .get_mut(root)
            .unwrap()
            .mesh_mut()
            .unwrap()
            .positions_mut()[0] = Vec3::ZERO;
        assert!(!Arc::ptr_eq(&mesh(&undo), &mesh(&scene)));
        assert_ne!(undo, scene);
        assert_eq!(*mesh(&undo), primitives::cube(2.0));
    }

    #[test]
    fn selection() {
        let (mut scene, [root, arm, hand, _]) = sample();
        scene.select(root, false);
        scene.select(arm, true);
        scene.select(root, true);
        assert_eq!(scene.selected(), &[root, arm]);
        assert_eq!(scene.active(), Some(root));
        scene.deselect(root);
        assert_eq!((scene.selected(), scene.active()), (&[arm][..], Some(arm)));
        scene.select(hand, false);
        assert_eq!(scene.selected(), &[hand]);
        scene.select(ObjectId(99), false);
        assert_eq!(scene.selected(), &[hand]);
        scene.get_mut(arm).unwrap().selectable = false;
        scene.select_all();
        assert_eq!(scene.selected().len(), 3);
        assert_eq!(scene.active(), Some(hand));
        scene.clear_selection();
        assert!(scene.selected().is_empty() && scene.active().is_none());
    }

    #[test]
    fn save_and_load_round_trip() {
        let (mut scene, [root, arm, hand, other]) = sample();
        scene.cursor = Vec3::new(0.1, -2.5, 1e-7);
        let texture = scene.add_texture(Texture {
            name: "wood grain".into(),
            width: 4,
            height: 2,
            pixels: vec![0xff00_00ff; 8],
            encoded: vec![1, 2, 3, 250, 251],
            mime: "image/png".into(),
        });
        scene.add_texture(Texture::default());
        scene.fps = 30.0;
        scene.add_material(Material::named("unused"));
        let paint = scene.add_material(Material {
            name: "red paint".into(),
            base_color: [1.0, 0.25, 0.1, 0.5],
            metallic: 0.3,
            roughness: 0.7,
            emissive: [0.5, 0.0, 0.25],
            alpha: AlphaMode::Mask(0.4),
            double_sided: true,
            base_map: Some(TexRef::new(texture)),
            normal_map: Some(TexRef {
                image: 1,
                sampler: Sampler { wrap: [Wrap::Clamp, Wrap::Mirror], nearest: true },
                uv_set: 1,
                transform: UvTransform { offset: [0.5, 0.25], rotation: 0.1, scale: [2.0, 3.0] },
            }),
            normal_scale: 0.5,
            occlusion_strength: 0.75,
            ..Material::default()
        });
        scene.skins.push(Skin { name: "rig".into(), joints: vec![arm, hand], inverse_bind: vec![Mat4::IDENTITY, Mat4::translation(Vec3::X)] });
        let o = scene.get_mut(root).unwrap();
        o.name = "a name\nwith a line break \\ and  spaces ".into();
        o.material = Some(paint);
        let n = o.mesh.as_ref().unwrap().vertex_count();
        o.skin = Some(SkinBinding { skin: 0, weights: Arc::new(SkinWeights { joints: vec![[0, 1, 0, 0]; n], weights: vec![[0.25, 0.75, 0.0, 0.0]; n] }) });
        let mut anim = Animation::new("Walk", 2.5);
        anim.channel_mut(Target::Object(arm), Property::Rotation).keys = vec![
            Key::new(0.0, [0.0, 0.0, 0.0, 1.0]).with_interp(Interp::Cubic),
            Key { time: 1.25, value: [0.0, 1.0, 0.0, 0.0], interp: Interp::Step, in_tangent: [0.5; 4], out_tangent: [-0.5; 4] },
        ];
        anim.channel_mut(Target::Material(paint), Property::Roughness).set_key(0.5, [0.1, 0.0, 0.0, 0.0]);
        scene.animations.push(anim);
        scene.animations.push(Animation::new("Empty", 1.0));
        scene.active_animation = Some(1);
        let o = scene.get_mut(root).unwrap();
        o.transform.scale = Vec3::new(1.0, 2.0, 1.0 / 3.0);
        scene.get_mut(arm).unwrap().visible = false;
        scene.get_mut(hand).unwrap().selectable = false;
        scene
            .get_mut(hand)
            .unwrap()
            .mesh_mut()
            .unwrap()
            .set_uvs(None);
        // A hole in the ids and a changed child order.
        let gone = scene.add(Object::new("gone"), None);
        let last = scene.add(Object::new(""), Some(root));
        scene.remove(gone);
        scene.set_child_index(last, 0);
        scene.select(hand, false);
        scene.select(other, true);

        let text = scene.save();
        let loaded = Scene::load(&text).unwrap();
        // Decoded pixels are not saved.
        let mut expected = scene.clone();
        Arc::make_mut(&mut expected.textures[0]).pixels.clear();
        assert_eq!(loaded, expected);
        assert_eq!(loaded.save(), text);
        // New ids go on after the saved ones.
        let mut loaded = loaded;
        assert_eq!(loaded.add(Object::new("x"), None), ObjectId(6));
        assert_eq!(Scene::load(&Scene::new().save()).unwrap(), Scene::new());
    }

    #[test]
    fn load_reports_bad_files() {
        assert!(Scene::load("").is_err());
        assert!(Scene::load("something else").is_err());
        let bad = |body: &str| Scene::load(&format!("modeler-scene 2\n{body}")).unwrap_err();
        assert!(bad("cursor 1 2").contains("line 2"));
        assert!(bad("object 0 5").contains("parent"));
        assert!(bad("object 0 -\nobject 0 -").contains("twice"));
        assert!(bad("object 0 -\n mesh 1 1 0\nv 0 0 0\nf 0 0 0 7").contains("line 5"));
        assert!(bad("object 0 -\n mesh 2 0 0\nv 0 0 0\nselected").contains("'v'"));
        assert!(bad("slots 99999999999").contains("many"));
        assert!(bad("what 1").contains("unknown"));
        assert!(bad("texture 1 1\n data !!!").contains("base64"));
        assert!(bad("material\n alpha sometimes").contains("alpha"));
        assert!(bad("material\n map base 0 repeat").contains("short"));
        assert!(bad("animation\n channel object 0 size 1\nk 0 linear 0 0 0 0 0 0 0 0 0 0 0 0").contains("property"));
        assert!(bad("animation\n channel object 0 scale 1\nk 0 bouncy 0 0 0 0 0 0 0 0 0 0 0 0").contains("interpolation"));
        assert!(Scene::load("modeler-scene 1\n").unwrap_err().contains("version 2"));
    }
}
