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
- An SVG file is also a picture for CSS: `background: url(icons/dots.svg)`, `mask: url(icons/star.svg) center / contain no-repeat`, `border-image-source`. It is drawn as vectors at the size CSS gives it, and `currentColor` in it is black, as in browsers. See [Pictures in url()](css.md#pictures-in-url).
- `var(--name, fallback)` in `fill` or `stroke` reads the custom property `--name` of the node, so a theme can colour parts of an icon: `.logo { --rf-accent: #e0a000 }`. Custom properties set inside the SVG work too.

Supported elements: `svg` (also nested), `g`, `a`, `switch`, `path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `defs`, `use`, `symbol`, `linearGradient`, `radialGradient`, `stop`, `pattern`, `clipPath`, `mask`, `marker`, `filter`, `image` (embedded `data:` URLs only, also SVG), `text` and `tspan` (one line per chunk), `style` (CSS with simple selectors: type, `.class`, `#id`, `[attr]`, descendant and child).
Filters use the same effect layers as CSS `filter`: blur, offset, flood, colour matrix, linear component transfer, composite, merge, blend and drop shadow work; a part that cannot be drawn (an inner shadow, turbulence) is left out and the content still shows. CSS filter functions work in `style="filter: ..."`.
A `mask` reads the luminance of its whole picture times its alpha, so a black shape on a white one cuts a hole. With `mask-type: alpha` it reads the alpha only. `maskUnits`, `maskContentUnits` and the mask region (`x`, `y`, `width`, `height`) work, and a mask and a `clip-path` on one element both cut.
Supported properties (attributes, `style` or `<style>`): `fill`, `stroke`, `fill-opacity`, `stroke-opacity`, `opacity`, `fill-rule`, `clip-rule`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`, `stroke-dashoffset`, `color`, `display`, `visibility`, `transform`, `viewBox`, `preserveAspectRatio`, `clip-path`, `mask`, `mask-type`, `filter`, `mix-blend-mode`, `paint-order`, `vector-effect` (`non-scaling-stroke`: the stroke width is in px on screen, at any size of the picture), `marker`, `marker-start`, `marker-mid`, `marker-end`, `overflow`, `font`, `font-family`, `font-size`, `font-weight`, `font-style`, `letter-spacing`, `text-anchor`. Colours: names, `#rgb`, `rgb()`, `hsl()`.
The elements inside an inline `<svg>` are part of its picture, not nodes: the svg is one node, and the page's CSS reaches the elements through shape rules ([SVG paint](css.md#svg-paint)): their paint, `display`, `visibility`, `opacity`, `transform` with `transform-box` and `transform-origin`, custom properties, and transitions and animations of these. A class change on the svg node or a node above it makes the picture again; an idle picture costs nothing. Tools can still see them. `ui.dump_tree()` (and so `rf-inspect tree` and the text of a golden) prints each element that is drawn on a line of its own under the svg node, with its tag, id, classes and box in page coordinates. The line starts with `~`, so it is not taken for a node:

```text
  svg #face .mood [10 10 40x40] src="inline-svg:100000002" ...
    ~ g .mood-body [21 24 9x9]
      ~ circle .mood-white [21 24 9x9]
      ~ circle #p .mood-pupil [24 27 3x3]
```

The box is the one Chromium gives the element in `getBoundingClientRect`: its geometry (its fill, without the stroke), after the `viewBox` and every `transform`, placed where the picture is drawn in the node's content box. On a node under a CSS transform (its own or one above it) it is the upright box around the element as drawn, as for the nodes. A group's box goes around its children. An element that is not drawn has no line: one inside `defs`, a `clipPath`, a `mask`, a `symbol`, a `pattern` or a `marker`, a gradient and its `stop`s, and one that `display: none` hides (from its attribute or a page rule, on it or on a group around it). On a page of the HTML preset such an element has a line with the box `[0 0 0x0]`, in document order, as getBoundingClientRect gives in a browser and as a hidden node has. The box of a `text` is the one of its glyphs, laid out as they are drawn: their advance (with `letter-spacing`), placed by `text-anchor`, from the font's ascent above the baseline to its descent below, both in whole pixels of the font as drawn, as in Chromium. The numbers depend on the font: renderfi's `sans-serif` (Noto Sans) is taller than Arial. A `tspan` has no line. The lines are made only when the tree is dumped: the picture is built again for them, and frames pay nothing. An `<svg src="...">` shows a file, as an `<img>` does on the web: it has no lines.

Not supported: SMIL animation, `foreignObject`, `textPath`, files or URLs in `image`. The outer `svg` does not cut what reaches outside it: the node does, with its own `overflow`. Style and animate an icon with CSS on the `svg` node or its parents: `color` (for `currentColor`), `fill`, `stroke`, `stroke-width` and the other SVG paint properties ([SVG paint](css.md#svg-paint)), `opacity`, `transform`; and its parts with page rules for the shapes inside (`.mood--sleepy .eye { display: none }`).

```rust
// from: crates/renderfi/examples/guide_dialogs.rs#toolbar
const TOOLBAR: &str = r##"
<box class="app">
  <style>
    .toolbar { height: 36; padding: 0 6; gap: 4; background-color: var(--rf-panel); border-radius: 6 }
    .tool { width: 28; height: 28; border-radius: 4; justify-content: center; align-items: center }
    .tool:hover { background-color: var(--rf-button-hover) }
    .tool > svg { width: 18; height: 18 }
    .sep { width: 1; height: 18; margin: 0 4; background-color: var(--rf-line) }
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
| `fill_rect(x, y, w, h, color)`, `fill_round_rect(x, y, w, h, radius, color)` | fill a box now, apart from the path. Cheap (no path to rasterize): use it for many boxes, like bars and cells |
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
  <style> .chart { height: 140; border-radius: 6; background-color: var(--rf-field) } </style>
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
To show an image **file**, let renderfi decode it: see [Image files](#image-files).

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
| `scale-down` | `none` or `contain`, the smaller |

- `fit` is the markup spelling of CSS `object-fit`. When CSS sets `object-fit`, it wins. An `<img>` of the [HTML preset](porting-from-the-web.md) fills its box (`fill`), as on the web.
- `object-position` places the picture in the box, like `background-position`: `left top`, `right 20%`, `10px 50%`. Default: the center. It animates.
- `image-rendering: pixelated` (or `crisp-edges`) scales the picture with the nearest pixel, so pixel art stays sharp. It is inherited. `auto`, `smooth` and `high-quality` filter it.

```css
.avatar { width: 48px; height: 48px; object-fit: cover; object-position: top }
.sprite { width: 64px; height: 64px; image-rendering: pixelated }
```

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

/// A small PNG file, so this recipe needs no fixture. A real app has its own files.
pub fn write_test_png(path: &Path) {
    let (w, h) = (160u32, 90u32);
    let mut surface = Surface::new(w, h);
    let (pixels, stride) = surface.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            let (r, g) = ((x * 255 / w).saturating_sub(checker), (y * 255 / h).saturating_sub(checker));
            pixels[(y * stride + x) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | 160;
        }
    }
    surface.save(path).unwrap();
}

/// Decode a file and show it in `<image src="photo"/>`. PNG, JPEG, GIF, WebP, TIFF, BMP, ICO,
/// TGA, QOI, PSD, HDR and DDS work; animated files play. On an error the image stays as it
/// was, and you get the reason.
pub fn show_picture(ui: &mut Ui, path: &Path) -> Result<(), rf_image::Error> {
    ui.load_image_file("photo", path) // from memory: ui.load_image("photo", &bytes)
}

pub fn viewer_action(ui: &mut Ui, a: &Action) {
    if &*a.name == "fit" {
        let photo = ui.find("photo").unwrap();
        ui.set(photo, "fit", select::value(ui, a.node)).unwrap();
    }
}
```

## Image files

`rf-image` decodes image files with no dependencies: PNG and APNG, JPEG (baseline, progressive, lossless, arithmetic coded, 12-bit), GIF, WebP (lossless, lossy, alpha, animated), TIFF, BMP, ICO, TGA, QOI, PSD, HDR and DDS (BC1 to BC7). The output is premultiplied `0xAARRGGBB`, upright (EXIF orientation is applied), and goes to the `image` node without a copy.

- **Colour.** Files with an ICC profile (sRGB, Display P3, Adobe RGB and other matrix profiles) or PNG `gAMA`/`cHRM` are converted to sRGB. sRGB files cost nothing extra. `DecodeOptions::color = ColorMode::Raw` keeps the stored values.
- **Depth.** 16-bit and float files are reduced to 8 bits. HDR values above 1.0 are tone mapped (ACES by default, `DecodeOptions::tone_map`). An app that wants the deep samples calls `Registry::decode_deep`: a `DeepImage` of 16-bit (`Rgba16`) or half-float linear (`RgbaF16`) samples.

| function | what it does |
|---|---|
| `ui.load_image(name, &bytes)` | decode a file in memory and show it in `<image src="name"/>` |
| `ui.load_image_file(name, path)` | the same from a file. The extension helps formats without a signature (TGA) |
| `ui.load_image_async(name, bytes)`, `ui.load_image_file_async(name, path)` | decode on up to 4 worker threads. The image appears at the first `update` after the decode |
| `ui.images_loading()` | how many async loads are not shown yet |
| `ui.set_image_loaded_callback(f)` | `f` runs on a worker when a decode ends: wake the event loop (`rf_platform::Waker`) |
| `ui.image_codecs()`, `ui.image_codecs_mut()` | the registry of image decoders and encoders |

- On failure the image stays as it was, the error is returned (and reported as a warning). A bad file never panics: sizes are limited (65535 per side) and checked against the file size.
- The latest `load_image*`, `set_image` or `remove_image` of a name wins over an older async load.
- Errors never panic: a fuzz test mutates every test file of every format.
- C: `rfLoadImage(ctx, name, len, bytes, count)` (decodes on the calling thread; `RF_ERROR_PARSE` with the reason in `rfGetLastError`).

### Animated images

GIF, APNG and animated WebP files play by themselves: load them like any image.

```html
<box class="row">
  <image src="spinner.gif"/>
  <image id="clip" src="clip.webp" playing="false"/>
</box>
```

- The frames follow the UI clock (`ui.now()`, or `set_time` in tests). `update` shows a frame when it is due; the frames after it are decoded ahead on the image worker threads, so the UI thread never waits.
- An animation plays only while one of its `image` nodes is on screen and has `playing="true"` (the default). Off screen or paused, it waits on its frame and costs nothing; it goes on where it stopped.
- `ui.next_frame_in()` tells an event loop how long it may sleep until the next frame (rf-app's `AppWindow::timeout` uses it). `ui.is_animating()` stays false for animated images, so a window with a GIF is idle between frames.
- Each frame updates the same image (same id, new version): a GPU backend uploads only the new frame.
- Small animations (up to 64 MB of pixels) keep all frames after the first pass; bigger ones decode as they play.
- The loop count of the file is kept; after the last pass the last frame stays. `ui.animation_frame(name)` gives the frame on screen and the frame count. `set_image` or `remove_image` stops the animation.

A viewer that loads a real file (the recipe first writes a PNG with `Surface::save`, so it needs no fixture):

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

/// A small PNG file, so this recipe needs no fixture. A real app has its own files.
pub fn write_test_png(path: &Path) {
    let (w, h) = (160u32, 90u32);
    let mut surface = Surface::new(w, h);
    let (pixels, stride) = surface.pixels_mut();
    for y in 0..h {
        for x in 0..w {
            let checker = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 24 };
            let (r, g) = ((x * 255 / w).saturating_sub(checker), (y * 255 / h).saturating_sub(checker));
            pixels[(y * stride + x) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | 160;
        }
    }
    surface.save(path).unwrap();
}

/// Decode a file and show it in `<image src="photo"/>`. PNG, JPEG, GIF, WebP, TIFF, BMP, ICO,
/// TGA, QOI, PSD, HDR and DDS work; animated files play. On an error the image stays as it
/// was, and you get the reason.
pub fn show_picture(ui: &mut Ui, path: &Path) -> Result<(), rf_image::Error> {
    ui.load_image_file("photo", path) // from memory: ui.load_image("photo", &bytes)
}

pub fn viewer_action(ui: &mut Ui, a: &Action) {
    if &*a.name == "fit" {
        let photo = ui.find("photo").unwrap();
        ui.set(photo, "fit", select::value(ui, a.node)).unwrap();
    }
}
```

Large files should not stall the window. Decode in the background, and show a placeholder first:

```rust
// from: crates/renderfi/examples/guide_draw.rs#image-async
/// Big files decode on worker threads, so the window does not stall. The image
/// shows at the first `update` after its decode ends. Put a placeholder first.
pub fn load_in_background(ui: &mut Ui, path: PathBuf, wake: impl Fn() + Send + Sync + 'static) {
    ui.set_image("photo", 1, 1, vec![0xFF20_2226]);
    ui.set_image_loaded_callback(wake); // runs on a worker: wake the event loop (rf_platform::Waker)
    ui.load_image_file_async("photo", path); // or load_image_async(name, bytes)
    // ui.images_loading() is the number of loads not shown yet. A later load or set_image of the same name wins.
}
```

**Adding a format.** A format is a `DecoderProvider`: an id, a name, extensions, `sniff` (does the header match, from the first 64 bytes), optionally `probe` (the size without decoding) and `decode`. A file is matched by its signature first and its extension second. A provider that answers `Unsupported` lets the next matching one try, so your decoder may handle only some variants. A panic in a provider becomes an error. `add_decoder_first` puts yours before the built-in ones (to replace a format, use the same id).

```rust
// from: crates/renderfi/examples/guide_draw.rs#image-decoder
/// A new file format is a `DecoderProvider`. This one reads "RFPX": the four letters, width and height
/// as u16 (little endian), then RGB bytes.
pub struct RfpxDecoder;

impl DecoderProvider for RfpxDecoder {
    fn id(&self) -> &'static str {
        "rfpx"
    }
    fn name(&self) -> &'static str {
        "RFPX image"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rfpx"]
    }
    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"RFPX") // formats without a signature return false and match by extension
    }
    fn decode(&self, source: &Source<'_>, _options: &DecodeOptions) -> rf_image::Result<ImageBuf> {
        let b = source.bytes();
        let (w, h) = (u16::from_le_bytes([b[4], b[5]]) as u32, u16::from_le_bytes([b[6], b[7]]) as u32);
        let pixels = b[8..].chunks(3).filter(|c| c.len() == 3).map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
        ImageBuf::new(w, h, pixels) // premultiplied 0xAARRGGBB, rows from the top, upright
    }
}

