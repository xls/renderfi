//! CSS anchor positioning in a whole UI (anchor_pos.rs): `anchor()`,
//! `anchor-size()`, `position-area`, `anchor-center`, fallbacks and
//! `@position-try`, `position-try-order`, `position-visibility`, the
//! choice of the anchor, and nodes that follow a scrolled anchor.

use crate::*;

const W: f32 = 400.0;
const H: f32 = 300.0;

/// The base of every case: a root of the window's size, an anchor `#a`
/// at (50, 40), 80 x 20.
const BASE: &str = "
    box { padding: 0 }
    #root { width: 400px; height: 300px }
    #a { position: absolute; left: 50px; top: 40px; width: 80px; height: 20px; anchor-name: --a }
    #m { position: absolute; position-anchor: --a; width: 30px; height: 10px }";

fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", &format!("{BASE}\n{css}")).unwrap_or_else(|e| panic!("{e:?}"));
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

/// The anchor and the menu, as children of the root.
fn simple(css: &str) -> Ui {
    page(css, r#"<box id="root"><box id="a"/><box id="m"/></box>"#)
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no {name}"))
}

fn rect(ui: &Ui, name: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(id(ui, name)).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn screen(ui: &Ui, name: &str) -> (f32, f32) {
    let r = ui.screen_rect(id(ui, name)).unwrap();
    (r.x, r.y)
}

fn option(ui: &Ui, name: &str) -> u32 {
    ui.frame.anchor_state(id(ui, name)).map_or(u32::MAX, |a| a.option)
}

#[test]
fn anchor_insets_place_the_node_at_the_anchors_sides() {
    let ui = simple("#m { top: anchor(bottom); left: anchor(left) }");
    assert_eq!(rect(&ui, "m"), (50.0, 60.0, 30.0, 10.0));
    // the far insets measure from the far edge of the containing block
    let ui = simple("#m { bottom: anchor(top); right: anchor(right) }");
    assert_eq!(rect(&ui, "m"), (100.0, 30.0, 30.0, 10.0));
    // center, a percentage, inside and outside
    let ui = simple("#m { left: anchor(center); top: anchor(25%) }");
    assert_eq!(rect(&ui, "m"), (90.0, 45.0, 30.0, 10.0));
    let ui = simple("#m { left: anchor(inside); top: anchor(outside) }");
    assert_eq!(rect(&ui, "m"), (50.0, 60.0, 30.0, 10.0));
    // start and end follow the direction of the containing block
    let ui = simple("#root { direction: rtl } #m { left: anchor(start); top: anchor(end) }");
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (130.0, 60.0));
}

#[test]
fn anchor_in_calc_with_names_and_fallbacks() {
    let ui = simple("#m { top: calc(anchor(--a bottom) + 4px); left: max(anchor(right), 200px) }");
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (200.0, 64.0));
    // no such anchor: the fallback; a side of the other axis: the fallback
    let ui = simple("#m { top: anchor(--nope top, 7px); left: anchor(top, 9px) }");
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (9.0, 7.0));
    // no fallback: the inset is auto (the static place)
    let ui = simple("#m { top: anchor(--nope top); left: 3px }");
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (3.0, 0.0));
}

#[test]
fn anchor_size_sets_sizes_margins_and_insets() {
    let ui = simple("#m { width: anchor-size(width); height: calc(anchor-size(height) * 2); top: 0; left: 0; margin-left: anchor-size(height); min-height: anchor-size(width) }");
    // (the min wins over the height: 80)
    assert_eq!(rect(&ui, "m"), (20.0, 0.0, 80.0, 80.0));
    let ui = simple("#m { width: anchor-size(); max-width: anchor-size(height); top: anchor-size(--a height) }");
    assert_eq!((rect(&ui, "m").1, rect(&ui, "m").2), (20.0, 20.0));
}

