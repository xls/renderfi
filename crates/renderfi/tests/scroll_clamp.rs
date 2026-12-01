//! Gap 112: a scroll offset comes back to the new end when the content
//! gets shorter or the box larger, as in a browser: the page, scroll
//! containers inside it, nested ones, also while a glide runs. Fixed boxes
//! take presses where they show.

use renderfi::{ScrollBehavior, ScrollOptions, Ui};
use rf_testkit::{TestApp, css};

/// The probe of the port (../litty-native-app/probes/scroll-shrink-fixed.rs):
/// the page is scrolled 500 px down a 2000 px tall part, then the part is
/// swapped for a 300 px one in an 800 px window. Chromium: scrollY 0,
/// #page at y 0, the dock's button under the point.
const PAGES: &str = r#"<!DOCTYPE html><link rel="preset" href="html"><html><body style="margin:0"><div id="page"><show when={tall}><div style="height:2000px">tall</div></show><show when={!tall}><div id="short" style="height:300px">short<div id="dock" style="position:fixed;left:0;right:0;bottom:0;height:80px;background:#333"><button id="b" on-click="hit">Go</button></div></div></show></div></body></html>"#;

fn pages() -> TestApp<()> {
    let mut ui = Ui::new();
    ui.set_data("tall", true);
    let root = ui.load_markup(PAGES).unwrap();
    ui.set_root(root).unwrap();
    TestApp::new(ui, (), (400.0, 800.0))
}

#[test]
fn a_scroll_offset_is_clamped_when_the_content_shrinks() {
    let mut app = pages();
    app.wheel(css("#page"), 0.0, 500.0);
    app.advance(1.0);
    let html = app.ui.select("html").unwrap()[0];
    assert_eq!(app.ui.scroll_offset(html), (0.0, 500.0), "the wheel scrolls the page");
    app.ui.set_data("tall", false);
    app.advance(1.0);
    assert_eq!(app.ui.scroll_offset(html), (0.0, 0.0));
    assert_eq!(app.rect(&css("#short")).y, 0.0, "the short page at y 0");
}

#[test]
fn the_fixed_dock_takes_the_press_after_the_page_shrinks() {
    let mut app = pages();
    app.wheel(css("#page"), 0.0, 500.0);
    app.advance(1.0);
    app.ui.set_data("tall", false);
    app.advance(1.0);
    // (the dock is the bottom 80 px of the window; its button at its top left)
    let dock = app.node(&css("#dock"));
    let mut at = app.ui.node_at(200.0, 760.0);
    while let Some(n) = at.filter(|&n| n != dock) {
        at = app.ui.context().node(n).and_then(|n| n.parent);
    }
    assert_eq!(at, Some(dock), "the topmost node at the dock is in it");
    let actions = app.click(css("#b"));
    assert!(actions.has("hit"), "the press lands on the button: {:?}", actions.names());
}

/// A page with a scroll container `#s` (200 px tall) whose content is
/// `{h}` px tall.
fn container(h: i64) -> Ui {
    let mut ui = Ui::new();
    ui.set_data("h", h);
    let markup = r#"<link rel="preset" href="html"><body style="margin:0"><div id="s" style="overflow: auto; height: 200px"><div style={"height: " + h + "px"}></div></div></body>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    ui
}

#[test]
fn a_container_comes_back_to_the_new_end_of_its_content() {
    let mut ui = container(1000);
    let s = ui.select("#s").unwrap()[0];
    ui.set_scroll_offset(s, 0.0, 700.0);
    assert_eq!(ui.scroll_offset(s), (0.0, 700.0));
    ui.set_data("h", 500);
    ui.update(400.0, 400.0);
    assert_eq!(ui.scroll_offset(s), (0.0, 300.0), "the new end: 500 - 200");
    ui.set_data("h", 100);
    ui.update(400.0, 400.0);
    assert_eq!(ui.scroll_offset(s), (0.0, 0.0), "the content fits");
    // (longer content again: the offset stays where it is)
    ui.set_data("h", 1000);
    ui.update(400.0, 400.0);
    assert_eq!(ui.scroll_offset(s), (0.0, 0.0));
}

#[test]
fn a_larger_window_brings_the_page_offset_to_the_new_end() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<link rel="preset" href="html"><html><body style="margin:0"><div style="height:2000px"></div></body></html>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 800.0);
    let html = ui.select("html").unwrap()[0];
    ui.set_scroll_offset(html, 0.0, 1100.0);
    assert_eq!(ui.scroll_offset(html), (0.0, 1100.0));
    ui.update(400.0, 1500.0);
    assert_eq!(ui.scroll_offset(html), (0.0, 500.0), "2000 - 1500");
    ui.update(400.0, 2400.0);
    assert_eq!(ui.scroll_offset(html), (0.0, 0.0));
}

#[test]
fn nested_containers_each_come_back_to_their_end() {
    let mut ui = Ui::new();
    ui.set_data("h", 1000);
    let markup = r#"<link rel="preset" href="html"><body style="margin:0"><div id="outer" style="overflow: auto; height: 300px"><div id="inner" style="overflow: auto; height: 200px"><div style={"height: " + h + "px"}></div></div><div style={"height: " + h + "px"}></div></div></body>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    let (outer, inner) = (ui.select("#outer").unwrap()[0], ui.select("#inner").unwrap()[0]);
    ui.set_scroll_offset(inner, 0.0, 800.0);
    ui.set_scroll_offset(outer, 0.0, 900.0);
    assert_eq!((ui.scroll_offset(inner), ui.scroll_offset(outer)), ((0.0, 800.0), (0.0, 900.0)));
    ui.set_data("h", 250);
    ui.update(400.0, 400.0);
    // (inner: 250 - 200; outer: 200 + 250 - 300)
    assert_eq!(ui.scroll_offset(inner), (0.0, 50.0));
    assert_eq!(ui.scroll_offset(outer), (0.0, 150.0));
}

#[test]
fn a_glide_past_the_new_end_stops_at_it() {
    let mut ui = container(3000);
    let s = ui.select("#s").unwrap()[0];
    ui.set_time(0.0);
    assert!(ui.scroll_to(s, ScrollOptions { y: Some(2500.0), behavior: ScrollBehavior::Smooth, ..Default::default() }));
    ui.set_time(0.05);
    ui.update(400.0, 400.0);
    assert!(ui.is_scrolling(), "the glide runs");
    ui.set_data("h", 400);
    ui.update(400.0, 400.0);
    assert!(ui.scroll_offset(s).1 <= 200.0, "at most the new end: {:?}", ui.scroll_offset(s));
    for i in 2..40 {
        ui.set_time(i as f64 * 0.05);
        ui.update(400.0, 400.0);
    }
    assert_eq!(ui.scroll_offset(s), (0.0, 200.0), "the glide stopped at the new end");
    assert!(!ui.is_scrolling());
}
