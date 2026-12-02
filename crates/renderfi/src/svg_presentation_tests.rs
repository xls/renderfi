//! The presentation attributes of an inline `<svg>` (`color`, `fill` ...)
//! have the lowest priority, as in a browser: every CSS rule wins over
//! them, even a universal one; they win over what the svg inherits.

use crate::Ui;

/// A page with `css` and an 18 x 18 svg `#s` per entry of `attrs` (its
/// attributes), each with a rect filled currentColor.
fn page(css: &str, attrs: &[&str]) -> Ui {
    let svgs: String = attrs.iter().enumerate().map(|(i, a)| format!(r#"<svg id="s{i}" viewBox="0 0 18 18" width="18" height="18" {a}><rect width="18" height="18" fill="currentColor"/></svg>"#)).collect();
    let src = format!("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\">\n<html><head><style>svg {{ display: block }} {css}</style></head><body style=\"margin: 0; color: #000000; background: #ffffff\">{svgs}</body></html>");
    let mut ui = Ui::with_threads(1);
    ui.set_data("ink", "#00ff00");
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 200.0);
    ui
}

fn color(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap()).unwrap().style.text.color & 0xff_ffff
}

#[test]
fn every_rule_wins_over_the_color_attribute_of_an_svg() {
    let attrs = [r#"color="rgb(120 120 120)""#, r#"class="r" color="rgb(120 120 120)""#, r#"color="rgb(120 120 120)" style="color: #0000ff""#, r#"color="rgb(var(--g))" style="--g: 1 2 3""#, r#"color={ink}"#, r#"class="r" color={ink}"#];
    let mut ui = page(".r { color: #ff0000 }", &attrs);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    // the attribute wins over what the svg inherits (black)
    assert_eq!(color(&ui, "s0"), 0x787878);
    // a rule wins over it, the style attribute too
    assert_eq!(color(&ui, "s1"), 0xff0000);
    assert_eq!(color(&ui, "s2"), 0x0000ff);
    assert_eq!(color(&ui, "s3"), 0x010203, "var() in the attribute");
    // bound to data: the same rank
    assert_eq!(color(&ui, "s4"), 0x00ff00);
    assert_eq!(color(&ui, "s5"), 0xff0000);
    ui.set_data("ink", "#ffff00");
    ui.update(100.0, 200.0);
    assert_eq!((color(&ui, "s4"), color(&ui, "s5")), (0xffff00, 0xff0000));
    // currentColor of the shapes inside is the svg's color
    let s = ui.render(100, 200, 1.0);
    assert_eq!((s.pixel(9, 9) & 0xff_ffff, s.pixel(9, 27) & 0xff_ffff, s.pixel(9, 81) & 0xff_ffff), (0x787878, 0xff0000, 0xffff00));
    // a universal rule wins too
    let ui = page("* { color: #ff00ff }", &attrs[..1]);
    assert_eq!(color(&ui, "s0"), 0xff00ff);
}

/// The other presentation attributes of the svg's box (`opacity`,
/// `visibility`, `display`) and the paint ones of the picture's root
/// (`fill`) lose to a rule too.
#[test]
fn rules_win_over_the_other_presentation_attributes_of_an_svg() {
    let ui = page(".r { opacity: 1; fill: #00ff00 } .h { display: block }", &[r#"class="r" opacity="0.5""#, r#"opacity="0.5""#, r#"class="h" display="none""#]);
    let op = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().style.paint.opacity;
    assert_eq!((op("s0"), op("s1")), (1.0, 0.5));
    assert!(ui.layout(ui.find("s2").unwrap()).unwrap().rect.height > 0.0, "the rule shows it");
}
