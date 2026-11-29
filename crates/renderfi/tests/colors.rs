//! CSS colors in styles: the color spaces of CSS Color 4 (`lab()`, `lch()`,
//! `color()`), relative colors, `light-dark()` with `color-scheme`, and
//! what a change of the app's color scheme styles again.

use renderfi::{ColorScheme, Ui};

/// Lay out `markup` with `css` in a 400 x 300 window. No warnings allowed.
fn page(css: &str, markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("case", css).unwrap_or_else(|e| panic!("{e:?}"));
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
    ui
}

fn text_color(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap_or_else(|| panic!("no {id}"))).unwrap().style.text.color
}

fn background(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap()).unwrap().style.paint.background
}

fn border(ui: &Ui, id: &str) -> u32 {
    ui.layout(ui.find(id).unwrap()).unwrap().style.paint.border_color
}

#[test]
fn the_color_spaces_of_css_color_4() {
    let ui = page(
        "#lab { color: lab(100 0 0) } #lch { color: lch(0 0 0) } #p3 { color: color(display-p3 0.9175 0.2003 0.1386) }
         #xyz { color: color(xyz 0.9505 1 1.089) } #mix { color: color-mix(in xyz, red, blue) } #lin { color: color-mix(in srgb-linear, red, blue) }",
        r#"<box><text id="lab">a</text><text id="lch">b</text><text id="p3">c</text><text id="xyz">d</text><text id="mix">e</text><text id="lin">f</text></box>"#,
    );
    assert_eq!(text_color(&ui, "lab"), 0xFFFF_FFFF);
    assert_eq!(text_color(&ui, "lch"), 0xFF00_0000);
    assert_eq!(text_color(&ui, "p3"), 0xFFFF_0000);
    assert_eq!(text_color(&ui, "xyz"), 0xFFFF_FFFF);
    assert_eq!(text_color(&ui, "mix"), text_color(&ui, "lin"));
}

#[test]
fn relative_colors_read_variables_and_current_color() {
    let ui = page(
        ":root { --brand: #336699 }
         #a { color: rgb(from var(--brand) calc(r * 2) g b) }
         #b { color: red; border-color: rgb(from currentColor r g b / 50%); background-color: color-mix(in srgb, currentColor, blue) }
         #c { color: blue } #c > text { color: rgb(from currentColor r g b / 50%) }
         #d { color: oklch(from var(--brand) l c h) }",
        r#"<box><text id="a">a</text><box id="b"/><box id="c"><text id="ct">c</text></box><text id="d">d</text></box>"#,
    );
    assert_eq!(text_color(&ui, "a"), 0xFF66_6699);
    assert_eq!(border(&ui, "b"), 0x80FF_0000, "currentColor is the node's own color");
    assert_eq!(background(&ui, "b"), 0xFF80_0080);
    assert_eq!(text_color(&ui, "ct"), 0x8000_00FF, "for color itself: the parent's");
    assert_eq!(text_color(&ui, "d"), 0xFF33_6699);
}

#[test]
fn light_dark_follows_color_scheme_and_the_app() {
    let mut ui = page(
        ":root { --fg: light-dark(black, white) }
         .card { color: light-dark(#111111, #eeeeee); background-color: light-dark(white, black); border-color: var(--fg) }
         .light { color-scheme: light } .dark { color-scheme: only dark } .both { color-scheme: light dark }",
        r#"<box><box id="a" class="card"/><box class="light"><box id="b" class="card"/></box><box class="dark"><box id="c" class="card"/></box><box class="both"><box id="d" class="card"/></box></box>"#,
    );
    // the app is light: normal and `light dark` take the light side
    assert_eq!((text_color(&ui, "a"), background(&ui, "a"), border(&ui, "a")), (0xFF11_1111, 0xFFFF_FFFF, 0xFF00_0000));
    assert_eq!(text_color(&ui, "b"), 0xFF11_1111);
    assert_eq!((text_color(&ui, "c"), background(&ui, "c")), (0xFFEE_EEEE, 0xFF00_0000), "only dark: the dark side");
    assert_eq!(text_color(&ui, "d"), 0xFF11_1111);
    // the app turns dark: every node that does not choose a side follows
    ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
    ui.update(400.0, 300.0);
    assert_eq!((text_color(&ui, "a"), background(&ui, "a"), border(&ui, "a")), (0xFFEE_EEEE, 0xFF00_0000, 0xFFFF_FFFF));
    assert_eq!(text_color(&ui, "b"), 0xFF11_1111, "color-scheme: light keeps the light side");
    assert_eq!(text_color(&ui, "c"), 0xFFEE_EEEE);
    assert_eq!(text_color(&ui, "d"), 0xFFEE_EEEE);
    // and back through the system's scheme
    ui.set_preferred_color_scheme(None);
    ui.set_system_color_scheme(ColorScheme::Light);
    ui.update(400.0, 300.0);
    assert_eq!(text_color(&ui, "a"), 0xFF11_1111);
}

#[test]
fn light_dark_works_in_shadows_borders_and_set_values() {
    let mut ui = page(
        "#a { border: 2px solid light-dark(red, blue); box-shadow: 0 0 4px light-dark(red, blue) }",
        r#"<box><box id="a"/><box id="b"/></box>"#,
    );
    let b = ui.find("b").unwrap();
    ui.set(b, "background-color", "light-dark(red, blue)").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(background(&ui, "b"), 0xFFFF_0000);
    assert_eq!(border(&ui, "a"), 0xFFFF_0000);
    ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
    ui.update(400.0, 300.0);
    assert_eq!(background(&ui, "b"), 0xFF00_00FF);
    assert_eq!(border(&ui, "a"), 0xFF00_00FF);
    // a value that is not a color is refused
    assert!(ui.set(b, "background-color", "light-dark(red)").is_err());
}

#[test]
fn a_new_scheme_styles_nodes_only_when_a_style_reads_it() {
    let rows: String = (0..50).map(|i| format!(r#"<box id="r{i}" class="row"/>"#)).collect();
    let markup = format!("<box>{rows}</box>");
    // no light-dark(): a new scheme styles nothing
    let mut ui = page(".row { height: 4; background-color: #808080 }", &markup);
    ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
    let stats = ui.update(400.0, 300.0);
    assert_eq!(stats.styled, 0, "nothing reads the scheme");
    // with light-dark(): the nodes are styled again and take the dark side
    let mut ui = page(".row { height: 4; background-color: light-dark(white, black) }", &markup);
    ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
    let stats = ui.update(400.0, 300.0);
    assert!(stats.styled >= 50, "{}", stats.styled);
    assert_eq!(background(&ui, "r7"), 0xFF00_0000);
}

#[test]
fn color_scheme_is_inherited_and_changes_restyle_the_subtree() {
    let mut ui = page(".x { color: light-dark(red, blue) }", r#"<box id="top"><box><text id="t" class="x">t</text></box></box>"#);
    assert_eq!(text_color(&ui, "t"), 0xFFFF_0000);
    let top = ui.find("top").unwrap();
    ui.set(top, "color-scheme", "dark").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(text_color(&ui, "t"), 0xFF00_00FF);
    ui.set(top, "color-scheme", "normal").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(text_color(&ui, "t"), 0xFFFF_0000);
}
