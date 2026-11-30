//! Scroll-driven animations (`animation-timeline: scroll()`, `view()`,
//! named timelines, `timeline-scope`, `animation-range`) and
//! `animation-composition`: the values, the shorthand rules, and that
//! only what must be styled again is styled again.

use crate::Ui;
use rf_core::NodeId;
use rf_core::style::{TransformFn, TransformList};

/// A 100 px high scroll container `list` with 400 px of content: a bar
/// `bar` (inside, at the top) and a 50 px card `card` at 250 px.
/// It scrolls from 0 to 300 px.
fn page(css: &str) -> (Ui, NodeId, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", css).unwrap();
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 200; height: 200; flex-direction: column">
                 <box id="list" style="width: 200; height: 100; overflow: auto; flex-direction: column; flex-shrink: 0">
                   <box id="bar" style="width: 200; height: 10; flex-shrink: 0"/>
                   <box style="height: 240; flex-shrink: 0"/>
                   <box id="card" style="width: 100; height: 50; flex-shrink: 0"/>
                   <box style="height: 100; flex-shrink: 0"/>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    let (list, bar, card) = (ui.find("list").unwrap(), ui.find("bar").unwrap(), ui.find("card").unwrap());
    (ui, list, bar, card)
}

fn opacity(ui: &Ui, node: NodeId) -> f32 {
    ui.layout(node).unwrap().style.paint.opacity
}

fn scroll(ui: &mut Ui, list: NodeId, y: f32) {
    ui.set_scroll_offset(list, 0.0, y);
    ui.update(200.0, 200.0);
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

const FADE: &str = "@keyframes fade { from { opacity: 0 } to { opacity: 1 } }";

#[test]
fn scroll_timeline_follows_the_scroll_position() {
    let (mut ui, list, bar, _) = page(&format!("{FADE} #bar {{ animation: fade linear; animation-timeline: scroll() }}"));
    assert!(close(opacity(&ui, bar), 0.0), "at the top: the first keyframe, in the first update");
    for (y, want) in [(150.0, 0.5), (300.0, 1.0), (75.0, 0.25), (0.0, 0.0)] {
        scroll(&mut ui, list, y);
        assert!(close(opacity(&ui, bar), want), "at {y}: {} not {want}", opacity(&ui, bar));
    }
    // it has no clock: time goes on, nothing moves and nothing asks for frames
    ui.set_time(5.0);
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, bar), 0.0));
    assert!(!ui.is_animating());
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn scroll_axes_scrollers_and_inactive_timelines() {
    // `self`: the node's own scroll position; no overflow: not active
    let (mut ui, list, _, _) = page(&format!("{FADE} #list {{ animation: fade linear both; animation-timeline: scroll(self block) }}"));
    scroll(&mut ui, list, 150.0);
    assert!(close(opacity(&ui, list), 0.5));
    // the x axis of a box that does not scroll across: the timeline is not
    // active and the animation has no effect
    ui.set(list, "animation-timeline", "scroll(self x)").unwrap();
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, list), 1.0), "{}", opacity(&ui, list));
    // `none`: no effect either
    ui.set(list, "animation-timeline", "none").unwrap();
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, list), 1.0));
    // `root`: the root does not scroll here
    ui.set(list, "animation-timeline", "scroll(root)").unwrap();
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, list), 1.0));
}

