//! `<viewport-3d>`: a 3D view of the document as a native widget.
//!
//! This is app code on the public widget API (`renderfi::native`), the way
//! any app adds a widget of its own:
//!
//! - **The picture** is an image the widget paints with
//!   `Painter::image`. The app fills it once per change: a render target
//!   that the GPU draws the view's `Scene3d` into, or CPU pixels (see
//!   `Views` in views.rs). The widget only says *what* to draw
//!   ([`Viewport::take_scene`]).
//! - **Overlays** (the gizmo, the rubber band, the axis widget, the pie
//!   menu, the hover highlight) are 2D drawing over the image with the
//!   painter. They keep their size on screen and cost one repaint of this
//!   widget, never a layout.
//! - **Input** comes as widget events in local coordinates. A used press
//!   captures the pointer, so drags go on outside the view.
//! - **Keys** come from the app (`Viewport::key`): the view under the
//!   pointer gets them, as in other 3D programs, not the focused widget.
//!
//! The document is shared with the app behind a mutex (doc.rs).

use crate::doc::{Doc, Hover, IdMap, MeshTool, Mode, Shared, SnapTo, Tool};
use crate::gizmo::{self, AXIS_COLORS, Delta, Drag, Frame, Gizmo, Handle, Kind};
use crate::nav::{AxisView, NavAction, ViewCamera};
use crate::shading::{self, Floor, GridPlane, Mark, Shading, Surface, ViewLook};
use mesh::pick::View;
use mesh::{SelectMode, Vec3};
use mesh::ObjectId;
use renderfi::native::{Event, Handled, InspectBuilder, NativeWidget, Painter, RegionPath, Rect, WidgetCx, prop};
use renderfi::{Key, Kind as PropKind, Modifiers, PathVerb, PointerButton, Ui, Value};
use rf_render::camera::Camera;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::Mesh as DrawMesh;
use std::sync::Arc;

/// What the pointer is doing in the view.
enum Action {
    None,
    /// The camera is dragged; the last pointer position.
    Nav(NavAction, (f32, f32)),
    /// A press that is a click until the pointer moves.
    Press { x: f32, y: f32, extend: bool, lasso: bool },
    /// A rubber band from the press position.
    Box { x: f32, y: f32, extend: bool },
    Lasso { points: Vec<[f32; 2]>, extend: bool },
    /// A move, turn or scale. `held`: a handle is dragged (the release
    /// ends it); else a keyboard tool (a click ends it).
    Drag { drag: Drag, label: &'static str, held: bool },
    /// A tool whose amount is the pointer's distance from `x`.
    Amount { x: f32, typed: String },
}

/// What the last picture was drawn for.
#[derive(Clone, PartialEq)]
struct Drawn {
    revision: u64,
    cam: ViewCamera,
    size: (u32, u32),
    shading: Shading,
    options: (bool, bool, bool),
}

pub struct Viewport {
    doc: Shared,
    /// The image the picture is in (the node's id + "-3d").
    name: String,
    pub cam: ViewCamera,
    pub shading: Shading,
    floor: Arc<Floor>,
    dot: Arc<DrawMesh>,
    drawn: Option<Drawn>,
    /// The document revision the overlays were painted for.
    painted: u64,
    pointer: (f32, f32),
    action: Action,
    /// The gizmo handle under the pointer.
    hot: Option<Handle>,
    /// The shading pie menu and where it opened.
    pie: Option<(f32, f32)>,
    /// Fly mode: the keys held (W A S D Q E) and the time of the last step.
    fly: Option<(u8, f64)>,
    /// Picking on the GPU (see `take_id_request`).
    ids: IdPicking,
}

/// The state of picking with an id picture on the GPU.
#[derive(Default)]
struct IdPicking {
    /// The renderer can read pixels back (false: pick on the CPU).
    on: bool,
    /// The pointer position a pick is wanted for.
    want: Option<(f32, f32)>,
    /// What the id picture was drawn for, and what its numbers mean.
    drawn: Option<(u64, ViewCamera, (u32, u32), IdMap)>,
    /// The read that is on its way.
    ticket: Option<u64>,
}

/// What a view asks the GPU for to pick under the pointer.
pub struct IdRequest {
    /// The name of the id picture's render target.
    pub target: String,
    /// Its size in device pixels.
    pub size: (u32, u32),
    /// The scene to draw into it: `None` when the picture is up to date.
    pub scene: Option<Scene3d>,
    /// The pixel to read: x, y, width, height.
    pub rect: [u32; 4],
}

const PIE: [(Shading, f32, f32); 4] = [(Shading::Wire, -1.0, 0.0), (Shading::Solid, 1.0, 0.0), (Shading::Material, 0.0, -1.0), (Shading::Xray, 0.0, 1.0)];
const PIE_RADIUS: f32 = 64.0;
/// The axis widget: its distance from the top right corner and its radius.
const AXES_INSET: f32 = 46.0;
const AXES_RADIUS: f32 = 28.0;

// region: viewport-register
/// Register the `<viewport-3d view="top|front|right|persp" shading="solid">`
/// type. Every view shows `doc`.
pub fn register(ui: &mut Ui, doc: Shared) {
    let props = vec![prop("view", PropKind::String, "persp"), prop("shading", PropKind::String, "solid")];
    let floor = Arc::new(Floor::new(10.0, 1.0));
    let dot = Arc::new(shading::dot_mesh());
    // two fingers on a touch screen zoom (`view.pinch` in main.rs)
    let defaults = [("role", renderfi::Value::from("region")), ("on-pinch", renderfi::Value::from("view.pinch"))];
    ui.register_native("viewport-3d", "box", props, &defaults, move |cx| {
        // a name for screen readers, unless the markup gives one
        if cx.prop_string("label").is_empty() {
            cx.set("label", format!("3D view: {}", cx.prop_string("view")));
        }
        let cam = match AxisView::from_name(&cx.prop_string("view")) {
            Some(axis) => ViewCamera::axis(axis),
            None => ViewCamera::perspective(),
        };
        Box::new(Viewport {
            doc: doc.clone(),
            name: format!("{}-3d", cx.prop_string("id")),
            cam,
            shading: Shading::from_name(&cx.prop_string("shading")).unwrap_or_default(),
            floor: floor.clone(),
            dot: dot.clone(),
            drawn: None,
            painted: 0,
            pointer: (0.0, 0.0),
            action: Action::None,
            hot: None,
            pie: None,
            fly: None,
            ids: IdPicking::default(),
        })
    })
    .expect("viewport-3d");
}
// endregion

fn poly(points: &[(f32, f32)], close: bool) -> Vec<PathVerb> {
    let mut verbs: Vec<PathVerb> = points.iter().enumerate().map(|(i, &(x, y))| if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) }).collect();
    if close {
        verbs.push(PathVerb::Close);
    }
    verbs
}

impl Viewport {
    fn camera(&self, cx: &WidgetCx) -> Camera {
        let s = cx.size();
        self.cam.camera(s.width, s.height)
    }

    fn pick_view(&self, cx: &WidgetCx) -> View {
        let s = cx.size();
        let (v, p) = self.cam.matrices(s.width.max(1.0) / s.height.max(1.0));
        View::new(p * v, s.width, s.height)
    }

    fn xray(&self) -> bool {
        matches!(self.shading, Shading::Xray | Shading::Wire)
    }

