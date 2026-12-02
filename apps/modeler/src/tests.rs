//! The modeler headless: the app's own action handling with real input
//! (no window, no desktop events). The 3D views are drawn by the CPU.
//! Picking, the gizmo, the keyboard tools, the edit tools, the panels and
//! undo are driven the way a user drives them: pointer moves, presses and
//! keys at screen positions.

use crate::doc::{Doc, Mode};
use crate::nav::ViewCamera;
use crate::shading::Shading;
use crate::viewport::Viewport;
use crate::{App, doc, files, modeler, viewport};
use mesh::{Object, SelectMode, Vec3};
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui, Value, atoms};
use timeline::{Timeline, TimelineView};
use rf_widgets::Widgets;

mod inspector_input;

const W: f32 = 1600.0;
const H: f32 = 1000.0;

struct T {
    ui: Ui,
    widgets: Widgets,
    timeline: TimelineView,
    scene: Timeline,
    app: App,
    /// The window size of `frame` (W x H unless a test sets it).
    size: (f32, f32),
}

const NONE: Modifiers = Modifiers { ctrl: false, shift: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const ALT: Modifiers = Modifiers { alt: true, ..NONE };
const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, ..NONE };

impl T {
    fn new() -> T {
        T::with(Doc::new())
    }

    fn with(doc: Doc) -> T {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let doc = doc.shared();
        viewport::register(&mut ui, doc.clone());
        files::Loader::install(&mut ui);
        let modeler::Modeler { mut widgets, mut timeline, mut scene, .. } = modeler::open(&mut ui, "dark", "en");
        let app = App::new(&mut ui, &mut widgets, &mut timeline, &mut scene, doc);
        let mut t = T { ui, widgets, timeline, scene, app, size: (W, H) };
        t.frame();
        t
    }

    fn doc(&self) -> std::sync::MutexGuard<'_, Doc> {
        crate::lock(&self.app.doc)
    }

    /// A frame as main() runs it.
    fn frame(&mut self) {
        for _ in 0..3 {
            self.app.frame(&mut self.ui, &mut self.widgets, &mut self.timeline, &mut self.scene);
            self.app.views.update(&mut self.ui, 1.0, None::<&mut rf_app::GpuRenderer>);
            self.ui.update(self.size.0, self.size.1);
            self.widgets.frame(&mut self.ui);
            self.app.history.frame(&mut self.ui);
            self.timeline.frame(&mut self.ui, &self.widgets, &mut self.scene);
            for e in self.timeline.take_events() {
                self.app.timeline_event(&mut self.ui, &self.scene, e);
            }
        }
        self.ui.update(self.size.0, self.size.1);
    }

    fn actions(&mut self, actions: Vec<renderfi::Action>) {
        for a in actions {
            self.app.handle(&mut self.ui, &mut self.widgets, &mut self.timeline, &mut self.scene, &a);
        }
        for e in self.timeline.take_events() {
            self.app.timeline_event(&mut self.ui, &self.scene, e);
        }
        self.frame();
    }

    /// One event as main() handles it.
    fn input(&mut self, e: Input) {
        match e {
            Input::PointerDown { .. } => self.app.history.seal(),
            Input::PointerMove { x, y } => self.app.pointer = (x, y),
            _ => {}
        }
        let actions = self.timeline.input(&mut self.ui, &mut self.widgets, &mut self.scene, e);
        self.actions(actions);
    }

    // region: test-key
    /// A key as main() routes it: the 3D view under the pointer first.
    fn key(&mut self, key: Key, mods: Modifiers) {
        for pressed in [true, false] {
            if self.app.view_key(&mut self.ui, &key, mods, pressed) {
                let sent = self.ui.take_actions();
                self.actions(sent);
            } else {
                self.input(Input::Key { key: key.clone(), pressed, mods });
            }
        }
    }
    // endregion

    fn ch(&mut self, c: char) {
        self.key(Key::Char(c), NONE);
    }

    fn move_to(&mut self, p: (f32, f32)) {
        self.input(Input::PointerMove { x: p.0, y: p.1 });
    }

    fn press(&mut self, p: (f32, f32), button: PointerButton, mods: Modifiers) {
        self.input(Input::PointerDown { x: p.0, y: p.1, button, mods });
    }

    fn release(&mut self, p: (f32, f32), button: PointerButton) {
        self.input(Input::PointerUp { x: p.0, y: p.1, button });
    }

    fn click(&mut self, p: (f32, f32), mods: Modifiers) {
        self.move_to(p);
        self.press(p, PointerButton::Primary, mods);
        self.release(p, PointerButton::Primary);
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32), button: PointerButton, mods: Modifiers) {
        self.move_to(from);
        self.press(from, button, mods);
        for i in 1..=6 {
            let f = i as f32 / 6.0;
            self.move_to((from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f));
        }
        self.release(to, button);
    }

    fn view(&self, id: &str) -> NodeId {
        self.ui.find(id).unwrap()
    }

    /// Where a world point is in the window, as the view `id` shows it.
    fn at(&mut self, id: &str, p: Vec3) -> (f32, f32) {
        let node = self.view(id);
        let r = self.ui.screen_rect(node).unwrap();
        // the widget's content box is inside its border
        let (size, cam) = self.ui.with_native::<Viewport, _>(node, |v, cx| (cx.size(), v.cam)).unwrap();
        let s = cam.camera(size.width, size.height).project(p.to_array()).unwrap();
        (r.x + (r.width - size.width) * 0.5 + s[0], r.y + (r.height - size.height) * 0.5 + s[1])
    }

    /// A point of the view `id` in the window: (0, 0) is its top left
    /// corner, (1, 1) its bottom right.
    fn part(&self, id: &str, fx: f32, fy: f32) -> (f32, f32) {
        let r = self.ui.screen_rect(self.view(id)).unwrap();
        (r.x + r.width * fx, r.y + r.height * fy)
    }

    fn cam(&mut self, id: &str) -> ViewCamera {
        let node = self.view(id);
        self.ui.with_native::<Viewport, _>(node, |v, _| v.cam).unwrap()
    }

    fn shading(&mut self, id: &str) -> Shading {
        let node = self.view(id);
        self.ui.with_native::<Viewport, _>(node, |v, _| v.shading).unwrap()
    }

    /// The text of Edit > Undo, or None while it is disabled.
    fn undo_item(&self) -> Option<String> {
        let item = self.menu_item("edit.undo");
        (self.ui.get(item, atoms::DISABLED) == Ok(Value::Bool(false))).then(|| self.ui.shown_text(item))
    }

    fn menu_item(&self, action: &str) -> NodeId {
        let ctx = self.ui.context();
        ctx.tree().iter().find(|n| n.get_set(atoms::ON_CLICK).and_then(Value::as_str) == Some(action)).unwrap().id
    }

    /// Choose a menu item (or press a button) by its action.
    fn choose(&mut self, action: &str) {
        let node = self.menu_item(action);
        let a = renderfi::Action { name: action.into(), event: "click", node, target: node, ..Default::default() };
        self.actions(vec![a]);
    }

    fn outliner_labels(&self) -> Vec<String> {
        let tree = modeler::outliner_node(&self.ui);
        let m = self.widgets.tree_model(tree).unwrap();
        m.preorder().iter().map(|&i| format!("{}{}", "  ".repeat(m.depth(i)), m.item(i).label)).collect()
    }

    fn cube_position(&self) -> Vec3 {
        let d = self.doc();
        let id = d.scene().roots()[0];
        d.scene().get(id).unwrap().transform.translation
    }

    fn counts(&self) -> (usize, usize, usize) {
        let d = self.doc();
        let id = d.scene().active().unwrap();
        let s = d.scene().get(id).unwrap().mesh.as_ref().unwrap().stats();
        (s.verts, s.edges, s.faces)
    }

    fn png(&mut self, name: &str) {
        std::fs::create_dir_all("../../out/modeler").ok();
        self.ui.render_to_image(&format!("../../out/modeler/{name}.png"), &renderfi::ImageOptions::new(W as u32, H as u32)).expect("png");
    }
}

const CUBE: Vec3 = Vec3::new(0.0, 1.0, 0.0);

#[test]
fn the_views_show_the_scene_and_a_click_picks_the_cube() {
    let mut t = T::new();
    assert!(t.ui.take_warnings().is_empty(), "{:?}", t.ui.take_warnings());
    // nothing selected after a click on the floor, the cube after a click on it
    let floor = t.part("view-persp", 0.08, 0.9);
    t.click(floor, NONE);
    assert!(t.doc().scene().selected().is_empty());
    let cube = t.at("view-persp", CUBE);
    t.click(cube, NONE);
    assert_eq!(t.doc().scene().selected().len(), 1);
    // the panels follow: the outliner's row is selected, the status bar names it
    let tree = modeler::outliner_node(&t.ui);
    let m = t.widgets.tree_model(tree).unwrap();
    assert_eq!(m.selected().len(), 1);
    assert_eq!(t.outliner_labels(), ["Cube"]);
    // every view picks: the top view too
    t.click(floor, NONE);
    let top = t.at("view-top", CUBE);
    t.click(top, NONE);
    assert_eq!(t.doc().scene().selected().len(), 1);
    t.png("first");
}

#[test]
fn the_gizmo_and_the_keys_move_the_cube_and_undo_puts_it_back() {
    let mut t = T::new();
    // region: test-gizmo
    // drag the x arrow of the gizmo in the front view: 2 units to the right
    let (from, to) = (t.at("view-front", CUBE + Vec3::X * 0.6), t.at("view-front", CUBE + Vec3::X * 2.6));
    // (the arrow is 84 pixels long: 0.6 units out is on it at this zoom)
    t.drag(from, to, PointerButton::Primary, NONE);
    let p = t.cube_position();
    assert!((p - Vec3::new(2.0, 1.0, 0.0)).length() < 0.02, "{p:?}");
    assert_eq!(t.undo_item().as_deref(), Some("Undo Move"));
    // G, X, type 1.5, Enter: exactly 1.5 more along x
    t.move_to(to);
    t.ch('g');
    t.ch('x');
    for c in "1.5".chars() {
        t.ch(c);
    }
    t.key(Key::Enter, NONE);
    let p2 = t.cube_position();
    assert!((p2 - p - Vec3::X * 1.5).length() < 1e-4, "{p2:?}");
    // endregion
    // G then Escape changes nothing and leaves no step
    t.ch('g');
    t.move_to((to.0 + 50.0, to.1 + 30.0));
    assert_ne!(t.cube_position(), p2, "the cube follows the pointer while the tool runs");
    t.key(Key::Escape, NONE);
    assert_eq!(t.cube_position(), p2);
    // R, Y, 90: a quarter turn around y; S, 2: twice the size
    t.ch('r');
    t.ch('y');
    "90".chars().for_each(|c| t.ch(c));
    t.key(Key::Enter, NONE);
    t.ch('s');
    t.ch('2');
    t.key(Key::Enter, NONE);
    {
        let d = t.doc();
        let o = d.scene().get(d.scene().roots()[0]).unwrap();
        assert!((o.transform.scale - Vec3::splat(2.0)).length() < 1e-4);
        assert!((o.transform.rotation.rotate(Vec3::X) + Vec3::Z).length() < 1e-4, "x turned to -z");
    }
    // four steps; Ctrl+Z four times is the start, Ctrl+Y brings one back
    assert_eq!(t.undo_item().as_deref(), Some("Undo Scale"));
    for _ in 0..4 {
        t.move_to((5.0, 5.0)); // not over a view: the menu's shortcut
        t.key(Key::Char('z'), CTRL);
    }
    assert_eq!(t.cube_position(), CUBE);
    assert_eq!(t.undo_item(), None);
    t.key(Key::Char('y'), CTRL);
    assert!((t.cube_position() - Vec3::new(2.0, 1.0, 0.0)).length() < 0.02);
    t.key(Key::Char('z'), CTRL_SHIFT);
    assert!((t.cube_position() - p2).length() < 1e-4);
}

