//! Bug hunt 2026-11-28: bugs in the core (`crates/renderfi`), each with
//! the smallest input that shows it. See `docs/reviews/2026-11-28-bug-hunt.md`.
//!
//! Every test here fails today. They are `#[ignore]` so that the suite
//! stays green. Run them with:
//! `cargo test -p renderfi --test bughunt_core -- --ignored`

use renderfi::{Input, Ui};

/// A row with a button inside. The pointer is over the button. The app
/// removes the button (a "close" button does this on every click). Then
/// the pointer moves away. The row must lose `:hover`.
///
/// Bug: `set_hovered` (input.rs:630) walks up from the old hovered node
/// to find the nodes that lose the state. The old node is dead, so the
/// walk finds no ancestors. The row keeps `:hover` for ever, and its
/// `on-hover` handler never gets "leave".
#[test]
#[ignore = "bug: :hover stays on the ancestors of a hovered node that was destroyed"]
fn hover_stays_on_the_parent_of_a_destroyed_node() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".row { width: 100; height: 40 } .row:hover { width: 150 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let row = ui.add(Some(root), "box", "").unwrap();
    ui.set(row, "class", "row").unwrap();
    ui.set(row, "on-hover", "row-hover").unwrap();
    let button = ui.add(Some(row), "box", "width: 20; height: 20").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.input(Input::PointerMove { x: 5.0, y: 5.0 });
    assert_eq!(ui.hovered(), Some(button));
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(row).unwrap().rect.width, 150.0, "the row is hovered");
    // the click handler of the button removes it
    ui.destroy(button).unwrap();
    ui.update(400.0, 300.0);
    // the pointer leaves the row
    let actions = ui.input(Input::PointerMove { x: 300.0, y: 250.0 });
    ui.update(400.0, 300.0);
    assert_eq!(ui.hovered(), Some(root));
    let left = actions.iter().any(|a| &*a.name == "row-hover" && a.event == "leave");
    let width = ui.layout(row).unwrap().rect.width;
    assert!(left && width == 100.0, "the row got 'leave': {left}; its width is {width} (150 = still :hover)");
}

/// The same with a node that moves to another parent while hovered (a
/// drag that puts a card into another column).
#[test]
#[ignore = "bug: :hover stays on the old ancestors of a hovered node that was moved"]
fn hover_stays_on_the_old_parent_of_a_moved_node() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".col { width: 100; height: 40 } .col:hover { width: 150 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let a = ui.add(Some(root), "box", "").unwrap();
    let b = ui.add(Some(root), "box", "").unwrap();
    ui.set(a, "class", "col").unwrap();
    ui.set(b, "class", "col").unwrap();
    let card = ui.add(Some(a), "box", "width: 20; height: 20").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.input(Input::PointerMove { x: 5.0, y: 5.0 });
    assert_eq!(ui.hovered(), Some(card));
    ui.insert_child(b, 0, card).unwrap();
    ui.update(400.0, 300.0);
    ui.input(Input::PointerMove { x: 300.0, y: 250.0 });
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 100.0, "column a is not under the pointer and holds no hovered node");
}

/// The same for `:active`: the pressed node is removed by its own
/// `on-press` handler, then the button goes up.
#[test]
#[ignore = "bug: :active stays on the ancestors of a pressed node that was destroyed"]
fn active_stays_on_the_parent_of_a_destroyed_node() {
    use renderfi::{Modifiers, PointerButton};
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".row { width: 100; height: 40 } .row:active { width: 150 }").unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let row = ui.add(Some(root), "box", "").unwrap();
    ui.set(row, "class", "row").unwrap();
    let button = ui.add(Some(row), "box", "width: 20; height: 20").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.input(Input::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(row).unwrap().rect.width, 150.0, "the row is active");
    ui.destroy(button).unwrap();
    ui.update(400.0, 300.0);
    ui.input(Input::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Primary });
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(row).unwrap().rect.width, 100.0, "the button is up: nothing is active");
}