/// Decoders are tried in order: put yours before the built-in ones to replace a format.
pub fn add_rfpx(ui: &mut Ui) {
    ui.image_codecs_mut().add_decoder_first(Arc::new(RfpxDecoder));
}
```

## Render targets

A **render target** is a named texture that the renderer owns. `<image src="name"/>` shows it exactly like app pixels (fit, clip, corner radius), so the UI does not care where the pixels come from. Sizes are device pixels.

There are three ways to fill a target:

1. **A node's picture** (UI to texture): `ui.render_node_to_target(name, node, scale, clear)` draws a node and its subtree into the target: thumbnails, cached panels. `ui.render_to_target(name, display_list, ...)` takes any display list. The CPU renderer draws these jobs in `render_into`. A GPU app takes them with `ui.take_target_jobs()` and gives each to its backend (`run_target_job`).
2. **A 3D scene** with the built-in pipeline. A `rf_render::scene3d::Scene3d` is a camera and a list of draws (mesh, model matrix, color, style). `scene.lit(..)` adds a lit mesh, `scene.unlit(..)` one in a flat color, and `scene.draw(mesh, model, color, DrawStyle { .. })` anything else: lines and points with a size in pixels, studio and matcap shading, culling, depth test and depth write, a depth bias, and outlines (`inflate`). The CPU (`Soft3d::render(&scene)`) and the GPU (`set_target_scene(name, scene)`: 4x MSAA, depth) draw the same scene to the same picture, so you write the view code once. `scene.draw_textured(.., &texture)` puts a `Texture3d` on a mesh (CPU, Vulkan, Direct3D 12, Metal and WebGPU). Make a texture with `Texture3d::new(width, height, pixels)`; its `wrap` (repeat, clamp, mirror) and `nearest` (no smoothing) say how it is read. `scene.draw_material(mesh, model, style, &material)` lights a mesh per pixel with a `Material3d`, a glTF metallic-roughness material: base color, metallic and roughness factors, and base color, metallic-roughness, normal, occlusion and emissive maps, an alpha mode (opaque, mask, blend) and double sided faces. It uses the studio lights of the scene (`light`, `ambient`). The formula is in the doc of `Material3d`. The CPU, Vulkan, Direct3D 12, Metal and WebGPU draw it; textures are uploaded once per renderer, so several views share them. When a renderer cannot make a texture (too large, out of memory; on WebGPU: more than 8192 texels on a side) it prints a warning once (on the web: in the browser's console) and draws the mesh in its base color factor. On the web the 3D pipeline gives the same pixels as Vulkan (`examples/web_3d`, tested by `scripts/test_web.sh`). For picking, draw ids as flat colors with `scene.samples = 1` into a target and ask for the pixel under the pointer with `gpu.request_target_pixels(name, [x, y, 1, 1])`; the answer comes from `gpu.take_target_pixels()` a frame later (Vulkan and WebGPU; `None` elsewhere: then render the same scene with `Soft3d` and read its pixels). The modeler does this (`apps/modeler/src/views.rs`).
3. **Your own renderer**: `gpu.set_target_renderer(name, Some(callback))`. The callback gets the backend's native handles (on Vulkan a `rf_vulkan::TargetPass`: instance, device, the frame's command buffer, the target's image and view, format, size, frame index) in each frame that shows the target while it is dirty. Rust only: the C API has no GPU backend yet.

`ui.create_target(name, w, h)` makes the image of a target (the same size again does nothing; a new size loses the content). `ui.target_size(name)`, `ui.destroy_target(name)`. Destroying a target is one call: the UI queues a job, and the backend frees its texture when the app hands the jobs on (`take_target_jobs`, `run_target_job`), as it does for drawings. A scene or a callback runs only in a frame that shows its target while the target is dirty (`gpu.mark_target_dirty(name)`, a new scene, a new size). A frame without dirty targets does no target work.

The image node's `opacity` fades a target like any picture. A target shown smaller than it is, is read from its mipmaps (made on the GPU, only in such frames), so a thumbnail of a large view does not flicker. Scenes are lit with the normal matrix: a model stretched along one axis is lit right.

C: `rfCreateTarget`, `rfResizeTarget`, `rfDestroyTarget` and `rfRenderNodeToTarget`.

```rust
// from: crates/renderfi/examples/guide_draw.rs#targets
/// A render target is a named texture that the renderer fills. `<image src="thumb"/>` shows it
/// like any image (fit, clip, radius). Sizes are in device pixels.
pub fn thumbnail(ui: &mut Ui, panel: NodeId) {
    ui.create_target("thumb", 160, 100); // before the first update that shows it
    // UI to texture: draw a node and its subtree (a thumbnail, a cached panel).
    // The CPU renderer does it in render_into; a GPU app gives ui.take_target_jobs() to its backend.
    ui.render_node_to_target("thumb", panel, 1.0, 0xFF00_0000).unwrap();
}

