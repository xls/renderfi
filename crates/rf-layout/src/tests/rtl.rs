//! Right-to-left layout (`Style::rtl`, CSS `direction: rtl`): what starts
//! at the left in the other tests starts at the right here.

use super::*;

fn rtl(style: Style) -> Style {
    Style { rtl: true, ..style }
}
fn margin(t: f32, r: f32, b: f32, l: f32) -> Edges<Dimension> {
    Edges { top: Px(t), right: Px(r), bottom: Px(b), left: Px(l) }
}

#[test]
fn row_places_items_right_to_left() {
    // The first item is at the right edge; margins and padding stay on
    // their own sides: 300 - 5 (padding right) - 10 (a's margin right) - 50.
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: margin(0.0, 10.0, 0.0, 20.0), ..sized(50.0, 20.0) });
    let b = t.leaf(sized(60.0, 30.0));
    let root = t.node(rtl(Style { padding: margin(0.0, 5.0, 0.0, 40.0), ..sized(300.0, 100.0) }), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 235.0, 0.0, 50.0, 20.0);
    // b: left of a's left margin: 235 - 20 - 60
    assert_rect(&t, b, 155.0, 0.0, 60.0, 30.0);
}

#[test]
fn row_reverse_runs_left_to_right_again() {
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 20.0));
    let b = t.leaf(sized(60.0, 30.0));
    let root = t.node(rtl(Style { flex_direction: FlexDirection::RowReverse, ..sized(300.0, 100.0) }), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 20.0);
    assert_rect(&t, b, 50.0, 0.0, 60.0, 30.0);
}

#[test]
fn justify_content_follows_the_direction() {
    // flex-end is the left side; space-between keeps the first item at the right
    let place = |j: JustifyContent| {
        let mut t = Tree::default();
        let a = t.leaf(sized(50.0, 20.0));
        let b = t.leaf(sized(50.0, 20.0));
        let root = t.node(rtl(Style { justify_content: j, ..sized(300.0, 100.0) }), &[a, b]);
        t.run(root, W, W);
        (t.layout(a).rect.x, t.layout(b).rect.x)
    };
    assert_eq!(place(JustifyContent::FlexStart), (250.0, 200.0));
    assert_eq!(place(JustifyContent::FlexEnd), (50.0, 0.0));
    assert_eq!(place(JustifyContent::SpaceBetween), (250.0, 0.0));
    assert_eq!(place(JustifyContent::Center), (150.0, 100.0));
}

#[test]
fn column_cross_axis_starts_at_the_right() {
    // align-items: flex-start is the right edge, flex-end the left one;
    // an auto margin on the left still pushes to the right.
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 20.0));
    let b = t.leaf(Style { align_self: AlignSelf::FlexEnd, ..sized(50.0, 20.0) });
    let c = t.leaf(Style { margin: Edges { right: Auto, ..margin(0.0, 0.0, 0.0, 0.0) }, ..sized(50.0, 20.0) });
    let d = t.leaf(height(20.0));
    let root = t.node(
        rtl(Style { align_items: AlignItems::FlexStart, padding: margin(0.0, 10.0, 0.0, 30.0), ..Style { size: Size { width: Px(300.0), height: Px(200.0) }, ..col() } }),
        &[a, b, c, d],
    );
    t.run(root, W, W);
    assert_rect(&t, a, 240.0, 0.0, 50.0, 20.0);
    assert_rect(&t, b, 30.0, 20.0, 50.0, 20.0);
    assert_rect(&t, c, 30.0, 40.0, 50.0, 20.0);
    // an item without a width has its content width, at the right
    assert_eq!(t.layout(d).rect.x + t.layout(d).rect.width, 290.0);
    // stretch fills the content box as before
    let mut t = Tree::default();
    let a = t.leaf(height(20.0));
    let root = t.node(rtl(Style { size: Size { width: Px(300.0), height: Px(200.0) }, ..col() }), &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 300.0, 20.0);
}

#[test]
fn blocks_sit_at_the_right() {
    // A block of width 100 in 300: at the right; both margins auto still
    // center it, and a right auto margin pushes it left.
    let mut t = Tree::default();
    let auto = Edges { top: Px(0.0), right: Auto, bottom: Px(0.0), left: Auto };
    let a = t.leaf(sized(100.0, 10.0));
    let b = t.leaf(Style { margin: auto, ..sized(100.0, 10.0) });
    let c = t.leaf(Style { margin: Edges { left: Px(0.0), ..auto }, ..sized(100.0, 10.0) });
    let d = t.leaf(Style { margin: margin(0.0, 10.0, 0.0, 10.0), ..sized(100.0, 10.0) });
    let root = t.node(rtl(Style { display: Display::Block, ..s() }), &[a, b, c, d]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 200.0, 0.0, 100.0, 10.0);
    assert_rect(&t, b, 100.0, 10.0, 100.0, 10.0);
    assert_rect(&t, c, 0.0, 20.0, 100.0, 10.0);
    assert_rect(&t, d, 190.0, 30.0, 100.0, 10.0);
}

#[test]
fn grid_columns_run_right_to_left() {
    // Columns 100 and 50 in 300: the first column is at the right.
    let mut t = Tree::default();
    let a = t.leaf(s());
    let b = t.leaf(s());
    // an item smaller than its area starts at the right of the area
    let c = t.leaf(Style { justify_self: AlignSelf::FlexStart, ..sized(20.0, 10.0) });
    let root = t.node(
        rtl(Style {
            display: Display::Grid,
            grid: Some(Box::new(GridTemplate { columns: vec![TrackSize::Px(100.0), TrackSize::Px(50.0)], rows: vec![TrackSize::Px(40.0), TrackSize::Px(40.0)], ..GridTemplate::DEFAULT })),
            ..sized(300.0, 80.0)
        }),
        &[a, b, c],
    );
    t.run(root, W, W);
    assert_rect(&t, a, 200.0, 0.0, 100.0, 40.0);
    assert_rect(&t, b, 150.0, 0.0, 50.0, 40.0);
    assert_rect(&t, c, 280.0, 40.0, 20.0, 10.0);
}

#[test]
fn absolute_boxes_start_at_the_right() {
    let abs = |style: Style| Style { position: Position::Absolute, rtl: true, ..style };
    let mut t = Tree::default();
    // no insets: the right edge of the padding box's content
    let a = t.leaf(abs(sized(40.0, 10.0)));
    // both insets and a width: the right one wins
    let b = t.leaf(abs(Style { inset: Edges { left: Px(5.0), right: Px(15.0), top: Auto, bottom: Auto }, ..sized(40.0, 10.0) }));
    // only left: as always
    let c = t.leaf(abs(Style { inset: Edges { left: Px(5.0), right: Auto, top: Auto, bottom: Auto }, ..sized(40.0, 10.0) }));
    let root = t.node(rtl(Style { padding: margin(0.0, 20.0, 0.0, 0.0), ..sized(300.0, 100.0) }), &[a, b, c]);
    t.run(root, W, W);
    assert_rect(&t, a, 240.0, 0.0, 40.0, 10.0);
    assert_rect(&t, b, 245.0, 0.0, 40.0, 10.0);
    assert_rect(&t, c, 5.0, 0.0, 40.0, 10.0);
}
