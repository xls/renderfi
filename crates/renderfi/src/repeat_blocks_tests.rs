//! A `<repeat>` whose rows are blocks and inline content, with no words
//! beside it, is the content of a block: its blocks stay blocks, its
//! inline content is a line of its own after them (gap 400). Beside words
//! it is a piece of the line (gap 150).

use crate::*;

const CSS: &str = "<link rel=\"preset\" href=\"html\"><body style=\"margin: 0; font: 16px sans-serif\"><style>
.col { width: 140px; font-size: 0 }
p { margin: 16px 0 0; height: 20px; font-size: 16px }
.cta { display: inline-flex; height: 20px; margin-top: 16px; font-size: 16px }
</style><div class=\"col\" style=\"height: 0\"></div>";

fn twin(before: &str) -> String {
    format!("{CSS}<div id=\"a\" class=\"col\">{before}<repeat each={{rows}}><show when={{item.n != \"c\"}}><p>one</p></show><show when={{item.n == \"c\"}}><a class=\"cta\">go</a></show></repeat></div></body>")
}

fn written(before: &str, rows: &[&str]) -> String {
    let body: String = rows.iter().map(|n| if *n == "c" { "<a class=\"cta\">go</a>" } else { "<p>one</p>" }).collect();
    format!("{CSS}<div id=\"a\" class=\"col\">{before}{body}</div></body>")
}

fn build(src: &str, rows: &[&str]) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_list("rows", rows.iter().enumerate().map(|(i, n)| Row::new(format!("r{i}")).with("n", *n)).collect());
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

/// The boxes of `#a` and of the elements (`p` and `a`) in order. (The
/// blocks have no font size: a link alone after the blocks is a line in
/// the twin and a box of its own written out, a seam of the template
/// test's module docs, which differ by the strut of the line.)
fn boxes(ui: &Ui) -> Vec<(f32, f32, f32, f32)> {
    let mut out = vec![rect(ui, "a")];
    for sel in ["p", "a"] {
        out.extend(ui.select(sel).unwrap().into_iter().map(|n| {
            let r = ui.layout(n).unwrap().rect;
            (r.x, r.y, r.width, r.height)
        }));
    }
    out
}

#[test]
fn blocks_and_inline_rows_lay_out_as_written_out() {
    let steps: &[&[&str]] = &[&["a", "b", "c"], &["c", "a"], &["a", "c", "b"], &["c"], &["a"], &[], &["a", "b", "c"]];
    for before in ["", "words "] {
        let mut ui = build(&twin(before), steps[0]);
        for (k, rows) in steps.iter().enumerate() {
            if k > 0 {
                ui.set_list("rows", rows.iter().enumerate().map(|(i, n)| Row::new(format!("r{i}")).with("n", *n)).collect());
                ui.update(300.0, 300.0);
            }
            let flat = build(&written(before, rows), &[]);
            if before.is_empty() {
                // (no words beside the repeat: the blocks are blocks, as written out)
                assert_eq!(boxes(&ui), boxes(&flat), "step {k} {rows:?}\n{}\n{}", ui.dump_tree(), flat.dump_tree());
            }
            assert_eq!(ui.select("p").unwrap().len(), flat.select("p").unwrap().len());
        }
    }
    // the probe's case: the first paragraph's margin collapses through #a
    let ui = build(&twin(""), &["a", "b", "c"]);
    assert_eq!(rect(&ui, "a").1, 16.0, "{}", ui.dump_tree());
}
