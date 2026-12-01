//! Blocks and boxes among the pieces of a line on a page of the HTML
//! preset.
//!
//! - A block-level child (by the display the page gives it) in a bare
//!   `<show>` or `<repeat>` among inline content breaks out of the line,
//!   as a block in an inline does in CSS: it stands on a line of its own
//!   and its `auto` margins place it (gap 150).
//! - The box of an inline span holds the atomic inline boxes in it (an
//!   svg, an img, an inline-block) at its start, in its middle and at its
//!   end; the text before it does not get their room (gap 151).
//!
//! The numbers are Chromium's where they do not depend on the font.

use crate::*;

fn load(src: &str, w: f32, h: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(w, h);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}\n{}", ui.dump_tree()))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

const HEAD: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 16px sans-serif"><style>
.box { width: 300px }
.r { display: block; width: fit-content; margin: 0 auto 24px; padding: 2px 8px }
.end { display: block; width: 100px; margin-left: auto }
.start { display: block; width: 100px; margin-right: auto }
.wide { display: block; margin: 0 auto }
.blk { display: block }
.inl { display: inline }
</style>"#;

/// The centred fit-content span of the probe, in a bare show among blocks,
/// among text and as the rows of a repeat: in the middle of the 300 px box
/// on a line of its own, as the same span written out and as a div.
#[test]
fn a_block_span_in_a_show_is_a_block_of_its_own() {
    let src = format!(
        "{HEAD}<div class=\"box\" id=\"a\"><h2 id=\"h\" style=\"margin: 0\">Name</h2><show when={{true}}><span id=\"r1\" class=\"r\">Epic charm</span></show><ol id=\"l\" style=\"margin: 0; height: 40px\"></ol></div>\
         <div class=\"box\" id=\"b\">before <show when={{true}}><span id=\"r2\" class=\"r\">Epic charm</span></show> after</div>\
         <div class=\"box\" id=\"c\">before <span id=\"r3\" class=\"r\">Epic charm</span> after</div>\
         <div class=\"box\" id=\"d\">before <repeat each={{rows}}><span class=\"r row\">{{item.t}}</span></repeat> after</div>\
         <div class=\"box\" id=\"e\">before <show when={{true}}><div id=\"r5\" class=\"r\">Epic charm</div></show> after</div>\
         <div class=\"box\"><show when={{true}}><span id=\"s1\" class=\"end\">x</span><span id=\"s2\" class=\"start\">y</span><span id=\"s3\" class=\"wide\">z</span></show></div></body>"
    );
    let mut ui = Ui::with_threads(1);
    ui.set_list("rows", vec![Row::new("a").with("t", "Epic charm"), Row::new("b").with("t", "Epic charm")]);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 800.0);
    eprintln!("{}", ui.dump_tree());
    let (h, r1, l) = (rect(&ui, "h"), rect(&ui, "r1"), rect(&ui, "l"));
    assert!(near(r1.0 + r1.2 / 2.0, 150.0), "{r1:?}");
    assert!(r1.2 < 120.0, "fit-content: {r1:?}");
    assert!(near(r1.1, h.1 + h.3), "right under the heading: {r1:?} {h:?}");
    assert!(near(l.1, r1.1 + r1.3 + 24.0), "the list 24 px under it: {l:?} {r1:?}");
    for id in ["r2", "r3", "r5"] {
        let r = rect(&ui, id);
        assert!(near(r.0 + r.2 / 2.0, 150.0), "#{id} {r:?}");
        assert!(near(r.2, r1.2), "#{id} {r:?} {r1:?}");
    }
    let (r2, r3, r5) = (rect(&ui, "r2"), rect(&ui, "r3"), rect(&ui, "r5"));
    assert!(near(r2.1 - rect(&ui, "b").1, r3.1 - rect(&ui, "c").1), "{r2:?} {r3:?}");
    assert!(near(r5.1 - rect(&ui, "e").1, r3.1 - rect(&ui, "c").1), "{r5:?} {r3:?}");
    let rows = ui.select(".row").unwrap();
    assert_eq!(rows.len(), 2);
    for n in rows {
        let r = ui.layout(n).unwrap().rect;
        assert!(near(r.x + r.width / 2.0, 150.0), "row {r:?}");
    }
    // margin-left: auto at the end, margin-right: auto at the start, width auto as wide as the box
    let (s1, s2, s3) = (rect(&ui, "s1"), rect(&ui, "s2"), rect(&ui, "s3"));
    assert!(near(s1.0, 200.0) && near(s1.2, 100.0), "{s1:?}");
    assert!(near(s2.0, 0.0) && near(s2.2, 100.0), "{s2:?}");
    assert!(near(s3.0, 0.0) && near(s3.2, 300.0), "{s3:?}");
}

