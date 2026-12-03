//! The Rust API of `Ui` by example (docs/guide/markup.md, css.md, app-loop.md).
//!
//!   cargo run --release -p renderfi --example guide_api

use renderfi::{Color, Input, Length, PointerButton, Row, Ui, Value, atoms};

pub fn main() {
    tree_in_code();
    data_bindings();
    classes_and_stylesheets();
    frames_and_layout();
    input_and_focus();
    fonts_and_emoji();
}

// region: api-tree
/// Build nodes in code. Markup does exactly this: every element is `ui.add`, every attribute is `ui.set`.
pub fn tree_in_code() {
    let mut ui = Ui::new();
    // add(parent, type, css declarations)
    let root = ui.add(None, "box", "flex-direction: column; padding: 16; gap: 8; background-color: #1d1f23").unwrap();
    let title = ui.add_text(root, "Hello renderfi", "font-size: 24; font-weight: bold").unwrap();
    let row = ui.add(Some(root), "box", "flex-direction: row; gap: 8").unwrap();
    ui.set(row, atoms::ID, "row").unwrap();
    ui.set_root(root).unwrap();

    // set(node, property, value): a &str is converted like CSS text; numbers, bools,
    // Color, Length and [f32; 4] edges are typed values
    ui.set(title, "color", "#ffa040").unwrap();
    ui.set(title, "opacity", 0.9).unwrap();
    ui.set(row, "padding", [4.0, 8.0, 4.0, 8.0]).unwrap(); // top right bottom left
    ui.set(row, "background-color", Color(0xFF2F_3238)).unwrap();
    ui.set(row, "width", Length::percent(100.0)).unwrap();
    ui.set(row, "height", Length::px(32.0)).unwrap();
    assert_eq!(ui.get(row, "height"), Ok(Value::Length(Length::px(32.0))));
    ui.set(row, "height", Value::Null).unwrap(); // Null: back to the default

    // order and removal
    let a = ui.add_text(row, "A", "").unwrap();
    let b = ui.add_text(row, "B", "").unwrap();
    ui.insert_child(row, 0, b).unwrap(); // B, A
    ui.append_child(row, b).unwrap(); // moves B to the end: A, B
    ui.destroy(a).unwrap(); // a node and its subtree; the handle stays invalid
    assert!(ui.set(a, "text", "x").is_err());
    assert_eq!(ui.find("row"), Some(row));
    ui.update(300.0, 200.0);
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: api-bindings
/// Data bindings: markup says where a value shows, code sets the value.
pub fn data_bindings() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column">
                  <text text={user.name} color={user.color}/>
                  <repeat each={tags} style="flex-direction: row; gap: 4">
                    <text text={item.label}/>
                  </repeat>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();

    // one value: every property bound to the path changes at the next update, and nothing else is touched
    ui.set_data("user.name", "Ada");
    ui.set_data("user.color", "#ffa040");
    assert_eq!(ui.data("user.name"), Some(&Value::from("Ada"))); // the value is stored at once

    // a list: rows have a key and fields. Rows are matched by key, so a row that stays keeps its nodes.
    let rows = |labels: &[&str]| labels.iter().map(|l| Row::new(l.to_lowercase()).with("label", *l)).collect::<Vec<_>>();
    ui.set_list("tags", rows(&["Rust", "GPU", "UI"]));
    assert_eq!(ui.list_keys("tags"), ["rust", "gpu", "ui"]);
    ui.set_list("tags", rows(&["UI", "Rust"])); // GPU is removed, UI moves, Rust stays
    assert_eq!(ui.list_keys("tags"), ["ui", "rust"]);

    // from another thread: the changes wait for the next update
    let sender = ui.signal_sender();
    std::thread::spawn(move || sender.set("user.name", "Grace")).join().unwrap();
    ui.update(300.0, 100.0);
    assert_eq!(ui.data("user.name"), Some(&Value::from("Grace")));

    // bind in code, what `attr={...}` does in markup: a path or an expression
    let first = ui.context().node(root).unwrap().children[0];
    ui.bind(first, "opacity", "user.opacity").unwrap();
    ui.set_data("user.opacity", 0.5);
    ui.flush_signals(); // what `update` does first: the readers of the written signals follow
    assert_eq!(ui.get(first, "opacity"), Ok(Value::Float(0.5)));
    assert!(ui.binding_count() >= 3);
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: api-style
/// Classes, stylesheets, themes, icons and languages.
pub fn classes_and_stylesheets() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><text id="t" class="item">Hello</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let t = ui.find("t").unwrap();

    ui.add_class(t, "selected").unwrap();
    assert!(ui.has_class(t, "selected") && ui.has_class(t, "item"));
    assert!(ui.toggle_class(t, "selected").is_ok_and(|on| !on)); // returns the new state
    ui.set_class(t, "selected", true).unwrap(); // add or remove by a flag
    assert_eq!(ui.find_by_class("selected"), [t]); // tree order

    // named stylesheets, in cascade order. The same name again replaces the sheet and keeps its place.
    ui.set_stylesheet("theme", ":root { --rf-accent: #4a8cff }").unwrap();
    ui.set_stylesheet("app", ".selected { color: var(--rf-accent) }").unwrap();
    ui.set_stylesheet("theme", ":root { --rf-accent: #ffa040 }").unwrap(); // a theme switch
    assert_eq!(ui.stylesheet_names().collect::<Vec<_>>(), ["theme", "app"]);
    assert!(ui.set_stylesheet("app", ".a { color: ").is_err()); // nothing changes on errors
    ui.remove_stylesheet("app");
    ui.update(200.0, 100.0);
    // a variable in effect at a node, as text: for code that draws with theme colors
    assert_eq!(ui.css_var(root, "--rf-accent"), Some("#ffa040"));
    assert_eq!(ui.css_var(root, "--missing"), None);

    // icons for <svg src="name"/>, and a language for text-key
    ui.add_svg("dot", r#"<svg viewBox="0 0 8 8"><circle cx="4" cy="4" r="3" fill="currentColor"/></svg>"#).unwrap();
    ui.set_language_text("de", "# comments start with #\ngreeting = Hallo\n");
    assert_eq!(ui.language(), Some("de"));
    ui.clear_language();
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: api-frame
/// One frame: update, ask, draw. A headless app does the same on every change.
pub fn frames_and_layout() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box id="root" style="padding: 10"><text id="t">Hello</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0); // a fixed clock: transitions and animations are reproducible (for tests)

    let stats = ui.update(320.0, 200.0); // apply queued changes, cascade, style, lay out
    assert!(stats.relayout && stats.nodes == 2);
    let r = ui.layout(ui.find("t").unwrap()).unwrap().rect; // border box in window coordinates
    assert_eq!((r.x, r.y), (10.0, 10.0));
    assert!(ui.needs_render(320.0, 200.0)); // never drawn yet: yes
    let surface = ui.render(320, 200, 1.0); // the CPU renderer: logical size and scale
    assert_eq!((surface.width(), surface.height()), (320, 200));
    assert!(!ui.needs_render(320.0, 200.0)); // nothing changed since the last render
    assert!(!ui.is_animating());

    println!("{}", ui.dump_tree()); // one line per node: type, #id, .classes, [x y w h], properties
    println!("{}", ui.dump_accessibility()); // what a screen reader sees
    ui.set_debug_overlay(true); // outline and label of the hovered node
    ui.set_debug_overlay(false);
    for problem in ui.take_errors() {
        eprintln!("a queued change failed: {problem:?}");
    }
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: api-input
/// Input goes in, actions come out. Focus, hover and scrolling are state of the `Ui`.
pub fn input_and_focus() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; gap: 4">
                  <box id="b" on-click="clicked" on-key="keys" style="height: 30; background-color: #383b42">Click me</box>
                  <input id="field" on-change="edited" on-submit="done" style="height: 24"/>
                  <box id="list" style="height: 40; overflow: scroll"><box style="height: 200"/></box>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0); // input needs a layout

    let b = ui.layout(ui.find("b").unwrap()).unwrap().rect;
    let at = (b.x + 5.0, b.y + 5.0);
    ui.input(Input::PointerMove { x: at.0, y: at.1 });
    assert!(ui.hovered().is_some()); // the deepest node under the pointer: here the text inside b
    ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: Default::default() });
    let actions = ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
    assert_eq!((&*actions[0].name, actions[0].event), ("clicked", "click"));
    assert_eq!(ui.focused(), ui.find("b")); // a click focuses the nearest focusable node

    let field = ui.find("field").unwrap();
    ui.focus(Some(field)); // an input starts editing, all its text selected
    let actions = ui.input(Input::Text("hi".into()));
    assert_eq!(&*actions[0].name, "edited");
    assert_eq!(ui.get(field, atoms::TEXT).unwrap().as_str(), Some("hi"));
    ui.stop_edit();

    let list = ui.find("list").unwrap();
    ui.set_scroll_offset(list, 0.0, 30.0); // clamped to the content
    assert_eq!(ui.scroll_offset(list), (0.0, 30.0));
}
// endregion

