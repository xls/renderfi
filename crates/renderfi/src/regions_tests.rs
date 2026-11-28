//! Tests of parts: the builder, paths, selectors, the default parts from
//! accessibility, changes through a widget, part hosts, and that nothing
//! is built while no tool asks.

use super::*;
use crate::native::{AccessBuilder, NativeWidget, Painter, WidgetCx, prop};
use crate::{Kind, Ui};

/// Three knobs side by side; each one is a part with an editable value.
struct Knobs {
    values: Vec<f64>,
}

impl NativeWidget for Knobs {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        for i in 0..self.values.len() {
            p.rect(Rect::new(i as f32 * 40.0, 0.0, 30.0, 30.0), 0xFF40_4040);
        }
    }

    fn inspect(&self, _cx: &WidgetCx, b: &mut InspectBuilder) {
        for (i, v) in self.values.iter().enumerate() {
            b.begin("knob", i, Rect::new(i as f32 * 40.0, 0.0, 30.0, 30.0));
            b.label(&format!("Knob {}", i + 1));
            b.selected(i == 1);
            b.edit("value", *v);
            b.choice("mode", "soft", &["soft", "hard"], false);
            b.var("--knob-color");
            b.begin("thumb", "", Rect::new(i as f32 * 40.0 + 10.0, 10.0, 10.0, 10.0));
            b.end();
            b.end();
        }
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let i = part.index("knob").filter(|&i| i < self.values.len()).ok_or("no such knob")?;
        if name != "value" {
            return Err(format!("no property {name}"));
        }
        let Value::Float(v) = value else { return Err("a number is needed".into()) };
        self.values[i] = *v;
        // (as a user's change: the app sees it, and can keep it for undo)
        cx.emit("knob.changed", format!("{i}={v}"));
        cx.request_repaint();
        Ok(())
    }
}

/// Only screen-reader nodes: the default parts come from them.
struct Cells;

impl NativeWidget for Cells {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn access(&self, _cx: &WidgetCx, b: &mut AccessBuilder) {
        b.begin(1, "grid", "Cells", Rect::new(0.0, 0.0, 100.0, 40.0));
        for i in 0..2u64 {
            b.begin(10 + i, "gridcell", &format!("A{}", i + 1), Rect::new(i as f32 * 50.0, 0.0, 50.0, 20.0));
            b.value(&format!("{}", i * 7));
            b.end();
        }
        b.begin(20, "scrollbar", "Scroll", Rect::new(0.0, 30.0, 100.0, 10.0));
        b.range(0.25, 0.0, 1.0, 0.1);
        b.end();
        b.end();
    }

    fn event(&mut self, cx: &mut WidgetCx, e: &crate::native::Event) -> crate::native::Handled {
        if let crate::native::Event::AccessSetValue { id, value } = e {
            cx.emit("scrolled", format!("{id}:{value}"));
        }
        crate::native::Handled::No
    }
}