const TOGGLE: &str = r#"<div class="box" id="t">before <show when={on}><span id="k" class={cls}>Epic charm</span></show> after <repeat each={rows}><span class={item.c}>{item.t}</span></repeat> end</div></body>"#;

fn toggle_data(ui: &mut Ui, on: bool, cls: &str, rows: &[&str]) {
    ui.set_data("on", on);
    ui.set_data("cls", cls);
    ui.set_list("rows", rows.iter().enumerate().map(|(i, c)| Row::new(i.to_string()).with("c", *c).with("t", "row")).collect());
}

/// The display of a show's child changes while the page runs (its class:
/// a block, inline, a centred block), and the rows of a repeat turn into
/// blocks and back: the line follows each time, as a new build of the
/// page does.
#[test]
fn the_line_follows_the_display_of_a_show_child() {
    let src = format!("{HEAD}{TOGGLE}");
    let steps: &[(bool, &str, &[&str])] = &[(true, "inl", &["inl"]), (true, "r", &["blk", "inl"]), (true, "blk", &["r", "r"]), (false, "r", &[]), (true, "r", &["inl", "blk", "r"]), (true, "inl", &["inl"])];
    let mut ui = Ui::with_threads(1);
    toggle_data(&mut ui, steps[0].0, steps[0].1, steps[0].2);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 600.0);
    for (k, &(on, cls, rows)) in steps.iter().enumerate() {
        toggle_data(&mut ui, on, cls, rows);
        ui.update(400.0, 600.0);
        let mut fresh = Ui::with_threads(1);
        toggle_data(&mut fresh, on, cls, rows);
        let root = fresh.load_markup(&src).unwrap();
        fresh.set_root(root).unwrap();
        fresh.update(400.0, 600.0);
        assert_eq!(ui.dump_tree(), fresh.dump_tree(), "step {k}");
        let t = rect(&ui, "t");
        if on {
            let r = rect(&ui, "k");
            match cls {
                "r" => assert!(near(r.0 + r.2 / 2.0, 150.0) && r.1 > t.1 + 10.0, "step {k}: a centred block {r:?}"),
                "blk" => assert!(near(r.0, 0.0) && near(r.2, 300.0) && r.1 > t.1 + 10.0, "step {k}: a block {r:?}"),
                _ => assert!(near(r.1, t.1) && r.0 > 20.0, "step {k}: in the line {r:?}"),
            }
        }
    }
}

const SVG: &str = r##"<svg width="12" height="12" viewBox="0 0 12 12"><rect width="12" height="12" fill="#fff"/></svg>"##;