#[test]
fn the_animation_shorthand_sets_the_timeline_back_to_auto() {
    // the shorthand after the longhand: a time animation (1 s here)
    let (mut ui, list, bar, _) = page(&format!("{FADE} #bar {{ animation-timeline: scroll(); animation: fade 1s linear }}"));
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, bar), 0.5));
    scroll(&mut ui, list, 300.0);
    assert!(close(opacity(&ui, bar), 0.5), "the scroll position does not count");
    // the longhand after the shorthand wins
    let (mut ui, list, bar, _) = page(&format!("{FADE} #bar {{ animation: fade 1s linear; animation-timeline: scroll() }}"));
    scroll(&mut ui, list, 300.0);
    assert!(close(opacity(&ui, bar), 1.0));
    // a rule of more weight with the shorthand only
    let (mut ui, list, bar, _) = page(&format!("{FADE} #bar {{ animation-timeline: scroll() }} #list #bar {{ animation: fade 1s linear }}"));
    // (the bar stays in view: a moving node out of view sleeps)
    scroll(&mut ui, list, 5.0);
    ui.set_time(0.25);
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, bar), 0.25), "{}", opacity(&ui, bar));
    // `animation-timeline` in the shorthand is not a part of it: the word is a name
    let mut errors = Vec::new();
    let list = crate::animate::parse_animations("fade 1s scroll()", &mut errors);
    assert!(list.is_empty() && !errors.is_empty(), "{list:?}");
}

#[test]
fn view_timeline_ranges() {
    // the card is at 250..300 in the content; the port is 100 high.
    // cover: from scroll 150 (its top at the port's bottom) to 300 (but
    // the list scrolls to 300 only: its bottom reaches the top at 300)
    let css = |range: &str| format!("{FADE} #card {{ animation: fade linear both; animation-timeline: view(); animation-range: {range} }}");
    let (mut ui, list, _, card) = page(&css("normal"));
    for (y, want) in [(0.0, 0.0), (150.0, 0.0), (225.0, 0.5), (300.0, 1.0)] {
        scroll(&mut ui, list, y);
        assert!(close(opacity(&ui, card), want), "cover at {y}: {}", opacity(&ui, card));
    }
    // entry: from 150 to 200 (the card is all in at 200)
    let (mut ui, list, _, card) = page(&css("entry"));
    for (y, want) in [(150.0, 0.0), (175.0, 0.5), (200.0, 1.0), (260.0, 1.0)] {
        scroll(&mut ui, list, y);
        assert!(close(opacity(&ui, card), want), "entry at {y}: {}", opacity(&ui, card));
    }
    // contain: from 200 to 250; exit: from 250 to 300
    let (mut ui, list, _, card) = page(&css("contain"));
    scroll(&mut ui, list, 225.0);
    assert!(close(opacity(&ui, card), 0.5));
    let (mut ui, list, _, card) = page(&css("exit"));
    scroll(&mut ui, list, 275.0);
    assert!(close(opacity(&ui, card), 0.5));
    // a name with percentages, and two names
    let (mut ui, list, _, card) = page(&css("entry 20% exit 80%"));
    // from 160 to 290
    scroll(&mut ui, list, 225.0);
    assert!(close(opacity(&ui, card), 0.5), "{}", opacity(&ui, card));
    // lengths on the whole (cover) range: 150 + 10 to 150 + 110
    let (mut ui, list, _, card) = page(&css("10px 110px"));
    scroll(&mut ui, list, 210.0);
    assert!(close(opacity(&ui, card), 0.5), "{}", opacity(&ui, card));
    // the longhands, and an inset of the port (start, end)
    let (mut ui, list, _, card) = page(&format!("{FADE} #card {{ animation: fade linear both; animation-timeline: view(20px 30px); animation-range-start: entry; animation-range-end: entry 100% }}"));
    // the port is 50 px from 20 to 70: entry from 250 - 70 = 180 to 230
    scroll(&mut ui, list, 205.0);
    assert!(close(opacity(&ui, card), 0.5), "{}", opacity(&ui, card));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn fill_modes_on_a_view_timeline() {
    // without fill: no effect before and after the range
    let (mut ui, list, _, card) = page(&format!("{FADE} #card {{ opacity: 0.3; animation: fade linear; animation-timeline: view(); animation-range: entry }}"));
    assert!(close(opacity(&ui, card), 0.3));
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, card), 0.5));
    scroll(&mut ui, list, 260.0);
    assert!(close(opacity(&ui, card), 0.3), "after the range: {}", opacity(&ui, card));
    // the end of the range is still in it
    scroll(&mut ui, list, 200.0);
    assert!(close(opacity(&ui, card), 1.0));
    // iterations share the range; alternate turns every other one back
    let (mut ui, list, _, card) = page(&format!("{FADE} #card {{ animation: fade linear 2 alternate both; animation-timeline: view(); animation-range: entry }}"));
    scroll(&mut ui, list, 162.5);
    assert!(close(opacity(&ui, card), 0.5), "{}", opacity(&ui, card));
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, card), 1.0), "{}", opacity(&ui, card));
    scroll(&mut ui, list, 200.0);
    assert!(close(opacity(&ui, card), 0.0), "{}", opacity(&ui, card));
}

