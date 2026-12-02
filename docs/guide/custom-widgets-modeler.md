# Building custom widgets: the modeler as an example

`apps/modeler` is a small 3D modeler: four 3D views, a gizmo (the handles that move, turn and scale the selection), mesh edit tools, an outliner, undo, materials with texture maps, animations with a timeline, skinned meshes, glTF in and out. Nothing in it is special to the framework. All of it is app code on the public API. This page walks through that code to show how an app builds a large widget of its own.

Read [native-widgets.md](native-widgets.md) first. It is the reference for the widget API (`NativeWidget`, `WidgetCx`, `Painter`, events). This page shows how the parts fit together in a real app.

Run the app with `cargo run --release -p modeler` (in a browser: [below](#the-modeler-in-a-browser)). The head comment of `apps/modeler/src/main.rs` lists the keys.

| file in `apps/modeler/src` | what is in it |
|---|---|
| `main.rs` | the app loop: window events in, actions out, frames |
| `viewport.rs` | `<viewport-3d>`, the native widget: camera, picking, tools, overlays |
| `views.rs` | fills the pictures of the views: a GPU render target, or CPU pixels (the feature `cpu-renderer`) |
| `shading.rs` | the shading modes as draws of a `Scene3d` |
| `gizmo.rs` | the move, rotate and scale handles: hit test, drag, paint |
| `layouts.rs` | which of the four views are shown and where: Single, Two side by side, Two stacked, Three, Four |
| `nav.rs` | the camera of a view: orbit, pan, zoom, axis views, fly |
| `doc.rs` | the document all views share: scene, selection, undo by snapshot, draw caches, picking |
| `history.rs` | the undo stack (`rf-app-kit`) |
| `panels.rs`, `files.rs` | the panels bound to the document, the File menu and async loading |
| `materials.rs` | the Materials tab: the scene's materials, their values and their five texture maps |
| `anim.rs` | the scene's animations in the timeline panel: keys, curves, playback |
| `modeler.rs` | loads the UI of `examples/modeler` and adds the timeline panel |
| `tests.rs` | headless tests with real input |
| `../crates/mesh` | the polygon mesh, the edit tools, the BVH, picking, the scene with its materials, animations and skins, OBJ and glTF. It does not use renderfi |
| `../crates/timeline` | the timeline panel: layers, keyframes, a graph editor (and, for other apps, audio and video clips). It uses only the public renderfi and rf-widgets APIs; its README.md tells how to use it |

## The idea

A 3D view is **one native widget**. The UI tree has one node for it, however much the view shows. The work is split like this:

| the framework gives | the app owns |
|---|---|
| a node with layout, clipping, z-order, hit testing and CSS | the document (scene, selection, mode) and every edit of it |
| **render targets**: named textures that the GPU fills and a node shows ([drawing.md](drawing.md#render-targets)) | the camera and what a view draws |
| `Scene3d`: a camera and a list of draws. The GPU backends and the CPU (`Soft3d`) draw the same scene to the same picture | the meshes, and when they are made again |
| `Painter`: 2D drawing inside the widget, cached until the widget asks for a repaint | the overlays: gizmo, rubber band, axis widget, pie menu |
| widget events in local coordinates, pointer capture, actions for the app | what a press, a drag and a key mean |
| `Camera` (project a point, make a ray) and `Anchor3d` | picking, snapping, tools |

The framework has no "3D viewport widget". It has the parts, and a viewport is about 900 lines of app code on top of them.

## The viewport widget

### Register the type before the markup loads

The markup uses the type by name, so the type must exist when the markup is loaded. A **factory** (the closure given to `register_native`) makes one widget per node. It reads the node's properties and gets a clone of the shared document.

```rust
// from: apps/modeler/src/viewport.rs#viewport-register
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
```

The app calls it before it loads the markup:

```rust
// from: apps/modeler/src/main.rs#register-viewport
        // the document, and the app's own widget type that shows it: registered
        // before the markup that uses it (`<viewport-3d>`) is loaded
        let doc = doc::Doc::new().shared();
        viewport::register(&mut ui, doc.clone());
        // files the user opens are read on a thread by the asset loader
        files::Loader::install(&mut ui);
        let modeler::Modeler { mut widgets, mut timeline, mut scene, .. } = modeler::open(&mut ui, "dark", "en");
```

### The picture

The widget does not draw the 3D scene. It only says **what** to draw. `take_scene` returns a `Scene3d` when the picture is out of date, and `None` when nothing changed. "Out of date" is one comparison: the document's revision (a counter of changes), the camera, the size in device pixels, the shading mode and the view options.

```rust
// from: apps/modeler/src/viewport.rs#take-scene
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
```

The app fills the picture. `Views::update` runs once per turn of the loop, before `ui.needs_render`. With a GPU renderer the scene goes to a render target: the GPU draws it at device resolution with 4x MSAA (four samples per pixel, for smooth edges), and no pixels are copied. Without a GPU, `Soft3d` draws the same scene on the CPU into the pixels of an image.

```rust
// from: apps/modeler/src/views.rs#views-update
    /// Draw the views that changed. `scale`: device pixels per logical
    /// pixel (sharp on HiDPI). Returns true when a view changed (a new
    /// frame is needed).
    pub fn update<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, mut gpu: Option<&mut R>) -> bool {
        let mut changed = false;
        for node in Views::shown(ui) {
            let Some(Some((name, width, height, scene))) = ui.with_native::<Viewport, _>(node, |view, cx| view.take_scene(cx, scale)) else { continue };
            changed = true;
            *self.scenes.entry(name.clone()).or_default() += 1;
            match gpu.as_deref_mut() {
                Some(gpu) => {
                    // the image shows the target; the GPU makes its texture
                    ui.create_target(&name, width, height);
                    gpu.set_target_scene(&name, scene);
                }
                #[cfg(any(feature = "cpu-renderer", test))]
                None => {
                    let soft = self.soft.entry(name.clone()).or_insert_with(|| {
                        let mut soft = Soft3d::new(1, 1);
                        soft.set_msaa(4); // smooth edges
                        soft
                    });
                    soft.resize(width, height);
                    soft.render(&scene);
                    ui.set_image(&name, width, height, soft.pixels());
                }
                // no CPU renderer in this build: without a GPU nothing draws
                #[cfg(not(any(feature = "cpu-renderer", test)))]
                None => {
                    let _ = (width, height, scene);
                }
            }
        }
        changed
    }
```

A view that is not shown (see the next section) is not asked at all.

So a view draws again only when its own input changed. An orbit in one view draws one view. An edit of the document draws all four. An idle app draws nothing.

The widget shows the picture with one `Painter::image` call. The name of the image is the node's id plus `-3d`.

### Layouts of the views

The Viewport panel has one, two, three or four views. The four `<viewport-3d>` widgets always exist, each with its own camera. A layout (`layouts.rs`) only says which of them are shown and in which place:

- The markup puts the views in one CSS grid, `#views-grid`. The grid has a class (`layout-single`, `layout-two-h`, `layout-two-v`, `layout-three`, `layout-four`) that sets the tracks. Each view has a class `slot-1` to `slot-4` that sets its place. The CSS is in `examples/modeler/modeler.css`.
- A view that is not shown has the class `hidden` (`display: none`). It is not laid out, not painted, and `Views::shown` leaves it out, so it gets no `take_scene` call and no draw. Its camera stays in the widget, so it comes back as it was. When it is shown again, it draws once if the document or its size changed.
- Choose the layout with the View > Layout submenu (the check mark shows the current one) or with the select in the tab strip of the Viewport panel. The select is in the panel as `header-slot="layout-select"`: the dock moves it into the strip, so it needs no row of its own. The layouts are named Single, Side by side, Stacked, 1 + 2 and 2×2, each with a small icon. Each view has a type select (Top, Front, Right, Perspective) in its title. Choosing a type puts that view into this place: a view that is shown elsewhere swaps places. In the Single layout the select picks the view that is shown.
- Ctrl+Space over a view makes it the only view. Ctrl+Space again (or View > Toggle Maximize View) brings back the layout from before. With the pointer over another panel, Ctrl+Space maximizes that panel, as before.
- The layout is not part of the document and not an undo step. The modeler keeps no saved UI state, so the layout is not saved.

### Overlays

An **overlay** is 2D drawing over the picture: the gizmo, the rubber band of a box select, the lasso, the 3D cursor, the hover highlight, the axis widget in the corner, the pie menu. The widget draws them with the `Painter` in its `paint`, in screen space (pixels of the widget). `Camera::project` gives the screen place of a 3D point.

```rust
// from: apps/modeler/src/viewport.rs#paint-overlays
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
```

```rust
// from: apps/modeler/src/viewport.rs#paint-tools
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
```

Two things follow from this design:

- Overlays keep their size on screen when the camera zooms. A handle is 84 pixels long at any distance.
- A change of an overlay costs one repaint of this widget (`cx.request_repaint()`). It runs no layout and does not draw the 3D picture again. A gizmo drag changes the document, so the picture is drawn again, but a rubber band or a hover of a handle only repaints.

### Input

Pointer events arrive in local coordinates (see [Events](native-widgets.md#events)). The widget returns `Handled::Yes` for a press, so the engine **captures** the pointer: moves and the release arrive also when the pointer is outside the view. A drag of the gizmo or of the camera goes on past the view's edge.

One press can mean many things. The widget checks them in a fixed order: fly mode, the pie menu, a running keyboard tool, the camera (by the navigation preset), the axis widget, a gizmo handle, and last a click or the start of a box select. This part of `pointer_down` tests the gizmo:

```rust
// from: apps/modeler/src/viewport.rs#press-gizmo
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
```

The widget keeps what the pointer is doing in one enum (`Action` in `viewport.rs`: a camera drag, a press, a box, a lasso, a gizmo drag, a tool with an amount). `pointer_move` and `pointer_up` match on it.

The widget never changes the UI. What the app must know leaves the widget as an **action**: `cx.emit(name, payload)`. The app gets it from `ui.input`, with `event == "emit"` and `node` set to the view. The viewport emits `view.focus` (it was clicked), `view.shading` (its mode changed), `view.menu` (right click) and `view.fly`.

```rust
// from: apps/modeler/src/viewport.rs#set-shading
    pub fn set_shading(&mut self, cx: &mut WidgetCx, shading: Shading) {
        if self.shading != shading {
            self.shading = shading;
            cx.set("shading", shading.name());
            cx.emit("view.shading", shading.name());
            cx.request_repaint();
        }
    }
```

### Keys go to the view under the pointer

A native widget gets `Key` events while it has the focus. The viewport does not use them. In a 3D program the keys belong to the view **under the pointer**: you point at a view and press G to move, without a click first. A click to focus would also select something.

So the app routes the keys. It finds the view under the pointer and calls a method of the widget with `ui.with_native` (see [From the app](native-widgets.md#from-the-app)):

```rust
// from: apps/modeler/src/main.rs#view-under-pointer
    /// The 3D view under the pointer.
    fn view_at(&self, ui: &Ui) -> Option<NodeId> {
        let (x, y) = self.pointer;
        views::Views::shown(ui).into_iter().find(|&n| ui.screen_rect(n).is_some_and(|r| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height))
    }

    /// Run `f` on a view's widget: `node`, else the view under the
    /// pointer, else the active view.
    fn with_view<R>(&self, ui: &mut Ui, node: Option<NodeId>, f: impl FnOnce(&mut Viewport, &mut renderfi::WidgetCx) -> R) -> Option<R> {
        let node = node.or_else(|| self.view_at(ui)).or(self.active_view)?;
        ui.with_native::<Viewport, _>(node, f)
    }

    /// A key for the 3D view under the pointer (or the view in fly mode).
    /// True when the view used it.
    fn view_key(&mut self, ui: &mut Ui, key: &renderfi::Key, mods: renderfi::Modifiers, pressed: bool) -> bool {
        let Some(node) = self.fly.or_else(|| self.view_at(ui)) else { return false };
        ui.with_native::<Viewport, _>(node, |v, cx| v.key(cx, key, mods, pressed)).unwrap_or(false)
    }
```

`Viewport::key` returns true when it used the key. A key that no view used goes to `ui.input` as before, so menu shortcuts and text fields still work. The app asks the views only while no text field is edited and no popup is open. Actions that the widget emitted inside `with_native` come out of `ui.take_actions()`.

Menu items use the same path: "View > Front" calls `Viewport::key` on the active view (the last one clicked) with the key that the menu item stands for.

### Child nodes over the widget

A native widget may have normal child nodes (see [Children](native-widgets.md#children)). The engine lays them out and paints them over the widget's drawing, and they get their own input. Each view has a title and a dropdown for the shading mode. They are markup, not widget code (`examples/modeler/modeler.rfml`, shortened):

```xml
<viewport-3d class="view" id="view-top" view="top">
  <box class="view-title">
    <text class="name" text-key="view.top">Top</text>
    <select class="view-shading" value="solid" on-change="view.shading">
      <option value="wire" text-key="shading.wire">Wireframe</option>
      <option value="solid" text-key="shading.solid">Solid</option>
    </select>
  </box>
</viewport-3d>
```

`.view-title` has `position: absolute`, so it sits in the corner of the view. A press on the dropdown goes to the dropdown, not to the viewport. When the dropdown changes, the app sets the view's `shading` property. When a key changes the mode, the view emits `view.shading` and the app sets the dropdown. Use child nodes for everything that is a normal control. Paint only what must follow the 3D scene.

### Parts: what the inspector sees inside the view

To the node tree a view is one node. So the view also describes what it draws as parts (see [native-widgets.md](native-widgets.md#parts-for-tools) and [inspecting.md](inspecting.md#parts-of-native-widgets)). The inspector shows them under the view, picks them with Ctrl+Shift+C, and an AI agent finds and changes them with `rf-inspect`:

- `camera`: the view kind, the projection and the shading, the orbit target, distance, yaw and pitch (all editable), and the eye and field of view.
- `object:<id>` for each object in view: its screen box, selected and hover, and the editable `name`, `position-x/y/z`, `rotation-x/y/z` (degrees), `scale-x/y/z` and `visible`.
- `selection:<vertex|edge|face>` in edit mode: the counts, never the elements one by one.
- `gizmo:<move|rotate|scale>` with its `handle` parts (x, y, z, the planes, the center), in the order `Gizmo::hit` tries them, so a pick agrees with a press.

`inspect` reuses what `paint` and `event` use: the same camera to project the object boxes (`Doc::object_bounds`), and `Gizmo::handles`, made from the geometry of `Gizmo::hit`. Nothing is kept for it in a frame.

`set_region` changes the shared document with `doc.edit(label, ...)`, as the Properties panel does. So each change is one step on the undo stack ("Undo Transform"), and Ctrl+Z takes it back:

```sh
rf-inspect find 'viewport-3d#view-persp >> object'
rf-inspect set-part 'viewport-3d#view-persp >> object[label=Cube]' position-x 2
rf-inspect set-part 'viewport-3d#view-top >> camera' view front
```

## Shading modes are draw styles

A shading mode is not a renderer mode. It is a choice of draws. Each draw of a `Scene3d` has a `DrawStyle`: how it is shaded, what its indices mean (triangles, lines, points), which side is culled (not drawn), the depth test and depth write, a depth bias, and `inflate` (push the triangles out on screen, for an outline). `shading.rs` turns one object into draws:

```rust
// from: apps/modeler/src/shading.rs#shade-object
pub fn object(scene: &mut Scene3d, parts: &Parts, model: Mat4, look: &ViewLook, mark: Mark, surface: Surface) {
    let line = DrawStyle { depth_bias: LINE_BIAS, ..DrawStyle::lines(look.scale) };
    match look.shading {
        Shading::Wire => {
            if look.hidden_line {
                // faces in the background color hide what is behind them
                scene.draw(parts.solid, model, CLEAR, DrawStyle::flat());
            }
            scene.draw(parts.wire, model, mark.color().unwrap_or(WIRE_LIGHT), line);
        }
        Shading::Solid | Shading::Material => {
            if let Some(c) = mark.color() {
                // the outline: the back faces, pushed out on screen, behind the object
                scene.draw(parts.outline, model, c, DrawStyle { cull: Cull::Front, inflate: 2.0 * look.scale, ..DrawStyle::flat() });
            }
            let (shade, color, specular) = match look.shading {
                Shading::Material => (Shade::Studio, surface.color, surface.specular),
                _ if look.matcap => (Shade::Matcap, SOLID, 0.0),
                _ => (Shade::Studio, SOLID, 0.25),
            };
            let material = look.shading == Shading::Material;
            let mut style = DrawStyle { shade, specular, ..DrawStyle::default() };
            if material && surface.blend {
                style.depth_write = false;
            }
            if material && surface.double_sided {
                style.cull = Cull::None;
            }
            match (surface.material.filter(|_| material), surface.texture.filter(|_| material)) {
                (Some(m), _) => scene.draw_material(parts.solid, model, style, m),
                (None, Some(texture)) => scene.draw_textured(parts.solid, model, color, style, texture),
                (None, None) => scene.draw(parts.solid, model, color, style),
            }
            if !(material && surface.double_sided) {
                // the inside of an open mesh, tinted
                scene.draw(parts.solid, model, BACK_FACE, DrawStyle { cull: Cull::Front, ..DrawStyle::flat() });
            }
        }
        Shading::Xray => {
            scene.draw(parts.solid, model, with_alpha(SOLID, 0x59), DrawStyle { shade: Shade::Studio, cull: Cull::None, depth_write: false, ..DrawStyle::default() });
            scene.draw(parts.wire, model, with_alpha(mark.color().unwrap_or(WIRE), 0xB0), DrawStyle { depth_test: false, ..line });
        }
    }
}
```

| mode | draws per object |
|---|---|
| Wireframe | the edges as lines. With "hidden line": first the faces in the background color, so they hide the edges behind them |
| Solid | the faces in one neutral color with `Shade::Studio` (or `Shade::Matcap`), then the back faces in a tint, so the inside of an open mesh shows |
| Material | the object's glTF material as an `rf_render::scene3d::Material3d` (`draw_material`): lit per pixel in linear light with the base color, metallic-roughness, normal, occlusion and emissive maps, their samplers, alpha mask or blend and double-sided. See-through objects are drawn after the others. The scene's light is fixed in the world. The CPU, Vulkan, Direct3D 12, Metal and WebGPU draw the maps |
| X-ray | the faces see-through (both sides, no depth write), then all edges with the depth test off |
| a selected or hovered object (Solid, Material) | first the outline: the outline mesh with `Cull::Front`, `inflate` of 2 pixels and one flat color |
| edit mode | the selected faces, the edges, the face normals and one dot per vertex, over the object |

`shading.rs` knows `rf_render` and nothing of the document. The GPU test suite includes the file and compares every mode with the CPU picture (`crates/rf-render/tests/gpu/views.rs`).

**Lines and dots are one draw call.** `Primitive::Lines { width }` and `Primitive::Points { size }` take sizes in device pixels. The pipeline makes a quad per line or dot once per mesh, and the vertex shader moves the corners on the screen. So all edges of a mesh are one draw, and all vertex dots are one draw, however many there are. Colors per vertex (`Mesh::colors`) show the selection: the edit overlays are made again when the selection changes, not per frame.

```rust
// from: apps/modeler/src/shading.rs#edit-overlays
pub fn edit_overlays(scene: &mut Scene3d, parts: &EditParts, model: Mat4, look: &ViewLook) {
    let through = look.shading == Shading::Xray;
    if let Some(faces) = parts.faces {
        scene.draw(faces, model, FACE_SELECTED, DrawStyle { depth_bias: LINE_BIAS * 0.5, depth_write: false, depth_test: !through, ..DrawStyle::flat() });
    }
    scene.draw(parts.edges, model, 0xFFFF_FFFF, DrawStyle { depth_bias: LINE_BIAS, depth_test: !through, ..DrawStyle::lines(look.scale) });
    if let Some(normals) = parts.normals {
        scene.draw(normals, model, NORMAL, DrawStyle { depth_bias: LINE_BIAS, ..DrawStyle::lines(look.scale) });
    }
    if let Some(dots) = parts.dots {
        scene.draw(dots, model, 0xFFFF_FFFF, DrawStyle { primitive: Primitive::Points { size: 4.0 * look.scale }, depth_bias: DOT_BIAS, depth_test: !through, ..DrawStyle::flat() });
    }
}
```

## The camera helper and `Anchor3d`

`rf_render::camera::Camera` holds the view matrix, the projection matrix and the size of the view in pixels. They are the matrices the `Scene3d` is drawn with, so its answers match the picture on every backend.

| call | gives |
|---|---|
| `camera.project(point)` | `Some([x, y, depth])`: where a world point is on screen. `None` behind the camera. Depth is 0 at the near plane and 1 at the far plane |
| `camera.unproject(x, y, depth)` | the world point at a screen point and a depth |
| `camera.ray(x, y)` | `(origin, direction)` of the ray through a screen point. It works for perspective and orthographic views |
| `camera.world_per_pixel(point)` | how many world units one pixel covers at a point. Draw a handle `pixels * world_per_pixel(p)` large and it keeps its size on screen |

Screen coordinates are pixels from the top left of the view, y down: the local coordinates of a native widget. The modeler's own camera (`ViewCamera` in `nav.rs`: a target, a distance, two angles) makes a `Camera` for the size of the widget, and the overlays, the gizmo and picking all ask that one.

`renderfi::Anchor3d` keeps a **UI node** at a 3D point: a name tag, a small toolbar at the selection. The node is a normal child of the view's node with `position: absolute; left: 0; top: 0`. `update` moves it with a CSS `transform`, so no layout runs. A camera that rests sets nothing. A point behind the camera hides the node.

```rust
// from: crates/renderfi/examples/guide_view3d.rs#anchor3d
const TAGGED: &str = r##"
<box class="app">
  <style>
    .scene { overflow: hidden; border-radius: 6 }
    .tag { position: absolute; left: 0; top: 0; padding: 2 6; border-radius: 4; background-color: #000000b0 }
  </style>
  <box id="scene" class="scene grow">
    <image src="scene" fit="fill" class="grow"/>
    <text id="tag" class="tag">Cube</text>
  </box>
</box>"##;

/// A cube with a name tag that stays at one of its corners while the camera turns.
pub struct Tagged {
    soft: Soft3d,
    cube: Arc<Mesh>,
    tag: Anchor3d,
    /// The camera's angle around the cube.
    pub yaw: f32,
}

impl Tagged {
    /// Call it before the first `Ui::update`: an `image` needs pixels from the start.
    pub fn prepare(ui: &mut Ui) {
        ui.set_image("scene", 1, 1, vec![0xFF2C_2F36]);
    }

    /// Call it when the markup is loaded: the tag is a child of the view's node.
    pub fn new(ui: &Ui) -> Tagged {
        let label = ui.find("tag").expect("the tag");
        // the point in the world, and where the tag's top left goes from there (pixels)
        let tag = Anchor3d::new(label, [1.0, 1.0, 1.0]).with_offset(8.0, -10.0);
        Tagged { soft: Soft3d::new(1, 1), cube: Arc::new(Mesh::cube(1.0)), tag, yaw: 0.6 }
    }

    /// The camera for the view's size in logical pixels: the picture and the tag use the same one.
    pub fn camera(&self, ui: &Ui) -> Option<Camera> {
        let rect = ui.layout(ui.find("scene")?)?.rect;
        let eye = [6.0 * self.yaw.sin(), 3.0, 6.0 * self.yaw.cos()];
        let view = look_at(eye, [0.0, 0.3, 0.0], [0.0, 1.0, 0.0]);
        Some(Camera::new(view, perspective(0.8, rect.width / rect.height, 0.1, 50.0), rect.width, rect.height))
    }

    /// Call it after an update (the layout is known), each time the camera or the point changed.
    /// True while the tag shows. Moving the tag sets a CSS transform: no layout runs.
    pub fn frame(&mut self, ui: &mut Ui, scale: f32) -> bool {
        let Some(camera) = self.camera(ui) else { return false };
        let (w, h) = ((camera.width * scale).round().max(1.0) as u32, (camera.height * scale).round().max(1.0) as u32);
        let mut scene = Scene3d::new(0xFF2C_2F36, camera.view, camera.projection);
        scene.lit(&self.cube, IDENTITY4, 0xFFCC_8844);
        self.soft.resize(w, h);
        self.soft.render(&scene);
        ui.set_image("scene", w, h, self.soft.pixels());
        self.tag.update(ui, &camera)
    }
}
```

Run it: `cargo run --release -p renderfi --example guide_view3d`. It writes `out/guide/anchor3d.png`. Use an anchor for a few labels or controls. For hundreds of marks, paint them in the widget.

## The gizmo: a part you can reuse

`gizmo.rs` knows nothing about the modeler. It needs a `Camera`, a `Frame` (a pivot point and three axes) and a `Painter`. A widget with a 3D view hosts it with three calls:

1. **`Gizmo::hit(&camera, x, y)`** returns the handle under the pointer: an axis, a plane, the center or the view ring. Call it on a pointer move (for the hover highlight) and on a press.
2. **`Drag`** turns pointer positions into a `Delta`: a move, a turn or a scale, counted from where the drag began. `Drag::begin(kind, handle, frame, x, y)` starts it at the press. `drag.update(..)` runs on every move.
3. **`Gizmo::paint(painter, &camera, hot)`** draws the handles in your `paint`. `hot` is the handle to draw bright.

```rust
// from: apps/modeler/src/gizmo.rs#drag-update
    /// The change for the pointer at `(x, y)`. `flip_snap`: Ctrl is held.
    pub fn update(&mut self, cam: &Camera, x: f32, y: f32, snap: &Snap, flip_snap: bool) -> Delta {
        self.last = (x, y);
        let snapping = snap.on != flip_snap;
        match self.kind {
            Kind::Move => self.moved(cam, x, y, if snapping { snap.step } else { 0.0 }),
            Kind::Rotate => self.turned(cam, x, y, if snapping { snap.angle } else { 0.0 }),
            Kind::Scale => self.scaled(cam, x, y, if snapping { snap.scale } else { 0.0 }),
        }
    }
```

`Drag` also does the work that every modeler needs:

- **Snapping.** `Snap` holds the steps for moves, turns and scales. Ctrl flips it while it is held.
- **Typed numbers.** `drag.type_key(c)` takes digits, `.`, `-` and Backspace. The typed number replaces the amount from the pointer ("G, X, 1.5, Enter" moves exactly 1.5 along x).
- **Constraints.** `drag.constrain(Handle::Axis(i))` or `Handle::Plane(i)` changes the constraint while the drag runs. The same key again makes the drag free again.

The same `Drag` serves a dragged handle and a keyboard tool (G, R, S). The only difference is what ends it: the release of the button, or a click or Enter.

The host applies the `Delta`. In the modeler, `update_drag` asks the drag for the delta and hands it to the document. `Delta::matrix(frame, pivot)` gives it as a matrix.

```rust
// from: apps/modeler/src/viewport.rs#update-drag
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
```

Keys go to a running drag first:

```rust
// from: apps/modeler/src/viewport.rs#drag-keys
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
```

The press that starts a drag is the `press-gizmo` block above, and `g.paint(p, &cam, self.hot)` is in the `paint-tools` block. That is all the hosting code.

## Picking

**Picking** finds what is under the pointer. The modeler picks on the CPU, in `apps/modeler/crates/mesh/src/pick.rs`. That code takes plain matrices, so tests run it without a window.

- **Objects and faces: a ray cast.** `camera.ray` (or `pick::View::ray`) gives the ray through the pointer. Each mesh has a **BVH** (bounding volume hierarchy: a tree of boxes over the triangles), so a ray tests a few triangles, not all. The document builds the BVH at the first pick after a mesh changed and keeps it.
- **Vertices and edges: in screen space.** The points are projected to the screen and the nearest one within a radius in pixels wins (12 for a vertex, 10 for an edge). A vertex is "hidden" when a ray from the camera to it hits a triangle first. X-ray and wireframe views also pick hidden elements.
- **Box and lasso.** `pick::box_select` and `pick::lasso_select` return the elements inside a rectangle or an outline on screen. In object mode an object counts when the middle of its bounding box is inside.

```rust
// from: apps/modeler/src/doc.rs#pick-object
    /// The object under the pointer (a ray against the BVH of every object).
    pub fn pick_object(&mut self, view: &View, x: f32, y: f32) -> Option<(ObjectId, Vec3)> {
        let ray = view.ray(x, y);
        let targets: Vec<(ObjectId, Mat4, Arc<Bvh>)> = self.pickable().into_iter().filter_map(|(id, m)| Some((id, m, self.bvh(id)?))).collect();
        let list: Vec<(Mat4, &Bvh)> = targets.iter().map(|(_, m, b)| (*m, &**b)).collect();
        pick::pick_object(&list, &ray).map(|(i, hit)| (targets[i].0, hit.point))
    }
```

A pick on a mouse move must be fast, because it runs for the hover highlight. A ray against a BVH takes microseconds, and it needs no GPU and no wait.

### Hover on the GPU: an id picture

A click needs its answer at once, so it always uses the ray cast. The hover highlight asks at every pointer move, and it may be one frame late. For it the modeler picks on the GPU when the renderer can read pixels back. The cost of such a pick does not grow with the scene. Apps whose meshes live only on the GPU, or whose shaders move the vertices, must pick this way.

The view draws an **id picture**: the same scene, with every object (or every face of the edit mesh) in a flat color that is its number.

```rust
// from: apps/modeler/src/shading.rs#id-colors
/// An empty id picture for a view.
pub fn begin_ids(view: Mat4, projection: Mat4) -> Scene3d {
    let mut scene = Scene3d::new(0xFF00_0000, view, projection);
    scene.samples = 1;
    scene
}

/// The color that stands for the number `id` (0 is kept for "nothing").
pub fn id_color(id: u32) -> u32 {
    0xFF00_0000 | (id + 1)
}

/// The number a pixel of an id picture stands for.
pub fn id_of(pixel: u32) -> Option<u32> {
    (pixel & 0x00FF_FFFF).checked_sub(1)
}

/// Add a mesh to an id picture. `color` is [`id_color`] of the object,
/// or white for a mesh whose vertex colors are the ids of its faces.
pub fn id_mesh(scene: &mut Scene3d, mesh: &Arc<Mesh>, model: Mat4, color: u32) {
    scene.draw(mesh, model, color, DrawStyle::flat());
}
```

`Scene3d::samples = 1` turns smoothing off: every pixel has exactly the color of one draw or of the background. A `Shade::Flat` draw with alpha 255 then puts its exact 8-bit color into the picture. The depth test decides what is in front, as in the picture the user sees. `Doc::id_scene` in `doc.rs` builds the scene and an `IdMap` that says what each number stands for.

The app sends the reads and hands out the answers, once per turn of the loop, before `Views::update`:

```rust
// from: apps/modeler/src/views.rs#views-pick
    pub fn pick<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, gpu: &mut R) -> bool {
        let nodes = Views::shown(ui);
        for read in gpu.take_target_pixels() {
            for &node in &nodes {
                if ui.with_native::<Viewport, _>(node, |view, cx| view.id_result(cx, read.ticket, &read.pixels)) == Some(true) {
                    break;
                }
            }
        }
        let mut sent = false;
        for &node in &nodes {
            if !self.asked {
                ui.with_native::<Viewport, _>(node, |view, _| view.set_gpu_picking(true));
            }
            let Some(Some(request)) = ui.with_native::<Viewport, _>(node, |view, cx| view.take_id_request(cx, scale)) else { continue };
            let ticket = gpu.create_target(&request.target, request.size.0, request.size.1).ok().and_then(|()| {
                if let Some(scene) = request.scene {
                    gpu.set_target_scene(&request.target, scene);
                }
                gpu.request_target_pixels(&request.target, request.rect)
            });
            ui.with_native::<Viewport, _>(node, |view, cx| view.id_requested(cx, ticket));
            sent |= ticket.is_some();
        }
        self.asked = true;
        sent
    }
```

The steps:

1. The view wants a read when the pointer moved (`take_id_request`). It gives a new id scene only when the document, the camera or the size changed. A pointer move over a resting scene draws nothing: it reads one pixel.
2. The id picture goes to a render target of its own. No node shows it. `request_target_pixels(name, [x, y, 1, 1])` asks for the pixel under the pointer, in device pixels. The call does not wait. It returns a **ticket** that names the answer.
3. `take_target_pixels()` returns the reads that are done. The answer arrives when the GPU has finished the next frame, so the hover is **one frame late**. The view with that ticket maps the pixel to an object or a face.

Vulkan and WebGPU read targets back. On Direct3D 12 and Metal `request_target_pixels` returns `None`. The view then goes back to the ray cast for good (`id_requested` with no ticket). With the CPU renderer (a build with the feature `cpu-renderer` on a machine without a GPU) the app never calls `Views::pick`, and the views use the ray cast from the start. Vertices and edges always use the CPU: they are found by their distance on screen, which an id picture cannot tell.

`Soft3d` draws the same id picture on the CPU, so an app without a BVH can render the id scene there and read its pixels at once. The test `the_id_picture_on_the_gpu_picks_what_the_ray_cast_picks` in `tests.rs` compares the GPU's answers with the ray cast for objects and for faces.

## Undo by snapshot

The document keeps everything that undo must put back in one struct, `State`. A **snapshot** is a clone of it.

```rust
// from: apps/modeler/src/doc.rs#doc-state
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
```

A clone is cheap, because the scene holds its meshes and textures behind `Arc`: a clone copies pointers. A tool that changes a mesh makes a new mesh for that one object (`Arc::make_mut`). The other objects stay shared between all snapshots.

An edit is three calls:

```rust
// from: apps/modeler/src/doc.rs#doc-undo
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
```

- `begin_edit` keeps the state as it is now.
- The edit changes the document as often as it likes. A gizmo drag changes it on every pointer move.
- `commit(label)` compares the state with the kept one. When they differ, it puts a `Step` (label, state before, state after) into the document's `outbox`. `cancel` puts the kept state back and records nothing.

So **one drag is one step**, and Escape during a drag leaves no step. The widget calls `commit` or `cancel` when the drag ends:

```rust
// from: apps/modeler/src/viewport.rs#end-action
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
```

For a change that happens at once (add an object, delete, rename), `doc.edit(label, |d| ..)` does `begin_edit`, the change and `commit` in one call.

The document does not know the undo stack. The app takes the steps out of the outbox and records each as a **command** of the app-kit `UndoStack` (see [Undo and redo](app-kit.md#undo-and-redo)). The command is `DocStep`: undo shows the state before, redo the state after.

```rust
// from: apps/modeler/src/history.rs#doc-step
/// An edit of the document (doc.rs): the state before and after it.
/// Undo and redo show one of the two. The states share their meshes, so
/// a step costs only what the edit changed.
pub struct DocStep(pub Step);

impl Command<Modeler> for DocStep {
    fn apply(&mut self, p: &mut Parts) {
        p.doc.lock().unwrap_or_else(|e| e.into_inner()).restore(&self.0.after);
    }
    fn revert(&mut self, p: &mut Parts) {
        p.doc.lock().unwrap_or_else(|e| e.into_inner()).restore(&self.0.before);
    }
    fn label(&self) -> &str {
        self.0.label
    }
    fn size(&self) -> usize {
        // the meshes the edit made new: the ones the two states do not share
        let (before, after) = (&self.0.before.scene, &self.0.after.scene);
        let mesh_bytes = |m: &mesh::PolyMesh| m.vertex_count() * 12 + m.corner_count() * 12;
        let changed = after.iter().filter_map(|(id, o)| {
            let m = o.mesh.as_ref()?;
            let same = before.get(id).and_then(|b| b.mesh.as_ref()).is_some_and(|b| std::sync::Arc::ptr_eq(b, m));
            (!same).then(|| mesh_bytes(m))
        });
        std::mem::size_of::<Self>() + (before.len() + after.len()) * 256 + changed.sum::<usize>()
    }
}
```

```rust
// from: apps/modeler/src/history.rs#take-doc-steps
    /// Take the document's finished edits: each becomes one step.
    pub fn take_doc_steps(&mut self, doc: &Shared) {
        let steps = std::mem::take(&mut doc.lock().unwrap_or_else(|e| e.into_inner()).outbox);
        for step in steps {
            self.stack.seal();
            self.stack.record(DocStep(step));
            self.stack.seal();
        }
    }
```

`size` tells the stack how much memory a step holds, so the stack can drop old steps by size. It counts only the meshes that the two states do not share. Timeline edits and widget values are other commands on the same stack, so Ctrl+Z undoes all of them in the order they happened.

## One document, many widgets

Four views, the panels and the menus all work on one document. Its type is `Arc<Mutex<Doc>>`.

Why a mutex, when everything runs on one thread? A native widget must be `Send` (`NativeWidget: Any + Send`), because a `Ui` may move to another thread. `Rc<RefCell<Doc>>` is not `Send`, so a widget cannot hold it. `Arc<Mutex<Doc>>` is. The lock is never contended. It costs a few nanoseconds.

Each holder takes the lock for a short time:

```rust
// from: apps/modeler/src/main.rs#app-sync
    /// Finished edits go to the undo stack, and the panels show the document.
    fn sync(&mut self, ui: &mut Ui, widgets: &mut Widgets) {
        self.autokey_steps();
        self.history.take_doc_steps(&self.doc);
        let mut doc = lock(&self.doc);
        self.materials.sync(ui, widgets, &doc);
        if self.panels.sync(ui, widgets, &doc) {
            doc.trim_caches();
        }
    }

    /// Auto Key: a finished move, turn or scale puts keys at the current
    /// frame on the selected objects (its own undo step, after the move).
    fn autokey_steps(&mut self) {
        if !self.autokey {
            return;
        }
        let mut doc = lock(&self.doc);
        let moved = doc.outbox.iter().any(|s| matches!(s.label, "undo.move" | "undo.rotate" | "undo.scale" | "undo.transform"));
        if moved && doc.state.mode == doc::Mode::Object {
            let frame = self.playhead;
            anim::insert_keys(&mut doc, frame);
        }
    }
```

Two rules keep this safe. A `std::sync::Mutex` cannot be locked twice by the same thread: the second `lock()` waits forever (a deadlock), or panics.

**Rule 1: never hold the lock across a call that runs widget code.** The widgets take the lock in their callbacks. Those run inside `ui.input`, `ui.update` and `ui.needs_render`, the render calls, and `ui.with_native`. When the app holds the lock and calls one of them, the widget locks again and the app hangs. Take the lock, change the document, drop the lock, then call the UI. Calls that only set properties or data (`ui.set`, `ui.set_data`) run no widget code and are safe under the lock: `Panels::sync` above uses them.

**Rule 2: do not take the lock twice in one expression.** A guard that is not bound to a variable lives until the end of the whole statement:

```text
// hangs: the first guard is still alive when the second lock() runs
lock(&doc).select(lock(&doc).scene().active());

// also: the guard of the condition lives through the whole body
if let Some(id) = lock(&doc).edit_object() {
    lock(&doc).set_mode(Mode::Object);   // hangs
}

// right: one guard with a name, or one statement per lock
let mut d = lock(&doc);
let id = d.scene().active();
d.select(id);
```

The same holds for `match` and `for`: the guard in the head lives until the end of the body. Inside a widget there is one more reason to bind the guard. A guard from `self.doc.lock()` borrows `self`. `update_drag` above clones the `Arc` first (`let doc = self.doc.clone()`), so it can hold the guard and still change `self.action`.

The document counts its changes in `revision`. Nobody sends "changed" messages. Each view compares the revision in `take_scene`, and `Panels::sync` compares it once per frame and writes only what changed into the panels.

## Fly navigation with pointer lock

In fly mode the mouse looks around and W A S D Q E move the camera. The mouse must not stop at the screen edge, so the app **locks the pointer**: the cursor is hidden and held, and the window sends how far the mouse moved (see [Pointer lock](app-loop.md#pointer-lock)).

A widget cannot reach the window. It asks, and the app does it:

**1. The widget asks.** Shift+F starts fly mode in the widget. It emits `view.fly` with the payload `on` and asks for frame events.

```rust
// from: apps/modeler/src/viewport.rs#fly-start
            (_, Some('f'), false, true, false) => {
                self.fly = Some((0, cx.time()));
                cx.emit("view.fly", "on");
                cx.request_frame();
            }
```

**2. The app locks.** The action sets which view flies and what to ask the window for. After the events of this turn, the loop calls `window.set_pointer_lock`. When the system refuses the lock, the app ends fly mode again.

```rust
// from: apps/modeler/src/main.rs#fly-action
                "view.fly" => {
                    let on = a.payload.as_str() == Some("on");
                    self.fly = on.then_some(a.node);
                    self.want_lock = Some(on);
                }
```

```rust
// from: apps/modeler/src/main.rs#lock-pointer
        // fly mode locks the pointer: the mouse looks around
        if let Some(lock) = app.want_lock.take() {
            let locked = window.set_pointer_lock(lock);
            if lock && !locked {
                app.with_view(ui, app.fly, |v, cx| v.stop_flying(cx));
                for a in ui.take_actions() {
                    app.handle(ui, widgets, timeline, scene, &a);
                }
            }
        }
```

**3. The deltas come back.** While the pointer is locked, the window sends `PointerDelta` in place of positions. The app hands each one to the flying view. The system can end the lock at any time (the window lost the focus): `PointerLockChanged { locked: false }` ends fly mode too.

```rust
// from: apps/modeler/src/main.rs#fly-events
            // fly mode: the pointer is locked and sends its motion
            pf::Event::PointerDelta { dx, dy, .. } => {
                app.with_view(ui, app.fly, |v, cx| v.fly_look(cx, dx, dy));
                Vec::new()
            }
            pf::Event::PointerLockChanged { locked: false, .. } => {
                app.with_view(ui, app.fly, |v, cx| v.stop_flying(cx));
                ui.take_actions()
            }
```

**4. The widget moves.** The keys reach the flying view through the key routing above. The widget keeps which keys are held and moves the camera on each `Event::Frame`, by the time since the last frame. It asks for the next frame each time, so the app keeps drawing while fly mode is on.

```rust
// from: apps/modeler/src/viewport.rs#fly-frame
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
```

Escape, Enter or a click ends fly mode: the widget emits `view.fly` with `off`, and the same action unlocks the pointer.

## Materials, animations and skins

The scene (`crates/mesh/src/scene.rs`) holds what a glTF file holds, so a file goes in and out of the modeler without loss:

| in the scene | what it is |
|---|---|
| `materials` | the glTF metallic-roughness materials (`crates/mesh/src/material.rs`): factors, alpha mode, double-sided, and five maps (base color, metallic-roughness, normal, occlusion, emissive). A map (`TexRef`) names an image of `textures` and keeps its sampler (wrap, filter), its UV set and its `KHR_texture_transform`. An object names its material by index |
| `textures` | the images: the encoded file bytes and, after `files::decode_textures` (rf-image), the pixels |
| `animations` | named sets of channels (`crates/mesh/src/animation.rs`). A channel animates one property of one object (location, rotation as a quaternion, scale) or material (base color, metallic, roughness, emissive) with keys in seconds. A key goes on to the next one in a straight line, as a step, or as a cubic curve with tangents (glTF CUBICSPLINE) |
| `skins` | joints (objects of the scene) with their inverse bind matrices; a skinned object has four joints and weights per vertex |

**Colors.** Factors are linear, as in glTF; the base color and emissive texels are sRGB. A color field shows and takes sRGB (`panels::linear_color`, `shading::srgb_color`).

**glTF import** (`crates/mesh/src/gltf.rs`) follows a material's map to the glTF texture and from there to the image and the sampler. Texture `i` of a material is not image `i`: the importer reads `textures[i].source`. The mesh gets the UV set the base color map reads. `crates/mesh/src/sample.rs` makes a small glTF file in code for the tests: an embedded PNG whose texture index is not its image index, a sampler, two materials, a TRS animation with all three kinds of keys and a two-joint skin. **Export** (`crates/mesh/src/gltf_export.rs`, File > Export glTF) writes all of it into one `.glb`.

**The Materials tab** (`materials.rs`) is a tab of the bottom dock area. The list has a row per material (a swatch, the name, how many objects use it) and the buttons New, Duplicate, Delete and Assign (give it to the selected objects). The values are a `property-grid`: a drag shows live and is one undo step when it ends. Each map has a thumbnail, Load… (a file dialog), Clear, and takes an image file dropped on it (`on-drop`, `drop-accept="files"`). The image is read on a thread (`Loader::open_image`) and decoded with rf-image.

**The timeline** (`anim.rs`) shows the active animation of the scene. The `<timeline>` node has the class `tl-plain`, so the parts of a video editor (blend modes, mattes, parents, audio, shy layers) are not there. There is one layer per animated object or material, keys sit at their frames (seconds times the scene's frame rate), a step key is Hold, a cubic key is Bezier with handles a third of the way to the next key: the graph editor draws the curve that plays. The scene is the data and the timeline shows it:

- `Anim::sync` makes the timeline new when the active animation changed by other ways (an undo of a document step, a file, keys from I or K, another animation chosen);
- `Anim::write_back` puts the timeline into the scene after an edit in the timeline. That edit is the timeline's own undo step (`history.rs`); its undo writes back again.

A bezier handle keeps its slope but not its length: glTF has tangents, not handles.

The bar above the timeline chooses the animation, adds, duplicates, renames and deletes one (each one undo step), plays and pauses (Space), stops, loops, sets the speed, the frame rate and the range, inserts keys on the selected objects (I in object mode, K, or the button) and has Auto Key: a finished move, turn or scale puts keys at the current frame. Playback follows the wall clock: the frame is the start frame plus the time since Play times the frame rate and the speed, so a slow frame skips frames instead of slowing down. The frame rate is a select (23.976, 24, 25, 29.97, 30, 48, 50, 60) and a number field for any other value. Key times are in seconds, so a new rate changes only the frame numbers: the ruler, the range and the current frame are shown again at the same seconds, and the animation plays as fast as before. It is one undo step. Opening a file frames all views (`Viewport::frame_all`): the camera keeps its direction and fits the box around all visible objects, the bounding sphere in a perspective view and the box in the width and height of an orthographic view. Home and View > Frame All do the same; F frames the selection. The camera is not part of the document, so framing is not an undo step.

The Properties panel has a Material category for the active object. Its rows are fields of the schema. The select, the thumbnails and the button are markup beside the grid, and `Category::slot("prop-mat")` makes the grid move that node into the category, after the rows, so it opens and closes with the category. The section has: a select with the scene's materials (a pick is one undo step), the five map thumbnails with their image names, the color, metallic, roughness, emissive and alpha mode (the same scene material the Materials tab edits) and an Edit in Materials button that opens that tab with this material.

**Skins** are bent on the CPU (`Doc::ensure_pose`): when the joint matrices change, the draw meshes of the object are made again from the rest meshes, with one blended matrix per vertex. Nothing is done while the pose stays the same. Picking with the BVH uses the rest pose; the id picture on the GPU uses the bent mesh.

## Tests: headless, with real input

The tests in `apps/modeler/src/tests.rs` make the real app with no window: the same `App`, the same markup, the same widget. The CPU draws the views (`views.update(.., None)`). A test sends **real input**: pointer moves, presses and keys at window positions. It does not call the document directly, so it also tests hit testing, capture, the key routing and the undo stack.

Keys go the way `main()` routes them:

```rust
// from: apps/modeler/src/tests.rs#test-key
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
```

A test finds where a 3D point is in the window with the view's own camera (`T::at`), then drags there:

```rust
// from: apps/modeler/src/tests.rs#test-gizmo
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
```

The other tests cover picking in all four views, snapping, edit mode and its tools, box select, the shading keys, the camera, the outliner and the Properties panel, keyframes, the glTF sample (texture pixels in the Material view, animation values at given frames, the bent skin, a timeline edit with undo), new animations and playback, and the Materials tab with undo. One more test (`pictures`, run on request) writes pictures of each shading mode to look at. [testing.md](testing.md) describes `rf-testkit`, the driver for tests that find elements by role and text; the modeler's tests use plain `Input` values, because most of what they touch is inside one native widget.

## The modeler in a browser

The same program runs in a web page, drawn by WebGPU. `main.rs` is an `rf_app::App` (the parts of one turn of the loop: `init`, `begin`, `event`, `frame`, `timeout`), so `rf_app::run` is the loop natively and the page drives it on the web ([web.md](../platforms/web.md), "Writing an app that runs in both").

```sh
scripts/build_web.sh modeler                 # Windows: scripts\build_web.cmd modeler
python3 scripts/serve_web.py out/web/modeler # then open http://localhost:8000/
```

`scripts/test_web.sh modeler` builds it and runs it with no browser (Deno): the app starts, draws the default scene in its four views, takes pointer, wheel and key input, and writes no error to the console; with Deno's WebGPU the frames are drawn with no validation error. Then File > Open, Ctrl+O, a dropped file and File > Save run on a small fake DOM (`web/tests/files.mjs`). `scripts/test_web_browser.sh` does the same in a headless Chromium, with the browser's own file picker and downloads.

The picker opens only while the page's pointer or key event runs (a browser asks for "user activation"). That works because the web loop handles an input event at once: the menu's action, and with it `Services::open_files`, runs inside the page's handler of the pointer or key event. An app that opens a dialog later (from a timer, or after a `fetch`) gets no picker in a browser.

What is the same: the four 3D views (render targets of the built-in 3D pipeline, 4x MSAA), every shading mode, the gizmo and the edit tools, GPU picking for the hover (WebGPU reads targets back, one frame late), the dock and its layouts, the timeline and playback, undo, themes and languages.

What is different:

| part | on the web |
|---|---|
| File > Open | the browser's file picker (rf-services). A file has no path there: it comes as a `blob:` URL with its name after the `#`, and the loader reads it with `fetch` (`HttpAssets` as the URL source). Choose a `.gltf` together with its `.bin` and image files: they are found by name |
| dropped files | the same `blob:` URLs, on the outliner and on the maps of the Materials tab |
| Save, Export | a download with the suggested name (there is no save dialog), and no notification |
| loading | files arrive through `fetch`; glTF import and image decoding run on the page's thread (a large file holds the page for that time) |
| developer tools | none: rf-app has no `tools` feature on the web (no profiler, inspector or layout editor; Ctrl+Shift+P does nothing) |
| screen readers | off (rf-app's `accessibility` feature is native only here) |
| fly mode | the pointer lock of the browser: it is given only after a click |
| outliner rows dragged out | do not leave the page (a canvas starts no drag) |
| `RF_RECORD`, `MODELER_LAYOUT`, `--inspect` | no environment and no arguments: the defaults apply |

The web build has no CPU renderer, and the native build has none by default either: `cargo run -p modeler --features cpu-renderer` adds the fallback for a machine without a GPU (soft3d draws the views then).

## What to take from this

- Make a large custom view **one native widget**. Paint what belongs to the view. Use child nodes for normal controls on top of it.
- Let the widget say what to draw, and let the app fill the picture once per change, on the GPU or on the CPU, from the same `Scene3d`.
- Draw overlays with the `Painter` in screen space. A change is a repaint, never a layout.
- Send what the app must know as actions. Let the app call the widget with `with_native`.
- Keep the document in one place with a revision counter. Take the lock for a short time, and never across a call that runs widget code.
- Make undo a snapshot when the state is cheap to clone. One drag is one step.
- Test with real input, with no window.
