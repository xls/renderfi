# Charts and Markdown

Two content widgets, each in its own crate:

- `rf-charts`: `<chart>`, one native widget for line, area, bar, stacked bar, scatter, pie, donut and sparkline charts. A million points per series stay fast.
- `rf-markdown`: `<markdown>`, a Markdown viewer. Its parser is written from scratch (a CommonMark subset with GFM tables, task lists and strikethrough). The document becomes normal nodes: text with spans, boxes, images.

```toml
[dependencies]
rf-charts = { path = "path/to/renderfi/crates/rf-charts" }
rf-markdown = { path = "path/to/renderfi/crates/rf-markdown" }
```

## chart

Register the type once: `rf_charts::register(&mut ui)`. Simple data can come from markup; large or live data comes from code.

```html
<box style="flex-direction: column; gap: 8; height: 360">
  <chart kind="bar" data="2025: 3 5 2 8; 2026: 4 6 3 9" categories="Q1, Q2, Q3, Q4" style="height: 160"/>
  <chart kind="line" data="CPU: 0.2 0.5 0.4 0.7 0.6; GPU: 0.1 0.2 0.6 0.5 0.3" style="height: 160"/>
</box>
```

| attribute | default | meaning |
|---|---|---|
| `kind` | `line` | `line`, `area`, `bar`, `stacked-bar`, `scatter`, `pie`, `donut`, `sparkline` |
| `data` | empty | series as text: `name: v v v; name: v v v`. A value `x/y` is a point; plain values sit at x = 0, 1, 2 ... Bind it (`data={stats.cpu}`) for small live data |
| `categories` | empty | names of the bars or pie slices, separated by commas |
| `legend` | true | show the legend (for two series or more, and for pies) |
| `zoom` | true | line and area charts zoom with the wheel and pan with a drag |
| `view-start`, `view-end` | 0, 0 | the x range in view (0, 0: all). They follow the user's zoom |

The page below shows every kind. Run it: `cargo run --release -p rf-charts --example charts` (writes `out/charts-*.png`, dark and light, and a million points zoomed out and in).

```rust
// from: crates/rf-charts/examples/charts.rs#page
const PAGE: &str = r##"
<box class="app">
  <text class="title" style="font-size: 18">rf-charts</text>
  <box class="grid">
    <box class="card"><text class="title">Line</text><chart id="line" kind="line"/></box>
    <box class="card"><text class="title">Area</text><chart id="area" kind="area"/></box>
    <box class="card"><text class="title">Bar</text>
      <chart kind="bar" data="2024: 12 19 14 22 17 25; 2025: 15 21 18 24 23 29; 2026: 18 24 21 30 26 33" categories="Jan, Feb, Mar, Apr, May, Jun"/></box>
    <box class="card"><text class="title">Stacked bar</text>
      <chart kind="stacked-bar" data="Web: 30 42 38 51; Mobile: 22 25 31 40; Desktop: 12 10 9 8" categories="Q1, Q2, Q3, Q4"/></box>
    <box class="card"><text class="title">Scatter</text><chart id="scatter" kind="scatter"/></box>
    <box class="card"><text class="title">Pie</text>
      <chart kind="pie" data="Share: 42 26 14 10 8" categories="Chrome, Safari, Edge, Firefox, Other"/></box>
    <box class="card"><text class="title">Donut</text>
      <chart id="donut" kind="donut" data="Time: 5.2 3.1 1.4 0.8" categories="Layout, Paint, Text, Input"/></box>
    <box class="card"><text class="title">Sparklines</text>
      <box class="spark"><text class="muted">CPU</text><chart id="spark-cpu" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Memory</text><chart id="spark-mem" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Network</text><chart id="spark-net" kind="sparkline"/></box>
      <box class="spark"><text class="muted">Disk</text><chart id="spark-disk" kind="sparkline"/></box>
    </box>
  </box>
</box>"##;
```

### Data from code

```rust
// from: crates/rf-charts/examples/charts.rs#api
/// Data from code: a series, then live points. `append` repaints only:
/// no layout, and a view that shows the newest points keeps following.
pub fn show_samples(ui: &mut Ui, id: &str, samples: &[f64]) {
    let chart = ui.find(id).expect("a chart with this id");
    let throughput = Series::values("Throughput", samples[..samples.len() - 10].iter().copied());
    rf_charts::set_data(ui, chart, ChartData::new(vec![throughput]));
    let last: Vec<(f64, f64)> = (samples.len() - 10..samples.len()).map(|i| (i as f64, samples[i])).collect();
    rf_charts::append(ui, chart, 0, &last);
    if let Some(hit) = rf_charts::hovered(ui, chart) {
        println!("the pointer is over point {} of series {}", hit.index, hit.series);
    }
}
```