#[test]
fn two_insets_stretch_the_box_between_them() {
    let ui = simple("#m { width: auto; left: anchor(left); right: anchor(right); top: anchor(bottom) }");
    assert_eq!(rect(&ui, "m"), (50.0, 60.0, 80.0, 10.0));
}

#[test]
fn position_area_puts_the_box_in_a_cell_and_aligns_it_toward_the_anchor() {
    let ui = simple("#m { position-area: bottom span-right }");
    assert_eq!(rect(&ui, "m"), (50.0, 60.0, 30.0, 10.0));
    // one keyword: the other axis spans all and centers on the anchor
    let ui = simple("#m { position-area: top }");
    assert_eq!(rect(&ui, "m"), (75.0, 30.0, 30.0, 10.0));
    let ui = simple("#m { position-area: left center }");
    assert_eq!(rect(&ui, "m"), (20.0, 45.0, 30.0, 10.0));
    let ui = simple("#m { position-area: span-left bottom }");
    assert_eq!(rect(&ui, "m"), (100.0, 60.0, 30.0, 10.0));
    // the logical keywords, and an inset inside the cell
    let ui = simple("#m { position-area: start end; margin-left: 5px }");
    assert_eq!(rect(&ui, "m"), (135.0, 30.0, 30.0, 10.0));
    // an auto width fits the cell
    let ui = simple("#m { width: auto; height: auto; position-area: bottom right }");
    assert!(rect(&ui, "m").2 <= 270.0);
}

#[test]
fn anchor_center_centers_the_box_on_its_anchor() {
    let ui = simple("#m { justify-self: anchor-center; top: anchor(bottom) }");
    assert_eq!(rect(&ui, "m"), (75.0, 60.0, 30.0, 10.0));
    let ui = simple("#m { align-self: anchor-center; left: anchor(right) }");
    assert_eq!(rect(&ui, "m"), (130.0, 45.0, 30.0, 10.0));
}

#[test]
fn a_box_that_does_not_fit_tries_the_fallbacks_in_order() {
    // near the bottom: below the anchor there are 20 px, the box is 60 high
    let low = "#a { top: 260px } #m { height: 60px; top: anchor(bottom); left: anchor(left) }";
    let ui = simple(&format!("{low} #m {{ position-try-fallbacks: flip-block }}"));
    assert_eq!(rect(&ui, "m"), (50.0, 200.0, 30.0, 60.0));
    assert_eq!(option(&ui, "m"), 1);
    // a rule, then a flip: the first that fits wins
    let ui = simple(&format!("@position-try --far {{ top: anchor(bottom); left: 300px }} {low} #m {{ position-try-fallbacks: --far, flip-block flip-inline }}"));
    assert_eq!(option(&ui, "m"), 2);
    // a position-area value in the list
    let ui = simple("#a { top: 260px } #m { height: 60px; position-area: bottom; position-try-fallbacks: top }");
    assert_eq!(rect(&ui, "m"), (75.0, 200.0, 30.0, 60.0));
    // no rule of that name: left out; nothing fits: the node's own place
    let ui = simple(&format!("{low} #m {{ height: 290px; position-try-fallbacks: --none, flip-block }}"));
    assert_eq!((option(&ui, "m"), rect(&ui, "m").1), (0, 280.0));
    // the shorthand, and a rule with a margin and an alignment
    let ui = simple(&format!("@position-try --side {{ top: auto; bottom: anchor(bottom); left: anchor(right); margin: 0 0 0 6px; align-self: end }} {low} #m {{ position-try: --side }}"));
    assert_eq!(rect(&ui, "m"), (136.0, 220.0, 30.0, 60.0));
}

#[test]
fn flips_swap_the_insets_and_the_anchor_sides() {
    // at the right edge: flip-inline puts the box on the left of the anchor
    let ui = simple("#a { left: 350px; width: 40px } #m { left: anchor(right); top: anchor(top); position-try-fallbacks: flip-inline }");
    assert_eq!((rect(&ui, "m").0, option(&ui, "m")), (320.0, 1));
    // flip-start: the top inset goes to the left, the width to the height
    let ui = simple("#a { top: 250px } #m { top: anchor(bottom); left: anchor(left); width: 20px; height: 40px; position-try-fallbacks: flip-start }");
    assert_eq!(rect(&ui, "m"), (130.0, 250.0, 40.0, 20.0));
    assert_eq!(option(&ui, "m"), 1);
}