/// The scroll offset of a scroll container is kept in a map by node id.
/// Nothing removes the entry when the node is destroyed: the map grows by
/// one entry for every scroll container that was scrolled and then
/// destroyed (a list page that is built again, a popup with a list), and
/// the display list pass copies and compares the whole map (kept.rs:225).
#[test]
#[ignore = "bug: the scroll offset of a destroyed node is never forgotten (leak)"]
fn the_scroll_offset_of_a_destroyed_node_is_forgotten() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "width: 100; height: 100; overflow: scroll; flex-direction: column").unwrap();
    ui.add(Some(list), "box", "height: 500; flex-shrink: 0").unwrap();
    ui.update(300.0, 300.0);
    ui.set_scroll_offset(list, 0.0, 120.0);
    assert_eq!(ui.scroll_offset(list), (0.0, 120.0));
    ui.destroy(list).unwrap();
    for _ in 0..3 {
        ui.update(300.0, 300.0);
        let _ = ui.display_list();
    }
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0), "the entry of the dead node is still in the map");
}

/// A scroll offset that is not a number must not be stored.
#[test]
#[ignore = "bug: set_scroll_offset stores NaN"]
fn a_nan_scroll_offset_is_not_stored() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "width: 100; height: 100; overflow: scroll; flex-direction: column").unwrap();
    let row = ui.add(Some(list), "box", "height: 500; flex-shrink: 0; background-color: #ff0000").unwrap();
    ui.update(300.0, 300.0);
    ui.set_scroll_offset(list, f32::NAN, f32::NAN);
    ui.update(300.0, 300.0);
    let (x, y) = ui.scroll_offset(list);
    let at = ui.screen_rect(row).unwrap();
    assert!(x.is_finite() && y.is_finite() && at.y.is_finite(), "offset {x} {y}, the row is at y {} on screen", at.y);
}

/// `transition: width 1s NaNs` is read as a delay that is not a number
/// (`parse_time` in animate.rs:245 takes what `f64::parse` takes, also
/// "NaN" and "inf"). The progress is then NaN, the track never ends, and
/// the animated value is NaN.
#[test]
#[ignore = "bug: a NaN time in transition or animation gives NaN styles and never ends"]
fn a_nan_delay_does_not_poison_the_style() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let a = ui.add(Some(root), "box", "width: 100; height: 20; transition: width 1s NaNs").unwrap();
    let b = ui.add(Some(root), "box", "width: 100; height: 20").unwrap();
    ui.update(300.0, 300.0);
    ui.set_style(a, "width: 200").unwrap();
    for i in 1..=5 {
        ui.set_time(i as f64 * 10.0);
        ui.update(300.0, 300.0);
    }
    let (wa, yb) = (ui.layout(a).unwrap().rect.width, ui.layout(b).unwrap().rect.y);
    assert!(wa == 200.0 && yb == 20.0 && !ui.is_animating(), "after 50 s: width {wa}, the next box at y {yb}, still animating: {}", ui.is_animating());
}

// ---- CSS text that panics the parser or the matcher --------------------------
//
// Each of these is a few bytes of CSS. A document that is not trusted
// can hold them (`Ui::load_document`), so each one is a way to end the
// host app from a document.

/// `:nth-child(2 o<non-ASCII letter>)`. The parser looks for ` of ` with
/// `c.rest()[..2]` (rf-markup selector.rs:446). Byte 2 is inside the
/// letter, so the slice panics.
#[test]
#[ignore = "bug: ':nth-child(2 o + a non-ASCII letter)' panics the selector parser"]
fn nth_child_with_o_before_a_non_ascii_letter_is_an_error_not_a_panic() {
    let mut ui = Ui::with_threads(1);
    let r = ui.set_stylesheet("t", "box:nth-child(2 o\u{e9}) { width: 1 }");
    assert!(r.is_err(), "the rule is not valid CSS");
}