    /// The plane of the grid: the ground, or the plane an axis view faces.
    fn grid_plane(&self) -> GridPlane {
        let side = |a: f32| (a.sin().abs() > 0.999, a.cos().abs() > 0.999);
        match (self.cam.ortho && self.cam.pitch.abs() < 1e-3, side(self.cam.yaw)) {
            (true, (_, true)) => GridPlane::Xy,
            (true, (true, _)) => GridPlane::Zy,
            _ => GridPlane::Xz,
        }
    }

    // ---- the picture ----------------------------------------------------------

    /// The name of the view's image (a render target with a GPU).
    pub fn name(&self) -> &str {
        &self.name
    }

    // region: take-scene
    /// The scene to draw when the picture is out of date: the image name,
    /// its size in device pixels, and the scene. `None`: nothing changed.
    /// Also asks for a repaint of the overlays when the document changed.
    pub fn take_scene(&mut self, cx: &mut WidgetCx, scale: f32) -> Option<(String, u32, u32, Scene3d)> {
        // the size the frame shows the view at: the target is drawn 1:1
        let size = cx.pixel_size(scale);
        let doc = self.doc.clone();
        let mut doc = doc.lock().unwrap_or_else(|e| e.into_inner());
        if doc.revision != self.painted {
            self.painted = doc.revision;
            cx.request_repaint();
        }
        let set = doc.settings;
        let key = Drawn { revision: doc.revision, cam: self.cam, size, shading: self.shading, options: (set.hidden_line, set.matcap, set.show_normals) };
        if self.drawn.as_ref() == Some(&key) {
            return None;
        }
        self.drawn = Some(key);
        // the widget's drawing shows the image: paint it again with the new one
        cx.request_repaint();
        Some((self.name.clone(), size.0, size.1, self.scene(&mut doc, size, scale)))
    }
    // endregion

    /// The view as a `Scene3d`: the floor, every visible object in the
    /// view's shading mode, and the overlays of edit mode.
    pub fn scene(&self, doc: &mut Doc, size: (u32, u32), scale: f32) -> Scene3d {
        let look = ViewLook { shading: self.shading, hidden_line: doc.settings.hidden_line, matcap: doc.settings.matcap, scale };
        let (view, projection) = self.cam.matrices(size.0 as f32 / size.1 as f32);
        let mut scene = shading::begin(view.0, projection.0, &look);
        self.floor.draw(&mut scene, self.grid_plane(), &look);
        let edit = doc.edit_object();
        // see-through objects are drawn after the others
        let mut later = Vec::new();
        for (id, world) in doc.scene().world_matrices() {
            let s = doc.scene();
            if !s.is_visible(id) {
                continue;
            }
            let mark = match () {
                _ if edit.is_some() => Mark::None,
                _ if s.active() == Some(id) && s.is_selected(id) => Mark::Active,
                _ if s.is_selected(id) => Mark::Selected,
                _ if doc.hover == Hover::Object(id) => Mark::Hover,
                _ => Mark::None,
            };
            let surface = if self.shading == Shading::Material { Some(doc.look(id)) } else { None };
            if surface.as_ref().is_some_and(|l| l.blend) {
                later.push((id, world, mark, surface));
                continue;
            }
            self.draw_object(&mut scene, doc, id, world, mark, surface.as_ref(), &look);
        }
        for (id, world, mark, surface) in later {
            self.draw_object(&mut scene, doc, id, world, mark, surface.as_ref(), &look);
        }
        if let Some(id) = edit {
            let world = doc.scene().world_matrix(id);
            doc.with_edit_parts(|parts| shading::edit_overlays(&mut scene, parts, world.0, &look));
        }
        scene
    }

    /// Add one object (and its origin dot when selected) to the view.
    #[allow(clippy::too_many_arguments)]
    fn draw_object(&self, scene: &mut Scene3d, doc: &mut Doc, id: ObjectId, world: mesh::Mat4, mark: Mark, surface: Option<&crate::doc::Look>, look: &ViewLook) {
        let surface = match surface {
            Some(l) => Surface { color: l.color, specular: l.specular, texture: l.texture.as_ref(), material: Some(&l.material), blend: l.blend, double_sided: l.double_sided },
            None => Surface::plain(shading::SOLID, 0.0),
        };
        doc.with_parts(id, |parts| shading::object(scene, parts, world.0, look, mark, surface));
        if matches!(mark, Mark::Active | Mark::Selected) {
            shading::origin(scene, &self.dot, world.0, look, mark);
        }
    }

    // ---- picking on the GPU ---------------------------------------------------------
    //
    // Hover asks "what is under the pointer" at every pointer move. With a
    // GPU that can read pixels back, the view draws an id picture (every
    // object or face in its own flat color) only when the scene or the
    // camera changed, and reads one pixel per move: the cost does not grow
    // with the scene. The answer comes a frame later. A click still asks
    // the CPU (a ray against the BVH): it needs the answer at once.

    /// The renderer can (or cannot) read pixels back.
    pub fn set_gpu_picking(&mut self, on: bool) {
        self.ids.on = on;
    }

    /// The read the view wants now: `None` when the pointer did not move
    /// or this mode picks on the CPU.
    pub fn take_id_request(&mut self, cx: &mut WidgetCx, scale: f32) -> Option<IdRequest> {
        let (x, y) = self.ids.want.take()?;
        let s = cx.size();
        let size = (((s.width * scale).round() as u32).max(1), ((s.height * scale).round() as u32).max(1));
        let doc = self.doc.clone();
        let mut doc = doc.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = self.ids.drawn.as_ref().is_some_and(|d| d.0 == doc.revision && d.1 == self.cam && d.2 == size);
        let scene = if fresh {
            None
        } else {
            let (view, projection) = self.cam.matrices(size.0 as f32 / size.1 as f32);
            let Some((scene, map)) = doc.id_scene(view.0, projection.0) else {
                // vertices and edges: the CPU finds them
                drop(doc);
                self.cpu_hover(cx, x, y);
                return None;
            };
            self.ids.drawn = Some((doc.revision, self.cam, size, map));
            Some(scene)
        };
        let pixel = |v: f32, max: u32| ((v * scale) as u32).min(max - 1);
        Some(IdRequest { target: format!("{}-ids", self.name), size, scene, rect: [pixel(x, size.0), pixel(y, size.1), 1, 1] })
    }

    /// The app sent the request: `ticket` names the answer. `None`: the
    /// renderer cannot read pixels, so this view picks on the CPU from now on.
    pub fn id_requested(&mut self, cx: &mut WidgetCx, ticket: Option<u64>) {
        self.ids.ticket = ticket;
        if ticket.is_none() {
            self.ids.on = false;
            self.ids.drawn = None;
            let (x, y) = self.pointer;
            self.cpu_hover(cx, x, y);
        } else {
            // the answer comes with a later frame: ask for one
            cx.request_frame();
        }
    }

    /// The pixel of a read arrived. True when it was this view's.
    pub fn id_result(&mut self, cx: &mut WidgetCx, ticket: u64, pixels: &[u32]) -> bool {
        if self.ids.ticket != Some(ticket) {
            return false;
        }
        self.ids.ticket = None;
        if let (Some(&pixel), Some((.., map)), Action::None) = (pixels.first(), &self.ids.drawn, &self.action) {
            let hover = if self.hot.is_some() { Hover::None } else { map.hover(pixel) };
            if self.lock().set_hover(hover) {
                cx.request_repaint();
            }
        }
        true
    }

