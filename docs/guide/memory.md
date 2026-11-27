# Memory

Where does the memory of my app go, and does it grow? renderfi answers both, and it costs nothing measurable while nobody asks.

There are four ways to look:

- **The profiler** (Ctrl+Shift+P): the **Memory** tab beside Counters. A table by category with the bytes, the peak, the change since the profiler opened and the count, a graph of the total over time, leak hints, **Snapshot** and **Diff**, and **Allocs** (allocations per zone).
- **`RF_MEMORY_LOG=<seconds>`**: a summary on stderr every so many seconds (`RF_MEMORY_LOG=on`: every 5 seconds).
- **The inspection protocol**: `Memory.getUsage`, `Memory.snapshot`, `Memory.diff` for tools and AI agents, and `rf-inspect memory` on the command line ([inspecting.md](inspecting.md)).
- **From Rust**: `Ui::memory_usage` and `Ui::memory_snapshot`.

## How it counts

Two ways, both cheap:

- **Reports.** What a `Ui` owns (its nodes, styles, boxes, text layouts, display list, widgets, images) is measured only when someone asks, from the sizes of its vectors and maps. Nothing runs between two questions.
- **Counters.** Memory that lives outside the `Ui` is counted where it is made and freed: GPU buffers and textures in each backend, the CPU renderer's glyph and image caches, the GPU atlas. A counter is a static number; a change is one atomic add when a big buffer is made or freed. A renderer that knows its size sets its share once per frame, and only after someone asked for memory numbers once (before that it is one relaxed load per frame).

The sizes are what the data structures hold: capacities and buffer sizes, not what the allocator adds around them. Data shared by several owners counts once (a style that 1000 rows share, a display list piece that the frame and a widget share).

## Categories

A category is `group/name`. The groups add up to the total.

| Category | What it holds |
|---|---|
| `nodes/tree` | the nodes: their slots, child lists, properties and texts. Count: nodes. |
| `nodes/names` | atoms (property and type names) and shared class lists |
| `styles/computed` | computed styles; nodes with the same style share one. Count: distinct styles. |
| `styles/cascade`, `styles/variables` | the cascade's results per node, shared sheets, CSS variables, parsed values |
| `styles/stylesheets` | the parsed stylesheets. Count: rules. |
| `layout/boxes`, `layout/cache` | the box of every node, and the layout's cache |
| `text/layouts` | laid-out text (shaped glyph runs, lines), cached by content |
| `text/font data`, `text/font files` | fonts on the heap; fonts mapped from their files (pages the system can drop and read again). Fonts built into the program are neither. |
| `text/glyph masks (cpu)`, `text/glyph runs (cpu)` | the CPU renderer's glyph images and the lines made from them |
| `text/glyph sprites (gpu)` | the GPU atlas's table of glyphs |
| `display/list`, `display/kept pieces`, `display/layer pictures`, `display/drawings` | the frame's display list, the pieces kept between frames, the pictures of layers, canvas drawings |
| `images/decoded` | app images (`set_image`, `load_image`), by name in snapshots |
| `images/vectors` | SVG images, by name in snapshots |
| `images/cpu renderer copies`, `images/atlas pages (cpu copy)` | the renderers' copies of images and the CPU side of the GPU atlas |
| `cpu renderer/shadows`, `cpu renderer/paths` | shadow images and vector paths of the CPU renderer |
| `widgets/state` | native widgets: their struct, what `NativeWidget::heap_bytes` says, and their caches. By widget type in snapshots. |
| `data/bindings` | data values, bindings and lists (`set_data`, `set_list`) |
| `gpu/vulkan/buffers`, `gpu/vulkan/images` | GPU memory the Vulkan backend allocated (the swapchain's images are the driver's) |
| `gpu/metal/device allocated` | what the Metal device says the process allocated |
| `gpu/d3d12/local`, `gpu/d3d12/shared` | what the D3D12 adapter says the process uses, in GPU memory and in system memory |
| `gpu/webgpu/buffers`, `gpu/webgpu/textures` | buffers and textures the WebGPU backend made |
| `gpu/sprite tables` | the GPU atlas's tables of paths and image tiles |

`Ui::memory_usage` reports the `Ui` it is called on and every counter of the process. An app with several windows has a `Ui` per window; ask each.

