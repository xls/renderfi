//! The CSS cascade in the engine: `!important` and the `style` attribute,
//! `revert-layer`, `all`, `inherit` of computed values, and transitions
//! above keyframe animations.

use crate::*;
use rf_layout as L;

/// A UI with `css`, a root box and one child per entry of `children`
/// (type, style). Returns the UI, the root and the children.
fn page(css: &str, root_style: &str, children: &[(&str, &str)]) -> (Ui, NodeId, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", root_style).unwrap();
    let kids = children.iter().map(|(ty, style)| ui.add(Some(root), ty, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    (ui, root, kids)
}

fn width(ui: &Ui, n: NodeId) -> L::Dimension {
    ui.layout(n).unwrap().style.layout.size.width
}

#[test]
fn an_important_rule_wins_over_the_style_attribute() {
    let (mut ui, _, k) = page(".a { width: 70px !important; height: 5px }", "align-items: flex-start", &[("box", "class: a; width: 10px; height: 9px")]);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(70.0), "an !important rule beats the style attribute");
    assert_eq!(ui.layout(k[0]).unwrap().style.layout.size.height, L::Dimension::Px(9.0), "a normal rule does not");
    // the same for a value set from code
    ui.set(k[0], "width", "20px").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(70.0));
    // `!important` in the style attribute wins over the rule
    ui.set_style(k[0], "width: 15px !important").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(15.0));
    // a plain value later takes the important one's place, and loses to the rule again
    ui.set_style(k[0], "width: 25px").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(70.0));
    // the rule goes: the node's own value shows
    ui.set(k[0], "class", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(25.0));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn the_style_attribute_takes_inherit_and_shorthands_with_important() {
    let (mut ui, root, k) = page(".a { margin: 3px !important }", "width: 120px; align-items: flex-start", &[("box", "class: a; width: inherit; margin: 9px !important")]);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(120.0), "inherit in the style attribute");
    assert_eq!(ui.layout(k[0]).unwrap().style.layout.margin.left, L::Dimension::Px(9.0), "an important shorthand in the style attribute");
    ui.set_style(root, "width: 90px").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(90.0), "follows the parent");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn revert_layer_goes_back_to_the_layer_before() {
    let (ui, _, k) = page(
        "@layer base, theme;
         @layer base { .a { width: 30px } }
         @layer theme { .a { width: 50px } .b { width: revert-layer } }
         .c { width: revert-layer }",
        "align-items: flex-start",
        &[("box", "class: a b"), ("box", "class: a c"), ("box", "class: c")],
    );
    assert_eq!(width(&ui, k[0]), L::Dimension::Px(30.0), "theme goes back to base");
    assert_eq!(width(&ui, k[1]), L::Dimension::Px(50.0), "no layer goes back to the last layer");
    assert_eq!(width(&ui, k[2]), L::Dimension::Auto, "no layer before: revert");
}

#[test]
fn all_sets_every_css_property() {
    let mut ui = Ui::with_threads(1);
    ui.context_mut().add_type("card", "box", "", &[("padding-left", Value::from("6px")), ("width", Value::from("50px"))], Vec::new()).unwrap();
    ui.set_stylesheet(
        "main",
        ".p { color: #ff0000; width: 200px; direction: rtl }
         card { height: 7px; opacity: 0.5 }
         .unset { all: unset; height: 3px }
         .initial { all: initial }
         .inherit { all: inherit }
         .revert { opacity: 0.2; all: revert }",
    )
    .unwrap();
    let root = ui.add(None, "box", "class: p; display: block").unwrap();
    let kids: Vec<NodeId> = ["unset", "initial", "inherit", "revert"].iter().map(|c| ui.add(Some(root), "card", &format!("class: {c}")).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let s = |n: NodeId| ui.layout(n).unwrap().style.clone();
    // unset: inherited properties inherit, the others take the base type's defaults
    let u = s(kids[0]);
    assert_eq!((u.text.color, u.layout.size.width, u.layout.size.height, u.paint.opacity), (0xFFFF_0000, L::Dimension::Auto, L::Dimension::Px(3.0), 1.0));
    assert_eq!(u.layout.padding.left, L::Dimension::Px(0.0));
    assert!(u.text.rtl, "direction is not set by all");
    // initial: also the inherited ones take the defaults
    let i = s(kids[1]);
    assert_ne!(i.text.color, 0xFFFF_0000);
    assert_eq!(i.layout.size.width, L::Dimension::Auto);
    // inherit: the parent's
    assert_eq!(s(kids[2]).layout.size.width, L::Dimension::Px(200.0));
    // revert: as if no rule were there: the type's defaults
    let r = s(kids[3]);
    assert_eq!((r.layout.size.width, r.paint.opacity), (L::Dimension::Px(50.0), 1.0));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn inherit_takes_the_computed_length_of_the_parent() {
    let (ui, _, k) = page(".p { font-size: 10px; padding-left: 2em; width: 4em } .c { font-size: 20px; padding-left: inherit; width: inherit }", "", &[("box", "class: p")]);
    let _ = k;
    let mut ui = ui;
    let c = ui.add(Some(k[0]), "box", "class: c").unwrap();
    ui.update(400.0, 300.0);
    let l = ui.layout(c).unwrap();
    assert_eq!(l.style.layout.padding.left, L::Dimension::Px(20.0), "2em of the parent's font size, not of the child's");
    assert_eq!(l.style.layout.size.width, L::Dimension::Px(40.0));
}

#[test]
fn important_in_keyframes_is_ignored() {
    let (mut ui, _, k) = page("@keyframes k { from { width: 40px !important; height: 8px } to { width: 40px !important; height: 8px } } .a { width: 10px; height: 2px; animation: k 10s paused }", "align-items: flex-start", &[("box", "class: a")]);
    ui.update(400.0, 300.0);
    let l = ui.layout(k[0]).unwrap();
    assert_eq!((l.style.layout.size.width, l.style.layout.size.height), (L::Dimension::Px(10.0), L::Dimension::Px(8.0)));
}

#[test]
fn a_running_transition_wins_over_a_keyframe_animation() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "main",
        "@keyframes hold { from { width: 50px } to { width: 50px } }
         .a { width: 10px; height: 4px; transition: width 10s linear; animation: hold 100s paused }
         .a.wide { width: 110px }",
    )
    .unwrap();
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    let a = ui.add(Some(root), "box", "class: a").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 50.0, "the animation wins over the cascade");
    ui.set(a, "class", "a wide").unwrap();
    ui.update(400.0, 300.0);
    // the transition runs from the cascade's 10px (not the animated 50px) to 110px
    ui.set_time(5.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 60.0, "the transition wins while it runs");
    ui.set_time(11.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 50.0, "when it is over the animation shows again");
    // the animation's frames start no transition
    assert!(ui.take_warnings().is_empty());
}