/// `content: abcd<non-ASCII letter>`. `rf_markup::content_text`
/// (lib.rs:620) tests for `attr(` with `rest[..5]`. Byte 5 is inside the
/// letter.
#[test]
#[ignore = "bug: 'content: abcd + a non-ASCII letter' panics when the ::before node is made"]
fn content_with_a_non_ascii_letter_at_byte_four_does_not_panic() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".x::before { content: abcd\u{e9} }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let x = ui.add(Some(root), "box", "width: 10; height: 10").unwrap();
    ui.set(x, "class", "x").unwrap();
    ui.update(100.0, 100.0);
}

// ---- smaller bugs ---------------------------------------------------------------

/// The clock goes back (an app that sets the time from a video
/// position, or a suspended laptop with a clock fix). Transitions must
/// end at their target.
#[test]
#[ignore = "bug: a transition stands still for ever after the clock went back"]
fn a_transition_ends_after_the_clock_went_back() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(1000.0);
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let a = ui.add(Some(root), "box", "width: 100; height: 20; transition: width 1s linear").unwrap();
    ui.update(300.0, 300.0);
    ui.set_style(a, "width: 200").unwrap();
    ui.update(300.0, 300.0);
    ui.set_time(10.0);
    ui.update(300.0, 300.0);
    let w = ui.layout(a).unwrap().rect.width;
    assert!((100.0..=200.0).contains(&w), "width {w}");
    ui.set_time(12.0);
    ui.update(300.0, 300.0);
    let w = ui.layout(a).unwrap().rect.width;
    assert!(w == 200.0 && !ui.is_animating(), "2 s after the clock went back: width {w}, animating {}", ui.is_animating());
}

/// Focus on a node that is destroyed. Nothing clears `input.focused`:
/// `Ui::focused` gives the id of the dead node, and the nodes above it
/// keep `:focus-within`. (Typed text does not panic.)
#[test]
#[ignore = "bug: the focus stays on a destroyed node"]
fn the_focus_leaves_a_destroyed_node() {
    use renderfi::{Key, Modifiers};
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let input = ui.add(Some(root), "input", "width: 100").unwrap();
    ui.update(300.0, 300.0);
    ui.focus(Some(input));
    ui.input(Input::Text("abc".into()));
    ui.input(Input::ImePreedit("ka".into()));
    ui.update(300.0, 300.0);
    ui.destroy(input).unwrap();
    ui.input(Input::Text("x".into()));
    ui.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    ui.input(Input::ImePreedit("k".into()));
    ui.update(300.0, 300.0);
    let _ = ui.render(50, 50, 1.0);
    assert_eq!(ui.focused(), None, "the focus is still on the dead node");
}

/// `width: NaN%` and `inf%`. `Length::parse` (rf-core value.rs:83)
/// checks px numbers with `is_finite` but takes any percentage.
#[test]
#[ignore = "bug: NaN% and inf% are taken as lengths"]
fn nan_percent_is_not_a_length() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: row; align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let a = ui.add(Some(root), "box", "height: 20").unwrap();
    let b = ui.add(Some(root), "box", "width: 30; height: 20").unwrap();
    let mut taken = Vec::new();
    for v in ["NaN%", "inf%", "-inf%", "1e39%"] {
        if ui.set_style(a, &format!("width: {v}; margin-left: {v}; padding: {v}")).is_ok() {
            taken.push(v);
        }
        ui.update(300.0, 200.0);
        let _ = ui.render(60, 40, 1.0);
        let (ra, rb) = (ui.layout(a).unwrap().rect, ui.layout(b).unwrap().rect);
        assert!(ra.width.is_finite() && rb.x.is_finite() && rb.width.is_finite(), "{v} (taken: {taken:?}): a is {ra:?}, the box after it is {rb:?}");
    }
    assert!(taken.is_empty(), "these are taken as lengths: {taken:?}");
}

