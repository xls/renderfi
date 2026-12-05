//! Grid layout and parser tests. Expected values follow the CSS Grid track
//! sizing algorithm (section 11) with border-box sizing; the reasoning is in
//! the comments.

use super::*;
use TrackSize::{Fr, MaxContent as MaxC, MinContent as MinC};

fn grid(cols: Vec<TrackSize>, rows: Vec<TrackSize>) -> Style {
    Style { display: Display::Grid, grid: Some(Box::new(GridTemplate { columns: cols, rows, ..GridTemplate::DEFAULT })), ..s() }
}
/// `s` with its grid properties changed by `f`.
fn with(mut s: Style, f: impl FnOnce(&mut GridTemplate)) -> Style {
    f(s.grid_mut());
    s
}
fn px(v: f32) -> TrackSize {
    TrackSize::Px(v)
}
fn at(col: GridPlacement, row: GridPlacement) -> Style {
    Style { grid_column: col, grid_row: row, ..s() }
}

// ---- parsers -----------------------------------------------------------------

#[test]
fn parse_track_lists() {
    assert_eq!(parse_tracks("100px 1fr auto"), Ok(vec![px(100.0), Fr(1.0), TrackSize::Auto]));
    assert_eq!(parse_tracks("repeat(3, 1fr)"), Ok(vec![Fr(1.0); 3]));
    assert_eq!(
        parse_tracks(" minmax(100px, 1fr)  50% Min-Content max-content 20 "),
        Ok(vec![TrackSize::minmax(px(100.0), Fr(1.0)), TrackSize::Percent(50.0), MinC, MaxC, px(20.0)])
    );
    assert_eq!(
        parse_tracks("[a] 10px [b c] repeat(2, 5px minmax(auto, 2fr))"),
        Ok(vec![
            px(10.0),
            px(5.0),
            TrackSize::minmax(TrackSize::Auto, Fr(2.0)),
            px(5.0),
            TrackSize::minmax(TrackSize::Auto, Fr(2.0))
        ])
    );
    assert_eq!(parse_tracks("none"), Ok(vec![]));
    assert_eq!(parse_track("minmax(50px, max-content)"), Ok(TrackSize::minmax(px(50.0), MaxC)));
    for bad in
        ["repeat(auto-fill, 100px)", "1fr)", "minmax(1fr, 10px)", "-5px", "fit-content(1fr)", "repeat(0, 1fr)", "abc", "subgrid"]
    {
        assert!(parse_tracks(bad).is_err(), "`{bad}` should not parse");
    }
}

#[test]
fn parse_placements() {
    use GridLine::{Auto as A, Line, Span};
    let p = |s, e| GridPlacement { start: s, end: e };
    assert_eq!(parse_placement("1 / 3"), Ok(GridPlacement::lines(1, 3)));
    assert_eq!(parse_placement("span 2"), Ok(GridPlacement::span(2)));
    assert_eq!(parse_placement("2"), Ok(p(Line(2), A)));
    assert_eq!(parse_placement("auto"), Ok(GridPlacement::AUTO));
    assert_eq!(parse_placement("-1"), Ok(p(Line(-1), A)));
    assert_eq!(parse_placement("1/span 2"), Ok(p(Line(1), Span(2))));
    assert_eq!(parse_placement("span 2 / -1"), Ok(p(Span(2), Line(-1))));
    for bad in ["0", "span 0", "1 / 2 / 3", "", "span", "a 0", "#x"] {
        assert!(parse_placement(bad).is_err(), "`{bad}` should not parse");
    }
}

