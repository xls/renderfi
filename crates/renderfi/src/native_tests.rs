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
        p.rounded_rect(Rect::new(4.0, 4.0, 20.0, 10.0), 3.0, cx.color_var("--rf-accent", 0xFFFF_0000));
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
            Event::AccessSetValue { id, value } => self.say(format!("set value {id} {value}")),
            Event::DropOver { .. } | Event::DropLeave | Event::Drop { .. } => {}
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
  <style> :root { --rf-accent: #00ff00 } .hot:hover { background-color: #333333 } </style>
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
    s.ui.set_stylesheet("theme", ":root { --rf-accent: #0000ff }").unwrap();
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
    let other = s.ui.find("other").unwrap();
    assert!(s.ui.input.states.get(&other).is_none_or(|b| b & rf_markup::state::HOVER == 0), "no :hover on the other node");
    assert!(s.ui.input.states.get(&p).is_some_and(|b| b & rf_markup::state::HOVER != 0), "the widget keeps :hover");
    assert_eq!(s.ui.context().atom_name(s.ui.cursor()).unwrap().as_ref(), "grab", "the widget still picks the cursor");
    s.ui.input(up(20.0, 15.0));
    assert!(s.ui.input.states.get(&other).is_some_and(|b| b & rf_markup::state::HOVER != 0), ":hover in the frame of the release");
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
    // the probe does not say it takes text: app loops keep its keys as shortcuts
    assert!(!s.ui.takes_text());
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

/// Paints nothing (a terminal before its first output does that).
struct Blank;

impl NativeWidget for Blank {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
}

#[test]
fn a_widget_that_paints_nothing_has_no_commands() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("blank", "box", Vec::new(), &[], |_| Box::new(Blank)).unwrap();
    let root = ui.load_markup(r#"<box><blank id="b" style="width: 40; height: 20"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let _ = ui.display_list(); // the paint runs here
    // the empty clip is taken out of the list again: no count below zero
    let b = ui.find("b").unwrap();
    let stats = ui.native_stats(b).unwrap();
    assert_eq!((stats.paints, stats.commands), (1, 0));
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

// ---- widgets that place their children ---------------------------------------

/// A masonry grid: `columns` columns, each child goes under the shortest one.
struct Masonry {
    gap: f32,
    calls: Arc<AtomicUsize>,
}

impl Masonry {
    /// Place the children in a box `width` wide; returns the height used.
    fn flow(&self, cx: &WidgetCx, width: f32, mut place: impl FnMut(usize, Rect)) -> f32 {
        let columns = (cx.prop_f32("columns") as usize).max(1);
        let w = (width - self.gap * (columns - 1) as f32) / columns as f32;
        let mut heights = vec![0.0f32; columns];
        for (i, &child) in cx.children().iter().enumerate() {
            let size = cx.measure_child(child, Size::new(w, f32::INFINITY));
            if size.height == 0.0 {
                continue; // hidden
            }
            let c = (0..columns).min_by(|a, b| heights[*a].total_cmp(&heights[*b])).unwrap();
            place(i, Rect::new(c as f32 * (w + self.gap), heights[c], w, size.height));
            heights[c] += size.height + self.gap;
        }
        heights.iter().fold(0.0f32, |a, h| a.max(h - self.gap))
    }
}

impl NativeWidget for Masonry {
    fn places_children(&self) -> bool {
        true
    }

    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let width = if available.width.is_finite() { available.width } else { 300.0 };
        Some(Size::new(width, self.flow(cx, width, |_, _| {})))
    }

    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(children.len(), cx.children().len());
        self.flow(cx, size.width, |i, r| children.place(i, r));
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        let s = cx.size();
        p.rect(Rect::new(0.0, 0.0, s.width, s.height), 0xFF10_1010);
    }
}

fn masonry_ui() -> (Ui, Arc<AtomicUsize>) {
    let mut ui = Ui::with_threads(1);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let props = vec![PropDesc { flags: rf_core::flags::LAYOUT, ..prop("columns", Kind::Int, 2i64) }];
    ui.register_native("masonry", "box", props, &[], move |_| Box::new(Masonry { gap: 10.0, calls: c.clone() })).unwrap();
    (ui, calls)
}

