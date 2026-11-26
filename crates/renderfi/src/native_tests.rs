//! Tests of native widgets: the life of an instance, caches, input,
//! accessibility and threads.

use super::*;
use crate::{Kind, Ui};
use rf_render::Cmd;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type Log = Arc<Mutex<Vec<String>>>;

/// A widget that writes down what happens to it.
struct Probe {
    log: Log,
    live: Arc<AtomicUsize>,
    value: f32,
    /// Use presses, the wheel and keys?
    greedy: bool,
}

impl Probe {
    fn say(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

impl NativeWidget for Probe {
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        self.say(format!("measure {}", available.width));
        let t = cx.text_layout("probe", &cx.text_style(), None);
        Some(Size::new(t.width().ceil().max(120.0), 40.0 + self.value))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        self.say(format!("paint {}x{}", s.width, s.height));
        p.rect(Rect::new(0.0, 0.0, s.width, s.height), 0xFF20_3040);
        p.rounded_rect(Rect::new(4.0, 4.0, 20.0, 10.0), 3.0, cx.color_var("--accent", 0xFFFF_0000));
        p.text("probe", &cx.text_style(), 4.0, 16.0);
    }

    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::PointerDown { x, y, .. } => {
                self.say(format!("down {x} {y}"));
                cx.emit("probe.pressed", format!("{x},{y}"));
            }
            Event::PointerMove { x, y, buttons, .. } => self.say(format!("move {x} {y} b{buttons}")),
            Event::PointerUp { x, y, .. } => self.say(format!("up {x} {y}")),
            Event::PointerEnter => self.say("enter".into()),
            Event::PointerLeave => self.say("leave".into()),
            Event::Wheel { dy, .. } => self.say(format!("wheel {dy}")),
            Event::Key { key, pressed: true, .. } => self.say(format!("key {key:?}")),
            Event::Key { .. } => {}
            Event::Text(t) => self.say(format!("text {t}")),
            Event::ImePreedit(t) => self.say(format!("preedit {t}")),
            Event::FocusIn => self.say("focus-in".into()),
            Event::FocusOut => self.say("focus-out".into()),
            Event::Frame { time } => {
                self.say(format!("frame {time}"));
                self.value += 1.0;
                if self.value < 3.0 {
                    cx.request_frame();
                }
            }
            Event::AccessAction { id, action } => self.say(format!("access {id} {action}")),
        }
        if self.greedy && !matches!(e, Event::Key { key: Key::Tab, .. }) { Handled::Yes } else { Handled::No }
    }

    fn cursor(&self, x: f32, _y: f32) -> Option<&str> {
        (x < 30.0).then_some("grab")
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        let names: Vec<String> = changed.iter().map(|a| cx.context().atom_name(*a).unwrap_or_default().to_string()).collect();
        self.value = cx.prop_f32("value");
        self.say(format!("props {}", names.join(",")));
    }

    fn access(&self, _cx: &WidgetCx, b: &mut AccessBuilder) {
        b.begin(1, "grid", "Cells", Rect::new(0.0, 0.0, 100.0, 40.0));
        for i in 0..2u64 {
            b.begin(10 + i, "cell", &format!("A{}", i + 1), Rect::new(i as f32 * 50.0, 0.0, 50.0, 20.0));
            b.value(&format!("{}", i * 7));
            b.action("select");
            b.end();
        }
        b.end();
    }
}

struct Setup {
    ui: Ui,
    log: Log,
    live: Arc<AtomicUsize>,
}

impl Setup {
    /// A UI with the `probe` type. `greedy`: the probes use the events they get.
    fn new(greedy: bool) -> Setup {
        let mut ui = Ui::with_threads(1);
        let log: Log = Default::default();
        let live = Arc::new(AtomicUsize::new(0));
        let (l, n) = (log.clone(), live.clone());
        let props = vec![PropDesc { flags: rf_core::flags::LAYOUT, ..prop("value", Kind::Float, 0.0) }, prop("label", Kind::String, "")];
        ui.register_native("probe", "box", props, &[("focusable", Value::Bool(true))], move |cx| {
            n.fetch_add(1, Ordering::SeqCst);
            l.lock().unwrap().push(format!("create value={}", cx.prop_f32("value")));
            Box::new(Probe { log: l.clone(), live: n.clone(), value: cx.prop_f32("value"), greedy })
        })
        .unwrap();
        Setup { ui, log, live }
    }

