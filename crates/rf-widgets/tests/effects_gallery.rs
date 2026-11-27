//! The effects gallery (examples/effects): the page loads without a
//! warning, its moving parts move, and its pictures are goldens (the tree
//! as text and a hash of the pixels; the picture goes to out/golden when
//! it changed).

#[path = "../../../examples/effects/demo.rs"]
mod demo;

use demo::{Gallery, SIZE, node};
use renderfi::Ui;
use rf_render::Cmd;
use rf_testkit::Golden;

fn open() -> (Ui, Gallery) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let mut g = demo::load(&mut ui);
    g.settle(&mut ui, 2.0);
    (ui, g)
}

fn golden() -> Golden {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

fn picture(ui: &mut Ui, name: &str) {
    let (w, h) = SIZE;
    golden().check(name).text("txt", &ui.dump_tree()).hash(&ui.render(w as u32, h as u32, 1.0)).finish();
}

#[test]
fn the_gallery_loads_and_draws_without_warnings() {
    let (mut ui, _g) = open();
    let (w, h) = SIZE;
    ui.render(w as u32, h as u32, 1.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    // every kind of effect is in the list
    fn count(cmds: &[Cmd], what: &dyn Fn(&Cmd) -> bool) -> usize {
        cmds.iter().map(|c| what(c) as usize + if let Cmd::List { list, .. } = c { count(&list.cmds, what) } else { 0 }).sum()
    }
    let list = ui.display_list().clone();
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::Backdrop { .. })) >= 1, "the glass panel");
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::PushLayer(l) if l.blend != rf_render::BlendMode::Normal)) == 4, "four blend modes");
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::PushLayer(l) if l.mask.is_some())) >= 2, "two masks");
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::PushTransform3d { .. })) >= 3, "the card and the turned slides");
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::StyledBox(_))) >= 10, "gradients, sides and corners");
    assert!(count(&list.cmds, &|c| matches!(c, Cmd::BoxShadow(_))) >= 3, "inset and cut shadows");
}

#[test]
fn golden_gallery() {
    let (mut ui, _g) = open();
    picture(&mut ui, "effects-gallery");
}

#[test]
fn the_control_morphs_into_a_pill_and_back() {
    let (mut ui, mut g) = open();
    let control = node(&ui, "morph");
    let size = |ui: &Ui| ui.layout(control).map(|l| (l.rect.width, l.rect.height)).unwrap();
    assert_eq!(size(&ui), (52.0, 52.0));
    g.click(&mut ui, control);
    // half way: everything is between the two looks
    g.settle(&mut ui, 0.2);
    let l = ui.layout(control).unwrap();
    let (w, h) = (l.rect.width, l.rect.height);
    assert!(w > 60.0 && w < 220.0 && h < 52.0 && h > 44.0, "{w} x {h}");
    let ps = &l.style.paint;
    assert!(ps.border_radius > 8.0 && ps.border_radius < 22.0, "{}", ps.border_radius);
    let d = ps.deco.as_ref().expect("decorations");
    assert_eq!(d.shadows.len(), 2);
    assert!(d.shadows[1].inset && d.shadows[1].color >> 24 > 0 && d.shadows[1].color >> 24 < 0x50, "the inset shadow comes in: {:?}", d.shadows[1]);
    assert!(d.outline.width > 0.0 && d.outline.width < 3.0 && d.outline.offset > 0.0 && d.outline.offset < 4.0, "{:?}", d.outline);
    assert!(l.style.text.weight > 400 && l.style.text.weight < 700, "{}", l.style.text.weight);
    assert!(ui.is_animating());
    picture(&mut ui, "effects-morph-half");
    // the end: the pill
    g.settle(&mut ui, 2.0);
    assert_eq!(size(&ui), (230.0, 44.0));
    assert!(!ui.is_animating());
    picture(&mut ui, "effects-morph-open");
    // and back
    g.click(&mut ui, control);
    g.settle(&mut ui, 2.0);
    assert_eq!(size(&ui), (52.0, 52.0));
    assert!(ui.layout(control).unwrap().style.paint.effects.is_none(), "the blur is gone");
}

#[test]
fn the_card_flips() {
    let (mut ui, mut g) = open();
    let card = node(&ui, "card");
    g.click(&mut ui, card);
    // a third of the way: the front is seen from the side
    g.settle(&mut ui, 0.2);
    assert!(ui.is_animating(), "the card turns");
    picture(&mut ui, "effects-card-half");
    g.settle(&mut ui, 2.0);
    assert!(ui.has_class(card, "flipped") && !ui.is_animating());
}