const MASONRY: &str = r#"
<box style="flex-direction: column; align-items: flex-start; padding: 20">
  <masonry id="m" style="width: 210; padding: 5">
    <box id="a" style="height: 40; background-color: #ff0000"/>
    <box id="b" style="height: 100; padding: 4; flex-direction: column">
      <text id="inner" on-click="hit">Inside b</text>
      <box id="grow" style="flex-grow: 1"/>
    </box>
    <box id="c" style="height: 30"/>
    <box id="gone" style="display: none; height: 500"/>
    <text id="d">Some words that wrap in a narrow column</text>
  </masonry>
  <box id="after" style="height: 10; width: 10"/>
</box>"#;

#[test]
fn a_widget_places_its_children() {
    let (mut ui, calls) = masonry_ui();
    let root = ui.load_markup(MASONRY).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    let rect = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    // the content box starts at (25, 25) and is 200 wide: two columns of 95
    assert_eq!(rect(&ui, "a"), Rect::new(25.0, 25.0, 95.0, 40.0));
    assert_eq!(rect(&ui, "b"), Rect::new(130.0, 25.0, 95.0, 100.0));
    // c goes under a, the shorter column
    assert_eq!(rect(&ui, "c"), Rect::new(25.0, 75.0, 95.0, 30.0));
    assert_eq!(rect(&ui, "gone").width, 0.0);
    // the text child wraps in its column and comes under c
    let d = rect(&ui, "d");
    assert_eq!((d.x, d.y, d.width), (25.0, 115.0, 95.0));
    assert!(d.height > 30.0, "wrapped: {d:?}");
    // what is inside a child is laid out in the size it got
    let (inner, grow) = (rect(&ui, "inner"), rect(&ui, "grow"));
    assert_eq!((inner.x, inner.y), (134.0, 29.0));
    assert_eq!(grow.y + grow.height, 121.0);
    // the widget's own height comes from its children (measure asks them)
    let m = rect(&ui, "m");
    assert_eq!(m.height, 90.0 + d.height + 10.0);
    assert_eq!(rect(&ui, "after").y, m.y + m.height);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(ui.native_stats(ui.find("m").unwrap()).unwrap().layouts, 1);

    // children take input, focus order and accessibility as normal nodes
    let inner_id = ui.find("inner").unwrap();
    assert_eq!(ui.hit_test(140.0, 35.0), Some(inner_id));
    ui.input(Input::PointerMove { x: 140.0, y: 35.0 });
    ui.input(down(140.0, 35.0));
    assert!(ui.input(up(140.0, 35.0)).iter().any(|a| &*a.name == "hit"));
    let tree = ui.accessibility_tree().unwrap();
    fn find<'a>(n: &'a AccessNode, name: &str) -> Option<&'a AccessNode> {
        if n.name == name { Some(n) } else { n.children.iter().find_map(|c| find(c, name)) }
    }
    let b = find(&tree, "Inside b").expect("the child is in the accessibility tree");
    assert_eq!((b.bounds.x, b.bounds.y), (134.0, 29.0));
    // children are painted over the widget, in their places
    let dl = ui.display_list();
    assert!(dl.cmds.contains(&Cmd::Rect { rect: Rect::new(25.0, 25.0, 95.0, 40.0), radius: 0.0, fill: Fill::Solid(0xFFFF_0000) }));

    // nothing changed: no new layout call
    ui.update(400.0, 600.0);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // a layout property: three columns
    let m_id = ui.find("m").unwrap();
    ui.set(m_id, "columns", 3i64).unwrap();
    ui.update(400.0, 600.0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(rect(&ui, "c"), Rect::new(165.0, 25.0, 60.0, 30.0));
    // a child changed size: the widget is measured and laid out again
    let a = ui.find("a").unwrap();
    ui.set(a, "height", 300.0).unwrap();
    ui.update(400.0, 600.0);
    assert_eq!(rect(&ui, "a").height, 300.0);
    assert_eq!(rect(&ui, "m").height, 310.0);
    assert!(ui.take_warnings().is_empty());
}