/// A 3D view described once as a `Scene3d`. With a GPU renderer the scene goes to a target (4x MSAA, no
/// pixels copied). Without one, the CPU draws the same scene into image pixels.
pub fn show_scene<R: RenderTargets>(ui: &mut Ui, name: &str, scene: &Scene3d, size: (u32, u32), gpu: Option<&mut R>, soft: &mut Soft3d) {
    match gpu {
        Some(gpu) => {
            ui.create_target(name, size.0, size.1);
            gpu.set_target_scene(name, scene.clone());
        }
        None => {
            soft.resize(size.0, size.1);
            soft.render(scene);
            ui.set_image(name, size.0, size.1, soft.pixels());
        }
    }
}

/// Bring your own engine: the callback gets the native Vulkan handles (device, the frame's command
/// buffer, the target's image and view, size, frame index) in each frame that shows the target
/// while it is dirty. Rust only for now: the C API has no GPU backend yet.
pub fn custom_renderer(gpu: &mut VulkanRenderer) {
    gpu.set_target_renderer("engine", Some(Box::new(|pass: &TargetPass| {
        let _ = (pass.command_buffer, pass.image, pass.view, pass.width, pass.height, pass.frame_index);
        // record your commands into pass.command_buffer
    })));
    gpu.mark_target_dirty("engine"); // draw again in the next frame
}
```

## CPU 3D views

`rf_render::soft3d::Soft3d` renders lit, depth-tested meshes on the CPU (fatmap's fm3d) into pixels. Show them with an `image`. This is the reference path for 3D views and tests. GPU 3D views will use the same node later.

| item | meaning |
|---|---|
| `Soft3d::new(w, h)`, `resize(w, h)`, `size()` | the color and depth buffers. `resize` does nothing when the size is the same |
| `begin(clear_color, &view, &projection)` | clear and set the camera |
| `draw(&mesh, &model, color, light)` | a mesh lit by one directional light (`light` points into the scene) plus ambient light |
| `draw_unlit(&mesh, &model, color)` | one flat color, both sides: grids, axes |
| `draw_styled(&mesh, &model, color, &style)` | any `DrawStyle` (see `rf_render::scene3d`): lines, points, shading, culling, depth states, outlines |
| `pixels() -> Vec<u32>` | the picture, ready for `ui.set_image` |
| `Mesh::cube(s)`, `Mesh::grid(half, step, width)`, `Mesh::line(a, b, side, width)` | meshes (`Mesh::sphere(radius, rings)` too). Your own: `Mesh { positions, normals, indices, ..Mesh::default() }`; `colors` gives each vertex a color |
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
  <style> .frame { border-radius: 6; overflow: hidden; border-width: 1; border-color: var(--rf-line) } </style>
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

`rf_app::Renderer::gpu()` gives the GPU renderer when Vulkan runs, so one function can fill a target on the GPU or draw pixels on the CPU. A bigger example is the modeler (`apps/modeler/src/views.rs`): four views that follow the timeline.