#[test]
fn named_timelines_and_timeline_scope() {
    // a scroll timeline named on the scroll container, used inside it
    let (mut ui, list, _, card) = page(&format!("{FADE} #list {{ scroll-timeline: --list }} #card {{ animation: fade linear; animation-timeline: --list }}"));
    scroll(&mut ui, list, 150.0);
    assert!(close(opacity(&ui, card), 0.5));
    // a view timeline named on the card, used by the bar: the bar is not
    // inside the card, so only `timeline-scope` above both shows the name
    let css = format!("{FADE} #card {{ view-timeline: --card }} #bar {{ animation: fade linear both; animation-timeline: --card; animation-range: entry }}");
    let (mut ui, list, bar, _) = page(&css);
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, bar), 1.0), "an unknown name: not active, no effect");
    let (mut ui, list, bar, _) = page(&format!("{css} #list {{ timeline-scope: --card }}"));
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, bar), 0.5), "{}", opacity(&ui, bar));
    let (mut ui, list, bar, _) = page(&format!("{css} #root {{ timeline-scope: all }}"));
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, bar), 0.5));
    // the name moves: the animation follows
    let card = ui.find("card").unwrap();
    ui.set(card, "view-timeline-name", "none").unwrap();
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, bar), 1.0), "{}", opacity(&ui, bar));
    // the axis: x does not scroll here
    let (mut ui, list, _, card) = page(&format!("{FADE} #list {{ scroll-timeline-name: --l; scroll-timeline-axis: x }} #card {{ animation: fade linear both; animation-timeline: --l }}"));
    scroll(&mut ui, list, 150.0);
    assert!(close(opacity(&ui, card), 1.0));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn only_what_changed_is_styled_again() {
    let (mut ui, list, bar, card) = page(&format!("{FADE} #bar {{ animation: fade linear; animation-timeline: scroll() }} #card {{ animation: fade linear; animation-timeline: view(); animation-range: entry }}"));
    // nothing scrolls: nothing is styled, nothing is drawn again
    ui.render(200, 200, 1.0);
    ui.update(200.0, 200.0);
    assert_eq!(ui.stats().styled, 0);
    assert!(!ui.is_animating());
    // a scroll that keeps the card out of view styles the bar only
    scroll(&mut ui, list, 50.0);
    assert_eq!(ui.stats().styled, 1, "the bar, not the card");
    assert!(close(opacity(&ui, bar), 50.0 / 300.0));
    scroll(&mut ui, list, 100.0);
    assert_eq!(ui.stats().styled, 1);
    // the card comes into view: both
    scroll(&mut ui, list, 175.0);
    assert_eq!(ui.stats().styled, 2);
    assert!(close(opacity(&ui, card), 0.5));
    // past its range the card keeps its value
    scroll(&mut ui, list, 250.0);
    scroll(&mut ui, list, 280.0);
    assert_eq!(ui.stats().styled, 1);
    // what is drawn follows: the same picture as a fresh UI at that place
    let s = ui.render(200, 200, 1.0);
    let (mut fresh, list2, _, _) = page(&format!("{FADE} #bar {{ animation: fade linear; animation-timeline: scroll() }} #card {{ animation: fade linear; animation-timeline: view(); animation-range: entry }}"));
    scroll(&mut fresh, list2, 280.0);
    assert_eq!(s.pixels(), fresh.render(200, 200, 1.0).pixels());
}

