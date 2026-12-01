//! The provider on a UI with the widgets: what it offers in markup and in
//! CSS, hover docs, colors, and how it follows the registry.

use renderfi::{Kind, PropDesc, TypeDesc, Ui, Value};
use rf_complete::{Completion, ItemKind, Language, Provider, SpanKind};

fn ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    ui
}

/// The list at the `|` of `text`.
fn at(p: &mut Provider, ui: &Ui, language: Language, text: &str) -> Option<Completion> {
    let offset = text.find('|').expect("a | marks the place");
    let text = text.replace('|', "");
    p.complete(ui, language, &text, offset)
}

fn markup(p: &mut Provider, ui: &Ui, text: &str) -> Completion {
    at(p, ui, Language::Markup, text).unwrap_or_else(|| panic!("no list at {text}"))
}

fn css(p: &mut Provider, ui: &Ui, text: &str) -> Completion {
    at(p, ui, Language::Css, text).unwrap_or_else(|| panic!("no list at {text}"))
}

fn has(list: &Completion, labels: &[&str]) {
    for l in labels {
        assert!(list.item(l).is_some(), "{l} is missing from {:?}", &list.labels()[..list.items.len().min(12)]);
    }
}

fn has_not(list: &Completion, labels: &[&str]) {
    for l in labels {
        assert!(list.item(l).is_none(), "{l} must not be offered");
    }
}

#[test]
fn tag_names_come_from_the_registry() {
    let (ui, mut p) = (ui(), Provider::new());
    let list = markup(&mut p, &ui, "<box>\n  <|");
    has(&list, &["box", "text", "image", "slider", "checkbox", "code-editor", "color-picker", "/box"]);
    // the nodes a widget makes for itself are not written in markup
    has_not(&list, &["slider-thumb", "popup", "node"]);
    let slider = list.item("slider").unwrap();
    assert_eq!(slider.kind, ItemKind::Tag);
    assert_eq!(slider.detail, "widget");
    assert!(slider.doc.starts_with("<slider>  widget"), "{}", slider.doc);
    assert!(slider.doc.lines().count() >= 2, "the doc of the registry: {}", slider.doc);
    assert_eq!(list.item("box").unwrap().detail, "element");
    // the typed part is replaced
    let list = markup(&mut p, &ui, "<box><sli|");
    assert_eq!((list.start, list.end), (6, 9));
}

#[test]
fn attributes_of_the_type_and_the_css_properties() {
    let (ui, mut p) = (ui(), Provider::new());
    let list = markup(&mut p, &ui, "<slider |");
    has(&list, &["value", "min", "max", "step", "on-change", "id", "class", "align-items", "width", "background-color"]);
    let value = list.item("value").unwrap();
    assert_eq!(value.kind, ItemKind::Attribute);
    assert_eq!(value.detail, "float");
    assert_eq!(value.text(), "value=\"\"");
    assert_eq!(value.caret_back, 1, "the caret goes between the quotes");
    assert!(value.again, "then the values are offered");
    assert!(value.doc.starts_with("value: float"), "{}", value.doc);
    assert_eq!(list.item("on-change").unwrap().kind, ItemKind::Event);
    // an attribute the tag has is not offered again
    let list = markup(&mut p, &ui, "<slider value=\"3\" min=\"0\" m|");
    has_not(&list, &["value", "min"]);
    has(&list, &["max"]);
    assert_eq!(list.start, "<slider value=\"3\" min=\"0\" ".len());
    // a bool can stand alone
    let list = markup(&mut p, &ui, "<code-editor |");
    assert_eq!(list.item("minimap").unwrap().text(), "minimap");
    // a type the registry does not know still gets the CSS properties
    has(&markup(&mut p, &ui, "<nope |"), &["width"]);
}

