//! The runtime problems of docs/guide/troubleshooting.md. Each function makes
//! one problem and checks the exact message, so the guide cannot go stale.
//!
//!   cargo run --release -p renderfi --example guide_trouble

use renderfi::{Input, Row, Ui, atoms};

pub fn main() {
    row_key_with_a_space();
    image_without_pixels();
    button_needs_widgets();
    braces_in_text_are_bindings();
    stylesheet_errors_change_nothing();
    typing_after_clearing_a_field();
    unknown_names_in_code();
    environment_variables();
}

// region: trouble-row-key
/// Row keys become parts of signal paths (`people.p1.name`): letters, digits, `_` and `-` only.
pub fn row_key_with_a_space() {
    let mut ui = Ui::new();
    let root = ui.load_markup("<box><repeat each={people}><text text={item.name}/></repeat></box>").unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("people", vec![Row::new("Ada Lovelace").with("name", "Ada")]);
    ui.update(200.0, 100.0);
    let warnings = ui.take_warnings();
    assert_eq!(warnings, ["list people: the row key 'Ada Lovelace' is not a name (letters, digits, '_' and '-'): its fields are 'people.<key>.<field>' signals, and no expression or set_data can name these"]);
}
// endregion

// region: trouble-image
/// An `<image>` needs its pixels before the first update. A placeholder is enough.
pub fn image_without_pixels() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><image src="photo"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.take_warnings(), ["image: no image named 'photo' (set it with Ui::set_image)"]);

    ui.set_image("photo", 1, 1, vec![0xFF00_0000]); // now it is there
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty()); // (each warning is reported once)
}
// endregion

// region: trouble-button
/// `button`, `select`, `slider`, `checkbox` and the other widgets are types of
/// rf-widgets. Register them before the markup that uses them.
pub fn button_needs_widgets() {
    let mut ui = Ui::new();
    let problems = ui.load_markup("<box><button/></box>").unwrap_err();
    assert_eq!(problems[0].to_string(), "1:6: unknown element <button>");

    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    assert!(ui.load_markup("<box><button/></box>").is_ok());
}
// endregion

// region: trouble-braces
/// Braces in text content are bindings, as in JSX. A brace that is text is written `&#123;` and `&#125;`.
pub fn braces_in_text_are_bindings() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><text>{greeting}, Ada</text><text>fn main() &#123;&#125;</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("greeting", "Hello");
    ui.update(200.0, 100.0);
    let dump = ui.dump_tree();
    assert!(dump.contains(r#"text="Hello, Ada""#) && dump.contains(r#"text="fn main() {}""#), "{dump}");
    // a brace that is not closed, or text that is no expression, is a load error that says so
    let e = ui.load_markup("<box><text>fn main() {}</text></box>").unwrap_err();
    assert_eq!(e[0].to_string(), "1:6: fn main() {}: empty braces in a text: put an expression between them, or write &#123;&#125; for braces as text (at character 1)");
}
// endregion

// region: trouble-stylesheet
/// `set_stylesheet` returns the problems of a bad stylesheet and changes nothing.
pub fn stylesheet_errors_change_nothing() {
    let mut ui = Ui::new();
    ui.set_stylesheet("theme", ".a { color: #ff0000 }").unwrap();
    let problems = ui.set_stylesheet("theme", ".a::spelling-error { color: blue }").unwrap_err();
    assert_eq!(problems[0].to_string(), "1:3: the pseudo-element '::spelling-error' is not supported; supported: ::before, ::after, ::first-line, ::first-letter, ::marker, ::placeholder, ::selection, ::backdrop, ::details-content, ::file-selector-button, ::part(name), ::-webkit-scrollbar and its parts, ::view-transition-old(name) and the other view transition parts; the rule was skipped");
    assert_eq!(ui.stylesheet_names().collect::<Vec<_>>(), ["theme"]); // the old sheet is still in place
}
// endregion

// region: trouble-clear-field
/// Clearing or changing the text of the field the user is typing in is fine:
/// the caret and the selection are put back inside the new text.
pub fn typing_after_clearing_a_field() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><input id="field" style="width: 120; height: 20"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let field = ui.find("field").unwrap();
    ui.focus(Some(field));
    ui.input(Input::Text("hello".into()));
    ui.set(field, atoms::TEXT, "").unwrap();
    ui.input(Input::Text("again".into()));
    assert_eq!(ui.get(field, atoms::TEXT).unwrap().as_str(), Some("again"));
}
// endregion

// region: trouble-names
/// In code, a wrong type or property name is an `Err`, never a silent no-op.
pub fn unknown_names_in_code() {
    let mut ui = Ui::new();
    assert!(ui.add(None, "div", "").unwrap_err().to_string().starts_with("unknown type 'div'"));
    let node = ui.add(None, "box", "").unwrap();
    assert_eq!(ui.set(node, "colour", "red").unwrap_err().to_string(), "type 'box' has no property 'colour'; did you mean 'color'?");
    assert_eq!(ui.set(node, "flex-direction", "diagonal").unwrap_err().to_string(), "property 'flex-direction' takes a enum value, got string");
    assert_eq!(ui.set_style(node, "width").unwrap_err().to_string(), "invalid argument: expected `name: value`");
}
// endregion

/// The API side of the environment variables (docs/guide/environment.md).
pub fn environment_variables() {
    // region: env-api
    // the API twin of a variable with no setting of its own
    rf_util::env::set("RF_MAX_FPS", Some("30"));
    assert_eq!(rf_util::env::number::<u32>("RF_MAX_FPS"), Some(30));
    rf_util::env::set("RF_MAX_FPS", None);

    // an app reads its own variables with the same parser
    let verbose: bool = rf_util::env::on("MYAPP_VERBOSE");
    let size: Option<f32> = rf_util::env::number("MYAPP_FONT_SIZE");
    // endregion
    assert!(!verbose && size.is_none());
}