#[test]
fn snapping_and_the_header_controls() {
    let mut t = T::new();
    // the Snap toggle of the header: moves go in steps of 0.25
    let snap = t.ui.find("snap").unwrap();
    let c = {
        let r = t.ui.screen_rect(snap).unwrap();
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    t.click(c, NONE);
    assert!(t.doc().settings.snap.on);
    let (from, to) = (t.at("view-front", CUBE + Vec3::X * 0.6), t.at("view-front", CUBE + Vec3::X * 1.73));
    t.drag(from, to, PointerButton::Primary, NONE);
    let p = t.cube_position();
    assert!((p.x - 1.25).abs() < 1e-4 || (p.x - 1.0).abs() < 1e-4, "{p:?}");
    assert_eq!((p.x / 0.25).fract(), 0.0);
    // the tool buttons: Rotate shows rings; the document knows the tool
    t.choose("tool.rotate");
    assert_eq!(t.doc().settings.tool, doc::Tool::Rotate);
    t.choose("tool.select");
    assert_eq!(t.doc().settings.tool, doc::Tool::Select);
}

#[test]
fn edit_mode_selects_elements_and_the_tools_change_the_mesh() {
    let mut t = T::new();
    let top = t.at("view-persp", Vec3::new(0.0, 2.0, 0.0));
    t.move_to(top);
    t.key(Key::Tab, NONE);
    assert_eq!(t.doc().state.mode, Mode::Edit);
    // 3: faces; click the top face
    t.ch('3');
    assert_eq!(t.doc().state.elem, SelectMode::Face);
    t.click(top, NONE);
    assert_eq!(t.doc().state.sel.faces.count(), 1);
    assert_eq!(t.counts(), (8, 12, 6));
    // E extrudes and moves along the normal; type 1, Enter
    t.ch('e');
    t.ch('1');
    t.key(Key::Enter, NONE);
    assert_eq!(t.counts(), (12, 20, 10));
    {
        let d = t.doc();
        let m = d.scene().get(d.scene().active().unwrap()).unwrap().mesh.clone().unwrap();
        assert_eq!(m.bounds().max.y, 2.0, "the new top is one unit higher (object space)");
    }
    assert_eq!(t.undo_item().as_deref(), Some("Undo Extrude"));
    // I insets by the pointer's way; a click confirms
    let top2 = t.at("view-persp", Vec3::new(0.0, 3.0, 0.0));
    t.move_to(top2);
    t.ch('i');
    t.move_to((top2.0 + 20.0, top2.1));
    t.click((top2.0 + 20.0, top2.1), NONE);
    assert_eq!(t.counts(), (16, 28, 14));
    // the Mesh menu: subdivide the selected face
    t.choose("mesh.subdivide");
    assert_eq!(t.doc().state.sel.faces.count(), 4);
    // 1: vertices; A selects all; M merges them at the center: nothing is left
    t.ch('1');
    t.ch('a');
    // (one lock at a time: `counts` locks the document too)
    let selected = t.doc().state.sel.verts.count();
    assert_eq!(selected, t.counts().0);
    // undo everything: one step per tool
    let mut steps = 0;
    while t.undo_item().is_some() {
        t.move_to((5.0, 5.0));
        t.key(Key::Char('z'), CTRL);
        steps += 1;
    }
    assert_eq!(steps, 3, "extrude with its move, inset, subdivide");
    assert_eq!(t.counts(), (8, 12, 6));
    assert_eq!(t.doc().state.mode, Mode::Edit, "the mode is not an undo step of its own");
}

#[test]
fn box_select_shading_keys_and_the_camera() {
    let mut scene = Doc::new();
    scene.state.scene.cursor = Vec3::new(3.0, 1.0, -3.0);
    scene.add(doc::Primitive::Sphere);
    scene.outbox.clear();
    let mut t = T::with(scene);
    // a box around both in the perspective view (from empty floor)
    let (a, b) = (t.part("view-persp", 0.02, 0.25), t.part("view-persp", 0.98, 0.98));
    t.drag(a, b, PointerButton::Primary, NONE);
    assert_eq!(t.doc().scene().selected().len(), 2);
    // Shift+click on the cube takes it away
    let cube = t.at("view-persp", CUBE);
    t.click(cube, SHIFT);
    t.click(cube, SHIFT);
    assert_eq!(t.doc().scene().selected().len(), 1);
    // A, Alt+A
    t.ch('a');
    assert_eq!(t.doc().scene().selected().len(), 2);
    t.key(Key::Char('a'), ALT);
    assert!(t.doc().scene().selected().is_empty());
    // shading: 1 to 4 in object mode, per view; the dropdown follows
    t.ch('1');
    assert_eq!(t.shading("view-persp"), Shading::Wire);
    assert_eq!(t.shading("view-top"), Shading::Solid);
    let select = t.ui.find_by_class("view-shading").into_iter().find(|&n| t.ui.context().tree().is_ancestor(t.view("view-persp"), n)).unwrap();
    assert_eq!(rf_widgets::select::value(&t.ui, select), "wire");
    t.ch('4');
    assert_eq!(t.shading("view-persp"), Shading::Xray);
    // Z opens the pie; 2 picks Solid
    t.ch('z');
    t.ch('2');
    assert_eq!(t.shading("view-persp"), Shading::Solid);
    // the camera: a middle drag orbits, Shift pans, the wheel zooms, Alt+7 is the top
    let before = t.cam("view-persp");
    t.drag(cube, (cube.0 + 80.0, cube.1 + 30.0), PointerButton::Middle, NONE);
    let orbited = t.cam("view-persp");
    assert!(orbited.yaw != before.yaw && orbited.pitch != before.pitch && orbited.target == before.target);
    t.drag(cube, (cube.0 + 40.0, cube.1), PointerButton::Middle, SHIFT);
    assert!(t.cam("view-persp").target != before.target);
    t.move_to(cube);
    t.input(Input::Wheel { dx: 0.0, dy: 80.0 });
    assert!(t.cam("view-persp").distance < before.distance);
    t.key(Key::Char('7'), ALT);
    let top = t.cam("view-persp");
    assert!(top.ortho && (top.pitch - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    // F shows the selection again
    t.ch('a');
    t.ch('f');
    assert!(t.cam("view-persp").distance > 1.0);
    assert!(t.ui.take_warnings().is_empty(), "{:?}", t.ui.take_warnings());
}

#[test]
fn the_outliner_and_the_properties_panel_edit_the_scene() {
    let mut doc = Doc::new();
    let child = Object::with_mesh("Child", mesh::primitives::cube(1.0));
    let root = doc.state.scene.roots()[0];
    doc.state.scene.add(child, Some(root));
    let mut t = T::with(doc);
    assert_eq!(t.outliner_labels(), ["Cube", "  Child"]);
    // Add > UV Sphere: a new row, selected, one undo step
    t.choose("add.sphere");
    assert_eq!(t.outliner_labels(), ["Cube", "  Child", "Sphere"]);
    assert_eq!(t.undo_item().as_deref(), Some("Undo Add Object"));
    // X over a view deletes it
    let cube = t.at("view-persp", CUBE);
    t.move_to(cube);
    t.ch('x');
    assert_eq!(t.outliner_labels(), ["Cube", "  Child"]);
    // the Properties panel shows the active object's transform
    t.click(cube, NONE);
    let grid = modeler::properties_node(&t.ui);
    let location = t.widgets.property_grid(grid).unwrap().value("location").cloned();
    assert_eq!(location, Some(renderfi::schema::PropValue::Vec3([0.0, 1.0, 0.0])));
    let verts = t.widgets.property_grid(grid).unwrap().value("verts").cloned();
    assert_eq!(verts, Some(renderfi::schema::PropValue::Text("8".into())));
    // a moved cube shows its new place there
    t.ch('g');
    t.ch('y');
    t.ch('2');
    t.key(Key::Enter, NONE);
    let location = t.widgets.property_grid(grid).unwrap().value("location").cloned();
    assert_eq!(location, Some(renderfi::schema::PropValue::Vec3([0.0, 3.0, 0.0])));
}

#[test]
fn keyframes_move_the_cube_when_the_playhead_moves() {
    let mut t = T::new();
    let cube = t.at("view-persp", CUBE);
    t.move_to(cube);
    // a key at frame 0, move, a key at frame 21
    t.ch('k');
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 21.0);
    t.ch('g');
    t.ch('x');
    t.ch('4');
    t.key(Key::Enter, NONE);
    t.ch('k');
    assert_eq!(t.scene.tracks.len(), 1);
    assert_eq!(t.scene.tracks[0].properties[0].keys().len(), 2);
    // half way the cube is half way (the keys are linear or eased: between)
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 11.0);
    let x = t.cube_position().x;
    assert!(x > 0.5 && x < 3.5, "{x}");
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 0.0);
    assert!((t.cube_position() - CUBE).length() < 1e-5);
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 21.0);
    assert!((t.cube_position() - Vec3::new(4.0, 1.0, 0.0)).length() < 1e-5);
}

/// The whole window for the eye: `cargo test -p modeler pictures -- --ignored`
/// writes out/modeler/*.png.
#[test]
#[ignore]
fn pictures() {
    let mut doc = Doc::new();
    doc.state.scene.cursor = Vec3::new(3.0, 1.0, -2.0);
    doc.add(doc::Primitive::Torus);
    doc.state.scene.cursor = Vec3::new(-3.0, 1.0, -1.0);
    doc.add(doc::Primitive::Sphere);
    doc.state.scene.cursor = Vec3::ZERO;
    doc.outbox.clear();
    let mut t = T::with(doc);
    let cube = t.at("view-persp", CUBE);
    t.click(cube, NONE);
    for (view, key) in [("view-top", '1'), ("view-front", '3'), ("view-right", '4')] {
        let p = t.at(view, CUBE);
        t.move_to(p);
        t.ch(key);
    }
    t.move_to(cube);
    t.png("object-mode");
    t.key(Key::Tab, NONE);
    t.ch('3');
    let top = t.at("view-persp", Vec3::new(0.0, 2.0, 0.0));
    t.click(top, NONE);
    t.ch('e');
    t.ch('1');
    t.key(Key::Enter, NONE);
    t.choose("tool.rotate");
    t.png("edit-mode");
    t.ch('z');
    t.png("pie");
    // the glTF sample: textures in the Material view, the animation in
    // the timeline, then the Materials tab
    let mut t = rigged();
    for view in ["view-persp", "view-front"] {
        let node = t.view(view);
        t.ui.set(node, "shading", "material").unwrap();
    }
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 18.0);
    let body = t.at("view-persp", Vec3::new(0.0, 1.0, 0.0));
    t.click(body, NONE);
    t.png("gltf-animation");
    // the tab next to Timeline (the dock switches tabs)
    let node = modeler::dock_node(&t.ui);
    let mut dock = rf_widgets::dock::Dock::attach(&mut t.ui, node).unwrap();
    t.frame();
    for input in [Input::PointerMove { x: 108.0, y: 617.0 }, Input::PointerDown { x: 108.0, y: 617.0, button: PointerButton::Primary, mods: NONE }, Input::PointerUp { x: 108.0, y: 617.0, button: PointerButton::Primary }] {
        for a in t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, input) {
            dock.handle(&mut t.ui, &a);
        }
        dock.frame(&mut t.ui);
        t.frame();
    }
    t.png("materials");
}

/// Picking on the GPU (an id picture, read back) and on the CPU (a ray
/// against the BVH) say the same: objects in object mode, faces in edit
/// mode. Skipped on machines without a GPU that can read pixels back.
#[cfg(target_os = "linux")]
#[test]
fn the_id_picture_on_the_gpu_picks_what_the_ray_cast_picks() {
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let mut doc = Doc::new();
    doc.state.scene.cursor = Vec3::new(2.5, 1.0, -2.0);
    doc.add(doc::Primitive::Torus);
    doc.state.scene.cursor = Vec3::new(-2.5, 1.0, -1.0);
    doc.add(doc::Primitive::Sphere);
    let mut t = T::with(doc);
    let node = t.view("view-persp");
    let (size, cam) = t.ui.with_native::<Viewport, _>(node, |v, cx| (cx.size(), v.cam)).unwrap();
    let (w, h) = (size.width as u32, size.height as u32);
    let (view, projection) = cam.matrices(w as f32 / h as f32);
    let pick_view = mesh::pick::View::new(projection * view, w as f32, h as f32);
    for edit in [false, true] {
        if edit {
            // the cube: its faces are large on screen
            let mut d = t.doc();
            let cube = d.scene().roots()[0];
            d.state.scene.select(cube, false);
            d.set_mode(Mode::Edit);
            d.set_elem(SelectMode::Face);
        }
        let (scene, map) = t.doc().id_scene(view.0, projection.0).unwrap();
        gpu.create_target("ids", w, h).unwrap();
        gpu.set_target_scene("ids", scene);
        let Some(ticket) = gpu.request_target_pixels("ids", [0, 0, w, h]) else {
            eprintln!("SKIPPED: this GPU backend cannot read pixels back");
            return;
        };
        // the answer comes with a frame; nothing waits for it
        let mut pixels = Vec::new();
        for _ in 0..20 {
            let (list, fonts) = t.ui.prepare_frame(W, H);
            gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).unwrap();
            if let Some(read) = gpu.take_target_pixels().into_iter().find(|r| r.ticket == ticket) {
                pixels = read.pixels;
                break;
            }
        }
        assert_eq!(pixels.len(), (w * h) as usize, "the read arrived");
        let (mut checked, mut hits) = (0, 0);
        for y in (2..h - 2).step_by(5) {
            for x in (2..w - 2).step_by(5) {
                let at = |dx: i32, dy: i32| pixels[((y as i32 + dy) as u32 * w + (x as i32 + dx) as u32) as usize];
                // on the border between two ids the two rasterizers may differ by a pixel
                if (-1..=1).any(|dy| (-1..=1).any(|dx| at(dx, dy) != at(0, 0))) {
                    continue;
                }
                let on_gpu = map.hover(at(0, 0));
                let on_cpu = t.doc().pick(&pick_view, x as f32 + 0.5, y as f32 + 0.5, false);
                assert_eq!(on_gpu, on_cpu, "at {x}, {y} (edit mode: {edit})");
                checked += 1;
                hits += (on_gpu != crate::doc::Hover::None) as usize;
            }
        }
        assert!(checked > 2000 && hits > 100, "{checked} points, {hits} on an object");
    }
}

/// Numbers for docs/DESIGN.md: a scene of about 100 000 triangles on the
/// GPU. `cargo test --release -p modeler numbers -- --ignored --nocapture`
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn numbers() {
    use renderfi::time::Instant;
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut doc = Doc::new();
    doc.state.scene.cursor = Vec3::new(0.0, 1.0, 0.0);
    let dense = doc.add(doc::Primitive::Dense);
    let tris = doc.scene().get(dense).unwrap().mesh.as_ref().unwrap().stats().tris;
    // larger than the cube, so all of it shows
    doc.state.scene.get_mut(dense).unwrap().transform.scale = Vec3::splat(2.2);
    doc.outbox.clear();
    let mut t = T::with(doc);
    let node = t.view("view-persp");
    // one frame as the app draws it: the views that changed, then the UI
    let frame = |t: &mut T, gpu: &mut rf_app::GpuRenderer| {
        let t0 = Instant::now();
        t.app.views.pick(&mut t.ui, 1.0, gpu);
        t.app.views.update(&mut t.ui, 1.0, Some(&mut *gpu));
        let (list, fonts) = t.ui.prepare_frame(W, H);
        gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).unwrap();
        t0.elapsed().as_secs_f64() * 1e3
    };
    for _ in 0..5 {
        frame(&mut t, &mut gpu); // uploads
    }
    for (name, key) in [("solid", '2'), ("material", '3'), ("wireframe", '1'), ("x-ray", '4')] {
        let p = t.at("view-persp", CUBE);
        t.move_to(p);
        t.ch(key);
        frame(&mut t, &mut gpu);
        let times = (0..120)
            .map(|_| {
                t.ui.with_native::<Viewport, _>(node, |v, cx| v.touch_orbit(cx, 3.0, 1.0));
                frame(&mut t, &mut gpu)
            })
            .collect();
        let ms = median(times);
        eprintln!("orbit, {tris} triangles, {name}: {ms:.2} ms per frame ({:.0} fps), 1600x1000 window, one view redrawn", 1000.0 / ms);
    }
    t.ch('2');
    // a gizmo drag of the dense object: frames, and how much layout ran
    let (from, to) = (t.at("view-front", CUBE + Vec3::X * 0.6), t.at("view-front", CUBE + Vec3::X * 2.6));
    t.move_to(from);
    t.press(from, PointerButton::Primary, NONE);
    let mut relayout = 0;
    let times = (1..=60)
        .map(|i| {
            let f = i as f32 / 60.0;
            t.input(Input::PointerMove { x: from.0 + (to.0 - from.0) * f, y: from.1 + (to.1 - from.1) * f });
            relayout += t.ui.stats().relayout as usize;
            frame(&mut t, &mut gpu)
        })
        .collect();
    t.release(to, PointerButton::Primary);
    eprintln!("gizmo drag of the object (all four views redrawn): {:.2} ms per frame, nodes laid out again during the drag: {relayout}", median(times));
    // picking on the CPU
    let view = {
        let (size, cam) = t.ui.with_native::<Viewport, _>(node, |v, cx| (cx.size(), v.cam)).unwrap();
        let (v, p) = cam.matrices(size.width / size.height);
        mesh::pick::View::new(p * v, size.width, size.height)
    };
    let t0 = Instant::now();
    t.doc().bvh(dense);
    eprintln!("BVH of {tris} triangles: {:.1} ms (once per mesh change, at the first pick)", t0.elapsed().as_secs_f64() * 1e3);
    let time = |t: &mut T, n: usize, xray: bool| {
        let t0 = Instant::now();
        for i in 0..n {
            std::hint::black_box(t.doc().pick(&view, 200.0 + (i % 200) as f32, 100.0 + (i % 90) as f32, xray));
        }
        t0.elapsed().as_secs_f64() * 1e6 / n as f64
    };
    eprintln!("pick an object (ray against the BVH): {:.2} us", time(&mut t, 2000, false));
    {
        let mut d = t.doc();
        d.state.scene.select(dense, false);
        d.set_mode(Mode::Edit);
    }
    for (name, elem) in [("vertex", SelectMode::Vert), ("edge", SelectMode::Edge), ("face", SelectMode::Face)] {
        t.doc().set_elem(elem);
        eprintln!("pick a {name} of {tris} triangles: {:.1} us", time(&mut t, 200, false));
    }
    // edit mode overlays: every edge and a dot for every vertex
    t.doc().set_elem(SelectMode::Vert);
    let verts = t.doc().scene().get(dense).unwrap().mesh.as_ref().unwrap().vertex_count();
    for _ in 0..3 {
        frame(&mut t, &mut gpu);
    }
    let times = (0..120)
        .map(|_| {
            t.ui.with_native::<Viewport, _>(node, |v, cx| v.touch_orbit(cx, 3.0, 1.0));
            frame(&mut t, &mut gpu)
        })
        .collect();
    let ms = median(times);
    eprintln!("orbit in edit mode, {verts} vertex dots and all edges as lines: {ms:.2} ms per frame ({:.0} fps)", 1000.0 / ms);
    // the hover pick on the GPU: from the request to the answer
    // (the drag above moved the dense sphere: point at where it is now)
    let center = t.doc().scene().world_matrix(dense).transform_point(Vec3::ZERO);
    let p = t.at("view-persp", center);
    t.doc().set_elem(SelectMode::Face);
    let mut frames = Vec::new();
    let mut micros = Vec::new();
    for i in 0..40 {
        t.move_to((p.0 + 1.0 + (i % 7) as f32, p.1 + 1.0 + (i % 5) as f32));
        let t0 = Instant::now();
        t.app.views.pick(&mut t.ui, 1.0, &mut gpu); // sends the read
        // the frame that carries the read
        let (list, fonts) = t.ui.prepare_frame(W, H);
        gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).unwrap();
        // ask for the answer as a later frame would (here: at once, again and again)
        let mut n = 0;
        while t.doc().hover == crate::doc::Hover::None && n < 2000 {
            std::thread::sleep(std::time::Duration::from_micros(20));
            t.app.views.pick(&mut t.ui, 1.0, &mut gpu);
            n += 1;
        }
        assert!(n < 2000, "the answer never came");
        frames.push(n as f64);
        micros.push(t0.elapsed().as_secs_f64() * 1e6);
        t.doc().set_hover(crate::doc::Hover::None);
    }
    eprintln!("hover pick on the GPU (id picture, one pixel read back): the answer is there {:.0} us after the request (the frame's own work is in it; asked {:.0} time(s)); nothing waits", median(micros), median(frames));
}