    fn load(&mut self, markup: &str) {
        let root = self.ui.load_markup(markup).unwrap();
        self.ui.set_root(root).unwrap();
        self.ui.update(400.0, 300.0);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    fn count(&self, what: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|l| l.starts_with(what)).count()
    }
}

const PAGE: &str = r#"
<box style="flex-direction: column; align-items: flex-start; padding: 10; gap: 10">
  <style> :root { --accent: #00ff00 } .hot:hover { background-color: #333333 } </style>
  <box id="other" class="hot" style="width: 50; height: 20"/>
  <probe id="p" value="2" style="padding: 5"/>
</box>"#;

fn down(x: f32, y: f32) -> Input {
    Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }
}

fn up(x: f32, y: f32) -> Input {
    Input::PointerUp { x, y, button: PointerButton::Primary }
}

#[test]
fn ui_is_still_send() {
    fn is_send<T: Send>() {}
    is_send::<Ui>();
}

#[test]
fn instance_is_created_measured_painted_and_dropped() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    assert!(s.ui.is_native(p));
    assert_eq!(s.live.load(Ordering::SeqCst), 1);
    assert_eq!(s.take()[0], "create value=2", "the factory reads markup attributes");
    // measured: 120 wide (the text is narrower), 40 + value high, plus padding
    let r = s.ui.layout(p).unwrap().rect;
    assert_eq!((r.x, r.y, r.width, r.height), (10.0, 40.0, 130.0, 52.0));

    // the display list holds the widget's commands inside a clip to its box
    let dl = s.ui.display_list().flatten();
    let at = dl.cmds.iter().position(|c| matches!(c, Cmd::PushClip { rect, .. } if *rect == Rect::new(10.0, 40.0, 130.0, 52.0))).expect("clip to the border box");
    assert_eq!(dl.cmds[at + 1], Cmd::Rect { rect: Rect::new(15.0, 45.0, 120.0, 42.0), radius: 0.0, fill: Fill::Solid(0xFF20_3040) }, "local (0,0) is the content box");
    assert_eq!(dl.cmds[at + 2], Cmd::Rect { rect: Rect::new(19.0, 49.0, 20.0, 10.0), radius: 3.0, fill: Fill::Solid(0xFF00_FF00) }, "the CSS variable is read");
    assert!(matches!(&dl.cmds[at + 3], Cmd::Glyphs { glyphs, .. } if glyphs.len() >= 5 && glyphs[0].x == 19.0), "{:?}", dl.cmds[at + 3]);
    assert_eq!(dl.cmds[at + 4], Cmd::PopClip);
    assert_eq!(s.ui.native_stats(p).unwrap().commands, 3);

    s.ui.destroy(p).unwrap();
    assert_eq!(s.live.load(Ordering::SeqCst), 0, "the instance is dropped with its node");
    assert!(!s.ui.is_native(p));
    // dropping the Ui drops the rest
    let mut s = Setup::new(false);
    s.load(PAGE);
    let live = s.live.clone();
    drop(s);
    assert_eq!(live.load(Ordering::SeqCst), 0);
}

