//! Gap 560: a box with `overflow` clips only the boxes whose containing
//! block chain it is on. The web probes 560-*.rfml check the pictures;
//! these check that the rule holds when it changes (a style, a scroll
//! offset) and in every walk that uses the clips.

use crate::*;

const CSS: &str = ".cb { position: relative } .rel { position: relative } .fade { opacity: 0.5 } .hidden { overflow: hidden }";

/// A web page: `#row` (the containing block, 400 x 80) holds `#clip`
/// (100 x 40 at x 100, `overflow: hidden`) and `#clip` holds `#esc`, an
/// absolute box at 10 10 (30 x 30) of `#row`: all of it outside `#clip`.
fn page(inner: &str) -> Ui {
    let markup = format!(
        r#"<link rel="preset" href="html"><body style="margin: 0"><div id="row" class="cb" style="height: 80px"><div id="clip" class="hidden" style="margin-left: 100px; width: 100px; height: 40px">{inner}</div></div><div id="after" style="height: 400px"></div></body>"#
    );
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", CSS).unwrap();
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui
}

const ESC: &str = r#"<div id="esc" style="position: absolute; left: 10px; top: 10px; width: 30px; height: 30px; background: #f00"></div>"#;

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no node '{name}'"))
}

/// Is the node, or a node inside it, under (x, y) for a press?
fn hits(ui: &Ui, x: f32, y: f32, name: &str) -> bool {
    let want = id(ui, name);
    let mut at = ui.hit_test(x, y);
    while let Some(n) = at {
        if n == want {
            return true;
        }
        at = ui.ctx.node(n).and_then(|n| n.parent);
    }
    false
}

/// Does the display list draw a box at (x, y)-(x + w, y + h), and is it
/// inside every clip around it?
fn drawn(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) -> bool {
    use rf_render::Cmd;
    let list = ui.display_list().flatten();
    let mut clips: Vec<Rect> = Vec::new();
    for c in &list.cmds {
        match c {
            Cmd::PushClip { rect, .. } => clips.push(*rect),
            Cmd::PopClip => {
                clips.pop();
            }
            Cmd::Rect { rect, .. } if (rect.x - x).abs() < 0.5 && (rect.y - y).abs() < 0.5 && (rect.width - w).abs() < 0.5 && (rect.height - h).abs() < 0.5 => {
                return clips.iter().all(|c| c.x <= x + 0.5 && c.y <= y + 0.5 && c.x + c.width >= x + w - 0.5 && c.y + c.height >= y + h - 0.5);
            }
            _ => {}
        }
    }
    false
}

/// A box whose containing block is above the clipping box shows and is
/// hit; when the clipping box becomes the containing block (a class), it
/// is placed and clipped there, and when it is not any more, it shows
/// outside again. The ink and
/// the pruned hit test agree with the full ones throughout.
#[test]
fn the_clip_follows_the_containing_block_when_it_changes() {
    let mut ui = page(ESC);
    assert!(drawn(&mut ui, 10.0, 10.0, 30.0, 30.0), "the box escapes the clip");
    assert!(hits(&ui, 25.0, 25.0, "esc"));
    crate::kept_tests::ink_check(&mut ui, "escaped");
    let clip = id(&ui, "clip");
    ui.set(clip, "class", "hidden rel").unwrap();
    ui.update(400.0, 300.0);
    // (placed against `#clip` now, inside it)
    assert!(ui.frame.escapes.is_empty());
    assert!(drawn(&mut ui, 110.0, 10.0, 30.0, 30.0));
    assert!(hits(&ui, 125.0, 25.0, "esc") && !hits(&ui, 25.0, 25.0, "esc"));
    crate::kept_tests::ink_check(&mut ui, "clipped");
    ui.set(clip, "class", "hidden").unwrap();
    ui.update(400.0, 300.0);
    assert!(drawn(&mut ui, 10.0, 10.0, 30.0, 30.0), "escapes again");
    assert!(hits(&ui, 25.0, 25.0, "esc"));
    // the box that clips loses its overflow: nothing to escape
    ui.set(clip, "class", "").unwrap();
    ui.update(400.0, 300.0);
    assert!(drawn(&mut ui, 10.0, 10.0, 30.0, 30.0));
    assert!(ui.frame.escapes.is_empty());
    crate::kept_tests::ink_check(&mut ui, "no clip");
}