#[test]
fn parse_names_areas_and_auto_repeats() {
    let l = parse_track_list("[full-start] 10px [main-start] repeat(auto-fill, minmax(100px, 1fr)) [main-end] fit-content(30%) [full-end]").unwrap();
    assert_eq!(l.tracks, vec![px(10.0), TrackSize::FitContent(Box::new(TrackSize::Percent(30.0)))]);
    let a = l.auto.unwrap();
    assert_eq!((a.at, a.fit, a.tracks.len()), (1, false, 1));
    assert_eq!(l.names, vec![(name_hash("full-start"), 0), (name_hash("main-start"), 1), (name_hash("full-end"), 2)]);
    assert!(parse_track_list("repeat(auto-fit, 10px) repeat(auto-fill, 10px)").is_err());
    let areas = parse_areas(r#""head head" "side main" ". main""#).unwrap();
    assert_eq!((areas.rows, areas.columns, areas.areas.len()), (3, 2, 3));
    assert_eq!(areas.areas[2].1, (1, 2));
    assert_eq!(areas.areas[2].2, (1, 3), "main is rows 1 to 3");
    assert!(parse_areas(r#""a b" "b a""#).is_err(), "not rectangles");
    assert!(parse_areas(r#""a b" "c""#).is_err(), "rows of different lengths");
    let p = parse_placement("main").unwrap();
    assert!(matches!(p.start, GridLine::Named { nth: 1, .. }) && p.end == p.start);
    assert!(matches!(parse_placement("col 2 / -1").unwrap().start, GridLine::Named { nth: 2, .. }));
}

#[test]
fn areas_and_named_lines_place_items() {
    // head head / side main, 100px 1fr in 300 wide, rows 20px 30px
    let mut t = Tree::default();
    let named = |s: &str| parse_placement(s).unwrap();
    let main = t.leaf(at(named("main"), named("main")));
    let head = t.leaf(at(named("head"), named("head")));
    let side = t.leaf(at(named("side-start / side-end"), named("side")));
    let g = with(grid(vec![px(100.0), Fr(1.0)], vec![px(20.0), px(30.0)]), |g| g.extra_mut().areas = parse_areas(r#""head head" "side main""#).unwrap());
    let root = t.node(g, &[main, head, side]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, head, 0.0, 0.0, 300.0, 20.0);
    assert_rect(&t, side, 0.0, 20.0, 100.0, 30.0);
    assert_rect(&t, main, 100.0, 20.0, 200.0, 30.0);
    // a line name of the track list
    let mut t = Tree::default();
    let a = t.leaf(at(named("mid / end"), GridPlacement::AUTO));
    let list = parse_track_list("[start] 50px [mid] 70px [end]").unwrap();
    let g = with(grid(list.tracks, vec![px(10.0)]), |g| g.extra_mut().names[0] = list.names);
    let root = t.node(g, &[a]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 50.0, 0.0, 70.0, 10.0);
}

#[test]
fn auto_fill_and_auto_fit() {
    // repeat(auto-fill, 100px) with a 10px gap in 330: 3 columns (3 * 100 + 2 * 10 = 320)
    let auto = |fit| {
        let list = parse_track_list(if fit { "repeat(auto-fit, minmax(100px, 1fr))" } else { "repeat(auto-fill, 100px)" }).unwrap();
        with(Style { gap: Size { width: 10.0, height: 0.0 }, ..grid(list.tracks, vec![]) }, |g| {
            g.auto_rows = px(10.0);
            g.extra_mut().auto[0] = list.auto;
        })
    };
    let mut t = Tree::default();
    let items: Vec<usize> = (0..4).map(|_| t.leaf(s())).collect();
    let root = t.node(auto(false), &items);
    t.run(root, Definite(330.0), MaxContent);
    assert_rect(&t, items[2], 220.0, 0.0, 100.0, 10.0);
    assert_rect(&t, items[3], 0.0, 10.0, 100.0, 10.0);
    // auto-fit: two items, the empty repeated columns go, the 1fr columns share all
    let mut t = Tree::default();
    let items: Vec<usize> = (0..2).map(|_| t.leaf(s())).collect();
    let root = t.node(auto(true), &items);
    t.run(root, Definite(330.0), MaxContent);
    assert_rect(&t, items[0], 0.0, 0.0, 160.0, 10.0);
    assert_rect(&t, items[1], 170.0, 0.0, 160.0, 10.0);
}

#[test]
fn fit_content_tracks() {
    // fit-content(100px): text of max-content 160 gets 100; text of 40 keeps 40
    let mut t = Tree::default();
    let long = t.text(s(), 20, 5);
    let short = t.text(s(), 5, 5);
    let fit = || TrackSize::FitContent(Box::new(px(100.0)));
    let root = t.node(grid(vec![fit(), fit()], vec![]), &[long, short]);
    t.run(root, Definite(500.0), MaxContent);
    assert_eq!(t.layout(long).rect.width, 100.0);
    assert_eq!(t.layout(short).rect.width, 40.0);
}

// ---- track sizing ------------------------------------------------------------

#[test]
fn grid_fixed_fr_and_auto_columns() {
    // Columns 100px 1fr auto in 400:
    // - auto: c's min- and max-content are both 40 -> 40;
    // - 1fr: base = b's min-content 30; fr = (400 - 100 - 40) / 1 = 260.
    // One auto row: tallest item 20, everyone stretches to it.
    let mut t = Tree::default();
    let a = t.fixed(s(), 50.0, 20.0);
    let b = t.fixed(s(), 30.0, 10.0);
    let c = t.text(s(), 5, 5);
    let root = t.node(grid(vec![px(100.0), Fr(1.0), TrackSize::Auto], vec![]), &[a, b, c]);
    t.run(root, Definite(400.0), MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 400.0, 20.0);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 20.0);
    assert_rect(&t, b, 100.0, 0.0, 260.0, 20.0);
    assert_rect(&t, c, 360.0, 0.0, 40.0, 20.0);
}

#[test]
fn grid_normal_justify_stretches_auto_columns() {
    // auto auto with contents 50 and 100 in 300: the free 150 is shared
    // equally (CSS `normal` = stretch): 125 and 175.
    // With justify-content: center they keep 50 / 100 and move by 150 / 2;
    // with start (Chromium too) they keep 50 / 100 at the start.
    for (jc, xa, wa, xb, wb) in [
        (JustifyContent::Normal, 0.0, 125.0, 125.0, 175.0),
        (JustifyContent::Center, 75.0, 50.0, 125.0, 100.0),
        (JustifyContent::FlexStart, 0.0, 50.0, 50.0, 100.0),
    ] {
        let mut t = Tree::default();
        let a = t.fixed(s(), 50.0, 10.0);
        let b = t.fixed(s(), 100.0, 10.0);
        let root =
            t.node(Style { justify_content: jc, ..grid(vec![TrackSize::Auto, TrackSize::Auto], vec![]) }, &[a, b]);
        t.run(root, Definite(300.0), MaxContent);
        assert_rect(&t, a, xa, 0.0, wa, 10.0);
        assert_rect(&t, b, xb, 0.0, wb, 10.0);
    }
}

#[test]
fn grid_minmax_and_percent_tracks() {
    // minmax(100px, 1fr) minmax(50px, 100px) in 400: the second track grows
    // to its 100px limit, the fr track takes the remaining 300.
    // 25% 1fr in 400: 100 and 300. Rows: grid-auto-rows 40.
    let cases = [
        (vec![TrackSize::minmax(px(100.0), Fr(1.0)), TrackSize::minmax(px(50.0), px(100.0))], 300.0),
        (vec![TrackSize::Percent(25.0), Fr(1.0)], 100.0),
    ];
    for (cols, w0) in cases {
        let mut t = Tree::default();
        let a = t.leaf(s());
        let b = t.leaf(s());
        let root = t.node(with(grid(cols, vec![]), |g| g.auto_rows = px(40.0)), &[a, b]);
        t.run(root, Definite(400.0), MaxContent);
        assert_rect(&t, a, 0.0, 0.0, w0, 40.0);
        assert_rect(&t, b, w0, 0.0, 400.0 - w0, 40.0);
        assert_rect(&t, root, 0.0, 0.0, 400.0, 40.0);
    }
}

#[test]
fn grid_content_sized_tracks_with_text() {
    // min-content: 20 chars, word 5 -> 40 wide, ceil(160/40) = 4 lines = 64.
    // max-content: 10 chars -> 80 wide, 1 line.
    // 1fr: 500 - 120 = 380 (more than its min-content 48), 1 line.
    // The row is 64 tall and every item stretches to it.
    let mut t = Tree::default();
    let t1 = t.text(s(), 20, 5);
    let t2 = t.text(s(), 10, 4);
    let t3 = t.text(s(), 30, 6);
    let root = t.node(grid(vec![MinC, MaxC, Fr(1.0)], vec![]), &[t1, t2, t3]);
    t.run(root, Definite(500.0), MaxContent);
    assert_rect(&t, t1, 0.0, 0.0, 40.0, 64.0);
    assert_rect(&t, t2, 40.0, 0.0, 80.0, 64.0);
    assert_rect(&t, t3, 120.0, 0.0, 380.0, 64.0);
    assert_rect(&t, root, 0.0, 0.0, 500.0, 64.0);
}

#[test]
fn grid_fr_respects_min_content_base() {
    // 1fr 1fr in 200, but the first item's min-content is 120 (one 15-char
    // word): the first track is inflexible at 120, the second gets 80.
    let mut t = Tree::default();
    let a = t.text(s(), 20, 15);
    let b = t.leaf(s());
    let root = t.node(grid(vec![Fr(1.0), Fr(1.0)], vec![]), &[a, b]);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 120.0, 32.0);
    assert_rect(&t, b, 120.0, 0.0, 80.0, 32.0);
}

#[test]
fn grid_spanning_item_grows_auto_tracks() {
    // auto auto with single items of 40 and 60 in row 2 and a 200px item
    // spanning both in row 1. The extra 200 - 100 = 100 is shared equally:
    // 90 and 110. justify-content: center keeps them from stretching:
    // offset (300 - 200) / 2 = 50. Rows: 16 (text line) and 10.
    let mut t = Tree::default();
    let a = t.text(Style { grid_column: GridPlacement::span(2), ..s() }, 25, 25);
    let b = t.fixed(s(), 40.0, 10.0);
    let c = t.fixed(s(), 60.0, 10.0);
    let root = t.node(
        Style { justify_content: JustifyContent::Center, ..grid(vec![TrackSize::Auto, TrackSize::Auto], vec![]) },
        &[a, b, c],
    );
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 50.0, 0.0, 200.0, 16.0);
    assert_rect(&t, b, 50.0, 16.0, 90.0, 10.0);
    assert_rect(&t, c, 140.0, 16.0, 110.0, 10.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 26.0);
}

#[test]
fn grid_fr_rows_fill_min_height() {
    // Rows auto 1fr auto with 20px items and min-height 200: the fr row takes
    // 200 - 20 - 20 = 160.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.fixed(s(), 10.0, 20.0)).collect();
    let root = t.node(
        Style {
            min_size: Size { width: Auto, height: Px(200.0) },
            ..grid(vec![], vec![TrackSize::Auto, Fr(1.0), TrackSize::Auto])
        },
        &items,
    );
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 200.0);
    assert_rect(&t, items[1], 0.0, 20.0, 100.0, 160.0);
    assert_rect(&t, items[2], 0.0, 180.0, 100.0, 20.0);
}

#[test]
fn grid_auto_width_in_flex_row_is_max_content() {
    // Not stretched: the grid is sized at max-content: auto = 40, 1fr = 80.
    let mut t = Tree::default();
    let a = t.text(s(), 5, 5);
    let b = t.text(s(), 10, 3);
    let g = t.node(grid(vec![TrackSize::Auto, Fr(1.0)], vec![]), &[a, b]);
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..width(500.0) }, &[g]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, g, 0.0, 0.0, 120.0, 16.0);
    assert_rect(&t, a, 0.0, 0.0, 40.0, 16.0);
    assert_rect(&t, b, 40.0, 0.0, 80.0, 16.0);
}

// ---- placement ---------------------------------------------------------------

#[test]
fn grid_auto_placement_with_spans_sparse_and_dense() {
    // 3 columns of 100. A spans 2 -> row 1 cols 1-2. B spans 2 does not fit
    // after A -> row 2 cols 1-2. C: sparse continues after B (row 2 col 3);
    // dense fills the hole in row 1 col 3.
    for (flow, cx, cy) in [(GridAutoFlow::Row, 200.0, 10.0), (GridAutoFlow::RowDense, 200.0, 0.0)] {
        let mut t = Tree::default();
        let a = t.leaf(Style { grid_column: GridPlacement::span(2), ..s() });
        let b = t.leaf(Style { grid_column: GridPlacement::span(2), ..s() });
        let c = t.leaf(s());
        let root = t.node(
            with(grid(vec![px(100.0); 3], vec![]), |g| (g.auto_flow, g.auto_rows) = (flow, px(10.0))),
            &[a, b, c],
        );
        t.run(root, Definite(300.0), MaxContent);
        assert_rect(&t, a, 0.0, 0.0, 200.0, 10.0);
        assert_rect(&t, b, 0.0, 10.0, 200.0, 10.0);
        assert_rect(&t, c, cx, cy, 100.0, 10.0);
    }
}

#[test]
fn grid_explicit_and_negative_lines() {
    // 3 columns of 100, 2 rows of 50.
    // C: columns -1 / -2 (= lines 4 and 3, swapped) -> column 3; rows 1 / 3.
    // B: row -2 (= line 2) -> locked to row 2, first free column 1.
    // A: columns 1 / -2 -> columns 1-2, auto row -> row 1.
    let mut t = Tree::default();
    let a = t.leaf(at(GridPlacement::lines(1, -2), GridPlacement::AUTO));
    let b = t.leaf(at(GridPlacement::AUTO, GridPlacement { start: GridLine::Line(-2), end: GridLine::Auto }));
    let c = t.leaf(at(GridPlacement::lines(-1, -2), GridPlacement::lines(1, 3)));
    let root = t.node(grid(vec![px(100.0); 3], vec![px(50.0); 2]), &[a, b, c]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 200.0, 50.0);
    assert_rect(&t, b, 0.0, 50.0, 100.0, 50.0);
    assert_rect(&t, c, 200.0, 0.0, 100.0, 100.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 100.0);
}

#[test]
fn grid_negative_lines_before_explicit_grid_make_implicit_tracks() {
    // 2 explicit columns: line -4 is one line before line 1, so D gets an
    // implicit 30px column (grid-auto-columns) in front; E's column 1 moves to x = 30.
    let mut t = Tree::default();
    let d = t.leaf(at(GridPlacement::lines(-4, -3), GridPlacement::lines(1, 2)));
    let e = t.leaf(at(GridPlacement { start: GridLine::Line(1), end: GridLine::Auto }, GridPlacement::lines(1, 2)));
    let root = t.node(
        with(grid(vec![px(100.0); 2], vec![]), |g| (g.auto_columns, g.auto_rows) = (px(30.0), px(10.0))),
        &[d, e],
    );
    t.run(root, Definite(500.0), MaxContent);
    assert_rect(&t, d, 0.0, 0.0, 30.0, 10.0);
    assert_rect(&t, e, 30.0, 0.0, 100.0, 10.0);
}

#[test]
fn grid_implicit_rows_use_grid_auto_rows() {
    // 2 columns, explicit rows [10px], then implicit rows of 25:
    // 5 items -> rows 10, 25, 25 -> height 60; item 2 starts row 2 at y = 10.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..5).map(|_| t.leaf(s())).collect();
    let root = t.node(with(grid(vec![px(100.0); 2], vec![px(10.0)]), |g| g.auto_rows = px(25.0)), &items);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 60.0);
    assert_rect(&t, items[1], 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, items[2], 0.0, 10.0, 100.0, 25.0);
    assert_rect(&t, items[4], 0.0, 35.0, 100.0, 25.0);
}