#[test]
fn a_new_layout_moves_the_progress() {
    let (mut ui, list, _, card) = page(&format!("{FADE} #card {{ animation: fade linear both; animation-timeline: view(); animation-range: entry }}"));
    scroll(&mut ui, list, 175.0);
    assert!(close(opacity(&ui, card), 0.5));
    // the card moves 25 px down in the content: its entry starts 25 px later
    let bar = ui.find("bar").unwrap();
    ui.set(bar, "height", "35").unwrap();
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, card), 0.0), "{}", opacity(&ui, card));
}

#[test]
fn scroll_driven_animations_draw() {
    // a progress bar: its width follows the scroll position (a new layout)
    let css = "@keyframes grow { from { width: 0px } to { width: 200px } } #bar { animation: grow linear; animation-timeline: scroll() }
               @keyframes tint { from { background-color: #000000 } to { background-color: #ff0000 } } #list { animation: tint linear; animation-timeline: scroll(self) }";
    let (mut ui, list, bar, _) = page(css);
    scroll(&mut ui, list, 150.0);
    assert_eq!(ui.layout(bar).unwrap().rect.width, 100.0);
    let s = ui.render(200, 200, 1.0);
    // half way from black to red
    assert_eq!(s.pixel(5, 50), 0xFF80_0000);
    scroll(&mut ui, list, 300.0);
    assert_eq!(ui.render(200, 200, 1.0).pixel(5, 50), 0xFFFF_0000);
}

fn transform_of(ui: &Ui, node: NodeId) -> Vec<TransformFn> {
    ui.layout(node).unwrap().style.paint.transform.as_ref().map(|t| t.functions().copied().collect()).unwrap_or_default()
}

#[test]
fn composition_add_and_accumulate() {
    let page = |css: &str| {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("t", css).unwrap();
        let root = ui.load_markup(r#"<box id="root" style="width: 200; height: 200"><box id="a" style="width: 10; height: 10"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        ui.update(200.0, 200.0);
        let a = ui.find("a").unwrap();
        (ui, a)
    };
    let tx = |x: f32| TransformFn::Translate { x, y: 0.0, x_percent: 0.0, y_percent: 0.0 };
    let kf = "@keyframes k { from, to { transform: translateX(10px) scale(2) } } @keyframes o { from, to { opacity: 0.25 } }";
    // replace: the keyframes only
    let (ui, a) = page(&format!("{kf} #a {{ transform: translateX(5px) scale(1.5); animation: k 1s }}"));
    assert_eq!(transform_of(&ui, a), vec![tx(10.0), TransformFn::Scale(2.0, 2.0)]);
    // add: the list under it, then the keyframes'
    let (ui, a) = page(&format!("{kf} #a {{ transform: translateX(5px) scale(1.5); animation: k 1s; animation-composition: add }}"));
    assert_eq!(transform_of(&ui, a), vec![tx(5.0), TransformFn::Scale(1.5, 1.5), tx(10.0), TransformFn::Scale(2.0, 2.0)]);
    // accumulate: function by function, scales from 1
    let (ui, a) = page(&format!("{kf} #a {{ transform: translateX(5px) scale(1.5); animation: k 1s; animation-composition: accumulate }}"));
    assert_eq!(transform_of(&ui, a), vec![tx(15.0), TransformFn::Scale(2.5, 2.5)]);
    // numbers add
    let (ui, a) = page(&format!("{kf} #a {{ opacity: 0.5; animation: o 1s; animation-composition: add }}"));
    assert!(close(opacity(&ui, a), 0.75));
    // two animations on one property: the second adds to the first, one
    // value of `animation-composition` per animation
    let two = "@keyframes x { from, to { translate: 10px } } @keyframes y { from, to { translate: 5px 4px } }";
    let (ui, a) = page(&format!("{two} #a {{ animation: x 1s, y 1s; animation-composition: replace, add }}"));
    assert_eq!(transform_of(&ui, a), vec![tx(15.0).with_y(4.0)]);
    let (ui, a) = page(&format!("{two} #a {{ animation: x 1s, y 1s }}"));
    assert_eq!(transform_of(&ui, a), vec![tx(5.0).with_y(4.0)], "replace: the last one");
    // single transforms: `scale` adds by product, accumulates by sum
    let sc = "@keyframes s { from, to { scale: 2 } }";
    let (ui, a) = page(&format!("{sc} #a {{ scale: 1.5; animation: s 1s; animation-composition: add }}"));
    assert_eq!(transform_of(&ui, a), vec![TransformFn::Scale(3.0, 3.0)]);
    let (ui, a) = page(&format!("{sc} #a {{ scale: 1.5; animation: s 1s; animation-composition: accumulate }}"));
    assert_eq!(transform_of(&ui, a), vec![TransformFn::Scale(2.5, 2.5)]);
    // a missing keyframe is the value under the animation: from 0.5 + 0 to 0.5 + 0.5
    let (mut ui, a) = page("@keyframes half { to { opacity: 0.5 } } #a { opacity: 0.5; animation: half 1s linear; animation-composition: add }");
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    assert!(close(opacity(&ui, a), 0.75), "{}", opacity(&ui, a));
    // a bad value warns
    let (mut ui, _) = page(&format!("{kf} #a {{ animation: k 1s; animation-composition: sideways }}"));
    assert!(ui.take_warnings().iter().any(|w| w.contains("animation-composition")));
    let _ = TransformList::default();
}

trait WithY {
    fn with_y(self, y: f32) -> TransformFn;
}

impl WithY for TransformFn {
    fn with_y(self, y: f32) -> TransformFn {
        match self {
            TransformFn::Translate { x, x_percent, y_percent, .. } => TransformFn::Translate { x, y, x_percent, y_percent },
            f => f,
        }
    }
}

#[test]
fn shorthands_split_the_web_way() {
    let ex = |name: &str, value: &str| {
        let mut out = Vec::new();
        rf_markup::expand_shorthand(name, value, &mut |n, v| out.push(format!("{n}: {v}")));
        out.join("; ")
    };
    assert_eq!(ex("animation-range", "entry"), "animation-range-start: entry 0%; animation-range-end: entry 100%");
    assert_eq!(ex("animation-range", "entry 10% exit"), "animation-range-start: entry 10%; animation-range-end: exit 100%");
    assert_eq!(ex("animation-range", "10% 90%"), "animation-range-start: 10%; animation-range-end: 90%");
    assert_eq!(ex("animation-range", "normal, cover 20%"), "animation-range-start: normal, cover 20%; animation-range-end: normal, cover 100%");
    assert_eq!(ex("scroll-timeline", "--a x, --b"), "scroll-timeline-name: --a, --b; scroll-timeline-axis: x, block");
    assert_eq!(ex("view-timeline", "--c inline 10px 20px"), "view-timeline-name: --c; view-timeline-axis: inline; view-timeline-inset: 10px 20px");
    // the shorthand sets the four it cannot hold back to their first values
    assert!(ex("animation", "spin 1s").ends_with("animation-composition: replace; animation-timeline: auto; animation-range-start: normal; animation-range-end: normal"));
    // the engine joins them after a mark
    let joined = rf_markup::join_lists("animation", Some("spin 1s"), &[("animation-timeline", "scroll()")]).unwrap();
    assert_eq!(joined, "1s ease 0s 1 normal none running spin\u{2}replace\u{2}scroll()\u{2}normal\u{2}normal");
    assert_eq!(rf_markup::join_lists("animation", Some("spin 1s"), &[]).unwrap(), "1s ease 0s 1 normal none running spin");
}