/// A dock: the first child is a bar on top (as high as it wants), the
/// second fills the rest; more children are not shown.
struct Dock;

impl NativeWidget for Dock {
    fn places_children(&self) -> bool {
        true
    }
    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut Children) {
        let bar = children.measure(0, Size::new(size.width, f32::INFINITY)).height;
        children.place(0, Rect::new(0.0, 0.0, size.width, bar));
        children.place(1, Rect::new(0.0, bar, size.width, size.height - bar));
    }
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
}

#[test]
fn placed_children_scroll_nest_and_hide() {
    let (mut ui, _) = masonry_ui();
    ui.register_native("dock", "box", Vec::new(), &[], |_| Box::new(Dock)).unwrap();
    let root = ui
        .load_markup(
            r#"
<dock id="dock" style="width: 300; height: 200">
  <box id="bar" style="height: 24; width: 50%"/>
  <box id="body" style="overflow: scroll; flex-direction: column">
    <masonry id="m" columns="1" style="flex-shrink: 0">
      <box id="x" style="height: 150"/>
      <box id="y" style="height: 150"/>
    </masonry>
  </box>
  <box id="extra" style="width: 10; height: 10"><text id="deep">x</text></box>
</dock>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let rect = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    // the size the widget gives wins over the child's CSS width
    assert_eq!(rect(&ui, "bar"), Rect::new(0.0, 0.0, 300.0, 24.0));
    assert_eq!(rect(&ui, "body"), Rect::new(0.0, 24.0, 300.0, 176.0));
    // a placing widget inside a placed child: sized by its own children
    assert_eq!(rect(&ui, "m"), Rect::new(0.0, 24.0, 300.0, 310.0));
    assert_eq!(rect(&ui, "y"), Rect::new(0.0, 184.0, 300.0, 150.0));
    // not placed: hidden with all that is inside
    assert_eq!(rect(&ui, "extra"), Rect::default());
    assert_eq!(rect(&ui, "deep"), Rect::default());
    assert_eq!(ui.hit_test(5.0, 5.0), ui.find("bar"));
    // the body scrolls over the masonry
    let body = ui.find("body").unwrap();
    assert_eq!(ui.frame.max_scroll(body), (0.0, 134.0));
    ui.set_scroll_offset(body, 0.0, 100.0);
    assert_eq!(ui.hit_test(10.0, 100.0), ui.find("y"));
}

// ---- the input method's caret area ------------------------------------------

/// A text editor of a kind: tells the input method where its caret is.
struct Caret;

impl NativeWidget for Caret {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::FocusIn => cx.set_ime_area(Rect::new(10.0, 4.0, 2.0, 16.0)),
            Event::Text(t) if t == "clear" => cx.clear_ime_area(),
            _ => {}
        }
        Handled::No
    }
}

#[test]
fn ime_area_of_a_native_widget_is_in_window_coordinates() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("caret", "box", Vec::new(), &[("focusable", Value::Bool(true))], |_| Box::new(Caret)).unwrap();
    let root = ui
        .load_markup(
            r#"
<box style="padding: 10; align-items: flex-start">
  <box id="scroller" style="overflow: scroll; width: 200; height: 100; flex-direction: column">
    <box style="height: 50; flex-shrink: 0"/>
    <caret id="plain" style="width: 100; height: 30; padding: 3; flex-shrink: 0"/>
    <box style="transform: scale(2); transform-origin: 0 0; flex-shrink: 0">
      <caret id="turned" style="width: 100; height: 30; transform: translate(5px, 0)"/>
    </box>
    <box style="height: 300; flex-shrink: 0"/>
  </box>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.ime_area(), None);
    let (plain, turned, scroller) = (ui.find("plain").unwrap(), ui.find("turned").unwrap(), ui.find("scroller").unwrap());
    ui.focus(Some(plain));
    // content box at (13, 63); the caret 10, 4 inside it
    assert_eq!(ui.ime_area(), Some(Rect::new(23.0, 67.0, 2.0, 16.0)));
    ui.set_scroll_offset(scroller, 0.0, 20.0);
    assert_eq!(ui.ime_area(), Some(Rect::new(23.0, 47.0, 2.0, 16.0)));
    // the same point a pointer event maps back from
    assert_eq!(ui.native_local(plain, 23.0, 47.0), (10.0, 4.0));
    // moved by 5, then doubled about the corner of the box above (10, 90 - 20)
    ui.focus(Some(turned));
    assert_eq!(ui.ime_area(), Some(Rect::new(10.0 + 2.0 * 15.0, 70.0 + 2.0 * 4.0, 4.0, 32.0)));
    assert_eq!(ui.native_local(turned, 40.0, 78.0), (10.0, 4.0));
    // cleared by the widget; gone with the focus
    ui.input(Input::Text("clear".into()));
    assert_eq!(ui.ime_area(), None);
    ui.focus(Some(plain));
    assert!(ui.ime_area().is_some());
    ui.focus(None);
    assert_eq!(ui.ime_area(), None);
}

