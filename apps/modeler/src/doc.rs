//! The modeler's document: the scene, what is selected, the mode, and
//! every change the user can make to them.
//!
//! The 3D views (viewport.rs), the panels and the menus all work on one
//! `Doc` behind a mutex ([`Shared`]). Three rules keep it simple:
//!
//! - **Undo by snapshot.** [`State`] (the scene, the mode, the selection)
//!   is cheap to clone: objects share their meshes through `Arc`. An edit
//!   keeps the state before it and puts a [`Step`] with both states in
//!   the `outbox`; the app turns steps into commands of the app-kit
//!   `UndoStack` (history.rs). A drag is one step: `begin_edit` at the
//!   press, changes while it runs, `commit` at the release (or `cancel`).
//! - **Draw data is cached per object** and made again only when the mesh
//!   changed: triangles, edge lines, the outline mesh, the BVH for
//!   picking. A camera move or an object move makes nothing new.
//! - **`revision` counts changes.** Views draw again and panels sync when
//!   it moved.

use crate::gizmo::{Delta, Frame, Snap};
use crate::nav::NavPreset;
use crate::shading::{self, EditParts, Parts};
use rf_render::scene3d::{AlphaMode3d, Material3d, Scene3d, Texture3d};
use mesh::pick::{self, PickTarget, View};
use mesh::tools::{self, MergeAt};
use mesh::{Aabb, AlphaMode, Bvh, Mat4, Material, Normals, Object, ObjectId, PolyMesh, Quat, Sampler, Scene, SelectMode, Selection, UvTransform, Vec3};
use rf_render::soft3d::Mesh as DrawMesh;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

/// The document as the views and the app share it.
pub type Shared = Arc<Mutex<Doc>>;

/// What the eye and the lock of the outliner switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Hidden,
    Locked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Object,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tool {
    Select,
    #[default]
    Move,
    Rotate,
    Scale,
}

/// The point a turn or a scale goes around.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pivot {
    #[default]
    Median,
    Active,
    Individual,
    Cursor,
}

/// The axes of the gizmo and of the X, Y, Z constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Global,
    Local,
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SnapTo {
    #[default]
    Grid,
    Vertex,
}

/// Tool settings: not part of undo.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Settings {
    pub tool: Tool,
    pub pivot: Pivot,
    pub orientation: Orientation,
    pub snap: Snap,
    pub snap_to: SnapTo,
    pub nav: NavPreset,
    /// Wireframe views hide the edges behind faces.
    pub hidden_line: bool,
    /// Solid views use a matcap.
    pub matcap: bool,
    /// Edit mode shows face normals.
    pub show_normals: bool,
}

// region: doc-state
/// What undo puts back.
#[derive(Clone, PartialEq)]
pub struct State {
    pub scene: Scene,
    pub mode: Mode,
    /// What edit mode selects: vertices, edges or faces.
    pub elem: SelectMode,
    /// The selection in the mesh of the active object (edit mode).
    pub sel: Selection,
    /// Objects drawn with smooth normals.
    pub smooth: BTreeSet<u32>,
}
// endregion

/// One undo step: the state before and after an edit. `label` is a
/// language key (`undo.move`).
pub struct Step {
    pub label: &'static str,
    pub before: State,
    pub after: State,
}

/// The primitives of the Add menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Cube,
    Plane,
    Sphere,
    Cylinder,
    Torus,
    Grid,
    /// A sphere of about 100 000 triangles, to see how fast the views are.
    Dense,
}

impl Primitive {
    /// From the action name (`add.cube`).
    pub fn from_name(name: &str) -> Option<Primitive> {
        Some(match name {
            "cube" => Primitive::Cube,
            "plane" => Primitive::Plane,
            "sphere" => Primitive::Sphere,
            "cylinder" => Primitive::Cylinder,
            "torus" => Primitive::Torus,
            "grid" => Primitive::Grid,
            "dense" => Primitive::Dense,
            _ => return None,
        })
    }

    fn make(self) -> (&'static str, PolyMesh) {
        use mesh::primitives as p;
        match self {
            Primitive::Cube => ("Cube", p::cube(2.0)),
            Primitive::Plane => ("Plane", p::plane(2.0)),
            Primitive::Sphere => ("Sphere", p::uv_sphere(1.0, 32, 16)),
            Primitive::Cylinder => ("Cylinder", p::cylinder(1.0, 2.0, 32)),
            Primitive::Torus => ("Torus", p::torus(1.0, 0.25, 48, 12)),
            Primitive::Grid => ("Grid", p::grid(2.0, 2.0, 10, 10)),
            Primitive::Dense => ("Dense sphere", p::uv_sphere(1.0, 320, 158)),
        }
    }
}

/// The edit mode tools that need no pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeshTool {
    Extrude,
    Inset(f32),
    Bevel(f32),
    /// Cut the ring of quads through this edge.
    LoopCut(u32, u32),
    Subdivide,
    MergeCenter,
    MergeByDistance,
    Delete,
    Dissolve,
    Flip,
    Recalc,
    Duplicate,
}

impl MeshTool {
    pub fn label(self) -> &'static str {
        match self {
            MeshTool::Extrude => "undo.extrude",
            MeshTool::Inset(_) => "undo.inset",
            MeshTool::Bevel(_) => "undo.bevel",
            MeshTool::LoopCut(..) => "undo.loop-cut",
            MeshTool::Subdivide => "undo.subdivide",
            MeshTool::MergeCenter | MeshTool::MergeByDistance => "undo.merge",
            MeshTool::Delete => "undo.delete",
            MeshTool::Dissolve => "undo.dissolve",
            MeshTool::Flip => "undo.flip",
            MeshTool::Recalc => "undo.recalc",
            MeshTool::Duplicate => "undo.duplicate",
        }
    }
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hover {
    #[default]
    None,
    Object(ObjectId),
    Elem(SelectMode, u32),
}

/// The draw data of one object, made from its mesh.
/// What the draw data of an object is made from: the mesh (pointer and
/// revision), smooth normals, and the UV transform of the base color map.
#[derive(Clone, Copy, PartialEq)]
struct MeshKey {
    mesh: usize,
    rev: u64,
    smooth: bool,
    uv: UvTransform,
}

struct Cache {
    key: MeshKey,
    solid: Arc<DrawMesh>,
    /// The mesh vertex of each vertex of `solid` and of `outline` (for
    /// skinning).
    solid_vert: Vec<u32>,
    outline_vert: Vec<u32>,
    /// The meshes in the pose of the skin's joints (skinned objects only).
    posed: Option<Posed>,
    wire: Arc<DrawMesh>,
    outline: Arc<DrawMesh>,
    /// Which face each triangle of `solid` belongs to.
    tri_face: Vec<u32>,
    bvh: Option<Arc<Bvh>>,
    bounds: Aabb,
    edit: Option<EditCache>,
    /// The triangles with the id of their face as vertex color (see
    /// `shading::id_color`), made when a view first picks faces.
    face_ids: Option<Arc<DrawMesh>>,
}

/// A decoded image of the scene as the renderers take it. The sampler
/// says how it repeats outside 0..1 and whether it is smoothed.
fn texture3d(texture: &mesh::Texture, sampler: mesh::Sampler) -> Texture3d {
    let wrap = |w: mesh::Wrap| match w {
        mesh::Wrap::Repeat => rf_render::scene3d::Wrap::Repeat,
        mesh::Wrap::Clamp => rf_render::scene3d::Wrap::Clamp,
        mesh::Wrap::Mirror => rf_render::scene3d::Wrap::Mirror,
    };
    Texture3d { wrap: sampler.wrap.map(wrap), nearest: sampler.nearest, ..Texture3d::new(texture.width, texture.height, texture.pixels.clone()) }
}

/// The draw meshes of a skinned object, bent by its joints.
struct Posed {
    /// The joint matrices they were made with.
    joints: Vec<Mat4>,
    solid: Arc<DrawMesh>,
    wire: Arc<DrawMesh>,
    outline: Arc<DrawMesh>,
}

/// How an object looks in the Material mode, ready for the renderers.
#[derive(Clone)]
pub struct Look {
    /// The base color as the renderers take it: sRGB, straight alpha.
    pub color: u32,
    /// How shiny it is, 0..1.
    pub specular: f32,
    /// The base color map.
    pub texture: Option<Arc<Texture3d>>,
    /// The whole material with its maps, for renderers that light per pixel.
    pub material: Arc<Material3d>,
    /// See-through (alpha mode blend): drawn without depth writes.
    pub blend: bool,
    /// Both sides are drawn.
    pub double_sided: bool,
}