fn ui() -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.register_native("knobs", "box", vec![prop("size", Kind::Float, 0.0)], &[], |_| Box::new(Knobs { values: vec![0.5, 1.0, 2.0] })).unwrap();
    ui.register_native("cells", "box", vec![], &[], |_| Box::new(Cells)).unwrap();
    let root = ui
        .load_markup(
            r#"<box style="padding: 10; flex-direction: column; align-items: flex-start; gap: 10">
  <style> knobs { --knob-color: #ff8800 } </style>
  <knobs id="k" style="width: 120; height: 30"/>
  <cells id="c" style="width: 100; height: 40"/>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (k, c) = (ui.find("k").unwrap(), ui.find("c").unwrap());
    (ui, k, c)
}

#[test]
fn a_widget_describes_its_parts_in_window_coordinates() {
    let (ui, k, _) = ui();
    let parts = ui.regions(k).expect("a native widget has parts");
    let text = regions_text(&parts);
    assert_eq!(
        text,
        "\
knob#0 \"Knob 1\" [10 10 30x30]
  thumb#0 [20 20 10x10]
knob#1 \"Knob 2\" [50 10 30x30] :selected
  thumb#0 [60 20 10x10]
knob#2 \"Knob 3\" [90 10 30x30]
  thumb#0 [100 20 10x10]
"
    );
    let knob = Region::find(&parts, "knob:1").unwrap();
    assert_eq!(knob.prop("value").unwrap().value, Value::Float(1.0));
    assert_eq!(knob.prop("mode").unwrap().type_name(), "choice");
    assert_eq!(knob.vars, vec![("--knob-color".to_string(), "#ff8800".to_string())]);
    assert!(Region::find(&parts, "knob:1/thumb:0").is_some());
    assert!(Region::find(&parts, "knob:7").is_none());
}

#[test]
fn the_default_parts_are_the_screen_reader_nodes() {
    let (ui, _, c) = ui();
    let parts = ui.regions(c).unwrap();
    assert_eq!(
        regions_text(&parts),
        "\
grid#1 \"Cells\" [10 50 100x40]
  cell#10 \"A1\" [10 50 50x20]
  cell#11 \"A2\" [60 50 50x20]
  scrollbar#20 \"Scroll\" [10 80 100x10]
"
    );
    let cell = Region::find(&parts, "grid:1/cell:11").unwrap();
    assert_eq!(cell.prop("value").unwrap().value, Value::from("7"));
    assert_eq!(cell.access, 11);
}

#[test]
fn a_scroll_bar_from_accessibility_is_set_through_its_number() {
    let (mut ui, _, c) = ui();
    assert_eq!(ui.set_region_property(c, "grid:1/scrollbar:20", "position", Value::from("0.75")), Ok(RegionSet::Done));
    let log: Vec<String> = ui.take_actions().iter().map(|a| a.payload.as_str().unwrap_or("").to_string()).collect();
    assert_eq!(log, vec!["20:0.75".to_string()]);
    // a value from accessibility that has no number cannot be set
    assert!(ui.set_region_property(c, "grid:1/cell:10", "value", Value::from("x")).is_err());
}

#[test]
fn a_change_goes_through_the_widget() {
    let (mut ui, k, _) = ui();
    // text from a tool is brought to the property's type
    assert_eq!(ui.set_region_property(k, "knob:2", "value", Value::from("4.5")), Ok(RegionSet::Done));
    let actions = ui.take_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(&*actions[0].name, "knob.changed");
    assert_eq!(actions[0].payload, Value::from("2=4.5"));
    let parts = ui.regions(k).unwrap();
    assert_eq!(Region::find(&parts, "knob:2").unwrap().prop("value").unwrap().value, Value::Float(4.5));
    // what cannot be done says why
    assert!(ui.set_region_property(k, "knob:2", "value", Value::from("loud")).unwrap_err().contains("number"));
    assert!(ui.set_region_property(k, "knob:2", "mode", Value::from("hard")).unwrap_err().contains("cannot be changed"));
    assert!(ui.set_region_property(k, "knob:9", "value", Value::Float(1.0)).unwrap_err().contains("no part"));
    assert!(ui.set_region_property(k, "nonsense", "value", Value::Float(1.0)).is_err());
}

#[test]
fn a_pick_finds_the_deepest_part() {
    let (ui, k, c) = ui();
    assert_eq!(ui.region_at(k, 65.0, 25.0).as_deref(), Some("knob:1/thumb:0"));
    assert_eq!(ui.region_at(k, 52.0, 12.0).as_deref(), Some("knob:1"));
    assert_eq!(ui.region_at(k, 45.0, 12.0), None);
    assert_eq!(ui.region_at(c, 70.0, 55.0).as_deref(), Some("grid:1/cell:11"));
}

#[test]
fn parts_are_built_only_when_a_tool_asks() {
    let (mut ui, k, _) = ui();
    for i in 0..20 {
        ui.update(400.0 + i as f32, 300.0);
        let _ = ui.render(200, 150, 1.0);
    }
    assert_eq!(ui.native_stats(k).unwrap().inspects, 0, "no tool asked: inspect is never called");
    let _ = ui.regions(k);
    assert_eq!(ui.native_stats(k).unwrap().inspects, 1);
}

#[test]
fn part_selectors() {
    let (ui, k, _) = ui();
    let parts = ui.regions(k).unwrap();
    let find = |s: &str| RegionSelector::parse(s).unwrap().select(&parts);
    assert_eq!(find("knob"), vec!["knob:0", "knob:1", "knob:2"]);
    assert_eq!(find("knob#2"), vec!["knob:2"]);
    assert_eq!(find("knob[value=1.0]"), vec!["knob:1"]);
    assert_eq!(find("knob[value>=1]"), vec!["knob:1", "knob:2"]);
    assert_eq!(find("knob[value<1]"), vec!["knob:0"]);
    assert_eq!(find("knob[value!=1]"), vec!["knob:0", "knob:2"]);
    assert_eq!(find("*[label=\"Knob 3\"]"), vec!["knob:2"]);
    assert_eq!(find("*[label~=knob 1]"), vec!["knob:0"]);
    assert_eq!(find("*[label^=Knob][label$=2]"), vec!["knob:1"]);
    assert_eq!(find("knob:selected"), vec!["knob:1"]);
    assert_eq!(find("knob:not-selected thumb"), vec!["knob:0/thumb:0", "knob:2/thumb:0"]);
    assert_eq!(find("knob:selected > thumb"), vec!["knob:1/thumb:0"]);
    assert_eq!(find("thumb"), vec!["knob:0/thumb:0", "knob:1/thumb:0", "knob:2/thumb:0"]);
    assert_eq!(find("knob[mode]"), vec!["knob:0", "knob:1", "knob:2"]);
    assert_eq!(find("knob[missing]"), Vec::<String>::new());
    assert_eq!(find("knob > knob"), Vec::<String>::new());
    // a node selector, then the part selector
    assert_eq!(ui.select_regions("#k >> knob#1 thumb").unwrap(), vec![(k, "knob:1/thumb:0".to_string())]);
    assert_eq!(ui.select_regions("knob[value=2]").unwrap(), vec![(k, "knob:2".to_string())]);
    // bad selectors say what is wrong
    for bad in ["", "knob[", "knob[value", "> knob", "knob >", "knob:shiny", "knob % x"] {
        assert!(RegionSelector::parse(bad).is_err(), "{bad:?} should not parse");
    }
    assert_eq!(RegionSelector::parse("lane[layer=2]  key[time=1.5]:selected").unwrap().to_string(), "lane[layer=\"2\"] key[time=\"1.5\"]:selected");
}

#[test]
fn paths_name_parts() {
    let p = RegionPath::parse("layer:2/lane:0/key:17").unwrap();
    assert_eq!(p.kind(), "key");
    assert_eq!(p.index("layer"), Some(2));
    assert_eq!(p.id("key"), Some("17"));
    assert_eq!(p.id("cell"), None);
    assert_eq!(p.to_string(), "layer:2/lane:0/key:17");
    assert!(RegionPath::parse("layer").is_none());
}

#[test]
fn a_part_host_gives_parts_in_its_frame() {
    let (mut ui, k, _) = ui();
    let host = ui.context().node(k).and_then(|n| n.parent).unwrap();
    ui.set_region_host(host, true);
    assert!(!ui.regions_wanted(host), "nobody asked yet");
    // a tool asks: nothing yet, and the host is asked
    assert!(ui.regions(host).is_none());
    assert!(ui.regions_wanted(host) && ui.regions_pending(host));
    let version = ui.regions_version();
    // the host's frame: it gives the parts and takes the changes
    ui.put_regions(host, |_, b| {
        b.begin("lane", 3, Rect::new(0.0, 0.0, 50.0, 10.0));
        b.edit("mute", false);
        b.end();
    });
    assert!(!ui.regions_wanted(host));
    assert_eq!(ui.regions_version(), version + 1);
    let parts = ui.cached_regions(host).unwrap();
    assert_eq!(regions_text(&parts), "lane#3 [0 0 50x10]\n");
    // the same parts again change nothing for tools
    let _ = ui.regions(host);
    ui.put_regions(host, |_, b| {
        b.begin("lane", 3, Rect::new(0.0, 0.0, 50.0, 10.0));
        b.edit("mute", false);
        b.end();
    });
    assert_eq!(ui.regions_version(), version + 1);
    // a change waits for the host's next frame
    assert_eq!(ui.set_region_property(host, "lane:3", "mute", Value::from("true")), Ok(RegionSet::Queued));
    let edits = ui.take_region_edits(host);
    assert_eq!(edits, vec![RegionEdit { path: RegionPath::parse("lane:3").unwrap(), name: "mute".into(), value: Value::Bool(true) }]);
    assert!(ui.take_region_edits(host).is_empty());
}

#[test]
fn a_part_is_marked_in_the_picture() {
    let (mut ui, k, _) = ui();
    let parts = ui.regions(k).unwrap();
    let r = Region::find(&parts, "knob:1").unwrap().rect;
    ui.highlight_region(k, r, "knob:1");
    assert_eq!(ui.highlight().and_then(|h| h.part), Some(r));
    ui.set_highlight(None);
    assert!(ui.highlight().is_none());
}

// ---- picks: real nodes and parts ----------------------------------------------

fn boxed(ui: &mut Ui, parent: NodeId, r: Rect) -> NodeId {
    let style = format!("position: absolute; left: {}; top: {}; width: {}; height: {}", r.x, r.y, r.width, r.height);
    ui.add(Some(parent), "box", &style).unwrap()
}

/// A root, and a part host in it at (0, 0) of 300 x 100.
fn host_ui() -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 400; height: 300").unwrap();
    ui.set_root(root).unwrap();
    let host = boxed(&mut ui, root, Rect::new(0.0, 0.0, 300.0, 100.0));
    ui.set_region_host(host, true);
    (ui, root, host)
}