| function | what it does |
|---|---|
| `Series::new(name, points)`, `Series::values(name, values)`, `.with_color(argb)` | a series; points are kept sorted by x |
| `ChartData::new(series).with_categories(names)` | what a chart shows |
| `set_data(ui, node, data)` | show it |
| `append(ui, node, series, &points)` | live points: a repaint only |
| `edit(ui, node, \|data\| ...)` | change the data in place (drop old points: `series.drop_front(n)`) |
| `view`, `set_view(ui, node, start, end)`, `reset_view` | the x range in view |
| `hovered(ui, node) -> Option<Hit>` | the point, bar or slice under the pointer |
| `position(ui, node, series, index)` | where a point is drawn (window coordinates) |
| `legend(ui, node)` | the legend entries: box and series |
| `with(ui, node, \|chart, cx\| ...)` | anything else on the `Chart` |

The chart sends actions with event `"emit"`: `chart.view` (payload `"start end"`) when the user zooms or pans, `chart.toggle` (payload: the series name) when a legend entry is clicked (that hides or shows the series).

### Input

- Hover: a tooltip with the nearest point. Line and area charts show all series at that x with a crosshair.
- Line and area: the wheel zooms at the pointer, a drag or Shift+wheel pans. Keys when focused: Left/Right pan, `+`/`-` zoom, Home shows all.
- A click on a legend entry hides or shows its series.

### Large data

Each series keeps a min/max pyramid next to its points. A line is drawn through the first, smallest, largest and last point of each pixel column (the M4 method), so it looks the same as the line through all points, and spikes are never lost. The paths are kept until the data, the view or the size change, so hover and other repaints do not touch the points.

Measured on a Ryzen (`cargo run --release -p rf-charts --example charts`):

| case | time |
|---|---|
| downsample 1,000,000 points to 1,300 columns | 0.12 ms |
| a frame with a new view of 2 x 1,000,000 points | 0.8 ms |
| a repaint with the same view (hover) | 0.01 ms |
| append 100 points to a 1,000,000 point series, and a frame | 0.8 ms |

### Colors