// ---- text layouts -------------------------------------------------------------

#[test]
fn text_layouts_give_lines_carets_and_selection_rects() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.ui
        .with_native::<Probe, _>(p, |_, cx| {
            let style = cx.text_style();
            let one = cx.text_layout("hello world", &style, None);
            assert_eq!((one.line_count(), one.text_len()), (1, 11));
            let line = one.line(0).unwrap();
            assert_eq!((line.start, line.end, line.top), (0, 11, 0.0));
            assert!(line.baseline > 0.0 && line.baseline < line.height && (line.width - one.width()).abs() < 0.01);
            assert!(one.line(1).is_none());
            // a selection inside the line: from one caret to the other
            let rects = one.selection_rects(2, 5);
            assert_eq!(rects.len(), 1);
            assert_eq!((rects[0].x, rects[0].x + rects[0].width), (one.caret(2).0, one.caret(5).0));
            assert_eq!((rects[0].y, rects[0].height), (0.0, line.height));
            assert!(one.selection_rects(4, 4).is_empty());
            assert_eq!(one.hit_test(one.caret(5).0 + 0.5, 3.0), 5);

            // wrapped and broken lines: one rectangle per line
            let two = cx.text_layout("hello world\nnext", &style, Some(one.caret(7).0));
            assert_eq!(two.line_count(), 3);
            let rects = two.selection_rects(1, 14);
            assert_eq!(rects.len(), 3);
            assert_eq!(rects[1].y, two.line(1).unwrap().top);
            assert_eq!(rects[2].x, 0.0);
            assert_eq!(two.selection_rects(0, 1000), two.selection_rects(0, two.text_len()));
        })
        .unwrap();
}

// ---- types from other threads -------------------------------------------------

#[test]
fn a_remote_sees_types_registered_at_runtime() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let remote = s.ui.remote();
    assert!(remote.find_type("probe").is_some());
    assert!(remote.find_type("later").is_none());
    let old = remote.registry();
    // a type registered after the remote was made
    s.ui.context_mut().add_type("later", "probe", "", &[], Vec::new()).unwrap();
    assert!(old.find(remote.intern("later")).is_none(), "a snapshot does not change");
    let root = s.ui.context().root().unwrap();
    let made = std::thread::spawn(move || {
        let ty = remote.find_type("later").expect("visible on a worker");
        assert!(remote.registry().get(ty).is_some());
        let mut tx = remote.transaction();
        let node = tx.create("later");
        tx.set(node, "value", 5.0);
        tx.append_child(root, node);
        tx.commit();
        node
    })
    .join()
    .unwrap();
    s.take();
    s.ui.update(400.0, 300.0);
    // derived from a native type: it got its own instance
    assert!(s.ui.is_native(made));
    assert!(s.take().contains(&"create value=5".to_string()));
}

/// A sheet with a sticky top band 20 high: its children are rows that
/// scroll under the band, cut at its edge, and the first child is told
/// to screen readers inside a "cell" of the widget's own.
struct Sheet {
    scroll: f32,
}