/// The edit mode overlays of the edit object, made from the selection.
struct EditCache {
    key: (u64, SelectMode, bool),
    edges: Arc<DrawMesh>,
    dots: Option<Arc<DrawMesh>>,
    faces: Option<Arc<DrawMesh>>,
    normals: Option<Arc<DrawMesh>>,
}

/// A running move, turn or scale: what it changes and where that began.
struct Grab {
    /// Object mode: the object, its world matrix at the start, the
    /// inverse of its parent's world matrix.
    objects: Vec<(ObjectId, Mat4, Mat4)>,
    /// Edit mode: the vertices that move.
    verts: Option<GrabVerts>,
}

/// The vertices a grab moves in edit mode.
struct GrabVerts {
    object: ObjectId,
    verts: Vec<u32>,
    /// Their positions when the grab began.
    start: Vec<Vec3>,
    /// The object's world matrix and its inverse.
    world: Mat4,
    inverse: Mat4,
}

/// A tool with an amount set by the pointer (inset, bevel): the mesh and
/// the selection it starts from each time the amount changes.
struct Amount {
    tool: MeshTool,
    object: ObjectId,
    mesh: Arc<PolyMesh>,
    sel: Selection,
}

pub struct Doc {
    pub state: State,
    pub settings: Settings,
    /// Counts every change that a view or a panel may show.
    pub revision: u64,
    /// Finished edits, for the app's undo stack.
    pub outbox: Vec<Step>,
    /// A line for the status bar while a tool runs (empty: the selection).
    pub status: String,
    pub hover: Hover,
    /// The state before the running edit.
    pending: Option<State>,
    grab: Option<Grab>,
    amount: Option<Amount>,
    /// Counts changes of each object's mesh (see `Cache::key`).
    mesh_rev: HashMap<ObjectId, u64>,
    sel_rev: u64,
    caches: HashMap<ObjectId, Cache>,
    /// The scene's textures as the renderers take them, by the image's
    /// pointer and the sampler.
    textures: HashMap<(usize, Sampler), Arc<Texture3d>>,
    /// The scene's materials as the renderers take them, by index (the
    /// default material: `usize::MAX`), with the material and the image
    /// pointers they were made from.
    materials3d: HashMap<usize, (Material, [usize; 5], Arc<Material3d>)>,
}

/// What the numbers of an id picture stand for (see `Doc::id_scene`).
#[derive(Clone, Debug, PartialEq)]
pub enum IdMap {
    /// Number i is this object.
    Objects(Vec<ObjectId>),
    /// Number i is face i of the edit object.
    Faces,
}

impl IdMap {
    /// What a pixel of the id picture is.
    pub fn hover(&self, pixel: u32) -> Hover {
        match (self, shading::id_of(pixel)) {
            (IdMap::Objects(ids), Some(i)) => ids.get(i as usize).map_or(Hover::None, |id| Hover::Object(*id)),
            (IdMap::Faces, Some(i)) => Hover::Elem(SelectMode::Face, i),
            _ => Hover::None,
        }
    }
}

impl Default for Doc {
    fn default() -> Doc {
        Doc::new()
    }
}

impl Doc {
    /// A new scene: one cube that stands on the ground.
    pub fn new() -> Doc {
        let mut scene = Scene::new();
        let mut cube = Object::with_mesh("Cube", mesh::primitives::cube(2.0));
        cube.transform.translation = Vec3::new(0.0, 1.0, 0.0);
        // (the orange of the first cube, given in sRGB)
        let orange = [0.72, 0.45, 0.2].map(mesh::material::srgb_to_linear);
        let material = Material { base_color: [orange[0], orange[1], orange[2], 1.0], roughness: 0.35, ..Material::named("Material") };
        cube.material = Some(scene.add_material(material));
        let id = scene.add(cube, None);
        scene.select(id, false);
        Doc::with_scene(scene)
    }

    pub fn with_scene(scene: Scene) -> Doc {
        Doc {
            state: State { scene, mode: Mode::Object, elem: SelectMode::Vert, sel: Selection::new(), smooth: BTreeSet::new() },
            settings: Settings::default(),
            revision: 1,
            outbox: Vec::new(),
            status: String::new(),
            hover: Hover::None,
            pending: None,
            grab: None,
            amount: None,
            mesh_rev: HashMap::new(),
            sel_rev: 0,
            caches: HashMap::new(),
            textures: HashMap::new(),
            materials3d: HashMap::new(),
        }
    }

    pub fn shared(self) -> Shared {
        Arc::new(Mutex::new(self))
    }

    /// Something a view or a panel shows has changed.
    pub fn touch(&mut self) {
        self.revision += 1;
        self.sel_rev += 1;
    }

    // ---- undo ---------------------------------------------------------------

    // region: doc-undo
    /// Keep the state as it is now: the edit that follows can be
    /// committed as one step or cancelled.
    pub fn begin_edit(&mut self) {
        if self.pending.is_none() {
            self.pending = Some(self.state.clone());
        }
    }

    /// End the running edit as one undo step. Nothing is recorded when
    /// nothing changed.
    pub fn commit(&mut self, label: &'static str) {
        if let Some(before) = self.pending.take()
            && before != self.state
        {
            self.outbox.push(Step { label, before, after: self.state.clone() });
        }
        (self.grab, self.amount) = (None, None);
        self.touch();
    }

    /// End the running edit and put everything back.
    pub fn cancel(&mut self) {
        if let Some(before) = self.pending.take() {
            self.restore(&before);
        }
        (self.grab, self.amount) = (None, None);
    }
    // endregion

    /// One change as one undo step.
    pub fn edit<R>(&mut self, label: &'static str, f: impl FnOnce(&mut Doc) -> R) -> R {
        self.begin_edit();
        let r = f(self);
        self.commit(label);
        r
    }

    /// The eye or the lock of an object: `Flag::Hidden` hides it and all
    /// below it, `Flag::Locked` makes it unselectable. One undo step. What
    /// can no longer be picked leaves the selection (and edit mode when it
    /// was the edit object); the selection is never widened.
    pub fn set_object_flag(&mut self, id: ObjectId, flag: Flag, on: bool) {
        let label = match flag {
            Flag::Hidden => "undo.visibility",
            Flag::Locked => "undo.lock",
        };
        self.edit(label, |d| {
            if let Some(o) = d.state.scene.get_mut(id) {
                match flag {
                    Flag::Hidden => o.visible = !on,
                    Flag::Locked => o.selectable = !on,
                }
            }
            d.state.scene.drop_unpickable();
            if d.state.mode == Mode::Edit && d.edit_object().is_none() {
                d.state.mode = Mode::Object;
                d.state.sel = Selection::new();
            }
            d.hover = Hover::None;
        });
    }

    /// Show another state (undo, redo, a loaded file).
    pub fn restore(&mut self, state: &State) {
        self.state = state.clone();
        // meshes are compared by pointer: every changed one is made again
        self.touch();
    }

    /// True while a drag or a tool is changing the document.
    pub fn editing(&self) -> bool {
        self.pending.is_some()
    }

    // ---- objects --------------------------------------------------------------

    pub fn scene(&self) -> &Scene {
        &self.state.scene
    }

    /// The object whose mesh edit mode works on.
    pub fn edit_object(&self) -> Option<ObjectId> {
        let id = self.state.scene.active()?;
        (self.state.mode == Mode::Edit && self.state.scene.get(id)?.mesh.is_some()).then_some(id)
    }

    fn edit_mesh(&self) -> Option<(ObjectId, &PolyMesh)> {
        let id = self.edit_object()?;
        Some((id, self.state.scene.get(id)?.mesh.as_deref()?))
    }

    /// The mesh of `id` to change. Its draw data is made again.
    pub fn mesh_mut(&mut self, id: ObjectId) -> Option<&mut PolyMesh> {
        *self.mesh_rev.entry(id).or_default() += 1;
        self.revision += 1;
        self.state.scene.get_mut(id)?.mesh_mut()
    }

    /// The material of an object, to change. An object without one gets a
    /// new material first (inside the running edit).
    pub fn material_of_mut(&mut self, id: ObjectId) -> Option<&mut Material> {
        let scene = &mut self.state.scene;
        let index = match scene.get(id)?.material.filter(|&m| m < scene.materials.len()) {
            Some(m) => m,
            None => {
                let name = scene.unique_material_name("Material");
                let m = scene.add_material(Material::named(name));
                scene.get_mut(id)?.material = Some(m);
                m
            }
        };
        self.touch();
        self.state.scene.materials.get_mut(index)
    }