#[test]
fn grid_column_flow() {
    // Column flow with 2 rows of 10: the third item starts a new implicit
    // 50px column.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(s())).collect();
    let root = t.node(
        with(grid(vec![], vec![px(10.0), px(10.0)]), |g| (g.auto_flow, g.auto_columns) = (GridAutoFlow::Column, px(50.0))),
        &items,
    );
    t.run(root, Definite(500.0), MaxContent);
    assert_rect(&t, items[1], 0.0, 10.0, 50.0, 10.0);
    assert_rect(&t, items[2], 50.0, 0.0, 50.0, 10.0);
}

#[test]
fn grid_gaps() {
    // 1fr 1fr in 210 with a 10 column gap: 100 each. Rows 20 + 5 gap + 20.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..4).map(|_| t.fixed(s(), 0.0, 20.0)).collect();
    let root = t.node(Style { gap: Size { width: 10.0, height: 5.0 }, ..grid(vec![Fr(1.0); 2], vec![]) }, &items);
    t.run(root, Definite(210.0), MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 210.0, 45.0);
    assert_rect(&t, items[1], 110.0, 0.0, 100.0, 20.0);
    assert_rect(&t, items[3], 110.0, 25.0, 100.0, 20.0);
}

// ---- alignment -----------------------------------------------------------------