/// A virtual list whose content is higher than f32 has whole
/// numbers for (16.7 million px). Rows far down must still be one row
/// height apart, and the row under the pointer must be the right one.
#[test]
#[ignore = "bug: rows of a virtual list are 2 px off beyond 16.7 million px (f32)"]
fn rows_of_a_virtual_list_far_down_are_one_row_height_apart() {
    use renderfi::Row;
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box>
                 <box id="scroller" style="flex-direction: column; width: 200; height: 205; overflow: scroll">
                   <repeat each={big} row-height="250" style="flex-direction: column">
                     <box class="row"><text text={item.name}/></box>
                   </repeat>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let rows: Vec<Row> = (0..200_000).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}"))).collect();
    ui.set_list("big", rows);
    ui.update(400.0, 400.0);
    let scroller = ui.find("scroller").unwrap();
    // row 150 000 starts at 37 500 000 px (a number f32 can hold)
    ui.set_scroll_offset(scroller, 0.0, 37_500_000.0);
    ui.update(400.0, 400.0);
    let (_, y) = ui.scroll_offset(scroller);
    let mut tops: Vec<f32> = ui.find_by_class("row").iter().filter_map(|&r| ui.screen_rect(r)).map(|r| r.y).collect();
    tops.sort_by(f32::total_cmp);
    let steps: Vec<f32> = tops.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(y == 37_500_000.0 && steps.iter().all(|&s| s == 250.0), "scroll offset {y}; the rows are these far apart on screen: {steps:?}; tops {tops:?}");
}

/// A virtual list with a very small row height. `sync_virtual`
/// (data.rs:391) adds the overscan to a row number that is already
/// `usize::MAX`: a panic in a debug build, a window of 3 rows in release.
#[test]
#[ignore = "bug: a virtual list with a tiny row-height overflows the row window"]
fn a_virtual_list_with_tiny_rows_does_not_overflow() {
    use renderfi::Row;
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box><box style="flex-direction: column; width: 200; height: 200; overflow: scroll">
                   <repeat each={big} row-height="1e-30" style="flex-direction: column"><box class="row"/></repeat>
               </box></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("big", (0..50).map(|i| Row::new(format!("r{i}"))).collect());
    ui.update(400.0, 400.0);
    assert_eq!(ui.find_by_class("row").len(), 50, "all 50 rows fit in the view");
}

// ---- the table of min(), max() and clamp() lengths -------------------------------

/// A length like `clamp(10px, 50%, 300px)` is a number into a table of
/// 4096 entries that the whole process shares (rf-layout expr.rs). A full
/// table drops the entry that was used least recently, and a dropped
/// entry reads as `auto`. "Used" means evaluated by a layout. A node whose
/// layout is kept (nothing around it changed) does not evaluate, so its
/// entry is the first to go while other nodes (or another window, or
/// another `Ui`) make new expressions. A window that is resized makes one
/// per width for every rule with `vw` in a `min()`.
///
/// The style of the node still holds the dead number: the next layout of
/// the node gives it the width `auto`.
#[test]
#[ignore = "bug: a live clamp()/min()/max() length turns into auto after 4096 other expressions"]
fn a_clamp_length_survives_many_other_expressions() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let panel = ui.add(Some(root), "box", "width: 200; height: 50; flex-shrink: 0; flex-direction: column; align-items: flex-start").unwrap();
    let a = ui.add(Some(panel), "box", "width: clamp(10px, 50%, 300px); height: 10").unwrap();
    let other = ui.add(Some(root), "box", "height: 5").unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 100.0, "50% of the panel");
    // another node gets many different lengths (a resize does this with `min(90vw, 100%)`)
    for i in 0..5000 {
        ui.set_style(other, &format!("width: min(50%, {}px)", 1000 + i)).unwrap();
        ui.update(800.0, 600.0);
    }
    assert_eq!(ui.layout(a).unwrap().rect.width, 100.0, "nothing changed for the node");
    // now the panel changes: the node is laid out again
    ui.set_style(panel, "width: 400").unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 200.0, "50% of the panel that is 400 wide now");
}

// ---- a pointer move over a node with clip-path -------------------------------------

