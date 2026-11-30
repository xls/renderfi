//! The columns demo of the showcase with real text, at every width its
//! animation goes through: the flow must change step by step, never jump.

use crate::*;

const CSS: &str = "
    .article { display: block; width: 360; columns: 12em 4; column-gap: 2em; font-size: 13 }
    .article > .headline { column-span: all; font-size: 20; font-weight: bold; margin: 0 0 10 0 }
    .article > text { margin: 0 0 10 0; line-height: 1.4 }
";

const MARKUP: &str = r#"<box style="flex-direction: column; align-items: flex-start">
  <box id="article" class="article">
    <text class="headline">Columns that flow</text>
    <text>Columns flow from one to the next as on the web: the children of the box go into the first column until it is full, then into the next.</text>
    <text>A paragraph that does not fit breaks between two of its lines, with two lines at least on each side; one with break-inside: avoid stays whole.</text>
    <text>The columns are balanced: they get the same height, as small as the content allows.</text>
    <text>The width of this article animates, so the number of columns changes as it goes: column-width asks for at least 12em per column.</text>
    <text>A rule runs down the middle of each gap between two columns that have content. It takes no space.</text>
    <text>Changes in one child balance the whole box again; the cost is one pass over its children.</text>
  </box>
</box>"#;

fn page() -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", CSS).unwrap();
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    let article = ui.find("article").unwrap();
    (ui, article)
}

/// Where the paragraphs went: per paragraph its pieces as (left edge from
/// the article, lines), and the height of the article.
fn flow(ui: &Ui, article: NodeId) -> (Vec<Vec<(i32, usize)>>, f32) {
    let a = ui.layout(article).unwrap().rect;
    let kids = ui.context().node(article).unwrap().children.clone();
    let mut out = Vec::new();
    for &k in &kids[1..] {
        let l = ui.layout(k).unwrap();
        let t = l.text.as_ref().unwrap();
        // the box has the height of the lines it shows
        let lines_h: f32 = t.lines.iter().map(|ln| ln.height).sum();
        if t.pieces.is_empty() {
            assert!((l.rect.height - lines_h.ceil()).abs() < 0.01, "a box of {} for {} lines of {lines_h} px", l.rect.height, t.lines.len());
        }
        let mut starts = vec![(0usize, 0.0f32)];
        starts.extend(t.pieces.iter().map(|p| (p.line, p.dx)));
        let pieces = (0..starts.len())
            .map(|i| {
                let end = starts.get(i + 1).map_or(t.lines.len(), |n| n.0);
                ((l.rect.x - a.x + starts[i].1).round() as i32, end - starts[i].0)
            })
            .collect();
        out.push(pieces);
    }
    (out, a.height)
}

#[test]
fn the_columns_demo_flows_step_by_step_as_its_width_animates() {
    let (mut ui, article) = page();
    let mut last: Option<(usize, f32)> = None;
    for w in 360..=760 {
        ui.set_style(article, &format!("width: {w}")).unwrap();
        ui.update(1000.0, 800.0);
        let (pieces, h) = flow(&ui, article);
        // the same as a page laid out from nothing at this width
        let (mut fresh, fa) = page();
        fresh.set_style(fa, &format!("width: {w}")).unwrap();
        fresh.update(1000.0, 800.0);
        assert_eq!((&pieces, h), (&flow(&fresh, fa).0, flow(&fresh, fa).1), "width {w}");
        // in order: a piece is never left of the one before it
        let xs: Vec<i32> = pieces.iter().flatten().map(|p| p.0).collect();
        assert!(xs.windows(2).all(|p| p[0] <= p[1]), "width {w}: {pieces:?}");
        // with as many columns as one px narrower, the columns are not taller
        let columns = xs.iter().collect::<std::collections::BTreeSet<_>>().len();
        if let Some((c, before)) = last
            && c == columns
        {
            assert!(h <= before + 0.01, "width {w}: {h} high, {before} one px narrower ({pieces:?})");
        }
        last = Some((columns, h));
    }
}

/// Cards in columns: a box with children breaks between its children, as
/// on the web; with `break-inside: avoid` it moves whole.
#[test]
fn boxes_with_children_flow_across_columns() {
    let markup = |avoid: &str| {
        format!(
            r#"<box style="flex-direction: column; align-items: flex-start">
              <box id="cols" style="display: block; width: 210; columns: 2; column-gap: 10">
                <box id="card" style="display: block; {avoid}">
                  <box id="a" style="height: 40"/><box id="b" style="height: 40"/><box id="c" style="height: 40; background-color: #ff0000"/><box id="d" style="height: 40"/>
                </box>
              </box>
            </box>"#
        )
    };
    let lay = |avoid: &str| {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&markup(avoid)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 400.0);
        ui
    };
    let ui = lay("");
    let at = |ui: &Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        (r.x, r.y)
    };
    // the card breaks after its second child: c and d are in the second column
    assert_eq!(at(&ui, "a"), (0.0, 0.0));
    assert_eq!(at(&ui, "b"), (0.0, 40.0));
    assert_eq!(at(&ui, "c"), (110.0, 0.0));
    assert_eq!(at(&ui, "d"), (110.0, 40.0));
    assert_eq!(ui.layout(ui.find("cols").unwrap()).unwrap().rect.height, 80.0, "balanced");
    assert_eq!(ui.layout(ui.find("card").unwrap()).unwrap().rect.height, 80.0, "the card's box is its first piece");
    // the moved child is drawn and hit in its column
    let mut ui = ui;
    assert_eq!(ui.render(400, 400, 1.0).pixel(120, 10), 0xffff_0000);
    assert_eq!(ui.hit_test(120.0, 10.0), ui.find("c"));
    // break-inside: avoid keeps it whole, in one column
    let ui = lay("break-inside: avoid");
    assert_eq!(at(&ui, "c"), (0.0, 80.0));
    assert_eq!(ui.layout(ui.find("cols").unwrap()).unwrap().rect.height, 160.0);
    // a second layout (nothing changed) and a change of the width keep the flow right
    let mut ui = lay("");
    ui.update(400.0, 400.0);
    assert_eq!(at(&ui, "c"), (110.0, 0.0));
    let cols = ui.find("cols").unwrap();
    ui.set_style(cols, "width: 320").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(at(&ui, "c"), (165.0, 0.0));
    ui.set_style(cols, "width: 210").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(at(&ui, "d"), (110.0, 40.0));
}