// region: api-fonts
/// System fonts: emoji in colour, other scripts, families by name.
pub fn fonts_and_emoji() {
    let mut ui = Ui::new();
    // Off by default: with only the built-in fonts a UI looks the same on every machine.
    // Turning it on costs nothing until a character or a family needs an installed font.
    ui.enable_system_fonts();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0">
                  <text style="font-size: 20">Saved 🎉 <b>3 files</b>, <i>1 skipped</i> ⚠️</text>
                  <text>A family 👨‍👩‍👧‍👦, a flag 🇯🇵 and a thumb 👍🏽 are one character each. 日本語 works too.</text>
                  <text style='font-family: "Noto Serif", serif'>A serif family, when one is installed.</text>
                  <input id="name" text="Zoë 👩‍💻" style="width: 160; padding: 4 6; background-color: #15171b"/>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(480.0, 170.0);

    // The caret steps over whole characters (grapheme clusters), however many bytes they are.
    let field = ui.find("name").unwrap();
    ui.focus(Some(field));
    ui.input(Input::Key { key: renderfi::Key::End, pressed: true, mods: Default::default() });
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // the whole "woman at a computer"
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // the space
    ui.input(Input::Key { key: renderfi::Key::Backspace, pressed: true, mods: Default::default() }); // "ë"
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("Zo"));

    // The same rules are there for your own text code.
    use renderfi::rf_text::grapheme;
    let flags = "🇩🇪🇯🇵";
    assert_eq!(grapheme::graphemes(flags).count(), 2);
    assert_eq!(grapheme::next_boundary(flags, 0), 8);

    let picture = ui.render(480, 170, 1.0); // or `ui.render_to_image(path, &renderfi::ImageOptions::new(480, 170))`
    assert_eq!(picture.width(), 480);
    // What was found. The list is read on first use and kept in a cache file.
    if let Some(index) = ui.fonts().system_index() {
        println!("{} installed font faces", index.faces().len());
    }
    assert!(ui.take_warnings().is_empty());
}
// endregion
