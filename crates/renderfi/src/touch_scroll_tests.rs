//! A finger that comes down on any element scrolls the page once it has
//! moved past the slop, as in a phone's browser (gaps 532 and 533 of the
//! Litty port): a button, a link, a node with `on-click` or `on-press`, a
//! text field, a native widget that does not use the press (a video, a
//! picture), a card of a sideways list. What keeps its drag: `on-drag`, a
//! `draggable` node, a pointer capture, a native widget that used the
//! press, `touch-action`. Headless: times come from `set_time`.

use crate::native::{Event, Handled, NativeWidget, Painter, WidgetCx};
use crate::*;
use rf_markup::state;
use std::sync::{Arc, Mutex};

const W: f32 = 400.0;
const H: f32 = 800.0;

type Log = Arc<Mutex<Vec<&'static str>>>;

/// A native widget that writes down its pointer events. `greedy`: it
/// uses the press (and so holds the pointer).
struct Tile {
    log: Log,
    greedy: bool,
}

impl NativeWidget for Tile {
    fn paint(&mut self, _cx: &mut WidgetCx, _p: &mut Painter) {}

    fn event(&mut self, _cx: &mut WidgetCx, e: &Event) -> Handled {
        let name = match e {
            Event::PointerDown { .. } => "down",
            Event::PointerMove { buttons, .. } if *buttons != 0 => "drag",
            Event::PointerUp { .. } => "up",
            _ => return Handled::No,
        };
        self.log.lock().unwrap().push(name);
        if self.greedy { Handled::Yes } else { Handled::No }
    }
}

const CARD: &str = r#"style="flex: none; width: 150px; height: 100px; padding: 0""#;