    /// Object mode or edit mode. Edit mode needs an active object with a
    /// mesh; it starts with nothing selected.
    pub fn set_mode(&mut self, mode: Mode) -> bool {
        if mode == self.state.mode {
            return true;
        }
        if mode == Mode::Edit {
            let Some(id) = self.state.scene.active() else { return false };
            if self.state.scene.get(id).is_none_or(|o| o.mesh.is_none()) {
                return false;
            }
            self.state.scene.select(id, false);
        }
        self.state.mode = mode;
        self.state.sel = Selection::new();
        self.hover = Hover::None;
        self.touch();
        true
    }

    pub fn set_elem(&mut self, elem: SelectMode) {
        if let Some((_, mesh)) = self.edit_mesh() {
            // keep what is selected, seen as the new kind of element
            let mut sel = self.state.sel.clone();
            sel.flush(mesh, self.state.elem);
            self.state.sel = sel;
        }
        self.state.elem = elem;
        self.touch();
    }

    /// Add a primitive at the 3D cursor and select it.
    pub fn add(&mut self, primitive: Primitive) -> ObjectId {
        self.edit("undo.add", |d| {
            d.state.mode = Mode::Object;
            let (name, mesh) = primitive.make();
            let mut object = Object::with_mesh(d.state.scene.unique_name(name), mesh);
            object.transform.translation = d.state.scene.cursor;
            let id = d.state.scene.add(object, None);
            d.state.scene.select(id, false);
            if matches!(primitive, Primitive::Sphere | Primitive::Torus | Primitive::Dense) {
                d.state.smooth.insert(id.0);
            }
            id
        })
    }

    /// Delete the selected objects (with their children).
    pub fn delete_objects(&mut self) {
        self.edit("undo.delete-object", |d| {
            for id in d.state.scene.selected().to_vec() {
                d.state.scene.remove(id);
            }
            d.state.scene.clear_selection();
            d.hover = Hover::None;
        });
    }

    /// Copy the selected objects, inside the running edit; the copies are
    /// selected (a move can follow in the same undo step).
    pub fn copy_objects(&mut self) {
        let selected = self.state.scene.selected().to_vec();
        self.state.scene.clear_selection();
        for id in selected {
            let smooth = self.state.smooth.contains(&id.0);
            if let Some(copy) = self.state.scene.duplicate(id) {
                self.state.scene.select(copy, true);
                if smooth {
                    self.state.smooth.insert(copy.0);
                }
            }
        }
        self.touch();
    }

    /// Smooth or flat normals for the selected objects.
    pub fn set_smooth(&mut self, smooth: bool) {
        self.edit("undo.shade", |d| {
            for id in d.state.scene.selected().to_vec() {
                if smooth {
                    d.state.smooth.insert(id.0);
                } else {
                    d.state.smooth.remove(&id.0);
                }
            }
        });
    }

    /// True when the active object is drawn smooth.
    pub fn is_smooth(&self) -> bool {
        self.state.scene.active().is_some_and(|id| self.state.smooth.contains(&id.0))
    }

    /// The local transform of an object as the Properties panel shows it:
    /// location, rotation in degrees (x, y, z), scale.
    pub fn transform_fields(&self, id: ObjectId) -> Option<[[f64; 3]; 3]> {
        let t = self.state.scene.get(id)?.transform;
        let e = t.rotation.to_euler_xyz();
        let v = |v: Vec3| [v.x as f64, v.y as f64, v.z as f64];
        Some([v(t.translation), [e.x.to_degrees() as f64, e.y.to_degrees() as f64, e.z.to_degrees() as f64], v(t.scale)])
    }

    /// Set one row of [`transform_fields`](Self::transform_fields): 0
    /// location, 1 rotation, 2 scale. The caller wraps a drag in
    /// `begin_edit` and `commit`.
    pub fn set_transform_field(&mut self, id: ObjectId, row: usize, v: [f64; 3]) {
        let Some(o) = self.state.scene.get_mut(id) else { return };
        let v = Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
        match row {
            0 => o.transform.translation = v,
            1 => o.transform.rotation = Quat::from_euler_xyz(v.x.to_radians(), v.y.to_radians(), v.z.to_radians()),
            _ => o.transform.scale = v,
        }
        self.touch();
    }

    // ---- draw data ------------------------------------------------------------

    fn mesh_key(&self, id: ObjectId) -> Option<MeshKey> {
        let object = self.state.scene.get(id)?;
        let mesh = object.mesh.as_ref()?;
        // the maps read the UVs through the transform of the base color map
        let material = self.state.scene.material(object.material);
        let uv = material.maps().next().map_or(UvTransform::IDENTITY, |(_, t)| t.transform);
        Some(MeshKey { mesh: Arc::as_ptr(mesh) as usize, rev: self.mesh_rev.get(&id).copied().unwrap_or(0), smooth: self.state.smooth.contains(&id.0), uv })
    }

    /// Make the draw data of `id` if its mesh changed. False: no mesh.
    fn ensure(&mut self, id: ObjectId) -> bool {
        let Some(key) = self.mesh_key(id) else {
            self.caches.remove(&id);
            return false;
        };
        if self.caches.get(&id).is_some_and(|c| c.key == key) {
            return true;
        }
        let Some(mesh) = self.state.scene.get(id).and_then(|o| o.mesh.as_deref()) else { return false };
        let uvs = |t: &mesh::TriBuffers| if key.uv.is_identity() { t.uvs.clone() } else { t.uvs.iter().map(|&uv| key.uv.apply(uv)).collect() };
        let to_draw = |t: &mesh::TriBuffers| Arc::new(DrawMesh { positions: t.positions.clone(), normals: t.normals.clone(), uvs: uvs(t), colors: Vec::new(), indices: t.indices.clone() });
        // smooth: the mesh's own normals (an imported file's) when it has them
        let tris = mesh.triangulate(if key.smooth { Normals::Own } else { Normals::Flat });
        let solid = to_draw(&tris);
        // the outline is pushed out along smooth normals of shared vertices
        let (outline, outline_vert) = if key.smooth && !mesh.has_normals() {
            (solid.clone(), tris.corner_vert.clone())
        } else {
            let smooth = mesh.triangulate(Normals::Smooth);
            (to_draw(&smooth), smooth.corner_vert)
        };
        let wire = Arc::new(DrawMesh { positions: mesh.positions().iter().map(|p| p.to_array()).collect(), indices: mesh.edges().iter().flatten().copied().collect(), ..DrawMesh::default() });
        self.caches.insert(id, Cache { key, solid, solid_vert: tris.corner_vert, outline_vert, posed: None, wire, outline, tri_face: tris.tri_face, bvh: None, bounds: mesh.bounds(), edit: None, face_ids: None });
        true
    }

    /// Bend the draw meshes of a skinned object into the pose of its
    /// joints. Nothing is done while the pose stays the same; an object
    /// without a skin (or whose weights no longer fit its mesh) has none.
    fn ensure_pose(&mut self, id: ObjectId) {
        let scene = &self.state.scene;
        let Some(object) = scene.get(id) else { return };
        let (Some(mesh), Some(binding)) = (object.mesh.as_deref(), object.skin.as_ref()) else {
            if let Some(c) = self.caches.get_mut(&id) {
                c.posed = None;
            }
            return;
        };
        let Some(c) = self.caches.get_mut(&id) else { return };
        if !binding.weights.fits(mesh.vertex_count()) {
            c.posed = None;
            return;
        }
        let joints = scene.joint_matrices(id).unwrap_or_default();
        if c.posed.as_ref().is_some_and(|p| p.joints == joints) {
            return;
        }
        // one matrix per mesh vertex
        let mats: Vec<Mat4> = (0..mesh.vertex_count()).map(|v| binding.weights.matrix(v, &joints)).collect();
        let bend = |base: &DrawMesh, verts: &[u32]| {
            let mut out = base.clone();
            for ((p, n), &v) in out.positions.iter_mut().zip(out.normals.iter_mut()).zip(verts) {
                let m = &mats[v as usize];
                *p = m.transform_point(Vec3::from(*p)).to_array();
                *n = m.transform_vector(Vec3::from(*n)).normalize().to_array();
            }
            Arc::new(out)
        };
        let solid = bend(&c.solid, &c.solid_vert);
        let outline = if Arc::ptr_eq(&c.solid, &c.outline) { solid.clone() } else { bend(&c.outline, &c.outline_vert) };
        let mut wire = (*c.wire).clone();
        for (v, p) in wire.positions.iter_mut().enumerate() {
            *p = mats[v].transform_point(Vec3::from(*p)).to_array();
        }
        c.posed = Some(Posed { joints, solid, wire: Arc::new(wire), outline });
    }

