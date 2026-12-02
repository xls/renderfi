//! A positioned box in the anonymous text after a positioned block is
//! painted after that block, as its sibling would be (gap 361).

use crate::*;

const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
<style>
.frame { position: relative; width: 200px; height: 100px; margin: 8px }
.shot { position: relative; height: 100%; background: #333 }
.chip { position: absolute; top: 10px; left: 10px; padding: 6px 10px; background: white; font: 700 12px sans-serif }
</style>
<div class="frame"><div class="shot"></div><span id="a" class="chip">Technology</span><show when={s}><span>x</span></show></div>
</body>"#;

fn build(s: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("s", s);
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    ui
}

/// The chip is drawn over the grey block and is the topmost node there,
/// with the show off and on, after updates as after a new build.
#[test]
fn a_positioned_box_after_a_positioned_block_is_drawn_over_it() {
    let check = |ui: &mut Ui, what: &str| {
        let chip = ui.find("a").unwrap();
        let px = ui.render(300, 200, 1.0).pixel(20, 20) & 0xFF_FFFF;
        assert_eq!(px, 0xffffff, "{what}: the chip is drawn\n{}", ui.dump_tree());
        assert_eq!(ui.node_at(20.0, 20.0), Some(chip), "{what}: the chip is on top");
    };
    let mut inc = build(false);
    check(&mut inc, "off");
    for (k, s) in [true, false, true].into_iter().enumerate() {
        inc.set_data("s", s);
        inc.update(300.0, 200.0);
        check(&mut inc, &format!("step {k}"));
        check(&mut build(s), &format!("step {k}, a new build"));
    }
}