/// A node with `clip-path: circle(...)` and a width that is not a whole
/// number. The hit test (`ClipShape::contains`, rf-core effects.rs:614)
/// clamps the pointer between `x0 + r` and `x1 - r`, where `r` is half
/// the width. With float rounding the first can be one step above the
/// second (30.6 and 30.599998), and `f32::clamp` panics when min > max.
/// So a pointer move over such a node ends the app.
/// The random test found it: the root with `width: calc(10vw + 2em)` at a
/// font size of 15.6 px (61.2 px wide) and `clip-path: circle(40%)`.
#[test]
#[ignore = "bug: hit test panics on a clip-path circle with a fractional size (clamp with min > max)"]
fn hit_test_of_a_clip_path_circle_does_not_panic() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let node = ui.add(Some(root), "box", "height: 200; clip-path: circle(40%); background-color: #ff0000").unwrap();
    let mut bad = Vec::new();
    // widths from 40.0 to 80.0 in steps of 0.1
    for i in 0..=400 {
        let width = 40.0 + i as f32 * 0.1;
        ui.set(node, "width", width).unwrap();
        ui.update(300.0, 300.0);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(ui.input(Input::PointerMove { x: width / 2.0, y: 100.0 }))));
        if r.is_err() {
            bad.push(width);
        }
    }
    assert!(bad.is_empty(), "the pointer move panics for {} of 401 widths, the first: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

// ---- text under a new transform keeps its hinting ------------------------------------

/// Text on the pixel grid is hinted. Text under a transform that turns
/// it is not (`FrameState::text_render`, `moving`). A text with a mask
/// keeps its commands (a kept piece or its layer) when a node above gets
/// a transform later: the incremental update still draws it hinted, a
/// full update does not. Found by `bughunt_tests` (seed 4242, case 0).
#[test]
#[ignore = "bug: masked text keeps 'hint: true' when a node above gets a rotation (incremental != full)"]
fn masked_text_under_a_new_rotation_is_drawn_like_a_new_ui_draws_it() {
    let build = |rotate_first: bool| {
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "").unwrap();
        ui.set_root(root).unwrap();
        let panel = ui.add(Some(root), "box", "width: 200; height: 60").unwrap();
        let text = ui.add(Some(panel), "text", "mask-image: linear-gradient(to right, #000000, transparent)").unwrap();
        ui.set(text, "text", "two words").unwrap();
        if rotate_first {
            ui.set_style(panel, "transform: rotate(3deg)").unwrap();
        }
        ui.update(400.0, 300.0);
        let _ = ui.display_list();
        if !rotate_first {
            ui.set_style(panel, "transform: rotate(3deg)").unwrap();
            ui.update(400.0, 300.0);
        }
        let list = format!("{:?}", ui.display_list().flatten());
        (list.matches("hint: true").count(), list.matches("hint: false").count())
    };
    let (new_ui, changed_ui) = (build(true), build(false));
    assert_eq!(changed_ui, new_ui, "(hinted, not hinted) glyph runs: a UI that got the rotation later, and a UI that had it from the start");
}

// ---- CSS values that cost without a bound ------------------------------------------

/// The lines between columns (`column-rule`). `column_rules`
/// (frame.rs:5546) reads the column of each child from its x position
/// and draws one line per column up to the last one. A child that is far
/// to the right (a margin, here 5 million px) gives 100000 lines. With
/// `margin-left: 1e30px` the count is 2^64: the loop never ends and the
/// display list grows until the memory is used up. The random UI test
/// found it (seed 0xB060001, cases 246 and 303: no end after 15 s).
#[test]
#[ignore = "bug: column-rule draws one line per column up to a child far away (endless with 1e30px)"]
fn column_rules_are_bounded() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let cols = ui.add(Some(root), "box", "display: block; width: 100; column-count: 2; column-gap: 0; column-rule: 1px solid #ff0000").unwrap();
    ui.add(Some(cols), "box", "height: 10; margin-left: 5000000px").unwrap();
    ui.update(300.0, 200.0);
    let commands = ui.display_list().flatten().len();
    assert!(commands < 100, "the display list has {commands} commands for a box with two columns");
}