#[test]
fn grid_item_alignment() {
    // Three 100x100 cells, 40x20 items.
    // A: justify-items center, align-items end -> (30, 80).
    // B: justify-self stretch -> full width; align-self center -> y 40.
    // C: margin-left auto pushes it to the end of the cell: 200 + 60.
    let mut t = Tree::default();
    let a = t.fixed(s(), 40.0, 20.0);
    let b = t.fixed(Style { justify_self: AlignSelf::Stretch, align_self: AlignSelf::Center, ..s() }, 40.0, 20.0);
    let c = t.fixed(Style { margin: Edges { left: Auto, ..Edges::all(Px(0.0)) }, ..s() }, 40.0, 20.0);
    let root = t.node(
        with(Style { align_items: AlignItems::FlexEnd, ..grid(vec![px(100.0); 3], vec![px(100.0)]) }, |g| g.justify_items = AlignItems::Center),
        &[a, b, c],
    );
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 30.0, 80.0, 40.0, 20.0);
    assert_rect(&t, b, 100.0, 40.0, 100.0, 20.0);
    assert_rect(&t, c, 260.0, 80.0, 40.0, 20.0);
}

#[test]
fn grid_content_distribution() {
    // 3 columns of 50 in 300, space-between: free 150 -> columns at 0, 125, 250.
    // 2 rows of 20 in 100, align-content center: offset 30 -> rows at 30, 50.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..6).map(|_| t.leaf(s())).collect();
    let root = t.node(
        Style {
            justify_content: JustifyContent::SpaceBetween,
            align_content: AlignContent::Center,
            ..Style { size: Size { width: Px(300.0), height: Px(100.0) }, ..grid(vec![px(50.0); 3], vec![px(20.0); 2]) }
        },
        &items,
    );
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, items[0], 0.0, 30.0, 50.0, 20.0);
    assert_rect(&t, items[2], 250.0, 30.0, 50.0, 20.0);
    assert_rect(&t, items[4], 125.0, 50.0, 50.0, 20.0);
}

// ---- misc ------------------------------------------------------------------------

#[test]
fn grid_scroll_content_size_absolute_and_hidden() {
    // 3 rows of 40 in a 100x50 scroll box: content height 120.
    // The absolute child sits at the padding-box corner; the hidden one is zero.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(s())).collect();
    let abs = t.leaf(Style { position: Position::Absolute, ..sized(10.0, 10.0) });
    let hidden = t.leaf(Style { display: Display::None, ..sized(10.0, 10.0) });
    let mut kids = items.clone();
    kids.extend([abs, hidden]);
    let root = t.node(
        with(Style { overflow: Overflow::Scroll, size: Size { width: Px(100.0), height: Px(50.0) }, ..grid(vec![px(100.0)], vec![]) }, |g| g.auto_rows = px(40.0)),
        &kids,
    );
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, items[2], 0.0, 80.0, 100.0, 40.0);
    assert_rect(&t, abs, 0.0, 0.0, 10.0, 10.0);
    assert_rect(&t, hidden, 0.0, 0.0, 0.0, 0.0);
    assert_eq!(t.layout(root).content_size, Size { width: 100.0, height: 120.0 });
}

#[test]
fn grid_fr_tracks_do_not_floor_at_the_padding_as_a_flex_basis() {
    // 1fr 1fr in 380: items with 20 and 23 px side padding are 190 each
    // (the padding is below the track's share), as in Chromium
    let mut t = Tree::default();
    let a = t.leaf(Style { padding: Edges::all(Px(20.0)), ..s() });
    let b = t.leaf(Style { padding: Edges::all(Px(23.0)), ..s() });
    let root = t.node(Style { size: Size { width: Px(380.0), height: Px(50.0) }, ..grid(vec![Fr(1.0), Fr(1.0)], vec![]) }, &[a, b]);
    t.run(root, MaxContent, MaxContent);
    assert_eq!((t.layout(a).rect.width, t.layout(b).rect.x, t.layout(b).rect.width), (190.0, 190.0, 190.0));
}

