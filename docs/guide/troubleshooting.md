# Troubleshooting

Where problems show up, and what to do first:

| where | how you see it |
|---|---|
| markup that does not load | `load_markup` returns `Err(Vec<Diagnostic>)`: lines of `line:col: message`. Nothing was created |
| CSS that does not parse | `set_stylesheet` returns `Err(Vec<Diagnostic>)` and changes nothing. In `<style>` it is a markup error |
| a bad value or name in a stylesheet, a missing image, a missing `@keyframes` | `ui.take_warnings()` (each message once). **Print them** in your loop |
| a queued change from another thread that failed | `ui.take_errors()` |
| in C | `RF_ERROR_PARSE` and `rfGetLastError` |

Three tools to look at a UI without guessing:

- `ui.dump_tree()`: one line per node with type, `#id`, `.classes`, `[x y w h]` and the properties set on it.
- `ui.dump_accessibility()`: roles, names, values, states and actions, like a screen reader sees it.
- `ui.set_debug_overlay(true)`: outlines and labels the hovered node in a window.

The blocks marked `bad` on this page really fail. The tests check the messages.

## Markup does not load

### unknown element

Tag names are node type names. `div`, `p`, `img` and `a` do not exist until the HTML preset is on (`<link rel="preset" href="html">`). `button`, `select` and the other widgets exist only after `Widgets::install(&mut ui, &WidgetsInfo::default())`. In a page of the HTML preset an unknown element is no error: it is an inline element, like a span, with a warning (see [Porting from the web](porting-from-the-web.md#elements-that-html-does-not-know)).

```html bad
<box><div>Hello</div></box>
```

```text
1:6: unknown element <div>
```

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-button
/// `button`, `select`, `slider`, `checkbox` and the other widgets are types of
/// rf-widgets. Register them before the markup that uses them.
pub fn button_needs_widgets() {
    let mut ui = Ui::new();
    let problems = ui.load_markup("<box><button/></box>").unwrap_err();
    assert_eq!(problems[0].to_string(), "1:6: unknown element <button>");

    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    assert!(ui.load_markup("<box><button/></box>").is_ok());
}
```

### unknown attribute

Attribute names are property names. There is no `hidden`, `tabindex`, `href` or `onclick` (the HTML preset maps the first three: see [porting from the web](porting-from-the-web.md#attributes)). Use `display: none`, `focusable`, and `on-click="action.name"`. `data-*` and `aria-*` attributes are free: any node keeps them.

```html bad
<box data-id="7" hidden onclick="save()"/>
```

```text
1:18: unknown attribute 'hidden'
1:25: unknown attribute 'onclick'; did you mean 'on-click'?
```

An unknown property **inside** `style="..."` is reported as `unknown attribute 'style'`. Look at the declarations in it:

```html bad
<box style="width: 20; float: left"/>
```

```text
1:6: unknown attribute 'style'
```

### wrong value

```html bad
<box style="width: wide; flex-direction: row"/>
```

```text
1:6: attribute 'style': expected a length value, got string
```

### quotes, tags and entities

Attribute values must be quoted. Every tag must be closed. A bare `&` must be `&amp;`.

```html bad
<box width=100><text>Fish & chips</box>
```

```text
1:12: attribute values must be quoted; write width="100"
1:27: a bare '&' is not allowed; write &amp; for a literal '&'
1:34: expected </text> (opened at 1:16), found </box>
```

### two roots

```html bad
<box/><box/>
```

```text
1:7: markup must have exactly one root element, found 2; wrap them in <box>
```

### scripts and doctypes

renderfi runs no code itself. Handle events with `on-*` actions in your host code. A `<script>` is a section for a script host of the app and needs the `type` of its language ([scripting](scripting.md#script-sections-in-markup)).

```html bad
<box><script>run()</script></box>
```

```text
1:6: <script> needs type="...": the MIME type of a script language that has a host, like type="text/angelscript" (renderfi runs no code itself; see docs/guide/scripting.md)
```

### bindings

A binding is `attr={data.path}`. Braces in text content are plain text. `item` works only inside `repeat`.

```html bad
<box><text text={item.name}/><text text={a b}/><repeat/></box>
```

```text
1:12: text={item.name}: item.* only works inside <repeat each={...}>
1:36: text={a b}: two values with no operator between them (at character 3)
1:48: <repeat> needs each={list.path} (a data path)
```

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-braces
/// Braces in text content are bindings, as in JSX. A brace that is text is written `&#123;` and `&#125;`.
pub fn braces_in_text_are_bindings() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><text>{greeting}, Ada</text><text>fn main() &#123;&#125;</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("greeting", "Hello");
    ui.update(200.0, 100.0);
    let dump = ui.dump_tree();
    assert!(dump.contains(r#"text="Hello, Ada""#) && dump.contains(r#"text="fn main() {}""#), "{dump}");
    // a brace that is not closed, or text that is no expression, is a load error that says so
    let e = ui.load_markup("<box><text>fn main() {}</text></box>").unwrap_err();
    assert_eq!(e[0].to_string(), "1:6: fn main() {}: empty braces in a text: put an expression between them, or write &#123;&#125; for braces as text (at character 1)");
}
```

## Warnings from `take_warnings()`

### unknown or bad CSS values

A bad value is skipped and reported once. The rest of the rule still works.

```css bad
.card { shape-outside: circle(50%); width: wide; gap: 4 8 }
```

```text
CSS: unknown property 'shape-outside'
CSS: width: wide: expected a length value, got string
```

The full list of what is and is not supported is in [CSS](css.md#what-is-not-supported).

### `flex: 1` does nothing

`flex: 1` works: it is `flex-grow: 1; flex-shrink: 1; flex-basis: 0%`. A child only grows into free space along its parent's main axis. Check these:

- The default `display` is `flex` with `flex-direction: row`. To grow in height, give the parent `flex-direction: column`.
- The parent must have room to share. A column with no height (and no parent that stretches it) is only as tall as its content, so there is nothing to grow into. Give the parent a size, or `flex: 1` too.
- A `width` or `height` on the child does not stop it from growing, but a `max-width` or `max-height` does.

### `var()` has no effect

- `var()` works in stylesheets only, not in `style="..."`, attributes or `ui.set`.
- A variable that is not defined and has no fallback drops the whole declaration, silently. Check the name, and give a fallback: `var(--rf-accent, #4a8cff)`.
- Variables are inherited from ancestors. A variable defined on a sibling or a child is not visible.

### missing pictures

```html bad
<box><svg src="logo"/><image src="photo"/></box>
```

```text
svg: no image named 'logo' (register it with Ui::add_svg)
image: no image named 'photo' (set it with Ui::set_image)
```

Register SVGs (`ui.add_svg`) and set images (`ui.set_image`) **before** the first update. Each warning is shown once, so a later fix does not clear it.

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-image
/// An `<image>` needs its pixels before the first update. A placeholder is enough.
pub fn image_without_pixels() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><image src="photo"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.take_warnings(), ["image: no image named 'photo' (set it with Ui::set_image)"]);

    ui.set_image("photo", 1, 1, vec![0xFF00_0000]); // now it is there
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty()); // (each warning is reported once)
}
```

### animations and transitions

```html bad
<box style="animation: spin 1s; transition: colour 1s"/>
```

```text
transition: 'colour' is not an animatable property or a time/easing
animation: no @keyframes named 'spin'
```

### data lists

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-row-key
/// Row keys become parts of signal paths (`people.p1.name`): letters, digits, `_` and `-` only.
pub fn row_key_with_a_space() {
    let mut ui = Ui::new();
    let root = ui.load_markup("<box><repeat each={people}><text text={item.name}/></repeat></box>").unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("people", vec![Row::new("Ada Lovelace").with("name", "Ada")]);
    ui.update(200.0, 100.0);
    let warnings = ui.take_warnings();
    assert_eq!(warnings, ["list people: the row key 'Ada Lovelace' is not a name (letters, digits, '_' and '-'): its fields are 'people.<key>.<field>' signals, and no expression or set_data can name these"]);
}
```

Row keys become parts of data paths, so they must be letters, digits, `_` and `-`. Use ids (`p1`, `42`), not names.

### a stylesheet with errors

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-stylesheet
/// `set_stylesheet` returns the problems of a bad stylesheet and changes nothing.
pub fn stylesheet_errors_change_nothing() {
    let mut ui = Ui::new();
    ui.set_stylesheet("theme", ".a { color: #ff0000 }").unwrap();
    let problems = ui.set_stylesheet("theme", ".a::spelling-error { color: blue }").unwrap_err();
    assert_eq!(problems[0].to_string(), "1:3: the pseudo-element '::spelling-error' is not supported; supported: ::before, ::after, ::first-line, ::first-letter, ::marker, ::placeholder, ::selection, ::backdrop, ::details-content, ::file-selector-button, ::part(name), ::-webkit-scrollbar and its parts, ::view-transition-old(name) and the other view transition parts; the rule was skipped");
    assert_eq!(ui.stylesheet_names().collect::<Vec<_>>(), ["theme"]); // the old sheet is still in place
}
```

## Nothing shows, or it looks wrong

| symptom | cause and fix |
|---|---|
| a black window | no `set_root`, or no `update` before drawing. `render`, `render_into`, `needs_render` and `prepare_frame` all update |
| text is invisible | the default text color is `#e6e6e6` on a transparent background, and the window clears to black. Set a `background-color` on the root and a `color` that contrasts |
| the root is the size of the window, a child is 0 px | a `box` takes the size of its content. A child with only floating or absolute children has no content. Give it a size or `flex-grow: 1` |
| a text fills the whole height of its row | `align-items` defaults to `stretch`. Use `align-items: center` on the row, or `align-self: flex-start` on the text |
| a box shrinks below its `width` | `flex-shrink` defaults to 1. Set `flex-shrink: 0`, or `min-width` |
| a `%` height does nothing | the parent has no definite height. Give the parent a height, or use `flex-grow` |
| the first child is not at the top | the default direction is `row`. Use `flex-direction: column` |
| `gap` does nothing | `gap` works in flex and grid containers (and takes one number) |
| a node is hidden behind another | later nodes paint on top (there is no `z-index`). Absolute nodes and popups go last in the tree |
| a hidden panel still takes space | use `display: none`, not `opacity: 0` or `height: 0` |
| a transition does not play | it starts at the first `update` that sees the change, and plays only if time moves. With a fixed clock (`set_time`) advance it. In an app, keep drawing while `ui.is_animating()` |
| the UI does not update after a thread sent data | the loop is asleep. Call `platform.waker().wake()` after sending |
| a blurry picture on a HiDPI screen | draw at the physical size: `ui.render_into(&mut surface, scale)` with `surface` of `ceil(logical * scale)` pixels, and `set_pixel_scale` for the GPU path. For an `image`, make pixels at the physical size too. A render target (a 3D view) is made at the size it is shown at: `WidgetCx::pixel_size(scale)` in a native widget, else `rf_render::gpu::shown_size` of the box; a target of the logical size is stretched |
| an image looks wrong or empty | pixels are premultiplied `0xAARRGGBB` with `width * height` values, rows from the top |
| a `canvas` is empty | it has no size of its own: give it a `width` and `height`. Coordinates start at the top left of its content box |

### emoji or foreign text shows as empty boxes

The built-in fonts cover Latin, Greek and Cyrillic. Everything else comes from the fonts of the system, which are off by default: call `ui.enable_system_fonts()` once after `Ui::new()`. If boxes remain, no installed font has the character (install an emoji font such as Noto Color Emoji, or a font for the script), or ship a font file and add it with `ui.fonts_mut().add(..)`. A `font-family` name that is not installed gives no warning: the next family of the list is used, and `sans` at the end.

## Clicks and keys do nothing

| symptom | cause and fix |
|---|---|
| a click does nothing | there was no layout yet: call `update` before the first `input`. Or the node (or a parent) has `pointer-events: none` or `disabled`. Or the handler is on a sibling. Use `ui.hit_test(x, y)` and `dump_tree()` |
| a widget does not react | use `widgets.input(&mut ui, event)`, not `ui.input`. Check `widgets.frame(&mut ui)` runs after each update |
| actions named `widget:...` or `dock:...` show up in my code | `Widgets::input` and `Dock::handle` take those. Route every action to them first, and look at the rest |
| a widget has no thumb, arrows or label | its parts are built by the `Widgets` (`Widgets::install`) at each update and in `widgets.frame`. Make the `Widgets`, and call `frame` after each update |
| the popup or tooltip does not appear | `widgets.frame` must run every frame. For tooltips the loop must wake up at `widgets.wake_at()` |
| a dock tab cannot be dragged | `Dock::attach` was not called, or actions do not reach `dock.handle` |
| `dock.save` has empty names | give every panel an `id` |
| letters are typed twice, or shortcuts type text | send `Text` only to a text field (`ui.editing().is_some()`), and shortcuts as `Key` only when no field is edited |
| a click does not focus | only nodes with `on-click`, `on-key`, `focusable`, or inputs take focus |
| a hidden dialog closes things | a node with `on-dismiss` gets an action for every outside press even when hidden. Create it when it opens, destroy it when it closes |
| a window stops taking keys and the mouse, or the system says the app does not respond (Linux) | the loop did not read its connection to the window system: it stopped calling `wait_events`, or a call in the turn blocks. Run with `RF_PLATFORM_LOG=1` and see the part "When a window stops taking input" of [Linux](../platforms/linux.md) |
| Escape or Tab opens and closes a menu many times when held | the system repeats a held key (`Event::Key { repeat: true }`); ignore repeats for keys that open or close something |

## Errors in code

In code, a wrong name or value is an `Err`, never a silent no-op:

```rust
// from: crates/renderfi/examples/guide_trouble.rs#trouble-names
/// In code, a wrong type or property name is an `Err`, never a silent no-op.
pub fn unknown_names_in_code() {
    let mut ui = Ui::new();
    assert!(ui.add(None, "div", "").unwrap_err().to_string().starts_with("unknown type 'div'"));
    let node = ui.add(None, "box", "").unwrap();
    assert_eq!(ui.set(node, "colour", "red").unwrap_err().to_string(), "type 'box' has no property 'colour'; did you mean 'color'?");
    assert_eq!(ui.set(node, "flex-direction", "diagonal").unwrap_err().to_string(), "property 'flex-direction' takes a enum value, got string");
    assert_eq!(ui.set_style(node, "width").unwrap_err().to_string(), "invalid argument: expected `name: value`");
}
```

- A destroyed node's handle is invalid forever. Setting a property on it is an `Err`.
- From another thread, changes are queued. If one fails when applied, you find out from `ui.take_errors()`.
- In C, check every `RfResult`. `RF_ERROR_WRONG_THREAD` means an `owner` function was called from a thread that did not make the context.

## It is slow

Look before you guess: renderfi has a profiler, and its viewer runs inside your app.

```text
// once, after the UI is made: the profiler and the other tools
rf_app::tools::install(&mut ui);
// that is all: Ctrl+Shift+P shows it (or start the app with RF_TOOLS=1)
```

- The viewer has three places, and it moves between them at any time without losing what it shows (the capture, the selection, the zoom, pause):
  - **over the window**: the lower part of the app's window. The app keeps working above it: the viewer takes the pointer only over its own area, and the keys after you click into it. `Options { modal: true, .. }` makes it cover the window and take all input.
  - **a panel** of your UI: `rf_app::tools::with_profiler(&mut ui, |p, ui| p.tool.mount(ui, node))` (the modeler: View > Profiler Panel).
  - **its own window**: a window of its own, on the same GPU device and with the same fonts, which you can move and resize (it comes back with the same size and place while the app runs). Closing it closes the viewer. The toolbar's **Detach** button puts the viewer there, **Attach** puts it back where it came from. In code: `profiler.profiler.set_mode(&mut ui, Mode::Window)`.
- **Ctrl+Shift+P** shows and hides the viewer where it is; it never moves it. `RF_PROFILE=1` records from the start, so the viewer shows what happened before you opened it. `RF_PROFILE=open` also opens it over the window, `RF_PROFILE=window` in its own window (or `Options { mode: Mode::Window, .. }`).
- The viewer's own work is not in your numbers: its layout, drawing and GPU time are on the lanes "profiler" and "GPU tools". In its own window it is cleanest: its frames are not your frames, its window never makes yours draw, and it does not wait for the screen, so it cannot slow your window down. It draws ten times a second while live and not at all while paused. A panel is part of your UI, so its layout counts as yours.
- The toolbar counts records that were lost (the ring buffer of a thread was full before the viewer read it). Then the picture has holes.
- The **frame bars** show CPU and GPU time per frame against the 120 and 60 fps budgets. Click a slow frame; drag for a range. GPU time is the work the frame submitted, also when the GPU did it during the next frame.
- The **flame chart** shows what that frame did, per thread and on the GPU. Ctrl+wheel zooms at the pointer, a drag pans. The engine's phases are there already: `ui.style`, `ui.layout`, `ui.text`, `ui.display_list`, `gpu.build`, `vk.record`, `gpu.ui_pass`...
- The **zone table** adds up the zones by name. Sort by "Self" to see where the time really goes.
- The **counters** show nodes, restyled nodes, new boxes, relayouts, draw calls, instances, glyphs and upload bytes over time; hover a graph for its value and time. A relayout in every frame, or sprites drawn in every frame, is worth a look.

#### The counters of textures and pictures

A GPU renderer counts what each frame cost in textures. The profiler shows the counters. An app (a speed test on a device) reads the same numbers after each frame with `GpuRenderer::render_stats()`, which gives a `rf_render::gpu::RenderStats` (from rf-app: `window.renderer.gpu()`). The names are stable.

| counter in the profiler | field of `RenderStats` | what it counts, per frame |
|---|---|---|
| `atlas uploads` | `uploads` | regions of atlas pages copied to the GPU |
| `atlas bytes` | `upload_bytes` | the bytes of those regions |
| `pictures made` | `pictures_made` | pictures scaled and copied into the atlas |
| `pictures made again` | `pictures_made_again` | of those, the ones the atlas had before and dropped |
| `pictures waiting` | `pictures_waiting` | new pictures left out of the frame (over the upload budget) whose place showed nothing |
| `pictures stood in` | `pictures_stood_in` | new pictures left out of the frame, with a kept copy at another size drawn in their place (also a large picture that is being made in parts) |
| `pictures in parts` | `pictures_in_parts` | of the pictures made, the large ones that were made over some frames, a part in each, and are whole now |
| `picture pages cleared` | `pages_cleared` | atlas pages of pictures cleared for new pictures, or given up |
| `picture bytes cleared` | `bytes_cleared` | the bytes of those pages |
| `atlas pages` | `atlas_pages` | atlas pages now (glyphs, paths, pictures) |
| `atlas size` | `atlas_bytes` | their bytes now; the CPU and the GPU each hold them |
| `picture bytes` | `picture_bytes` | the bytes of the pages of pictures now (`picture_budget` is what they may take) |
| `drawn pixels` | `drawn_pixels` | pixels of the target drawn again (all of them unless the renderer kept the picture of the frame before) |
| `draw calls recorded` | `draw_calls` | draw calls given to the GPU |
| `render passes` | `render_passes` | passes into pool textures (effect layers: group opacity, filters, masks, backdrops), the pass into the frame, passes that filled render targets. 1 without effects. A phone's GPU loads and stores the tiles of each pass: keep it small there |
| `pipeline switches` | `pipeline_switches` | pipelines bound (1 for plain shapes and text) |
| `texture binds` | `texture_binds` | textures bound for draw calls |
| `layer copies` | `layer_copies` | copies between pool textures (the pixels behind a backdrop filter or a blend mode) |
| `glass` | `glass` | sheets of the glass material drawn (`material: liquid-glass`); a glass group is one |
| `instances` | `instances` | quads of the frame |
| `buffer bytes written` | `buffer_bytes` | bytes of instances and clips written to the GPU's buffers (0 when nothing changed) |
| `layer bytes` | `layer_bytes` | bytes of the textures that kept layers hold now |

A test harness with no GPU reads the same numbers from `rf_render::gpu::FrameCounter`. It runs the GPU builder on each display list and counts what a GPU renderer would do; it draws nothing. Make one with the options of the renderer, call `counter.frame(list, fonts, width, height, scale, clear)` after `ui.prepare_frame` for each frame, and read the `RenderStats` it gives (the shared GPU test `counts.rs` compares the two frame by frame). Two fields can be a little lower than on a GPU: `buffer_bytes` (a backend writes all of a buffer that it had to make larger) and `upload_bytes` (a backend puts a few bytes between the regions it uploads). `render_passes` has no passes of render targets. The budgets and the profile a renderer uses are in [device-profiles.md](../device-profiles.md).

A healthy scroll makes each picture once, as it comes into view: `pictures made again` and `picture pages cleared` are 0 or rare, and `pictures waiting` goes back to 0 in a few frames. Numbers above 0 in every frame say that the pictures on screen and near it do not fit the picture budget (`BuilderOptions::picture_budget`; by default a sixteenth of the GPU's memory, from 64 MB to 512 MB). `RF_RENDER_LOG=1` prints the budget at the start and a line for each frame that made a picture again or cleared a page.
- Add your own code: `rf_trace::zone!("scene.update");` times the rest of the scope, `rf_trace::counter!("entities", n)` records a number. Both cost nothing while the profiler is closed.
- **Export JSON** writes Chrome trace events: open the file in [ui.perfetto.dev](https://ui.perfetto.dev). Save and Load keep a capture for later. With `rf_app::ProfilerFiles` they use the desktop's file dialogs.
- Without rf-app, use `rf_profiler::Profiler` itself: call `rf_trace::frame_mark()` after you present a frame, give `profiler.event` each `Input`, and draw `profiler.overlay()` over your frame (its own window needs a window of yours: `window_event` and `window_frame`).
- In C: `rfTraceSetEnabled(1)`, `rfTraceName`, `rfTraceBegin` / `rfTraceEnd`, `rfTraceCounter`, `rfTraceFrameMark` and `rfTraceSave("trace.json")`; in C++ `rf::trace::Zone` and the rest of `rf::trace`. See [Profiling from C](c-and-bindings.md#profiling-from-c).

`cargo run --release -p rf-profiler --example demo` writes pictures of the viewer to `out/profiler/`.

### the app starts slowly

`RF_STARTUP_TRACE=1` prints where the time from the start of `main` to the first frame went: the window system, the window, the renderer (on Vulkan: loading the driver and making the device, then shaders and layouts), the fonts, each stylesheet (parse and index), the markup, the first update (styles, layout, text) and the first frame. The last line is the wall clock time of the first frame, for a script that noted when it started the app.

- **`vulkan: load, instance, device` is most of it.** That is the driver. renderfi does not load the Vulkan drivers of GPU makers that have no device in the machine (on Linux on x86: it looks at the PCI bus and sets the loader's `VK_LOADER_DRIVERS_DISABLE`), because one such driver can take 150 ms. If you set one of the loader's driver variables yourself (`VK_LOADER_DRIVERS_SELECT`, `VK_LOADER_DRIVERS_DISABLE`, `VK_DRIVER_FILES`, `VK_ICD_FILENAMES`, `VK_ADD_DRIVER_FILES`), renderfi leaves the choice to you. `RF_VULKAN_ALL_DRIVERS=1` loads all of them, as the loader does by itself.
- **Your own work before the first frame** (loading a document, a scene) is not in the trace unless you time it: `let _span = rf_trace::startup::span("load the scene");`.

### what the layout costs

A change costs the nodes it changes, not the tree. You do not have to set anything for that. This is how it works, so that you can read the numbers:

- **Layout.** A changed node is laid out again, then the node above it, and so on, until one of them has the size it had before. Nothing above that node is looked at. So a label with a new text of the same height costs the label, and a taller label in a row of a list costs the label, the row and the list (the rows after it move, but nothing inside them is laid out). A box with a set width and height, or with `contain: strict`, ends a change with no check at all.
- **Where a change does not end.** A row lines its items up by their baselines (`align-items: baseline`): a new text moves the baseline. A box with columns breaks the text of its children. A size that comes from the content (`width: max-content`, `fit-content`) follows the content. These are laid out as far as the change goes.
- **Text.** A text is shaped once (its glyphs are chosen, joined and kerned). After that a new width only breaks its lines again, a new alignment moves the line, and a line cut with `text-overflow: ellipsis` is kept. Only a text with new characters, a new font or a new size is shaped again. The cache of shaped text holds 16 MB at most and drops the text that was not used for the longest time.
- **The numbers.** `ui.update()` returns `FrameStats`: `laid_out` is the number of nodes laid out in the update, `shaped` the number of texts shaped, `styled` the nodes styled. `ui.stats()` gives the same for the last update that did work. A frame is often more than one update (`needs_render` makes one, sometimes with a second one inside it, and `prepare_frame` one more for what the app wrote in between), and the last one is often the smallest. `ui.frame_work()` has all updates of the frame: how many did work (`updates`), their sum (`sum`) and the one that took the longest (`largest`). Read it after `prepare_frame` or `render`. `ui.text_stats()` gives the text cache: entries, bytes, texts shaped, layouts made from shaped text, layouts taken from the cache, entries dropped. A label that changes in every frame should give `laid_out` 1 or 2 and `shaped` 1.
- **A long list with rows that are real nodes**: `content-visibility: auto` on the rows skips the rows out of view (see [Containment](css.md#containment)).
- `RF_LAYOUT_CHECKS=0` turns the first point off: a change is then laid out up to the next box of a set size. The layout is the same. Use it to measure, or to tell whether a wrong layout comes from there (please report it with the steps).

### a wrong picture after a change

The display list of a frame is built from kept pieces: the commands of a subtree are used again while nothing in it changed. If a part of the window shows an old picture, start the app with `RF_PAINT_FLAT=1`: every list is then built in one piece. If the picture is right that way, a change did not reach the kept pieces: please report it with the steps. The same switch gives the cost of a list in one piece, for measuring.

### the CPU renderer is slow

The CPU renderer (`RF_RENDERER=cpu`, or a machine without a usable GPU) draws only what changed since the last frame. A hover or a click costs well under a millisecond at any window size. If it is slow:

- **Look at what is drawn again.** `RF_SHOW_DAMAGE=1` tints the boxes that each frame draws. A hover should tint one button. If the whole window is tinted in every frame, something changes everywhere: an animation on a large node, a new size, or a background that changes. More than 60% of the window is drawn as a full frame.
- **Look at the zones** in the profiler: `cpu.render` is the whole render. Inside it, `cpu.damage` finds the changes, `cpu.record` gives the commands to the renderer, `cpu.flush` draws them (on all cores), `cpu.text`, `cpu.shadow` and `cpu.image` make new text lines, shadows and pictures. `cpu.present` is the copy to the window.
- **Round clips cost the most.** A node with `overflow: hidden` (or `scroll`) and a `border-radius` clips with round corners. Such a clip is free while everything inside is well inside it, and when a background or a picture covers it. It costs a mask as large as the clip when something inside crosses a corner. Use it where it shows, not on every container.
- **Large shadows that change size** are made again for each size: a panel with a `box-shadow` that is resized in every frame is slow.
- **Check the build.** `RF_PLATFORM_LOG=1` prints one line when the renderer starts, like `fatmap 0.13.0, SIMD avx2 (best for this CPU: avx2), 32 CPU cores, threads on`. `SIMD scalar` on a modern CPU, or one core, is wrong. On Windows, the build prints a line when it uses `cl`: add the Visual Studio component "C++ Clang Compiler for Windows", which makes faster code and is then used by itself. `RF_BUILD_VERBOSE=1` shows the compiler and its flags. `fatmap.lib` is about 4 MB because `/Z7` keeps debug information in it; that is not linked into the program. A new `CC` or `AR` builds fatmap again; `cargo clean -p fatmap-sys` cleans only the dev profile (add `--release`).
- **Measure without a window:** `cargo run --release -p renderfi --example cpu_bench` prints a full frame, each kind of command alone and the frames of a hover, a click, a drag, a scroll and an animation at three window sizes.

### the profiler's own window

- **It opens over the app instead.** The system gave no new window (stderr says "no window of its own"). The viewer stays usable over the app.
- **It does not come back where it was.** On Wayland an app cannot place its windows: the compositor decides. The size comes back everywhere, the place on X11, Windows and macOS.
- **The app's frame times jump when it opens.** They should not: its work is on the "profiler" lane. If your own zones show the viewer's work, check that you draw with `Renderer::draw`, not by hand, and that the loop calls `FrameClock::begin` (or `Renderer::draw`) once per turn.
- **It does not update.** It is paused (the dot is yellow), or the app's loop does not wake: add `clock.timeout()` (the `FrameClock`'s) to the loop's timeout.

## Motion stutters, or input feels late

Look first: `RF_SHOW_FPS=1` shows the frame rate, the time between the last two frames, the frames the display took without a new frame of the app ("missed") and the time from input to the screen. The profiler has the lane "frame clock" and the counters `frame work ms`, `frame slack ms`, `present error ms` and `input latency ms`.

| what you see | likely cause | what to do |
|---|---|---|
| "missed" grows while something animates, `frame work ms` is near the frame interval | a frame costs more than the display gives (4 ms at 240 Hz) | look at the frame in the profiler; on the CPU renderer see [the CPU renderer is slow](#the-cpu-renderer-is-slow); try `RF_RENDER_THREAD=1` when the renderer's part is the large one |
| motion is uneven but nothing is missed | the animation is driven by your own time (`Instant::now()` in app code) | use `ui.now()`: inside a frame it is the time the frame is on the screen |
| the frame rate is half the display's | the loop draws without the clock and with FIFO, or the app asks for a frame only every second display frame | use `FrameClock` (or `AppWindow`); do not sleep in the loop |
| animations run at about 4 frames per second | the window system sends no frame events (a hidden or covered window gets none; that is right), or its events never come. The clock then gives the frames by itself: the first one after three display frames, then slower, down to 4 a second | `RF_FRAME_CLOCK=timer` uses a timer instead: if that fixes a visible window, report the window system and its version |
| a frame is late now and then, right after the app started to animate | the clock finds how late a frame can start (one or two late frames, once) | nothing; `RF_FRAME_CLOCK=early` turns late starts off |
| input feels a frame late on a slow display (60 Hz) | the compositor adds a frame; the clock already starts frames as late as it can where the window system reports (Wayland) | check `input to screen ms` in the profiler; compare with `RF_FRAME_CLOCK=off` and `RF_PRESENT_MODE=low-latency` |
| the picture tears | `RF_PRESENT_MODE=immediate` is set | use `vsync` (the default) or `low-latency` |
| the frame rate follows the mouse: animations run faster while the mouse moves | the display's frame does not wake the loop, or the system runs the display slowly until input comes | see [the frame rate follows the mouse](#the-frame-rate-follows-the-mouse) |
| an idle app wakes up | something asks for frames: an animation that never ends (`animation: ... infinite` on a hidden node counts), a timer of your own | `ui.is_animating()` in the loop says so; the frame clock itself asks for nothing while it is false |

To measure on your machine: `cargo run --release -p rf-app --example latency_bench` (it opens a window for three seconds), with the variables of [The frame clock](app-loop.md#the-frame-clock) to compare.

### the frame rate follows the mouse

An animation runs slowly, and faster while you move the mouse. Then the frames are paced by input events, not by the display. Two things can cause it:

- The display's frame event does not end the loop's wait. The frame then waits until the next input event wakes the loop.
- The system runs the display at a low rate while nothing moves on the screen, and goes up when the mouse moves. ProMotion screens on Macs do this.

To find which, run the app with `RF_PLATFORM_LOG=1` and let an animation run without touching the mouse. Once a second the backend prints how often the display called and why the loop woke up.

- **macOS:** look for `display link: ... callbacks/s, ... frame events/s` and `waits ended per second: ...`. The full list of lines is in [the macOS page](../platforms/macos.md) (section "Frame pacing"). Low callbacks/s: the system runs the link slowly (check the line `frame rate range`, and Low Power Mode). Callbacks at the screen's rate but few frame events: the loop does not wake up for them; report it with the log.
- **Windows:** look for `waits ended per second: N by a swapchain's frame ...`. Without a GPU swapchain (the CPU renderer), a timer drives the clock, and `by the timer` counts the frames.
- **Linux:** look for the GPU line `[rf-app] window 1: N GPU presents/s, ...` and the Wayland line `... socket reads/s (the longest time without one ...)`. A long time without a read while an animation runs means the loop waits inside the present: with vsync (FIFO) the GPU driver can wait there for the compositor. Compare with `RF_PRESENT_MODE=low-latency`; if that fixes it, report the compositor, its version and the GPU driver.
- **Everywhere:** `RF_FRAME_CLOCK=timer` paces frames with a timer instead of the display. If that fixes it, the display's events are the problem. `RF_MAX_FPS=n` caps the rate of animations (on macOS also the display link's rate), to test a slower screen.

The test `display_frames_wake_the_loop_without_input` (in `crates/rf-platform/src/backend/headless.rs`) checks the rule for all backends: a display that ticks on another thread wakes a loop that sleeps with no timeout, and no input event is needed.

## Still stuck

1. Print `ui.take_warnings()` and `ui.take_errors()` every frame while you build.
2. `println!("{}", ui.dump_tree())` and look at the rects. A node of `0x0` or `Nx0` explains most "it is not there" problems.
3. `println!("{}", ui.dump_accessibility())` shows which nodes take input and what they are called.
4. Make the smallest markup that shows the problem and load it with `Ui::new()` and `render_to_image`.
5. Compare with a recipe in [the cookbook](cookbook.md). They are tested and render without warnings.