    /// The triangles of an object as they are drawn now (bent by its skin).
    fn drawn_solid(&self, id: ObjectId) -> Option<&Arc<DrawMesh>> {
        let c = self.caches.get(&id)?;
        Some(c.posed.as_ref().map_or(&c.solid, |p| &p.solid))
    }

    /// Call `f` with the draw meshes of an object. `None`: it has no mesh.
    pub fn with_parts<R>(&mut self, id: ObjectId, f: impl FnOnce(&Parts) -> R) -> Option<R> {
        if !self.ensure(id) {
            return None;
        }
        self.ensure_pose(id);
        let c = self.caches.get(&id)?;
        Some(match &c.posed {
            Some(p) => f(&Parts { solid: &p.solid, wire: &p.wire, outline: &p.outline }),
            None => f(&Parts { solid: &c.solid, wire: &c.wire, outline: &c.outline }),
        })
    }

    /// Call `f` with the edit mode overlays of the edit object.
    pub fn with_edit_parts<R>(&mut self, f: impl FnOnce(&EditParts) -> R) -> Option<R> {
        let id = self.edit_object()?;
        if !self.ensure(id) {
            return None;
        }
        let key = (self.sel_rev, self.state.elem, self.settings.show_normals);
        if self.caches.get(&id)?.edit.as_ref().is_none_or(|e| e.key != key) {
            let edit = self.edit_cache(id, key)?;
            self.caches.get_mut(&id)?.edit = Some(edit);
        }
        let e = self.caches.get(&id)?.edit.as_ref()?;
        Some(f(&EditParts { edges: &e.edges, dots: e.dots.as_ref(), faces: e.faces.as_ref(), normals: e.normals.as_ref() }))
    }

    fn edit_cache(&self, id: ObjectId, key: (u64, SelectMode, bool)) -> Option<EditCache> {
        let mesh = self.state.scene.get(id)?.mesh.as_deref()?;
        let cache = self.caches.get(&id)?;
        let (sel, elem) = (&self.state.sel, self.state.elem);
        let pos = |v: u32| mesh.position(v).to_array();
        // every edge has its own two vertices, so it has its own color
        let mut edges = DrawMesh::default();
        for (e, &[a, b]) in mesh.edges().iter().enumerate() {
            let color = |v: u32| {
                let on = if elem == SelectMode::Vert { sel.verts.contains(v) } else { sel.edges.contains(e as u32) };
                if on { shading::ACTIVE } else { shading::WIRE }
            };
            edges.positions.extend([pos(a), pos(b)]);
            edges.colors.extend([color(a), color(b)]);
        }
        edges.indices = (0..edges.positions.len() as u32).collect();
        let dots = (elem == SelectMode::Vert).then(|| {
            let n = mesh.vertex_count() as u32;
            Arc::new(DrawMesh {
                positions: mesh.positions().iter().map(|p| p.to_array()).collect(),
                colors: (0..n).map(|v| if sel.verts.contains(v) { shading::ACTIVE } else { shading::VERTEX }).collect(),
                indices: (0..n).collect(),
                ..DrawMesh::default()
            })
        });
        // the triangles of the selected faces, from the solid mesh
        let faces = (!sel.faces.is_empty()).then(|| {
            let indices = cache.tri_face.iter().enumerate().filter(|(_, f)| sel.faces.contains(**f)).flat_map(|(t, _)| cache.solid.indices[t * 3..t * 3 + 3].iter().copied()).collect();
            Arc::new(DrawMesh { positions: cache.solid.positions.clone(), indices, ..DrawMesh::default() })
        });
        let normals = key.2.then(|| {
            let len = cache.bounds.size().length() * 0.04;
            let lines: Vec<[[f32; 3]; 2]> = (0..mesh.face_count() as u32)
                .map(|f| {
                    let c = mesh.face_center(f);
                    [c.to_array(), (c + mesh.face_normal(f) * len).to_array()]
                })
                .collect();
            Arc::new(shading::line_mesh(&lines))
        });
        Some(EditCache { key, edges: Arc::new(edges), dots, faces, normals })
    }

    /// The BVH of an object's mesh, built at the first pick after a change.
    pub fn bvh(&mut self, id: ObjectId) -> Option<Arc<Bvh>> {
        if !self.ensure(id) {
            return None;
        }
        let mesh = self.state.scene.get(id)?.mesh.clone()?;
        let c = self.caches.get_mut(&id)?;
        Some(c.bvh.get_or_insert_with(|| Arc::new(Bvh::from_mesh(&mesh))).clone())
    }

    /// Forget draw data of objects and textures that are gone.
    pub fn trim_caches(&mut self) {
        let scene = &self.state.scene;
        self.caches.retain(|id, _| scene.contains(*id));
        self.mesh_rev.retain(|id, _| scene.contains(*id));
        self.textures.retain(|(ptr, _), _| scene.textures.iter().any(|t| Arc::as_ptr(t) as usize == *ptr));
        self.materials3d.retain(|&m, _| m == usize::MAX || m < scene.materials.len());
    }

    /// A texture of the scene as the renderers take it, made once per
    /// image and sampler. `None` while the image has no pixels.
    fn texture3d(&mut self, image: usize, sampler: Sampler) -> Option<Arc<Texture3d>> {
        let texture = self.state.scene.textures.get(image)?;
        if texture.pixels.is_empty() || texture.pixels.len() != (texture.width * texture.height) as usize {
            return None;
        }
        let key = (Arc::as_ptr(texture) as usize, sampler);
        let made = self.textures.entry(key).or_insert_with(|| Arc::new(texture3d(texture, sampler)));
        Some(made.clone())
    }

    /// How an object looks in the Material mode.
    pub fn look(&mut self, id: ObjectId) -> Look {
        let scene = &self.state.scene;
        let index = scene.get(id).and_then(|o| o.material).filter(|&m| m < scene.materials.len());
        let m = scene.material(index).clone();
        let texture = m.base_map.and_then(|t| self.texture3d(t.image, t.sampler));
        Look {
            color: shading::srgb_color(m.base_color),
            specular: ((1.0 - m.roughness) * (0.35 + 0.65 * m.metallic)).clamp(0.0, 1.0),
            texture,
            material: self.material3d(index.unwrap_or(usize::MAX), &m),
            blend: m.alpha == AlphaMode::Blend,
            double_sided: m.double_sided,
        }
    }

    /// A material as the renderers take it, made again only when the
    /// material or one of its images changed.
    fn material3d(&mut self, key: usize, m: &Material) -> Arc<Material3d> {
        let textures = &self.state.scene.textures;
        let ptrs = mesh::MapSlot::ALL.map(|slot| m.map(slot).and_then(|t| textures.get(t.image)).map_or(0, |t| Arc::as_ptr(t) as usize));
        if let Some((made_from, p, made)) = self.materials3d.get(&key)
            && made_from == m
            && *p == ptrs
        {
            return made.clone();
        }
        let mut map = |slot: mesh::MapSlot| m.map(slot).and_then(|t| self.texture3d(t.image, t.sampler));
        let made = Arc::new(Material3d {
            base_color: m.base_color,
            base_map: map(mesh::MapSlot::BaseColor),
            metallic: m.metallic,
            roughness: m.roughness,
            metallic_roughness_map: map(mesh::MapSlot::MetallicRoughness),
            normal_map: map(mesh::MapSlot::Normal),
            normal_scale: m.normal_scale,
            occlusion_map: map(mesh::MapSlot::Occlusion),
            occlusion_strength: m.occlusion_strength,
            emissive: m.emissive,
            emissive_map: map(mesh::MapSlot::Emissive),
            alpha: match m.alpha {
                AlphaMode::Opaque => AlphaMode3d::Opaque,
                AlphaMode::Mask(c) => AlphaMode3d::Mask(c),
                AlphaMode::Blend => AlphaMode3d::Blend,
            },
            double_sided: m.double_sided,
        });
        self.materials3d.insert(key, (m.clone(), ptrs, made.clone()));
        made
    }