#[test]
fn grid_absolute_child_static_position_follows_self_alignment() {
    // CSS Grid 9.4: an absolute child with auto insets sits as the only
    // item of an area that is the grid's padding box, aligned by
    // justify-self / align-self (here from place-items: center).
    // Chromium (litty's probe abs-in-grid-center): a 1x1 child of a 44x44
    // grid is at 21.5 21.5, the in-flow 22x22 icon at 11 11.
    let mut t = Tree::default();
    let icon = t.leaf(sized(22.0, 22.0));
    let say = t.leaf(Style { position: Position::Absolute, ..sized(1.0, 1.0) });
    let root = t.node(
        with(Style { align_items: AlignItems::Center, size: Size { width: Px(44.0), height: Px(44.0) }, ..grid(vec![], vec![]) }, |g| {
            g.justify_items = AlignItems::Center
        }),
        &[icon, say],
    );
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, icon, 11.0, 11.0, 22.0, 22.0);
    assert_rect(&t, say, 21.5, 21.5, 1.0, 1.0);

    // the area is the padding box, not the content box: with padding
    // 10 left and 4 top, a border of 2 and justify-self: end and
    // align-self: center, a 10x10 child of a 100x60 grid is at
    // 100 - 2 - 10 = 88 and 2 + (56 - 10) / 2 = 25; an inset wins on its axis
    let mut t = Tree::default();
    let end = t.leaf(Style { position: Position::Absolute, justify_self: AlignSelf::FlexEnd, align_self: AlignSelf::Center, ..sized(10.0, 10.0) });
    let top = t.leaf(Style {
        position: Position::Absolute,
        justify_self: AlignSelf::Center,
        align_self: AlignSelf::Center,
        inset: Edges { top: Px(5.0), ..Edges::all(Auto) },
        ..sized(10.0, 10.0)
    });
    let stretch = t.leaf(Style { position: Position::Absolute, ..sized(10.0, 10.0) });
    let root = t.node(
        Style {
            size: Size { width: Px(100.0), height: Px(60.0) },
            padding: Edges { left: Px(10.0), top: Px(4.0), ..Edges::all(Px(0.0)) },
            border: Edges::all(2.0),
            ..grid(vec![], vec![])
        },
        &[end, top, stretch],
    );
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, end, 88.0, 25.0, 10.0, 10.0);
    assert_rect(&t, top, 45.0, 7.0, 10.0, 10.0);
    // (stretch, the default, is the start: the padding box's corner)
    assert_rect(&t, stretch, 2.0, 2.0, 10.0, 10.0);
}

#[test]
fn grid_degenerate_inputs_produce_no_nan() {
    let mut t = Tree::default();
    let a = t.leaf(at(GridPlacement::span(u32::MAX), GridPlacement::lines(i32::MIN, i32::MAX)));
    let b = t.text(at(GridPlacement::lines(0, 0), GridPlacement::span(0)), 3, 1);
    let root = t.node(
        with(Style { gap: Size { width: f32::NAN, height: -1.0 }, ..grid(vec![px(f32::INFINITY), Fr(-1.0), TrackSize::Percent(f32::NAN)], vec![]) }, |g| g.auto_rows = Fr(f32::NAN)),
        &[a, b],
    );
    t.run(root, Definite(100.0), MaxContent); // run() asserts every output is finite
    // An empty grid with explicit tracks still has their size.
    let empty = t.node(grid(vec![px(30.0), px(20.0)], vec![px(15.0)]), &[]);
    t.run(empty, MaxContent, MaxContent);
    assert_rect(&t, empty, 0.0, 0.0, 50.0, 15.0);
}

fn big_grid() -> (Tree, usize) {
    // 100 x 100 grid of text leaves: 10,001 nodes.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..10_000).map(|i| t.text(s(), 2 + i % 13, 2)).collect();
    let root = t.node(
        Style { gap: Size { width: 2.0, height: 2.0 }, ..grid(parse_tracks("repeat(100, 1fr)").unwrap(), vec![]) },
        &items,
    );
    (t, root)
}

#[test]
fn big_grid_measures_each_leaf_a_bounded_number_of_times() {
    let (mut t, root) = big_grid();
    t.run(root, Definite(1280.0), MaxContent);
    let per_leaf = t.measure_calls.get() as f32 / 10_000.0;
    // min-content width + height for the column width = 2.
    assert!(per_leaf <= 2.0, "{per_leaf} measure calls per leaf");
}

#[test]
#[ignore]
fn bench_grid_100x100() {
    let (mut t, root) = big_grid();
    let iters = 50;
    let mut best = f64::MAX;
    let mut total = 0.0;
    for _ in 0..iters {
        t.measure_calls.set(0);
        let start = rf_util::time::Instant::now();
        compute_layout(&mut t, root, Size { width: Definite(1280.0), height: MaxContent });
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        best = best.min(ms);
        total += ms;
    }
    println!(
        "100x100 grid (10,001 nodes): best {best:.3} ms, mean {:.3} ms, {} measure calls/run",
        total / iters as f64,
        t.measure_calls.get()
    );
}

