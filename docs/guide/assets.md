# Files, bundles and hot reload

An app's UI is files: markup, CSS, language tables, SVG icons, images and fonts. renderfi reads them through one **asset source**, so the same code works in three ways:

- **Shipped**: the files are inside the program (a bundle). One binary, nothing next to it.
- **Development**: the files come from a folder on disk, and changed files apply while the app runs (hot reload).
- **Network**: files come from URLs and load without blocking the UI.

## Asset sources

| source | what it is |
|---|---|
| `DirAssets::new("ui")` | a folder on disk. Changed files reload. |
| `BundleAssets::new(ASSETS)` | the table that `rf_bundle::embed` writes in `build.rs` (files in the binary). |
| `BundleAssets::from_rfb(bytes)` | an `.rfb` archive made with `rf-bundle pack` (for C and C++). |
| `ChainAssets::new().then(a).then(b)` | the first source that has a file wins. |
| `HttpAssets::new()` | `http://` and `https://` URLs, for `ui.set_url_source`. |
| your own type | anything that implements `AssetSource`: an app fetcher with its own HTTP stack, a zip file, a database. |

`ui.set_assets(source)` sets the source for paths. `ui.set_url_source(source)` sets the one for URLs; there is none by default, so a UI never goes to the network unless the app says so.

`ui.set_assets_or_env(bundle)` uses the bundle, unless the `RF_ASSETS_DIR` environment variable names a folder: then files come from that folder first (with hot reload) and from the bundle after. The same binary runs for users and for development. `rf_app::use_assets(&mut ui, &platform, bundle)` does this and also wakes the event loop when files arrive or change.

### Paths

- Paths are from the root of the asset folder, with `/`: `icons/save.svg`. A leading `/` means the same. This is true in every file, also in included ones.
- `..` may not leave the root, and `\` and `:` are not allowed: `../secret` is an error.
- A URL (`https://example.com/logo.png`) goes to the URL source. Local files may use URLs.
- Inside a file that came from a URL, relative paths are resolved against that URL, like on the web, and must stay on the same origin. A remote file can never read local files, and never files of another site.

## Files from markup and CSS

```rust
// from: crates/renderfi/examples/guide_assets.rs#markup-files
/// ui/main.rfml: paths are from the root of the asset folder.
const MAIN: &str = r##"
<box class="app" style="flex-direction: column; gap: 10">
  <link rel="stylesheet" href="app.css"/>
  <include src="panels/header.rfml"/>
  <box style="gap: 10; align-items: center">
    <svg class="logo" src="icons/logo.svg"/>
    <image src="images/photo.qoi" style="width: 96; height: 64"/>
  </box>
</box>"##;

/// ui/app.css: its imports come first, so its own rules win over them.
const APP_CSS: &str = r#"@import "theme.css";
.logo { width: 32; height: 32; color: var(--rf-accent) }"#;
```