#[test]
fn attribute_values() {
    let (ui, mut p) = (ui(), Provider::new());
    // an enum: its words, with the doc of the property
    let list = markup(&mut p, &ui, "<box align-items=\"|\"/>");
    has(&list, &["flex-start", "center", "flex-end", "stretch"]);
    has_not(&list, &["inherit"]);
    let center = list.item("center").unwrap();
    assert_eq!(center.kind, ItemKind::Value);
    assert!(center.doc.starts_with("align-items: enum"), "{}", center.doc);
    let list = markup(&mut p, &ui, "<box flex-direction='col|");
    has(&list, &["row", "column"]);
    assert_eq!(list.start, "<box flex-direction='".len());
    // a bool
    assert_eq!(markup(&mut p, &ui, "<code-editor minimap=\"|").labels(), ["true", "false"]);
    // a color: the picker, functions and names
    let list = markup(&mut p, &ui, "<box background-color=\"|");
    has(&list, &["Pick a color...", "rgb()", "hsl()", "tomato", "transparent"]);
    assert_eq!(list.item("tomato").unwrap().color, Some(0xFFFF_6347));
    assert_eq!(list.item("Pick a color...").unwrap().kind, ItemKind::Picker);
    // a number: units
    let list = markup(&mut p, &ui, "<box width=\"12|");
    has(&list, &["12px", "12%", "12em"]);
    // a hex color being typed is left alone
    assert!(at(&mut p, &ui, Language::Markup, "<box color=\"#f|").is_none());
    // the style attribute is CSS
    let list = markup(&mut p, &ui, "<box style=\"flex-direction: column; al|");
    has(&list, &["align-items", "align-self"]);
    assert_eq!(list.item("align-items").unwrap().text(), "align-items: ");
    has(&markup(&mut p, &ui, "<box style=\"display: |"), &["flex", "none", "grid"]);
}

#[test]
fn closing_tags() {
    let (ui, mut p) = (ui(), Provider::new());
    let list = markup(&mut p, &ui, "<box>\n  <text>Hi</text>\n  <image src=\"a.png\"/>\n  <button><text>x</|");
    assert_eq!(list.labels(), ["text", "button", "box"], "the open elements, innermost first");
    assert_eq!(list.items[0].text(), "text>");
    assert_eq!(list.items[0].kind, ItemKind::CloseTag);
    // after `<`, the closing tag of the open element is the first item
    let list = markup(&mut p, &ui, "<box><text>Hi</text><|");
    assert_eq!(list.items[0].label, "/box");
    // a `>` in a quoted value does not end the tag
    has(&markup(&mut p, &ui, "<box tooltip=\"a > b\" |"), &["id"]);
}

#[test]
fn components_and_user_widgets_appear_after_they_are_registered() {
    let (mut ui, mut p) = (ui(), Provider::new());
    let before = markup(&mut p, &ui, "<|");
    has_not(&before, &["gauge", "card", "ui.badge"]);
    assert_eq!(p.catalog_builds(), 1);
    markup(&mut p, &ui, "<b|");
    assert_eq!(p.catalog_builds(), 1, "the catalog is kept while the registry stays");

    // a widget a plugin registers at run time
    let desc = TypeDesc {
        name: "gauge".into(),
        base: Some("box".into()),
        doc: "A round gauge with a needle.".into(),
        props: vec![
            PropDesc::new("level", Kind::Float, 0.5).with_doc("Where the needle points, from 0 to 1."),
            PropDesc::new("shape", Kind::Enum(vec![ui.context().intern("round"), ui.context().intern("half")]), Value::from("round")).with_doc("A full circle or the upper half."),
            PropDesc::new("needle-color", Kind::Color, Value::Color(0xFFFF_0000)),
        ],
        events: Vec::new(),
    };
    ui.context_mut().register_type(desc).unwrap();
    let list = markup(&mut p, &ui, "<|");
    assert_eq!(p.catalog_builds(), 2, "a new registry: a new catalog");
    let gauge = list.item("gauge").expect("the new widget completes");
    assert_eq!(gauge.detail, "widget");
    assert!(gauge.doc.contains("A round gauge with a needle."));
    let attrs = markup(&mut p, &ui, "<gauge |");
    assert_eq!(attrs.item("level").unwrap().doc, "level: float, default `0.5`\n\nWhere the needle points, from 0 to 1.");
    assert_eq!(markup(&mut p, &ui, "<gauge shape=\"|").labels(), ["round", "half"]);
    has(&markup(&mut p, &ui, "<gauge needle-color=\"|"), &["Pick a color...", "red"]);
    // the type is a selector in CSS too
    has(&css(&mut p, &ui, "ga|"), &["gauge"]);
    let h = p.hover(&ui, Language::Markup, "<gauge level=\"1\"/>", 3).unwrap();
    assert_eq!((h.start, h.end), (1, 6));
    assert!(h.text.contains("A round gauge with a needle."));

    // a markup component
    ui.load_components("<component name=\"card\" scoped props=\"title tone:enum(calm|loud)=calm\"><text part=\"heading\" text={title}/></component>").unwrap();
    let list = markup(&mut p, &ui, "<|");
    assert_eq!(p.catalog_builds(), 3);
    let card = list.item("card").unwrap();
    assert_eq!((card.kind, card.detail.as_str()), (ItemKind::Component, "component"));
    has(&markup(&mut p, &ui, "<card |"), &["title", "tone"]);
    assert_eq!(markup(&mut p, &ui, "<card tone=\"|").labels(), ["calm", "loud"]);
}