/// `display: contents`: the cells of two rows are items of one grid, so
/// a cell can span both rows (a table's `rowspan`).
#[test]
fn display_contents_lends_its_children_to_the_grid() {
    let mut t = Tree::default();
    let cell = |t: &mut Tree, row: GridPlacement| t.fixed(Style { grid_row: row, ..s() }, 10.0, 20.0);
    let tall = cell(&mut t, GridPlacement { start: GridLine::Line(1), end: GridLine::Span(2) });
    let a = cell(&mut t, GridPlacement::lines(1, 2));
    let b = cell(&mut t, GridPlacement::lines(2, 3));
    let contents = Style { display: Display::Contents, ..s() };
    let row1 = t.node(contents.clone(), &[tall, a]);
    let row2 = t.node(contents, &[b]);
    let grid = grid(vec![TrackSize::Px(50.0), TrackSize::Px(50.0)], Vec::new());
    let root = t.node(grid, &[row1, row2]);
    t.run(root, Definite(100.0), MaxContent);
    // a row gets the box around its cells; the cells count from its corner
    assert_rect(&t, row1, 0.0, 0.0, 100.0, 40.0);
    assert_rect(&t, tall, 0.0, 0.0, 50.0, 40.0);
    assert_rect(&t, a, 50.0, 0.0, 50.0, 20.0);
    assert_rect(&t, row2, 50.0, 20.0, 50.0, 20.0);
    assert_rect(&t, b, 0.0, 0.0, 50.0, 20.0);
    assert_eq!(t.layout(root).rect.height, 40.0);
}

// ---- subgrid -------------------------------------------------------------------

/// A grid item at `col` / `row` that is a subgrid in `bits` (1: columns, 2: rows).
fn sub(bits: u8, col: GridPlacement, row: GridPlacement) -> Style {
    with(Style { grid_column: col, grid_row: row, ..grid(vec![], vec![]) }, |g| g.extra_mut().subgrid = bits)
}

#[test]
fn parse_subgrid() {
    let l = parse_track_list("subgrid [a] [b c][d]").unwrap();
    assert!(l.subgrid && l.tracks.is_empty());
    assert_eq!(l.names, vec![(name_hash("a"), 0), (name_hash("b"), 1), (name_hash("c"), 1), (name_hash("d"), 2)]);
    assert!(parse_track_list("SubGrid").unwrap().subgrid);
    for bad in ["subgrid 10px", "subgrid [a", "subgrid repeat(2, [a])", "subgridx"] {
        assert!(parse_track_list(bad).is_err(), "`{bad}` should not parse");
    }
    assert!(parse_tracks("subgrid").is_err(), "a plain track list has no subgrid");
    assert!(parse_track_list("masonry").unwrap_err().contains("masonry is not supported"));
}

#[test]
fn subgrid_shares_the_parent_tracks() {
    // 100px 1fr 50px in 400: the subgrid's three columns are 100, 250, 50
    let mut t = Tree::default();
    let kids: Vec<usize> = (0..3).map(|_| t.fixed(s(), 10.0, 20.0)).collect();
    let sg = t.node(sub(1, GridPlacement::lines(1, 4), GridPlacement::AUTO), &kids);
    let root = t.node(grid(vec![px(100.0), Fr(1.0), px(50.0)], vec![]), &[sg]);
    t.run(root, Definite(400.0), MaxContent);
    assert_rect(&t, sg, 0.0, 0.0, 400.0, 20.0);
    assert_rect(&t, kids[0], 0.0, 0.0, 100.0, 20.0);
    assert_rect(&t, kids[1], 100.0, 0.0, 250.0, 20.0);
    assert_rect(&t, kids[2], 350.0, 0.0, 50.0, 20.0);
}

#[test]
fn subgrid_items_size_the_parent_tracks() {
    // auto auto at max-content: column 1 = max(30, 80), column 2 = 20
    let mut t = Tree::default();
    let a = t.fixed(at(GridPlacement::lines(1, 2), GridPlacement::lines(1, 2)), 30.0, 10.0);
    let b = t.fixed(s(), 80.0, 10.0);
    let c = t.fixed(s(), 20.0, 10.0);
    let sg = t.node(sub(1, GridPlacement::lines(1, 3), GridPlacement::lines(2, 3)), &[b, c]);
    let root = t.node(grid(vec![TrackSize::Auto; 2], vec![]), &[a, sg]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 20.0);
    assert_rect(&t, a, 0.0, 0.0, 80.0, 10.0);
    assert_rect(&t, sg, 0.0, 10.0, 100.0, 10.0);
    assert_rect(&t, b, 0.0, 0.0, 80.0, 10.0);
    assert_rect(&t, c, 80.0, 0.0, 20.0, 10.0);
}

#[test]
fn subgrid_margin_border_and_padding_count_at_its_edges() {
    // padding-left 10 and margin-left 3 come on top of b (80) in column 1:
    // 93; border-right 5 on top of c (20) in column 2: 25
    let mut t = Tree::default();
    let a = t.fixed(at(GridPlacement::lines(1, 2), GridPlacement::lines(1, 2)), 30.0, 10.0);
    let b = t.fixed(s(), 80.0, 10.0);
    let c = t.fixed(s(), 20.0, 10.0);
    let mut st = sub(1, GridPlacement::lines(1, 3), GridPlacement::lines(2, 3));
    st.padding.left = Px(10.0);
    st.border.right = 5.0;
    st.margin.left = Px(3.0);
    let sg = t.node(st, &[b, c]);
    let root = t.node(grid(vec![TrackSize::Auto; 2], vec![]), &[a, sg]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 118.0, 20.0);
    assert_rect(&t, a, 0.0, 0.0, 93.0, 10.0);
    assert_rect(&t, sg, 3.0, 10.0, 115.0, 10.0);
    assert_rect(&t, b, 10.0, 0.0, 80.0, 10.0);
    assert_rect(&t, c, 90.0, 0.0, 20.0, 10.0);
}

#[test]
fn empty_subgrid_still_counts_its_padding() {
    let mut t = Tree::default();
    let mut st = sub(1, GridPlacement::AUTO, GridPlacement::AUTO);
    st.padding = Edges { left: Px(15.0), right: Px(5.0), top: Px(0.0), bottom: Px(0.0) };
    let sg = t.leaf(st);
    let root = t.node(grid(vec![TrackSize::Auto], vec![]), &[sg]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 20.0, 0.0);
}