#[test]
fn paint_and_measure_are_cached_until_something_changes() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.ui.render(400, 300, 1.0);
    let first = s.ui.native_stats(p).unwrap();
    assert_eq!(first.paints, 1);
    s.take();

    // a hover somewhere else restyles and rebuilds the display list: the
    // widget is not asked again
    s.ui.input(Input::PointerMove { x: 20.0, y: 20.0 });
    s.ui.render(400, 300, 1.0);
    // an unrelated relayout: the same question gets the cached answer
    let other = s.ui.find("other").unwrap();
    s.ui.set(other, "height", 21).unwrap();
    s.ui.render(400, 300, 1.0);
    assert_eq!(s.ui.native_stats(p).unwrap(), first, "log: {:?}", s.take());
    assert_eq!(s.ui.layout(p).unwrap().rect.y, 41.0, "it moved with the layout");

    // a repaint request paints once
    s.ui.with_native::<Probe, _>(p, |_, cx| cx.request_repaint()).unwrap();
    assert!(s.ui.needs_render(400.0, 300.0));
    s.ui.render(400, 300, 1.0);
    s.ui.render(400, 300, 1.0);
    assert_eq!(s.ui.native_stats(p).unwrap().paints, 2);
    assert_eq!(s.ui.native_stats(p).unwrap().measures, first.measures);

    // a new size paints again; a new pixel scale too
    s.ui.set(p, "width", 200).unwrap();
    s.ui.render(400, 300, 1.0);
    assert_eq!(s.ui.native_stats(p).unwrap().paints, 3);
    s.ui.render(400, 300, 2.0);
    assert_eq!(s.ui.native_stats(p).unwrap().paints, 4);
    // a theme change (CSS variable) too
    s.ui.set_stylesheet("theme", ":root { --accent: #0000ff }").unwrap();
    s.ui.render(400, 300, 2.0);
    assert_eq!(s.ui.native_stats(p).unwrap().paints, 5);
    // idle: nothing to do
    assert!(!s.ui.needs_render(400.0, 300.0));
}

#[test]
fn property_changes_reach_the_widget_from_any_thread() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.ui.render(400, 300, 1.0);
    s.take();
    s.ui.set(p, "value", 10.0).unwrap();
    s.ui.set(p, "label", "x").unwrap();
    assert!(s.take().is_empty(), "changes arrive at the frame boundary");
    s.ui.update(400.0, 300.0);
    let log = s.take();
    assert_eq!(log[0], "props label,value", "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("measure")), "a layout property measures again: {log:?}");
    assert_eq!(s.ui.layout(p).unwrap().rect.height, 60.0);
    s.ui.render(400, 300, 1.0);
    assert_eq!(s.count("paint"), 1, "and paints again");
    s.take();

    // another thread: a transaction, applied at the next update
    let remote = s.ui.remote();
    std::thread::spawn(move || {
        let mut tx = remote.transaction();
        tx.set(p, "value", 20.0);
        tx.commit();
    })
    .join()
    .unwrap();
    assert!(s.take().is_empty());
    s.ui.update(400.0, 300.0);
    assert_eq!(s.take()[0], "props value");
    // a data binding is a property change too
    s.ui.bind(p, "label", "doc.title").unwrap();
    s.ui.set_data("doc.title", "Graph");
    s.ui.update(400.0, 300.0);
    assert_eq!(s.take()[0], "props label");
    // setting the same value again is not a change
    s.ui.set(p, "value", 20.0).unwrap();
    s.ui.update(400.0, 300.0);
    assert!(s.take().is_empty());
}

#[test]
fn pointer_events_are_local_and_a_used_press_captures() {
    let mut s = Setup::new(true);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.take();
    // the content box starts at (15, 45)
    s.ui.input(Input::PointerMove { x: 25.0, y: 50.0 });
    assert_eq!(s.take(), ["enter", "move 10 5 b0"]);
    assert_eq!(s.ui.context().atom_name(s.ui.cursor()).unwrap().as_ref(), "grab", "the widget picks the cursor");
    s.ui.input(Input::PointerMove { x: 100.0, y: 50.0 });
    assert_eq!(s.ui.context().atom_name(s.ui.cursor()).unwrap().as_ref(), "default");
    s.take();

    let actions = s.ui.input(down(25.0, 50.0));
    assert_eq!(s.take(), ["focus-in", "down 10 5"]);
    let a = actions.iter().find(|a| a.event == "emit").expect("the emitted action");
    assert_eq!((&*a.name, a.node, &a.payload), ("probe.pressed", p, &Value::from("10,5")));
    assert_eq!(s.ui.focused(), Some(p));

    // captured: moves outside the box (over another node) still arrive
    s.ui.input(Input::PointerMove { x: 300.0, y: 15.0 });
    s.ui.input(Input::PointerMove { x: 20.0, y: 15.0 });
    assert_eq!(s.take(), ["move 285 -30 b1", "move 5 -30 b1"]);
    assert_ne!(s.ui.hovered(), s.ui.find("other"), "other nodes do not hover during the capture");
    s.ui.input(up(20.0, 15.0));
    assert_eq!(s.take(), ["up 5 -30", "leave"], "released, and the pointer is over another node now");
    assert_eq!(s.ui.hovered(), s.ui.find("other"));
    // no capture any more
    s.ui.input(Input::PointerMove { x: 300.0, y: 200.0 });
    assert!(s.take().is_empty());
}