#[test]
fn css_properties_and_values() {
    let (ui, mut p) = (ui(), Provider::new());
    let list = css(&mut p, &ui, ".a {\n  |");
    has(&list, &["align-items", "background-color", "border", "margin", "padding", "transition", "width", "opacity", "flex"]);
    let ai = list.item("align-items").unwrap();
    assert_eq!((ai.kind, ai.detail.as_str(), ai.text()), (ItemKind::Property, "enum", "align-items: "));
    assert!(ai.again);
    assert!(ai.doc.starts_with("align-items: enum"), "{}", ai.doc);
    assert_eq!(list.item("border").unwrap().detail, "shorthand");
    // the typed part of a name
    let list = css(&mut p, &ui, ".a { color: red; back|");
    assert_eq!(list.start, ".a { color: red; ".len());
    // values: the words of the property, then what every property takes
    let list = css(&mut p, &ui, ".a { align-items: |");
    has(&list, &["flex-start", "center", "stretch", "var()", "inherit"]);
    has_not(&list, &["red", "px"]);
    let list = css(&mut p, &ui, ".a { display: fl|");
    has(&list, &["flex", "none"]);
    assert_eq!(list.start, ".a { display: ".len());
    // colors
    let list = css(&mut p, &ui, ".a { background-color: |");
    has(&list, &["Pick a color...", "rgb()", "hsl()", "hwb()", "oklch()", "color-mix()", "var()", "rebeccapurple", "transparent"]);
    assert_eq!(list.item("rgb()").unwrap().caret_back, 1);
    // a shorthand takes the words and the colors of its parts
    has(&css(&mut p, &ui, ".a { border: 1px |"), &["solid", "dashed", "red"]);
    // units after a number
    assert_eq!(&css(&mut p, &ui, ".a { width: 10|").labels()[..3], ["10px", "10%", "10em"]);
    assert_eq!(css(&mut p, &ui, ".a { transition-duration: 2|").labels(), ["2s", "2ms"]);
    // nothing inside a comment, a string or a color function
    assert!(at(&mut p, &ui, Language::Css, ".a { /* col| */ }").is_none());
    assert!(at(&mut p, &ui, Language::Css, ".a { color: rgb(1|").is_none());
    assert!(at(&mut p, &ui, Language::Css, ".a { color: #a|").is_none());
    // a rule inside an at-rule
    has(&css(&mut p, &ui, "@media (min-width: 600px) {\n  .a { fl|"), &["flex-direction"]);
    has(&css(&mut p, &ui, "@media (min-width: 600px) {\n  sli|"), &["slider"]);
}