/// A fade on a box between the containing block and the box: the box
/// still shows outside the clip, and is hit there.
#[test]
fn a_fade_between_does_not_clip() {
    let mut ui = page(&format!(r#"<div class="fade">{ESC}</div>"#));
    assert!(hits(&ui, 25.0, 25.0, "esc"));
    assert!(drawn(&mut ui, 10.0, 10.0, 30.0, 30.0));
}

/// Boxes inside the escaped box: one drawn in tree order, one lifted (a
/// `z-index`) and one lifted for the paint order (an in-flow sibling
/// after it). None of them is clipped by `#clip`.
#[test]
fn the_boxes_inside_an_escaped_box_escape_with_it() {
    let inner = r#"<div id="esc" style="position: absolute; left: 0; top: 0; width: 60px; height: 60px">
        <div id="flow" style="height: 10px; background: #00f"></div>
        <div id="z" style="position: absolute; left: 0; top: 20px; width: 10px; height: 10px; z-index: 2; background: #0f0"></div>
        <div id="auto" style="position: absolute; left: 20px; top: 20px; width: 10px; height: 10px; background: #0ff"></div>
        <div style="height: 5px"></div>
    </div>"#;
    let mut ui = page(inner);
    assert!(hits(&ui, 5.0, 5.0, "flow"));
    assert!(hits(&ui, 5.0, 25.0, "z"));
    assert!(hits(&ui, 25.0, 25.0, "auto"));
    for n in ["z", "auto"] {
        let skips = ui.frame.clip_skips(&ui.ctx, id(&ui, n));
        assert_eq!(skips, &[id(&ui, "clip")], "{n}");
    }
    assert!(drawn(&mut ui, 0.0, 20.0, 10.0, 10.0));
    assert!(drawn(&mut ui, 20.0, 20.0, 10.0, 10.0));
    crate::kept_tests::ink_check(&mut ui, "inside");
}

/// In a scroll container whose containing block is outside it: the box
/// does not move when the container scrolls, the culling of the display
/// list does not leave it out when the container is far, and
/// `screen_rect` and `unseen` agree.
#[test]
fn an_escaped_box_does_not_scroll_with_the_box_it_escapes() {
    let markup = r#"<link rel="preset" href="html"><body style="margin: 0">
        <div id="row" style="position: relative; height: 300px">
            <div id="sc" style="overflow: auto; margin-left: 100px; width: 100px; height: 60px">
                <div style="height: 2000px"></div>
                <div id="esc" style="position: absolute; left: 10px; top: 10px; width: 30px; height: 30px; background: #f00"></div>
            </div>
        </div></body>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (sc, esc) = (id(&ui, "sc"), id(&ui, "esc"));
    for y in [0.0, 500.0, 1940.0] {
        ui.set_scroll_offset(sc, 0.0, y);
        ui.update(400.0, 300.0);
        assert_eq!(ui.scroll_offset(sc).1, y);
        let r = ui.screen_rect(esc).unwrap();
        assert_eq!((r.x, r.y), (10.0, 10.0), "scrolled {y}");
        assert!(drawn(&mut ui, 10.0, 10.0, 30.0, 30.0), "scrolled {y}");
        assert!(hits(&ui, 25.0, 25.0, "esc"), "scrolled {y}");
        assert!(!ui.frame.unseen(&ui.ctx, &ui.input.scroll, esc), "scrolled {y}");
        crate::kept_tests::ink_check(&mut ui, "scrolled");
    }
    // (the scroll size is the in-flow content's)
    assert_eq!(ui.layout(sc).unwrap().content_size, (100.0, 2000.0));
}

/// An intersection observer sees the escaped box whole where it is
/// drawn: outside the box that clips, also while that box scrolls far.
#[test]
fn an_observer_sees_the_escaped_box_where_it_is_drawn() {
    let markup = r#"<link rel="preset" href="html"><body style="margin: 0">
        <div style="position: relative; height: 300px">
            <div id="sc" style="overflow: auto; margin-left: 100px; width: 100px; height: 60px">
                <div style="height: 2000px"></div>
                <div id="esc" style="position: absolute; left: 10px; top: 10px; width: 30px; height: 30px"></div>
            </div>
        </div></body>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (sc, esc) = (id(&ui, "sc"), id(&ui, "esc"));
    let obs = ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, thresholds: &[0.0, 1.0], ..Default::default() }).unwrap();
    ui.observe(obs, esc).unwrap();
    ui.update(400.0, 300.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 1);
    assert!(e[0].is_intersecting && e[0].ratio == 1.0, "{:?}", e[0]);
    assert_eq!(e[0].intersection_rect, Rect::new(10.0, 10.0, 30.0, 30.0));
    for y in [500.0, 1940.0] {
        ui.set_scroll_offset(sc, 0.0, y);
        ui.update(400.0, 300.0);
        assert!(ui.take_observer_entries().is_empty(), "scrolled {y}: nothing changed for the box");
    }
}