    /// The scene as an id picture for picking on the GPU, and what its
    /// numbers stand for: objects in object mode, the faces of the edit
    /// object in face mode. `None`: this mode is picked on the CPU
    /// (vertices and edges are found by their distance on screen).
    pub fn id_scene(&mut self, view: rf_render::soft3d::Mat4, projection: rf_render::soft3d::Mat4) -> Option<(Scene3d, IdMap)> {
        let mut scene = shading::begin_ids(view, projection);
        if let Some(id) = self.edit_object() {
            if self.state.elem != SelectMode::Face || !self.ensure(id) {
                return None;
            }
            let world = self.state.scene.world_matrix(id);
            let source = self.state.scene.get(id)?.mesh.clone()?;
            let cache = self.caches.get_mut(&id)?;
            let mesh = cache.face_ids.get_or_insert_with(|| {
                // flat triangles, also for a smooth object: every vertex
                // belongs to one face, so a face is one flat color
                let tris = source.triangulate(Normals::Flat);
                let mut colors = vec![0; tris.positions.len()];
                for (t, face) in tris.tri_face.iter().enumerate() {
                    for &v in &tris.indices[t * 3..t * 3 + 3] {
                        colors[v as usize] = shading::id_color(*face);
                    }
                }
                Arc::new(DrawMesh { positions: tris.positions, colors, indices: tris.indices, ..DrawMesh::default() })
            });
            shading::id_mesh(&mut scene, mesh, world.0, 0xFFFF_FFFF);
            return Some((scene, IdMap::Faces));
        }
        let mut ids = Vec::new();
        for (id, world) in self.pickable() {
            if self.ensure(id) {
                self.ensure_pose(id);
                if let Some(solid) = self.drawn_solid(id) {
                    shading::id_mesh(&mut scene, solid, world.0, shading::id_color(ids.len() as u32));
                }
                ids.push(id);
            }
        }
        Some((scene, IdMap::Objects(ids)))
    }

    /// The box around the selection in world space (around everything
    /// when nothing is selected): what "focus" shows.
    pub fn focus_bounds(&mut self) -> Aabb {
        if let Some((id, mesh)) = self.edit_mesh() {
            let verts = self.state.sel.touched_verts(mesh, self.state.elem);
            if !verts.is_empty() {
                let world = self.state.scene.world_matrix(id);
                let mut b = Aabb::EMPTY;
                verts.iter().for_each(|v| b.grow(world.transform_point(mesh.position(v))));
                return b;
            }
        }
        let selected = self.state.scene.selected().to_vec();
        let scene = &self.state.scene;
        let ids: Vec<ObjectId> = if selected.is_empty() { scene.iter().map(|(id, _)| id).filter(|&id| scene.is_visible(id)).collect() } else { selected };
        self.world_bounds(&ids)
    }

    /// The box around all visible objects in world space (rest pose):
    /// what "frame all" shows. Empty when there is nothing to see.
    pub fn frame_all_bounds(&mut self) -> Aabb {
        let scene = &self.state.scene;
        let ids: Vec<ObjectId> = scene.iter().map(|(id, _)| id).filter(|&id| scene.is_visible(id)).collect();
        self.world_bounds(&ids)
    }

    /// The box around `ids` in world space (an object without a mesh counts as its origin).
    fn world_bounds(&mut self, ids: &[ObjectId]) -> Aabb {
        let mut b = Aabb::EMPTY;
        for &id in ids {
            let world = self.state.scene.world_matrix(id);
            match self.object_bounds(id) {
                Some(bounds) => b = b.union(&bounds.transformed(&world)),
                None => b.grow(world.transform_point(Vec3::ZERO)),
            }
        }
        b
    }

    /// The box around the mesh of `id` in its own space. `None`: it has no mesh.
    pub fn object_bounds(&mut self, id: ObjectId) -> Option<Aabb> {
        self.ensure(id).then(|| self.caches[&id].bounds)
    }

    // ---- picking and selecting ---------------------------------------------------

    /// The visible, selectable mesh objects with their world matrices.
    fn pickable(&self) -> Vec<(ObjectId, Mat4)> {
        let scene = &self.state.scene;
        scene.world_matrices().into_iter().filter(|(id, _)| scene.is_pickable(*id) && scene.get(*id).is_some_and(|o| o.mesh.is_some())).collect()
    }

    // region: pick-object
    /// The object under the pointer (a ray against the BVH of every object).
    pub fn pick_object(&mut self, view: &View, x: f32, y: f32) -> Option<(ObjectId, Vec3)> {
        let ray = view.ray(x, y);
        let targets: Vec<(ObjectId, Mat4, Arc<Bvh>)> = self.pickable().into_iter().filter_map(|(id, m)| Some((id, m, self.bvh(id)?))).collect();
        let list: Vec<(Mat4, &Bvh)> = targets.iter().map(|(_, m, b)| (*m, &**b)).collect();
        pick::pick_object(&list, &ray).map(|(i, hit)| (targets[i].0, hit.point))
    }
    // endregion

    /// The vertex, edge or face of the edit object under the pointer.
    /// `xray`: also what is hidden behind the mesh.
    pub fn pick_elem(&mut self, view: &View, x: f32, y: f32, xray: bool) -> Option<(SelectMode, u32)> {
        let id = self.edit_object()?;
        let bvh = self.bvh(id)?;
        let (mode, scene) = (self.state.elem, &self.state.scene);
        let target = PickTarget { mesh: scene.get(id)?.mesh.as_deref()?, bvh: &bvh, model: scene.world_matrix(id) };
        let hit = match mode {
            SelectMode::Vert => pick::pick_vertex(&target, view, x, y, 12.0, xray),
            SelectMode::Edge => pick::pick_edge(&target, view, x, y, 10.0, xray),
            SelectMode::Face => pick::pick_face(&target, view, x, y),
        };
        hit.map(|p| (mode, p.index))
    }

    /// What is under the pointer in the current mode.
    pub fn pick(&mut self, view: &View, x: f32, y: f32, xray: bool) -> Hover {
        if self.state.mode == Mode::Edit {
            self.pick_elem(view, x, y, xray).map_or(Hover::None, |(m, i)| Hover::Elem(m, i))
        } else {
            self.pick_object(view, x, y).map_or(Hover::None, |(id, _)| Hover::Object(id))
        }
    }

    /// Remember what is under the pointer. True when it changed.
    pub fn set_hover(&mut self, hover: Hover) -> bool {
        if self.hover == hover {
            return false;
        }
        // an object's hover outline is part of the 3D picture
        if matches!(self.hover, Hover::Object(_)) || matches!(hover, Hover::Object(_)) {
            self.revision += 1;
        }
        self.hover = hover;
        true
    }