    /// Find what is under the pointer on the CPU and remember it.
    fn cpu_hover(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        let (view, xray) = (self.pick_view(cx), self.xray());
        let mut doc = self.lock();
        let hover = if self.hot.is_some() { Hover::None } else { doc.pick(&view, x, y, xray) };
        if doc.set_hover(hover) {
            drop(doc);
            cx.request_repaint();
        }
    }

    // ---- what the app asks for ---------------------------------------------------

    // region: set-shading
    pub fn set_shading(&mut self, cx: &mut WidgetCx, shading: Shading) {
        if self.shading != shading {
            self.shading = shading;
            cx.set("shading", shading.name());
            cx.emit("view.shading", shading.name());
            cx.request_repaint();
        }
    }
    // endregion

    /// Look along an axis (the number pad views).
    pub fn set_axis(&mut self, cx: &mut WidgetCx, axis: AxisView) {
        self.cam.set_axis(axis);
        cx.request_repaint();
    }

    /// Show the selection (or everything) in the middle of the view.
    pub fn focus_selection(&mut self, cx: &mut WidgetCx) {
        let bounds = self.lock().focus_bounds();
        self.cam.focus(&bounds);
        cx.request_repaint();
    }

    /// Show all visible objects, fully and centered.
    pub fn frame_all(&mut self, cx: &mut WidgetCx) {
        let bounds = self.lock().frame_all_bounds();
        let s = cx.size();
        self.cam.fit(&bounds, s.width / s.height.max(1.0));
        cx.request_repaint();
    }

    /// Two fingers on a touchpad: turn the camera.
    pub fn touch_orbit(&mut self, cx: &mut WidgetCx, dx: f32, dy: f32) {
        self.cam.orbit(dx, dy);
        cx.request_repaint();
    }

    /// A pinch on a touchpad or of two fingers on a touch screen: `delta`
    /// is the change of the scale factor.
    pub fn pinch(&mut self, cx: &mut WidgetCx, delta: f32) {
        self.cam.zoom(delta * 10.0);
        cx.request_repaint();
    }

    /// Fly mode: relative mouse motion from the locked pointer.
    pub fn fly_look(&mut self, cx: &mut WidgetCx, dx: f32, dy: f32) {
        if self.fly.is_some() {
            self.cam.look(dx, dy);
            cx.request_repaint();
        }
    }