/// Dock splitters dragged back and forth with the CPU renderer on all
/// cores: every frame the panels and the four 3D views get new sizes, the
/// views are drawn by soft3d (4x MSAA) and the window by fatmap. This is
/// what crashed on Windows (heap corruption: `Soft3d::resize` freed buffers
/// that fatmap still wrote to). A build of fatmap with an address sanitizer
/// shows a problem of this kind at the first frame that has it.
#[test]
fn a_splitter_drag_with_the_cpu_renderer() {
    use rf_widgets::dock::Dock;
    const SCALE: f32 = 1.5;
    let mut t = T::new();
    let dock_node = modeler::dock_node(&t.ui);
    let mut dock = Dock::attach(&mut t.ui, dock_node).expect("dock");
    let mut surface = rf_render::Surface::new((W * SCALE) as u32, (H * SCALE) as u32);
    // all cores, as an app's window has
    let mut renderer = rf_render::FatmapRenderer::new(0);
    let mut sizes = std::collections::HashSet::new();
    let mut frames = 0;
    let mut send = |t: &mut T, e: Input| {
        let actions = t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, e);
        for a in actions {
            if !dock.handle(&mut t.ui, &a) {
                t.app.handle(&mut t.ui, &mut t.widgets, &mut t.timeline, &mut t.scene, &a);
            }
        }
        // a frame as main() draws it without a GPU
        t.ui.update(W, H);
        t.app.views.update(&mut t.ui, SCALE, None::<&mut rf_app::GpuRenderer>);
        t.widgets.frame(&mut t.ui);
        t.timeline.frame(&mut t.ui, &t.widgets, &mut t.scene);
        dock.frame(&mut t.ui);
        t.ui.set_pixel_scale(SCALE);
        let (list, fonts) = t.ui.prepare_frame(W, H);
        renderer.render(list, fonts, &mut surface, SCALE, 0xFF00_0000);
        frames += 1;
        let view = t.ui.find("view-persp").unwrap();
        let r = t.ui.layout(view).unwrap().rect;
        sizes.insert(((r.width * SCALE).round() as u32, (r.height * SCALE).round() as u32));
    };
    // every splitter on screen, dragged far both ways in small steps
    let splitters: Vec<NodeId> = {
        let ctx = t.ui.context();
        let handle = ctx.registry().find(ctx.intern("dock-handle")).unwrap();
        ctx.tree()
            .iter()
            .filter(|n| n.ty == handle && t.ui.layout(n.id).is_some_and(|l| l.rect.width > 0.0 && l.rect.height > 0.0))
            .map(|n| n.id)
            .collect()
    };
    assert!(splitters.len() >= 2, "the modeler has splitters: {}", splitters.len());
    let mods = Modifiers::default();
    for (i, &s) in splitters.iter().enumerate() {
        let Some(r) = t.ui.layout(s).map(|l| l.rect) else { continue };
        let from = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        send(&mut t, Input::PointerMove { x: from.0, y: from.1 });
        send(&mut t, Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods });
        let mut at = from;
        for step in 0..=48 {
            // out and back, a different distance for each splitter
            let d = ((step as f32 / 48.0) * std::f32::consts::TAU).sin() * (120.0 + 40.0 * i as f32);
            at = (from.0 + d, from.1 + d * 0.7);
            send(&mut t, Input::PointerMove { x: at.0, y: at.1 });
        }
        send(&mut t, Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
    }
    assert!(frames > 100);
    assert!(sizes.len() > 20, "the 3D view changed size while dragging: {} sizes", sizes.len());
}

// ---- parts: what tools see inside a 3D view ----------------------------------------------

fn inside(inner: &renderfi::Rect, outer: &renderfi::Rect) -> bool {
    const E: f32 = 0.5;
    inner.width > 0.0 && inner.height > 0.0 && inner.x >= outer.x - E && inner.y >= outer.y - E && inner.x + inner.width <= outer.x + outer.width + E && inner.y + inner.height <= outer.y + outer.height + E
}

fn middle(r: &renderfi::Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn find<'a>(parts: &'a [renderfi::Region], path: &str) -> &'a renderfi::Region {
    renderfi::Region::find(parts, path).unwrap_or_else(|| panic!("no {path} in\n{}", renderfi::regions::regions_text(parts)))
}

#[test]
fn no_view_is_inspected_while_no_tool_asks() {
    let mut t = T::new();
    for i in 0..30 {
        t.move_to((400.0 + i as f32 * 3.0, 300.0));
        t.frame();
        let _ = t.ui.prepare_frame(W, H);
    }
    for id in ["view-persp", "view-top", "view-front", "view-right"] {
        let node = t.view(id);
        assert_eq!(t.ui.native_stats(node).unwrap().inspects, 0, "{id}");
    }
}

#[test]
fn a_pick_in_a_view_gets_the_widgets_of_its_title_and_its_objects() {
    let t = T::new();
    let node = t.view("view-persp");
    let parts = t.ui.regions(node).unwrap();
    // on the view's picture: the deepest part there (the cube, or the gizmo on it)
    let cube_path = format!("object:{}", t.doc().scene().roots()[0].0);
    let (x, y) = middle(&find(&parts, &cube_path).rect);
    let deepest = t.ui.region_at(node, x, y).unwrap();
    assert_eq!(t.ui.pick_at(x, y), Some(renderfi::Picked::Region(node, deepest)));
    // the shading dropdown of the title is a real node over the picture
    let select = t.ui.find_by_class("view-shading").into_iter().find(|&n| t.ui.context().tree().is_ancestor(node, n)).unwrap();
    let r = t.ui.screen_rect(select).unwrap();
    match t.ui.pick_at(r.x + r.width / 2.0, r.y + r.height / 2.0) {
        Some(renderfi::Picked::Node(n)) => assert!(t.ui.context().tree().is_ancestor(select, n), "picked {n:?}"),
        other => panic!("picked {other:?}"),
    }
}

#[test]
fn a_view_shows_its_camera_objects_and_gizmo_as_parts() {
    let mut t = T::new();
    // nothing selected: no gizmo
    let floor = t.part("view-persp", 0.08, 0.9);
    t.click(floor, NONE);
    let node = t.view("view-persp");
    let view = t.ui.screen_rect(node).unwrap();
    let parts = t.ui.regions(node).unwrap();
    let cube_path = format!("object:{}", t.doc().scene().roots()[0].0);
    let cube = find(&parts, &cube_path);
    assert_eq!(cube.label, "Cube");
    assert!(!cube.state.selected);
    assert!(inside(&cube.rect, &view), "{:?} in {view:?}", cube.rect);
    assert_eq!(cube.prop("position-y").and_then(|p| p.value.as_f32()), Some(1.0));
    assert!(cube.prop("position-x").unwrap().editable);
    let camera = find(&parts, "camera:0");
    assert!(inside(&camera.rect, &view));
    assert_eq!(camera.prop("projection").unwrap().value.as_str(), Some("perspective"));
    assert!(renderfi::Region::find(&parts, "gizmo:move").is_none());
    // the middle of the cube's box is the cube
    let (x, y) = middle(&cube.rect);
    assert_eq!(t.ui.region_at(node, x, y), Some(cube_path.clone()));
    // the top view is orthographic and says which view it is
    let top = t.ui.regions(t.view("view-top")).unwrap();
    assert_eq!(find(&top, "camera:0").prop("view").unwrap().value.as_str(), Some("top"));

    // select the cube: the move gizmo and its handles, inside the view and the gizmo
    let cube_at = t.at("view-front", CUBE);
    t.click(cube_at, NONE);
    let front = t.view("view-front");
    let fview = t.ui.screen_rect(front).unwrap();
    let parts = t.ui.regions(front).unwrap();
    assert!(find(&parts, &cube_path).state.selected);
    let gizmo = find(&parts, "gizmo:move");
    assert!(inside(&gizmo.rect, &fview));
    let names: Vec<&str> = gizmo.children.iter().map(|h| h.id.as_str()).collect();
    for h in ["x", "y", "center"] {
        assert!(names.contains(&h), "{h} in {names:?}");
    }
    for h in &gizmo.children {
        assert!(h.rect.width >= 0.0 && h.rect.height >= 0.0, "{}", h.id);
        assert!(h.rect.width == 0.0 || h.rect.height == 0.0 || inside(&h.rect, &gizmo.rect), "{} {:?} in {:?}", h.id, h.rect, gizmo.rect);
    }
    // the middle of the x arrow is the x handle, and a drag from there moves along x
    let from = middle(&find(&parts, "gizmo:move/handle:x").rect);
    assert_eq!(t.ui.region_at(front, from.0, from.1).as_deref(), Some("gizmo:move/handle:x"));
    t.drag(from, (from.0 + 80.0, from.1), PointerButton::Primary, NONE);
    let p = t.cube_position();
    assert!(p.x > 0.5 && (p.y - 1.0).abs() < 1e-4, "{p:?}");

    // edit mode: the selected faces as one part with a count
    let top_face = t.at("view-persp", Vec3::new(p.x, 2.0, 0.0));
    t.move_to(top_face);
    t.key(Key::Tab, NONE);
    t.ch('3');
    t.click(top_face, NONE);
    let parts = t.ui.regions(node).unwrap();
    let sel = find(&parts, "selection:face");
    assert_eq!(sel.prop("count").unwrap().value, Value::Int(1));
    assert!(inside(&sel.rect, &view), "{:?}", sel.rect);
}

#[test]
fn a_tool_moves_an_object_and_undo_puts_it_back() {
    let mut t = T::new();
    let node = t.view("view-persp");
    let path = format!("object:{}", t.doc().scene().roots()[0].0);
    t.ui.set_region_property(node, &path, "position-x", Value::Float(3.0)).unwrap();
    t.frame();
    assert!((t.cube_position() - Vec3::new(3.0, 1.0, 0.0)).length() < 1e-5, "{:?}", t.cube_position());
    // the view shows it, and the undo history has the step
    let parts = t.ui.regions(node).unwrap();
    assert_eq!(find(&parts, &path).prop("position-x").unwrap().value.as_f32(), Some(3.0));
    assert_eq!(t.undo_item().as_deref(), Some("Undo Transform"));
    t.move_to((5.0, 5.0)); // not over a view: the menu's shortcut
    t.key(Key::Char('z'), CTRL);
    assert_eq!(t.cube_position(), CUBE);
    assert_eq!(t.undo_item(), None);
    // a wrong value and a read-only property are refused
    assert!(t.ui.set_region_property(node, &path, "position-x", Value::from("far")).is_err());
    assert!(t.ui.set_region_property(node, &path, "mesh", Value::Bool(false)).is_err());
    // hide it: a step too
    t.ui.set_region_property(node, &path, "visible", Value::Bool(false)).unwrap();
    t.frame();
    let id = t.doc().scene().roots()[0];
    assert!(!t.doc().scene().get(id).unwrap().visible);
    assert!(t.undo_item().is_some());
    // the camera: a view along an axis, as the number pad gives
    t.ui.set_region_property(node, "camera:0", "view", Value::from("front")).unwrap();
    let cam = t.cam("view-persp");
    assert!(cam.ortho && cam.yaw == 0.0 && cam.pitch == 0.0, "{cam:?}");
    let parts = t.ui.regions(node).unwrap();
    assert_eq!(find(&parts, "camera:0").prop("view").unwrap().value.as_str(), Some("front"));
}

