//! Spaces between templates that show nothing make no line and no item
//! (gap 291).

use crate::*;

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}\n{}", ui.dump_tree()))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

const ROWS: &str = r#"<link rel="preset" href="html"><body style="margin: 0; font: 12px sans-serif">
<div id="f" style="display: flex; align-items: center; width: 200px; height: 36px"><span id="s" style="display: flex; gap: 4px 16px"> <show when={a}><span id="a">3</span></show> <show when={b}><span id="b">4</span></show> </span><span id="z" style="width: 20px; height: 36px"></span></div>
<div id="g" style="display: grid; grid-template-columns: 1fr 1fr"> <show when={a}><i>x</i></show> <show when={b}><i>y</i></show> </div>
<div id="d"><show when={a}><p style="margin: 0">p</p></show> <show when={b}><p style="margin: 0">q</p></show></div>
</body>"#;

fn rows(a: bool, b: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("a", a);
    ui.set_data("b", b);
    let root = ui.load_markup(ROWS).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui
}

/// The spaces between shows that are off: the flex box is 0 x 0 in the
/// middle of its row, the grid and the block are 0 high; as the shows
/// turn on and off an update equals a new build.
#[test]
fn spaces_between_templates_that_show_nothing_make_nothing() {
    let ui = rows(false, false);
    assert_eq!(rect(&ui, "s"), (0.0, 18.0, 0.0, 0.0), "{}", ui.dump_tree());
    assert_eq!(rect(&ui, "g").3, 0.0, "{}", ui.dump_tree());
    assert_eq!(rect(&ui, "d").3, 0.0, "{}", ui.dump_tree());
    let mut inc = rows(false, false);
    for (k, (a, b)) in [(true, false), (false, false), (true, true), (false, true), (false, false)].into_iter().enumerate() {
        inc.set_data("a", a);
        inc.set_data("b", b);
        inc.update(300.0, 300.0);
        let fresh = rows(a, b);
        assert_eq!(inc.dump_tree(), fresh.dump_tree(), "step {k}");
        if a || b {
            assert!(rect(&inc, "s").3 > 10.0, "step {k}");
        }
    }
}
