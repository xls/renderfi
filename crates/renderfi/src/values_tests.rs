//! CSS values in a whole UI: the viewport and line height units, the math
//! functions (also with percentages that wait for layout), `env()` and
//! what a change of it styles again, `@media (min-resolution)`, and
//! `@container style()` and nested `@container` blocks.

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", css).unwrap_or_else(|e| panic!("{e:?}"));
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn size(ui: &Ui, id: &str) -> (f32, f32) {
    let r = rect(ui, id);
    (r.2, r.3)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn viewport_and_line_height_units() {
    let css = "
        box { flex-direction: column; align-items: flex-start }
        #a { width: 50dvw; height: 10svh }
        #b { width: 25lvw; height: 10dvb }
        #c { width: 10vi; height: 10dvmin }
        #d { font-size: 20px; line-height: 1.5; width: 2lh; height: 1rlh }
        #e { font-size: 10px; width: 2cap; height: 3ic }";
    let ui = page(css, r#"<box><box id="a"/><box id="b"/><box id="c"/><box id="d"/><box id="e"/></box>"#);
    assert_eq!(size(&ui, "a"), (200.0, 30.0));
    assert_eq!(size(&ui, "b"), (100.0, 30.0));
    assert_eq!(size(&ui, "c"), (40.0, 30.0));
    // `rlh`: the root's line height (13px * 1.25)
    let root = ui.layout(ui.context().root().unwrap()).unwrap().style.text;
    assert_eq!(size(&ui, "d"), (60.0, root.font_size * root.line_height));
    // `cap`: the capital height of the font (Noto Sans: 0.714 em); `ic`:
    // one em, as the font has no "水"
    let (w, h) = size(&ui, "e");
    assert!((w - 14.28).abs() < 0.01 && h == 30.0, "{w} x {h}");
}

#[test]
fn a_new_window_size_moves_the_dynamic_viewport_units() {
    let mut ui = page("#a { width: 10dvw; height: 10lvh }", r#"<box><box id="a"/></box>"#);
    assert_eq!(size(&ui, "a"), (40.0, 30.0));
    ui.update(800.0, 600.0);
    assert_eq!(size(&ui, "a"), (80.0, 60.0));
}

#[test]
fn a_new_root_line_height_moves_rlh() {
    let mut ui = page("#a { width: 2rlh; height: 1px }", r#"<box id="root"><box><box><box id="a"/></box></box></box>"#);
    let root = ui.find("root").unwrap();
    ui.set(root, "line-height", "20px").unwrap();
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (40.0, 1.0));
}

#[test]
fn math_functions_in_lengths_and_numbers() {
    let css = "
        box { flex-direction: column; align-items: flex-start }
        #a { width: round(33.3%, 10px); height: mod(25px, 7px) }
        #b { width: hypot(30px, 40px); height: calc(sin(30deg) * 20px) }
        #c { width: calc(100% - round(up, 15.5px, 10px)); height: abs(-3px) }
        #d { width: clamp(10px, calc(sign(50% - 100px) * 30px + 40px), 100px); height: calc(pow(2, 3) * 1px) }
        #e { width: calc(infinity * 1px); max-width: 50px; height: rem(-10px, 3px); min-height: 1px }
        #f { opacity: calc(cos(60deg)); width: 1px; height: 1px }
        #g { width: max(env(safe-area-inset-left, 1px), 12px); height: calc(log(e) * 5px) }";
    let ui = page(css, r#"<box><box id="a"/><box id="b"/><box id="c"/><box id="d"/><box id="e"/><box id="f"/><box id="g"/></box>"#);
    // 33.3% of 400 is 133.2: to the nearest 10 px
    assert_eq!(size(&ui, "a"), (130.0, 4.0));
    let b = size(&ui, "b");
    assert!(b.0 == 50.0 && close(b.1, 10.0), "{b:?}");
    assert_eq!(size(&ui, "c"), (380.0, 3.0));
    // 50% of 400 is more than 100px: sign is 1
    assert_eq!(size(&ui, "d"), (70.0, 8.0));
    assert_eq!(size(&ui, "e"), (50.0, 1.0));
    assert!(close(ui.layout(ui.find("f").unwrap()).unwrap().style.paint.opacity, 0.5));
    let g = size(&ui, "g");
    assert!(g.0 == 12.0 && close(g.1, 5.0), "{g:?}");
}

#[test]
fn a_percentage_inside_a_function_follows_the_parent() {
    let mut ui = page("#p { width: 50% } #a { width: round(down, 30%, 25px); height: 1px }", r#"<box><box id="p"><box id="a"/></box></box>"#);
    // 30% of 200 is 60: down to 50
    assert_eq!(size(&ui, "a").0, 50.0);
    ui.update(600.0, H);
    // 30% of 300 is 90: down to 75
    assert_eq!(size(&ui, "a").0, 75.0);
}

#[test]
fn math_functions_in_transforms() {
    let ui = page("#a { width: 10px; height: 10px; transform: rotate(calc(asin(1) / 2)) scale(calc(1 / 2)) } #b { rotate: atan2(1, 1); width: 10px; height: 10px }", r#"<box><box id="a"/><box id="b"/></box>"#);
    let t = ui.layout(ui.find("a").unwrap()).unwrap().style.paint.transform_list();
    let style::TransformFn::Rotate(deg) = t.0[0] else { panic!("{t:?}") };
    assert!(close(deg, 45.0));
    assert_eq!(t.0[1], style::TransformFn::Scale(0.5, 0.5));
}

#[test]
fn env_reads_the_insets_and_a_change_styles_only_its_nodes() {
    let css = "
        #top { padding-top: env(safe-area-inset-top); height: 10px }
        #side { width: calc(100px - env(safe-area-inset-left, 50px) - env(safe-area-inset-right)); height: 10px }
        #bar { height: env(titlebar-area-height, 33px); width: env(titlebar-area-width, 100%) }
        .plain { height: 5px }";
    let plain: String = (0..20).map(|_| r#"<box class="plain"/>"#).collect();
    let mut ui = page(css, &format!(r#"<box style="flex-direction: column"><box id="top"/><box id="side"/><box id="bar"/>{plain}</box>"#));
    // a desktop window: 0, and no title bar area (the fallback)
    assert_eq!(size(&ui, "top"), (W, 10.0));
    assert_eq!(size(&ui, "side").0, 100.0);
    assert_eq!(size(&ui, "bar"), (W, 33.0));
    ui.set_css_env(CssEnv { safe_area: [20.0, 5.0, 0.0, 10.0], titlebar_area: None, ..CssEnv::default() });
    ui.update(W, H);
    // (border-box: the padding fills the 10px and more)
    assert_eq!(size(&ui, "top"), (W, 20.0));
    assert_eq!(size(&ui, "side").0, 85.0);
    // only the three nodes that read env() got a new style
    assert_eq!(ui.stats().styled, 3, "{:?}", ui.stats());
    ui.set_css_env(CssEnv { safe_area: [20.0, 5.0, 0.0, 10.0], titlebar_area: Some([80.0, 0.0, 240.0, 28.0]), ..CssEnv::default() });
    ui.update(W, H);
    assert_eq!(size(&ui, "bar"), (240.0, 28.0));
    // the same values again: nothing to do
    ui.set_css_env(CssEnv { safe_area: [20.0, 5.0, 0.0, 10.0], titlebar_area: Some([80.0, 0.0, 240.0, 28.0]), ..CssEnv::default() });
    ui.update(W, H);
    assert_eq!(ui.stats().styled, 0);
}

#[test]
fn env_in_a_shared_style() {
    // alike nodes share one computed style: a new env() value reaches them all
    let css = ".row { height: calc(env(safe-area-inset-bottom) + 2px) }";
    let rows: String = (0..5).map(|i| format!(r#"<box class="row" id="r{i}"/>"#)).collect();
    let mut ui = page(css, &format!(r#"<box style="flex-direction: column">{rows}</box>"#));
    assert_eq!(size(&ui, "r4").1, 2.0);
    ui.set_css_env(CssEnv { safe_area: [0.0, 0.0, 8.0, 0.0], titlebar_area: None, ..CssEnv::default() });
    ui.update(W, H);
    for i in 0..5 {
        assert_eq!(size(&ui, &format!("r{i}")).1, 10.0);
    }
}

#[test]
fn media_resolution_follows_the_pixel_scale() {
    let css = "
        #a { width: 10px; height: 10px }
        @media (min-resolution: 2dppx) { #a { width: 20px } }
        @media (-webkit-max-device-pixel-ratio: 1) { #a { height: 30px } }";
    let mut ui = page(css, r#"<box><box id="a"/></box>"#);
    assert_eq!(size(&ui, "a"), (10.0, 30.0));
    ui.set_pixel_scale(2.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (20.0, 10.0));
    ui.set_pixel_scale(1.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (10.0, 30.0));
}

#[test]
fn container_style_queries() {
    let css = "
        .card { --theme: dark; --size: big }
        .card.light { --theme: light }
        .card.spaced { --theme:  dark  }
        .c { width: 10px; height: 10px }
        @container style(--theme: dark) { .c { width: 20px } }
        @container style(--size) and (not style(--theme: light)) { .c { height: 20px } }
        @container style(--missing) { .c { width: 99px } }";
    let mut ui = page(css, r#"<box><box class="card" id="card"><box class="c" id="a"/></box><box><box class="c" id="b"/></box></box>"#);
    assert_eq!(size(&ui, "a"), (20.0, 20.0));
    assert_eq!(size(&ui, "b"), (10.0, 10.0));
    // a new value of the property: the rules follow
    let card = ui.find("card").unwrap();
    ui.add_class(card, "light").unwrap();
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (10.0, 10.0));
    ui.set_class(card, "light", false).unwrap();
    ui.add_class(card, "spaced").unwrap();
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (20.0, 20.0));
}

#[test]
fn scroll_state_queries_follow_the_direction_of_the_last_scroll() {
    // a page that scrolls, with a bar inside it that shrinks while the
    // user scrolls down and grows back when they scroll up (a tab bar of
    // iOS 26); the hint shows while there is more below
    let css = "
        .page { container-type: scroll-state; height: 100px; overflow: auto }
        .long { height: 1000px; flex-shrink: 0 }
        .bar { width: 100px; height: 40px; flex-shrink: 0 }
        .hint { width: 10px; height: 10px; flex-shrink: 0 }
        @container scroll-state(scrolled: bottom) { .bar { width: 50px } }
        @container scroll-state(scrolled: none) { .bar { height: 44px } }
        @container not scroll-state(scrollable: bottom) { .hint { width: 0px } }
        @container scroll-state(scrolled) { .other { width: 1px } }";
    let mut ui = page(css, r#"<box><box class="page" id="page"><box class="bar" id="bar"/><box class="hint" id="hint"/><box class="long"/></box><box class="bar" id="out"/></box>"#);
    // no scroll yet
    assert_eq!(size(&ui, "bar"), (100.0, 44.0));
    assert_eq!(size(&ui, "hint"), (10.0, 10.0));
    let page_node = ui.find("page").unwrap();
    ui.set_scroll_offset(page_node, 0.0, 200.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "bar"), (50.0, 40.0), "scrolled down: the bar shrinks");
    // a node outside the container has no scroll-state container
    assert_eq!(size(&ui, "out"), (100.0, 40.0));
    // more of the same direction changes nothing
    ui.set_scroll_offset(page_node, 0.0, 300.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "bar"), (50.0, 40.0));
    // up: it grows back
    ui.set_scroll_offset(page_node, 0.0, 250.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "bar"), (100.0, 40.0), "scrolled up: the bar is whole again");
    // at the end it cannot scroll further down
    ui.set_scroll_offset(page_node, 0.0, 10_000.0);
    ui.update(W, H);
    assert_eq!(size(&ui, "hint"), (0.0, 10.0), "at the end nothing is below");
    assert_eq!(size(&ui, "bar"), (50.0, 40.0));
}

#[test]
fn a_style_query_reads_the_parent_or_the_named_container() {
    let css = "
        .outer { container: shell / inline-size; --mode: wide }
        .mid { --mode: narrow }
        .c { width: 10px; height: 10px }
        @container shell style(--mode: wide) { .c { width: 30px } }
        @container style(--mode: narrow) { .c { height: 30px } }";
    let ui = page(css, r#"<box><box class="outer"><box class="mid"><box class="c" id="a"/></box></box></box>"#);
    assert_eq!(size(&ui, "a"), (30.0, 30.0));
}

#[test]
fn container_inside_container() {
    let css = "
        .outer { container: outer / inline-size; width: 300px }
        .inner { container-type: inline-size; width: 100px }
        .c { width: 10px; height: 10px }
        @container outer (min-width: 250px) {
            @container (max-width: 150px) { .c { width: 40px } }
            @container (min-width: 200px) { .c { height: 40px } }
        }";
    let mut ui = page(css, r#"<box><box class="outer" id="o"><box class="inner"><box class="c" id="a"/></box></box></box>"#);
    assert_eq!(size(&ui, "a"), (40.0, 10.0));
    // the outer one no longer fits: neither holds
    let o = ui.find("o").unwrap();
    ui.set_style(o, "width: 200px").unwrap();
    ui.update(W, H);
    ui.update(W, H);
    assert_eq!(size(&ui, "a"), (10.0, 10.0));
}

/// A new window size styles only the nodes whose styles read it (`vh`,
/// `vw`, and what inherits from them), not every node: `height: 100vh` on
/// the root of a page is in nearly every web app. The result is the one
/// of a UI made new at that size.
#[test]
fn a_resize_styles_only_the_nodes_with_viewport_units() {
    let css = "
        #app { width: 100vw; height: 100vh; flex-direction: column }
        .row { height: 4; width: 100% }
        #half { width: 50vw; height: 10 }
        #big { font-size: 5vw }
        #var { --w: 25vw }
        #uses { width: var(--w); height: 10 }
        #cq { width: 10cqw; height: 10 }
        #mix { width: calc(10vw + 20px); height: 1vmin }
        @keyframes grow { from { width: 10vw } to { width: 10vw } }
        #moving { height: 10; animation: grow 1s infinite }
    ";
    let rows: String = (0..40).map(|i| format!(r#"<box class="row"><text>row {i}</text></box>"#)).collect();
    let markup = format!(
        r#"<box id="app">{rows}<box id="half"/><box id="big"><text id="inherits">A</text></box><box id="var"><box id="uses"/></box><box id="cq"/><box id="mix"/><box id="moving"/></box>"#
    );
    let mut ui = page(css, &markup);
    ui.set_time(0.0);
    ui.update(W, H);
    let nodes = ui.context().tree().iter().count();
    assert!(nodes > 80);
    for (w, h) in [(W + 1.0, H), (W + 1.0, H + 7.0), (W - 60.0, H - 20.0), (W, H)] {
        let stats = ui.update(w, h);
        // the app, the six nodes with such units and the text that inherits a size
        assert!(stats.styled <= 10, "{w} x {h}: {} of {nodes} nodes were styled", stats.styled);
        let mut fresh = page(css, &markup);
        fresh.set_time(0.0);
        fresh.update(w, h);
        assert_eq!(ui.dump_tree(), fresh.dump_tree(), "{w} x {h}");
        let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() < 0.01, "{what} at {w} x {h}: {a}, not {b}");
        near(size(&ui, "half").0, w / 2.0, "50vw");
        near(size(&ui, "uses").0, w / 4.0, "var(--w)");
        near(size(&ui, "cq").0, w / 10.0, "10cqw");
        near(size(&ui, "mix").0, w / 10.0 + 20.0, "calc(10vw + 20px)");
        near(size(&ui, "mix").1, w.min(h) / 100.0, "1vmin");
        near(ui.layout(ui.find("inherits").unwrap()).unwrap().style.text.font_size, w / 20.0, "the inherited font size");
    }
    // a node that stops using the unit is not styled by the next resize
    let half = ui.find("half").unwrap();
    ui.set(half, "width", "30px").unwrap();
    ui.update(W, H);
    let before = ui.update(W + 3.0, H).styled;
    assert_eq!(size(&ui, "half").0, 30.0);
    assert!(before <= 9, "{before} nodes styled");
}