/// What a frame of the UI costs on the CPU, without the 3D views: an idle
/// frame, and a pointer that moves over the whole window (hover styles,
/// tool tips). `cargo test --release -p modeler frame_costs -- --ignored --nocapture`
#[test]
#[ignore]
fn frame_costs() {
    use renderfi::time::Instant;
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut t = T::new();
    for _ in 0..5 {
        t.frame();
    }
    let idle: Vec<f64> = (0..200)
        .map(|_| {
            let t0 = Instant::now();
            t.frame();
            t0.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    let hover: Vec<f64> = (0..400)
        .map(|i| {
            let (x, y) = ((i % 40) as f32 * W / 40.0 + 3.0, (i / 40) as f32 * H / 10.0 + 5.0);
            let t0 = Instant::now();
            t.input(Input::PointerMove { x, y });
            t0.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    eprintln!("modeler frame costs: idle {:.1} us, pointer move {:.1} us", median(idle), median(hover));
}

#[test]
fn read_only_values_and_the_status_bar_select_and_copy() {
    let mut t = T::new();
    t.ui.set_edit_keys(renderfi::EditKeys::Pc);
    let cube = t.at("view-persp", CUBE);
    t.click(cube, NONE);
    let middle = |ui: &Ui, n: NodeId| {
        let r = ui.screen_rect(n).unwrap();
        (r.x + r.width * 0.5, r.y + r.height * 0.5)
    };
    let copied = |t: &mut T| t.ui.take_clipboard_requests().into_iter().find_map(|r| if let renderfi::ClipboardRequest::Set { clip, primary: false } = r { Some(clip.text) } else { None });
    // the vertex count in the Properties panel: a readonly field, as in a
    // browser it can be selected and copied, not changed
    let verts = t.ui.select("property-grid .prop-input").unwrap().into_iter().find(|&n| t.ui.get(n, "text") == Ok(Value::from("8"))).expect("the vertex count");
    assert_eq!(t.ui.get(verts, "readonly"), Ok(Value::Bool(true)));
    let at = middle(&t.ui, verts);
    t.move_to(at);
    for _ in 0..2 {
        t.press(at, PointerButton::Primary, NONE);
        t.release(at, PointerButton::Primary);
    }
    assert_eq!(t.ui.selected_text().as_deref(), Some("8"));
    t.key(Key::Char('c'), CTRL);
    assert_eq!(copied(&mut t).as_deref(), Some("8"));
    t.input(Input::Text("9".into()));
    assert_eq!(t.ui.get(verts, "text"), Ok(Value::from("8")), "typing does not change it");
    // the status bar: plain text, selected with a drag and copied
    let status = t.ui.select(".statusbar > text").unwrap()[0];
    let shown = t.ui.shown_text(status);
    let r = t.ui.screen_rect(status).unwrap();
    t.drag((r.x + 1.0, r.y + r.height * 0.5), (r.x + r.width - 1.0, r.y + r.height * 0.5), PointerButton::Primary, NONE);
    assert_eq!(t.ui.selected_text().as_deref(), Some(shown.as_str()));
    t.key(Key::Char('c'), CTRL);
    assert_eq!(copied(&mut t), Some(shown));
    // a toolbar button and a menu title do not select
    for sel in [".toolbar button", "menu-bar menu"] {
        let n = t.ui.select(sel).unwrap()[0];
        let r = t.ui.screen_rect(n).unwrap();
        t.drag((r.x + 2.0, r.y + r.height * 0.5), (r.x + r.width - 2.0, r.y + r.height * 0.5), PointerButton::Primary, NONE);
        t.key(Key::Escape, NONE);
        assert!(t.ui.text_selection().is_empty(), "{sel}: {:?}", t.ui.selected_text());
    }
}

#[test]
fn tab_through_the_location_fields_moves_the_cube() {
    let mut t = T::new();
    let cube = t.at("view-persp", CUBE);
    t.click(cube, NONE);
    let grid = modeler::properties_node(&t.ui);
    let loc = t.widgets.property_grid(grid).unwrap().editors("location").to_vec();
    assert_eq!(loc.len(), 3);
    // keys and the text they type, as main() sends them (the text only
    // while a field is edited); the pointer is over the panel, not a view
    fn type_str(t: &mut T, s: &str) {
        for c in s.chars() {
            t.ch(c);
            if t.ui.editing().is_some() {
                t.input(Input::Text(c.to_string()));
            }
        }
    }
    // the number-field that is typed in (its whole text is selected)
    let typing = |t: &T| {
        let editor = t.ui.editing().filter(|&e| t.ui.focused() == Some(e))?;
        let all = t.ui.selection().is_some_and(|(n, a, b)| n == editor && a == 0 && Some(b) == t.ui.get(editor, "text").ok().and_then(|v| v.as_str().map(str::len)));
        t.ui.context().node(editor).and_then(|n| n.parent).filter(|_| all)
    };
    // a click on Location X, a value, then only the keyboard
    let r = t.ui.screen_rect(loc[0]).unwrap();
    t.click((r.x + r.width * 0.5, r.y + r.height * 0.5), NONE);
    assert_eq!(typing(&t), Some(loc[0]));
    type_str(&mut t, "2");
    t.key(Key::Tab, NONE);
    assert_eq!(typing(&t), Some(loc[1]), "Tab: Location Y is typed in at once");
    type_str(&mut t, "3.5");
    t.key(Key::Tab, NONE);
    assert_eq!(typing(&t), Some(loc[2]));
    type_str(&mut t, "-4");
    t.key(Key::Tab, NONE);
    assert_eq!(t.cube_position(), Vec3::new(2.0, 3.5, -4.0));
    assert_eq!(t.undo_item().as_deref(), Some("Undo Transform"));
    // Shift+Tab: back to Z (the field after it was left unchanged)
    t.key(Key::Tab, SHIFT);
    assert_eq!(typing(&t), Some(loc[2]));
    t.key(Key::Tab, SHIFT);
    assert_eq!(typing(&t), Some(loc[1]));
    type_str(&mut t, "1");
    t.key(Key::Enter, NONE);
    assert_eq!(t.cube_position(), Vec3::new(2.0, 1.0, -4.0));
    assert_eq!((t.ui.focused(), t.ui.editing()), (Some(loc[1]), None));
    // a digit on the focused field is the field's, not a shortcut of the app
    assert!(t.widgets.wants_key(&t.ui, &Key::Char('5'), NONE));
    type_str(&mut t, "5");
    assert_eq!(typing(&t), None, "the typed digit took the place of the selected number");
    assert_eq!(t.ui.editing().and_then(|e| t.ui.get(e, "text").ok()), Some(Value::from("5")));
    t.key(Key::Escape, NONE);
    assert_eq!(t.cube_position(), Vec3::new(2.0, 1.0, -4.0), "Escape throws the typed number away");
}

// ---- glTF: textures, materials, animations, skins ----------------------------------

/// The app with the small glTF of mesh::sample (a textured, skinned body,
/// a box, two animations), decoded as File > Open does it.
fn rigged() -> T {
    let mut scene = mesh::gltf::import(&mesh::sample::rigged(), |_| None).unwrap();
    files::decode_textures(&mut scene);
    T::with(Doc::with_scene(scene))
}

fn object(t: &T, name: &str) -> mesh::ObjectId {
    let d = t.doc();
    d.scene().iter().find(|(_, o)| o.name == name).map(|(id, _)| id).unwrap()
}

/// The view `id` drawn on the CPU in `shading`, and where world points
/// are in the picture.
struct Shot {
    pixels: Vec<u32>,
    width: u32,
    camera: rf_render::camera::Camera,
}

impl Shot {
    fn take(t: &mut T, id: &str, shading: Shading) -> Shot {
        let node = t.view(id);
        t.ui.set(node, "shading", shading.name()).unwrap();
        t.frame();
        let doc = t.app.doc.clone();
        let (width, height) = (400u32, 300u32);
        let (scene, camera) = t
            .ui
            .with_native::<Viewport, _>(node, |v, _| {
                let mut d = crate::lock(&doc);
                (v.scene(&mut d, (width, height), 1.0), v.cam.camera(width as f32, height as f32))
            })
            .unwrap();
        let mut soft = rf_render::soft3d::Soft3d::new(width, height);
        soft.render(&scene);
        Shot { pixels: soft.pixels(), width, camera }
    }

    /// The red, green and blue of the pixel where world point `p` is.
    fn rgb(&self, p: Vec3) -> [u32; 3] {
        let s = self.camera.project(p.to_array()).unwrap();
        let px = self.pixels[s[1] as usize * self.width as usize + s[0] as usize];
        [(px >> 16) & 0xFF, (px >> 8) & 0xFF, px & 0xFF]
    }
}

#[test]
fn gltf_textures_show_in_the_material_view() {
    let mut t = rigged();
    // the base color map is the 2x2 PNG (texture 0 is image 1), its UVs
    // scaled by 2 in u (KHR_texture_transform): the left quarter of the
    // body shows the first column, red at the top and blue at the bottom
    let shot = Shot::take(&mut t, "view-front", Shading::Material);
    let [r, g, b] = shot.rgb(Vec3::new(-0.375, 1.5, 0.0));
    // (the material gives off a little light of its own: emissive 0.1)
    assert!(r > g + 80 && r > b + 80, "red: {r} {g} {b}");
    let [r, g, b] = shot.rgb(Vec3::new(-0.375, 0.5, 0.0));
    assert!(b > r + 80 && b > g + 80, "blue: {r} {g} {b}");
    // u 0.375 is the second column: green at the top
    let [r, g, b] = shot.rgb(Vec3::new(-0.125, 1.5, 0.0));
    assert!(g > r + 80 && g > b + 80, "green: {r} {g} {b}");
    // the sampler is used (NEAREST): near the line between the red and
    // the green texel a pixel is one of them, not a mix of both
    let [r, g, _] = shot.rgb(Vec3::new(-0.252, 1.5, 0.0));
    assert!(r.abs_diff(g) > 80, "one texel, not a mix: {r} {g}");
    // an emissive map adds its colors even where little light falls
    let body = object(&t, "Body");
    {
        let mut d = t.doc();
        let m = d.scene().object_material(body).clone();
        let painted = d.scene().materials.iter().position(|x| *x == m).unwrap();
        let map = m.base_map;
        d.edit("undo.material", |d| {
            let mat = &mut d.state.scene.materials[painted];
            mat.base_color = [0.0, 0.0, 0.0, 1.0];
            mat.emissive = [1.0; 3];
            mat.emissive_map = map;
        });
    }
    let glow = Shot::take(&mut t, "view-front", Shading::Material);
    let [r, g, b] = glow.rgb(Vec3::new(-0.375, 0.5, 0.0));
    assert!(b > 200 && r < 40 && g < 40, "blue light: {r} {g} {b}");
    // the Solid mode has no textures: one gray
    let solid = Shot::take(&mut t, "view-front", Shading::Solid);
    let [r, g, b] = solid.rgb(Vec3::new(-0.375, 1.5, 0.0));
    assert!(r.abs_diff(g) < 12 && g.abs_diff(b) < 20, "gray: {r} {g} {b}");
}

#[test]
fn a_file_with_pictures_switches_solid_views_to_material() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/modeler-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rigged.glb");
    std::fs::write(&path, mesh::sample::rigged()).unwrap();
    let mut t = T::new();
    assert_eq!(t.shading("view-persp"), Shading::Solid);
    t.app.loader.open(&mut t.ui, &path, false);
    for _ in 0..200 {
        t.frame();
        if !t.app.loader.is_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(t.doc().scene().materials.len(), 2);
    assert_eq!(t.shading("view-persp"), Shading::Material);
    // the animation bar lists the file's animations
    let select = t.ui.find("anim-select").unwrap();
    assert_eq!(rf_widgets::select::options(&t.ui, select).len(), 2);
    assert_eq!(rf_widgets::select::value(&t.ui, select), "0");
}

#[test]
fn gltf_animations_play_on_the_timeline_and_skins_bend_the_body() {
    let mut t = rigged();
    let (body, boxed, tip) = (object(&t, "Body"), object(&t, "Box"), object(&t, "Tip"));
    // Wave: one layer per animated object, keys at their frames (24 fps)
    let names: Vec<&str> = t.scene.tracks.iter().map(|tr| tr.name.as_str()).collect();
    assert_eq!(names, ["Tip", "Box"]);
    let rotation = &t.scene.tracks[0].properties[1];
    assert_eq!(rotation.keys().iter().map(|k| k.time).collect::<Vec<_>>(), [0.0, 24.0]);
    assert_eq!(t.scene.tracks[1].properties[0].keys()[0].interp_out, timeline::Interp::Hold);
    assert_eq!(t.scene.work_area, (0.0, 24.0));
    // half way: the tip turned an eighth, the box has not jumped (STEP)
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 12.0);
    {
        let d = t.doc();
        let q = d.scene().get(tip).unwrap().transform.rotation;
        assert!((q.z - (std::f32::consts::PI / 8.0).sin()).abs() < 1e-4, "{q:?}");
        assert_eq!(d.scene().get(boxed).unwrap().transform.translation, Vec3::new(3.0, 0.0, 0.0));
    }
    // at 1 s the box is up and the top of the body swings to -x: the
    // views draw the bent mesh
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 24.0);
    assert_eq!(t.doc().scene().get(boxed).unwrap().transform.translation, Vec3::new(3.0, 2.0, 0.0));
    let solid = t.doc().with_parts(body, |p| p.solid.clone()).unwrap();
    assert!(solid.positions.iter().any(|p| Vec3::from(*p).distance(Vec3::new(-1.0, 0.5, 0.0)) < 1e-4), "the bent top");
    let wire = t.doc().with_parts(body, |p| p.wire.clone()).unwrap();
    assert!(Vec3::from(wire.positions[4]).distance(Vec3::new(-1.0, 0.5, 0.0)) < 1e-4);
    // the pixels show it: the bent top is where the body was not
    let shot = Shot::take(&mut t, "view-front", Shading::Solid);
    let [r, g, b] = shot.rgb(Vec3::new(-0.8, 0.6, 0.0));
    let empty = Shot::take(&mut t, "view-front", Shading::Wire);
    assert_ne!([r, g, b], empty.rgb(Vec3::new(-0.8, 0.6, 0.0)), "the bent body covers this point");

    // the other animation: Grow scales the box on a cubic curve
    let select = t.ui.find("anim-select").unwrap();
    rf_widgets::select::set_value(&mut t.ui, select, "1").unwrap();
    t.actions(vec![renderfi::Action { name: "anim.select".into(), event: "change", node: select, target: select, ..Default::default() }]);
    assert_eq!(t.doc().scene().active_animation, Some(1));
    assert_eq!(t.scene.tracks.len(), 1);
    assert_eq!(t.scene.tracks[0].properties[2].keys()[0].interp_out, timeline::Interp::Bezier);
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 24.0);
    assert!(t.doc().scene().get(boxed).unwrap().transform.scale.distance(Vec3::splat(2.0)) < 1e-4);
    // the graph shows the curve that plays
    let shown = t.scene.tracks[0].properties[2].evaluate(12.0)[0];
    let played = t.doc().scene().animations[1].channels[0].sample(0.5).unwrap()[0];
    assert!((shown as f32 - played).abs() < 1e-3, "{shown} vs {played}");
    // choosing an animation is one undo step
    t.choose("edit.undo");
    assert_eq!(t.doc().scene().active_animation, Some(0));
    assert_eq!(t.scene.tracks.len(), 2);
}

#[test]
fn a_timeline_edit_goes_into_the_animation_and_undo_takes_it_back() {
    let mut t = rigged();
    let boxed = object(&t, "Box");
    // the box's location keys: make them linear in the timeline
    for k in t.scene.tracks[1].properties[0].keys_mut() {
        k.selected = true;
    }
    let node = t.timeline.node();
    let a = renderfi::Action { name: "timeline:interp-linear".into(), event: "click", node, target: node, ..Default::default() };
    assert!(t.timeline.handle(&mut t.ui, &mut t.widgets, &mut t.scene, &a));
    t.actions(Vec::new());
    let y = |t: &mut T, frame: f64| {
        t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, frame);
        t.doc().scene().get(boxed).unwrap().transform.translation.y
    };
    assert!((y(&mut t, 12.0) - 1.0).abs() < 1e-4, "linear now");
    let channel = t.doc().scene().animations[0].channels.iter().find(|c| c.target == mesh::animation::Target::Object(boxed)).cloned().unwrap();
    assert_eq!(channel.keys[0].interp, mesh::animation::Interp::Linear);
    t.choose("edit.undo");
    assert!(y(&mut t, 12.0).abs() < 1e-4, "a step again");
    t.choose("edit.redo");
    assert!((y(&mut t, 12.0) - 1.0).abs() < 1e-4);
}

#[test]
fn new_animations_keys_and_playback() {
    let mut t = T::new();
    assert!(t.doc().scene().animations.is_empty());
    t.choose("anim.new");
    assert_eq!(t.doc().scene().animations[0].name, "Action");
    t.choose("anim.new");
    assert_eq!(t.doc().scene().animations[1].name, "Action.001");
    assert_eq!(t.doc().scene().active_animation, Some(1));
    t.choose("anim.delete");
    assert_eq!(t.doc().scene().animations.len(), 1);
    // I in object mode keys the selected cube at the playhead
    let cube = t.at("view-persp", CUBE);
    t.move_to(cube);
    t.ch('i');
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 24.0);
    t.ch('g');
    t.ch('y');
    t.ch('2');
    t.key(Key::Enter, NONE);
    t.ch('i');
    assert_eq!(t.scene.tracks.len(), 1);
    assert_eq!(t.scene.tracks[0].properties[0].keys().len(), 2);
    // play in real time: half a second in, at 24 fps
    t.app.playing = Some((renderfi::time::Instant::now() - std::time::Duration::from_millis(500), 0.0));
    t.app.play(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene);
    let frame = t.scene.playhead;
    assert!((12.0..14.0).contains(&frame), "{frame}");
    assert!(t.cube_position().y > 1.5 && t.cube_position().y < 2.5);
    // double speed; past the end of the range it loops
    t.app.speed = 2.0;
    t.app.playing = Some((renderfi::time::Instant::now() - std::time::Duration::from_millis(700), 0.0));
    t.app.play(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene);
    let range = t.scene.work_area;
    assert!(t.scene.playhead >= range.0 && t.scene.playhead <= range.1);
    t.choose("anim.stop");
    assert!(t.app.playing.is_none());
    assert_eq!(t.scene.playhead, range.0);
    // rename
    let name = t.ui.find("anim-name").unwrap();
    t.ui.set(name, atoms::TEXT, "Jump").unwrap();
    t.actions(vec![renderfi::Action { name: "anim.rename".into(), event: "change", node: name, target: name, ..Default::default() }]);
    assert_eq!(t.doc().scene().animations[0].name, "Jump");
}