/// In renderfi markup every box is the containing block of the absolute
/// boxes in it: nothing escapes.
#[test]
fn in_renderfi_markup_the_parent_clips() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="width: 400; height: 300"><box style="margin-left: 100; width: 100; height: 40; overflow: hidden"><box id="esc" style="position: absolute; left: -90; top: 10; width: 30; height: 30; background-color: #ff0000"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.frame.escapes.is_empty() && ui.frame.lift_skips.is_empty());
    assert!(!hits(&ui, 25.0, 25.0, "esc"));
}

/// Boxes with a `z-index` that escape a clip to a place far off the page
/// cost a frame nothing: the display list leaves them out by their own
/// ink, a chunk of them at a time (`chunk_far`, `lifted_far`), and the
/// hit test does not walk to them. Before, each was painted in every
/// repaint and visited by every hit test (the hidden work guard: 120 such
/// boxes, 466 nodes painted in a frame became 6,706).
#[test]
fn boxes_that_escape_a_clip_far_off_the_page_cost_nothing() {
    let run = |n: usize| -> (usize, usize, usize) {
        let far: String = (0..n).map(|i| format!(r#"<div style="position: absolute; z-index: 2; left: {}px; top: 10px; width: 30px; height: 30px; background: #00f"></div>"#, -7000 - 40 * i as i32)).collect();
        let mut ui = page(&format!(r#"<div id="near" style="position: absolute; z-index: 2; left: 10px; top: 10px; width: 30px; height: 30px; background: #f00"></div>{far}"#));
        assert_eq!(ui.frame.lift_skips.len(), n + 1, "the boxes escape");
        ui.display_list();
        // a repaint: a change of style in view
        ui.set_class(id(&ui, "after"), "fade", true).unwrap();
        ui.update(400.0, 300.0);
        ui.display_list();
        let painted = ui.stats().painted;
        let commands = ui.display_list().cmds.len();
        ui.frame.hit_visits.set(0);
        assert!(hits(&ui, 25.0, 25.0, "near"));
        assert!(!hits(&ui, 300.0, 25.0, "near"));
        (painted, commands, ui.frame.hit_visits.get())
    };
    let (none, many) = (run(0), run(120));
    println!("a repaint and two hit tests: {none:?} without the boxes far off, {many:?} with 120 (nodes painted, commands, hit test visits)");
    assert_eq!(none, many, "120 boxes far off the page add work to a frame");
}

/// A box with a `z-index` in a `display: none` box is in no list of
/// lifted boxes: no repaint walks toward it. When the box above is shown,
/// it is in its list again.
#[test]
fn lifted_boxes_in_a_hidden_box_are_in_no_list() {
    let run = |n: usize| -> (usize, usize) {
        let rows: String = (0..n).map(|_| r#"<div class="rel" style="height: 20px"><div style="position: absolute; z-index: 1; right: 0; width: 10px; height: 10px; background: #f00"></div></div>"#).collect();
        let mut ui = page(&format!(r#"<div id="none" style="display: none">{rows}</div>"#));
        ui.display_list();
        ui.set_class(id(&ui, "after"), "fade", true).unwrap();
        ui.update(400.0, 300.0);
        ui.display_list();
        let (painted, listed) = (ui.stats().painted, ui.frame.lifted_listed());
        if n > 0 {
            // shown: the boxes are in the lists again
            ui.set_style(id(&ui, "none"), "display: block").unwrap();
            ui.update(400.0, 300.0);
            let shown = ui.frame.lifted_listed();
            assert!(shown >= listed + n, "{n} boxes shown: {shown} in the lists, {listed} before");
        }
        (painted, listed)
    };
    let (none, many) = (run(0), run(120));
    assert_eq!(none.1, many.1, "120 hidden boxes are in no list");
    assert_eq!(none.0, many.0, "a repaint with 120 hidden lifted boxes");
}