    /// End fly mode (the app unlocked the pointer, or the system did).
    pub fn stop_flying(&mut self, cx: &mut WidgetCx) {
        if self.fly.take().is_some() {
            cx.emit("view.fly", "off");
            cx.request_repaint();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Doc> {
        self.doc.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- drags ------------------------------------------------------------------------

    /// Begin a move, turn or scale of the selection at the pointer.
    fn begin_drag(&mut self, cx: &mut WidgetCx, kind: Kind, handle: Handle, frame: Option<Frame>, label: &'static str, held: bool) -> bool {
        let axes = self.cam.axes();
        let mut doc = self.lock();
        let Some(frame) = frame.or_else(|| doc.gizmo_frame(axes)) else { return false };
        if !doc.begin_grab() {
            return false;
        }
        drop(doc);
        self.action = Action::Drag { drag: Drag::begin(kind, handle, frame, self.pointer.0, self.pointer.1), label, held };
        self.update_drag(cx, false);
        true
    }

    /// The keyboard tools G, R and S.
    fn begin_key_tool(&mut self, cx: &mut WidgetCx, kind: Kind) -> bool {
        let label = match kind {
            Kind::Move => "undo.move",
            Kind::Rotate => "undo.rotate",
            Kind::Scale => "undo.scale",
        };
        // a turn starts around the direction of view, as in other 3D programs
        let handle = if kind == Kind::Rotate { Handle::View } else { Handle::Center };
        self.begin_drag(cx, kind, handle, None, label, false)
    }

    // region: update-drag
    fn update_drag(&mut self, cx: &mut WidgetCx, ctrl: bool) {
        let (cam, view, (x, y)) = (self.camera(cx), self.pick_view(cx), self.pointer);
        let doc = self.doc.clone();
        let mut doc = doc.lock().unwrap_or_else(|e| e.into_inner());
        let Action::Drag { drag, .. } = &mut self.action else { return };
        let set = doc.settings;
        let mut delta = drag.update(&cam, x, y, &set.snap, ctrl);
        // snap to a vertex: the pivot goes to the vertex under the pointer
        if drag.kind == Kind::Move && set.snap_to == SnapTo::Vertex && set.snap.on != ctrl && drag.typed.is_empty()
            && let Some(p) = doc.snap_point(&view, x, y, 14.0)
        {
            let v = p - drag.frame.pivot;
            delta = Delta::Move(match drag.handle {
                Handle::Axis(i) => drag.frame.axes[i] * drag.frame.axes[i].dot(v),
                Handle::Plane(i) => v - drag.frame.axes[i] * drag.frame.axes[i].dot(v),
                _ => v,
            });
        }
        doc.apply_grab(&delta, &drag.frame);
        let typed = if drag.typed.is_empty() { String::new() } else { format!("  [{}]", drag.typed) };
        doc.status = format!("{}{typed}   X Y Z: axis · Shift+X Y Z: plane · Ctrl: snap · 0-9: type a value · Enter: confirm · Esc: cancel", delta.describe(&drag.frame));
        cx.request_repaint();
    }
    // endregion

    // region: end-action
    fn end_action(&mut self, cx: &mut WidgetCx, commit: bool) {
        let mut doc = self.lock();
        match &self.action {
            Action::Drag { label, .. } if commit => doc.commit(label),
            Action::Amount { .. } if commit => {
                let label = doc.amount_label().unwrap_or("undo.edit");
                doc.commit(label);
            }
            Action::Drag { .. } | Action::Amount { .. } => doc.cancel(),
            _ => {}
        }
        doc.status.clear();
        drop(doc);
        self.action = Action::None;
        cx.request_repaint();
    }
    // endregion

    fn update_amount(&mut self, cx: &mut WidgetCx) {
        let Action::Amount { x, typed } = &self.action else { return };
        let k = self.cam.world_per_pixel(cx.size().height);
        let amount = typed.parse::<f32>().unwrap_or(((self.pointer.0 - x) * k).max(0.0));
        let mut doc = self.lock();
        doc.set_amount(amount);
        doc.status = format!("{amount:.3}   move the pointer · 0-9: type a value · Enter or click: confirm · Esc: cancel");
        drop(doc);
        cx.request_repaint();
    }

    /// Run an edit mode tool and say why when it cannot run.
    fn run_tool(&mut self, cx: &mut WidgetCx, tool: MeshTool) {
        let mut doc = self.lock();
        if let Err(why) = doc.tool(tool) {
            doc.status = why.to_string();
        }
        drop(doc);
        cx.request_repaint();
    }

    // ---- the axis widget and the pie menu ------------------------------------------------

    /// The ends of the three axes in the corner widget: screen position,
    /// depth (larger is nearer), axis, and whether it is the positive end.
    fn axis_ends(&self, cx: &WidgetCx) -> Vec<((f32, f32), f32, usize, bool)> {
        let [r, u, b] = self.cam.axes();
        let (cx0, cy0) = (cx.size().width - AXES_INSET, AXES_INSET);
        let mut ends = Vec::with_capacity(6);
        for (i, e) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            for sign in [1.0f32, -1.0] {
                ends.push(((cx0 + r.dot(e) * sign * AXES_RADIUS, cy0 - u.dot(e) * sign * AXES_RADIUS), b.dot(e) * sign, i, sign > 0.0));
            }
        }
        ends.sort_by(|a, b| a.1.total_cmp(&b.1));
        ends
    }

    /// The view an end of the axis widget stands for.
    fn axis_view(axis: usize, positive: bool) -> AxisView {
        match (axis, positive) {
            (0, true) => AxisView::Right,
            (0, false) => AxisView::Left,
            (1, true) => AxisView::Top,
            (1, false) => AxisView::Bottom,
            (_, true) => AxisView::Front,
            (_, false) => AxisView::Back,
        }
    }

    fn pie_item(&self, x: f32, y: f32) -> Option<Shading> {
        let (px, py) = self.pie?;
        let (dx, dy) = (x - px, y - py);
        if dx.hypot(dy) < 18.0 {
            return None;
        }
        PIE.iter().max_by(|a, b| (a.1 * dx + a.2 * dy).total_cmp(&(b.1 * dx + b.2 * dy))).map(|p| p.0)
    }

    // ---- input ---------------------------------------------------------------------------

    fn pointer_down(&mut self, cx: &mut WidgetCx, x: f32, y: f32, button: PointerButton, mods: Modifiers) {
        self.pointer = (x, y);
        cx.emit("view.focus", "");
        if self.fly.is_some() {
            self.stop_flying(cx);
            return;
        }
        if self.pie.is_some() {
            if let Some(s) = self.pie_item(x, y) {
                self.set_shading(cx, s);
            }
            self.pie = None;
            cx.request_repaint();
            return;
        }
        // a running keyboard tool: left confirms, right cancels
        if matches!(self.action, Action::Drag { held: false, .. } | Action::Amount { .. }) {
            self.end_action(cx, button == PointerButton::Primary);
            return;
        }
        let nav = self.lock().settings.nav;
        if let Some(action) = nav.action(button, mods.shift, mods.ctrl, mods.alt) {
            self.action = Action::Nav(action, (x, y));
            return;
        }
        match button {
            PointerButton::Primary => {
                // the axis widget: a click on an end looks along that axis
                let ends = self.axis_ends(cx);
                if let Some(&(_, _, axis, positive)) = ends.iter().rev().find(|e| (e.0.0 - x).hypot(e.0.1 - y) < 9.0) {
                    self.set_axis(cx, Viewport::axis_view(axis, positive));
                    return;
                }
                if (cx.size().width - AXES_INSET - x).hypot(AXES_INSET - y) < AXES_RADIUS + 8.0 {
                    self.action = Action::Nav(NavAction::Orbit, (x, y));
                    return;
                }
                // region: press-gizmo
                // a handle of the gizmo
                if let Some((kind, handle)) = self.gizmo(cx).and_then(|g| Some((g.kind, g.hit(&self.camera(cx), x, y)?))) {
                    let label = match kind {
                        Kind::Move => "undo.move",
                        Kind::Rotate => "undo.rotate",
                        Kind::Scale => "undo.scale",
                    };
                    if self.begin_drag(cx, kind, handle, None, label, true) {
                        return;
                    }
                }
                self.action = Action::Press { x, y, extend: mods.shift, lasso: mods.ctrl };
                // endregion
            }
            PointerButton::Secondary if mods.shift => {
                // Shift + right click: the 3D cursor goes to the surface, or to the ground
                let view = self.pick_view(cx);
                let mut doc = self.lock();
                let ray = view.ray(x, y);
                let on_ground = (ray.dir.y.abs() > 1e-6).then(|| ray.at(-ray.origin.y / ray.dir.y)).filter(|p| (*p - ray.origin).dot(ray.dir) > 0.0);
                if let Some(p) = doc.pick_object(&view, x, y).map(|(_, p)| p).or(on_ground) {
                    doc.state.scene.cursor = p;
                    doc.touch();
                }
            }
            PointerButton::Secondary => cx.emit("view.menu", ""),
            _ => {}
        }
    }

    fn pointer_move(&mut self, cx: &mut WidgetCx, x: f32, y: f32, mods: Modifiers) {
        let last = std::mem::replace(&mut self.pointer, (x, y));
        if self.pie.is_some() {
            cx.request_repaint();
            return;
        }
        let height = cx.size().height;
        match &mut self.action {
            Action::Nav(action, from) => {
                let (dx, dy) = (x - from.0, y - from.1);
                *from = (x, y);
                match action {
                    NavAction::Orbit => self.cam.orbit(dx, dy),
                    NavAction::Pan => self.cam.pan(dx, dy, height),
                    NavAction::Zoom => self.cam.zoom(-dy * 0.05),
                }
                cx.request_repaint();
            }
            Action::Press { x: x0, y: y0, extend, lasso } => {
                if (x - *x0).hypot(y - *y0) > 4.0 {
                    self.action = if *lasso { Action::Lasso { points: vec![[*x0, *y0], [x, y]], extend: *extend } } else { Action::Box { x: *x0, y: *y0, extend: *extend } };
                    cx.request_repaint();
                }
            }
            Action::Box { .. } => cx.request_repaint(),
            Action::Lasso { points, .. } => {
                if points.last().is_none_or(|p| (p[0] - x).hypot(p[1] - y) > 3.0) {
                    points.push([x, y]);
                }
                cx.request_repaint();
            }
            Action::Drag { .. } => self.update_drag(cx, mods.ctrl),
            Action::Amount { .. } => self.update_amount(cx),
            Action::None => {
                if last == (x, y) {
                    return;
                }
                // hover: the gizmo first, then what a click would select
                let hot = self.gizmo(cx).and_then(|g| g.hit(&self.camera(cx), x, y));
                if hot != self.hot {
                    self.hot = hot;
                    cx.request_repaint();
                }
                // x-ray picks through the mesh: the id picture has only what is in front
                if self.ids.on && !self.xray() {
                    self.ids.want = Some((x, y));
                    cx.request_frame();
                } else {
                    self.cpu_hover(cx, x, y);
                }
            }
        }
    }

    fn pointer_up(&mut self, cx: &mut WidgetCx, x: f32, y: f32) {
        self.pointer = (x, y);
        let (view, xray) = (self.pick_view(cx), self.xray());
        match std::mem::replace(&mut self.action, Action::None) {
            Action::Press { x, y, extend, .. } => self.lock().click(&view, x, y, extend, xray),
            Action::Box { x: x0, y: y0, extend } => self.lock().box_select(&view, [x0, y0, x, y], extend, xray),
            Action::Lasso { points, extend } => self.lock().lasso_select(&view, &points, extend, xray),
            action @ Action::Drag { held: true, .. } => {
                self.action = action;
                self.end_action(cx, true);
            }
            // keyboard tools go on until a click or a key ends them
            action @ (Action::Drag { .. } | Action::Amount { .. }) => self.action = action,
            Action::Nav(..) | Action::None => {}
        }
        cx.request_repaint();
    }

    /// The gizmo for the current tool and selection, when one shows.
    fn gizmo(&self, _cx: &WidgetCx) -> Option<Gizmo> {
        let doc = self.lock();
        let kind = match doc.settings.tool {
            Tool::Select => return None,
            Tool::Move => Kind::Move,
            Tool::Rotate => Kind::Rotate,
            Tool::Scale => Kind::Scale,
        };
        doc.gizmo_frame(self.cam.axes()).map(|frame| Gizmo::new(kind, frame))
    }

    /// The gizmo as the view draws it now: none in fly mode, while a tool
    /// drags or while a box or a lasso is drawn.
    fn shown_gizmo(&self, cx: &WidgetCx) -> Option<Gizmo> {
        let busy = self.fly.is_some() || matches!(self.action, Action::Drag { .. } | Action::Box { .. } | Action::Lasso { .. });
        if busy { None } else { self.gizmo(cx) }
    }

    /// A key for this view (the app sends the keys to the view under the
    /// pointer). True when the key was used.
    pub fn key(&mut self, cx: &mut WidgetCx, key: &Key, mods: Modifiers, pressed: bool) -> bool {
        // fly mode: W A S D Q E move while held
        if let Some((keys, _)) = &mut self.fly {
            // (Shift or Caps Lock give capital letters)
            let bit = match key {
                Key::Char('w' | 'W') => 1,
                Key::Char('s' | 'S') => 2,
                Key::Char('a' | 'A') => 4,
                Key::Char('d' | 'D') => 8,
                Key::Char('q' | 'Q') => 16,
                Key::Char('e' | 'E') => 32,
                Key::Escape | Key::Enter if pressed => {
                    self.stop_flying(cx);
                    return true;
                }
                _ => return true,
            };
            *keys = if pressed { *keys | bit } else { *keys & !bit };
            cx.request_frame();
            return true;
        }
        if !pressed {
            return false;
        }
        let ch = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        if self.pie.is_some() {
            let pick = ch.and_then(|c| c.to_digit(10)).and_then(|d| Shading::ALL.get((d as usize).checked_sub(1)?).copied());
            if let Some(s) = pick.or_else(|| self.pie_item(self.pointer.0, self.pointer.1).filter(|_| *key == Key::Enter)) {
                self.set_shading(cx, s);
            }
            self.pie = None;
            cx.request_repaint();
            return true;
        }
        // region: drag-keys
        // a running tool takes every key
        match &mut self.action {
            Action::Drag { drag, .. } => {
                match (key, ch) {
                    (Key::Enter, _) => self.end_action(cx, true),
                    (Key::Escape, _) => self.end_action(cx, false),
                    (_, Some(c @ ('x' | 'y' | 'z'))) => {
                        let i = (c as u8 - b'x') as usize;
                        drag.constrain(if mods.shift { Handle::Plane(i) } else { Handle::Axis(i) });
                        self.update_drag(cx, mods.ctrl);
                    }
                    (Key::Backspace, _) => {
                        drag.type_key('\u{8}');
                        self.update_drag(cx, mods.ctrl);
                    }
                    (_, Some(c)) if drag.type_key(c) => self.update_drag(cx, mods.ctrl),
                    _ => {}
                }
                return true;
            }
        // endregion
            Action::Amount { typed, .. } => {
                match (key, ch) {
                    (Key::Enter, _) => self.end_action(cx, true),
                    (Key::Escape, _) => self.end_action(cx, false),
                    (Key::Backspace, _) => {
                        typed.pop();
                        self.update_amount(cx);
                    }
                    (_, Some(c @ ('0'..='9' | '.'))) => {
                        typed.push(c);
                        self.update_amount(cx);
                    }
                    _ => {}
                }
                return true;
            }
            _ => {}
        }
        let (mode, has_selection) = {
            let d = self.lock();
            (d.state.mode, d.has_selection())
        };
        let edit = mode == Mode::Edit;
        match (key, ch, mods.ctrl, mods.shift, mods.alt) {
            // views: Alt + 1, 3, 7 (Ctrl: the other side), Alt + 5: perspective
            (_, Some(c @ ('1' | '3' | '7')), ctrl, _, true) => {
                let axis = match c {
                    '1' => AxisView::Front,
                    '3' => AxisView::Right,
                    _ => AxisView::Top,
                };
                self.set_axis(cx, if ctrl { axis.opposite() } else { axis });
            }
            (_, Some('5'), _, _, true) => {
                self.cam.ortho = !self.cam.ortho;
                cx.request_repaint();
            }
            (_, Some('z'), false, false, true) => {
                let s = if self.shading == Shading::Xray { Shading::Solid } else { Shading::Xray };
                self.set_shading(cx, s);
            }
            (_, Some('z'), false, false, false) => {
                self.pie = Some(self.pointer);
                cx.request_repaint();
            }
            (_, Some(c @ '1'..='3'), false, false, false) if edit => {
                self.lock().set_elem([SelectMode::Vert, SelectMode::Edge, SelectMode::Face][c as usize - '1' as usize]);
            }
            (_, Some(c @ '1'..='4'), false, false, false) => self.set_shading(cx, Shading::ALL[c as usize - '1' as usize]),
            (Key::Tab, ..) => {
                let mut d = self.lock();
                let next = if edit { Mode::Object } else { Mode::Edit };
                d.set_mode(next);
            }
            (Key::Home, ..) => self.frame_all(cx),
            (_, Some('f'), false, false, false) => self.focus_selection(cx),
            // region: fly-start
            (_, Some('f'), false, true, false) => {
                self.fly = Some((0, cx.time()));
                cx.emit("view.fly", "on");
                cx.request_frame();
            }
            // endregion
            (_, Some('g'), false, false, false) if has_selection => return self.begin_key_tool(cx, Kind::Move),
            (_, Some('r'), false, false, false) if has_selection => return self.begin_key_tool(cx, Kind::Rotate),
            (_, Some('s'), false, false, false) if has_selection => return self.begin_key_tool(cx, Kind::Scale),
            (_, Some('a'), false, false, alt) => self.lock().select_all(!alt),
            (_, Some('i'), true, false, false) => self.lock().invert_selection(),
            (_, Some('l'), ctrl, false, false) if edit => {
                let (view, xray, (x, y)) = (self.pick_view(cx), self.xray(), self.pointer);
                let mut d = self.lock();
                let seed = if ctrl { None } else { d.pick_elem(&view, x, y, xray) };
                d.select_linked(seed);
            }
            (_, Some('w'), false, false, false) => {
                let mut d = self.lock();
                d.settings.tool = Tool::Select;
                d.touch();
            }
            (_, Some('d'), false, true, false) if has_selection => {
                let ok = {
                    let mut d = self.lock();
                    if edit {
                        d.tool_then_grab(MeshTool::Duplicate).is_ok()
                    } else {
                        d.begin_edit();
                        d.copy_objects();
                        true
                    }
                };
                return ok && self.begin_drag(cx, Kind::Move, Handle::Center, None, "undo.duplicate", false);
            }
            (Key::Delete, ..) | (_, Some('x'), false, false, false) if has_selection => {
                if edit {
                    self.run_tool(cx, MeshTool::Delete);
                } else {
                    self.lock().delete_objects();
                }
            }
            (_, Some('e'), false, false, false) if edit && has_selection => {
                let frame = {
                    let mut d = self.lock();
                    if let Err(why) = d.tool_then_grab(MeshTool::Extrude) {
                        d.status = why.to_string();
                        return true;
                    }
                    // move along the normal of the extruded faces
                    let (frame, normal) = (d.gizmo_frame(self.cam.axes()), d.selection_normal());
                    frame.zip(normal).map(|(f, n)| {
                        let side = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                        let a = n.cross(side).normalize();
                        Frame { pivot: f.pivot, axes: [a, n.cross(a), n] }
                    })
                };
                let handle = if frame.is_some() { Handle::Axis(2) } else { Handle::Center };
                return self.begin_drag(cx, Kind::Move, handle, frame, "undo.extrude", false);
            }
            (_, Some('i'), false, false, false) if edit => self.begin_amount(cx, MeshTool::Inset(0.0)),
            // object mode: keys on the selected objects (the app does it)
            (_, Some('i'), false, false, false) => cx.emit("anim.key", ""),
            (_, Some('b'), true, false, false) if edit => self.begin_amount(cx, MeshTool::Bevel(0.0)),
            (_, Some('r'), true, false, false) if edit => {
                let (view, (x, y)) = (self.pick_view(cx), self.pointer);
                let edge = {
                    let d = self.lock();
                    d.edit_object().and_then(|id| Some((id, d.scene().get(id)?.mesh.clone()?, d.scene().world_matrix(id))))
                };
                let hit = edge.and_then(|(id, mesh, model)| {
                    let bvh = self.lock().bvh(id)?;
                    mesh::pick::pick_edge(&mesh::PickTarget { mesh: &mesh, bvh: &bvh, model }, &view, x, y, 24.0, false)
                });
                if let Some(hit) = hit {
                    self.run_tool(cx, MeshTool::LoopCut(hit.index, 1));
                }
            }
            (_, Some('m'), false, false, false) if edit => self.run_tool(cx, MeshTool::MergeCenter),
            (_, Some('n'), false, true, false) if edit => self.run_tool(cx, MeshTool::Recalc),
            (_, Some('n'), false, false, true) if edit => self.run_tool(cx, MeshTool::Flip),
            _ => return false,
        }
        cx.request_repaint();
        true
    }

    fn begin_amount(&mut self, cx: &mut WidgetCx, tool: MeshTool) {
        if self.lock().begin_amount(tool) {
            self.action = Action::Amount { x: self.pointer.0, typed: String::new() };
            self.update_amount(cx);
        }
    }

    /// Run an edit tool or a selection command by its action name (the
    /// Mesh and Select menus). True when the name was one of them.
    pub fn command(&mut self, cx: &mut WidgetCx, name: &str) -> bool {
        let tool = match name {
            "mesh.extrude" => return self.key(cx, &Key::Char('e'), Modifiers::default(), true),
            "mesh.inset" => return self.key(cx, &Key::Char('i'), Modifiers::default(), true),
            "mesh.bevel" => return self.key(cx, &Key::Char('b'), Modifiers { ctrl: true, ..Modifiers::default() }, true),
            "mesh.subdivide" => MeshTool::Subdivide,
            "mesh.merge" => MeshTool::MergeCenter,
            "mesh.merge-distance" => MeshTool::MergeByDistance,
            "mesh.delete" => MeshTool::Delete,
            "mesh.dissolve" => MeshTool::Dissolve,
            "mesh.flip" => MeshTool::Flip,
            "mesh.recalc" => MeshTool::Recalc,
            "view.frame-all" => {
                self.frame_all(cx);
                return true;
            }
            "view.focus-selection" => {
                self.focus_selection(cx);
                return true;
            }
            _ => return false,
        };
        self.run_tool(cx, tool);
        true
    }

    // ---- painting --------------------------------------------------------------------------

    fn paint_axes(&self, cx: &WidgetCx, p: &mut Painter) {
        let (cx0, cy0) = (cx.size().width - AXES_INSET, AXES_INSET);
        p.fill(gizmo::circle(cx0, cy0, AXES_RADIUS + 10.0), 0x3300_0000);
        let mut style = cx.text_style();
        style.font_size = 10.0;
        style.weight = 700;
        style.color = 0xFF10_1215;
        for ((x, y), _, axis, positive) in self.axis_ends(cx) {
            let color = AXIS_COLORS[axis];
            if positive {
                p.line(cx0, cy0, x, y, color, 2.0);
                p.fill(gizmo::circle(x, y, 8.0), color);
                let label = ["X", "Y", "Z"][axis];
                let w = p.text_layout(label, &style, None).width();
                p.text(label, &style, x - w * 0.5, y - 6.5);
            } else {
                p.fill(gizmo::circle(x, y, 6.0), (color & 0x00FF_FFFF) | 0x9900_0000);
            }
        }
    }

    fn paint_pie(&self, cx: &WidgetCx, p: &mut Painter) {
        let Some((px, py)) = self.pie else { return };
        let hot = self.pie_item(self.pointer.0, self.pointer.1);
        let mut style = cx.text_style();
        style.color = 0xFFF0_F0F0;
        p.fill(gizmo::circle(px, py, 14.0), 0x8800_0000);
        for (i, (shading, dx, dy)) in PIE.iter().enumerate() {
            let label = format!("{}  {}", i + 1, shading.label());
            let w = p.text_layout(&label, &style, None).width() + 20.0;
            let (x, y) = (px + dx * (PIE_RADIUS + w * 0.5 * dx.abs()) - w * 0.5, py + dy * PIE_RADIUS - 12.0);
            let active = *shading == self.shading;
            let fill = if hot == Some(*shading) { 0xFF4A_8CFF } else if active { 0xEE50_5868 } else { 0xEE2C_3038 };
            p.rounded_rect(Rect::new(x, y, w, 24.0), 5.0, fill);
            p.text(&label, &style, x + 10.0, y + 4.0);
        }
    }
}

// ---- parts for tools (the inspector, rf-inspect, tests) ------------------------------------
//
// The view draws everything itself, so tools would see one box. `inspect`
// tells them what is in it: the camera, the objects in view, the selected
// elements of edit mode and the gizmo with its handles. It runs only when
// a tool asks. The colors of the view are constants in shading.rs and
// gizmo.rs, not CSS variables, so the parts name no variables; the
// handles give their color as a property.

/// The axis views by name, for the camera's `view` property.
const VIEW_NAMES: [&str; 6] = ["front", "back", "right", "left", "top", "bottom"];
/// The transform properties of an object: one row per field of the
/// Properties panel (location, rotation in degrees, scale).
const TRANSFORM_PROPS: [[&str; 3]; 3] = [["position-x", "position-y", "position-z"], ["rotation-x", "rotation-y", "rotation-z"], ["scale-x", "scale-y", "scale-z"]];

/// The box around screen points, cut to the view (`w` x `h`). `None`:
/// nothing of it is in the view.
fn clipped_box(points: impl IntoIterator<Item = (f32, f32)>, w: f32, h: f32) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (x, y) in points {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// The box on screen around a box in the world (its corners in front of
/// the camera), cut to the view.
fn screen_box(cam: &Camera, b: &mesh::Aabb, m: &mesh::Mat4, (w, h): (f32, f32)) -> Option<Rect> {
    let corner = |i: usize| {
        let pick = |bit: usize, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        m.transform_point(Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)))
    };
    clipped_box((0..8).filter_map(|i| cam.project(corner(i).to_array())).map(|q| (q[0], q[1])), w, h)
}

fn elem_name(e: SelectMode) -> &'static str {
    match e {
        SelectMode::Vert => "vertex",
        SelectMode::Edge => "edge",
        SelectMode::Face => "face",
    }
}