#[test]
fn an_unused_press_does_not_capture() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    s.ui.input(Input::PointerMove { x: 25.0, y: 50.0 });
    s.ui.input(down(25.0, 50.0));
    s.take();
    s.ui.input(Input::PointerMove { x: 300.0, y: 200.0 });
    assert_eq!(s.take(), ["leave"]);
}

const SCROLLER: &str = r#"
<box style="flex-direction: column; overflow: scroll; height: 100; width: 300">
  <probe id="a" style="height: 80; flex-shrink: 0"/>
  <probe id="b" style="height: 80; flex-shrink: 0"/>
  <box style="height: 300; flex-shrink: 0"/>
</box>"#;

#[test]
fn keys_text_and_wheel_go_to_the_widget_first() {
    let mut s = Setup::new(true);
    s.load(SCROLLER);
    let (a, b) = (s.ui.find("a").unwrap(), s.ui.find("b").unwrap());
    let root = s.ui.context().root().unwrap();
    s.take();
    // Tab reaches native widgets (focusable by the type's default); the
    // widget did not use Tab, so the focus moves on
    let tab = || Input::Key { key: Key::Tab, pressed: true, mods: Modifiers::default() };
    s.ui.input(tab());
    assert_eq!(s.ui.focused(), Some(a));
    s.ui.input(tab());
    assert_eq!(s.ui.focused(), Some(b));
    assert_eq!(s.take(), ["focus-in", "key Tab", "focus-out", "focus-in"]);
    s.ui.input(Input::Key { key: Key::Char('x'), pressed: true, mods: Modifiers::default() });
    s.ui.input(Input::Text("x".into()));
    s.ui.input(Input::ImePreedit("ka".into()));
    assert_eq!(s.take(), ["key Char('x')", "text x", "preedit ka"]);
    assert!(s.ui.native_focused());
    s.ui.focus(None);
    assert_eq!(s.take(), ["focus-out"]);

    // the wheel: the widget uses it, so the container does not scroll
    s.ui.input(Input::PointerMove { x: 20.0, y: 20.0 });
    s.take();
    s.ui.input(Input::Wheel { dx: 0.0, dy: 30.0 });
    assert_eq!(s.take(), ["wheel 30"]);
    assert_eq!(s.ui.scroll_offset(root), (0.0, 0.0));
}

#[test]
fn a_scrolled_widget_is_moved_not_painted_again() {
    let mut s = Setup::new(false);
    s.load(SCROLLER);
    let a = s.ui.find("a").unwrap();
    let root = s.ui.context().root().unwrap();
    s.ui.render(300, 100, 1.0);
    // the frame's list holds the widget's drawing as one command, not a copy
    let nested = |ui: &mut Ui| -> Vec<(Arc<DisplayList>, (f32, f32))> {
        ui.display_list().cmds.iter().filter_map(|c| if let Cmd::List { list, offset } = c { Some((list.clone(), *offset)) } else { None }).collect()
    };
    let before = nested(&mut s.ui);
    assert_eq!((before.len(), before[0].1), (2, (0.0, 0.0)), "two widgets, painted where they are");
    assert!(!s.ui.display_list().cmds.iter().any(|c| matches!(c, Cmd::Rect { fill: Fill::Solid(0xFF20_3040), .. })));
    s.ui.input(Input::PointerMove { x: 20.0, y: 20.0 });
    // the widget does not use the wheel: the container scrolls
    s.ui.input(Input::Wheel { dx: 0.0, dy: 30.0 });
    assert_eq!(s.ui.scroll_offset(root), (0.0, 30.0));
    let after = nested(&mut s.ui);
    assert!(Arc::ptr_eq(&before[0].0, &after[0].0), "the same commands");
    assert_eq!(after[0].1, (0.0, -30.0), "at another offset");
    let dl = s.ui.display_list().flatten();
    assert!(dl.cmds.contains(&Cmd::Rect { rect: Rect::new(0.0, -30.0, 300.0, 80.0), radius: 0.0, fill: Fill::Solid(0xFF20_3040) }), "{:?}", dl.cmds);
    assert_eq!(s.ui.native_stats(a).unwrap().paints, 1);
    // events are local to the scrolled place
    s.take();
    s.ui.input(Input::PointerMove { x: 20.0, y: 21.0 });
    assert_eq!(s.take(), ["move 20 51 b0"]);
}