#[test]
fn a_pick_gets_the_deepest_node_or_part() {
    let (mut ui, root, host) = host_ui();
    // a row with a button that no part holds and a toggle that a part holds; a key
    let row = boxed(&mut ui, host, Rect::new(0.0, 0.0, 300.0, 30.0));
    let button = boxed(&mut ui, row, Rect::new(200.0, 5.0, 40.0, 20.0));
    let toggle = boxed(&mut ui, row, Rect::new(250.0, 5.0, 20.0, 20.0));
    boxed(&mut ui, host, Rect::new(50.0, 50.0, 10.0, 10.0));
    ui.update(400.0, 300.0);
    ui.put_regions(host, |_, b| {
        b.begin("row", 0, Rect::new(0.0, 0.0, 300.0, 30.0));
        b.begin("toggle", "", Rect::new(250.0, 5.0, 20.0, 20.0));
        b.node(toggle);
        b.end();
        b.end();
        b.begin("key", 7, Rect::new(50.0, 50.0, 10.0, 10.0));
        b.end();
    });
    let part = |p: &str| Some(Picked::Region(host, p.to_string()));
    // the row's own box is the row part
    assert_eq!(ui.pick_at(100.0, 15.0), part("row:0"));
    // a smaller node inside the row wins
    assert_eq!(ui.pick_at(210.0, 15.0), Some(Picked::Node(button)));
    // a node a part holds wins over that part
    assert_eq!(ui.pick_at(255.0, 15.0), Some(Picked::Node(toggle)));
    assert_eq!(ui.region_holding(toggle), Some((host, "row:0/toggle:0".to_string())));
    assert_eq!(ui.region_holding(button), None);
    // a part as large as the node is the node's part
    assert_eq!(ui.pick_at(55.0, 55.0), part("key:7"));
    // no part there: the node
    assert_eq!(ui.pick_at(150.0, 80.0), Some(Picked::Node(host)));
    // outside the host
    assert_eq!(ui.pick_at(350.0, 200.0), Some(Picked::Node(root)));
}

