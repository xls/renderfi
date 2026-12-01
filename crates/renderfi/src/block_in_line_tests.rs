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