fn number(name: &str, value: &Value) -> Result<f32, String> {
    value.as_f32().filter(|n| n.is_finite()).ok_or_else(|| format!("{name}: give a number"))
}

/// The objects in view, with their box on screen.
fn inspect_objects(cam: &Camera, size: (f32, f32), doc: &mut Doc, b: &mut InspectBuilder) {
    for (id, world) in doc.scene().world_matrices() {
        let rect = match doc.object_bounds(id) {
            Some(bounds) => screen_box(cam, &bounds, &world, size),
            // an object without a mesh: a small box at its origin
            None => cam.project(world.transform_point(Vec3::ZERO).to_array()).and_then(|q| clipped_box([(q[0] - 4.0, q[1] - 4.0), (q[0] + 4.0, q[1] + 4.0)], size.0, size.1)),
        };
        let (Some(rect), Some(fields)) = (rect, doc.transform_fields(id)) else { continue };
        let s = doc.scene();
        let Some(o) = s.get(id) else { continue };
        b.begin("object", id.0, rect);
        b.label(&o.name);
        b.selected(s.is_selected(id));
        b.hover(doc.hover == Hover::Object(id));
        b.edit("name", o.name.as_str());
        b.prop("active", s.active() == Some(id));
        for (names, row) in TRANSFORM_PROPS.iter().zip(fields) {
            for (name, v) in names.iter().zip(row) {
                b.edit(name, v);
            }
        }
        b.edit("visible", o.visible);
        b.prop("mesh", o.mesh.is_some());
        b.end();
    }
}

