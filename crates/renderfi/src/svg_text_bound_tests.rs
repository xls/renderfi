//! A text with bindings inside an inline svg (`<text>{n}</text>`): it is
//! drawn with the value, follows the data, and the dump measures it.

use crate::Ui;

/// Two pictures side by side, 80 px each: a text written in (`left`), and
/// a text with bindings (`right`), each cut out of a square by a mask.
fn page(left: &str, right: &str) -> String {
    let svg = |id: &str, text: &str| {
        format!(
            r##"<svg width="80" height="80" viewBox="0 0 640 640"><mask id="{id}" maskUnits="userSpaceOnUse" x="0" y="0" width="640" height="640"><rect x="0" y="0" width="640" height="640" fill="#fff"/><text class="t{id}" x="320" y="420" text-anchor="middle" font-weight="900" font-size="400" fill="#000">{text}</text></mask><rect x="0" y="0" width="640" height="640" fill="currentColor" mask="url(#{id})"/></svg>"##
        )
    };
    format!("<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\" bindings>\n<body style=\"margin: 0; background: #ed9ee5; color: #000\">{}{}</body>", svg("a", left), svg("b", right))
}

fn load(src: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    ui
}

/// The right square drawn as the left one, pixel by pixel.
fn same_squares(ui: &mut Ui) -> bool {
    let s = ui.render(200, 100, 1.0);
    let mut cut = 0;
    for y in 0..80 {
        for x in 0..80 {
            if s.pixel(x, y) != s.pixel(x + 80, y) {
                return false;
            }
            cut += (s.pixel(x, y) & 0xff > 0x80) as u32;
        }
    }
    // (the text is cut out: some pink shows)
    cut > 100
}

#[test]
fn a_bound_text_in_an_svg_text_is_drawn_with_its_value_and_follows_it() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("n", 6);
    let root = ui.load_markup(&page("6", "{n}")).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    assert!(same_squares(&mut ui), "the bound 6 is drawn as the written 6");
    // a new value: as a page with that value written in
    ui.set_data("n", 17);
    ui.update(200.0, 100.0);
    let late = ui.render(200, 100, 1.0);
    let mut fresh = load(&page("6", "17"));
    let fresh = fresh.render(200, 100, 1.0);
    for y in 0..80 {
        for x in 80..160 {
            assert_eq!(late.pixel(x, y), fresh.pixel(x, y), "{x},{y}");
        }
    }
    // a template with text around the binding, and an expression
    ui.set_data("n", 3);
    let mut t = Ui::with_threads(1);
    t.set_data("n", 3);
    let root = t.load_markup(&page("x4", "x{n + 1}")).unwrap();
    t.set_root(root).unwrap();
    t.update(200.0, 100.0);
    assert!(same_squares(&mut t));
}

/// The dump measures the text with its value (the gap 84 text box): the
/// same box as the text written in.
#[test]
fn the_box_of_a_bound_svg_text_is_the_one_of_its_value() {
    let src = "<!DOCTYPE html>\n<link rel=\"preset\" href=\"html\" bindings>\n<body style=\"margin: 0\"><svg viewBox=\"0 0 100 20\" width=\"200\" height=\"40\"><text class=\"a\" x=\"10\" y=\"15\" font-size=\"12\">BETA</text><text class=\"b\" x=\"60\" y=\"15\" font-size=\"12\">{word}</text></svg></body>";
    let mut ui = Ui::with_threads(1);
    ui.set_data("word", "BETA");
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let size = |ui: &Ui, key: &str| {
        let dump = ui.dump_tree();
        let line = dump.lines().find(|l| l.trim_start().starts_with('~') && l.split_whitespace().any(|w| w == key)).unwrap_or_else(|| panic!("{dump}")).to_string();
        let inner = &line[line.find('[').unwrap() + 1..line.find(']').unwrap()];
        inner.split(' ').nth(2).unwrap().to_string()
    };
    assert_eq!(size(&ui, ".a"), size(&ui, ".b"));
    ui.set_data("word", "BETA BETA");
    ui.update(300.0, 100.0);
    let (a, b) = (size(&ui, ".a"), size(&ui, ".b"));
    let w = |s: &str| s.split('x').next().unwrap().parse::<f32>().unwrap();
    assert!(w(&b) > 2.0 * w(&a), "{a} {b}");
}