#[test]
fn the_materials_panel_edits_materials_and_undo_puts_them_back() {
    let mut t = T::new();
    assert_eq!(t.doc().scene().materials.len(), 1);
    t.choose("mat.new");
    let cube = t.doc().scene().roots()[0];
    assert_eq!(t.doc().scene().materials.len(), 2);
    assert_eq!(t.doc().scene().get(cube).unwrap().material, Some(1), "the new material is the selection's");
    assert_eq!(t.app.materials.current, Some(1));
    // a value of the editor
    let grid = t.ui.find("mat-props").unwrap();
    assert!(t.widgets.paste_property(&mut t.ui, grid, "roughness", "0.9"));
    let sent = t.widgets.take_actions();
    t.actions(sent);
    assert_eq!(t.doc().scene().materials[1].roughness, 0.9);
    t.choose("edit.undo");
    assert_eq!(t.doc().scene().materials[1].roughness, 0.5);
    assert!(t.widgets.paste_property(&mut t.ui, grid, "alpha-mode", "blend"));
    let sent = t.widgets.take_actions();
    t.actions(sent);
    assert_eq!(t.doc().scene().materials[1].alpha, mesh::AlphaMode::Blend);
    // the list: two rows, the current one marked
    let rows = t.ui.find_by_class("mat-row");
    assert_eq!(rows.len(), 2);
    // assign the first material again
    let first = rows[0];
    let a = renderfi::Action { name: "mat.pick.0".into(), event: "click", node: first, target: first, ..Default::default() };
    t.actions(vec![a]);
    assert_eq!(t.app.materials.current, Some(0));
    t.choose("mat.assign");
    assert_eq!(t.doc().scene().get(cube).unwrap().material, Some(0));
    // an image dropped on the base color map
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/modeler-test");
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("checker.png");
    let bytes = mesh::sample::png_2x2();
    std::fs::write(&png, bytes).unwrap();
    let map = t.ui.find_by_class("mat-map")[0];
    let drop = renderfi::Action { name: "mat.drop.base".into(), event: "drop", node: map, target: map, payload: renderfi::Value::from(png.to_string_lossy().to_string()), ..Default::default() };
    t.actions(vec![drop]);
    for _ in 0..200 {
        t.frame();
        if !t.app.loader.is_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let image = t.doc().scene().materials[0].base_map.map(|m| m.image);
    let image = image.expect("the map has the image");
    assert_eq!(t.doc().scene().textures[image].width, 2);
    let label = t.ui.find("map-file-base").unwrap();
    assert_eq!(t.ui.shown_text(label), "checker.png");
    // the cube shows it in the Material view
    t.choose("mat.clear.base");
    assert!(t.doc().scene().materials[0].base_map.is_none());
    t.choose("edit.undo");
    assert!(t.doc().scene().materials[0].base_map.is_some());
    // delete the second material: nothing uses it
    let rows = t.ui.find_by_class("mat-row");
    let a = renderfi::Action { name: "mat.pick.1".into(), event: "click", node: rows[1], target: rows[1], ..Default::default() };
    t.actions(vec![a]);
    t.choose("mat.delete");
    assert_eq!(t.doc().scene().materials.len(), 1);
    t.choose("edit.undo");
    assert_eq!(t.doc().scene().materials.len(), 2);
}

/// A UI with everything the modeler registers.
struct Registered {
    ui: Ui,
    _modeler: modeler::Modeler,
}

impl std::ops::Deref for Registered {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl std::ops::DerefMut for Registered {
    fn deref_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

/// The checklist of native widgets (`rf_testkit::check_native_widgets`)
/// for the 3D view and for the native widgets of the crates the modeler
/// uses, with the modeler's stylesheet: Tab, the focus ring, disabled,
/// `user-select`, copy, the cursor and the screen reader's name.
#[test]
fn every_native_widget_of_the_modeler_keeps_the_rules() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        viewport::register(&mut ui, Doc::new().shared());
        files::Loader::install(&mut ui);
        let modeler = modeler::open(&mut ui, "dark", "en");
        Registered { ui, _modeler: modeler }
    };
    let mut cases = rf_testkit::widget_cases();
    cases.push(NativeCase::new("viewport-3d").markup(r#"<viewport-3d id="w" view="persp" style="width: 320; height: 200"/>"#));
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

// ---- frame all and the frame rate ----------------------------------------------------

/// Every corner of the box around all visible objects is inside every 3D view.
fn assert_all_in_view(t: &mut T) {
    let b = t.doc().frame_all_bounds();
    assert!(!b.is_empty());
    for node in crate::views::Views::nodes(&t.ui) {
        let r = t.ui.screen_rect(node).unwrap();
        let cam = t.ui.with_native::<Viewport, _>(node, |v, _| v.cam).unwrap().camera(r.width, r.height);
        for i in 0..8 {
            let p = Vec3::new(if i & 1 == 0 { b.min.x } else { b.max.x }, if i & 2 == 0 { b.min.y } else { b.max.y }, if i & 4 == 0 { b.min.z } else { b.max.z });
            let s = cam.project(p.to_array()).unwrap();
            assert!(s[0] >= 0.0 && s[0] <= r.width && s[1] >= 0.0 && s[1] <= r.height, "{p:?} at {s:?} in {}x{}", r.width, r.height);
        }
    }
}

#[test]
fn opening_a_file_frames_all_views_and_home_does_it_again() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/modeler-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rigged-frame.glb");
    std::fs::write(&path, mesh::sample::rigged()).unwrap();
    let mut t = T::new();
    // an empty scene keeps the default view
    t.doc().edit("undo.delete", |d| d.state.scene = mesh::Scene::new());
    let before = t.cam("view-persp");
    t.choose("view.frame-all");
    assert_eq!(t.cam("view-persp"), before);
    t.app.loader.open(&mut t.ui, &path, false);
    for _ in 0..200 {
        t.frame();
        if !t.app.loader.is_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_ne!(t.cam("view-persp").distance, before.distance);
    assert_all_in_view(&mut t);
    // framing is not an undo step: the one step is the opening
    assert_eq!(t.undo_item().as_deref(), Some("Undo Open File"));
    // a huge object far away: Home (key, pointer over a view) and
    // View > Frame All show it with the rest
    let big = t.doc().add(doc::Primitive::Cube);
    t.doc().edit("undo.move", |d| {
        let o = d.state.scene.get_mut(big).unwrap();
        o.transform.translation = Vec3::new(900.0, 40.0, -700.0);
        o.transform.scale = Vec3::splat(300.0);
    });
    t.frame();
    for id in ["view-persp", "view-top", "view-front", "view-right"] {
        let node = t.view(id);
        let r = t.ui.screen_rect(node).unwrap();
        t.move_to((r.x + r.width * 0.5, r.y + r.height * 0.5));
        t.key(Key::Home, NONE);
    }
    assert_all_in_view(&mut t);
    // the menu item works on the active view; hidden objects do not count
    t.doc().edit("undo.hide", |d| d.state.scene.get_mut(big).unwrap().visible = false);
    let node = t.view("view-persp");
    t.app.active_view = Some(node);
    t.move_to((0.0, 0.0));
    t.choose("view.frame-all");
    let cam = t.cam("view-persp");
    assert!(cam.distance < 100.0, "the far cube is hidden: {}", cam.distance);
}

fn set_fps_field(t: &mut T, id: &str, value: &str) {
    let n = t.ui.find(id).unwrap();
    let name = if id == "anim-fps" {
        rf_widgets::select::set_value(&mut t.ui, n, value).unwrap();
        "anim.fps"
    } else {
        rf_widgets::number::set_value(&mut t.ui, n, value.parse().unwrap()).unwrap();
        "anim.fps-value"
    };
    let a = renderfi::Action { name: name.into(), event: "change", node: n, target: n, ..Default::default() };
    t.actions(vec![a]);
}

#[test]
fn the_frame_rate_keeps_key_times_in_seconds_and_is_one_undo_step() {
    let mut t = rigged();
    assert_eq!(t.doc().scene().fps, 24.0);
    let times = |t: &T| t.doc().scene().animations[0].channels.iter().flat_map(|c| c.keys.iter().map(|k| k.time)).collect::<Vec<f32>>();
    let seconds = times(&t);
    let frames = |t: &T| t.scene.tracks[0].properties[1].keys().iter().map(|k| k.time).collect::<Vec<f64>>();
    assert_eq!(frames(&t), [0.0, 24.0]);
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 12.0);
    set_fps_field(&mut t, "anim-fps", "30");
    assert_eq!(t.doc().scene().fps, 30.0);
    assert_eq!(times(&t), seconds);
    assert_eq!(frames(&t), [0.0, 30.0]);
    assert_eq!((t.scene.fps, t.scene.work_area), (30.0, (0.0, 30.0)));
    // the playhead stays at half a second
    assert_eq!(t.scene.playhead, 15.0);
    let field = t.ui.find("frame").unwrap();
    assert_eq!(rf_widgets::number::value(&t.ui, field), 15.0);
    let to = t.ui.find("anim-to").unwrap();
    assert_eq!(rf_widgets::number::value(&t.ui, to), 30.0);
    assert_eq!(rf_widgets::select::value(&t.ui, t.ui.find("anim-fps").unwrap()), "30");
    assert_eq!(t.undo_item().as_deref(), Some("Undo Change Frame Rate"));
    // a custom number: the select says so
    set_fps_field(&mut t, "anim-fps-value", "12.5");
    assert_eq!(t.doc().scene().fps, 12.5);
    assert_eq!(times(&t), seconds);
    assert_eq!(frames(&t), [0.0, 12.5]);
    assert_eq!(rf_widgets::select::value(&t.ui, t.ui.find("anim-fps").unwrap()), "custom");
    // undo and redo: one step each
    t.choose("edit.undo");
    assert_eq!((t.doc().scene().fps, frames(&t)), (30.0, vec![0.0, 30.0]));
    assert_eq!(t.scene.playhead, 15.0);
    t.choose("edit.undo");
    assert_eq!((t.doc().scene().fps, frames(&t)), (24.0, vec![0.0, 24.0]));
    assert_eq!((t.scene.fps, t.scene.playhead), (24.0, 12.0));
    assert_eq!(times(&t), seconds);
    t.choose("edit.redo");
    assert_eq!((t.doc().scene().fps, frames(&t)), (30.0, vec![0.0, 30.0]));
    assert_eq!(t.scene.playhead, 15.0);
    assert_eq!(times(&t), seconds);
}

#[test]
fn the_properties_panel_shows_the_whole_material_and_leads_to_the_materials_tab() {
    let mut t = rigged();
    let (body, boxed) = (object(&t, "Body"), object(&t, "Box"));
    t.doc().edit("undo.select", |d| d.state.scene.select(body, false));
    t.frame();
    let (m0, m1) = {
        let d = t.doc();
        (d.scene().get(body).unwrap().material, d.scene().get(boxed).unwrap().material)
    };
    assert_ne!(m0, m1);
    let select = t.ui.find("prop-material").unwrap();
    assert_eq!(rf_widgets::select::options(&t.ui, select).len(), 2);
    assert_eq!(rf_widgets::select::value(&t.ui, select), m0.unwrap().to_string());
    // the maps of the material: names of their images
    let used: Vec<String> = mesh::MapSlot::ALL.iter().map(|s| t.ui.shown_text(t.ui.find(&format!("prop-file-{}", s.name())).unwrap())).collect();
    let material = t.doc().scene().material(m0).clone();
    for (slot, shown) in mesh::MapSlot::ALL.iter().zip(&used) {
        assert_eq!(shown == "—", material.map(*slot).is_none(), "{slot:?}: {shown}");
    }
    assert!(used.iter().any(|u| u != "—"), "the body has a map");
    // the alpha mode edits the same material, one undo step
    let grid = t.ui.find("props").unwrap();
    assert!(t.widgets.paste_property(&mut t.ui, grid, "alpha-mode", "blend"));
    let sent = t.widgets.take_actions();
    t.actions(sent);
    assert_eq!(t.doc().scene().material(m0).alpha, mesh::AlphaMode::Blend);
    t.choose("edit.undo");
    assert_eq!(t.doc().scene().material(m0).alpha, material.alpha);
    // switching the material of the object: one undo step
    rf_widgets::select::set_value(&mut t.ui, select, &m1.unwrap().to_string()).unwrap();
    let a = renderfi::Action { name: "props.material".into(), event: "change", node: select, target: select, ..Default::default() };
    t.actions(vec![a]);
    assert_eq!(t.doc().scene().get(body).unwrap().material, m1);
    assert_eq!(t.undo_item().as_deref(), Some("Undo Change Material"));
    t.choose("edit.undo");
    assert_eq!(t.doc().scene().get(body).unwrap().material, m0);
    assert_eq!(rf_widgets::select::value(&t.ui, select), m0.unwrap().to_string());
    // Edit in Materials: the Materials tab shows this material
    t.app.materials.current = m1;
    t.choose("props.edit-material");
    assert_eq!(t.app.materials.current, m0);
    assert!(t.app.show_materials);
}

#[test]
fn the_material_extras_live_inside_the_material_category() {
    let mut t = rigged();
    let body = object(&t, "Body");
    t.doc().edit("undo.select", |d| d.state.scene.select(body, false));
    t.frame();
    let grid = t.ui.find("props").unwrap();
    let extras = t.ui.find("prop-mat").unwrap();
    let alpha = t.widgets.property_grid(grid).unwrap().row_node("alpha-mode").unwrap();
    let cat_body = rf_widgets::tree::parent(&t.ui, extras).unwrap();
    // the extras are in the body that holds the Material rows, after them
    assert!(t.ui.context().tree().is_ancestor(cat_body, alpha));
    assert!(t.ui.context().tree().is_ancestor(grid, extras));
    let height = |t: &T, n| t.ui.layout(n).unwrap().rect.height;
    let shown = t.ui.screen_rect(extras).expect("shown");
    let alpha_rect = t.ui.screen_rect(alpha).unwrap();
    assert!(shown.height > 20.0);
    assert!(shown.y >= alpha_rect.y + alpha_rect.height - 1.0, "after the Alpha Mode row");
    let open_height = height(&t, cat_body);
    // collapse: the body, with the extras, shuts
    t.widgets.property_grid_mut(grid).unwrap().set_collapsed("material", true);
    for step in 1..=10 {
        t.ui.set_time(step as f64 * 0.2);
        t.frame();
    }
    assert!(height(&t, cat_body) < 1.0, "the body is shut");
    // open again: they are back after the rows
    t.widgets.property_grid_mut(grid).unwrap().set_collapsed("material", false);
    for step in 11..=20 {
        t.ui.set_time(step as f64 * 0.2);
        t.frame();
    }
    assert!((height(&t, cat_body) - open_height).abs() < 1.0);
    assert!(t.ui.screen_rect(extras).unwrap().y >= t.ui.screen_rect(alpha).unwrap().y);
}

/// The ids of the views on screen, and their rectangles.
fn on_screen(t: &T) -> Vec<(&'static str, renderfi::Rect)> {
    crate::layouts::VIEW_IDS
        .iter()
        .filter_map(|&id| t.ui.screen_rect(t.view(id)).filter(|r| r.width > 1.0 && r.height > 1.0).map(|r| (id, r)))
        .collect()
}

#[test]
fn each_layout_shows_the_right_views_in_the_right_sizes() {
    let mut t = T::new();
    let grid = t.ui.screen_rect(t.view("views-grid")).unwrap();
    let near = |a: f32, b: f32| (a - b).abs() < 1.5;
    // Four is the start: a 2x2 grid
    let four = on_screen(&t);
    assert_eq!(four.len(), 4);
    for (_, r) in &four {
        assert!(near(r.width, (grid.width - 2.0) / 2.0) && near(r.height, (grid.height - 2.0) / 2.0), "{r:?} in {grid:?}");
    }
    // Single: the active view (the perspective one) fills the grid
    t.choose("view.layout.single");
    let one = on_screen(&t);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0, "view-persp");
    assert!(near(one[0].1.width, grid.width) && near(one[0].1.height, grid.height));
    // two side by side
    t.choose("view.layout.two-h");
    let two = on_screen(&t);
    assert_eq!(two.len(), 2);
    for (_, r) in &two {
        assert!(near(r.width, (grid.width - 2.0) / 2.0) && near(r.height, grid.height), "{r:?}");
    }
    assert!(two[0].1.x < two[1].1.x && near(two[0].1.y, two[1].1.y));
    // two stacked
    t.choose("view.layout.two-v");
    let two = on_screen(&t);
    assert_eq!(two.len(), 2);
    for (_, r) in &two {
        assert!(near(r.width, grid.width) && near(r.height, (grid.height - 2.0) / 2.0), "{r:?}");
    }
    assert!(two[0].1.y < two[1].1.y && near(two[0].1.x, two[1].1.x));
    // three: one big on the left (two thirds wide, full height), two small
    t.choose("view.layout.three");
    let three = on_screen(&t);
    assert_eq!(three.len(), 3);
    let big = three.iter().find(|(_, r)| r.height > grid.height - 2.0).expect("one tall view").1;
    assert!(near(big.height, grid.height) && near(big.width, (grid.width - 2.0) * 2.0 / 3.0), "{big:?}");
    let small: Vec<_> = three.iter().filter(|(_, r)| r.height < grid.height - 2.0).collect();
    assert_eq!(small.len(), 2);
    for (_, r) in small {
        assert!(near(r.width, (grid.width - 2.0) / 3.0) && near(r.height, (grid.height - 2.0) / 2.0), "{r:?}");
        assert!(r.x > big.x + big.width);
    }
    // the panel's select does the same as the menu
    let select = t.ui.find("layout-select").unwrap();
    rf_widgets::select::set_value(&mut t.ui, select, "four").unwrap();
    let a = renderfi::Action { name: "view.layout".into(), event: "change", node: select, target: select, ..Default::default() };
    t.actions(vec![a]);
    assert_eq!(on_screen(&t).len(), 4);
    let item = t.menu_item("view.layout.four");
    assert!(rf_widgets::check::checked(&t.ui, item));
    assert!(!rf_widgets::check::checked(&t.ui, t.menu_item("view.layout.three")));
}

#[test]
fn a_type_dropdown_picks_the_view_of_its_place() {
    let mut t = T::new();
    t.choose("view.layout.two-h");
    let before: Vec<_> = on_screen(&t).iter().map(|(id, _)| *id).collect();
    assert_eq!(before.len(), 2);
    let hidden = crate::layouts::VIEW_IDS.iter().find(|id| !before.contains(id)).unwrap();
    let from = t.view(before[1]);
    let dropdown = t.ui.find_by_class("view-type").into_iter().find(|&n| t.ui.context().tree().is_ancestor(from, n)).unwrap();
    // choose the hidden view in the place of the second one
    let ty = crate::layouts::VIEW_TYPES[crate::layouts::VIEW_IDS.iter().position(|id| id == hidden).unwrap()];
    rf_widgets::select::set_value(&mut t.ui, dropdown, ty).unwrap();
    let a = renderfi::Action { name: "view.type".into(), event: "change", node: dropdown, target: dropdown, ..Default::default() };
    t.actions(vec![a]);
    let after: Vec<_> = on_screen(&t).iter().map(|(id, _)| *id).collect();
    assert_eq!(after.len(), 2);
    assert!(after.contains(hidden) && !after.contains(&before[1]));
}

#[test]
fn ctrl_space_over_a_view_maximizes_it_and_goes_back() {
    let mut t = T::new();
    t.choose("view.layout.three");
    let before = on_screen(&t);
    let target = before[1].0;
    let at = t.part(target, 0.5, 0.5);
    t.move_to(at);
    assert!(t.app.toggle_maximize_view(&mut t.ui, true));
    t.frame();
    let one = on_screen(&t);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0, target);
    let grid = t.ui.screen_rect(t.view("views-grid")).unwrap();
    assert!((one[0].1.width - grid.width).abs() < 1.5 && (one[0].1.height - grid.height).abs() < 1.5);
    // the same key again: the layout from before, with the same views in the same places
    let at = t.part(target, 0.5, 0.5);
    t.move_to(at);
    assert!(t.app.toggle_maximize_view(&mut t.ui, true));
    t.frame();
    let back = on_screen(&t);
    assert_eq!(back.iter().map(|(id, _)| *id).collect::<Vec<_>>(), before.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    for ((_, a), (_, b)) in back.iter().zip(&before) {
        assert!((a.x - b.x).abs() < 1.0 && (a.width - b.width).abs() < 1.0 && (a.height - b.height).abs() < 1.0);
    }
    // the menu item does it too, for the active view
    t.choose("view.maximize");
    assert_eq!(on_screen(&t).len(), 1);
    t.choose("view.maximize");
    assert_eq!(on_screen(&t).len(), 3);
    // the pointer over the menu bar: no view is meant
    t.move_to((200.0, 10.0));
    assert!(!t.app.toggle_maximize_view(&mut t.ui, true));
}

#[test]
fn hidden_views_keep_their_cameras_and_are_not_drawn() {
    let mut t = T::new();
    // an own camera for the Front view
    let front = t.view("view-front");
    t.ui.with_native::<Viewport, _>(front, |v, _| v.cam.distance = 17.5);
    let cam = t.cam("view-front");
    t.frame();
    let drawn = |t: &T, name: &str| t.app.views.scenes.get(name).copied().unwrap_or(0);
    // the layout hides the Front view: the document changes, only the shown view draws
    t.choose("view.layout.single");
    t.frame();
    let (persp, top, front_n) = (drawn(&t, "view-persp-3d"), drawn(&t, "view-top-3d"), drawn(&t, "view-front-3d"));
    t.doc().add(doc::Primitive::Cube);
    t.frame();
    assert!(drawn(&t, "view-persp-3d") > persp, "the shown view draws the change");
    assert_eq!(drawn(&t, "view-top-3d"), top, "a hidden view is not drawn");
    assert_eq!(drawn(&t, "view-front-3d"), front_n, "a hidden view is not drawn");
    assert!(t.ui.has_class(front, "hidden"));
    assert!(t.ui.screen_rect(front).is_none_or(|r| r.width < 1.0 || r.height < 1.0));
    // shown again: the same camera, and it draws the changed document
    t.choose("view.layout.four");
    t.frame();
    assert_eq!(t.cam("view-front"), cam);
    assert!(drawn(&t, "view-front-3d") > front_n, "it catches up when shown");
    // a view that is maximized and goes back keeps its camera too
    let at = t.part("view-front", 0.5, 0.5);
    t.move_to(at);
    assert!(t.app.toggle_maximize_view(&mut t.ui, true));
    t.frame();
    assert_eq!(t.cam("view-front"), cam);
    assert_eq!(on_screen(&t).len(), 1);
}

#[test]
fn the_view_menu_has_a_layout_submenu_with_radio_items() {
    let mut t = T::new();
    // open View, hover Layout: the submenu opens next to the row
    let view = t.ui.find_by_class("menubar")[0];
    let title = rf_widgets::tree::children(&t.ui, view).iter().copied().find(|&m| t.ui.get(m, "title").ok().and_then(|v| v.as_str().map(|s| s == "View")) == Some(true)).unwrap();
    let r = t.ui.screen_rect(title).unwrap();
    t.click((r.x + r.width / 2.0, r.y + r.height / 2.0), NONE);
    let popup = t.widgets.popup_node().expect("the View menu is open");
    let rows: Vec<NodeId> = rf_widgets::tree::children(&t.ui, popup).iter().copied().filter(|&c| t.ui.has_class(c, "submenu")).collect();
    assert_eq!(rows.len(), 1, "one row has a submenu: Layout");
    let row = t.ui.screen_rect(rows[0]).unwrap();
    t.move_to((row.x + row.width / 2.0, row.y + row.height / 2.0));
    t.frame();
    let sub = t.ui.find_by_class("submenu-popup");
    assert_eq!(sub.len(), 1);
    let items: Vec<NodeId> = rf_widgets::tree::children(&t.ui, sub[0]).iter().copied().filter(|&c| t.ui.screen_rect(c).is_some()).collect();
    assert_eq!(items.len(), 5);
    // the check mark shows the layout: 2x2 is the first one chosen
    let checked: Vec<bool> = items.iter().map(|&i| t.ui.get(i, atoms::CHECKED) == Ok(Value::Bool(true))).collect();
    assert_eq!(checked, [false, false, false, false, true]);
    // choosing "Stacked" changes the layout
    let stacked = t.ui.screen_rect(items[2]).unwrap();
    t.click((stacked.x + stacked.width / 2.0, stacked.y + stacked.height / 2.0), NONE);
    assert_eq!(t.app.layouts.layout, crate::layouts::Layout::TwoStacked);
    assert!(t.widgets.popup_node().is_none());
    assert_eq!(on_screen(&t).len(), 2);
}

// ---- the views on the GPU, as main() draws them ------------------------------------

/// One turn of main()'s loop with a GPU renderer: the views that changed
/// go to their render targets, then the UI is drawn.
fn gpu_frame(t: &mut T, gpu: &mut rf_app::GpuRenderer) {
    t.app.frame(&mut t.ui, &mut t.widgets, &mut t.timeline, &mut t.scene);
    t.app.views.update(&mut t.ui, 1.0, Some(&mut *gpu));
    t.ui.update(W, H);
    t.widgets.frame(&mut t.ui);
    let (list, fonts) = t.ui.prepare_frame(W, H);
    gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).unwrap();
}

/// The app with `path` opened as File > Open does it, the loop turning on
/// the GPU until the file is in.
fn gpu_open(gpu: &mut rf_app::GpuRenderer, path: &std::path::Path) -> T {
    let mut t = T::new();
    t.app.loader.open(&mut t.ui, path, false);
    for _ in 0..2000 {
        gpu_frame(&mut t, gpu);
        if !t.app.loader.is_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!t.app.loader.is_loading(), "{} is loaded", path.display());
    gpu_frame(&mut t, gpu);
    t
}

/// The picture of a view as the GPU drew it (read back), and the CPU's
/// picture of the same scene.
struct GpuShot {
    gpu: Vec<u32>,
    cpu: Vec<u32>,
    width: u32,
    camera: rf_render::camera::Camera,
}

impl GpuShot {
    /// `None`: this GPU backend cannot read pixels back.
    fn take(t: &mut T, gpu: &mut rf_app::GpuRenderer, id: &str) -> Option<GpuShot> {
        let node = t.view(id);
        gpu_frame(t, gpu);
        let (size, cam) = t.ui.with_native::<Viewport, _>(node, |v, cx| (cx.size(), v.cam)).unwrap();
        let (width, height) = (size.width.round() as u32, size.height.round() as u32);
        let ticket = gpu.request_target_pixels(&format!("{id}-3d"), [0, 0, width, height])?;
        let mut pixels = Vec::new();
        for _ in 0..20 {
            gpu_frame(t, gpu);
            if let Some(read) = gpu.take_target_pixels().into_iter().find(|r| r.ticket == ticket) {
                pixels = read.pixels;
                break;
            }
        }
        assert_eq!(pixels.len(), (width * height) as usize, "the read arrived");
        let doc = t.app.doc.clone();
        let scene = t.ui.with_native::<Viewport, _>(node, |v, _| v.scene(&mut crate::lock(&doc), (width, height), 1.0)).unwrap();
        let mut soft = rf_render::soft3d::Soft3d::new(width, height);
        soft.set_msaa(4);
        soft.render(&scene);
        Some(GpuShot { gpu: pixels, cpu: soft.pixels(), width, camera: cam.camera(width as f32, height as f32) })
    }

    /// Write both pictures as `<name>-gpu.ppm` and `<name>-cpu.ppm` into the
    /// folder `RF_SHOT_DIR`, when it is set (to look at them).
    fn save(&self, name: &str) {
        let Some(dir) = rf_util::env::text("RF_SHOT_DIR") else { return };
        let height = self.gpu.len() as u32 / self.width;
        for (which, pixels) in [("gpu", &self.gpu), ("cpu", &self.cpu)] {
            let mut out = format!("P6 {} {height} 255\n", self.width).into_bytes();
            out.extend(pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{which}.ppm")), out).unwrap();
        }
    }

    /// The red, green and blue the GPU drew where world point `p` is.
    fn rgb(&self, p: Vec3) -> [u32; 3] {
        let s = self.camera.project(p.to_array()).unwrap();
        let px = self.gpu[s[1] as usize * self.width as usize + s[0] as usize];
        [(px >> 16) & 0xFF, (px >> 8) & 0xFF, px & 0xFF]
    }

    /// How many pixels differ from the CPU's by more than `by` in a channel.
    fn differ(&self, by: i32) -> usize {
        let channel = |p: u32, s: u32| ((p >> s) & 0xFF) as i32;
        self.gpu.iter().zip(&self.cpu).filter(|(a, b)| [0, 8, 16].iter().any(|&s| (channel(**a, s) - channel(**b, s)).abs() > by)).count()
    }

    /// How many pixels are pure white (every channel 250 or more) in the
    /// GPU's and in the CPU's picture.
    fn white(&self) -> (usize, usize) {
        let count = |pixels: &[u32]| pixels.iter().filter(|&&p| [16, 8, 0].iter().all(|&s| (p >> s) & 0xFF >= 250)).count();
        (count(&self.gpu), count(&self.cpu))
    }

    /// How many pixels the GPU drew in a clear color (not gray): the
    /// colors of textures.
    fn colored(&self) -> usize {
        self.gpu.iter().filter(|&&p| {
            let c = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF];
            c.iter().max().unwrap() - c.iter().min().unwrap() > 40
        })
        .count()
    }
}

/// The glTF sample as a `.glb` whose 2x2 PNG is a file of its own next to
/// it (`checker.png`), not a part of the binary chunk.
fn rigged_with_external_image() -> Vec<u8> {
    let glb = mesh::sample::rigged();
    let u32_at = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
    let json_len = u32_at(12);
    let json = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
    let bin = &glb[20 + json_len + 8..];
    let embedded = r#"{"name": "checker", "bufferView": 13, "mimeType": "image/png"}"#;
    assert!(json.contains(embedded));
    let json = json.replace(embedded, r#"{"name": "checker", "uri": "checker.png"}"#);
    mesh::sample::glb(&json, bin)
}

/// A glTF with pictures opened with File > Open: on the GPU (Vulkan,
/// Direct3D 12 or Metal) the Material view shows its textures, as the CPU
/// does. Once with the picture inside the `.glb`, once in a file next to
/// it. Skipped on machines without a GPU that can read pixels back.
#[test]
fn gltf_textures_show_in_the_material_view_on_the_gpu() {
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/modeler-test/gpu-textures");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("embedded.glb"), mesh::sample::rigged()).unwrap();
    std::fs::write(dir.join("external.glb"), rigged_with_external_image()).unwrap();
    std::fs::write(dir.join("checker.png"), mesh::sample::png_2x2()).unwrap();
    for file in ["embedded.glb", "external.glb"] {
        let mut t = gpu_open(&mut gpu, &dir.join(file));
        assert_eq!(t.doc().scene().textures.iter().filter(|x| x.width > 0).count(), 2, "{file}: the pictures are decoded");
        // the views in Solid switched to Material; the front view is
        // switched by hand, as a user does
        assert_eq!(t.shading("view-persp"), Shading::Material, "{file}");
        let node = t.view("view-front");
        t.ui.set(node, "shading", Shading::Material.name()).unwrap();
        let Some(shot) = GpuShot::take(&mut t, &mut gpu, "view-front") else {
            eprintln!("SKIPPED: this GPU backend cannot read pixels back");
            return;
        };
        // the texels of the base color map (see gltf_textures_show_in_the_material_view)
        let [r, g, b] = shot.rgb(Vec3::new(-0.375, 1.5, 0.0));
        assert!(r > g + 80 && r > b + 80, "{file}: red: {r} {g} {b}");
        let [r, g, b] = shot.rgb(Vec3::new(-0.375, 0.5, 0.0));
        assert!(b > r + 80 && b > g + 80, "{file}: blue: {r} {g} {b}");
        let [r, g, b] = shot.rgb(Vec3::new(-0.125, 1.5, 0.0));
        assert!(g > r + 80 && g > b + 80, "{file}: green: {r} {g} {b}");
        let [r, g, _] = shot.rgb(Vec3::new(-0.252, 1.5, 0.0));
        assert!(r.abs_diff(g) > 80, "{file}: one texel, not a mix: {r} {g}");
        // and the whole picture is the CPU's, but for edges: of the mesh,
        // and of texels (NEAREST: on a texel border the two may pick
        // different texels)
        let far = shot.differ(24);
        assert!(far * 100 < shot.gpu.len(), "{file}: {far} of {} pixels differ from the CPU's", shot.gpu.len());
    }
}

/// The Khronos sample DamagedHelmet (all five maps, in fatmap's test
/// data) in the Material view on the GPU: the textures show, and the
/// picture is the CPU's. Skipped when the file or a GPU is missing.
#[test]
fn the_damaged_helmet_shows_its_textures_on_the_gpu() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/fatmap/data/DamagedHelmet.glb");
    if !path.exists() {
        eprintln!("SKIPPED: {} is missing (run scripts/bootstrap.sh)", path.display());
        return;
    }
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let mut t = gpu_open(&mut gpu, &path);
    assert_eq!(t.doc().scene().textures.iter().filter(|x| x.width > 0).count(), 5, "the five maps are decoded");
    assert_eq!(t.shading("view-persp"), Shading::Material);
    // the helmet fills the perspective view
    let node = t.view("view-persp");
    t.ui.with_native::<Viewport, _>(node, |v, cx| {
        v.focus_selection(cx);
        v.cam.distance *= 0.6;
    });
    let Some(shot) = GpuShot::take(&mut t, &mut gpu, "view-persp") else {
        eprintln!("SKIPPED: this GPU backend cannot read pixels back");
        return;
    };
    shot.save("helmet");
    let (colored, far) = (shot.colored(), shot.differ(24));
    eprintln!("helmet on the GPU: {colored} colored pixels, {far} of {} differ from the CPU's", shot.gpu.len());
    // without its textures the helmet is gray (its base color factor is
    // white) and has few colors
    let colors = shot.gpu.iter().map(|p| p & 0xF0F0F0).collect::<std::collections::HashSet<u32>>().len();
    eprintln!("helmet on the GPU: {colors} colors");
    assert!(colored > 2000 && colors > 300, "the textures show: {colored} colored pixels, {colors} colors");
    assert!(far * 100 < shot.gpu.len(), "{far} of {} pixels differ from the CPU's", shot.gpu.len());
    // The visor from the front, near: it is drawn with the file's smooth
    // normals, and its highlight rolls off. With flat normals each
    // triangle was a flat mirror, and whole triangles turned pure white
    // (about 500 pixels here).
    t.ui.with_native::<Viewport, _>(node, |v, cx| {
        v.focus_selection(cx);
        (v.cam.yaw, v.cam.pitch) = (0.35, 0.25);
        v.cam.distance *= 0.4;
    });
    let shot = GpuShot::take(&mut t, &mut gpu, "view-persp").unwrap();
    shot.save("helmet-visor");
    let (far, white) = (shot.differ(24), shot.white());
    eprintln!("visor: {far} of {} pixels differ from the CPU's; white pixels (GPU, CPU): {white:?}", shot.gpu.len());
    assert!(far * 100 < shot.gpu.len(), "{far} of {} pixels differ from the CPU's", shot.gpu.len());
    assert!(white.0 < 150 && white.1 < 150, "no large white areas on the visor: {white:?} white pixels");
}

// ---- the outliner: the eye and the lock --------------------------------------------

/// The glTF sample with "Box" moved below the joint "Root": hiding "Rig"
/// or "Root" must hide it too.
fn boxed_in_the_rig() -> T {
    let mut scene = mesh::gltf::import(&mesh::sample::rigged(), |_| None).unwrap();
    let find = |scene: &mesh::Scene, name: &str| scene.iter().find(|(_, o)| o.name == name).map(|(id, _)| id).unwrap();
    let (boxed, root) = (find(&scene, "Box"), find(&scene, "Root"));
    scene.reparent(boxed, Some(root), true).unwrap();
    files::decode_textures(&mut scene);
    T::with(Doc::with_scene(scene))
}

impl T {
    /// The row of the object `name` in the outliner.
    fn outliner_row(&self, name: &str) -> NodeId {
        let tree = modeler::outliner_node(&self.ui);
        let m = self.widgets.tree_model(tree).unwrap();
        let item = m.preorder().into_iter().find(|&i| m.item(i).label == name).expect("a row with this name");
        self.widgets.tree_row(tree, item).expect("the row is on screen")
    }

    /// The eye (0) or the lock (1) of the row `name`.
    fn outliner_icon(&self, name: &str, k: usize) -> NodeId {
        self.ui.context().node(self.outliner_row(name)).unwrap().children[4 + k]
    }

    fn click_icon(&mut self, name: &str, k: usize) {
        let r = self.ui.screen_rect(self.outliner_icon(name, k)).unwrap();
        // a later time each time: two clicks are not a double-click
        let now = self.ui.now();
        self.ui.set_time(now + 1.0);
        self.click((r.x + r.width * 0.5, r.y + r.height * 0.5), NONE);
    }

    /// Is the eye (0) or the lock (1) of `name` on?
    fn icon_on(&self, name: &str, k: usize) -> bool {
        !self.ui.has_class(self.outliner_icon(name, k), "off")
    }
}

#[test]
fn the_eye_hides_an_object_and_everything_below_it() {
    let mut t = boxed_in_the_rig();
    let spot = Vec3::new(3.2, 0.2, 0.0);
    let (boxed, root) = (object(&t, "Box"), object(&t, "Root"));
    let lit = Shot::take(&mut t, "view-front", Shading::Solid).rgb(spot);
    assert!(t.doc().frame_all_bounds().max.x >= 3.9, "the box is in the bounds");
    // click the eye of "Root": the box below it is gone from the view
    // (no draw, no pick, not in frame all), the icon and the row change
    assert!(t.icon_on("Root", 0) && t.icon_on("Box", 0));
    t.click_icon("Root", 0);
    assert!(!t.doc().scene().get(root).unwrap().visible);
    assert!(t.doc().scene().get(boxed).unwrap().visible, "the box itself is not hidden, its parent is");
    assert!(!t.doc().scene().is_visible(boxed));
    assert!(!t.icon_on("Root", 0), "the eye is closed");
    assert!(t.ui.has_class(t.outliner_row("Box"), "hidden"), "the row of the child is dimmed");
    assert!(t.ui.has_class(t.outliner_row("Root"), "hidden"));
    assert_ne!(Shot::take(&mut t, "view-front", Shading::Solid).rgb(spot), lit, "the box is not drawn");
    assert!(t.doc().frame_all_bounds().max.x < 3.0, "not in frame all");
    let at = t.at("view-front", spot);
    t.click(at, NONE);
    assert!(t.doc().scene().selected().is_empty(), "not pickable");
    // one undo step brings it back
    assert_eq!(t.undo_item().as_deref(), Some("Undo Visibility"));
    t.choose("edit.undo");
    assert!(t.doc().scene().is_visible(boxed));
    assert!(t.icon_on("Root", 0));
    assert!(!t.ui.has_class(t.outliner_row("Box"), "hidden"));
    assert_eq!(Shot::take(&mut t, "view-front", Shading::Solid).rgb(spot), lit);
    let at = t.at("view-front", spot);
    t.click(at, NONE);
    assert_eq!(t.doc().scene().selected(), [boxed], "pickable again");
    // hiding the selected object takes it out of the selection
    t.click_icon("Box", 0);
    assert!(t.doc().scene().selected().is_empty());
    assert!(!t.doc().scene().get(boxed).unwrap().visible);
    t.choose("edit.undo");
    assert!(t.doc().scene().get(boxed).unwrap().visible);
    assert!(t.ui.take_warnings().is_empty());
}

#[test]
fn the_eye_and_the_lock_do_not_change_the_selection() {
    let mut t = boxed_in_the_rig();
    let boxed = object(&t, "Box");
    let at = t.at("view-front", Vec3::new(3.2, 0.2, 0.0));
    t.click(at, NONE);
    assert_eq!(t.doc().scene().selected(), [boxed]);
    for k in [0, 1] {
        t.click_icon("Tip", k);
        assert_eq!(t.doc().scene().selected(), [boxed], "icon {k} of another row");
    }
    // an icon of a row that is not selected does not select its row
    let tip = object(&t, "Tip");
    assert!(!t.doc().scene().is_selected(tip));
}

#[test]
fn the_lock_blocks_selecting_and_moving_but_the_object_stays_visible() {
    let mut t = boxed_in_the_rig();
    let (boxed, spot) = (object(&t, "Box"), Vec3::new(3.2, 0.2, 0.0));
    let lit = Shot::take(&mut t, "view-front", Shading::Solid).rgb(spot);
    let at = t.at("view-front", spot);
    t.click(at, NONE);
    assert_eq!(t.doc().scene().selected(), [boxed]);
    let before = t.doc().scene().get(boxed).unwrap().transform.translation;
    // lock it: it leaves the selection, stays drawn, the lock is closed
    assert!(!t.icon_on("Box", 1), "free: the lock is open");
    t.click_icon("Box", 1);
    assert!(t.icon_on("Box", 1), "locked: the lock is closed");
    assert!(!t.doc().scene().get(boxed).unwrap().selectable);
    assert!(t.doc().scene().selected().is_empty());
    assert_eq!(Shot::take(&mut t, "view-front", Shading::Solid).rgb(spot), lit, "still drawn");
    assert_eq!(t.undo_item().as_deref(), Some("Undo Lock"));
    // the views do not select it any more: click, select all, box select
    t.click(at, NONE);
    assert!(t.doc().scene().selected().is_empty());
    t.ch('a');
    assert!(!t.doc().scene().is_selected(boxed));
    // a click on its row in the outliner does not select it either
    let r = t.ui.screen_rect(t.outliner_row("Box")).unwrap();
    t.click((r.x + 60.0, r.y + r.height * 0.5), NONE);
    assert!(!t.doc().scene().is_selected(boxed));
    // and a move (G, 1, Enter) does not move it
    t.move_to(at);
    t.ch('g');
    t.ch('x');
    t.ch('1');
    t.key(Key::Enter, NONE);
    assert_eq!(t.doc().scene().get(boxed).unwrap().transform.translation, before);
    // undo opens the lock again
    t.choose("edit.undo");
    assert!(t.doc().scene().get(boxed).unwrap().selectable);
    assert!(!t.icon_on("Box", 1));
    t.click(at, NONE);
    assert_eq!(t.doc().scene().selected(), [boxed]);
}

#[test]
fn the_default_scene_object_can_be_hidden_and_locked() {
    let mut t = T::new();
    let cube = t.doc().scene().roots()[0];
    t.click_icon("Cube", 0);
    assert!(!t.doc().scene().get(cube).unwrap().visible);
    assert!(t.doc().frame_all_bounds().is_empty());
    t.choose("edit.undo");
    t.click_icon("Cube", 1);
    assert!(!t.doc().scene().get(cube).unwrap().selectable);
    let at = t.at("view-persp", CUBE);
    t.click(at, NONE);
    assert!(t.doc().scene().selected().is_empty());
}

#[test]
fn the_outliner_icons_are_not_under_the_scroll_bar() {
    // many objects: the outliner scrolls and shows a bar
    for size in [(1600.0, 1000.0), (860.0, 640.0), (600.0, 500.0)] {
        let mut doc = Doc::new();
        let root = doc.state.scene.roots()[0];
        for i in 0..60 {
            doc.state.scene.add(Object::new(format!("Node {i}")), Some(root));
        }
        let mut t = T::with(doc);
        t.size = size;
        t.frame();
        let tree = modeler::outliner_node(&t.ui);
        let view = t.ui.screen_rect(tree).unwrap();
        let bar_left = view.x + view.width - 14.0;
        let m = t.widgets.tree_model(tree).unwrap();
        let mut seen = 0;
        for item in m.preorder() {
            let Some(row) = t.widgets.tree_row(tree, item) else { continue };
            for &icon in &t.ui.context().node(row).unwrap().children[4..] {
                let r = t.ui.screen_rect(icon).unwrap();
                assert!(r.x + r.width <= bar_left + 0.01, "{size:?}: an icon ends at {} but the bar starts at {bar_left}", r.x + r.width);
                seen += 1;
            }
        }
        assert!(seen >= 2, "{size:?}: rows with icons are on screen");
        // the eye of a row works while the bar is there
        // (a window this small gives the outliner no height)
        if view.height < 40.0 {
            continue;
        }
        t.click_icon("Cube", 0);
        let root = t.doc().scene().roots()[0];
        assert!(!t.doc().scene().get(root).unwrap().visible, "{size:?}");
    }
}


#[test]
fn scrubbing_the_ruler_far_left_stops_at_frame_zero_and_the_view_starts_there() {
    let mut t = rigged();
    t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, 10.0);
    let ruler = t.ui.screen_rect(t.ui.find_by_class("tl-ruler")[0]).unwrap();
    let y = ruler.y + 8.0;
    let from = (ruler.x + 100.0, y);
    t.move_to(from);
    t.press(from, PointerButton::Primary, NONE);
    for x in [ruler.x, ruler.x - 20.0, ruler.x - 300.0, 0.0] {
        t.move_to((x, y));
        for _ in 0..10 {
            t.frame();
            assert_eq!(t.scene.playhead, 0.0);
            assert!(t.timeline.view_range().0 >= 0.0, "{:?}", t.timeline.view_range());
        }
    }
    t.release((0.0, y), PointerButton::Primary);
    let field = t.ui.find("frame").unwrap();
    assert_eq!(rf_widgets::number::value(&t.ui, field), 0.0);
    assert!(t.timeline.view_range().0 >= 0.0);
}