/// The selected elements of edit mode: how many, and their box on screen.
/// Never one part per element: a mesh can have a million.
fn inspect_selection(cam: &Camera, size: (f32, f32), doc: &mut Doc, b: &mut InspectBuilder) {
    if doc.edit_object().is_none() {
        return;
    }
    let sel = &doc.state.sel;
    let (elem, counts, empty) = (doc.state.elem, [sel.verts.count(), sel.edges.count(), sel.faces.count()], sel.is_empty());
    let count = counts[[SelectMode::Vert, SelectMode::Edge, SelectMode::Face].iter().position(|&e| e == elem).unwrap_or(0)];
    let rect = if empty { None } else { screen_box(cam, &doc.focus_bounds(), &mesh::Mat4::IDENTITY, size) };
    b.begin("selection", elem_name(elem), rect.unwrap_or_default());
    b.label(&format!("{count} {} selected", elem_name(elem)));
    b.choice("mode", elem_name(elem), &["vertex", "edge", "face"], true);
    b.prop("count", count as i64);
    b.prop("vertices", counts[0] as i64);
    b.prop("edges", counts[1] as i64);
    b.prop("faces", counts[2] as i64);
    b.end();
}

impl Viewport {
    /// The axis view the camera looks along, or "user".
    fn view_name(&self) -> &'static str {
        let now = self.cam.axes();
        let same = |v: AxisView| ViewCamera::axis(v).axes().iter().zip(&now).all(|(a, b)| a.dot(*b) > 0.9999);
        VIEW_NAMES.into_iter().find(|n| AxisView::from_name(n).is_some_and(same)).unwrap_or("user")
    }

    fn inspect_camera(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        // the axis widget in the corner is where the camera is turned and set
        let (x, y, r) = (cx.size().width - AXES_INSET, AXES_INSET, AXES_RADIUS + 10.0);
        let c = &self.cam;
        b.begin("camera", "", Rect::new(x - r, y - r, r * 2.0, r * 2.0));
        b.label(if c.ortho { "Orthographic camera" } else { "Perspective camera" });
        let mut views = vec!["user"];
        views.extend(VIEW_NAMES);
        b.choice("view", self.view_name(), &views, true);
        b.choice("projection", if c.ortho { "orthographic" } else { "perspective" }, &["perspective", "orthographic"], true);
        b.choice("shading", self.shading.name(), &Shading::ALL.map(Shading::name), true);
        let eye = c.eye();
        b.prop("eye-x", eye.x);
        b.prop("eye-y", eye.y);
        b.prop("eye-z", eye.z);
        b.edit("target-x", c.target.x);
        b.edit("target-y", c.target.y);
        b.edit("target-z", c.target.z);
        b.edit("distance", c.distance);
        b.edit("yaw", c.yaw.to_degrees());
        b.edit("pitch", c.pitch.to_degrees());
        b.prop("fov", c.fov.to_degrees());
        b.prop("flying", self.fly.is_some());
        b.end();
    }

    fn inspect_gizmo(&self, gizmo: &Gizmo, cam: &Camera, (w, h): (f32, f32), b: &mut InspectBuilder) {
        let handles = gizmo.handles(cam);
        let Some(all) = clipped_box(handles.iter().flat_map(|(_, r)| [(r.x, r.y), (r.x + r.width, r.y + r.height)]), w, h) else { return };
        let kind = match gizmo.kind {
            Kind::Move => "move",
            Kind::Rotate => "rotate",
            Kind::Scale => "scale",
        };
        b.begin("gizmo", kind, all);
        b.label(&format!("{kind} gizmo"));
        b.prop("kind", kind);
        let p = gizmo.frame.pivot;
        b.prop("pivot-x", p.x);
        b.prop("pivot-y", p.y);
        b.prop("pivot-z", p.z);
        for (handle, r) in handles {
            let (id, what, axis) = match handle {
                Handle::Axis(i) => (["x", "y", "z"][i], "axis", Some(i)),
                Handle::Plane(i) => (["yz", "zx", "xy"][i], "plane", Some(i)),
                Handle::Center => ("center", "center", None),
                Handle::View => ("view", "view", None),
            };
            b.begin("handle", id, r);
            b.label(id);
            b.hover(self.hot == Some(handle));
            b.prop("handle", what);
            if let Some(i) = axis {
                b.prop("axis", ["x", "y", "z"][i]);
                b.prop("color", format!("#{:06X}", AXIS_COLORS[i] & 0x00FF_FFFF));
            }
            b.end();
        }
        b.end();
    }

    /// A tool changes a camera property, as a drag or a key in the view would.
    fn set_camera(&mut self, cx: &mut WidgetCx, name: &str, value: &Value) -> Result<(), String> {
        match name {
            // "user": the view stays as it is
            "view" => {
                if let Some(v) = value.as_str().and_then(AxisView::from_name) {
                    self.set_axis(cx, v);
                }
            }
            "projection" => self.cam.ortho = value.as_str() == Some("orthographic"),
            "shading" => {
                let s = value.as_str().and_then(Shading::from_name).ok_or("shading: not a shading mode")?;
                self.set_shading(cx, s);
            }
            "target-x" => self.cam.target.x = number(name, value)?,
            "target-y" => self.cam.target.y = number(name, value)?,
            "target-z" => self.cam.target.z = number(name, value)?,
            "distance" => self.cam.distance = number(name, value)?.clamp(0.01, 10_000.0),
            "yaw" => self.cam.yaw = number(name, value)?.to_radians(),
            "pitch" => self.cam.pitch = number(name, value)?.to_radians().clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2),
            _ => return Err(format!("the camera has no property '{name}' to change")),
        }
        cx.request_repaint();
        Ok(())
    }

    /// A tool changes an object. It is one undo step, made as the
    /// Properties panel and the outliner make it: the app takes it from the
    /// document's outbox into its undo stack.
    fn set_object(&mut self, cx: &mut WidgetCx, id: ObjectId, name: &str, value: &Value) -> Result<(), String> {
        let mut doc = self.lock();
        if doc.editing() {
            return Err("a drag or a tool is running in a view".into());
        }
        if doc.scene().get(id).is_none() {
            return Err(format!("no object {}", id.0));
        }
        match name {
            "visible" => {
                let on = matches!(value, Value::Bool(true));
                doc.set_object_flag(id, crate::doc::Flag::Hidden, !on);
            }
            "name" => {
                let text = value.as_str().unwrap_or_default().to_string();
                doc.edit("undo.rename", |d| d.state.scene.get_mut(id).map(|o| o.name = text));
            }
            _ => {
                let (row, axis) = (0..9).map(|k| (k / 3, k % 3)).find(|&(r, a)| TRANSFORM_PROPS[r][a] == name).ok_or_else(|| format!("an object has no property '{name}' to change"))?;
                let mut fields = doc.transform_fields(id).ok_or("the object has no transform")?;
                fields[row][axis] = number(name, value)? as f64;
                doc.edit("undo.transform", |d| d.set_transform_field(id, row, fields[row]));
            }
        }
        drop(doc);
        cx.request_repaint();
        Ok(())
    }
}