impl NativeWidget for Sheet {
    fn places_children(&self) -> bool {
        true
    }
    fn layout(&mut self, _cx: &mut WidgetCx, size: Size, children: &mut Children) {
        let body = Rect::new(0.0, 20.0, size.width, size.height - 20.0);
        for i in 0..children.len() {
            children.place_clipped(i, Rect::new(0.0, 20.0 + i as f32 * 30.0 - self.scroll, size.width, 30.0), body);
        }
    }
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}
    fn event(&mut self, cx: &mut WidgetCx, e: &Event) -> Handled {
        match e {
            Event::Wheel { dy, .. } => {
                self.scroll += dy;
                cx.request_layout();
                Handled::Yes
            }
            Event::PointerDown { .. } => {
                cx.emit("sheet.pressed", "");
                Handled::Yes
            }
            _ => Handled::No,
        }
    }
    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        b.begin(1, "table", "sheet", Rect::new(0.0, 0.0, cx.size().width, cx.size().height));
        b.begin(2, "cell", "first", Rect::new(0.0, 20.0, 100.0, 30.0));
        b.embed(cx.children()[0]);
        b.end();
        b.end();
    }
}

#[test]
fn placed_children_are_clipped_take_the_wheel_through_and_sit_in_parts() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("sheet", "box", Vec::new(), &[], |_| Box::new(Sheet { scroll: 0.0 })).unwrap();
    let root = ui
        .load_markup(
            r#"<box style="padding: 10">
  <sheet id="s" style="width: 100; height: 100">
    <box id="a" style="background-color: #ff0000"><text id="t">alpha</text><box id="inner" style="width: 10; height: 4"/></box>
    <box id="b" style="background-color: #00ff00" role="button" label="beta"/>
  </sheet>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let (s, a, b) = (ui.find("s").unwrap(), ui.find("a").unwrap(), ui.find("b").unwrap());
    // a row is clipped to the body: the clip goes around its paint
    let dl = ui.display_list().clone();
    let clip = Cmd::PushClip { rect: Rect::new(10.0, 30.0, 100.0, 80.0), radius: 0.0 };
    let at = dl.cmds.iter().position(|c| *c == clip).expect("a clip around the first row");
    assert!(matches!(dl.cmds[at + 1], Cmd::Rect { fill: Fill::Solid(0xFFFF_0000), .. }));
    assert!(ui.hit_test(50.0, 40.0).is_some_and(|h| h == a || ui.context().tree().is_ancestor(a, h)));

    // the wheel over a child goes to the widget; the rows move under the band
    ui.input(Input::PointerMove { x: 50.0, y: 75.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 25.0 });
    ui.update(200.0, 200.0);
    assert_eq!(ui.layout(a).unwrap().rect.y, 5.0);
    // the part of `a` under the band is cut away: the press there is the widget's
    assert_eq!(ui.hit_test(50.0, 20.0), Some(s));
    assert!(ui.hit_test(50.0, 32.0).is_some_and(|h| h == a || ui.context().tree().is_ancestor(a, h)));
    assert!(ui.input(down(50.0, 20.0)).iter().any(|x| &*x.name == "sheet.pressed"));

    // a child that only moves keeps its layout; a change inside it is laid out
    let inner = ui.find("inner").unwrap();
    ui.set(inner, "width", 30.0).unwrap();
    ui.input(Input::Wheel { dx: 0.0, dy: 1.0 });
    ui.update(200.0, 200.0);
    assert_eq!(ui.layout(inner).unwrap().rect.width, 30.0);
    assert_eq!(ui.layout(a).unwrap().rect.y, 4.0);

    // screen readers find `a` inside the cell, and `b` after the parts
    let tree = ui.accessibility_tree().unwrap();
    fn find<'a>(n: &'a AccessNode, f: &dyn Fn(&AccessNode) -> bool) -> Option<&'a AccessNode> {
        if f(n) { Some(n) } else { n.children.iter().find_map(|c| find(c, f)) }
    }
    let cell = find(&tree, &|n| n.role == "cell").expect("the cell");
    assert!(find(cell, &|n| n.name == "alpha").is_some(), "{}", ui.dump_accessibility());
    let sheet = find(&tree, &|n| n.node == s && n.virtual_id == 0).unwrap();
    assert_eq!(sheet.children.iter().filter(|n| find(n, &|n| n.name == "alpha").is_some()).count(), 1, "{}", ui.dump_accessibility());
    assert!(sheet.children.iter().any(|n| n.node == b && n.role == "button"));
}