/// litty's crowd count (gap 151): an svg, an img and an inline-block at
/// the start, in the middle and at the end of a span are in its box, and
/// the text before the span does not get their room. Chromium: the span
/// with the svg first is 45.4 wide at x 23.25 (the svg 12, its margin 4,
/// the words), its words alone 29.4.
#[test]
fn a_span_holds_the_boxes_at_its_start_middle_and_end() {
    let src = format!(
        r#"<link rel="preset" href="html"><body style="margin: 0; font: 700 11px sans-serif"><style>
.c > svg, .c > img, .c > .ib {{ margin-right: 4px; vertical-align: -.14em }}
.ib {{ display: inline-block; width: 10px; height: 10px }}
img {{ width: 12px; height: 12px }}
</style>
<div><span id="p0">S7</span><span id="d"> · <span id="c" class="c">{SVG}12.8K</span></span></div>
<div><span id="p1">S7 · </span><span id="m" class="c">12.8K{SVG}12.8K</span> x</div>
<div><span id="p2">S7 · </span><span id="e" class="c">12.8K{SVG}</span> x</div>
<div><span id="p3">S7 · </span><span id="i" class="c"><img src="none.png">12.8K</span> x</div>
<div><span id="p4">S7 · </span><span id="b" class="c"><span class="ib"></span>12.8K</span> x</div>
<div><span id="p5">S7 · </span><span id="o" class="c">{SVG}</span> x</div>
<div><span id="ref">12.8K</span><span id="pre">S7 · </span>x</div>
</body>"#
    );
    let ui = load(&src, 300.0, 300.0);
    let (word, pre) = (rect(&ui, "ref").2, rect(&ui, "pre").2);
    let (d, c) = (rect(&ui, "d"), rect(&ui, "c"));
    assert!(near(c.2, word + 16.0), "the svg, its margin and the words: {c:?} {word}\n{}", ui.dump_tree());
    assert!(near(c.0 + c.2, d.0 + d.2), "{c:?} {d:?}");
    // (the text before it, " · ", ends where the span starts)
    assert!(near(rect(&ui, "p0").2 + d.2 - c.2, pre), "{d:?} {c:?} {pre}");
    for (id, before, want) in [("m", "p1", 2.0 * word + 16.0), ("e", "p2", word + 16.0), ("i", "p3", word + 16.0), ("b", "p4", word + 14.0), ("o", "p5", 16.0)] {
        let (r, p) = (rect(&ui, id), rect(&ui, before));
        assert!(near(r.2, want), "#{id} {r:?} want {want}\n{}", ui.dump_tree());
        assert!(near(r.0, p.0 + p.2), "#{id} starts where #{before} ends: {r:?} {p:?}");
    }
}

/// A point on an svg in a link, or in the svg's margin, is on the link.
#[test]
fn a_point_on_a_box_in_a_link_hits_the_link() {
    let src = format!(r#"<link rel="preset" href="html"><body style="margin: 0; font: 700 11px sans-serif"><style>svg {{ margin-right: 4px }}</style><div>S7 · <a id="a" href="x" on-click="go">{SVG}12.8K</a> x</div></body>"#);
    let ui = load(&src, 300.0, 100.0);
    let a = ui.find("a").unwrap();
    let r = rect(&ui, "a");
    let inside = |x: f32, y: f32| {
        let mut at = ui.node_at(x, y);
        while let Some(n) = at {
            if n == a {
                return true;
            }
            at = ui.context().node(n).and_then(|n| n.parent);
        }
        false
    };
    let y = r.1 + r.3 / 2.0;
    assert!(inside(r.0 + 6.0, y), "on the svg {r:?}");
    assert!(inside(r.0 + 14.0, y), "in the svg's margin {r:?}");
    assert!(inside(r.0 + 20.0, y), "on the words {r:?}");
    assert!(!inside(r.0 - 3.0, y), "before the link {r:?}");
}

/// An absolute box with no insets in a block sits at its static position:
/// after the in-flow boxes before it and their margins, not at the top of
/// the block (Chromium: #x and #y at 20, #z at 36).
#[test]
fn an_absolute_box_after_blocks_sits_after_them() {
    let ui = load(
        r#"<link rel="preset" href="html"><body style="margin: 0; font: 16px sans-serif">
<div><p style="margin: 0; height: 20px"></p><span id="x" style="position: absolute">x</span></div>
<div id="b"><div style="height: 20px"></div><div id="y" style="position: absolute">y</div></div>
<div id="c" style="padding-top: 1px"><p style="margin: 0 0 15px; height: 20px"></p><div id="z" style="position: absolute">z</div><div style="height: 5px"></div></div>
</body>"#,
        300.0,
        300.0,
    );
    assert_eq!(rect(&ui, "x").1, 20.0);
    assert_eq!(rect(&ui, "y").1, rect(&ui, "b").1 + 20.0);
    assert_eq!(rect(&ui, "z").1, rect(&ui, "c").1 + 36.0);
}