The palette is the theme variables `--rf-chart-1` ... `--rf-chart-8` (series take them in order; a series' own color wins). `rf_charts::PALETTE_LIGHT` and `rf_charts::PALETTE_DARK` are ready-made sheets with the same hues for each background. Other variables: `--rf-chart-grid`, `--rf-chart-axis`, `--rf-chart-text`, `--rf-chart-muted`, `--rf-chart-tooltip`, `--rf-chart-bg` (the surface around pie slices), with fallbacks to `--rf-line`, `--rf-fg`, `--rf-muted`, `--rf-panel` and `--rf-bg`. Text uses the node's `font-size` (11 by default).

### Screen readers

The chart's name is a summary ("line chart, 2 series: CPU, GPU; values from 1 to 8") unless you set `label`. Inside is a list of the series; each is a list of its points in view (at most about 100: the extremes of 25 parts of the view).

## markdown

`Markdown::register(&mut ui)` adds the types and returns the controller. Load `rf_markdown::STYLE` before your own sheets. Then:

```rust
// from: crates/rf-markdown/examples/markdown.rs#loop
/// One frame of an app that shows Markdown. `md.input` is `ui.input` plus
/// links: a click on a link comes out as the `on-link` action with the URL.
/// `md.frame` builds the blocks of new or changed documents.
pub fn frame(ui: &mut Ui, md: &mut Markdown, events: Vec<Input>, (w, h): (f32, f32)) -> Vec<String> {
    let mut links = Vec::new();
    for event in events {
        for action in md.input(ui, event) {
            if &*action.name == "open-link" {
                links.push(action.payload.as_str().unwrap_or("").to_string());
            }
        }
    }
    ui.update(w, h);
    if md.frame(ui) {
        ui.update(w, h); // lay out the new blocks before drawing
    }
    links
}
```

```rust
// from: crates/rf-markdown/examples/markdown.rs#page
const PAGE: &str = r##"
<box id="page" class="page">
  <style> .page { flex-direction: column; background-color: var(--rf-bg); padding: 28 40; overflow: scroll } </style>
  <markdown id="doc" src="docs/guide/README.md" on-link="open-link" style="max-width: 920"/>
</box>"##;
```

| attribute | meaning |
|---|---|
| `text` | the document. Bind it or set it; a change re-renders only the changed blocks |
| `src` | a file to show instead. With an asset source ([assets.md](assets.md)) it is an asset path, read at once like markup. Without one it is a path on disk, read on a worker thread (`md.loading()` counts reads; `md.set_loaded_callback(f)` wakes your loop) |
| `base` | the folder for relative image paths and `src` (default: the folder of `src`) |
| `on-link` | the action name of link clicks (default `markdown.link`); event `link`, payload: the URL |

For a live preview call `md.set_text(&mut ui, node, text)`: it renders at once and returns `RenderStats` (blocks kept, made again, removed). Run it: `cargo run --release -p rf-markdown --example markdown` (renders this guide's README and a page of every feature to `out/markdown-*.png`, and times a 5,000-line document).

### What is supported

Headings (`#` and underlined), paragraphs, `*emphasis*`, `**strong**`, `` `code` ``, `~~strikethrough~~`, fenced and indented code blocks, block quotes, ordered and unordered lists (nested, loose and tight), task items (`- [x]`), links, autolinks (`<https://...>`), images, GFM tables with column alignment, thematic breaks, hard breaks, backslash escapes and entities. Not supported: raw HTML, reference links (`[a][ref]`), footnotes.

Math (not CommonMark): `$x^2$` is a formula in the line and `$$...$$` one in display style, as TeX. They become `math` nodes of `rf-math` (class `md-math`, and `block` for a formula on its own lines): see [math.md](math.md#in-markdown). The math type and its font load with the first formula of a document.

The parser can be used alone: `rf_markdown::parse(text)` gives the blocks, `rf_markdown::inline::parse(text)` the inline content, `rf_markdown::to_html(&blocks)` HTML in the form of the CommonMark spec (the tests check 121 spec examples).

### The nodes

| node | is | made for |
|---|---|---|
| `markdown` | a box (column) | the document; holds `md-chunk` boxes of up to 64 top-level blocks, so a change restyles one chunk |
| `md-heading` | text, class `h1` ... `h6`, role `heading` | a heading |
| `md-p` | text | a paragraph |
| `md-span` | span, classes `b`, `i`, `code`, `del`, `link` (with `href`), `tok-<kind>` (`tok-keyword`, `tok-string`, `tok-comment`, ...) | a run of inline text with one style |
| `md-code`, `md-code-text` | box, text (`white-space: pre`) | a code block |
| `md-quote`, `md-quote-bar`, `md-quote-body` | boxes | a block quote |
| `md-list` (class `loose`), `md-item`, `md-marker`, `md-task` (class `done`), `md-item-body` | boxes and text | lists |
| `md-table`, `md-cell` (classes `th`, `odd`) | a grid of text | a table |
| `md-hr` | box | a thematic break |
| `math.md-math` | a formula (`rf-math`), in the text or as a block (class `block`) | `$...$` and `$$...$$` |
| `md-image` | image, in the text | an image. With an asset source its `src` is the asset path (or the URL) and the node loads it like any `image`. Without one the file on disk is decoded on a worker (`ui.load_image_file_async`) and a 1x1 placeholder shows until then |

### Looks

`rf_markdown::STYLE` uses theme variables with fallbacks: `--rf-md-fg`, `--rf-md-heading`, `--rf-md-em`, `--rf-md-muted`, `--rf-md-link`, `--rf-md-code-fg`, `--rf-md-code-bg`, `--rf-md-line`, `--rf-md-quote`, `--rf-md-table-head`, `--rf-md-table-odd`, `--rf-md-accent`, and for code the code editor's variables (`--rf-code-keyword`, `--rf-code-string`, `--rf-code-comment`, ...; see [the code editor](code-editor.md#themes)). They fall back to the usual theme names (`--rf-fg`, `--rf-muted`, `--rf-accent`, `--rf-line`, `--rf-field`, `--rf-header`). Sans text has no italic face yet, so give `--rf-md-em` a color that stands out. Strikethrough is shown muted (there is no `text-decoration` yet).

### Code colors

Code blocks are colored by a `Highlighter`: it returns byte ranges with a class, and the view makes them `md-span.tok-<class>`. `rf_markdown::Simple` (the default) uses the code editor's highlighter (`rf-syntax`): the fence's language by name or file extension, with the grammars of Rust, C and C++, JSON, CSS, XML/RFML/HTML, Markdown, GLSL/HLSL/WGSL, Python and JavaScript/TypeScript, and any grammar you add with `rf_syntax::register`. Use `md.set_highlighter(rf_markdown::Plain)` for no colors, or your own type.

### Limits

- Text selection and copy work in text fields only: the core has no selection for plain text yet, so Markdown text cannot be selected.
- Links are spans: the pointer is a hand over the whole paragraph that has a link, not only over the link.

### How fast

A 5,000-line document (678 blocks, 16,900 nodes), measured with `cargo run --release -p rf-markdown --example markdown`:

| step | first render | one changed line |
|---|---|---|
| parse and build nodes | 7 ms | 1.2 ms (1 block made again, 677 kept) |
| `ui.update` | 29 ms | 12 ms (779 nodes restyled; the flex layout of the whole tree is most of it) |
| display list | 3 ms | 5 ms |