#[test]
fn subgrid_sees_line_names_and_areas() {
    let named = |s: &str| parse_placement(s).unwrap();
    let mut t = Tree::default();
    let b = t.leaf(at(named("b / c"), GridPlacement::AUTO));
    let y = t.leaf(at(named("y / d"), GridPlacement::AUTO));
    let x = t.leaf(at(named("x"), GridPlacement::AUTO));
    let head = t.leaf(at(named("head"), GridPlacement::AUTO));
    let own = parse_track_list("subgrid [x] [y]").unwrap();
    // (its rows are its own)
    let sg = t.node(
        with(sub(1, GridPlacement::lines(1, 4), GridPlacement::AUTO), |g| {
            g.extra_mut().names[0] = own.names;
            g.auto_rows = px(10.0);
        }),
        &[b, y, x, head],
    );
    let list = parse_track_list("[a] 50px [b] 60px [c] 70px [d]").unwrap();
    let g = with(grid(list.tracks, vec![]), |g| {
        let e = g.extra_mut();
        e.names[0] = list.names;
        e.areas = parse_areas(r#""head head head""#).unwrap();
    });
    let root = t.node(g, &[sg]);
    t.run(root, Definite(180.0), MaxContent);
    assert_rect(&t, b, 50.0, 0.0, 60.0, 10.0);
    assert_rect(&t, y, 50.0, 10.0, 130.0, 10.0);
    assert_rect(&t, x, 0.0, 20.0, 50.0, 10.0);
    assert_rect(&t, head, 0.0, 30.0, 180.0, 10.0);
}

#[test]
fn subgrid_gaps_inherited_and_own() {
    let run = |own: Option<f32>| {
        let mut t = Tree::default();
        let kids: Vec<usize> = (0..3).map(|_| t.fixed(s(), 1.0, 10.0)).collect();
        let mut st = sub(1, GridPlacement::lines(1, 4), GridPlacement::AUTO);
        if let Some(g) = own {
            st.gap.width = g;
            st.grid_mut().extra_mut().own_gap = 1;
        }
        let sg = t.node(st, &kids);
        let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..grid(vec![px(50.0); 3], vec![]) }, &[sg]);
        t.run(root, Definite(170.0), MaxContent);
        kids.iter().map(|&k| (t.layout(k).rect.x, t.layout(k).rect.width)).collect::<Vec<_>>()
    };
    // `normal`: the parent's gap
    assert_eq!(run(None), vec![(0.0, 50.0), (60.0, 50.0), (120.0, 50.0)]);
    // its own gap of 20, put in the middle of the parent's gaps of 10
    assert_eq!(run(Some(20.0)), vec![(0.0, 45.0), (65.0, 40.0), (125.0, 45.0)]);
    // an own gap of 0 is a gap too
    assert_eq!(run(Some(0.0)), vec![(0.0, 55.0), (55.0, 60.0), (115.0, 55.0)]);

    // a larger gap of its own makes the parent's tracks larger: half of
    // the difference (30 - 10) / 2 on each inner side of an item
    let mut t = Tree::default();
    let kids: Vec<usize> = (0..2).map(|_| t.fixed(s(), 40.0, 10.0)).collect();
    let mut st = sub(1, GridPlacement::lines(1, 3), GridPlacement::AUTO);
    st.gap.width = 30.0;
    st.grid_mut().extra_mut().own_gap = 1;
    let sg = t.node(st, &kids);
    let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..grid(vec![TrackSize::Auto; 2], vec![]) }, &[sg]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 110.0, 10.0);
    assert_rect(&t, kids[0], 0.0, 0.0, 40.0, 10.0);
    assert_rect(&t, kids[1], 70.0, 0.0, 40.0, 10.0);
}

#[test]
fn nested_subgrids() {
    // a subgrid in a subgrid: the item of the inner one sizes column 3
    let mut t = Tree::default();
    let a = t.fixed(at(GridPlacement::lines(1, 2), GridPlacement::lines(2, 3)), 30.0, 10.0);
    let b = t.fixed(at(GridPlacement::lines(2, 3), GridPlacement::lines(2, 3)), 20.0, 10.0);
    let deep = t.fixed(at(GridPlacement::lines(2, 3), GridPlacement::AUTO), 90.0, 10.0);
    let inner = t.node(sub(1, GridPlacement::lines(2, 4), GridPlacement::AUTO), &[deep]);
    let outer = t.node(sub(1, GridPlacement::lines(1, 4), GridPlacement::lines(1, 2)), &[inner]);
    let root = t.node(grid(vec![TrackSize::Auto; 3], vec![]), &[outer, a, b]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 140.0, 20.0);
    assert_rect(&t, outer, 0.0, 0.0, 140.0, 10.0);
    assert_rect(&t, inner, 30.0, 0.0, 110.0, 10.0);
    assert_rect(&t, deep, 20.0, 0.0, 90.0, 10.0);
    assert_rect(&t, b, 30.0, 10.0, 20.0, 10.0);
}

#[test]
fn subgrid_rows_line_up_cards() {
    // two cards side by side, each a subgrid over both rows: the titles
    // and the bodies line up (rows 40 and 50)
    let mut t = Tree::default();
    let t1 = t.fixed(s(), 10.0, 20.0);
    let b1 = t.fixed(s(), 10.0, 50.0);
    let t2 = t.fixed(s(), 10.0, 40.0);
    let b2 = t.fixed(s(), 10.0, 30.0);
    let c1 = t.node(sub(2, GridPlacement::lines(1, 2), GridPlacement::lines(1, 3)), &[t1, b1]);
    let c2 = t.node(sub(2, GridPlacement::lines(2, 3), GridPlacement::lines(1, 3)), &[t2, b2]);
    let root = t.node(grid(vec![px(100.0); 2], vec![TrackSize::Auto; 2]), &[c1, c2]);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 90.0);
    assert_rect(&t, c2, 100.0, 0.0, 100.0, 90.0);
    assert_rect(&t, t1, 0.0, 0.0, 100.0, 40.0);
    assert_rect(&t, b1, 0.0, 40.0, 100.0, 50.0);
    assert_rect(&t, b2, 0.0, 40.0, 100.0, 50.0);
}