/// `filter: blur(1e30px)`. `blur_reach` (rf-render effect_cpu.rs:107)
/// adds 1 to a number that is already `u32::MAX`, and `gaussian_weights`
/// (effect_cpu.rs:214) squares an `i32` tap index that is too large. A
/// debug build panics. A release build wraps: the reach becomes 0 and
/// `gaussian_weights` asks for `i32::MAX` taps (8 GB). So this test is
/// for debug builds only.
#[cfg(debug_assertions)]
#[test]
#[ignore = "bug: a very large blur overflows in the CPU effect code (panic in debug, 8 GB in release)"]
fn a_very_large_blur_does_not_overflow() {
    for decl in ["filter: blur(1e30px)", "filter: drop-shadow(0 0 1e30px #ff0000)", "backdrop-filter: blur(1e30px)", "filter: blur(70000000px)"] {
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "").unwrap();
        ui.set_root(root).unwrap();
        ui.add(Some(root), "box", &format!("width: 20; height: 20; background-color: #ff0000; {decl}")).unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(ui.render(40, 40, 1.0))));
        assert!(r.is_ok(), "{decl}: panic while drawing");
    }
}

// ---- pictures larger than the CPU surface can be --------------------------------

/// `render_to_image` takes a width up to 16384 and a scale up to 8, but
/// `Surface::new` (rf-render fatmap.rs:34) asserts a side of at most
/// 32767 pixels. A size that passes the check and is over that limit
/// (here 16384 x 4) is a panic, not the `InvalidInput` the doc promises.
#[test]
#[ignore = "bug: render_to_image panics for width * scale over 32767"]
fn render_to_image_gives_an_error_for_a_picture_that_is_too_wide() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let mut bytes = Vec::new();
    let options = renderfi::ImageOptions { scale: 4.0, ..renderfi::ImageOptions::new(16384, 1) };
    let r = ui.render_to_image(&mut bytes, &options);
    assert!(r.is_err(), "65536 pixels wide: an error is expected");
}

/// The same for a picture of one node: its size comes from the layout.
/// A long list (40000 px high) is a normal node.
#[test]
#[ignore = "bug: render_to_image of a node higher than 32767 px panics"]
fn render_to_image_gives_an_error_for_a_node_that_is_too_high() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    ui.set_root(root).unwrap();
    let list = ui.add(Some(root), "box", "width: 10; height: 40000; flex-shrink: 0").unwrap();
    let mut bytes = Vec::new();
    let options = renderfi::ImageOptions { node: Some(list), ..renderfi::ImageOptions::new(100, 100) };
    let r = ui.render_to_image(&mut bytes, &options);
    assert!(r.is_err(), "10 x 40000 pixels: an error is expected");
}

/// The same for a render target that the CPU path fills.
#[test]
#[ignore = "bug: a render target larger than 32767 px panics on the CPU path"]
fn a_render_target_that_is_too_large_does_not_panic() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let card = ui.add(Some(root), "box", "width: 10; height: 10; background-color: #ff0000").unwrap();
    ui.create_target("big", 40000, 2);
    ui.update(100.0, 100.0);
    ui.render_node_to_target("big", card, 1.0, 0xFF00_0000).unwrap();
    let _ = ui.render(100, 100, 1.0);
}

/// `:lang(x)` against a node with `lang="<non-ASCII letter>"`. The
/// matcher compares `l[..w.len()]` (selector.rs:993): one byte of a
/// letter that has two.
#[test]
#[ignore = "bug: ':lang(x)' panics on a node whose lang starts with a non-ASCII letter"]
fn lang_selector_against_a_non_ascii_lang_does_not_panic() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", "box:lang(x) { width: 10 }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let x = ui.add(Some(root), "box", "height: 10").unwrap();
    ui.set(x, "lang", "\u{e9}").unwrap();
    ui.update(100.0, 100.0);
}
