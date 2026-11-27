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

    fn set_part(&mut self, cx: &mut WidgetCx, part: &PartPath, name: &str, value: &Value) -> Result<(), String> {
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
    let parts = ui.parts(k).expect("a native widget has parts");
    let text = parts_text(&parts);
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
    let knob = Part::find(&parts, "knob:1").unwrap();
    assert_eq!(knob.prop("value").unwrap().value, Value::Float(1.0));
    assert_eq!(knob.prop("mode").unwrap().type_name(), "choice");
    assert_eq!(knob.vars, vec![("--knob-color".to_string(), "#ff8800".to_string())]);
    assert!(Part::find(&parts, "knob:1/thumb:0").is_some());
    assert!(Part::find(&parts, "knob:7").is_none());
}

#[test]
fn the_default_parts_are_the_screen_reader_nodes() {
    let (ui, _, c) = ui();
    let parts = ui.parts(c).unwrap();
    assert_eq!(
        parts_text(&parts),
        "\
grid#1 \"Cells\" [10 50 100x40]
  cell#10 \"A1\" [10 50 50x20]
  cell#11 \"A2\" [60 50 50x20]
  scrollbar#20 \"Scroll\" [10 80 100x10]
"
    );
    let cell = Part::find(&parts, "grid:1/cell:11").unwrap();
    assert_eq!(cell.prop("value").unwrap().value, Value::from("7"));
    assert_eq!(cell.access, 11);
}

#[test]
fn a_scroll_bar_from_accessibility_is_set_through_its_number() {
    let (mut ui, _, c) = ui();
    assert_eq!(ui.set_part_property(c, "grid:1/scrollbar:20", "position", Value::from("0.75")), Ok(PartSet::Done));
    let log: Vec<String> = ui.take_actions().iter().map(|a| a.payload.as_str().unwrap_or("").to_string()).collect();
    assert_eq!(log, vec!["20:0.75".to_string()]);
    // a value from accessibility that has no number cannot be set
    assert!(ui.set_part_property(c, "grid:1/cell:10", "value", Value::from("x")).is_err());
}

#[test]
fn a_change_goes_through_the_widget() {
    let (mut ui, k, _) = ui();
    // text from a tool is brought to the property's type
    assert_eq!(ui.set_part_property(k, "knob:2", "value", Value::from("4.5")), Ok(PartSet::Done));
    let actions = ui.take_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(&*actions[0].name, "knob.changed");
    assert_eq!(actions[0].payload, Value::from("2=4.5"));
    let parts = ui.parts(k).unwrap();
    assert_eq!(Part::find(&parts, "knob:2").unwrap().prop("value").unwrap().value, Value::Float(4.5));
    // what cannot be done says why
    assert!(ui.set_part_property(k, "knob:2", "value", Value::from("loud")).unwrap_err().contains("number"));
    assert!(ui.set_part_property(k, "knob:2", "mode", Value::from("hard")).unwrap_err().contains("cannot be changed"));
    assert!(ui.set_part_property(k, "knob:9", "value", Value::Float(1.0)).unwrap_err().contains("no part"));
    assert!(ui.set_part_property(k, "nonsense", "value", Value::Float(1.0)).is_err());
}

#[test]
fn a_pick_finds_the_deepest_part() {
    let (ui, k, c) = ui();
    assert_eq!(ui.part_at(k, 65.0, 25.0).as_deref(), Some("knob:1/thumb:0"));
    assert_eq!(ui.part_at(k, 52.0, 12.0).as_deref(), Some("knob:1"));
    assert_eq!(ui.part_at(k, 45.0, 12.0), None);
    assert_eq!(ui.part_at(c, 70.0, 55.0).as_deref(), Some("grid:1/cell:11"));
}