#[test]
fn frame_requests_animate_and_stop() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.ui.set_time(1.0);
    s.ui.render(400, 300, 1.0);
    assert!(!s.ui.is_animating());
    s.ui.with_native::<Probe, _>(p, |w, cx| {
        w.value = 0.0;
        cx.request_frame();
    });
    assert!(s.ui.is_animating());
    s.take();
    let mut frames = 0;
    while s.ui.is_animating() && frames < 10 {
        frames += 1;
        s.ui.set_time(frames as f64);
        // several updates before a frame is shown give one event
        s.ui.update(400.0, 300.0);
        s.ui.update(400.0, 300.0);
        s.ui.render(400, 300, 1.0);
    }
    let log = s.take();
    let got: Vec<&String> = log.iter().filter(|l| l.starts_with("frame")).collect();
    assert_eq!(got, ["frame 1", "frame 2", "frame 3"], "{log:?}");
    assert_eq!(log.iter().filter(|l| l.starts_with("paint")).count(), 3, "a frame event paints again");
}

#[test]
fn accessibility_shows_the_parts_inside() {
    let mut s = Setup::new(false);
    s.load(
        r#"
<box style="padding: 10; flex-direction: column; align-items: flex-start">
  <probe id="p" label="Sheet" role="group" style="width: 100; height: 40"/>
  <probe id="q" style="width: 100; height: 40"/>
</box>"#,
    );
    let dump = s.ui.dump_accessibility();
    let want = "\
group [0 0 400x300]
  group \"Sheet\" [10 10 100x40]
    grid \"Cells\" [10 10 100x40]
      cell \"A1\" value=\"0\" [10 10 50x20] (select)
      cell \"A2\" value=\"7\" [60 10 50x20] (select)
  group [10 50 100x40]
    grid \"Cells\" [10 50 100x40]
      cell \"A1\" value=\"0\" [10 50 50x20] (select)
      cell \"A2\" value=\"7\" [60 50 50x20] (select)
";
    assert_eq!(dump, want);
    let tree = s.ui.accessibility_tree().unwrap();
    let cell = &tree.children[0].children[0].children[1];
    let p = s.ui.find("p").unwrap();
    assert_eq!((cell.node, cell.virtual_id), (p, 11));
    s.take();
    assert!(s.ui.access_action(cell.node, cell.virtual_id, cell.actions[0]));
    assert_eq!(s.take(), ["access 11 select"]);
}

#[test]
fn children_of_a_native_widget_are_normal_nodes() {
    let mut s = Setup::new(true);
    s.load(
        r#"
<box style="padding: 10; align-items: flex-start">
  <probe id="p" style="padding: 8; flex-direction: column">
    <text id="t" on-click="hello">Child</text>
  </probe>
</box>"#,
    );
    let (p, t) = (s.ui.find("p").unwrap(), s.ui.find("t").unwrap());
    let (rp, rt) = (s.ui.layout(p).unwrap().rect, s.ui.layout(t).unwrap().rect);
    // sized by its child (measure is for widgets without children)
    assert_eq!(s.count("measure"), 0);
    assert_eq!((rt.x, rt.y), (18.0, 18.0));
    assert_eq!(rp.width, rt.width + 16.0);
    // the child is painted after (over) the widget's drawing
    let dl = s.ui.display_list().flatten();
    let glyph_runs: Vec<usize> = dl.cmds.iter().enumerate().filter(|(_, c)| matches!(c, Cmd::Glyphs { .. })).map(|(i, _)| i).collect();
    let pop = dl.cmds.iter().position(|c| *c == Cmd::PopClip).unwrap();
    assert!(glyph_runs[0] < pop && glyph_runs[1] > pop);
    // the child gets its own input
    s.take();
    s.ui.input(Input::PointerMove { x: 20.0, y: 20.0 });
    s.ui.input(down(20.0, 20.0));
    let actions = s.ui.input(up(20.0, 20.0));
    assert!(actions.iter().any(|a| &*a.name == "hello" && a.event == "click"));
    assert!(s.take().is_empty(), "the widget saw nothing");
}