#[test]
fn a_fixed_node_in_a_placed_child_is_against_the_window() {
    let (mut ui, _) = masonry_ui();
    let root = ui.load_markup(MASONRY).unwrap();
    ui.set_root(root).unwrap();
    let pin = ui.add(Some(ui.find("b").unwrap()), "box", "position: fixed; right: 0; bottom: 0; width: 10; height: 10").unwrap();
    ui.update(400.0, 600.0);
    // (CSS: the window, not the box the widget gave the child)
    assert_eq!(ui.layout(pin).unwrap().rect, Rect::new(390.0, 590.0, 10.0, 10.0));
    ui.update(300.0, 500.0);
    assert_eq!(ui.layout(pin).unwrap().rect, Rect::new(290.0, 490.0, 10.0, 10.0));
}

/// A callback that panics must not lose the widget. An app that catches
/// the panic (the C API does, at its boundary) goes on with the same node,
/// and the node still has its widget.
#[test]
fn a_panic_in_a_callback_keeps_the_widget() {
    let mut s = Setup::new(false);
    s.load(PAGE);
    let p = s.ui.find("p").unwrap();
    s.ui.render(400, 300, 1.0);
    let live = s.live.load(Ordering::SeqCst);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.ui.with_native::<Probe, _>(p, |_, _| panic!("a bug in a widget callback (this panic is wanted)"));
    }));
    assert!(caught.is_err());
    assert_eq!(s.live.load(Ordering::SeqCst), live, "the widget was dropped by the panic");
    assert!(s.ui.is_native(p));
    assert!(s.ui.with_native::<Probe, _>(p, |_, _| ()).is_some(), "the widget is still in its node");
}

/// A native widget that says it takes typed text, like a code editor.
struct Typist;

impl NativeWidget for Typist {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn takes_text(&self) -> bool {
        true
    }
}

#[test]
fn only_a_native_widget_that_says_so_takes_text() {
    let mut s = Setup::new(true);
    s.ui.register_native("typist", "box", Vec::new(), &[("focusable", Value::Bool(true))], |_| Box::new(Typist)).unwrap();
    s.load(r#"<box><probe id="p" style="width: 50; height: 20"/><typist id="t" style="width: 50; height: 20"/></box>"#);
    let (p, t) = (s.ui.find("p").unwrap(), s.ui.find("t").unwrap());
    s.ui.focus(Some(p));
    assert!(s.ui.native_focused() && !s.ui.takes_text(), "a viewport or a chart leaves the keys to the app");
    s.ui.focus(Some(t));
    assert!(s.ui.native_focused() && s.ui.takes_text(), "a code editor takes typed text");
    s.ui.focus(None);
    assert!(!s.ui.takes_text());
}

#[test]
fn pixel_size_is_the_size_the_frame_shows_the_widget_at() {
    // a box at x = 0.6: at 125 % its edges round to 1 and 13, so it covers
    // 12 device pixels across, not the 13 of 10 * 1.25
    let mut s = Setup::new(false);
    s.load(r#"<box style="flex-direction: column; align-items: flex-start; padding: 0 0 0 0.6"><probe id="p" style="width: 10; height: 10"/></box>"#);
    let p = s.ui.find("p").unwrap();
    let at = |s: &mut Setup, scale: f32| s.ui.with_native::<Probe, _>(p, |_, cx| cx.pixel_size(scale)).unwrap();
    assert_eq!(at(&mut s, 1.25), (12, 13));
    for scale in [1.0, 1.5, 2.0] {
        let c = s.ui.layout(p).unwrap().content;
        assert_eq!(at(&mut s, scale), rf_render::gpu::shown_size(c.x, c.y, c.width, c.height, scale));
    }
    assert_eq!(at(&mut s, 2.0), (20, 20));
}