/// A page that scrolls down (`#page`), with one box of 60 px of each
/// kind and a sideways list of cards (`#rail`). `extra` goes into the
/// page before the tall box at its end.
fn page_with(extra: &str) -> (Ui, Log) {
    let mut ui = Ui::with_threads(1);
    let log: Log = Default::default();
    for (name, greedy) in [("tile", false), ("knob", true)] {
        let l = log.clone();
        ui.register_native(name, "box", Vec::new(), &[], move |_| Box::new(Tile { log: l.clone(), greedy })).unwrap();
    }
    let cards: String = (0..6).map(|i| format!(r#"<button id="card{i}" type="button" on-click="card.click" {CARD}><tile style="display: block; width: 150px; height: 60px"/></button>"#)).collect();
    let markup = format!(
        r##"<link rel="preset" href="html">
<body style="margin: 0">
<div id="page" style="position: absolute; inset: 0; overflow-y: auto">
  <button id="button" type="button" on-click="button.click" style="display: block; width: 100%; height: 60px">button</button>
  <a id="link" href="#there" on-click="link.click" style="display: block; height: 60px">link</a>
  <div id="click" on-click="click.click" style="height: 60px"></div>
  <div id="press" on-press="press.down" on-release="press.up" on-click="press.click" style="height: 60px"></div>
  <input id="input" value="some words in a field" style="display: block; box-sizing: border-box; width: 100%; height: 60px">
  <tile id="tile" on-click="tile.click" style="display: block; height: 60px"/>
  <div id="rail" style="display: flex; gap: 20px; height: 100px; overflow-x: auto">{cards}</div>
  {extra}
  <div style="height: 3000px"></div>
</div>
</body>"##
    );
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    (ui, log)
}

fn page() -> Ui {
    page_with("").0
}

fn pointer(ui: &mut Ui, kind: PointerKind, phase: PointerPhase, x: f32, y: f32) -> Vec<Action> {
    let acts = ui.input(Input::Pointer(PointerEvent { phase, x, y, kind, id: 1, ..Default::default() }));
    ui.set_time(ui.now() + 0.016);
    ui.update(W, H);
    acts
}

fn finger(ui: &mut Ui, phase: PointerPhase, x: f32, y: f32) -> Vec<Action> {
    pointer(ui, PointerKind::Touch, phase, x, y)
}

/// The middle of the node `id` on screen.
fn middle(ui: &Ui, id: &str) -> (f32, f32) {
    let r = ui.screen_rect(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap();
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// A pointer goes down at the middle of `id`, moves by (dx, dy) in 10
/// moves, rests (no fling) and goes up. The actions of it all.
fn drag_of(ui: &mut Ui, kind: PointerKind, id: &str, dx: f32, dy: f32) -> Vec<Action> {
    let (x, y) = middle(ui, id);
    let mut acts = pointer(ui, kind, PointerPhase::Down, x, y);
    for i in 1..=10 {
        let k = i as f32 / 10.0;
        acts.extend(pointer(ui, kind, PointerPhase::Move, x + dx * k, y + dy * k));
    }
    for _ in 0..10 {
        acts.extend(pointer(ui, kind, PointerPhase::Move, x + dx, y + dy));
    }
    acts.extend(pointer(ui, kind, PointerPhase::Up, x + dx, y + dy));
    acts
}

fn drag(ui: &mut Ui, id: &str, dx: f32, dy: f32) -> Vec<Action> {
    drag_of(ui, PointerKind::Touch, id, dx, dy)
}

fn tap(ui: &mut Ui, id: &str) -> Vec<Action> {
    let (x, y) = middle(ui, id);
    let mut acts = finger(ui, PointerPhase::Down, x, y);
    acts.extend(finger(ui, PointerPhase::Up, x, y));
    acts
}

/// The actions, as "name:event".
fn said(acts: &[Action]) -> Vec<String> {
    acts.iter().map(|a| format!("{}:{}", a.name, a.event)).collect()
}

fn clicks(acts: &[Action]) -> usize {
    acts.iter().filter(|a| a.event == "click").count()
}

fn offset(ui: &Ui, id: &str) -> (f32, f32) {
    ui.scroll_offset(ui.find(id).unwrap())
}

fn rewind(ui: &mut Ui) {
    for id in ["page", "rail"] {
        ui.set_scroll_offset(ui.find(id).unwrap(), 0.0, 0.0);
    }
    ui.update(W, H);
}

/// The slop is not scrolled: the content does not jump when the drag
/// starts (Chromium does the same with its slop of 15 px).
const DRAGGED: f32 = 200.0 - TOUCH_SLOP;

#[test]
fn a_drag_up_from_any_element_scrolls_the_page_and_is_no_click() {
    for id in ["button", "link", "click", "press", "input", "tile", "card1"] {
        let mut ui = page();
        let acts = drag(&mut ui, id, 0.0, -200.0);
        assert_eq!(offset(&ui, "page"), (0.0, DRAGGED), "a drag up from #{id}: {:?}", said(&acts));
        assert_eq!(clicks(&acts), 0, "a scroll from #{id} is not a click: {:?}", said(&acts));
        assert_eq!(offset(&ui, "rail"), (0.0, 0.0), "the sideways list stays (from #{id})");
        assert_eq!(ui.focused(), None, "a scroll gives no focus (from #{id})");
    }
}

#[test]
fn a_tap_without_a_move_past_the_slop_still_clicks() {
    for (id, name) in [("button", "button.click"), ("link", "link.click"), ("click", "click.click"), ("press", "press.click"), ("tile", "tile.click"), ("card1", "card.click")] {
        let mut ui = page();
        let acts = tap(&mut ui, id);
        assert!(said(&acts).contains(&format!("{name}:click")), "a tap on #{id}: {:?}", said(&acts));
        // a finger that shakes less than the slop is a tap too
        let (x, y) = middle(&ui, id);
        let mut acts = finger(&mut ui, PointerPhase::Down, x, y);
        acts.extend(finger(&mut ui, PointerPhase::Move, x + 3.0, y - 8.0));
        acts.extend(finger(&mut ui, PointerPhase::Up, x + 3.0, y - 8.0));
        assert!(said(&acts).contains(&format!("{name}:click")), "a shaky tap on #{id}: {:?}", said(&acts));
        assert_eq!(offset(&ui, "page"), (0.0, 0.0), "and scrolls nothing");
    }
}

#[test]
fn the_pressed_node_gets_cancel_and_loses_active_when_the_scroll_takes_over() {
    let mut ui = page();
    let press = ui.find("press").unwrap();
    let active = |ui: &Ui| ui.input.states.get(&press).is_some_and(|s| s & state::ACTIVE != 0);
    let (x, y) = middle(&ui, "press");
    let down = finger(&mut ui, PointerPhase::Down, x, y);
    assert_eq!(said(&down), ["press.down:press"]);
    assert!(active(&ui), ":active while the finger is down");
    // inside the slop: still pressed, nothing sent
    let near = finger(&mut ui, PointerPhase::Move, x, y - 6.0);
    assert!(near.is_empty() && active(&ui), "{:?}", said(&near));
    // past the slop: the web's pointercancel
    let took = finger(&mut ui, PointerPhase::Move, x, y - 30.0);
    assert_eq!(said(&took), ["press.up:cancel"]);
    assert!(!active(&ui), "the scroll took the press: nothing looks pressed");
    let more = finger(&mut ui, PointerPhase::Move, x, y - 60.0);
    assert_eq!(offset(&ui, "page").1, 60.0 - TOUCH_SLOP);
    let up = finger(&mut ui, PointerPhase::Up, x, y - 60.0);
    assert!(more.is_empty() && up.is_empty(), "no release and no click after the cancel: {:?} {:?}", said(&more), said(&up));
    ui.set_time(ui.now() + 5.0);
    ui.update(W, H);
    // a tap gets its release, as before
    rewind(&mut ui);
    assert_eq!(said(&tap(&mut ui, "press")), ["press.down:press", "press.up:release", "press.click:click"]);
    // the system takes the pointer: cancel too
    let (x, y) = middle(&ui, "press");
    finger(&mut ui, PointerPhase::Down, x, y);
    let gone = finger(&mut ui, PointerPhase::Cancel, x, y);
    assert_eq!(said(&gone), ["press.up:cancel"]);
}

#[test]
fn a_card_of_a_sideways_list_scrolls_the_list_sideways_and_the_page_up_and_down() {
    // sideways: the list, not the page
    let mut ui = page();
    let acts = drag(&mut ui, "card1", -200.0, 0.0);
    assert_eq!((offset(&ui, "rail"), offset(&ui, "page")), ((DRAGGED, 0.0), (0.0, 0.0)), "{:?}", said(&acts));
    assert_eq!(clicks(&acts), 0, "no click on the card: {:?}", said(&acts));
    // mostly sideways is sideways; the list has no way up or down
    let mut ui = page();
    drag(&mut ui, "card1", -200.0, -60.0);
    assert!(offset(&ui, "rail").0 > 150.0 && offset(&ui, "page").1 == 0.0, "{:?} {:?}", offset(&ui, "rail"), offset(&ui, "page"));
    // mostly up: the page (the nearest one that scrolls that way)
    let mut ui = page();
    drag(&mut ui, "card1", -60.0, -200.0);
    assert!(offset(&ui, "page").1 > 150.0 && offset(&ui, "rail").0 == 0.0, "{:?} {:?}", offset(&ui, "rail"), offset(&ui, "page"));
    // from the gap between two cards: the same
    let mut ui = page();
    let (x, y) = middle(&ui, "card0");
    finger(&mut ui, PointerPhase::Down, x + 85.0, y);
    finger(&mut ui, PointerPhase::Move, x + 35.0, y);
    finger(&mut ui, PointerPhase::Up, x + 35.0, y);
    assert_eq!(offset(&ui, "rail").0, 50.0 - TOUCH_SLOP);
}

#[test]
fn a_list_at_its_end_passes_the_drag_on_unless_overscroll_behavior_holds_it() {
    let inner = |css: &str| format!(r#"<div id="inner" style="height: 100px; overflow-y: auto; {css}"><button id="row" type="button" style="display: block; width: 100%; height: 300px"></button></div>"#);
    for (css, chained) in [("", true), ("overscroll-behavior: contain", false)] {
        // at its top, a drag down goes to the page (which is not at its top)
        let (mut ui, _) = page_with(&inner(css));
        ui.set_scroll_offset(ui.find("page").unwrap(), 0.0, 300.0);
        ui.update(W, H);
        drag(&mut ui, "inner", 0.0, 100.0);
        ui.set_time(ui.now() + 5.0);
        ui.update(W, H);
        assert_eq!(offset(&ui, "inner").1, 0.0, "the list is at its top ({css})");
        assert_eq!(offset(&ui, "page").1, if chained { 300.0 - (100.0 - TOUCH_SLOP) } else { 300.0 }, "the page ({css})");
        // away from its end the list scrolls itself
        let (mut ui, _) = page_with(&inner(css));
        ui.set_scroll_offset(ui.find("page").unwrap(), 0.0, 300.0);
        ui.update(W, H);
        drag(&mut ui, "inner", 0.0, -100.0);
        assert_eq!((offset(&ui, "inner").1, offset(&ui, "page").1), (100.0 - TOUCH_SLOP, 300.0), "the list scrolls ({css})");
    }
}

#[test]
fn touch_action_on_the_path_forbids_the_scroll() {
    for (css, up, sideways) in [("none", false, false), ("pan-x", false, true), ("pan-y", true, false), ("manipulation", true, true), ("auto", true, true)] {
        let mut ui = page();
        // (the tile inside the card is the node under the finger: the rule is on the card around it)
        let card = ui.find("card1").unwrap();
        ui.set_style(card, &format!("flex: none; width: 150px; height: 100px; padding: 0; touch-action: {css}")).unwrap();
        ui.update(W, H);
        let acts = drag(&mut ui, "card1", 0.0, -200.0);
        assert_eq!(offset(&ui, "page").1, if up { DRAGGED } else { 0.0 }, "touch-action: {css}, a drag up");
        assert_eq!(clicks(&acts), 0, "no click ({css}): {:?}", said(&acts));
        rewind(&mut ui);
        drag(&mut ui, "card1", -200.0, 0.0);
        assert_eq!(offset(&ui, "rail").0, if sideways { DRAGGED } else { 0.0 }, "touch-action: {css}, a drag sideways");
    }
}

#[test]
fn what_takes_the_drag_itself_keeps_it() {
    let extra = r#"
<div id="slider" on-drag="slider.drag" style="height: 60px"></div>
<div id="lift" draggable="true" drag-data="a card" style="height: 60px"></div>
<div id="held" on-press="held.down" on-release="held.up" style="height: 60px"></div>
<knob id="knob" style="display: block; height: 60px"/>"#;
    // `on-drag` (a slider, a number field): the drag is its own
    let (mut ui, _) = page_with(extra);
    let acts = drag(&mut ui, "slider", 0.0, -100.0);
    let s = said(&acts);
    assert!(s.contains(&"slider.drag:drag-start".to_string()) && s.contains(&"slider.drag:drag-end".to_string()), "{s:?}");
    assert_eq!(offset(&ui, "page").1, 0.0, "on-drag keeps the drag");
    // a `draggable` node with data is lifted
    let (mut ui, _) = page_with(extra);
    drag(&mut ui, "lift", 0.0, -100.0);
    assert_eq!(offset(&ui, "page").1, 0.0, "a draggable node keeps the drag");
    // the app gave the pointer to the node at the press (setPointerCapture)
    let (mut ui, _) = page_with(extra);
    let (x, y) = middle(&ui, "held");
    finger(&mut ui, PointerPhase::Down, x, y);
    ui.set_pointer_capture(ui.find("held"));
    let mut acts = Vec::new();
    for i in 1..=5 {
        acts.extend(finger(&mut ui, PointerPhase::Move, x, y - 20.0 * i as f32));
    }
    acts.extend(finger(&mut ui, PointerPhase::Up, x, y - 100.0));
    assert_eq!(offset(&ui, "page").1, 0.0, "a captured pointer does not scroll");
    assert_eq!(said(&acts), ["held.up:release"], "and its release comes, with no cancel");
    // a native widget that used the press holds the pointer
    let (mut ui, log) = page_with(extra);
    drag(&mut ui, "knob", 0.0, -100.0);
    assert_eq!(offset(&ui, "page").1, 0.0, "a widget that uses the press keeps the drag");
    let seen = log.lock().unwrap().clone();
    assert!(seen.first() == Some(&"down") && seen.last() == Some(&"up") && seen.iter().filter(|e| **e == "drag").count() == 20, "{seen:?}");
}

#[test]
fn the_mouse_does_not_scroll_by_drag_and_a_pen_scrolls_like_a_finger() {
    for id in ["button", "tile", "card1", "click"] {
        let mut ui = page();
        drag_of(&mut ui, PointerKind::Mouse, id, 0.0, -100.0);
        drag_of(&mut ui, PointerKind::Mouse, id, -100.0, 0.0);
        assert_eq!((offset(&ui, "page"), offset(&ui, "rail")), ((0.0, 0.0), (0.0, 0.0)), "a mouse drag from #{id}");
        let mut ui = page();
        let acts = drag_of(&mut ui, PointerKind::Pen, id, 0.0, -200.0);
        assert_eq!(offset(&ui, "page").1, DRAGGED, "a pen drag from #{id}");
        assert_eq!(clicks(&acts), 0);
    }
    // the mouse still clicks after a small move on a button
    let mut ui = page();
    let acts = drag_of(&mut ui, PointerKind::Mouse, "button", 0.0, 2.0);
    assert_eq!(clicks(&acts), 1, "{:?}", said(&acts));
}

/// Gap 532. A flick up; the page still flings 80 ms later.
fn flick(ui: &mut Ui) {
    finger(ui, PointerPhase::Down, 200.0, 750.0);
    for i in 1..=4 {
        finger(ui, PointerPhase::Move, 200.0, 750.0 - 40.0 * i as f32);
    }
    finger(ui, PointerPhase::Up, 200.0, 590.0);
    for _ in 0..5 {
        ui.set_time(ui.now() + 0.016);
        ui.update(W, H);
    }
    assert!(ui.is_scrolling(), "the page flings on");
}

const SWIPE: &str = r#"<div id="swipe" on-pan="swipe.pan" on-tap="swipe.tap" on-click="swipe.click" gesture-axis="x" style="height: 200px; touch-action: pan-y"></div>"#;

#[test]
fn a_touch_that_stops_a_fling_is_no_click_and_then_drags_its_own_way() {
    let pans = |acts: &[Action]| acts.iter().filter(|a| a.event.starts_with("pan")).map(|a| a.event).collect::<Vec<_>>();
    // no fling: the sideways pan of the box
    let (mut ui, _) = page_with(SWIPE);
    let plain = pans(&drag(&mut ui, "swipe", -200.0, 0.0));
    assert!(plain.first() == Some(&"pan-start") && plain.last() == Some(&"pan-end") && plain.len() > 5, "{plain:?}");
    // the same pans while the page still flings: the touch stops the page
    let (mut ui, _) = page_with(SWIPE);
    flick(&mut ui);
    let acts = drag(&mut ui, "swipe", -200.0, 0.0);
    assert_eq!(pans(&acts), plain, "a swipe that starts on a page that flings");
    assert_eq!(clicks(&acts), 0);
    let stopped = offset(&ui, "page").1;
    ui.set_time(ui.now() + 2.0);
    ui.update(W, H);
    assert_eq!(offset(&ui, "page").1, stopped, "the touch stopped the fling");
    // a touch that only stops the fling: no click, no tap, the page stays
    let (mut ui, _) = page_with(SWIPE);
    flick(&mut ui);
    let acts = tap(&mut ui, "swipe");
    assert!(acts.is_empty(), "the tap that stops a fling does nothing else: {:?}", said(&acts));
    let stopped = offset(&ui, "page").1;
    ui.set_time(ui.now() + 2.0);
    ui.update(W, H);
    assert_eq!(offset(&ui, "page").1, stopped);
    assert_eq!(clicks(&tap(&mut ui, "swipe")), 1, "the next tap clicks");
    // a drag up or down from the stopped page moves it at once, with no slop
    let (mut ui, _) = page_with(SWIPE);
    flick(&mut ui);
    let (x, y) = middle(&ui, "swipe");
    finger(&mut ui, PointerPhase::Down, x, y);
    let caught = offset(&ui, "page").1;
    finger(&mut ui, PointerPhase::Move, x, y - 4.0);
    assert_eq!(offset(&ui, "page").1, caught + 4.0, "the page follows the finger from the first move");
    let acts = finger(&mut ui, PointerPhase::Up, x, y - 4.0);
    assert!(pans(&acts).is_empty() && clicks(&acts) == 0);
}

/// A box of 300 x 300 (`#wide`, with `css`) whose content is 600 x 2000.
fn wide(css: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let markup = format!(
        r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="wide" style="position: absolute; left: 0; top: 0; width: 300px; height: 300px; {css}">
  <div id="content" style="width: 600px; height: 2000px"></div>
</div>
</body>"#
    );
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui
}

/// Gap 531 (3). A drag moves a container only along the axes that
/// `touch-action` allows: with `pan-y` a page does not float sideways.
#[test]
fn a_drag_moves_only_the_axes_that_touch_action_allows() {
    // (clearly diagonal moves: the axis lock does not take them)
    let mut ui = wide("overflow: auto; touch-action: pan-y");
    drag(&mut ui, "wide", -80.0, -100.0);
    let (x, y) = offset(&ui, "wide");
    assert!(x == 0.0 && y > 80.0, "pan-y, mostly up: only up and down ({x}, {y})");
    let mut ui = wide("overflow: auto; touch-action: pan-y");
    drag(&mut ui, "wide", -100.0, -80.0);
    assert_eq!(offset(&ui, "wide"), (0.0, 0.0), "pan-y, mostly sideways: no pan at all");
    let mut ui = wide("overflow: auto; touch-action: pan-x");
    drag(&mut ui, "wide", -100.0, -80.0);
    let (x, y) = offset(&ui, "wide");
    assert!(x > 80.0 && y == 0.0, "pan-x: only sideways ({x}, {y})");
    // the rule is on the content under the finger: the same
    let mut ui = wide("overflow: auto");
    let content = ui.find("content").unwrap();
    ui.set_style(content, "width: 600px; height: 2000px; touch-action: pan-y").unwrap();
    ui.update(W, H);
    drag(&mut ui, "wide", -80.0, -100.0);
    let (x, y) = offset(&ui, "wide");
    assert!(x == 0.0 && y > 80.0, "pan-y on the content ({x}, {y})");
    // with no rule a diagonal drag moves both axes
    let mut ui = wide("overflow: auto");
    drag(&mut ui, "wide", -80.0, -100.0);
    let (x, y) = offset(&ui, "wide");
    assert!(x > 60.0 && y > 80.0, "auto: both ({x}, {y})");
}

#[test]
fn a_drag_that_starts_along_one_axis_stays_on_it() {
    // mostly up: the page does not drift sideways, also when the finger wanders later
    let mut ui = wide("overflow: auto");
    let (x, y) = middle(&ui, "wide");
    finger(&mut ui, PointerPhase::Down, x, y);
    finger(&mut ui, PointerPhase::Move, x - 5.0, y - 20.0);
    finger(&mut ui, PointerPhase::Move, x - 40.0, y - 100.0);
    finger(&mut ui, PointerPhase::Move, x - 90.0, y - 110.0);
    let (ox, oy) = offset(&ui, "wide");
    assert_eq!(ox, 0.0, "locked: no drift sideways");
    assert!((oy - (110.0 - TOUCH_SLOP)).abs() < 1.0, "it follows up and down: {oy}");
    // lifted while it moves: the fling stays on the axis too
    finger(&mut ui, PointerPhase::Move, x - 130.0, y - 150.0);
    finger(&mut ui, PointerPhase::Up, x - 130.0, y - 150.0);
    ui.set_time(ui.now() + 5.0);
    ui.update(W, H);
    assert_eq!(offset(&ui, "wide").0, 0.0, "the fling does not drift");
    // mostly sideways: the same along x
    let mut ui = wide("overflow: auto");
    drag(&mut ui, "wide", -100.0, -20.0);
    let (ox, oy) = offset(&ui, "wide");
    assert!(ox > 80.0 && oy == 0.0, "({ox}, {oy})");
    // the mouse (`scroll-drag: mouse`) has no lock
    let mut ui = wide("overflow: auto; scroll-drag: mouse");
    drag_of(&mut ui, PointerKind::Mouse, "wide", -20.0, -100.0);
    assert_eq!(offset(&ui, "wide"), (20.0, 100.0));
}

/// An axis with `overflow: hidden` or `clip` in a box that scrolls along
/// the other axis is not moved by a finger, a fling or a rubber band.
#[test]
fn a_finger_never_pans_an_axis_that_is_hidden_or_clipped() {
    for css in ["overflow-x: hidden; overflow-y: auto", "overflow-x: clip; overflow-y: auto"] {
        for (dx, dy) in [(-100.0, 0.0), (-100.0, -80.0), (-80.0, -100.0), (100.0, 0.0)] {
            let mut ui = wide(css);
            let (x, y) = middle(&ui, "wide");
            finger(&mut ui, PointerPhase::Down, x, y);
            for i in 1..=4 {
                finger(&mut ui, PointerPhase::Move, x + dx * i as f32 / 4.0, y + dy * i as f32 / 4.0);
                assert_eq!(offset(&ui, "wide").0, 0.0, "{css}: a drag by ({dx}, {dy}) does not pan along x");
            }
            // (lifted while it moves: a fling)
            finger(&mut ui, PointerPhase::Up, x + dx, y + dy);
            for _ in 0..40 {
                ui.set_time(ui.now() + 0.05);
                ui.update(W, H);
                assert_eq!(offset(&ui, "wide").0, 0.0, "{css}: nor does the fling after ({dx}, {dy})");
            }
        }
    }
    // up and down it scrolls as ever
    let mut ui = wide("overflow-x: hidden; overflow-y: auto");
    drag(&mut ui, "wide", 0.0, -100.0);
    assert_eq!(offset(&ui, "wide"), (0.0, 100.0 - TOUCH_SLOP));
}