/// Draws through transforms.
struct Zoomed;

impl NativeWidget for Zoomed {
    fn paint(&mut self, _cx: &mut WidgetCx, p: &mut Painter) {
        p.push_translate(10.0, 20.0);
        p.push_scale(2.0);
        p.rect(Rect::new(1.0, 2.0, 3.0, 4.0), 0xFFFF_FFFF);
        p.border(Rect::new(0.0, 0.0, 5.0, 5.0), 1.0, 0.5, 0xFFFF_FFFF);
        p.push_clip(Rect::new(0.0, 0.0, 6.0, 6.0), 0.0); // not popped: the painter closes it
        p.pop_transform();
        p.pop_transform();
        // rotated by 90 degrees: through the display list's transform
        p.push_transform([0.0, 1.0, -1.0, 0.0, 50.0, 0.0]);
        p.rect(Rect::new(0.0, 0.0, 10.0, 5.0), 0xFF00_00FF);
        p.pop_transform();
        p.line(0.0, 0.0, 5.0, 5.0, 0xFFFF_0000, 1.0);
    }
}

#[test]
fn painter_transforms_map_rects_and_use_list_transforms_when_turned() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("zoomed", "box", Vec::new(), &[], |_| Box::new(Zoomed)).unwrap();
    let root = ui.load_markup(r#"<box style="padding: 100"><zoomed style="width: 100; height: 100"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    let dl = ui.display_list().flatten();
    let at = dl.cmds.iter().position(|c| matches!(c, Cmd::PushClip { .. })).unwrap();
    assert_eq!(dl.cmds[at + 1], Cmd::Rect { rect: Rect::new(112.0, 124.0, 6.0, 8.0), radius: 0.0, fill: Fill::Solid(0xFFFF_FFFF) });
    assert_eq!(dl.cmds[at + 2], Cmd::Border { rect: Rect::new(110.0, 120.0, 10.0, 10.0), radius: 2.0, width: 1.0, color: 0xFFFF_FFFF });
    assert_eq!(dl.cmds[at + 3], Cmd::PushClip { rect: Rect::new(110.0, 120.0, 12.0, 12.0), radius: 0.0 });
    assert_eq!(dl.cmds[at + 4], Cmd::PushTransform { transform: [0.0, 1.0, -1.0, 0.0, 150.0, 100.0], animating: false });
    assert_eq!(dl.cmds[at + 5], Cmd::Rect { rect: Rect::new(0.0, 0.0, 10.0, 5.0), radius: 0.0, fill: Fill::Solid(0xFF00_00FF) });
    assert_eq!(dl.cmds[at + 6], Cmd::PopTransform);
    assert!(matches!(&dl.cmds[at + 7], Cmd::Path { stroke: Some(_), .. }));
    assert_eq!(&dl.cmds[at + 8..at + 10], [Cmd::PopClip, Cmd::PopClip]);
}

#[test]
fn events_are_local_under_css_transforms() {
    let mut s = Setup::new(false);
    s.load(
        r#"
<box style="padding: 10; align-items: flex-start">
  <box style="transform: scale(2); transform-origin: 0 0">
    <probe id="p" style="width: 100; height: 40; transform: translate(30px, 5px)"/>
  </box>
</box>"#,
    );
    // the probe's box starts at (10, 10); moved by (30, 5), then all of it
    // doubled about (10, 10): its corner is at (70, 20) on screen
    let p = s.ui.find("p").unwrap();
    assert_eq!(s.ui.hit_test(71.0, 21.0), Some(p));
    s.take();
    s.ui.input(Input::PointerMove { x: 90.0, y: 40.0 });
    assert_eq!(s.take(), ["enter", "move 10 10 b0"]);
    // a render target of the node: its box at the origin, its own transform kept
    let list = s.ui.node_display_list(p).unwrap().flatten();
    assert!(list.cmds.contains(&Cmd::Rect { rect: Rect::new(30.0, 5.0, 100.0, 40.0), radius: 0.0, fill: Fill::Solid(0xFF20_3040) }), "{:?}", list.cmds);
}
