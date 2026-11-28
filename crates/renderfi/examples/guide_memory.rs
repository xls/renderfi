//! The code of docs/guide/memory.md: where the memory of a UI goes, what
//! grew between two snapshots, and counting memory you own.
//!
//!   cargo run --release -p renderfi --example guide_memory

use renderfi::mem::{Counter, Gauge, Monitor};
use renderfi::native::{NativeWidget, Painter, Rect, WidgetCx};
use renderfi::Ui;

pub fn main() {
    usage();
    diff();
    leak_hints();
    own_memory();
}

fn rows(ui: &mut Ui, n: usize) {
    let root = ui.context().root().unwrap();
    for i in 0..n {
        let row = ui.add(Some(root), "text", "").unwrap();
        ui.set(row, "text", format!("row {i}")).unwrap();
    }
}

fn new_ui() -> Ui {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box style="flex-direction: column"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui
}

// region: memory-usage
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
// endregion

// region: memory-diff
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
// endregion

// region: memory-hints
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
// endregion

// region: memory-own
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
// endregion