/// A random rectangle at least 4 x 4 that starts inside `w` x `h`.
fn random_rect(r: &mut rf_util::Rng, w: f32, h: f32) -> Rect {
    let (x, y) = (r.below(w as usize) as f32, r.below(h as usize) as f32);
    Rect::new(x, y, 4.0 + r.below((w - x) as usize + 1) as f32, 4.0 + r.below((h - y) as usize + 1) as f32)
}

#[test]
fn a_pick_always_gets_the_deepest_item_at_the_point() {
    fn contains(outer: Rect, inner: Rect) -> bool {
        let e = 0.01;
        inner.x >= outer.x - e && inner.y >= outer.y - e && inner.x + inner.width <= outer.x + outer.width + e && inner.y + inner.height <= outer.y + outer.height + e
    }
    fn strictly_inside(outer: Rect, inner: Rect) -> bool {
        contains(outer, inner) && inner.width * inner.height + 0.5 < outer.width * outer.height
    }
    let mut r = rf_util::Rng::new(0x5EED_0FD1_CE00_7777);
    for round in 0..40 {
        let (mut ui, _, host) = host_ui();
        // real nodes inside the host, each inside one made before it
        let mut nodes = vec![host];
        for _ in 0..1 + r.below(8) {
            let parent = *r.pick(&nodes);
            let n = boxed(&mut ui, parent, random_rect(&mut r, 150.0, 60.0));
            nodes.push(n);
        }
        ui.update(400.0, 300.0);
        let screen: Vec<Rect> = nodes.iter().map(|&n| ui.screen_rect(n).unwrap()).collect();
        // parts: some on a node's own rectangle (some of them holding it), some anywhere
        let mut plan = Vec::new();
        for _ in 0..1 + r.below(6) {
            let depth = r.below(3);
            let k = r.below(nodes.len());
            let (pr, hold) = if r.one_in(2) { (screen[k], (k > 0 && r.one_in(2)).then_some(nodes[k])) } else { (random_rect(&mut r, 300.0, 100.0), None) };
            plan.push((depth, pr, hold));
        }
        ui.put_regions(host, |_, b| {
            let mut open = 0;
            for &(depth, pr, hold) in &plan {
                while open > depth {
                    b.end();
                    open -= 1;
                }
                b.begin("p", "", pr);
                if let Some(n) = hold {
                    b.node(n);
                }
                open += 1;
            }
        });
        let parts = ui.cached_regions(host).unwrap();
        for _ in 0..200 {
            let (x, y) = (r.below(300) as f32 + 0.5, r.below(100) as f32 + 0.5);
            let at = ui.node_at(x, y).unwrap();
            let got = ui.pick_at(x, y).unwrap();
            let at_rect = ui.screen_rect(at).unwrap();
            // the part that holds the node at the point or a node around it
            let mut holder = None;
            let mut cur = Some(at);
            while let Some(n) = cur.filter(|&n| n != host && holder.is_none()) {
                holder = Region::holding(&parts, n);
                cur = ui.context().node(n).and_then(|n| n.parent);
            }
            // the deepest part that may compete: inside the holder, else any
            let deepest = match &holder {
                Some(o) => Region::at(&Region::find(&parts, o).unwrap().children, x, y).map(|sub| format!("{o}/{sub}")),
                None => Region::at(&parts, x, y),
            };
            match &got {
                Picked::Region(h, path) => {
                    let p = Region::find(&parts, path).unwrap();
                    assert_eq!(*h, host);
                    // the deepest part at the point (inside the part that holds the node)...
                    assert_eq!(deepest.as_deref(), Some(path.as_str()), "round {round} at ({x}, {y})");
                    // ...and no real node at the point is inside it
                    assert!(at == host || !strictly_inside(p.rect, at_rect), "round {round} at ({x}, {y}): {at:?} {at_rect:?} is inside {path} {:?}", p.rect);
                }
                Picked::Node(n) => {
                    assert_eq!(*n, at, "round {round} at ({x}, {y})");
                    // no part that may compete is inside the node
                    if let Some(path) = &deepest {
                        let p = Region::find(&parts, path).unwrap();
                        assert!(at != host, "round {round} at ({x}, {y}): a part on the host itself");
                        assert!(!contains(at_rect, p.rect), "round {round} at ({x}, {y}): {path} {:?} is inside {at:?} {at_rect:?}", p.rect);
                    }
                }
            }
        }
    }
}