```rust
// from: crates/renderfi/examples/guide_memory.rs#memory-usage
/// Bytes and items per category: what the `Ui` holds, and the process's
/// counters (renderers, GPU memory).
pub fn usage() {
    let mut ui = new_ui();
    rows(&mut ui, 100);
    ui.update(400.0, 300.0);

    let usage = ui.memory_usage();
    let nodes = usage.get("nodes/tree").unwrap();
    assert_eq!(nodes.count, 101); // the box and its 100 rows
    assert!(usage.total() > nodes.bytes);
    for (group, bytes) in usage.groups() {
        println!("{group:<12} {}", renderfi::mem::bytes_text(bytes));
    }
    println!("{}", usage.summary()); // one line per category
}
```

## Snapshots and what grew

A snapshot is the usage with details: nodes by type, images and vector images by name, widgets by type, drawings by name. `Snapshot::diff` lists every category and detail whose bytes or count changed, the largest growth first.

```rust
// from: crates/renderfi/examples/guide_memory.rs#memory-diff
/// Take a snapshot, let the app work, and see what grew: categories, and
/// details such as nodes by type and images by name.
pub fn diff() {
    let mut ui = new_ui();
    ui.update(400.0, 300.0);
    let before = ui.memory_snapshot();

    rows(&mut ui, 30); // the app makes rows and never removes them
    ui.set_image("thumbnail-7", 64, 64, vec![0; 64 * 64]);
    ui.update(400.0, 300.0);

    let changes = before.diff(&ui.memory_snapshot()); // the largest growth first
    let texts = changes.iter().find(|c| c.category == "nodes/tree" && c.key == "text").unwrap();
    assert_eq!(texts.count(), 30);
    assert!(changes.iter().any(|c| c.category == "images/decoded" && c.key == "thumbnail-7"));
}
```

In the profiler: **Snapshot**, then use the app, then **Diff**. Over the protocol: `Memory.snapshot`, then `Memory.diff` (against now, or against a second snapshot).

## Leak hints

An idle UI should not need more memory. A `Monitor` samples the usage now and then; a sample is idle when `Ui::activity` did not move since the one before (no change to nodes, properties or styles). A category that grew in the last 5 idle samples or more, and never fell meanwhile, is a leak hint. The profiler marks it with `leak?`, `Memory.getUsage` returns it in `leakHints`, and `RF_MEMORY_LOG` prints it.

```rust
// from: crates/renderfi/examples/guide_memory.rs#memory-hints
/// Memory that grows while the UI does nothing is worth a look. A
/// `Monitor` keeps the history, the peaks, and finds such counts.
pub fn leak_hints() {
    let mut ui = new_ui();
    ui.update(400.0, 300.0);
    let mut monitor = Monitor::new(60.0);
    let mut activity = ui.activity();
    for second in 0..8 {
        // a cache of the app's that only grows
        ui.set_image(&format!("cached-{second}"), 16, 16, vec![0; 256]);
        ui.update(400.0, 300.0);
        let idle = ui.activity() == activity; // no change to nodes or styles
        activity = ui.activity();
        monitor.sample(second as f64, &ui.memory_usage(), idle);
    }
    let hints = monitor.leak_hints();
    assert!(hints.iter().any(|h| h.category == "images/decoded"));
}
```

A hint is a reason to look, not proof: a cache that fills up and then stops is fine.

## The whole heap, and allocations per zone

The categories count what renderfi's data structures hold. For the whole heap of the process, turn on rf-trace's feature `alloc` and install its counting allocator:

```toml
[dependencies]
rf-trace = { path = "path/to/renderfi/crates/rf-trace", features = ["alloc"] }
```

```rust
// from: crates/rf-trace/tests/alloc.rs#memory-alloc
// In the program (main.rs), once: every allocation of the process is counted.
#[global_allocator]
static ALLOC: rf_trace::alloc::CountingAlloc = rf_trace::alloc::CountingAlloc::SYSTEM;
```

Then:

- every report has `heap`: the live bytes, the live blocks and the allocations so far (`rf_trace::heap()`);
- the profiler's **Allocs** view lists the allocations and bytes per zone in the frames on show, and per frame;
- each frame mark records the counters `heap bytes` and `allocs per frame` (they show in Counters).

Without the feature none of this code is built, and a zone is as small as before. With it, an allocation and its free cost about 14 ns more (two atomic adds each).