#[test]
fn subgrid_rows_with_text_that_wraps() {
    // the subgrid's own columns (not lent) decide how wide its text is,
    // and so how tall the shared row is: 80 chars in 100 px = 7 lines
    let mut t = Tree::default();
    let text = t.text(s(), 80, 4);
    let card = t.node(with(sub(2, GridPlacement::lines(1, 2), GridPlacement::lines(1, 2)), |g| g.columns = vec![px(100.0)]), &[text]);
    let other = t.fixed(at(GridPlacement::lines(2, 3), GridPlacement::lines(1, 2)), 10.0, 20.0);
    let root = t.node(grid(vec![px(300.0), px(100.0)], vec![TrackSize::Auto]), &[card, other]);
    t.run(root, Definite(400.0), MaxContent);
    assert_rect(&t, text, 0.0, 0.0, 100.0, 112.0);
    assert_rect(&t, other, 300.0, 0.0, 100.0, 112.0);
}

#[test]
fn subgrid_in_both_axes() {
    let mut t = Tree::default();
    let sizes = [(10.0, 10.0), (30.0, 20.0), (20.0, 30.0), (5.0, 5.0)];
    let kids: Vec<usize> = sizes.iter().map(|&(w, h)| t.fixed(s(), w, h)).collect();
    let sg = t.node(sub(3, GridPlacement::lines(1, 3), GridPlacement::lines(1, 3)), &kids);
    let root = t.node(grid(vec![TrackSize::Auto; 2], vec![TrackSize::Auto; 2]), &[sg]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 50.0, 50.0);
    assert_rect(&t, kids[0], 0.0, 0.0, 20.0, 20.0);
    assert_rect(&t, kids[1], 20.0, 0.0, 30.0, 20.0);
    assert_rect(&t, kids[2], 0.0, 20.0, 20.0, 30.0);
    assert_rect(&t, kids[3], 20.0, 20.0, 30.0, 30.0);
}

#[test]
fn subgrid_right_to_left() {
    let run = |sub_rtl: bool| {
        let mut t = Tree::default();
        let k = t.fixed(at(GridPlacement::lines(1, 2), GridPlacement::AUTO), 1.0, 10.0);
        let sg = t.node(Style { rtl: sub_rtl, ..sub(1, GridPlacement::lines(1, 4), GridPlacement::AUTO) }, &[k]);
        let root = t.node(Style { rtl: true, ..grid(vec![px(50.0), px(60.0), px(70.0)], vec![]) }, &[sg]);
        t.run(root, Definite(180.0), MaxContent);
        let r = t.layout(k).rect;
        (r.x, r.width)
    };
    // the same direction: its first column is the parent's first, at the right
    assert_eq!(run(true), (130.0, 50.0));
    // the other direction: its first column is at its left, the parent's last
    assert_eq!(run(false), (0.0, 70.0));
}

#[test]
fn subgrid_outside_a_grid_is_a_plain_grid() {
    let mut t = Tree::default();
    let kids: Vec<usize> = (0..2).map(|_| t.fixed(s(), 10.0, 20.0)).collect();
    let sg = t.node(sub(1, GridPlacement::AUTO, GridPlacement::AUTO), &kids);
    let root = t.node(s(), &[sg]);
    t.run(root, Definite(100.0), MaxContent);
    // `none`: one implicit column, a row for each item
    assert_rect(&t, kids[0], 0.0, 0.0, 10.0, 20.0);
    assert_rect(&t, kids[1], 0.0, 20.0, 10.0, 20.0);
}

#[test]
fn subgrid_makes_no_implicit_tracks() {
    let line = |a: i32| GridPlacement { start: GridLine::Line(a), end: GridLine::Auto };
    let mut t = Tree::default();
    let wide = t.leaf(at(GridPlacement::lines(3, 5), GridPlacement::AUTO));
    let far = t.leaf(at(line(5), GridPlacement::AUTO));
    let sg = t.node(with(sub(1, GridPlacement::lines(1, 3), GridPlacement::AUTO), |g| g.auto_rows = px(10.0)), &[wide, far]);
    let root = t.node(grid(vec![px(50.0); 3], vec![]), &[sg]);
    t.run(root, Definite(150.0), MaxContent);
    // a span of 2 at line 3 of 2 tracks: both tracks; line 5: the last track
    assert_rect(&t, wide, 0.0, 0.0, 100.0, 10.0);
    assert_rect(&t, far, 50.0, 10.0, 50.0, 10.0);
    assert_rect(&t, sg, 0.0, 0.0, 100.0, 20.0);
}

#[test]
fn subgrid_through_display_contents() {
    let mut t = Tree::default();
    let b = t.fixed(s(), 80.0, 10.0);
    let c = t.fixed(s(), 20.0, 10.0);
    let sg = t.node(sub(1, GridPlacement::lines(1, 3), GridPlacement::AUTO), &[b, c]);
    let wrap = t.node(Style { display: Display::Contents, ..s() }, &[sg]);
    let root = t.node(grid(vec![TrackSize::Auto; 2], vec![]), &[wrap]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, c, 80.0, 0.0, 20.0, 10.0);
}

#[test]
fn a_picture_with_a_percent_width_adds_nothing_to_a_min_content_track() {
    // columns `min-content max-content 1fr`; a picture of 120 x 60 with
    // `width: 100%` in each of the first two, a text in the third
    let mut t = Tree::default();
    let pct = || Style { size: Size { width: Percent(100.0), height: Auto }, ..s() };
    let a = t.image(pct(), 120.0, 60.0);
    let b = t.image(pct(), 120.0, 60.0);
    let c = t.text(s(), 4, 4);
    let root = t.node(Style { size: Size { width: Px(400.0), height: Auto }, ..grid(vec![MinC, MaxC, Fr(1.0)], vec![]) }, &[a, b, c]);
    t.run(root, MaxContent, MaxContent);
    // min-content: the percentage is of 0 (CSS Sizing 3, compressible);
    // max-content: the natural width
    assert_eq!(t.layout(a).rect.width, 0.0);
    assert_rect(&t, b, 0.0, 0.0, 120.0, 60.0);
    assert_eq!(t.layout(c).rect.x, 120.0);
    // a picture of a fixed width keeps its width in a min-content track
    let mut t = Tree::default();
    let a = t.image(Style { size: Size { width: Px(90.0), height: Auto }, ..s() }, 120.0, 60.0);
    let root = t.node(Style { size: Size { width: Px(400.0), height: Auto }, ..grid(vec![MinC, Fr(1.0)], vec![]) }, &[a]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 90.0, 45.0);
}
