# Drawing: svg, image, canvas and 3D

Four ways to put pictures in a UI. Choose by who makes the picture.

| node | who makes the picture | for | changes cost |
|---|---|---|---|
| `svg` | an SVG file or text, registered once | icons, logos, simple illustrations | free to tint with `color` |
| `canvas` | your code, as path commands | charts, graphs, waveforms, grids, selection boxes | a repaint, no layout |
| `image` | your code or a decoder, as pixels | photos, video frames, 3D views | a repaint when the size is the same |
| CPU 3D view | `rf_render::soft3d` into an `image` | a 3D scene in a panel | one CPU render per change |

## svg

`<svg src="name"/>` shows a vector image. Register it first with `ui.add_svg(name, source)`, or write the SVG text in `src`.

```html
<box style="flex-direction: row; gap: 12; align-items: center; color: #4a8cff">
  <svg src="logo" style="width: 24; height: 24"/>
  <svg src='<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9" fill="currentColor"/></svg>' style="width: 24; height: 24; color: #ffa040"/>
</box>
```

- The image takes its own size unless `width` or `height` is set. It keeps its aspect ratio and is centered.
- `currentColor` in the SVG is the node's `color`, so one icon fits every theme: write `fill="currentColor"` or `stroke="currentColor"`.
- Icons on disk: read every `icons/<name>.svg` and call `add_svg(name, text)`.
- `add_svg` returns an error with line and column for broken SVG.
- Register all names before the first update. A missing name is a warning: `svg: no image named 'x' (register it with Ui::add_svg)`.

Supported elements: `svg` (also nested), `g`, `a`, `path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `defs`, `use`, `symbol` (through `use`), `linearGradient`, `radialGradient`, `stop`.
Supported properties (attributes or `style`): `fill`, `stroke`, `fill-opacity`, `stroke-opacity`, `opacity`, `fill-rule`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `color`, `display`, `transform`, `viewBox`, `preserveAspectRatio`.
Skipped without an error: `text`, `filter`, `mask`, `clipPath`, `image`, `pattern`, `marker`, `style` and unknown elements. CSS inside an SVG is not supported.

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#toolbar
const TOOLBAR: &str = r##"
<box class="app">
  <style>
    .toolbar { height: 36; padding: 0 6; gap: 4; background-color: var(--panel); border-radius: 6 }
    .tool { width: 28; height: 28; border-radius: 4; justify-content: center; align-items: center }
    .tool:hover { background-color: var(--button-hover) }
    .tool > svg { width: 18; height: 18 }
    .sep { width: 1; height: 18; margin: 0 4; background-color: var(--line) }
  </style>
  <box class="toolbar row">
    <button id="open" class="tool" on-click="file.open" tooltip="Open (Ctrl+O)" label="Open"><svg src="open"/></button>
    <button id="save" class="tool" on-click="file.save" tooltip="Save (Ctrl+S)" label="Save"><svg src="save"/></button>
    <box class="sep"/>
    <button id="undo" class="tool" on-click="edit.undo" tooltip="Undo (Ctrl+Z)" label="Undo"><svg src="undo"/></button>
  </box>
</box>"##;

/// Icons are SVG text. `currentColor` takes the node's `color`.
const ICONS: &[(&str, &str)] = &[
    ("open", r#"<path d="M3 6h6l2 2h10v11H3z"/>"#),
    ("save", r#"<path d="M5 3h11l3 3v15H5z M8 3v6h7V3 M8 21v-7h8v7"/>"#),
    ("undo", r#"<path d="M9 7 4 12l5 5 M4 12h9a5 5 0 0 1 0 10h-4"/>"#),
];

pub fn add_icons(ui: &mut Ui) {
    for (name, body) in ICONS {
        let svg = format!(
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
        );
        ui.add_svg(name, &svg).unwrap();
    }
}
```

## canvas