## Counting memory you own

A native widget says what it holds with `NativeWidget::heap_bytes`; it shows in `widgets/state`. A library that makes big buffers keeps a static `Counter`, or a `Gauge` when it knows its size as a whole. A dropped gauge gives its bytes back, so counts cannot drift.

```rust
// from: crates/renderfi/examples/guide_memory.rs#memory-own
/// Memory your code owns can be in the reports too. A native widget says
/// what it holds; a library that makes big buffers keeps a counter.
struct Waveform {
    samples: Vec<f32>,
}

impl NativeWidget for Waveform {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        p.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0xFF40_80C0);
    }
    /// Counted in `widgets/state`, by widget type in snapshots.
    fn heap_bytes(&self) -> usize {
        self.samples.capacity() * size_of::<f32>()
    }
}

/// A process-wide count: one atomic add when a buffer is made or freed.
static DECODED_AUDIO: Counter = Counter::new("audio/decoded");

struct Clip {
    pcm: Vec<i16>,
}

impl Clip {
    fn new(len: usize) -> Clip {
        DECODED_AUDIO.add(len * 2);
        Clip { pcm: vec![0; len] }
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        DECODED_AUDIO.sub(self.pcm.len() * 2);
    }
}

/// An owner that knows its size sets a gauge now and then (once per
/// frame); dropping the gauge gives its bytes back.
struct Cache {
    entries: Vec<Vec<u8>>,
    gauge: Gauge,
}

static CACHES: Counter = Counter::new("app/caches");

pub fn own_memory() {
    let mut ui = new_ui();
    ui.register_native("waveform", "box", vec![], &[], |_| Box::new(Waveform { samples: vec![0.0; 48_000] })).unwrap();
    let root = ui.context().root().unwrap();
    ui.add(Some(root), "waveform", "width: 200; height: 40").unwrap();
    ui.update(400.0, 300.0);

    let clip = Clip::new(44_100);
    let mut cache = Cache { entries: vec![vec![0; 1000]; 8], gauge: Gauge::new(&CACHES) };
    cache.gauge.set(cache.entries.iter().map(|e| e.capacity()).sum(), cache.entries.len());

    let usage = ui.memory_usage();
    assert!(usage.get("widgets/state").unwrap().bytes >= 48_000 * 4);
    assert!(usage.get("audio/decoded").unwrap().bytes >= 88_200);
    assert!(usage.get("app/caches").unwrap().bytes >= 8000);
    drop((clip, cache));
}
```

## RF_MEMORY_LOG

```text
$ RF_MEMORY_LOG=2 ./my-app
[rf memory] 4.81 MB (+12.0 KB since the last) | text 3.10 MB | display 640.2 KB | nodes 520.0 KB | ...
  nodes/tree                        312.5 KB  peak   312.5 KB        +0 B     2001
  text/layouts                       2.90 MB  peak    2.90 MB    +12.0 KB     6012
  ...
  leak? images/decoded grew +48.0 KB (+12 items) in 6 idle samples
```

The number is the seconds between two summaries. `Ui::set_memory_log` changes it in code; the profiler's and the inspector's own UIs never print.

## What it costs

`cargo run --release -p renderfi --example memory_cost` (a desktop x86-64 machine):

| | |
|---|---|
| per frame while nobody looks | one relaxed load per renderer: below what can be measured (0.00 ns over an empty loop) |
| a counter change (a GPU buffer made or freed) | about 4 ns |
| a gauge set to what it has | 0.2 ns |
| a frame of 2000 text rows on the CPU renderer (median) | 691.5 us before anyone looks, 692.1 us after (the renderers set their gauges): the same within noise |
| `memory_usage`, 2000 rows | about 0.2 ms |
| `memory_usage`, 20000 rows | about 1 ms |
| the counting allocator (feature `alloc`) | about 14 ns more per allocation and free |

The profiler samples twice a second while it is open, on its own trace lane: its time is not the app's.

## What is not counted

- Memory the system or the drivers keep for the app: the window's swapchain, driver caches, the fatmap clip mask cache (it has a limit: `RF_CPU_CACHE_MB`).
- Small allocations inside data that is measured by its capacity (the text of a property that several nodes share counts for each).
- Memory of your own code, unless you count it (above).