#[test]
fn try_order_most_height_takes_the_place_with_the_most_room() {
    // the anchor is low: above it there is more room than below
    let css = "#a { top: 200px } #m { top: anchor(bottom); left: 0; height: 20px; position-try: most-height flip-block }";
    let ui = simple(css);
    assert_eq!((rect(&ui, "m").1, option(&ui, "m")), (180.0, 1));
    let ui = simple("#a { top: 200px } #m { top: anchor(bottom); left: 0; height: 20px; position-try-fallbacks: flip-block }");
    assert_eq!((rect(&ui, "m").1, option(&ui, "m")), (220.0, 0));
}

#[test]
fn the_last_anchor_of_a_name_wins_and_anchor_scope_hides_it() {
    let css = "#b { position: absolute; left: 200px; top: 100px; width: 10px; height: 10px; anchor-name: --a } #m { top: anchor(bottom); left: anchor(left) }";
    let ui = page(css, r#"<box id="root"><box id="a"/><box id="b"/><box id="m"/></box>"#);
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (200.0, 110.0));
    // inside a scope the name is not seen from outside
    let css = format!("{css} #s {{ anchor-scope: all }}");
    let ui = page(&css, r#"<box id="root"><box id="a"/><box id="s"><box id="b"/></box><box id="m"/></box>"#);
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (50.0, 60.0));
    // a positioned anchor after the node of the same containing block is not used
    let ui = page(css.as_str(), r#"<box id="root"><box id="a"/><box id="m"/><box id="b"/></box>"#);
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (50.0, 60.0));
}