A canvas shows a **drawing** your code makes: a list of path commands, like a 2D canvas API.
It is drawn from the top left of the canvas's content box and clipped to it. It has no size of its own: size it with CSS.

```html
<canvas id="chart" src="cpu" style="height: 140; background-color: #1b1d21; border-radius: 6"/>
```

| `Drawing` method | meaning |
|---|---|
| `move_to(x, y)`, `line_to(x, y)` | start a subpath, add a line |
| `quad_to(cx, cy, x, y)`, `cubic_to(c1x, c1y, c2x, c2y, x, y)` | curves |
| `close()` | close the subpath |
| `rect(x, y, w, h)`, `polyline(&[(x, y)])` | shortcuts for common paths |
| `fill(color)` | fill the path made since the last fill or stroke (non-zero rule) |
| `stroke(color, width)` | stroke it (round joins and caps) |

- Colors are `0xAARRGGBB` with straight alpha. Coordinates are logical pixels.
- `fill` then `stroke` on the same path share it. A new `move_to` after drawing starts a new path.
- `ui.set_drawing(name, &drawing)` sets or replaces the drawing. It is a **repaint only**: no layout. A drawing replaced again and again (a live curve) is drawn fresh each frame, not kept in caches.
- `ui.remove_drawing(name)` removes it. Methods chain: `d.move_to(0.0, 0.0).line_to(10.0, 10.0).stroke(0xFF4A8CFF, 2.0)`.
- Get the size to draw at from the layout: `ui.layout(node).content` (width, height).
- From C: `rfSetDrawing(ctx, name, len, commands, count)` with `RfDrawCommand`s. See [C and bindings](c-and-bindings.md).

```rust
// from: crates/renderfi/examples/guide_draw.rs#chart
const CHART: &str = r##"
<box class="app">
  <style> .chart { height: 140; border-radius: 6; background-color: var(--field) } </style>
  <box class="row"><text class="title">CPU load</text><box class="grow"/><text class="muted" text={cpu.now}/></box>
  <canvas id="chart" src="cpu" class="chart"/>
</box>"##;

/// The last samples, 0.0 to 1.0.
pub struct Series {
    pub samples: VecDeque<f32>,
    pub max: usize,
}

/// Make the drawing for a canvas `w` by `h` pixels. A drawing is plain data:
/// path commands, then `fill` or `stroke`. Coordinates start at the top left
/// of the canvas.
pub fn chart_drawing(s: &Series, w: f32, h: f32) -> Drawing {
    let mut d = Drawing::new();
    for i in 1..4 {
        let y = h * i as f32 / 4.0;
        d.move_to(0.0, y).line_to(w, y).stroke(0xFF3A_3D44, 1.0);
    }
    let step = w / (s.max - 1) as f32;
    let x0 = w - (s.samples.len() - 1) as f32 * step; // newest sample at the right edge
    let points: Vec<(f32, f32)> = s.samples.iter().enumerate().map(|(i, v)| (x0 + i as f32 * step, h - v * h)).collect();
    // the area under the line, then the line itself
    d.move_to(x0, h);
    for &(x, y) in &points {
        d.line_to(x, y);
    }
    d.line_to(w, h).close().fill(0x334A_8CFF);
    d.polyline(&points).stroke(0xFF4A_8CFF, 2.0);
    d
}

/// Add a sample and draw again. `set_drawing` repaints only: no layout.
pub fn push_sample(ui: &mut Ui, s: &mut Series, value: f32) {
    s.samples.push_back(value);
    if s.samples.len() > s.max {
        s.samples.pop_front();
    }
    let chart = ui.find("chart").expect("a canvas with id chart");
    let size = ui.layout(chart).map(|l| l.content).expect("update the UI once before drawing");
    ui.set_drawing("cpu", &chart_drawing(s, size.width, size.height));
    ui.set_data("cpu.now", format!("{:.0}%", value * 100.0));
}
```