#[test]
fn css_selectors() {
    let (mut ui, mut p) = (ui(), Provider::new());
    ui.set_stylesheet("app", ".card { color: red } #main .title:hover { color: blue } card::part(heading) { color: red }").unwrap();
    let root = ui.load_markup("<box id=\"page\" class=\"shell wide\"><text class=\"note\">Hi</text></box>").unwrap();
    ui.set_root(root).unwrap();
    p.set_markup("<box class=\"draft\" id=\"sheet\"/>");
    // types: elements, widgets and the parts of widgets
    let list = css(&mut p, &ui, "|");
    has(&list, &["box", "slider", "slider-thumb", "@media", "@keyframes"]);
    has(&css(&mut p, &ui, ".a { color: red }\nsli|"), &["slider", "slider-thumb"]);
    // classes: of the stylesheets, the running tree and the markup given
    let list = css(&mut p, &ui, ".|");
    has(&list, &["card", "title", "shell", "wide", "note", "draft"]);
    assert!(list.items.iter().all(|i| i.kind == ItemKind::Class));
    let list = css(&mut p, &ui, "box > .sh|");
    assert_eq!(list.start, "box > .".len());
    // ids
    has(&css(&mut p, &ui, "#|"), &["main", "page", "sheet"]);
    // pseudo-classes and pseudo-elements
    let list = css(&mut p, &ui, "button:|");
    has(&list, &["hover", "active", "focus-visible", "disabled", "checked", "nth-child()", "not()"]);
    assert_eq!(list.item("not()").unwrap().caret_back, 1);
    has(&css(&mut p, &ui, "box::|"), &["part()", "before", "after"]);
    // the parts of a widget, and of a component (from the stylesheets)
    let list = css(&mut p, &ui, "slider::part(|");
    has(&list, &["thumb"]);
    assert!(list.items.iter().all(|i| i.kind == ItemKind::Part));
    has(&css(&mut p, &ui, "slider:hover::part(|"), &["thumb"]);
    has(&css(&mut p, &ui, "card::part(|"), &["heading"]);
    // at-rules
    let list = css(&mut p, &ui, "@me|");
    assert_eq!(list.item("@media").unwrap().text(), "media ");
}

#[test]
fn variables_of_the_stylesheets() {
    let (mut ui, mut p) = (ui(), Provider::new());
    ui.set_stylesheet("theme", ":root { --brand: #4a8cff; --brand-soft: var(--brand); --brand-gap: 12px }").unwrap();
    let list = css(&mut p, &ui, ".a { color: var(--|");
    let names: Vec<&str> = list.labels().into_iter().filter(|l| l.starts_with("--brand")).collect();
    assert_eq!(names, ["--brand", "--brand-gap", "--brand-soft"]);
    assert_eq!(list.start, ".a { color: var(".len());
    let brand = list.item("--brand").unwrap();
    assert_eq!((brand.kind, brand.detail.as_str(), brand.color), (ItemKind::Variable, "#4a8cff", Some(0xFF4A_8CFF)));
    assert_eq!(list.item("--brand-soft").unwrap().color, Some(0xFF4A_8CFF), "a variable of a variable");
    assert_eq!(list.item("--brand-gap").unwrap().color, None);
    assert_eq!(p.variables(&ui).iter().find(|v| v.name == "--brand").map(|v| v.sheet.as_str()), Some("theme"));
    // for a color property, the variables that are colors come as var(...)
    let list = css(&mut p, &ui, ".a { color: |");
    assert_eq!(list.item("--brand").unwrap().text(), "var(--brand)");
    assert!(list.item("--brand-gap").is_none());
    assert!(css(&mut p, &ui, ".a { width: |").item("--brand-gap").is_some());
    // a stylesheet that changes is read again
    ui.set_stylesheet("theme", ":root { --ink: black }").unwrap();
    let list = css(&mut p, &ui, ".a { color: var(--|");
    assert!(list.item("--ink").is_some() && list.item("--brand").is_none());
    // hover
    let text = ".a { color: var(--ink) }";
    let h = p.hover(&ui, Language::Css, text, text.find("--ink").unwrap() + 3).unwrap();
    assert!(h.text.starts_with("--ink: black\n"), "{}", h.text);
    assert_eq!(&text[h.start..h.end], "--ink");
}

