//! A rule that sets one side of a border (`border-left-width`, or
//! `border-right: 2px solid var(--c)`) must not change the style of other
//! nodes: the sheet's rule index then expands `border-color` and the other
//! shorthands into the longhands, and the result has to be the same style.

use renderfi::Ui;

const MARKUP: &str = r#"<box id="r" style="width: 200; height: 200">
  <box id="a" class="a" style="width: 20; height: 20"/>
  <box id="b" class="b" style="width: 20; height: 20"/>
  <box id="c" style="width: 20; height: 20; border-width: 1; border-color: #f00"/>
</box>"#;

fn paint(css: &str) -> Vec<String> {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", css).unwrap();
    let root = ui.load_markup(MARKUP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ["a", "b", "c"]
        .iter()
        .map(|id| {
            let l = ui.layout(ui.find(id).unwrap()).unwrap();
            format!("{id} {:?} {:?} {:?}", l.style.paint, l.style.layout.border, l.rect)
        })
        .collect()
}

#[test]
fn a_rule_with_one_side_changes_no_other_node() {
    let base = ".a { border-width: 1; border-color: #0f0 } .b { border-width: 2; border-style: dashed; border-color: #00f }";
    let want = paint(base);
    for extra in [
        ".zz { border-left-width: 1 }",
        ".zz { border-right: 2px solid #fff }",
        ".zz { border-bottom: 2px solid var(--c) } :root { --c: red }",
        ".zz { border-right: 2px solid var(--c) } :root { --c: red }",
    ] {
        assert_eq!(paint(&format!("{base} {extra}")), want, "{extra}");
    }
}