## image

`<image src="name"/>` shows pixels that the app sets with `ui.set_image(name, width, height, pixels)`.
Pixels are `Vec<u32>` of `width * height` values, rows from the top, premultiplied `0xAARRGGBB`. For opaque pictures that is the same as straight alpha.
Decode files with the decoder you like (a decoder interface in the core is [coming soon](README.md#coming-soon)).

```html
<box style="width: 240; height: 160; overflow: hidden; border-radius: 6">
  <image src="photo" fit="cover" style="flex-grow: 1"/>
</box>
```

| `fit` | meaning |
|---|---|
| `contain` (default) | the whole image, aspect kept |
| `cover` | fills the box, the rest is cut |
| `fill` | stretched to the box |
| `none` | natural size, centered |

- The image takes its pixel size unless `width` or `height` is set.
- Set the pixels **before** the first update, or you get `image: no image named 'photo' (set it with Ui::set_image)`. A 1x1 placeholder is enough.
- The same name with the same size is a repaint only: a video frame or a 3D view can update every frame. A new size changes the natural size and re-lays out.
- Backends keep the pixels by image id and upload only what changed.
- `ui.remove_image(name)` removes it.

```rust
// from: crates/renderfi/examples/guide_draw.rs#image
const VIEWER: &str = r##"
<box class="app">
  <box class="row">
    <text class="muted">Fit</text>
    <select id="fit" style="width: 110" value="contain" on-change="fit">
      <option value="contain">contain</option>
      <option value="cover">cover</option>
      <option value="fill">fill</option>
      <option value="none">none</option>
    </select>
  </box>
  <box class="card grow" style="padding: 0; overflow: hidden">
    <image id="photo" src="photo" fit="contain" class="grow"/>
  </box>
</box>"##;

/// Pixels are premultiplied 0xAARRGGBB, `width * height` of them, rows from
/// the top. Decode a file into this form with the decoder you like.
pub fn test_picture(w: u32, h: u32) -> Vec<u32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let (r, g, b) = (x * 255 / w, y * 255 / h, 160);
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            0xFF00_0000 | ((r.saturating_sub(checker)) << 16) | ((g.saturating_sub(checker)) << 8) | b
        })
        .collect()
}

pub fn show_picture(ui: &mut Ui) {
    // The same name again with the same size is only a repaint.
    ui.set_image("photo", 160, 90, test_picture(160, 90));
}

pub fn viewer_action(ui: &mut Ui, a: &Action) {
    if &*a.name == "fit" {
        let photo = ui.find("photo").unwrap();
        ui.set(photo, "fit", select::value(ui, a.node)).unwrap();
    }
}
```

## CPU 3D views

`rf_render::soft3d::Soft3d` renders lit, depth-tested meshes on the CPU (fatmap's fm3d) into pixels. Show them with an `image`. This is the reference path for 3D views and tests. GPU 3D views will use the same node later.

| item | meaning |
|---|---|
| `Soft3d::new(w, h)`, `resize(w, h)`, `size()` | the color and depth buffers. `resize` does nothing when the size is the same |
| `begin(clear_color, &view, &projection)` | clear and set the camera |
| `draw(&mesh, &model, color, light)` | a mesh lit by one directional light (`light` points into the scene) plus ambient light |
| `draw_unlit(&mesh, &model, color)` | one flat color, both sides: grids, axes, outlines |
| `pixels() -> Vec<u32>` | the picture, ready for `ui.set_image` |
| `Mesh::cube(s)`, `Mesh::grid(half, step, width)`, `Mesh::line(a, b, side, width)` | meshes. Your own: `Mesh { positions, normals, indices }` |
| `look_at(eye, target, up)`, `perspective(fov_y, aspect, near, far)`, `orthographic(half_height, aspect, near, far)`, `rotate_yx(y, x)`, `mat_mul(a, b)`, `IDENTITY4` | matrices |

Matrices are column-major (`[f32; 16]`, the glm layout), the world is right-handed with y up, depth is 0 to 1, and triangles are counter-clockwise seen from outside.
Colors are `0xAARRGGBB`.

To draw a view in a panel:

1. Put an `image` in the panel and give it `fit="fill"`, `flex-grow: 1`.
2. Set a 1x1 placeholder image before the first update.
3. After layout, read the node's size (`ui.layout(node).rect`), multiply by the window scale, `resize`, draw, and `set_image` with that size.
4. Redraw only when the camera, the scene or the size changed.
5. Orbit and zoom with `on-drag` and `on-press` actions on the image or its container.

```rust
// from: crates/renderfi/examples/guide_draw.rs#view3d
const VIEW: &str = r##"
<box class="app">
  <style> .frame { border-radius: 6; overflow: hidden; border-width: 1; border-color: var(--line) } </style>
  <box class="row"><text class="title">Perspective</text><box class="grow"/><text class="muted">drag to orbit</text></box>
  <box class="frame grow">
    <image id="view" src="view" fit="fill" class="grow" on-drag="view.drag"/>
  </box>
</box>"##;

/// A 3D view is an `image` that the app fills. Soft3d draws on the CPU;
/// a GPU renderer can fill the same node later.
pub struct View3d {
    r3d: Soft3d,
    mesh: Mesh,
    pub yaw: f32,
    pub pitch: f32,
    /// Where the last drag step ended: drag actions give the offset from the start.
    last: (f32, f32),
}

impl View3d {
    /// Call it before the first `Ui::update`: an `image` needs pixels from the start.
    pub fn new(ui: &mut Ui) -> View3d {
        ui.set_image("view", 1, 1, vec![0xFF2C_2F36]);
        View3d { r3d: Soft3d::new(1, 1), mesh: Mesh::cube(1.0), yaw: 0.6, pitch: 0.4, last: (0.0, 0.0) }
    }

    /// Draw the scene at the size of the node, in device pixels (`scale` is 2.0 on a HiDPI screen).
    pub fn render(&mut self, ui: &mut Ui, scale: f32) {
        let Some(node) = ui.find("view") else { return };
        let Some(rect) = ui.layout(node).map(|l| l.rect) else { return };
        let (w, h) = ((rect.width * scale).round().max(1.0) as u32, (rect.height * scale).round().max(1.0) as u32);
        self.r3d.resize(w, h); // no work when the size is the same
        let eye = [4.0 * self.yaw.cos(), 2.2 + self.pitch, 4.0 * self.yaw.sin()];
        self.r3d.begin(0xFF2C_2F36, &look_at(eye, [0.0, 0.8, 0.0], [0.0, 1.0, 0.0]), &perspective(0.8, w as f32 / h as f32, 0.1, 50.0));
        self.r3d.draw_unlit(&Mesh::grid(3.0, 1.0, 0.02), &IDENTITY4, 0xFF4A_4F5A);
        let mut model = rotate_yx(0.3, 0.0);
        model[13] = 1.0; // move the cube up: it stands on the grid
        self.r3d.draw(&self.mesh, &model, 0xFFCC_8844, [-0.4, -1.0, -0.7]);
        ui.set_image("view", w, h, self.r3d.pixels());
    }

    /// Orbit while the user drags the view.
    pub fn action(&mut self, a: &Action) -> bool {
        if &*a.name != "view.drag" {
            return false;
        }
        if a.event == "drag-start" {
            self.last = (0.0, 0.0);
        }
        self.yaw -= (a.dx - self.last.0) * 0.01;
        self.pitch = (self.pitch + (a.dy - self.last.1) * 0.01).clamp(-1.0, 1.5);
        self.last = (a.dx, a.dy);
        true
    }
}
```

A bigger example is the modeler (`apps/modeler/src/views.rs`): four views that follow the timeline.