impl NativeWidget for Viewport {
    // region: paint-overlays
    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        p.push_clip(Rect::new(0.0, 0.0, s.width, s.height), 0.0);
        p.image(&self.name, Rect::new(0.0, 0.0, s.width, s.height));
        let cam = self.camera(cx);
        let at = |v: Vec3| cam.project(v.to_array()).map(|q| (q[0], q[1]));
        let doc = self.lock();
        // what a click would select in edit mode
        let outline: Vec<(f32, f32)> = doc.hover_outline().into_iter().filter_map(at).collect();
        match outline.as_slice() {
            [] => {}
            [(x, y)] => p.fill(gizmo::circle(*x, *y, 4.5), shading::HOVER),
            points => p.stroke(poly(points, false), shading::HOVER, 2.5),
        }
        // the 3D cursor
        if let Some((x, y)) = at(doc.scene().cursor) {
            p.stroke(gizmo::circle(x, y, 7.0), 0xFFE8_4B5C, 1.5);
            p.line(x - 11.0, y, x + 11.0, y, 0xFFF0_F0F0, 1.0);
            p.line(x, y - 11.0, x, y + 11.0, 0xFFF0_F0F0, 1.0);
        }
        drop(doc);
    // endregion
        match &self.action {
            Action::Drag { drag, .. } => {
                // the axis or the pivot of the running tool
                if let (Handle::Axis(i), Some(k)) = (drag.handle, cam.world_per_pixel(drag.frame.pivot.to_array())) {
                    let reach = drag.frame.axes[i] * (k * 4000.0);
                    if let (Some(a), Some(b)) = (at(drag.frame.pivot - reach), at(drag.frame.pivot + reach)) {
                        p.line(a.0, a.1, b.0, b.1, AXIS_COLORS[i], 1.0);
                    }
                }
                if let Some((x, y)) = at(drag.frame.pivot) {
                    p.stroke(gizmo::circle(x, y, 4.0), 0xFFF0_F0F0, 1.5);
                    if drag.kind != Kind::Move {
                        p.line(x, y, self.pointer.0, self.pointer.1, 0x99F0_F0F0, 1.0);
                    }
                }
            }
            // region: paint-tools
            Action::Box { x, y, .. } => {
                let r = Rect::new(x.min(self.pointer.0), y.min(self.pointer.1), (self.pointer.0 - x).abs(), (self.pointer.1 - y).abs());
                p.rect(r, 0x224A_8CFF);
                p.border(r, 0.0, 1.0, 0xFF4A_8CFF);
            }
            Action::Lasso { points, .. } => {
                let pts: Vec<(f32, f32)> = points.iter().map(|q| (q[0], q[1])).collect();
                p.fill(poly(&pts, true), 0x224A_8CFF);
                p.stroke(poly(&pts, true), 0xFF4A_8CFF, 1.0);
            }
            _ => {
                if let Some(g) = self.shown_gizmo(cx) {
                    g.paint(p, &cam, self.hot);
                }
            }
            // endregion
        }
        if self.fly.is_some() {
            let (x, y) = (s.width * 0.5, s.height * 0.5);
            p.line(x - 8.0, y, x + 8.0, y, 0xFFF0_F0F0, 1.0);
            p.line(x, y - 8.0, x, y + 8.0, 0xFFF0_F0F0, 1.0);
        }
        self.paint_axes(cx, p);
        self.paint_pie(cx, p);
        p.pop_clip();
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { x, y, button, mods } => self.pointer_down(cx, x, y, button, mods),
            Event::PointerMove { x, y, mods, .. } => self.pointer_move(cx, x, y, mods),
            Event::PointerUp { x, y, .. } => self.pointer_up(cx, x, y),
            Event::PointerLeave => {
                let changed = self.lock().set_hover(Hover::None);
                if changed || self.hot.take().is_some() {
                    cx.request_repaint();
                }
            }
            Event::Wheel { dy, .. } => {
                // a wheel notch is about 40 pixels of scroll
                self.cam.zoom(dy / 40.0);
                cx.request_repaint();
            }
            // region: fly-frame
            // fly mode: move while keys are held
            Event::Frame { time } => {
                if let Some((keys, last)) = &mut self.fly {
                    let dt = (time - *last).clamp(0.0, 0.1) as f32;
                    *last = time;
                    let axis = |plus: u8, minus: u8| ((*keys & plus != 0) as i32 - (*keys & minus != 0) as i32) as f32;
                    let speed = self.cam.distance.max(1.0) * dt;
                    self.cam.fly(axis(8, 4) * speed, axis(32, 16) * speed, axis(1, 2) * speed);
                    cx.request_frame();
                    cx.request_repaint();
                }
            }
            // endregion
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        match (&self.action, self.hot) {
            (Action::Nav(..), _) => Some("grabbing"),
            (Action::Drag { .. } | Action::Amount { .. }, _) | (_, Some(_)) => Some("move"),
            (Action::Box { .. } | Action::Lasso { .. }, _) => Some("crosshair"),
            _ => None,
        }
    }

    fn inspect(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        let s = cx.size();
        let (cam, size) = (self.camera(cx), (s.width, s.height));
        // the gizmo locks the document itself: find it first
        let gizmo = self.shown_gizmo(cx);
        self.inspect_camera(cx, b);
        {
            let mut doc = self.lock();
            inspect_objects(&cam, size, &mut doc, b);
            inspect_selection(&cam, size, &mut doc, b);
        }
        if let Some(g) = gizmo {
            self.inspect_gizmo(&g, &cam, size, b);
        }
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        match part.kind() {
            "camera" => self.set_camera(cx, name, value),
            "object" => {
                let id = part.index("object").ok_or("the object id is not a number")?;
                self.set_object(cx, ObjectId(id as u32), name, value)
            }
            "selection" if name == "mode" => {
                let elem = match value.as_str() {
                    Some("vertex") => SelectMode::Vert,
                    Some("edge") => SelectMode::Edge,
                    _ => SelectMode::Face,
                };
                self.lock().set_elem(elem);
                cx.request_repaint();
                Ok(())
            }
            _ => Err(format!("'{name}' of '{part}' cannot be changed")),
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, _changed: &[renderfi::Atom]) {
        if let Some(s) = Shading::from_name(&cx.prop_string("shading")) {
            self.shading = s;
        }
    }
}