/// The value a row of the Properties panel shows.
fn prop_text(t: &T, field: &str) -> String {
    let grid = t.ui.find("props").unwrap();
    let row = t.widgets.property_grid(grid).unwrap().row_node(field).unwrap();
    let mut texts = Vec::new();
    let mut stack = vec![row];
    while let Some(n) = stack.pop() {
        if let Some(s) = t.ui.get(n, "text").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty()) {
            texts.push(s);
        }
        stack.extend(rf_widgets::tree::children(&t.ui, n).iter().rev());
    }
    texts.last().cloned().unwrap_or_default()
}

/// With DamagedHelmet loaded and no active object, the Properties panel
/// shows nothing (it once kept the default cube's 8 vertices and 6
/// faces); with the helmet active it shows the helmet's numbers. The
/// element buttons (Vertex, Edge, Face) are off and none is lit in Object
/// Mode, and in Edit Mode the current one is lit.
#[test]
fn the_properties_follow_the_active_object_and_the_element_buttons_the_mode() {
    let mut t = T::new();
    let grid = t.ui.find("props").unwrap();
    assert!(t.ui.screen_rect(grid).is_some_and(|r| r.height > 0.0), "the cube is active: the grid shows");
    assert_eq!(prop_text(&t, "verts"), "8");
    let elems: Vec<NodeId> = ["elem.vert", "elem.edge", "elem.face"].iter().map(|a| t.ui.select(&format!("toolbar button[on-click=\"{a}\"]")).unwrap()[0]).collect();
    let state = |t: &T| elems.iter().map(|&n| (t.ui.get(n, "checked") == Ok(Value::Bool(true)), t.ui.get(n, "disabled") == Ok(Value::Bool(true)))).collect::<Vec<_>>();
    assert_eq!(t.doc().state.mode, Mode::Object);
    assert_eq!(state(&t), [(false, true); 3], "Object Mode: the element buttons are off, none lit");
    // Edit Mode: on, the current kind lit; back in Object Mode: off again
    let center = t.at("view-persp", CUBE);
    t.move_to(center);
    t.key(Key::Tab, NONE);
    assert_eq!(t.doc().state.mode, Mode::Edit);
    t.frame();
    assert_eq!(state(&t), [(true, false), (false, false), (false, false)]);
    t.ch('3');
    t.frame();
    assert_eq!(state(&t), [(false, false), (false, false), (true, false)]);
    t.key(Key::Tab, NONE);
    t.frame();
    assert_eq!(state(&t), [(false, true); 3]);

    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/fatmap/data/DamagedHelmet.glb");
    if !path.exists() {
        eprintln!("SKIPPED the helmet: {} is missing (run scripts/bootstrap.sh)", path.display());
        return;
    }
    t.app.loader.open(&mut t.ui, &path, false);
    for _ in 0..2000 {
        t.frame();
        if !t.app.loader.is_loading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!t.app.loader.is_loading(), "the helmet loaded");
    t.frame();
    // nothing active: the panel shows nothing
    t.doc().edit("undo.select", |d| d.state.scene.clear_selection());
    t.frame();
    assert!(t.doc().scene().active().is_none());
    assert!(t.ui.screen_rect(grid).is_none_or(|r| r.width == 0.0 || r.height == 0.0), "no active object: the grid is hidden");
    t.png("properties-nothing-active");
    // the helmet active: its numbers
    let helmet = t.doc().scene().iter().find(|(_, o)| o.mesh.is_some()).map(|(id, _)| id).unwrap();
    let stats = t.doc().scene().get(helmet).unwrap().mesh.as_deref().unwrap().stats();
    t.doc().edit("undo.select", |d| d.state.scene.select(helmet, false));
    t.frame();
    assert!(t.ui.screen_rect(grid).is_some_and(|r| r.height > 0.0), "the grid shows again");
    assert_eq!(prop_text(&t, "verts"), stats.verts.to_string());
    assert_eq!(prop_text(&t, "faces"), stats.faces.to_string());
    assert_ne!(stats.verts, 8);
    t.png("properties-helmet");
}