    /// The hovered element as lines in world space, for the view to draw.
    pub fn hover_outline(&self) -> Vec<Vec3> {
        let (Hover::Elem(mode, i), Some((id, mesh))) = (self.hover, self.edit_mesh()) else { return Vec::new() };
        let world = self.state.scene.world_matrix(id);
        let at = |v: u32| world.transform_point(mesh.position(v));
        match mode {
            SelectMode::Vert if (i as usize) < mesh.vertex_count() => vec![at(i)],
            SelectMode::Edge if (i as usize) < mesh.edge_count() => mesh.edge(i).map(at).to_vec(),
            SelectMode::Face if (i as usize) < mesh.face_count() => {
                let f = mesh.face(i);
                f.iter().chain(f.first()).map(|&v| at(v)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A click: select what is under the pointer. `extend` (Shift) adds
    /// to the selection or takes away what was selected.
    pub fn click(&mut self, view: &View, x: f32, y: f32, extend: bool, xray: bool) {
        match self.pick(view, x, y, xray) {
            Hover::Object(id) => {
                let scene = &mut self.state.scene;
                if extend && scene.is_selected(id) && scene.active() == Some(id) {
                    scene.deselect(id);
                } else {
                    scene.select(id, extend);
                }
            }
            Hover::Elem(mode, i) => {
                let Some((_, mesh)) = self.edit_mesh() else { return };
                let mut sel = if extend { self.state.sel.clone() } else { Selection::new() };
                sel.set_mut(mode).toggle(i);
                sel.flush(mesh, mode);
                self.state.sel = sel;
            }
            Hover::None if !extend => self.select_all(false),
            Hover::None => {}
        }
        self.touch();
    }

    /// Select what is inside a rectangle or a lasso on screen. `inside`
    /// says whether a screen point is in the shape; `elems` selects the
    /// elements of the edit mesh.
    fn select_region(&mut self, view: &View, extend: bool, inside: impl Fn(f32, f32) -> bool, elems: impl FnOnce(&PickTarget, SelectMode) -> Vec<u32>) {
        if let Some(id) = self.edit_object() {
            let Some(bvh) = self.bvh(id) else { return };
            let (mode, scene) = (self.state.elem, &self.state.scene);
            let Some(mesh) = scene.get(id).and_then(|o| o.mesh.as_deref()) else { return };
            let found = elems(&PickTarget { mesh, bvh: &bvh, model: scene.world_matrix(id) }, mode);
            let mut sel = if extend { self.state.sel.clone() } else { Selection::new() };
            sel.set_mut(mode).extend(found);
            sel.flush(mesh, mode);
            self.state.sel = sel;
        } else {
            if !extend {
                self.state.scene.clear_selection();
            }
            // an object counts when the middle of its box is inside
            for (id, world) in self.pickable() {
                self.ensure(id);
                let center = world.transform_point(self.caches[&id].bounds.center());
                if view.project(center).is_some_and(|(x, y, _)| inside(x, y)) {
                    self.state.scene.select(id, true);
                }
            }
        }
        self.touch();
    }

    /// Box select: `rect` is x0, y0, x1, y1 on screen.
    pub fn box_select(&mut self, view: &View, rect: [f32; 4], extend: bool, xray: bool) {
        let (x0, x1, y0, y1) = (rect[0].min(rect[2]), rect[0].max(rect[2]), rect[1].min(rect[3]), rect[1].max(rect[3]));
        self.select_region(view, extend, |x, y| x >= x0 && x <= x1 && y >= y0 && y <= y1, |t, mode| pick::box_select(t, view, mode, rect, xray));
    }

    /// Lasso select: `points` is the closed outline on screen.
    pub fn lasso_select(&mut self, view: &View, points: &[[f32; 2]], extend: bool, xray: bool) {
        let poly: Vec<(f32, f32)> = points.iter().map(|p| (p[0], p[1])).collect();
        self.select_region(view, extend, |x, y| crate::gizmo::in_polygon((x, y), &poly), |t, mode| pick::lasso_select(t, view, mode, points, xray));
    }

    /// Select everything (`true`) or nothing.
    pub fn select_all(&mut self, on: bool) {
        if let Some((_, mesh)) = self.edit_mesh() {
            self.state.sel = if on { Selection::select_all(mesh) } else { Selection::new() };
        } else if on {
            let scene = &self.state.scene;
            let ids: Vec<ObjectId> = scene.iter().map(|(id, _)| id).filter(|&id| scene.is_pickable(id)).collect();
            ids.into_iter().for_each(|id| self.state.scene.select(id, true));
        } else {
            self.state.scene.clear_selection();
        }
        self.touch();
    }

    pub fn invert_selection(&mut self) {
        if let Some((_, mesh)) = self.edit_mesh() {
            let mut sel = self.state.sel.clone();
            sel.invert(mesh, self.state.elem);
            self.state.sel = sel;
        } else {
            let scene = &mut self.state.scene;
            let ids: Vec<(ObjectId, bool)> = scene.iter().map(|(id, _)| id).filter(|&id| scene.is_pickable(id)).map(|id| (id, scene.is_selected(id))).collect();
            scene.clear_selection();
            ids.into_iter().filter(|(_, was)| !was).for_each(|(id, _)| scene.select(id, true));
        }
        self.touch();
    }

    /// Select everything connected to the selection, or to `seed` (the
    /// element under the pointer).
    pub fn select_linked(&mut self, seed: Option<(SelectMode, u32)>) {
        let Some((_, mesh)) = self.edit_mesh() else { return };
        let mut sel = self.state.sel.clone();
        if let Some((mode, i)) = seed {
            sel.set_mut(mode).insert(i);
            sel.flush(mesh, mode);
        }
        sel.select_linked(mesh, self.state.elem);
        self.state.sel = sel;
        self.touch();
    }

    /// True when a move, turn or scale has something to work on.
    pub fn has_selection(&self) -> bool {
        match self.edit_mesh() {
            Some(_) => !self.state.sel.is_empty(),
            None => self.state.mode == Mode::Object && !self.state.scene.selected().is_empty(),
        }
    }

    // ---- the gizmo: move, turn, scale ---------------------------------------------

    /// Where the gizmo goes and how it is turned. `view_axes` are the
    /// camera's right, up and back (for the View orientation).
    pub fn gizmo_frame(&self, view_axes: [Vec3; 3]) -> Option<Frame> {
        let scene = &self.state.scene;
        let active = scene.active();
        let origin = |id: ObjectId| scene.world_matrix(id).transform_point(Vec3::ZERO);
        let pivot = if let Some((id, mesh)) = self.edit_mesh() {
            let median = scene.world_matrix(id).transform_point(self.state.sel.median(mesh, self.state.elem)?);
            if self.settings.pivot == Pivot::Cursor { scene.cursor } else { median }
        } else {
            if self.state.mode != Mode::Object || scene.selected().is_empty() {
                return None;
            }
            match (self.settings.pivot, active.filter(|a| scene.is_selected(*a))) {
                (Pivot::Cursor, _) => scene.cursor,
                (Pivot::Active | Pivot::Individual, Some(a)) => origin(a),
                _ => scene.selected().iter().fold(Vec3::ZERO, |sum, &id| sum + origin(id)) / scene.selected().len() as f32,
            }
        };
        let axes = match (self.settings.orientation, active) {
            (Orientation::View, _) => view_axes,
            (Orientation::Local, Some(a)) => {
                let m = scene.world_matrix(a);
                [0, 1, 2].map(|i| m.column(i).normalize())
            }
            _ => Frame::global(pivot).axes,
        };
        Some(Frame { pivot, axes })
    }

    /// Begin a move, turn or scale of the selection. False: nothing is
    /// selected.
    pub fn begin_grab(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        self.begin_edit();
        let scene = &self.state.scene;
        self.grab = Some(match self.edit_mesh() {
            Some((id, mesh)) => {
                let verts = self.state.sel.touched_verts(mesh, self.state.elem).to_vec();
                let world = scene.world_matrix(id);
                let start = tools::read_positions(mesh, &verts);
                Grab { objects: Vec::new(), verts: Some(GrabVerts { object: id, verts, start, world, inverse: world.inverse().unwrap_or(Mat4::IDENTITY) }) }
            }
            None => {
                // a selected child of a selected object moves with its parent
                let selected = scene.selected();
                let top = selected.iter().filter(|&&id| !selected.iter().any(|&p| p != id && scene.is_ancestor(p, id)));
                let objects = top
                    .map(|&id| {
                        let parent = scene.get(id).and_then(|o| o.parent()).map_or(Mat4::IDENTITY, |p| scene.world_matrix(p));
                        (id, scene.world_matrix(id), parent.inverse().unwrap_or(Mat4::IDENTITY))
                    })
                    .collect();
                Grab { objects, verts: None }
            }
        });
        true
    }

    /// Show the running grab moved, turned or scaled by `delta`, counted
    /// from where it began.
    pub fn apply_grab(&mut self, delta: &Delta, frame: &Frame) {
        let Some(grab) = self.grab.take() else { return };
        if let Some(g) = &grab.verts {
            let m = g.inverse * delta.matrix(frame, frame.pivot) * g.world;
            let moved: Vec<Vec3> = g.start.iter().map(|p| m.transform_point(*p)).collect();
            if let Some(mesh) = self.mesh_mut(g.object) {
                tools::write_positions(mesh, &g.verts, &moved);
            }
        }
        let individual = self.settings.pivot == Pivot::Individual;
        for (id, world, parent_inverse) in &grab.objects {
            let pivot = if individual { world.transform_point(Vec3::ZERO) } else { frame.pivot };
            let local = *parent_inverse * delta.matrix(frame, pivot) * *world;
            if let Some(o) = self.state.scene.get_mut(*id) {
                o.transform = local.decompose();
            }
        }
        self.grab = Some(grab);
        self.revision += 1;
    }

    /// The nearest vertex to the pointer that the running grab does not
    /// move, within `radius` pixels: where a vertex snap goes.
    pub fn snap_point(&self, view: &View, x: f32, y: f32, radius: f32) -> Option<Vec3> {
        let scene = &self.state.scene;
        let grab = self.grab.as_ref()?;
        let moving: Option<(ObjectId, BTreeSet<u32>)> = grab.verts.as_ref().map(|g| (g.object, g.verts.iter().copied().collect()));
        let mut best: Option<(f32, Vec3)> = None;
        for (id, world) in scene.world_matrices() {
            let Some(o) = scene.get(id) else { continue };
            let (true, Some(mesh)) = (scene.is_visible(id), o.mesh.as_deref()) else { continue };
            if grab.objects.iter().any(|(g, ..)| *g == id || scene.is_ancestor(*g, id)) {
                continue;
            }
            let skip = moving.as_ref().filter(|(m, _)| *m == id).map(|(_, set)| set);
            for (v, p) in mesh.positions().iter().enumerate() {
                if skip.is_some_and(|s| s.contains(&(v as u32))) {
                    continue;
                }
                let w = world.transform_point(*p);
                if let Some((sx, sy, _)) = view.project(w) {
                    let d = (sx - x).hypot(sy - y);
                    if d <= radius && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, w));
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }

    // ---- edit mode tools -----------------------------------------------------------

    fn apply_tool(mesh: &mut PolyMesh, sel: &Selection, elem: SelectMode, tool: MeshTool) -> tools::ToolResult {
        match tool {
            MeshTool::Extrude if elem == SelectMode::Edge && sel.faces.is_empty() => tools::extrude_edges(mesh, sel),
            MeshTool::Extrude => tools::extrude_faces(mesh, sel),
            MeshTool::Inset(amount) => tools::inset_faces(mesh, sel, amount),
            MeshTool::Bevel(amount) => tools::bevel_edges(mesh, sel, amount),
            MeshTool::LoopCut(edge, cuts) => tools::loop_cut(mesh, edge, cuts),
            MeshTool::Subdivide => tools::subdivide_faces(mesh, sel, 1),
            MeshTool::MergeCenter => tools::merge_verts(mesh, sel, MergeAt::Center),
            MeshTool::MergeByDistance => tools::merge_by_distance(mesh, sel, 1e-4),
            MeshTool::Delete => match elem {
                SelectMode::Vert => tools::delete_verts(mesh, sel),
                SelectMode::Edge => tools::delete_edges(mesh, sel),
                SelectMode::Face => tools::delete_faces(mesh, sel),
            },
            MeshTool::Dissolve => tools::dissolve_edges(mesh, sel),
            MeshTool::Flip => tools::flip_normals(mesh, sel),
            MeshTool::Recalc => tools::recalc_normals(mesh, sel),
            MeshTool::Duplicate => tools::duplicate(mesh, sel),
        }
    }

    /// Run a tool on the selection of the edit mesh, inside the running
    /// edit. The result stays selected.
    fn run_tool(&mut self, tool: MeshTool) -> Result<(), &'static str> {
        let id = self.edit_object().ok_or("no mesh in edit mode")?;
        let (sel, elem) = (self.state.sel.clone(), self.state.elem);
        let mesh = self.mesh_mut(id).ok_or("no mesh")?;
        let result = Doc::apply_tool(mesh, &sel, elem, tool)?;
        self.state.sel = result;
        self.hover = Hover::None;
        self.touch();
        Ok(())
    }

    /// Run a tool as one undo step.
    pub fn tool(&mut self, tool: MeshTool) -> Result<(), &'static str> {
        self.begin_edit();
        let r = self.run_tool(tool);
        match r {
            Ok(()) => self.commit(tool.label()),
            Err(_) => self.cancel(),
        }
        r
    }

    /// Run a tool and leave the edit open, so a grab can follow in the
    /// same undo step (extrude then move, duplicate then move).
    pub fn tool_then_grab(&mut self, tool: MeshTool) -> Result<(), &'static str> {
        self.begin_edit();
        let r = self.run_tool(tool);
        if r.is_err() {
            self.cancel();
        }
        r
    }

    /// Begin a tool whose amount the pointer sets (inset, bevel).
    pub fn begin_amount(&mut self, tool: MeshTool) -> bool {
        let Some(id) = self.edit_object() else { return false };
        let Some(mesh) = self.state.scene.get(id).and_then(|o| o.mesh.clone()) else { return false };
        if self.state.sel.is_empty() {
            return false;
        }
        self.begin_edit();
        self.amount = Some(Amount { tool, object: id, mesh, sel: self.state.sel.clone() });
        true
    }

    /// Show the running amount tool with `amount`. An amount the tool
    /// cannot do leaves the mesh as it was at the start.
    pub fn set_amount(&mut self, amount: f32) {
        let Some(a) = self.amount.take() else { return };
        let tool = match a.tool {
            MeshTool::Inset(_) => MeshTool::Inset(amount),
            MeshTool::Bevel(_) => MeshTool::Bevel(amount),
            other => other,
        };
        let mut mesh = (*a.mesh).clone();
        let (new_mesh, sel) = match Doc::apply_tool(&mut mesh, &a.sel, self.state.elem, tool) {
            Ok(sel) => (Arc::new(mesh), sel),
            Err(_) => (a.mesh.clone(), a.sel.clone()),
        };
        if let Some(o) = self.state.scene.get_mut(a.object) {
            o.mesh = Some(new_mesh);
        }
        self.state.sel = sel;
        self.amount = Some(a);
        self.touch();
    }

    /// The label of the running amount tool.
    pub fn amount_label(&self) -> Option<&'static str> {
        self.amount.as_ref().map(|a| a.tool.label())
    }

    /// The average normal of the selected faces in world space, and the
    /// median of the selection: the direction an extrusion moves along.
    pub fn selection_normal(&self) -> Option<Vec3> {
        let (id, mesh) = self.edit_mesh()?;
        let n = self.state.sel.faces.iter().fold(Vec3::ZERO, |sum, f| sum + mesh.face_area_normal(f));
        let world = self.state.scene.world_matrix(id).transform_vector(n);
        (world.length() > 1e-9).then(|| world.normalize())
    }

    // ---- the status bar ------------------------------------------------------------

    /// What the status bar says about the selection: `name=...; verts=...`.
    pub fn status_args(&self) -> String {
        let scene = &self.state.scene;
        let name = scene.active().and_then(|id| scene.get(id)).map_or("—", |o| o.name.as_str()).replace([';', '='], " ");
        let stats = scene.active().and_then(|id| scene.get(id)).and_then(|o| o.mesh.as_deref()).map(|m| m.stats());
        let (verts, faces) = stats.map_or((0, 0), |s| (s.verts, s.faces));
        format!("name={name}; verts={verts}; faces={faces}; objects={}", scene.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gizmo::{Delta, Frame};
    use crate::nav::ViewCamera;

    fn view() -> View {
        let cam = ViewCamera::perspective();
        let (v, p) = cam.matrices(800.0 / 600.0);
        View::new(p * v, 800.0, 600.0)
    }

    fn screen(v: &View, p: Vec3) -> (f32, f32) {
        let (x, y, _) = v.project(p).unwrap();
        (x, y)
    }

    #[test]
    fn a_click_picks_objects_and_shift_adds() {
        let mut d = Doc::new();
        d.state.scene.cursor = Vec3::new(3.0, 1.0, -3.0);
        let sphere = d.add(Primitive::Sphere);
        let cube = d.state.scene.roots()[0];
        let v = view();
        let (x, y) = screen(&v, Vec3::new(0.0, 1.0, 0.0));
        d.click(&v, x, y, false, false);
        assert_eq!(d.scene().selected(), [cube]);
        let (sx, sy) = screen(&v, Vec3::new(3.0, 1.0, -3.0));
        d.click(&v, sx, sy, true, false);
        assert_eq!(d.scene().selected().len(), 2);
        assert_eq!(d.scene().active(), Some(sphere));
        // Shift on the active one takes it away; a click on nothing clears
        d.click(&v, sx, sy, true, false);
        assert_eq!(d.scene().selected(), [cube]);
        d.click(&v, 5.0, 5.0, false, false);
        assert!(d.scene().selected().is_empty());
        // a box around everything
        d.box_select(&v, [0.0, 0.0, 800.0, 600.0], false, false);
        assert_eq!(d.scene().selected().len(), 2);
    }

    #[test]
    fn edit_mode_picks_vertices_edges_and_faces() {
        let mut d = Doc::new();
        assert!(d.set_mode(Mode::Edit));
        let v = view();
        // the top face of the cube, from above and in front: its middle
        let (x, y) = screen(&v, Vec3::new(0.0, 2.0, 0.0));
        d.set_elem(SelectMode::Face);
        d.click(&v, x, y, false, false);
        assert_eq!(d.state.sel.faces.count(), 1);
        let (_, mesh) = d.edit_mesh().unwrap();
        let f = d.state.sel.faces.first().unwrap();
        assert!((mesh.face_normal(f) - Vec3::Y).length() < 1e-5, "the top face");
        assert_eq!(d.state.sel.verts.count(), 4, "its corners follow");
        // a corner of the top, as a vertex
        d.set_elem(SelectMode::Vert);
        let corner = Vec3::new(1.0, 2.0, 1.0);
        let (x, y) = screen(&v, corner);
        d.click(&v, x + 2.0, y - 1.0, false, false);
        assert_eq!(d.state.sel.verts.count(), 1);
        let (_, mesh) = d.edit_mesh().unwrap();
        let picked = mesh.position(d.state.sel.verts.first().unwrap());
        assert!((picked - Vec3::new(1.0, 1.0, 1.0)).length() < 1e-5, "{picked:?} (object space)");
        // the hidden corner at the back is only found with x-ray
        let hidden = Vec3::new(-1.0, 0.0, -1.0);
        let (hx, hy) = screen(&v, hidden);
        assert_eq!(d.pick_elem(&v, hx, hy, false).map(|(_, i)| d.edit_mesh().unwrap().1.position(i)).filter(|p| (*p - Vec3::new(-1.0, -1.0, -1.0)).length() < 1e-5), None);
        assert!(d.pick_elem(&v, hx, hy, true).is_some());
        // an edge: the middle of a top edge
        d.set_elem(SelectMode::Edge);
        let (x, y) = screen(&v, Vec3::new(1.0, 2.0, 0.0));
        d.click(&v, x, y, false, false);
        assert_eq!(d.state.sel.edges.count(), 1);
        // all, none, invert, linked
        d.select_all(true);
        assert_eq!(d.state.sel.edges.count(), 12);
        d.invert_selection();
        assert!(d.state.sel.is_empty());
        d.select_linked(Some((SelectMode::Edge, 0)));
        assert_eq!(d.state.sel.edges.count(), 12);
    }

    #[test]
    fn a_grab_moves_objects_and_is_one_undo_step() {
        let mut d = Doc::new();
        let cube = d.state.scene.roots()[0];
        let frame = d.gizmo_frame([Vec3::X, Vec3::Y, Vec3::Z]).unwrap();
        assert_eq!(frame.pivot, Vec3::new(0.0, 1.0, 0.0));
        assert!(d.begin_grab());
        d.apply_grab(&Delta::Move(Vec3::new(1.0, 0.0, 0.0)), &frame);
        d.apply_grab(&Delta::Move(Vec3::new(2.5, 0.0, 0.0)), &frame);
        d.commit("undo.move");
        assert_eq!(d.scene().get(cube).unwrap().transform.translation, Vec3::new(2.5, 1.0, 0.0));
        assert_eq!(d.outbox.len(), 1, "the drag is one step");
        let step = d.outbox.pop().unwrap();
        d.restore(&step.before);
        assert_eq!(d.scene().get(cube).unwrap().transform.translation, Vec3::new(0.0, 1.0, 0.0));
        d.restore(&step.after);
        assert_eq!(d.scene().get(cube).unwrap().transform.translation, Vec3::new(2.5, 1.0, 0.0));
        // a cancelled grab leaves nothing
        assert!(d.begin_grab());
        d.apply_grab(&Delta::Rotate { axis: Vec3::Y, angle: 1.0 }, &Frame::global(Vec3::ZERO));
        d.cancel();
        assert_eq!(d.scene().get(cube).unwrap().transform.translation, Vec3::new(2.5, 1.0, 0.0));
        assert!(d.outbox.is_empty());
    }

    #[test]
    fn a_child_follows_its_parent_and_keeps_its_local_transform() {
        let mut d = Doc::new();
        let parent = d.state.scene.roots()[0];
        let mut child = Object::with_mesh("Child", mesh::primitives::cube(1.0));
        child.transform.translation = Vec3::new(3.0, 0.0, 0.0);
        let child = d.state.scene.add(child, Some(parent));
        d.state.scene.select(child, true);
        d.state.scene.select(parent, true);
        let frame = Frame::global(Vec3::new(0.0, 1.0, 0.0));
        d.begin_grab();
        d.apply_grab(&Delta::Rotate { axis: Vec3::Y, angle: std::f32::consts::FRAC_PI_2 }, &frame);
        d.commit("undo.rotate");
        assert_eq!(d.scene().get(child).unwrap().transform.translation, Vec3::new(3.0, 0.0, 0.0), "moved by its parent only");
        let world = d.scene().world_matrix(child).transform_point(Vec3::ZERO);
        assert!((world - Vec3::new(0.0, 1.0, -3.0)).length() < 1e-4, "{world:?}");
    }

    #[test]
    fn a_grab_in_edit_mode_moves_the_selected_vertices() {
        let mut d = Doc::new();
        d.set_mode(Mode::Edit);
        d.set_elem(SelectMode::Face);
        let top = (0..6).find(|&f| (d.edit_mesh().unwrap().1.face_normal(f) - Vec3::Y).length() < 1e-5).unwrap();
        d.state.sel = Selection::from_faces(d.edit_mesh().unwrap().1, [top]);
        d.touch();
        let frame = d.gizmo_frame([Vec3::X, Vec3::Y, Vec3::Z]).unwrap();
        assert!((frame.pivot - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-5, "the middle of the top face, in the world");
        d.begin_grab();
        d.apply_grab(&Delta::Move(Vec3::Y * 0.5), &frame);
        d.commit("undo.move");
        let bounds = d.edit_mesh().unwrap().1.bounds();
        assert_eq!((bounds.min.y, bounds.max.y), (-1.0, 1.5));
        // scale the face around its middle
        let frame = d.gizmo_frame([Vec3::X, Vec3::Y, Vec3::Z]).unwrap();
        d.begin_grab();
        d.apply_grab(&Delta::Scale(Vec3::new(0.5, 1.0, 0.5)), &frame);
        d.commit("undo.scale");
        let (_, mesh) = d.edit_mesh().unwrap();
        for &v in mesh.face(top) {
            let p = mesh.position(v);
            assert!((p.x.abs() - 0.5).abs() < 1e-5 && (p.z.abs() - 0.5).abs() < 1e-5 && (p.y - 1.5).abs() < 1e-5, "{p:?}");
        }
        assert_eq!(d.outbox.len(), 2);
    }

    #[test]
    fn tools_are_one_step_each_and_undo() {
        let mut d = Doc::new();
        d.set_mode(Mode::Edit);
        d.set_elem(SelectMode::Face);
        d.state.sel = Selection::from_faces(d.edit_mesh().unwrap().1, [0]);
        let counts = |d: &Doc| {
            let s = d.edit_mesh().unwrap().1.stats();
            (s.verts, s.edges, s.faces)
        };
        assert_eq!(counts(&d), (8, 12, 6));
        d.tool(MeshTool::Extrude).unwrap();
        assert_eq!(counts(&d), (12, 20, 10));
        d.tool(MeshTool::Inset(0.2)).unwrap();
        assert_eq!(counts(&d), (16, 28, 14));
        d.tool(MeshTool::Subdivide).unwrap();
        d.select_all(true);
        d.tool(MeshTool::Flip).unwrap();
        d.tool(MeshTool::Recalc).unwrap();
        assert!(d.edit_mesh().unwrap().1.signed_volume() > 0.0, "normals point out again");
        assert_eq!(d.outbox.len(), 5);
        // a tool that cannot run leaves no step
        d.select_all(false);
        assert!(d.tool(MeshTool::Bevel(0.1)).is_err() || d.outbox.len() == 5);
        // undo everything
        while let Some(step) = d.outbox.pop() {
            d.restore(&step.before);
        }
        assert_eq!(counts(&d), (8, 12, 6));
        assert!(d.edit_mesh().unwrap().1.validate().unwrap().is_closed_manifold());
    }

    #[test]
    fn an_amount_tool_restarts_from_the_first_mesh() {
        let mut d = Doc::new();
        d.set_mode(Mode::Edit);
        d.set_elem(SelectMode::Face);
        d.state.sel = Selection::from_faces(d.edit_mesh().unwrap().1, [0]);
        assert!(d.begin_amount(MeshTool::Inset(0.0)));
        for amount in [0.1, 0.3, 0.2] {
            d.set_amount(amount);
            assert_eq!(d.edit_mesh().unwrap().1.face_count(), 10, "one inset, not three");
        }
        d.commit("undo.inset");
        assert_eq!(d.outbox.len(), 1);
    }

    #[test]
    fn draw_data_is_made_once_per_mesh_change() {
        let mut d = Doc::new();
        let cube = d.state.scene.roots()[0];
        let solid = d.with_parts(cube, |p| p.solid.clone()).unwrap();
        assert_eq!(solid.indices.len(), 36);
        // a move of the object makes nothing new
        d.begin_grab();
        d.apply_grab(&Delta::Move(Vec3::X), &Frame::global(Vec3::ZERO));
        d.commit("undo.move");
        assert!(Arc::ptr_eq(&solid, &d.with_parts(cube, |p| p.solid.clone()).unwrap()));
        // a mesh edit does
        d.set_mode(Mode::Edit);
        d.select_all(true);
        d.tool(MeshTool::Subdivide).unwrap();
        let after = d.with_parts(cube, |p| p.solid.clone()).unwrap();
        assert_eq!(after.indices.len(), 36 * 4);
        // the overlays: 48 edges with their own vertices, a dot per vertex
        let (edges, dots) = d.with_edit_parts(|e| (e.edges.positions.len(), e.dots.map(|m| m.positions.len()))).unwrap();
        assert_eq!((edges, dots), (48 * 2, Some(26)));
    }
}