#[test]
fn bindings_actions_and_assets() {
    let (mut ui, mut p) = (ui(), Provider::new());
    ui.set_data("scene.title", "Mars");
    ui.set_data("scene.count", 3);
    let root = ui.load_markup("<box><button on-click=\"scene.add\"><text text={scene.title}/></button></box>").unwrap();
    ui.set_root(root).unwrap();
    // binding names
    let list = markup(&mut p, &ui, "<text text={sc|");
    has(&list, &["scene.title", "scene.count"]);
    assert_eq!(list.start, "<text text={".len());
    assert!(list.items.iter().all(|i| i.kind == ItemKind::Binding));
    has(&markup(&mut p, &ui, "<text text=\"{|"), &["scene.title"]);
    has(&markup(&mut p, &ui, "<text>Count: {scene.|"), &["scene.count"]);
    // action names: the ones the tree uses and the ones the app gave
    p.set_actions(["scene.remove"]);
    let list = markup(&mut p, &ui, "<button on-click=\"|");
    assert_eq!(list.labels(), ["scene.add", "scene.remove"]);
    // asset paths, by what the attribute takes
    let dir = std::env::temp_dir().join(format!("rf-complete-assets-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("img")).unwrap();
    for f in ["img/logo.png", "img/photo.jpg", "main.rfml", "theme.css", "body.ttf"] {
        std::fs::write(dir.join(f), b"x").unwrap();
    }
    ui.set_assets(renderfi::DirAssets::new(&dir));
    assert_eq!(markup(&mut p, &ui, "<image src=\"|").labels(), ["img/logo.png", "img/photo.jpg"]);
    assert_eq!(markup(&mut p, &ui, "<include src=\"|").labels(), ["main.rfml"]);
    assert_eq!(markup(&mut p, &ui, "<link href=\"|").labels(), ["main.rfml", "theme.css"]);
    let list = css(&mut p, &ui, ".a { background-image: url(im|");
    assert_eq!(list.labels(), ["img/logo.png", "img/photo.jpg"]);
    assert_eq!(list.start, ".a { background-image: url(".len());
    assert_eq!(css(&mut p, &ui, "@font-face { src: url(\"|").labels(), ["body.ttf"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hover_docs() {
    let (ui, mut p) = (ui(), Provider::new());
    let text = "<slider value=\"3\" align-items=\"center\"/>";
    let hover = |p: &mut Provider, word: &str| {
        let at = text.find(word).unwrap() + 1;
        p.hover(&ui, Language::Markup, text, at).map(|h| (text[h.start..h.end].to_string(), h.text))
    };
    let (word, doc) = hover(&mut p, "slider").unwrap();
    assert_eq!(word, "slider");
    assert!(doc.starts_with("<slider>  widget, a "), "{doc}");
    let (word, doc) = hover(&mut p, "value").unwrap();
    assert_eq!(word, "value");
    assert!(doc.starts_with("value: float"), "{doc}");
    let (word, doc) = hover(&mut p, "align-items").unwrap();
    assert_eq!(word, "align-items");
    assert!(doc.starts_with("align-items: enum"), "{doc}");
    let (word, doc) = hover(&mut p, "center").unwrap();
    assert_eq!(word, "center");
    assert!(doc.starts_with("center: a value of align-items"), "{doc}");
    assert!(hover(&mut p, "3").is_none());

    let css_text = "slider:hover > .x {\n  flex-direction: column;\n  border: 1px solid red;\n}";
    let hover = |p: &mut Provider, word: &str| {
        let at = css_text.find(word).unwrap() + 1;
        p.hover(&ui, Language::Css, css_text, at).map(|h| (css_text[h.start..h.end].to_string(), h.text))
    };
    assert!(hover(&mut p, "slider").unwrap().1.starts_with("<slider>  widget"));
    assert_eq!(hover(&mut p, "hover").unwrap().1, ":hover\nThe pointer is over the element.");
    let (word, doc) = hover(&mut p, "flex-direction").unwrap();
    assert_eq!(word, "flex-direction");
    assert!(doc.starts_with("flex-direction: enum, default `row`"), "{doc}");
    assert!(hover(&mut p, "column").unwrap().1.starts_with("column: a value of flex-direction"));
    assert!(hover(&mut p, "border").unwrap().1.starts_with("border: shorthand"));
    assert!(hover(&mut p, ".x").is_none());
    // CSS in a <style> block of a markup file
    let page = "<style>\nbox { justify-content: center }\n</style>\n<box/>";
    let h = p.hover(&ui, Language::Markup, page, page.find("justify").unwrap() + 2).unwrap();
    assert!(h.text.starts_with("justify-content: enum"), "{}", h.text);
    has(&markup(&mut p, &ui, "<style>\nbox { justify-content: |"), &["center", "space-between"]);
}

#[test]
fn colors_and_numbers_of_a_line() {
    let (mut ui, mut p) = (ui(), Provider::new());
    ui.set_stylesheet("theme", ":root { --accent: #4a8cff; --gap: 4px }").unwrap();
    let s = p.scanner(&ui, Language::Css);
    let colors = |line: &str| s.colors(line).into_iter().map(|(a, b, c)| (line[a..b].to_string(), c)).collect::<Vec<_>>();
    let one = |line: &str, text: &str, argb: u32| assert_eq!(colors(line), [(text.to_string(), argb)], "{line}");
    // every notation
    one("  color: #f00;", "#f00", 0xFFFF_0000);
    one("  color: #f008;", "#f008", 0x88FF_0000);
    one("  color: #00ff00;", "#00ff00", 0xFF00_FF00);
    one("  color: #0000FF80;", "#0000FF80", 0x8000_00FF);
    one("  color: rgb(255, 128, 0);", "rgb(255, 128, 0)", 0xFFFF_8000);
    one("  color: rgba(255, 128, 0, 0.5);", "rgba(255, 128, 0, 0.5)", 0x80FF_8000);
    one("  color: rgb(255 128 0 / 50%);", "rgb(255 128 0 / 50%)", 0x80FF_8000);
    one("  color: hsl(120 100% 50%);", "hsl(120 100% 50%)", 0xFF00_FF00);
    one("  color: hsla(240, 100%, 50%, 1);", "hsla(240, 100%, 50%, 1)", 0xFF00_00FF);
    one("  color: hwb(0 0% 0%);", "hwb(0 0% 0%)", 0xFFFF_0000);
    one("  color: oklch(0.628 0.2577 29.23);", "oklch(0.628 0.2577 29.23)", 0xFFFF_0000);
    one("  color: oklch(62.8% 0.2577 29.23 / 0.5);", "oklch(62.8% 0.2577 29.23 / 0.5)", 0x80FF_0000);
    one("  color: tomato;", "tomato", 0xFFFF_6347);
    one("  color: transparent;", "transparent", 0);
    one("  color: var(--accent);", "var(--accent)", 0xFF4A_8CFF);
    one("  color: var( --accent , red );", "var( --accent , red )", 0xFF4A_8CFF);
    one("  color: color-mix(in srgb, red, blue);", "color-mix(in srgb, red, blue)", renderfi::parse_color("color-mix(in srgb, red, blue)").unwrap());
    one(".a { color: red }", "red", 0xFFFF_0000);
    one("  --ink: #123;", "#123", 0xFF11_2233);
    // several on a line; a gradient that goes on from the line before
    assert_eq!(colors("  background: linear-gradient(to right, #fff 0%, rgb(0 0 0) 100%), red;").len(), 3);
    assert_eq!(colors("    #fff 0%, #000 100%);").len(), 2);
    assert_eq!(colors("  border: 1px solid #333; color: white").len(), 2);
    // what is no color value
    for line in ["#abc { margin: 0 }", "a:hover .red, #fed {", ".tomato { width: 3px }", "  color: var(--gap);", "  color: var(--nope);", "  width: 10px; /* red */ ", "  font-family: \"red\";", "  background-image: url(red.png);", "  animation-name: reddish;", "  color: #12;", "  color: #12345;"] {
        assert_eq!(colors(line), [], "{line}");
    }
    // numbers: the digits, not the unit
    let numbers = |line: &str| s.line(line).into_iter().filter(|x| x.kind == SpanKind::Number).map(|x| line[x.start..x.end].to_string()).collect::<Vec<_>>();
    assert_eq!(numbers("  margin: 4px -8px 0.5em .25rem;"), ["4", "-8", "0.5", ".25"]);
    assert_eq!(numbers("  width: calc(100% - 20px); opacity: 0.8"), ["100", "20", "0.8"]);
    assert_eq!(numbers("  color: rgb(1, 2, 3); z-index: 2"), ["2"], "the channels of a color are part of the color");
    assert_eq!(numbers("h1, h2 { }"), [] as [&str; 0]);
    assert_eq!(numbers("  grid-area: a1; width: 1e3px"), [] as [&str; 0]);

    // markup: the attributes that hold colors, numbers and CSS
    let s = p.scanner(&ui, Language::Markup);
    let spans = |line: &str| s.line(line).into_iter().map(|x| (line[x.start..x.end].to_string(), x.kind)).collect::<Vec<_>>();
    assert_eq!(spans("<box background-color=\"#ff0000\" width=\"120\" id=\"red\" tooltip=\"3 red cars\"/>"), [("#ff0000".to_string(), SpanKind::Color(0xFFFF_0000)), ("120".to_string(), SpanKind::Number)]);
    assert_eq!(spans("<color-picker value=\"hsl(0 100% 50%)\"/>"), [("hsl(0 100% 50%)".to_string(), SpanKind::Color(0xFFFF_0000))]);
    assert_eq!(spans("<slider value=\"0.5\" label=\"12\"/>"), [("0.5".to_string(), SpanKind::Number)]);
    assert_eq!(spans("<input value=\"red 5\" text={color}/>"), []);
    assert_eq!(spans("  <box style=\"color: var(--accent); padding: 4px 8px\">"), [("var(--accent)".to_string(), SpanKind::Color(0xFF4A_8CFF)), ("4".to_string(), SpanKind::Number), ("8".to_string(), SpanKind::Number)]);
    // a line of a <style> block
    assert_eq!(spans("  box { color: teal }"), [("teal".to_string(), SpanKind::Color(0xFF00_8080))]);
    assert_eq!(spans("<text>Note: red is a color</text>"), []);
}

#[test]
fn image_previews() {
    let (mut ui, mut p) = (ui(), Provider::new());
    let dir = std::env::temp_dir().join(format!("rf-complete-preview-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("img")).unwrap();
    // a 3 x 2 picture and a 600 x 300 one, written by the engine's own encoder
    for (name, w, h) in [("img/dot.png", 3u32, 2u32), ("img/wide.png", 600, 300)] {
        let picture = renderfi::rf_image::ImageBuf::new(w, h, vec![0xFFC8_C8C8; (w * h) as usize]).unwrap();
        ui.image_codecs().save(&picture, &dir.join(name), &renderfi::rf_image::EncodeOptions::default()).unwrap();
    }
    std::fs::write(dir.join("img/bad.png"), b"\x89PNG\r\n\x1a\nnot a picture").unwrap();
    std::fs::write(dir.join("img/star.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"12\"><rect width=\"24\" height=\"12\"/></svg>").unwrap();
    ui.set_assets(renderfi::DirAssets::new(&dir));
    let look = |p: &mut Provider, ui: &mut Ui, language: Language, text: &str, word: &str| {
        let at = text.find(word).unwrap() + 1;
        p.image_at(ui, language, text, at).map(|(a, b, pre)| (text[a..b].to_string(), pre))
    };
    // a small picture grows by a whole factor
    let (src, pre) = look(&mut p, &mut ui, Language::Markup, "<image src=\"img/dot.png\"/>", "img/").unwrap();
    assert_eq!(src, "img/dot.png");
    assert_eq!((pre.width, pre.height, pre.format.as_str(), pre.vector), (3, 2, "PNG", false));
    assert_eq!(pre.draw, (48.0, 32.0));
    assert_eq!(pre.caption(), "3 x 2 px, PNG");
    assert_eq!(ui.image_size(&pre.image), Some((3, 2)), "loaded by the UI's own decoders");
    // a big one shrinks
    let (_, pre) = look(&mut p, &mut ui, Language::Css, ".a { background-image: url(\"img/wide.png\") }", "img/").unwrap();
    assert_eq!((pre.width, pre.height, pre.draw), (600, 300, (256.0, 128.0)));
    // an SVG file
    let (_, pre) = look(&mut p, &mut ui, Language::Css, ".a { background-image: url(img/star.svg) }", "star").unwrap();
    assert_eq!((pre.vector, pre.format.as_str(), pre.width, pre.height, pre.draw), (true, "SVG", 24, 12, (48.0, 24.0)));
    assert!(ui.svg_size(&pre.image).is_ok());
    // an icon the widgets registered, by name
    let (src, pre) = look(&mut p, &mut ui, Language::Markup, "<svg src=\"rf-check\"/>", "rf-").unwrap();
    assert_eq!((src.as_str(), pre.image.as_str(), pre.vector, pre.error), ("rf-check", "rf-check", true, None));
    // an image the app set by name is shown as the app shows it
    ui.set_image("avatar", 100, 80, vec![0xFF00_FF00; 8000]);
    let (_, pre) = look(&mut p, &mut ui, Language::Markup, "<image src=\"avatar\"/>", "avatar").unwrap();
    assert_eq!((pre.image.as_str(), pre.width, pre.height, pre.draw, pre.format.as_str()), ("avatar", 100, 80, (100.0, 80.0), "image"));
    // a missing file and a broken one say so
    let (_, pre) = look(&mut p, &mut ui, Language::Markup, "<image src=\"img/nope.png\"/>", "img/").unwrap();
    assert_eq!(pre.error.as_deref(), Some("img/nope.png: no such file in the assets"));
    assert_eq!(pre.caption(), "img/nope.png: no such file in the assets");
    let (_, pre) = look(&mut p, &mut ui, Language::Markup, "<image src=\"img/bad.png\"/>", "img/").unwrap();
    assert!(pre.error.as_deref().is_some_and(|e| e.starts_with("img/bad.png: the picture cannot be read: ")), "{:?}", pre.error);
    // no picture is named: an id, a binding, a stylesheet
    assert!(look(&mut p, &mut ui, Language::Markup, "<image id=\"img/dot.png\"/>", "img/").is_none());
    assert!(look(&mut p, &mut ui, Language::Markup, "<image src=\"{photo}\"/>", "photo").is_none());
    assert!(look(&mut p, &mut ui, Language::Markup, "<link href=\"theme.css\"/>", "theme").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_in_a_big_text_is_fast() {
    let (ui, mut p) = (ui(), Provider::new());
    // 64 KiB of rules before the place, as the editor glue gives it
    let mut text = String::new();
    while text.len() < 64 * 1024 {
        text.push_str(".row { display: flex; color: #336699; padding: 4px 8px }\n");
    }
    text.push_str(".last { align-items: ");
    p.complete(&ui, Language::Css, &text, text.len()).unwrap();
    let start = renderfi::time::Instant::now();
    const N: u32 = 50;
    for _ in 0..N {
        let list = p.complete(&ui, Language::Css, &text, text.len()).unwrap();
        assert!(list.item("center").is_some());
    }
    let each = start.elapsed() / N;
    eprintln!("a completion after 64 KiB of CSS: {each:?}");
    assert!(each < std::time::Duration::from_millis(20), "{each:?}");
    assert_eq!(p.catalog_builds(), 1);
}