| where | what it does |
|---|---|
| `<link rel="stylesheet" href="app.css"/>` | adds that CSS file. `<link>` and `<style>` apply in document order: a later one wins. |
| `@import "theme.css";` | at the top of a CSS file: that file's rules come first, so the importing file wins. `layer(name)`, `supports(...)` and a media list after the file work as on the web (see [CSS](css.md#where-css-comes-from)). |
| `<include src="panels/header.rfml"/>` | the markup of that file takes the place of the `include`. Its `<style>` and `<link>` sheets come before the including file's. |
| `<link rel="component" href="card.rfml"/>` | defines the [components](components.md) of that file. `ui.load_components_file(path)` does the same from code. |
| `<svg src="icons/logo.svg"/>`, `<image src="images/photo.png"/>` | when `src` is not a name given to `add_svg` / `set_image`, it is a file. Registered names always come first. |
| `background: url(images/sky.png)`, `mask: url(icons/star.svg) center / contain no-repeat` | a `url()` in `background-image`, `mask-image`, `border-image-source` or `mask-border-source` that is not a registered name is a file. It loads when a style first uses it; an SVG file is drawn as vectors ([Pictures in url()](css.md#pictures-in-url)). |
| `ui.load_markup_file(path)` | like `load_markup`, from a file. |
| `ui.set_stylesheet_file(name, path)` | like `set_stylesheet`, from a file (with its imports). |
| `ui.load_language_file(code, path)` | like `set_language_text`, from a file. |
| `ui.add_font_file(path)` | adds a TTF or OTF font. Fonts load from local sources only. |
| `ui.read_asset(path)`, `ui.asset_list(dir)` | read a local file, list the files of a folder. |
| `ui.load_file(path)` | load any file (a path or a URL) without blocking: it is read on a thread, or by the async source, and arrives as `AssetEvent::File { path, data }` from `ui.asset_events()` at a later update. For documents an app opens, such as files in a code editor. |

Problems with files are **warnings**, never load errors, and they name the file and the line: `b.css:3:9: missing value for 'color'`, `main.rfml:1:15: include cycle: main.rfml -> panels/loop.rfml -> panels/loop.rfml`. A missing file or a cycle skips that one file; the rest loads. Errors in the markup of an included file fail the load like any markup error, and name the file.

Images decode on worker threads: an `image` shows at a later `update` (call `ui.assets_pending()` to know when all are there). SVGs, CSS, markup and languages from a bundle or a folder are read at once, so the first frame is complete.

## Ship a single binary

In Rust, `rf-bundle` is a build dependency. `build.rs` embeds the folder:

```rust
// from: apps/modeler/build.rs#build-rs
// build.rs: embed the modeler's markup, CSS, languages and icons
// (examples/modeler), so the binary runs from any folder with no files
// next to it. Cargo.toml has `rf-bundle` under [build-dependencies].
fn main() {
    rf_bundle::embed("../../examples/modeler", "assets.rs").expect("embed examples/modeler");
}
```

```toml
[build-dependencies]
rf-bundle = { path = "path/to/renderfi/crates/rf-bundle" }
```

It writes a table of `(path, method, size, include_bytes!(...))` and prints `cargo:rerun-if-changed` for every file and folder, so editing a file rebuilds. Files of 4 KiB and more are compressed (deflate) when that saves at least 10%; renderfi already has the decoder (PNG uses it). The program includes the table and gives it to the Ui:

```rust
// from: apps/modeler/src/main.rs#include-assets
// The files of examples/modeler, embedded by build.rs (rf-bundle): `static ASSETS`.
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
```

```rust
// from: apps/modeler/src/main.rs#use-assets
        // examples/modeler is in the binary (build.rs); RF_ASSETS_DIR=examples/modeler
        // reads the files from disk instead and reloads CSS, languages and icons live
        rf_app::use_assets(&mut ui, platform, renderfi::BundleAssets::new(ASSETS));
```

```rust
// from: crates/renderfi/examples/guide_assets.rs#sources
/// Where the files come from: the bundle in the binary for users, or the
/// folder named by RF_ASSETS_DIR during development (with hot reload).
pub fn use_files(ui: &mut Ui, bundle: BundleAssets) -> Result<(), String> {
    ui.set_assets_or_env(bundle);
    let root = ui.load_markup_file("main.rfml").map_err(|e| format!("{e:?}"))?;
    ui.set_root(root).map_err(|e| e.to_string())
}
```

`target/release/modeler` now runs from any folder. To work on its look, run it with `RF_ASSETS_DIR=examples/modeler` and edit the CSS: it changes on screen when you save.

What it costs: the files themselves (the modeler's 17 files, 28.6 KB, take 14.7 KB in the binary) and about 85 KB of code for the asset system (sources, references, hot reload, the HTTP client). An app that never calls `set_assets` pays nothing at run time: no thread, no check per frame.

## C and C++

The `rf-bundle` command packs a folder into an archive or a C array:

```text
cargo run -p rf-bundle -- pack ui -o assets.rfb     an archive to load at run time
cargo run -p rf-bundle -- pack ui -o assets.c       a C array: const unsigned char assets[], assets_size
cargo run -p rf-bundle -- pack ui -o ui.c --symbol ui_files --no-compress
cargo run -p rf-bundle -- list assets.rfb           path, size, stored size, method
cargo run -p rf-bundle -- unpack assets.rfb -o ui   back to files
```

```c
// from: examples/c/assets.c#c-bundle
/* written by `rf-bundle pack examples/c/assets -o out/assets.c` */
extern const unsigned char assets[];
extern const unsigned long assets_size;

static RfResult use_assets(RfContext ctx, const char* dir) {
    if (dir) /* development: files from disk, changed files reload at rfUpdate */
        return rfSetAssetDirectory(ctx, dir, strlen(dir));
    return rfSetAssetBundle(ctx, assets, assets_size); /* the bytes are copied */
}
```

```c
// from: examples/c/assets.c#c-files
    RfNode root;
    CHECK(rfLoadLanguageFile(ctx, "en", 2, "en.lang", 7));
    CHECK(rfLoadMarkupFile(ctx, "app.rfml", 8, &root)); /* with its <link> and <include> files */
    CHECK(rfSetRoot(ctx, root));
    CHECK(rfUpdate(ctx, 480, 160));
    uint32_t pending = 0;
    CHECK(rfAssetsPending(ctx, &pending)); /* files still loading (network, decoding) */
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) {
        if (a.event == RF_ACTION_LOAD)
            printf("loaded: %.*s (%.*s)\n", (int)a.nameLength, a.name, (int)a.payload.stringLength, a.payload.string);
    }
```

`scripts/build_c_assets_example.sh` (Windows: `scripts\build_c_assets_example.cmd`) packs `examples/c/assets` and builds this example. The `RF_ASSETS_DIR` variable works for C apps too: it wins over `rfSetAssetBundle`.

The `.rfb` format, all numbers little endian:

| bytes | what |
|---|---|
| 4 | `RFB1` |
| 4 | the number of files |
| per file | 2: path length, the path (UTF-8, `/`), 1: method (0 stored, 1 deflate), 4: size, 4: stored size |
| the rest | the stored bytes of each file, in the same order |

## Loading from the network

Files from an async source (a URL, or any source whose `is_async` is true) never block a frame. The Ui asks the source for the file, builds the UI without it, and applies the file at the first `update` after it arrives:

- `svg` and `image` nodes show nothing, or their `placeholder`, and match `:loading`. With a CSS `width` and `height` the picture swaps in with no layout change; without them, the layout changes to the picture's size.
- A `<link>` or `@import` stylesheet applies when it arrives: the first frames show the UI without those styles (a "flash of unstyled content"). `ui.hold_render_for_styles(timeout)` makes `needs_render` return false while such sheets load, for at most `timeout`. Local files never wait.
- An `include` of a URL stays as an `include` node (a box) that matches `:loading`, and gets the content when it arrives.
- Many nodes with the same URL make one request. A request is cancelled when no node wants it any more (the node was destroyed, or its `src` changed). Files from async sources are kept in a cache (32 MiB, `ui.set_asset_cache_limit`).

When a file arrives or fails:

- the node's `on-load` or `on-error` action is sent (`event` is `"load"` or `"error"`, `payload` is the path, or `"path: reason"`). They come from `ui.input` like other actions, or from `ui.take_actions()`; in C from `rfNextAction` after `rfUpdate` (`RF_ACTION_LOAD`, `RF_ACTION_ERROR`);
- `ui.asset_events()` lists `Loaded`, `Failed`, `Changed` and `MarkupReplaced` events;
- `ui.assets_pending()` (C: `rfAssetsPending`) counts what still loads;
- the callback of `ui.set_wake_callback(f)` runs on the thread that finished, so a sleeping event loop wakes up (`rf_app::use_assets` connects it to the platform's waker).

```rust
// from: crates/renderfi/examples/guide_assets.rs#network
/// Images from URLs. While they load the frames go on: `image:loading`
/// shows a frame of the right size, then the picture swaps in.
const GALLERY: &str = r##"
<box class="app" style="gap: 10">
  <style>
    image { width: 96; height: 64; border-radius: 4 }
    image:loading { background-color: #3a3f4b }
  </style>
  <image src="https://example.com/a.qoi" on-load="photo.ready" on-error="photo.failed"/>
  <image src="https://example.com/missing.qoi" on-error="photo.failed"/>
</box>"##;

/// `own`: an app fetcher, else the built-in HTTP client (HTTPS through the
/// system: libcurl on Linux, NSURLSession on Apple, WinHTTP on Windows,
/// Java's HttpURLConnection on Android).
pub fn url_source(ui: &mut Ui, own: Option<impl AssetSource>) {
    match own {
        Some(fetcher) => ui.set_url_source(fetcher),
        None => ui.set_url_source(HttpAssets::new().timeout(Duration::from_secs(20))),
    }
}

/// Loads end at an `update`, and send actions like input does.
pub fn on_load(action: &Action) -> Option<String> {
    match (&*action.name, action.event) {
        ("photo.ready", "load") => Some(format!("shown: {}", action.payload.as_str()?)),
        ("photo.failed", "error") => Some(format!("failed: {}", action.payload.as_str()?)),
        _ => None,
    }
}
```

`HttpAssets` speaks plain HTTP itself (timeouts, redirects, chunked bodies, a size limit). For HTTPS it uses the system's stack: libcurl on Linux, loaded when first needed (cargo features `curl-dynamic`, the default, `curl-static` to link it, `no-curl`), NSURLSession on macOS and iOS, WinHTTP on Windows, Java's `HttpURLConnection` on Android (through JNI). When there is none, HTTPS requests fail with a warning that says so.

HTTPS loads work as in a browser. Connections are kept and used again (with HTTP/2 where the system's stack has it), 6 requests run at the same time, and bodies come compressed. Files are kept in an HTTP cache by the rules of their headers (`Cache-Control`, `Expires`, `ETag`, `Last-Modified`, `Vary`): a picture that is still fresh (`max-age`) needs no request, and one that may have changed costs only a `304` answer. The cache is in memory (32 MiB); `rf_http::cache::enable_disk("my-app")` at the start of the app adds a disk store that lives longer than the app, so a picture with a long `max-age` is loaded once, also over restarts. The disk store has a size limit and cleans up after itself. While you work with files from a development server, `RF_HTTP_CACHE=0` turns the cache off. The connections and the cache are those of the process, so rf-net's `fetch` shares them: see [Connections and the cache](networking.md#connections-and-the-cache).

An app with its own HTTP or TLS stack plugs it in as a source:

```rust
// from: crates/renderfi/examples/guide_assets.rs#app-fetcher
/// An app's own fetcher (its own HTTP and TLS stack, a database, a zip
/// file): any `AssetSource` that says `is_async`. The Ui calls `request`
/// and keeps going; `sink.finish` may come later, from any thread.
pub struct MyFetcher {
    pub files: HashMap<String, Vec<u8>>,
}

impl AssetSource for MyFetcher {
    fn read(&self, _path: &str) -> Option<Cow<'_, [u8]>> {
        None // nothing at once
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, url: &str, sink: AssetSink) {
        let file = self.files.get(url).cloned();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5)); // the network
            if !sink.is_cancelled() {
                sink.finish(file.ok_or_else(|| "404 not found".to_string()));
            }
        });
    }
}
```

## Many pictures: photo grids and thumbnails

A photo grid needs no special widget. Put plain `image` nodes in any layout (a `flex-wrap` box, a [virtual list](virtual-lists.md), a [data grid](data-grid.md) cell, a tree row) and give them a size in CSS. The **image cache** makes this fast for pictures from asset files (`src` is a path or a URL):

- **Decode at the shown size.** After each layout the cache looks at where each `image` node is on screen and asks for its picture at the node's size in device pixels (rounded up in steps of about 1/8, so a small change of size does not decode again). JPEG files decode at 1/2, 1/4 or 1/8 of their size directly in the inverse DCT, which is much faster and takes less memory. Other formats decode in full on the worker and are then scaled down there with a good filter. The picture keeps its natural size for layout (`ui.image_size`), so a smaller copy never changes the layout; `ui.image_pixel_size` tells the size of the pixels kept. A node that grows asks for a larger copy. A node with only one side set (`width: 96`, the height from the picture) gets the size that side asks for; a node with no size at all gets the full picture.
- **Visible first.** Decodes run on worker threads in priority order: pictures on screen first (top rows first), then pictures near the view (one view size around it, `ui.set_image_prefetch(screens)`), then the rest. "The rest" waits while the cache is half full. When pictures scroll away before their decode starts, their decodes go to the back of the queue; when their nodes are gone (a virtual list removed the row, the `src` changed), the decodes are cancelled. The UI thread never decodes.
- **A memory budget.** The decoded pixels count against a budget (`ui.set_image_budget(bytes)`). By default it is 128 MiB on a desktop, and on a phone 1/64 of the device's memory, from 32 to 96 MiB. Over it, the pictures that were off screen the longest are dropped first. Pictures on screen or near it are never dropped. A dropped picture leaves a tiny preview (8 pixels on its longest side, `ui.set_image_preview_size`), drawn blurred at the node's size, and decodes again when it comes back. GPU backends keep copies only of what they draw, and make no copy of a picture that is out of sight. The copies have a budget of their own (`BuilderOptions::picture_budget`: by default a sixteenth of the GPU's memory, from 64 MB to 512 MB). Over it, a new picture reuses the atlas page drawn least recently, never a page that the frame on screen uses. The counters that show a budget that is too small are in [troubleshooting.md](troubleshooting.md#the-counters-of-textures-and-pictures).
- **Pictures out of use go.** A decoded picture that no node shows on screen or near it for a while is dropped too, under the budget: 10 seconds on a desktop, 2 on a phone (`ui.set_image_unused_time(Some(seconds))`; `None` keeps pictures until the budget is full). A picture whose node took another `src`, or was destroyed, goes the same way. The drop happens in an update. `ui.drop_unused_images()` drops them now, and `ui.drop_decoded_images(&[name])` drops the pixels of the pictures named (the picture stays known and decodes again when a node shows it). `ui.remove_image(name)` forgets a picture: only the nodes that show it are laid out again.
- **Loading state in CSS.** A node waiting for its picture matches `:loading`, also while it shows the preview of a dropped picture. A picture that could not be loaded gives `:broken` (and the node's `on-error` action).

```css
.thumb { width: 150; height: 112; border-radius: 6 }
.thumb:loading { background-color: #2a2d33 }
.thumb:broken { background-color: #5a2a2a }
```

```html
<box style="flex-direction: row; flex-wrap: wrap; gap: 8; overflow: scroll; height: 400">
  <image class="thumb" fit="cover" src="photos/1.jpg"/>
  <image class="thumb" fit="cover" src="photos/2.jpg"/>
</box>
```

Settings and counters:

```rust
// from: examples/thumbnails/src/main.rs#setup
    let mut ui = Ui::new();
    // `<image src="photos/7.jpg"/>` reads its file from the asset source
    ui.set_assets(photos);
    // decoded pixels the cache keeps (128 MiB by default)
    ui.set_image_budget(o.budget);
    // decode threads (by default the cores, at most 4)
    if let Some(t) = o.threads {
        ui.set_image_threads(t);
    }
```

| Call | What it does |
|---|---|
| `ui.set_image_budget(bytes)` | the most bytes of decoded pixels kept (128 MiB on a desktop, 32 to 96 MiB on a phone) |
| `ui.set_image_unused_time(seconds)` | how long a picture no node shows near the view stays decoded (10 s on a desktop, 2 on a phone; `None`: until the budget is full) |
| `ui.drop_unused_images()`, `ui.drop_decoded_images(&[name])` | drop decoded pixels now: of the pictures out of use, or of the pictures named |
| `ui.set_image_prefetch(screens)` | how far around the view counts as near, in view sizes (1.0; 0 = only what shows) |
| `ui.set_image_preview_size(px)` | the longest side of the preview a dropped picture leaves (8; 1 = one colour, 0 = none) |
| `ui.set_image_threads(n)` | decode threads (the cores, at most 4). 0: decodes run in `update`, a slice of time per frame |
| `ui.set_image_time_slice(d)` | the time per `update` for decodes without threads (6 ms) |
| `ui.image_stats()` | bytes now and at most, pictures decoded, decodes and their time, evictions, cancelled, queued and held decodes. Plain numbers, cheap to read each frame (for the profiler or a status bar). C: `rfGetImageStats`, `rfSetImageBudget` |
| `ui.warm_image(src, size)` | fetch and decode a picture that no node shows yet (see below). C: `rfWarmImage` |
| `ui.keep_image(src)`, `ui.release_image(src)` | keep a picture in use while no node shows it: its time out of use does not drop it (see below). C: `rfKeepImage`, `rfReleaseImage` |
| `ui.image_state(src)` | how far a picture is from being shown: decoded, dropped, loading, failed or not known (see below). C: `rfGetImageState` |

### Pictures ahead of time: `warm_image`

A file is fetched only while a node wants its `src`. A web app gets the
picture of its next step ready with `new Image().src = url`; in renderfi
that is `ui.warm_image(src, size)`. For example, when the next step
shows a picture at 300 x 200, call
`ui.warm_image("https://example.com/b.png", Some((300.0, 200.0)))` while
the user is on this step.

When a node with that `src` comes later, it shows the picture in its
first frame, with no `:loading` and no second fetch. `size` is the size it
will show at, in CSS pixels (`None`: the full picture). A node that shows
it larger decodes it again at its size.

- It has the lowest priority of the cache: the decode waits while the
  cache is half full, and over the budget a warmed picture that no node
  showed is dropped first (it leaves its preview, as any dropped picture).
- Nothing goes to the GPU before a node draws it.
- A picture that is there or loading already is left as it is; one that
  was dropped is decoded again. `ui.remove_image(src)` forgets it, and
  `ui.image_size(src)` tells when it is there.
- It returns an error for an SVG file or a `data:` URL (they load at once
  when a node shows them), when there is no source for the file, and for
  a file that is not in the assets.

Scripts and other languages call `rfWarmImage(context, src, width,
height)` (0 x 0: the full picture).

A warmed picture that no node shows is out of use. After the time out of
use (`set_image_unused_time`, 2 s on a phone) it is dropped, and a node
that comes later decodes it again. To keep it for a box that comes later
(the photo of a step the user has not reached), hold it:
`ui.keep_image(src)`. Each call adds a hold, and `ui.release_image(src)`
takes one away. A kept picture is never dropped by the time out of use.
Over the budget it is still dropped, after every picture that is not
kept, with a line in the log. `keep_image` does not load the picture:
call `warm_image` for that. After the last release the picture is out of
use from that moment.

### A new `src` on the same node

A node whose `src` changes keeps the picture it shows until the new one
is decoded, as a browser does. No frame shows the box without a picture
between the two:

- A picture that is decoded shows in the frame of its `src`.
- A picture that loads, or whose pixels were dropped (only its tiny
  preview is left), comes when it is decoded. Until then the node shows
  its old picture, not the preview.
- Several changes in one update show only the last `src`. A `src` that a
  later one replaced before it came is not decoded, and it never shows:
  its load stops (`image_stats().cancelled` counts it), unless another
  node, `warm_image` or `keep_image` wants it.
- The same holds for a CSS `background-image: url()` that changes: the
  box keeps its old backgrounds until the new picture is there. A
  picture that fails shows no background, as in browsers.
- An empty `src` shows nothing, and so does a `src` that fails (the node
  is `:broken`), as in browsers.

A node that is new (made again by a `<show>`, by a `<repeat>` row with a
new key, by a component) has no old picture. It shows a decoded picture
in its first frame, the preview of a dropped one, and nothing for one
that is not loaded yet, as a new `<img>` does in a browser.

A loader that climbs from a small picture to a large one (a ladder of
sizes) can ask how far each one is, and skip to the largest one that is
decoded: `ui.image_state(src)` gives `Decoded`, `Dropped` (only the
preview and the file are left), `Loading`, `Failed` or `Missing`. It is
cheap. C: `rfGetImageState`.

`ui.assets_pending()` and `ui.images_loading()` do not count the pictures far from the screen that the cache holds back (while it is half full), so "wait until everything is loaded" ends when the screen is complete. A decode of a picture far from the screen that runs, or will run because the cache has room, counts: it ends later and changes the picture of its node, so a wait that left it out would end too soon.

On the web there are no threads: the decodes run in `update`, the best first, for a few milliseconds per frame (`next_frame_in` asks for the next frame while decodes wait), so scrolling stays smooth while pictures come in.

Pictures the app sets itself (`set_image`, `load_image`, `load_image_async`) are not managed by the cache: they are kept as they are, at full size.

Decoding at a size also works on its own, without a UI: set `DecodeOptions::target` in rf-image (`Registry::decode` gives the picture at the smallest size that covers the target), or scale a decoded image with `rf_image::resize::downscale`. rf-image also has a baseline JPEG encoder (`rf_image::jpeg::encode`).

The example `examples/thumbnails` is a grid of 10,000 photos made at run time (`cargo run --release -p thumbnails`; `-- --bench` measures it without a window, `-- --bench --list` with a virtual list of rows).

## Loading remote UI safely

Markup that your app ships is trusted: it is part of the app. Markup that comes from a server, from a user or from a plugin is not. Somebody who can change it could draw a fake login over your window, send your app's actions, or point `<include>` and `<image>` at files and servers they should not reach.
[docs/security.md](../security.md) has the whole threat model. This section is the short how-to.

Load such markup as a **document** into a container node, with a **policy**. The document then lives in a sandbox:

- it draws and takes clicks only inside the container's box, whatever its styles say;
- only built-in elements are built, plus the ones the policy lists; no data bindings but the listed paths;
- its files come only from where it came from (its own origin, its own folder or its own bundle; text without a base loads nothing), plus what the origin policy allows; with the origin policy over https only, and never from this computer or the local network;
- only the listed actions reach the app; the others are dropped and logged;
- nodes, depth, includes, CSS size and image sizes have limits, checked while parsing and decoding;
- its CSS styles only its own nodes, and `ui.find` never returns one of its nodes.

Trusted markup pays nothing for this: every check is behind a test that is false while no document is loaded.

The app keeps its own UI as before, with a box for the remote page:

```rust
// from: examples/remote_ui/demo.rs#app
/// The app's own UI: trusted markup, loaded the usual way. The box
/// `#remote` is where the server's page goes.
const APP: &str = r##"
<box id="app" style="flex-direction: column; width: 100%; height: 100%; background-color: #15171b; color: #d8dbe0; padding: 12; gap: 8">
  <text id="app-title" style="font-size: 18">My app</text>
  <box id="remote" style="width: 360; height: 200"/>
  <text id="status" style="font-size: 12">Nothing clicked yet.</text>
</box>"##;

pub fn open_app(ui: &mut Ui) -> NodeId {
    let root = ui.load_markup(APP).expect("the app's markup");
    ui.set_root(root).unwrap();
    // URLs load through the built-in HTTP client (HTTPS: the system's stack)
    ui.set_url_source(HttpAssets::new());
    ui.find("remote").expect("the container")
}
```

The policy starts from the strict one, `DocumentPolicy::untrusted()`, and allows what this page needs:

```rust
// from: examples/remote_ui/demo.rs#policy
/// What the server's page may do. Start from the strict policy and allow
/// what this page needs, nothing else.
pub fn policy(local_test_server: bool) -> DocumentPolicy {
    // Files come from the page's own origin, over https, and never from
    // this computer or the local network.
    let mut origins = OriginPolicy::same_origin();
    if local_test_server {
        // only for the example's server on 127.0.0.1: a real app keeps
        // https and leaves private hosts off
        origins = origins.allow_scheme("http").allow_private_hosts();
    }
    DocumentPolicy::untrusted()
        .origins(origins)
        // the one action the app is ready to get from this page
        .allow_action("news.open", PayloadKind::None)
        // a frame and a label over the page: the user sees what is remote
        .badge("Remote content")
        .limits(DocumentLimits { nodes: 2000, includes: 8, image_pixels: 4 << 20, ..DocumentLimits::default() })
}
```

Loading returns at once; the page appears when it arrives. Its actions come with the app's own:

```rust
// from: examples/remote_ui/demo.rs#load
/// Show the page at `url` in the container. The call returns at once: the
/// page appears when it arrives (`ui.assets_pending()` counts what loads).
pub fn show_page(ui: &mut Ui, container: NodeId, url: &str, policy: &DocumentPolicy) -> Result<(), String> {
    ui.load_document(container, DocumentSource::File(url), policy)
}

/// Actions of the page come with the app's own, from `ui.input` and
/// `ui.take_actions`. Only the listed ones arrive; the others are in
/// `ui.take_blocked_actions()` and in the warnings.
pub fn on_action(ui: &mut Ui, action: &Action) -> Option<String> {
    match (&*action.name, action.event) {
        ("news.open", "click") => {
            let status = ui.find("status")?;
            ui.set(status, "text", "The page asked to open the story.").ok()?;
            Some("open the story".into())
        }
        _ => None,
    }
}

/// What the page tried and was not allowed to do, for a log.
pub fn report(ui: &mut Ui) -> Vec<String> {
    let mut lines: Vec<String> = ui.take_blocked_actions().into_iter().map(|b| format!("dropped action '{}' ({})", b.name, b.reason)).collect();
    lines.extend(ui.take_warnings());
    lines
}
```

`DocumentSource` is `File(path or URL)`, `Markup { text, base }` (text the app fetched itself; `base` is the URL it came from) or `Bundle { bytes, entry }` (an `.rfb` archive: the document reads its files from the archive only). `ui.unload_document(container)` takes the document away. `ui.find_in_document(container, id)` and `ui.select_in(Some(container), selector, limit)` find its nodes.

| Policy field | Default | Allows |
|---|---|---|
| `elements` | none | element types besides the built-in ones (native widgets, components) |
| `actions` | none | action names that reach the app, each with a payload kind (`None`, `Text(max)`, `Number`, `Any`); a name may end in `*` |
| `data` | none | data paths for `{bindings}` |
| `origins` | off: the same-origin rule of all remote markup | `OriginPolicy`: `schemes` (default `https`), other `origins`, `cross_origin_includes`, `private_hosts` |
| `limits` | 10000 nodes, depth 64, 16 includes 4 deep, 1 MiB of markup, 256 KiB of CSS, selectors of 8 parts, images of 16 million pixels, 256 MiB decoded | `DocumentLimits` |
| `popups` | false | popups of widgets may leave the container |
| `app_styles` | false | the app's stylesheets style the document too |
| `attribute_selectors` | false | `[attr=value]` selectors |
| `badge` | none | a frame and a label over the document |
| `signer` | none | a bundle must be signed with this key |
| `capabilities` | none | for script hosts |

**Signed bundles.** An app can accept only bundles it signed: `scripts/sign_bundle.sh keygen mykey`, then `scripts/sign_bundle.sh ui.rfb mykey.key`, and in the app `DocumentPolicy::untrusted().signed_by(public_key)` with `DocumentSource::Bundle`, or `BundleAssets::from_signed_rfb` for the app's own assets (C: `rfSetAssetBundleSigned`).

**C.** `rfLoadDocument(ctx, container, &info)` with an `RfDocumentInfo` (the source) and an `RfDocumentPolicy` (zeroed with `sType` set: the strict policy; lists are text with spaces between the items, such as `actions = "news.open note:text"`). `rfUnloadDocument`, `rfGetDocument`.

**Do not rely on the sandbox for these:** a document can still draw anything inside its own box (so do not let remote content look like your own dialogs, and use the badge), and its own server sees which of its files are loaded. The run-able example is `examples/remote_ui` (`cargo run --release -p renderfi --example remote_ui`).

## Hot reload

Files read from a folder (`DirAssets`, or `RF_ASSETS_DIR`) are watched. When one changes on disk, the next `update` applies it again:

| file | what happens |
|---|---|
| a stylesheet or a file it imports | the sheet is put together again: a restyle |
| a language file | the texts change |
| an SVG or image from `src`, an SVG of a CSS `url()` | the picture changes |
| markup from `load_markup_file`, or a file it includes | it is built again and put in place of the old tree; `ui.asset_events()` has `MarkupReplaced { old, new }` |
| a file of [components](components.md) | its components are defined again; every instance is made again in place and keeps its node id, props and children |

Rebuilt markup is a new tree: node ids the app keeps are stale (find them again by id), and state kept in nodes (scroll, text being typed) is lost. Data bindings and stylesheets carry over. An app that keeps many node ids, like the modeler, loads its markup with `load_markup` instead and gets live CSS, languages and icons, while markup changes need a restart. A bad edit keeps the old tree and warns with the file and line.

A watcher thread notices changes (inotify on Linux, else it compares file times twice a second) and wakes the event loop; `update` then compares the times of the watched files. `ui.check_assets()` does that check at once. A bundle has no file times: nothing is watched and no thread runs. See [the cookbook](cookbook.md#hot-reload) for a complete example.
