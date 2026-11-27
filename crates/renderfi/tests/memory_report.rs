//! Memory reports (`Ui::memory_usage`, `Ui::memory_snapshot`): counts
//! that come back after create and destroy cycles, a planted leak that a
//! snapshot diff finds, and leak hints while the UI is idle.
//!
//! One test, so that no other test in this binary changes the process's
//! memory counters meanwhile.

use renderfi::native::{NativeWidget, Painter, Rect, WidgetCx};
use renderfi::{NodeId, Ui};
use renderfi::mem::{Snapshot, Usage};

/// A widget that holds a buffer of its own.
struct Holder {
    data: Vec<u8>,
}

impl NativeWidget for Holder {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        p.rect(Rect::new(0.0, 0.0, 10.0, 10.0), 0xFF33_6699);
    }
    fn heap_bytes(&self) -> usize {
        self.data.capacity()
    }
}

fn new_ui() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.register_native("holder", "box", vec![], &[], |_| Box::new(Holder { data: vec![0; 10_000] })).unwrap();
    ui.set_stylesheet("main", ".row { height: 18; padding: 2 } .big { color: #ddd; font-size: 14 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 400; height: 300").unwrap();
    ui.set_root(root).unwrap();
    (ui, root)
}

/// A batch of rows with text, a widget and an image under `root`.
fn add_rows(ui: &mut Ui, root: NodeId, n: usize) -> Vec<NodeId> {
    (0..n)
        .map(|i| {
            let row = ui.add(Some(root), "box", "").unwrap();
            ui.add_class(row, "row").unwrap();
            let text = ui.add(Some(row), "text", "").unwrap();
            ui.set(text, "text", format!("row number {i}")).unwrap();
            ui.add_class(text, "big").unwrap();
            ui.add(Some(row), "holder", "width: 10; height: 10").unwrap();
            row
        })
        .collect()
}

fn bytes(u: &Usage, category: &str) -> (u64, u64) {
    u.get(category).map_or((0, 0), |e| (e.bytes, e.count))
}

fn frame(ui: &mut Ui) {
    ui.update(400.0, 300.0);
    let _ = ui.render(400, 300, 1.0);
}

#[test]
fn memory_reports() {
    // (looking at memory once lets the renderers report theirs)
    let _ = Usage::globals();
    let before_ui = Usage::globals();

    {
        let (mut ui, root) = new_ui();
        frame(&mut ui);
        let empty = ui.memory_usage();
        for category in ["nodes/tree", "styles/computed", "layout/boxes", "text/layouts", "display/list", "text/font data", "widgets/state"] {
            assert!(empty.get(category).is_some(), "no {category} in {}", empty.summary());
        }

        // ---- create and destroy, again and again: the counts come back ----
        let mut after: Vec<Usage> = Vec::new();
        for _ in 0..4 {
            let rows = add_rows(&mut ui, root, 200);
            frame(&mut ui);
            let full = ui.memory_usage();
            assert_eq!(bytes(&full, "nodes/tree").1, bytes(&empty, "nodes/tree").1 + 600);
            assert_eq!(bytes(&full, "widgets/state").1, 200);
            assert!(bytes(&full, "widgets/state").0 >= 200 * 10_000);
            // the CPU renderer drew glyphs, and says so
            assert!(bytes(&full, "text/glyph masks (cpu)").0 > 0, "{}", full.summary());
            for row in rows {
                ui.destroy(row).unwrap();
            }
            frame(&mut ui);
            after.push(ui.memory_usage());
        }
        for u in &after {
            assert_eq!(bytes(u, "nodes/tree").1, bytes(&empty, "nodes/tree").1, "nodes left over");
            assert_eq!(bytes(u, "widgets/state").1, 0, "widgets left over");
        }
        // capacities grew in the first cycle; after it nothing moves
        for category in ["nodes/tree", "widgets/state", "styles/computed", "layout/boxes", "display/list", "display/kept pieces"] {
            let seen: Vec<(u64, u64)> = after[1..].iter().map(|u| bytes(u, category)).collect();
            assert!(seen.windows(2).all(|w| w[0] == w[1]), "{category} drifts: {seen:?}");
        }

        // ---- a planted leak: rows of a type nobody removes, and images ----
        let a = ui.memory_snapshot();
        for i in 0..50 {
            let leak = ui.add(Some(root), "holder", "width: 4; height: 4").unwrap();
            ui.set(leak, "id", format!("leak-{i}")).unwrap();
            ui.set_image(&format!("leaked-{i}"), 16, 16, vec![0xFFFF_0000; 256]);
        }
        frame(&mut ui);
        let b = ui.memory_snapshot();
        let diff = a.diff(&b);
        let grew = |category: &str, key: &str| diff.iter().find(|c| c.category == category && c.key == key).map(|c| (c.bytes(), c.count()));
        assert_eq!(grew("nodes/tree", "holder").map(|g| g.1), Some(50), "{diff:?}");
        assert_eq!(grew("widgets/state", "holder").map(|g| g.1), Some(50));
        assert!(grew("widgets/state", "").is_some_and(|g| g.0 >= 50 * 10_000));
        assert_eq!(grew("images/decoded", "leaked-7"), Some((size_of::<renderfi::Image>() as i64 + 1024, 1)));
        assert!(grew("nodes/tree", "text").is_none(), "the text nodes did not change");
        // the biggest growth comes first
        assert_eq!(diff[0].key, "");
        let json = rf_util::Json::parse(&b.to_json().to_string()).unwrap();
        assert_eq!(Snapshot::from_json(&json), b);

        // ---- leak hints: memory that grows while the UI does nothing ----
        let mut monitor = renderfi::mem::Monitor::new(60.0);
        let mut activity = ui.activity();
        for i in 0..8 {
            // the app keeps adding images nobody shows
            ui.set_image(&format!("idle-{i}"), 8, 8, vec![0; 64]);
            frame(&mut ui);
            let idle = ui.activity() == activity;
            activity = ui.activity();
            monitor.sample(i as f64, &ui.memory_usage(), idle);
        }
        let hints = monitor.leak_hints();
        assert!(hints.iter().any(|h| h.category == "images/decoded" && h.count >= 5), "{hints:?}");
        assert!(!hints.iter().any(|h| h.category == "nodes/tree"), "{hints:?}");
    }

    // ---- the Ui and its renderer are gone: so is their share of the counters ----
    let after_ui = Usage::globals();
    for category in ["text/glyph masks (cpu)", "text/glyph runs (cpu)", "images/cpu renderer copies", "cpu renderer/shadows", "cpu renderer/paths"] {
        assert_eq!(bytes(&after_ui, category), bytes(&before_ui, category), "{category}");
    }
}