#[test]
fn the_anchor_attribute_is_the_implicit_anchor() {
    let css = "#m { position-anchor: auto; top: anchor(bottom); left: anchor(right) }";
    let ui = page(css, r#"<box id="root"><box id="a"/><box id="m" anchor="a"/></box>"#);
    assert_eq!((rect(&ui, "m").0, rect(&ui, "m").1), (130.0, 60.0));
}

#[test]
fn a_moved_anchor_moves_the_node_and_an_anchor_can_be_anchored() {
    let css = "#m { top: anchor(bottom); left: anchor(left); anchor-name: --m } #n { position: absolute; width: 5px; height: 5px; position-anchor: --m; top: anchor(bottom); left: anchor(right) }";
    let mut ui = page(css, r#"<box id="root"><box id="a"/><box id="m"/><box id="n"/></box>"#);
    assert_eq!((rect(&ui, "n").0, rect(&ui, "n").1), (80.0, 70.0));
    let a = id(&ui, "a");
    ui.set_declaration(a, "left", "100px").unwrap();
    ui.update(W, H);
    assert_eq!((rect(&ui, "m").0, rect(&ui, "n").0), (100.0, 130.0));
}

/// A list that scrolls, with an anchor in it, and a node outside it.
const LIST: &str = r#"<box id="root"><box id="list"><box id="pad"/><box id="item"/><box id="pad2"/></box><box id="m"/></box>"#;
const LIST_CSS: &str = "
    #list { position: absolute; left: 0; top: 0; width: 200px; height: 100px; overflow: scroll; flex-direction: column }
    #pad { height: 150px; flex-shrink: 0 } #pad2 { height: 300px; flex-shrink: 0 }
    #item { height: 20px; flex-shrink: 0; anchor-name: --item }
    #m { position-anchor: --item; top: anchor(bottom); left: anchor(right) }";

#[test]
fn a_node_follows_a_scrolled_anchor_without_a_layout() {
    for pos in ["absolute", "fixed"] {
        let mut ui = page(&format!("{LIST_CSS} #m {{ position: {pos} }}"), LIST);
        // laid out with the scroll offsets of now: the item is at 150..170
        assert_eq!(screen(&ui, "m"), (200.0, 170.0));
        let list = id(&ui, "list");
        ui.set_scroll_offset(list, 0.0, 100.0);
        let stats = ui.update(W, H);
        assert!(!stats.relayout, "{pos}: a scroll lays nothing out");
        assert_eq!(screen(&ui, "m"), (200.0, 70.0), "{pos}");
        // the pointer finds it where it is drawn
        assert_eq!(ui.hit_test(205.0, 75.0), Some(id(&ui, "m")), "{pos}");
    }
}

#[test]
fn a_top_layer_node_follows_its_anchor() {
    let mut ui = page(&format!("{LIST_CSS} #m {{ position: absolute; top-layer: true }}"), LIST);
    let list = id(&ui, "list");
    ui.set_scroll_offset(list, 0.0, 40.0);
    ui.update(W, H);
    assert_eq!(screen(&ui, "m"), (200.0, 130.0));
}

#[test]
fn a_scroll_that_moves_the_anchor_tries_the_places_again() {
    let css = format!("{LIST_CSS} #m {{ position: fixed; height: 150px; position-try-fallbacks: flip-block }}");
    let mut ui = page(&css, LIST);
    // below the item: 170 + 150 > 300, so above it: 150 - 150 = 0
    assert_eq!((screen(&ui, "m").1, option(&ui, "m")), (0.0, 1));
    let list = id(&ui, "list");
    ui.set_scroll_offset(list, 0.0, 120.0);
    ui.update(W, H);
    // the item is at 30..50 now: below it fits
    assert_eq!((screen(&ui, "m").1, option(&ui, "m")), (50.0, 0));
}

#[test]
fn position_visibility_hides_the_node() {
    // anchors-visible: the item scrolled out of the list's view
    let css = format!("{LIST_CSS} #m {{ position: fixed; position-visibility: anchors-visible }}");
    let mut ui = page(&css, LIST);
    // the item is at 150..170, below the view of the list (0..100)
    assert_ne!(ui.hit_test(205.0, 175.0), Some(id(&ui, "m")));
    let list = id(&ui, "list");
    ui.set_scroll_offset(list, 0.0, 100.0);
    ui.update(W, H);
    assert_eq!(ui.hit_test(205.0, 75.0), Some(id(&ui, "m")));
    ui.set_scroll_offset(list, 0.0, 30.0);
    ui.update(W, H);
    assert_ne!(ui.hit_test(205.0, 145.0), Some(id(&ui, "m")), "the item is at 120..140, out of the view: hidden");
    // (it shows at the bottom of the view again)
    ui.set_scroll_offset(list, 0.0, 60.0);
    ui.update(W, H);
    assert_eq!(ui.hit_test(205.0, 115.0), Some(id(&ui, "m")));
    // no-overflow: no place fits
    let ui = simple("#a { top: 260px } #m { height: 60px; top: anchor(bottom); left: anchor(left); position-visibility: no-overflow }");
    assert_ne!(ui.hit_test(55.0, 285.0), Some(id(&ui, "m")));
    let ui = simple("#m { height: 60px; top: anchor(bottom); left: anchor(left); position-visibility: no-overflow }");
    assert_eq!(ui.hit_test(55.0, 85.0), Some(id(&ui, "m")));
}

#[test]
fn a_node_without_anchor_values_is_left_to_the_layout() {
    // position-anchor alone does not place a node
    let ui = simple("#m { left: 5px; top: 6px }");
    assert_eq!(rect(&ui, "m"), (5.0, 6.0, 30.0, 10.0));
    assert!(ui.frame.anchor_state(id(&ui, "m")).is_none());
}

/// Move the anchor `#a` to `top` and lay out again; the option and the top
/// of `#m`.
fn move_to(ui: &mut Ui, top: f32) -> (u32, f32) {
    let a = id(ui, "a");
    ui.set_declaration(a, "top", &format!("{top}px")).unwrap();
    ui.update(W, H);
    (option(ui, "m"), rect(ui, "m").1)
}

/// Hide `#m` for one update, then show it again.
fn hide_and_show(ui: &mut Ui) {
    let m = id(ui, "m");
    ui.set_declaration(m, "display", "none").unwrap();
    ui.update(W, H);
    assert_eq!(ui.frame.anchor_last(m), None, "a node that is not laid out forgets its option");
    ui.set_declaration(m, "display", "flex").unwrap();
    ui.update(W, H);
}

const MOVES: &str = "#m { height: 60px; top: anchor(bottom); left: anchor(left); position-try-fallbacks: flip-block }";

#[test]
fn a_node_keeps_the_last_option_that_fit_while_it_fits() {
    let mut ui = simple(MOVES);
    let m = id(&ui, "m");
    assert_eq!(option(&ui, "m"), 0);
    // the anchor moves down step by step: below while it fits (top + 20 + 60 <= 300)
    for top in [100.0, 180.0, 220.0] {
        assert_eq!(move_to(&mut ui, top), (0, top + 20.0), "at {top}");
    }
    // below does not fit any more: above
    assert_eq!(move_to(&mut ui, 230.0), (1, 170.0));
    // back up: below fits again, but above still fits too: it stays above
    for top in [200.0, 150.0, 80.0, 60.0] {
        assert_eq!(move_to(&mut ui, top), (1, top - 60.0), "at {top}");
    }
    assert_eq!(ui.frame.anchor_last(m), Some(1));
    // above does not fit: the options are tried again in order
    assert_eq!(move_to(&mut ui, 50.0), (0, 70.0));
    assert_eq!(move_to(&mut ui, 240.0), (1, 180.0));
    assert_eq!(move_to(&mut ui, 150.0), (1, 90.0));
    // a full update places it as the incremental one does
    ui.frame.invalidate();
    ui.update(W, H);
    assert_eq!(option(&ui, "m"), 1);
    // hidden and shown again: it starts from the first option
    hide_and_show(&mut ui);
    assert_eq!((option(&ui, "m"), rect(&ui, "m").1), (0, 170.0));
    // other fallbacks: forgotten too
    assert_eq!(move_to(&mut ui, 240.0), (1, 180.0));
    ui.set_declaration(m, "position-try-fallbacks", "flip-block, flip-inline").unwrap();
    assert_eq!(move_to(&mut ui, 150.0), (0, 170.0));
}

#[test]
fn nothing_fits_keeps_the_last_option_that_fit() {
    let mut ui = simple(MOVES);
    assert_eq!(move_to(&mut ui, 230.0), (1, 170.0));
    // a tall box fits nowhere: it stays above
    let m = id(&ui, "m");
    ui.set_declaration(m, "height", "250px").unwrap();
    ui.update(W, H);
    assert_eq!(option(&ui, "m"), 1);
}

#[test]
fn try_order_applies_when_the_node_searches_again() {
    let mut ui = simple(&format!("{MOVES} #m {{ position-try-order: most-height }}"));
    // more room below (240 against 40): below
    assert_eq!(option(&ui, "m"), 0);
    // more room above now, but below still fits: it stays below
    assert_eq!(move_to(&mut ui, 200.0), (0, 220.0));
    // below does not fit: the search takes the most room, above
    assert_eq!(move_to(&mut ui, 250.0), (1, 190.0));
    assert_eq!(move_to(&mut ui, 100.0), (1, 40.0));
    // shown again where above has more room: above, from a new search
    assert_eq!(move_to(&mut ui, 200.0), (1, 140.0));
    hide_and_show(&mut ui);
    assert_eq!(option(&ui, "m"), 1);
    // and where below has more room: below
    assert_eq!(move_to(&mut ui, 100.0), (1, 40.0));
    hide_and_show(&mut ui);
    assert_eq!(option(&ui, "m"), 0);
}