/// The `on-click` of each item of the menu that holds `item` ("-" for none).
fn menu_actions(ui: &Ui, menu: NodeId) -> Vec<String> {
    let children = ui.context().tree().get(menu).map(|m| m.children.clone()).unwrap_or_default();
    children.iter().map(|&n| ui.get(n, "on-click").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "-".into())).collect()
}

#[test]
fn a_build_without_tools_takes_their_menu_items_away() {
    let mut t = T::new();
    let menu = t.ui.find("opt-normals").and_then(|n| t.ui.context().tree().get(n)).and_then(|n| n.parent).expect("the View menu");
    let before = menu_actions(&t.ui, menu);
    assert!(before.iter().any(|n| n == "profiler.toggle"), "{before:?}");
    crate::tool_panel::remove_menu(&mut t.ui);
    t.frame();
    assert!(t.ui.find("edit-layout").is_none() && t.ui.find("profiler-overlay").is_none());
    let after = menu_actions(&t.ui, menu);
    assert_eq!(after.len(), before.len() - 8, "{after:?}");
    assert_eq!(after.last().map(String::as_str), Some("view.normals"), "the menu ends with the last view option: {after:?}");
}

#[test]
fn the_views_wait_for_a_frame_until_each_has_a_picture() {
    let mut t = T::new();
    // T::new ran frames: every view on show has its picture
    assert!(!t.app.views.waiting(&mut t.ui));
    // a view that was never drawn is waiting
    t.app.views.scenes.clear();
    assert!(t.app.views.waiting(&mut t.ui));
}