#[test]
fn parts_are_built_only_when_a_tool_asks() {
    let (mut ui, k, _) = ui();
    for i in 0..20 {
        ui.update(400.0 + i as f32, 300.0);
        let _ = ui.render(200, 150, 1.0);
    }
    assert_eq!(ui.native_stats(k).unwrap().inspects, 0, "no tool asked: inspect is never called");
    let _ = ui.parts(k);
    assert_eq!(ui.native_stats(k).unwrap().inspects, 1);
}

#[test]
fn part_selectors() {
    let (ui, k, _) = ui();
    let parts = ui.parts(k).unwrap();
    let find = |s: &str| PartSelector::parse(s).unwrap().select(&parts);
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
    assert_eq!(ui.select_parts("#k >> knob#1 thumb").unwrap(), vec![(k, "knob:1/thumb:0".to_string())]);
    assert_eq!(ui.select_parts("knob[value=2]").unwrap(), vec![(k, "knob:2".to_string())]);
    // bad selectors say what is wrong
    for bad in ["", "knob[", "knob[value", "> knob", "knob >", "knob:shiny", "knob % x"] {
        assert!(PartSelector::parse(bad).is_err(), "{bad:?} should not parse");
    }
    assert_eq!(PartSelector::parse("lane[layer=2]  key[time=1.5]:selected").unwrap().to_string(), "lane[layer=\"2\"] key[time=\"1.5\"]:selected");
}

#[test]
fn paths_name_parts() {
    let p = PartPath::parse("layer:2/lane:0/key:17").unwrap();
    assert_eq!(p.kind(), "key");
    assert_eq!(p.index("layer"), Some(2));
    assert_eq!(p.id("key"), Some("17"));
    assert_eq!(p.id("cell"), None);
    assert_eq!(p.to_string(), "layer:2/lane:0/key:17");
    assert!(PartPath::parse("layer").is_none());
}

#[test]
fn a_part_host_gives_parts_in_its_frame() {
    let (mut ui, k, _) = ui();
    let host = ui.context().node(k).and_then(|n| n.parent).unwrap();
    ui.set_part_host(host, true);
    assert!(!ui.parts_wanted(host), "nobody asked yet");
    // a tool asks: nothing yet, and the host is asked
    assert!(ui.parts(host).is_none());
    assert!(ui.parts_wanted(host) && ui.parts_pending(host));
    let version = ui.parts_version();
    // the host's frame: it gives the parts and takes the changes
    ui.put_parts(host, |_, b| {
        b.begin("lane", 3, Rect::new(0.0, 0.0, 50.0, 10.0));
        b.edit("mute", false);
        b.end();
    });
    assert!(!ui.parts_wanted(host));
    assert_eq!(ui.parts_version(), version + 1);
    let parts = ui.cached_parts(host).unwrap();
    assert_eq!(parts_text(&parts), "lane#3 [0 0 50x10]\n");
    // the same parts again change nothing for tools
    let _ = ui.parts(host);
    ui.put_parts(host, |_, b| {
        b.begin("lane", 3, Rect::new(0.0, 0.0, 50.0, 10.0));
        b.edit("mute", false);
        b.end();
    });
    assert_eq!(ui.parts_version(), version + 1);
    // a change waits for the host's next frame
    assert_eq!(ui.set_part_property(host, "lane:3", "mute", Value::from("true")), Ok(PartSet::Queued));
    let edits = ui.take_part_edits(host);
    assert_eq!(edits, vec![PartEdit { path: PartPath::parse("lane:3").unwrap(), name: "mute".into(), value: Value::Bool(true) }]);
    assert!(ui.take_part_edits(host).is_empty());
}

#[test]
fn a_part_is_marked_in_the_picture() {
    let (mut ui, k, _) = ui();
    let parts = ui.parts(k).unwrap();
    let r = Part::find(&parts, "knob:1").unwrap().rect;
    ui.highlight_part(k, r, "knob:1");
    assert_eq!(ui.highlight().and_then(|h| h.part), Some(r));
    ui.set_highlight(None);
    assert!(ui.highlight().is_none());
}