// ---- the graph editor with many curves ----------------------------------------------

/// One turn of main()'s loop with a GPU renderer, drawing only when
/// something changed. Returns whether it drew, and microseconds of the
/// CPU: [the turn, the app and the views, the update, the timeline's
/// frame, the frame's display list, the GPU renderer without its wait].
fn gpu_turn(t: &mut T, gpu: &mut rf_app::GpuRenderer) -> (bool, [f64; 6]) {
    turn(t, Some(gpu))
}

/// [`gpu_turn`], or without a GPU only up to the display list.
fn turn(t: &mut T, mut gpu: Option<&mut rf_app::GpuRenderer>) -> (bool, [f64; 6]) {
    let t0 = renderfi::time::Instant::now();
    let us = |t: renderfi::time::Instant| t.elapsed().as_secs_f64() * 1e6;
    t.app.frame(&mut t.ui, &mut t.widgets, &mut t.timeline, &mut t.scene);
    let views = t.app.views.update(&mut t.ui, 1.0, gpu.as_deref_mut());
    let app = us(t0);
    let t1 = renderfi::time::Instant::now();
    let changed = t.ui.needs_render(W, H);
    let update = us(t1);
    let widgets = t.widgets.frame(&mut t.ui);
    t.app.history.frame(&mut t.ui);
    let t2 = renderfi::time::Instant::now();
    let timeline = t.timeline.frame(&mut t.ui, &t.widgets, &mut t.scene);
    for e in t.timeline.take_events() {
        t.app.timeline_event(&mut t.ui, &t.scene, e);
    }
    let timeline_us = us(t2);
    let dirty = changed || widgets || timeline || views;
    let (mut prepare, mut draw, mut wait) = (0.0, 0.0, 0.0);
    if dirty {
        let t3 = renderfi::time::Instant::now();
        let (list, fonts) = t.ui.prepare_frame(W, H);
        prepare = us(t3);
        if let Some(gpu) = gpu {
            let t4 = renderfi::time::Instant::now();
            gpu.draw_offscreen(list, fonts, W as u32, H as u32, 1.0, 0xFF00_0000, false).unwrap();
            let s = gpu.stats();
            // the wait for the GPU is not CPU work of the frame
            wait = s.gpu_micros as f64 - s.submit_micros as f64;
            draw = (us(t4) - wait).max(0.0);
        }
    }
    (dirty, [us(t0) - wait, app, update, timeline_us, prepare, draw])
}

/// A graph editor that shows curves and is not touched draws no frames,
/// and neither does a pointer that moves over the graph away from keys.
#[test]
fn an_idle_graph_editor_draws_no_frames() {
    let mut t = rigged();
    t.timeline.set_mode(&mut t.ui, &t.scene, timeline::Mode::Graph).unwrap();
    for _ in 0..4 {
        turn(&mut t, None);
    }
    for i in 0..30 {
        assert!(!turn(&mut t, None).0, "turn {i} drew a frame");
    }
    // the pointer over the graph, far from every key (the top left corner)
    let canvas = t.ui.find_by_class("tl-graph-canvas")[0];
    let r = rf_widgets::tree::screen_rect(&t.ui, canvas).unwrap();
    assert!(r.width > 100.0 && r.height > 50.0, "the graph shows: {r:?}");
    for i in 0..10 {
        let p = (r.x + 20.0 + i as f32, r.y + 3.0);
        t.app.pointer = p;
        let a = t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, Input::PointerMove { x: p.0, y: p.1 });
        assert!(a.is_empty());
        // (the first move may show a tooltip or a hover elsewhere)
        let drew = turn(&mut t, None).0;
        assert!(!drew || i == 0, "move {i} drew a frame");
    }
}

/// The memory of the modeler with a glTF file open (from fatmap's test
/// data): the resident memory of the process and what `Ui::memory_usage`
/// counts, for the empty scene and for each file. Skipped when a file or
/// a GPU is missing. The pictures are drawn off screen: no window.
/// `cargo test --release -p modeler memory_with_gltf -- --ignored --nocapture`
#[test]
#[ignore]
fn memory_with_gltf() {
    // (`VmRSS` and `VmHWM` in MB; 0 where the system has no such file)
    let resident = || {
        let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |name: &str| text.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0;
        (field("VmRSS:"), field("VmHWM:"))
    };
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let report = |name: &str, t: &T| {
        let usage = t.ui.memory_usage();
        let (now, peak) = resident();
        eprintln!("{name}: {} nodes, resident {now:.1} MB (peak {peak:.1} MB), Ui::memory_usage {:.2} MB", t.ui.stats().nodes, usage.total() as f64 / 1e6);
        let mut entries: Vec<_> = usage.entries.iter().filter(|e| e.bytes >= 256 * 1024).collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.bytes));
        for e in entries {
            eprintln!("    {:<32} {:>11} bytes {:>7} items", e.category, e.bytes, e.count);
        }
    };
    let (start, _) = resident();
    eprintln!("the process with a GPU renderer and no Ui: resident {start:.1} MB");
    {
        let mut t = T::new();
        for _ in 0..30 {
            gpu_turn(&mut t, &mut gpu);
        }
        report("the empty scene", &t);
    }
    for file in ["Fox.glb", "CesiumMan.glb", "DamagedHelmet.glb"] {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/fatmap/data").join(file);
        if !path.exists() {
            eprintln!("SKIPPED: {} is missing", path.display());
            continue;
        }
        let mut t = gpu_open(&mut gpu, &path);
        for _ in 0..30 {
            gpu_turn(&mut t, &mut gpu);
        }
        report(&format!("{file} ({:.1} MB on disk)", std::fs::metadata(&path).map_or(0, |m| m.len()) as f64 / 1e6), &t);
        // 300 turns at rest: the memory stays
        let (before, _) = resident();
        for _ in 0..300 {
            gpu_turn(&mut t, &mut gpu);
        }
        eprintln!("    300 turns at rest: resident {:+.1} MB", resident().0 - before);
    }
}

/// The graph editor with the curves of a walking man (CesiumMan from the
/// glTF samples, in fatmap's test data): frames at rest, while the
/// values pan and zoom, while time pans and zooms, while the playhead
/// moves and while the pointer moves. Skipped when the file or a GPU is
/// missing.
/// `cargo test --release -p modeler graph_editor_costs -- --ignored --nocapture`
#[test]
#[ignore]
fn graph_editor_costs() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/fatmap/data/CesiumMan.glb");
    if !path.exists() {
        eprintln!("SKIPPED: {} is missing", path.display());
        return;
    }
    let Ok(mut gpu) = rf_app::GpuRenderer::new(&rf_app::GpuOptions::default()) else {
        eprintln!("SKIPPED: no GPU");
        return;
    };
    let mut t = gpu_open(&mut gpu, &path);
    t.timeline.set_mode(&mut t.ui, &t.scene, timeline::Mode::Graph).unwrap();
    for _ in 0..5 {
        gpu_turn(&mut t, &mut gpu);
    }
    let canvas = t.ui.find_by_class("tl-graph-canvas")[0];
    let r = rf_widgets::tree::screen_rect(&t.ui, canvas).unwrap();
    let animated = || t.scene.tracks.iter().flat_map(|tr| &tr.properties).filter(|p| p.animated());
    let curves: usize = animated().map(|p| p.dims).sum();
    let keys: usize = animated().map(|p| p.dims * p.keys().len()).sum();
    eprintln!("graph {}x{}: {curves} curves, {keys} keys, {} nodes", r.width, r.height, t.ui.stats().nodes);
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let report = |t: &mut T, gpu: &mut rf_app::GpuRenderer, name: &str, step: &mut dyn FnMut(&mut T, usize)| {
        let mut parts: [Vec<f64>; 7] = Default::default();
        let mut drawn = 0;
        for i in 0..40 {
            let t0 = renderfi::time::Instant::now();
            step(t, i);
            let input = t0.elapsed().as_secs_f64() * 1e6;
            let (drew, us) = gpu_turn(t, gpu);
            drawn += usize::from(drew);
            parts[0].push(input + us[0]);
            parts[1].push(input);
            for k in 1..6 {
                parts[k + 1].push(us[k]);
            }
        }
        let [cpu, input, app, update, timeline, prepare, draw] = parts.map(median);
        let s = t.ui.stats();
        let g = gpu.stats();
        eprintln!(
            "{name:>10}: {drawn}/40 drawn, CPU {cpu:.0} us a step (input {input:.0}, app {app:.0}, update {update:.0}, timeline {timeline:.0}, display list {prepare:.0}, renderer {draw:.0}); last frame: laid out {}, painted {}, gpu build {} us, {} instances ({} kept), {} batches, {} draws, {} sprites drawn, atlas {} B",
            s.laid_out,
            s.painted,
            g.build.micros,
            g.build.instances,
            g.build.kept_instances,
            g.build.batches,
            g.draws_recorded,
            g.build.sprites_drawn,
            g.atlas_bytes
        );
    };
    t.move_to((r.x + r.width * 0.5, r.y + r.height * 0.5));
    report(&mut t, &mut gpu, "rest", &mut |_, _| {});
    let wheel = |t: &mut T, mods: Modifiers, dy: f32| {
        t.ui.set_modifiers(mods);
        let a = t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, Input::Wheel { dx: 0.0, dy });
        for a in a {
            t.app.handle(&mut t.ui, &mut t.widgets, &mut t.timeline, &mut t.scene, &a);
        }
    };
    let back = |i: usize, by: f32| if i.is_multiple_of(2) { by } else { -by };
    report(&mut t, &mut gpu, "value pan", &mut |t, i| wheel(t, SHIFT, back(i, 20.0)));
    report(&mut t, &mut gpu, "value zoom", &mut |t, i| wheel(t, ALT, back(i, 30.0)));
    // (all frames are in view at first: zoom in to pan)
    t.timeline.set_view_range(&mut t.ui, &t.widgets, 10.0, 40.0).unwrap();
    report(&mut t, &mut gpu, "time pan", &mut |t, i| wheel(t, NONE, back(i, 30.0)));
    report(&mut t, &mut gpu, "time zoom", &mut |t, i| wheel(t, CTRL, back(i, 10.0)));
    t.ui.set_modifiers(NONE);
    report(&mut t, &mut gpu, "scrub", &mut |t, i| t.app.show_frame(&mut t.ui, &t.widgets, &mut t.timeline, &mut t.scene, i as f64));
    report(&mut t, &mut gpu, "hover", &mut |t, i| {
        let p = (r.x + 10.0 + i as f32 * 13.0, r.y + r.height * 0.4);
        t.app.pointer = p;
        let a = t.timeline.input(&mut t.ui, &mut t.widgets, &mut t.scene, Input::PointerMove { x: p.0, y: p.1 });
        for a in a {
            t.app.handle(&mut t.ui, &mut t.widgets, &mut t.timeline, &mut t.scene, &a);
        }
    });
}

/// A finger on the app's own event routing (main.rs, not this file's
/// copy of it): a tap on a menu title opens the menu. Before, `Event::Pointer`
/// (fingers and pens) fell through main.rs's match and was dropped: on an
/// iPhone the modeler drew and took no input.
#[test]
fn a_finger_tap_goes_through_the_apps_event_routing() {
    use rf_app::App as _;
    use rf_platform as pf;
    let mut platform = pf::Platform::headless();
    let mut app = crate::ModelerApp(None);
    app.init(&mut platform).expect("the modeler opens on a headless platform");
    let zero = Some(std::time::Duration::ZERO);
    for _ in 0..3 {
        rf_app::turn(&mut app, &mut platform, zero);
    }
    let (window, x, y) = {
        let r = app.0.as_ref().unwrap();
        let bar = r.ui.find_by_class("menubar")[0];
        let file = rf_widgets::tree::children(&r.ui, bar).iter().copied().find(|&m| r.ui.get(m, "title").ok().and_then(|v| v.as_str().map(|s| s == "File")) == Some(true)).unwrap();
        let b = r.ui.screen_rect(file).unwrap();
        assert!(r.widgets.popup_node().is_none(), "no menu is open yet");
        (r.window.id(), b.x + b.width / 2.0, b.y + b.height / 2.0)
    };
    for phase in [pf::PointerPhase::Down, pf::PointerPhase::Up] {
        platform.inject(pf::Event::Pointer { window, x, y, phase, kind: pf::PointerKind::Touch, id: 1, button: pf::MouseButton::Left, mods: pf::Modifiers::default() });
        rf_app::turn(&mut app, &mut platform, zero);
    }
    rf_app::turn(&mut app, &mut platform, zero);
    assert!(app.0.as_ref().unwrap().widgets.popup_node().is_some(), "the tap opened the File menu");
}

/// Two fingers that spread over a 3D view on a touch screen zoom in, and
/// the view does not orbit with the first finger.
#[test]
fn two_fingers_that_spread_over_a_view_zoom_in() {
    use rf_app::App as _;
    use rf_platform as pf;
    let mut platform = pf::Platform::headless();
    let mut app = crate::ModelerApp(None);
    app.init(&mut platform).expect("the modeler opens on a headless platform");
    let zero = Some(std::time::Duration::ZERO);
    for _ in 0..3 {
        rf_app::turn(&mut app, &mut platform, zero);
    }
    let (window, view, (cx, cy)) = {
        let r = app.0.as_ref().unwrap();
        let view = crate::views::Views::shown(&r.ui).into_iter().find(|&n| r.ui.get(n, "view").ok().and_then(|v| v.as_str().map(|s| s == "persp")) == Some(true)).expect("a perspective view");
        let b = r.ui.screen_rect(view).unwrap();
        (r.window.id(), view, (b.x + b.width / 2.0, b.y + b.height / 2.0))
    };
    let cam = |app: &mut crate::ModelerApp| app.0.as_mut().unwrap().ui.with_native::<crate::viewport::Viewport, _>(view, |v, _| v.cam).unwrap();
    let before = cam(&mut app);
    let finger = |id, x, phase| pf::Event::Pointer { window, x, y: cy, phase, kind: pf::PointerKind::Touch, id, button: pf::MouseButton::Left, mods: pf::Modifiers::default() };
    let mut send = |app: &mut crate::ModelerApp, e| {
        platform.inject(e);
        rf_app::turn(app, &mut platform, zero);
    };
    send(&mut app, finger(1, cx - 20.0, pf::PointerPhase::Down));
    send(&mut app, finger(2, cx + 20.0, pf::PointerPhase::Down));
    for step in 1..=5 {
        let d = 20.0 + step as f32 * 10.0;
        send(&mut app, finger(1, cx - d, pf::PointerPhase::Moved));
        send(&mut app, finger(2, cx + d, pf::PointerPhase::Moved));
    }
    send(&mut app, finger(1, cx - 70.0, pf::PointerPhase::Up));
    send(&mut app, finger(2, cx + 70.0, pf::PointerPhase::Up));
    let after = cam(&mut app);
    assert!(after.distance < before.distance, "the camera came closer: {} -> {}", before.distance, after.distance);
    assert_eq!((after.yaw, after.pitch), (before.yaw, before.pitch), "the first finger did not orbit");
}
