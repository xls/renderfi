//! The inspector over the modeler: picking, the panel's parts, a live
//! edit, the dock panel, and goldens of the pictures (dark theme).

mod harness;

use harness::{App, H, W, check, key, modeler, tool_panel};
use renderfi::{Input, Key, Mode, Modifiers, Ui, Value};
use rf_app::rf_inspector::Inspector;

#[test]
fn pick_selects_and_the_panel_shows_the_node() {
    let mut app = App::new();
    let save = app.ui.select(".toolbar button").unwrap()[0];
    let b = app.ui.box_model(save).unwrap().border;
    let (x, y) = (b.x + b.width / 2.0, b.y + b.height / 2.0);

    // Ctrl+Shift+C: the inspector opens and picks
    app.send(key('C'));
    assert!(app.inspector.is_open() && app.inspector.is_picking() && app.inspector.ui().is_some());
    // the node under the pointer is marked in the app
    app.send(Input::PointerMove { x, y });
    let marked = app.ui.highlight().expect("a highlight").node;
    assert!(app.ui.context().tree().is_ancestor(save, marked) || marked == save, "{}", app.ui.describe(marked));
    assert!(app.ui.highlight().unwrap().box_model);
    check(&mut app, "inspector-pick-dark");

    // the click picks: the app does not get it
    app.click(x, y);
    assert!(!app.inspector.is_picking());
    assert_eq!(app.inspector.selected(), Some(marked));
    assert!(app.actions.is_empty(), "the pick went to the app: {:?}", app.actions.iter().map(|a| a.name.to_string()).collect::<Vec<_>>());
    // the tree is open down to the node, and its row is the selected one
    let ui = app.inspector.ui().unwrap();
    let selected = ui.find_by_class("sel");
    assert_eq!(selected.len(), 1);
    let tag = app.ui.describe(marked);
    assert!(tag.starts_with(ui.text_content(selected[0]).split(['#', '.', '"']).next().unwrap().trim()), "{tag}");
    // styles: rules with their files, the strongest first
    let places = app.texts("ins-place");
    assert!(places.iter().any(|p| p.contains(".css:")), "{places:?}");
    assert!(!app.texts("ins-selector").is_empty());
    check(&mut app, "inspector-styles-dark");
}

#[test]
fn a_value_edited_in_the_panel_changes_the_app_at_once() {
    let mut app = App::new();
    let button = app.ui.select(".toolbar button").unwrap()[0];
    app.inspector.open(&mut app.ui).unwrap();
    app.inspector.select(&app.ui, Some(button));
    app.turn();
    let before = app.ui.layout(button).unwrap().rect;

    // add a property to the node's own style: "width: 90"
    // (the Props tab was scrolled down to the text field)
    app.show(|app| app.part("ins-add", None));
    let add = app.part("ins-add", None);
    let (x, y) = app.panel_point(add);
    app.click(x, y);
    app.send(Input::Text("width: 90".into()));
    app.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 90.0);
    assert_eq!(app.ui.style_edits().len(), 1);

    // the value is a field: typing changes the app with every key
    let value = app.inspector.ui().unwrap().find_by_class("ins-value")[0];
    assert_eq!(app.inspector.ui().unwrap().get(value, "text").unwrap(), Value::from("90px"));
    let (x, y) = app.panel_point(value);
    app.click(x, y);
    app.send(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
    app.send(Input::Text("120".into()));
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);
    // text the property cannot take changes nothing and marks the field
    app.send(Input::Text("x".into()));
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);
    assert!(app.inspector.ui().unwrap().has_class(value, "bad"));
    app.send(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    assert!(!app.inspector.ui().unwrap().has_class(value, "bad"));

    // the checkbox switches the declaration off, and on again
    app.click_part("ins-check", None);
    assert_ne!(app.ui.layout(button).unwrap().rect.width, 120.0);
    app.click_part("ins-check", None);
    assert_eq!(app.ui.layout(button).unwrap().rect.width, 120.0);

    // Changes: the edit is listed with a diff; Revert all takes it back
    app.click_part("ins-tab", Some("Changes"));
    let diff = app.texts("ins-diff").join("\n");
    assert!(diff.contains("+  width: 120"), "{diff}");
    check(&mut app, "inspector-changes-dark");
    app.click_part("ins-btn", Some("Revert all"));
    assert!(app.ui.style_edits().is_empty());
    assert_eq!(app.ui.layout(button).unwrap().rect, before);

    // the other tabs show their part of the node
    for (tab, class, text) in [("Computed", "ins-key", "width"), ("Layout", "ins-box-name", "margin"), ("Access", "ins-key", "role"), ("Props", "ins-key", "on-click")] {
        app.click_part("ins-tab", Some(tab));
        assert!(app.texts(class).iter().any(|t| t == text), "{tab}: {:?}", app.texts(class));
    }
    app.click_part("ins-tab", Some("Layout"));
    check(&mut app, "inspector-layout-dark");
    assert!(app.actions.is_empty());
    assert!(app.ui.take_warnings().is_empty());
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

#[test]
fn the_inspector_docks_beside_the_properties_and_detaches() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    app.turn();
    let nodes = app.ui.context().tree().len();

    // Dock: the app makes a panel, the inspector fills it
    app.click_part("ins-dock", None);
    assert!(app.inspector.is_docked() && app.inspector.is_open() && app.inspector.ui().is_none());
    let panel = app.dock.find_panel(&app.ui, tool_panel::INSPECTOR.id).expect("the dock panel");
    let properties = app.dock.find_panel(&app.ui, "properties").unwrap();
    assert_eq!(app.dock.area_of(&app.ui, panel), app.dock.area_of(&app.ui, properties));
    assert!(app.ui.context().tree().len() > nodes);
    // its own nodes are not in the tree it shows
    assert!(app.texts("ins-tag").iter().all(|t| !t.contains("ins-")), "{:?}", app.texts("ins-class"));
    assert!(app.texts("ins-class").iter().all(|t| !t.contains("ins-")), "{:?}", app.texts("ins-class"));
    // docked, a row still selects (the app passes the action on)
    let rows = app.ui.find_by_class("ins-row");
    let (x, y) = app.panel_point(rows[1]);
    app.click(x, y);
    assert!(app.ui.has_class(rows[1], "sel") || app.ui.find_by_class("sel").len() == 1);

    // Detach: into its own window (the host makes the window); the panel goes
    app.click_part("ins-detach", None);
    assert!(!app.inspector.is_docked() && app.inspector.mode() == rf_app::rf_tool::Mode::Window && app.inspector.is_open());
    assert!(app.dock.find_panel(&app.ui, tool_panel::INSPECTOR.id).is_none());
    assert!(app.ui.find_by_class("ins-row").is_empty(), "the panel's nodes left the app");
    // Ctrl+Shift+I hides it
    app.send(key('I'));
    assert!(!app.inspector.is_open());
    assert!(app.ui.highlight().is_none());
}

/// In release mode the inspector is off: nothing is made, and its calls
/// in the app's loop are one branch each.
#[test]
fn in_release_mode_the_inspector_costs_a_branch() {
    let mut ui = Ui::with_threads(1);
    ui.set_mode(Mode::Release);
    let mut m = modeler::open(&mut ui, "dark", "en");
    m.frame(&mut ui, W, H);
    let mut inspector = Inspector::with_options(rf_app::rf_inspector::Options { enabled: false, ..rf_app::rf_inspector::Options::for_ui(&ui) });
    assert!(!inspector.is_enabled());
    let turns = 1_000_000u32;
    let t = renderfi::time::Instant::now();
    let mut used = 0;
    for i in 0..turns {
        used += inspector.event(&mut ui, &Input::PointerMove { x: (i % 500) as f32, y: 40.0 }) as u32;
        used += inspector.frame(&mut ui) as u32;
    }
    let per_turn = t.elapsed().as_nanos() as f64 / turns as f64;
    println!("inspector off: {per_turn:.1} ns for an event and a frame");
    assert_eq!(used, 0);
    assert!(per_turn < 100.0, "{per_turn} ns");
    // its shortcut does nothing, and nothing was made
    assert!(!inspector.event(&mut ui, &key('C')) && !inspector.is_open() && inspector.ui().is_none());
    assert!(inspector.open(&mut ui).is_err());
    // no source positions were kept either
    assert!(ui.node_source(ui.context().root().unwrap()).is_none());
}

/// What the inspector costs while it is open (printed, with loose limits).
#[test]
fn an_open_inspector_refreshes_in_well_under_a_frame() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    let button = app.ui.select(".toolbar button").unwrap()[0];
    app.inspector.select(&app.ui, Some(button));
    app.turn();
    let nodes = app.ui.context().tree().len();
    // the whole tree through the protocol
    let t = renderfi::time::Instant::now();
    let doc = app.inspector.agent.call(&mut app.ui, "DOM.getDocument", &rf_app::rf_inspect::Json::obj([("depth", (-1i64).into())])).unwrap();
    let whole_tree = t.elapsed();
    assert!(doc.to_string().len() > 10_000);
    // a refresh of the panel after the app changed (tree rows and the Styles tab)
    let rounds = 50;
    let t = renderfi::time::Instant::now();
    for i in 0..rounds {
        app.ui.set(button, "label", format!("Select {i}")).unwrap();
        app.ui.set_time(app.ui.now() + 0.2);
        app.inspector.frame(&mut app.ui);
    }
    let refresh = t.elapsed() / rounds;
    // a turn with nothing new
    let t = renderfi::time::Instant::now();
    for _ in 0..10_000 {
        app.inspector.frame(&mut app.ui);
    }
    let idle = t.elapsed() / 10_000;
    println!("inspector over the modeler ({nodes} nodes): DOM.getDocument of the whole tree {whole_tree:?}, a refresh {refresh:?}, an idle turn {idle:?}");
    assert!(refresh < std::time::Duration::from_millis(8) && idle < std::time::Duration::from_micros(200), "{refresh:?} {idle:?}");
}

/// A value changed in the panel shows in the app with no other input:
/// the app's own next frames have it.
#[test]
fn an_edit_in_the_panel_shows_in_the_app_without_more_input() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    // a text with no language key: the status bar's backend text
    let plain = app.ui.select(".statusbar text").unwrap().into_iter().find(|n| app.ui.shown_text(*n).starts_with("backend")).expect("the backend text");
    app.inspector.select(&app.ui, Some(plain));
    app.turn();
    app.click_part("ins-tab", Some("Props"));
    let before = app.app_pixels();
    app.edit_value("text", "Edited here");
    assert_eq!(app.ui.shown_text(plain), "Edited here");
    // (frames with no input)
    app.turn();
    app.turn();
    let after = app.app_pixels();
    assert_ne!(before, after, "the new text is not in the app's picture");

    // a style in the Styles tab: the color of that text
    app.click_part("ins-tab", Some("Styles"));
    // (the Props tab was scrolled down to the text field)
    app.show(|app| app.part("ins-add", None));
    let add = app.part("ins-add", None);
    let (x, y) = app.panel_point(add);
    app.click(x, y);
    app.send(Input::Text("color: #ff0000".into()));
    app.send(Input::Key { key: Key::Enter, pressed: true, mods: Modifiers::default() });
    app.turn();
    let red = app.app_pixels();
    assert_ne!(after, red, "the new color is not in the app's picture");

    // a text with a language key: the field holds the language's text, and
    // an edit changes the key's text in the language, for every node with it
    let keyed = app.ui.select(".toolbar button text").unwrap()[0];
    app.inspector.select(&app.ui, Some(keyed));
    app.turn();
    app.click_part("ins-tab", Some("Props"));
    assert!(app.texts("ins-keyed-text").iter().any(|t| t.contains("editing translation `tool.select` (en): lang/en.lang")), "{:?}", app.texts("ins-keyed-text"));
    let users = app.ui.key_usage("tool.select");
    assert!(users.len() >= 3, "{users:?}");
    let before = app.app_pixels();
    app.edit_value("text", "Pick");
    assert_eq!(app.ui.translate("tool.select"), Some("Pick"));
    assert_eq!(app.ui.get(keyed, "text").unwrap().as_str(), Some("Select"), "the node's own text stays");
    for (node, prop) in &users {
        if prop == "text-key" {
            assert_eq!(app.ui.shown_text(*node), "Pick");
        }
    }
    assert_ne!(before, app.app_pixels(), "the new text is not in the app's picture");
    assert!(app.texts("ins-flash").is_empty(), "{:?}", app.texts("ins-flash"));
    // "edit only this node": the key goes, the node keeps the text as its own
    app.click_part("ins-only-node", None);
    assert_eq!(app.ui.language_key_of(keyed, "text"), None);
    assert_eq!(app.ui.shown_text(keyed), "Pick");
    app.edit_value("text", "Mine");
    assert_eq!((app.ui.shown_text(keyed).as_str(), app.ui.translate("tool.select")), ("Mine", Some("Pick")));
    assert!(app.texts("ins-keyed-text").iter().all(|t| !t.contains("tool.select")));
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
    // (the app draws what it has now)
    let red = app.app_pixels();

    // through the protocol: the app's loop sees that it must draw (it asks
    // `needs_render` after the tools' frame), with no input at all
    assert!(!app.ui.needs_render(W, H));
    let set = app.inspector.agent.call(&mut app.ui, "Renderfi.setProperty", &rf_app::rf_inspect::Json::obj([("nodeId", plain.0.into()), ("name", "text".into()), ("value", "From the protocol".into())])).unwrap();
    assert!(set.get("note").is_null());
    assert!(app.ui.needs_render(W, H), "a property set through the protocol asks for no frame");
    assert_ne!(red, app.app_pixels());
}

/// The Props panel shows a text's placeholders; the Lang tab has every
/// language side by side, a list to switch the app's language, the keys
/// that some language misses, and the keys of the selected subtree.
#[test]
fn the_lang_tab_edits_every_language() {
    let mut app = App::new();
    app.inspector.open(&mut app.ui).unwrap();
    // the status text: a template whose placeholders the markup passes
    let status = app.ui.select(".statusbar text").unwrap().into_iter().find(|n| app.ui.language_key_of(*n, "text").is_some_and(|(_, k)| k == "status.selection")).expect("the status text");
    app.inspector.select(&app.ui, Some(status));
    app.turn();
    app.click_part("ins-tab", Some("Props"));
    assert_eq!(app.texts("ins-param"), ["{name}", "{verts}"]);
    app.edit_value("text", "{name}: {verts} points");
    assert_eq!(app.ui.shown_text(status), "Cube: 8 points");
    assert!(app.texts("ins-warn").is_empty());
    // a text that drops a placeholder the markup passes: it is said
    app.edit_value("text", "{name} only");
    assert_eq!(app.ui.shown_text(status), "Cube only");
    assert!(app.texts("ins-flash").join(" ").contains("{verts}"), "{:?}", app.texts("ins-flash"));
    assert!(app.texts("ins-warn").join(" ").contains("drops {verts}"), "{:?}", app.texts("ins-warn"));

    // the Lang tab: the key of the selected node on top, in every language
    app.click_part("ins-tab", Some("Lang"));
    assert!(app.texts("ins-head").iter().any(|t| t.contains("`status.selection`  used by 1 node")), "{:?}", app.texts("ins-head"));
    let field = |app: &App, code: &str| app.inspector.ui().unwrap().get(app.value_field(code), "text").unwrap().as_str().unwrap_or_default().to_string();
    assert_eq!((field(&app, "en"), field(&app, "de")), ("{name} only".to_string(), "{name} ausgewählt · {verts} Eckpunkte".to_string()));
    // a language that is not on show is edited beside the active one
    app.edit_value("de", "{name} gewählt");
    assert_eq!(app.ui.language_table("de").unwrap()["status.selection"], "{name} gewählt");
    assert_eq!(app.ui.shown_text(status), "Cube only");
    // the language list switches the app's language
    app.scroll_to_top();
    app.click_part("ins-lang", None);
    app.click_part("ins-option", Some("lang/de.lang"));
    assert_eq!(app.ui.language(), Some("de"));
    assert_eq!(app.ui.shown_text(status), "Cube gewählt");
    // right to left: Arabic
    app.scroll_to_top();
    app.click_part("ins-lang", None);
    app.click_part("ins-option", Some("lang/ar.lang"));
    app.edit_value("ar", "تم تحديد {name} فقط");
    assert_eq!(app.ui.shown_text(status), "تم تحديد Cube فقط");
    assert_eq!(field(&app, "ar"), "تم تحديد {name} فقط");
    // a key that some languages miss is marked in the list
    let set = app.inspector.agent.call(&mut app.ui, "Language.setTranslation", &rf_app::rf_inspect::Json::obj([("key", "extra.hint".into()), ("text", "Only in English".into()), ("code", "en".into())])).unwrap();
    assert_eq!(set.get("key").as_str(), Some("extra.hint"));
    app.scroll_to_top();
    let search = app.part("ins-field", None);
    let (x, y) = app.panel_point(search);
    app.click(x, y);
    app.send(Input::Text("extra".into()));
    assert_eq!(app.texts("ins-lkey-name"), ["extra.hint"]);
    assert_eq!(app.texts("ins-lkey-missing"), ["missing: ar, de"]);
    // a click puts a key on top; only the keys of the selected subtree
    app.click_part("ins-lkey", Some("extra.hint"));
    assert!(app.texts("ins-head").iter().any(|t| t.contains("`extra.hint`  used by 0 nodes")));
    // (the key on top moved the search field down)
    let (x, y) = app.panel_point(app.part("ins-field", None));
    app.click(x, y);
    app.send(Input::Key { key: Key::Char('a'), pressed: true, mods: Modifiers { ctrl: true, ..Modifiers::default() } });
    app.send(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
    let search = app.part("ins-field", None);
    assert_eq!(app.inspector.ui().unwrap().get(search, "text").unwrap().as_str(), Some(""));
    app.click_part("ins-btn", Some("selected subtree"));
    assert_eq!(app.texts("ins-lkey-name"), ["status.selection"]);
    // no language at all: every node shows its own text
    app.scroll_to_top();
    app.click_part("ins-lang", None);
    app.click_part("ins-option", Some("none"));
    assert_eq!(app.ui.language(), None);
    assert_eq!(app.ui.shown_text(status), "Cube selected · 8 vertices");
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

#[test]
fn a_pick_on_a_timeline_row_selects_the_dropdown_not_the_layer() {
    let mut app = App::with_demo_timeline();
    // the Mode dropdown of a layer's row, in the left half of the window
    let in_view = |app: &App, k| app.ui.box_model(k).is_some_and(|b| b.border.width > 0.0 && b.border.x > 0.0 && b.border.x < W / 2.0 && b.border.y < H);
    let node = app.ui.select("select.tl-mode").unwrap().into_iter().find(|&k| in_view(&app, k)).expect("a mode dropdown in view");
    let b = app.ui.box_model(node).unwrap().border;
    let (x, y) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
    app.send(key('C'));
    // the first move asks the timeline for its parts; it gives them in its frame
    app.send(Input::PointerMove { x, y: y + 1.0 });
    app.send(Input::PointerMove { x, y });
    app.click(x, y);
    // the dropdown (or a node inside it) is selected, not the layer part
    let picked = app.inspector.selected().expect("a node is selected");
    assert!(app.ui.context().tree().is_ancestor(node, picked), "picked {picked:?}, not in {node:?}");
    assert_eq!(app.inspector.selected_part(), None);
    assert!(app.actions.is_empty(), "the pick went to the app");
    let held = app.ui.region_holding(node);
    assert!(held.as_ref().is_some_and(|(_, path)| path.ends_with("/mode:0")), "{held:?}");
    // the tree shows it under the layer part and its mode part
    let parts = app.texts("ins-part");
    for kind in ["layer", "mode"] {
        assert!(parts.iter().any(|p| p == kind), "{parts:?}");
    }
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}

#[test]
fn a_pick_on_the_timeline_selects_a_keyframe_part() {
    let mut app = App::with_demo_timeline();
    // a key in the left half of the window (the panel is on the right)
    let in_view = |app: &App, k| app.ui.box_model(k).is_some_and(|b| b.border.width > 0.0 && b.border.x > 0.0 && b.border.x < W / 2.0 && b.border.y < H);
    let node = app.ui.select("tl-key").unwrap().into_iter().find(|&k| in_view(&app, k)).expect("a keyframe in view");
    let b = app.ui.box_model(node).unwrap().border;
    let (x, y) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
    app.send(key('C'));
    // the first move asks the timeline for its parts; it gives them in its frame
    app.send(Input::PointerMove { x, y: y + 1.0 });
    app.send(Input::PointerMove { x, y });
    let mark = app.ui.highlight().expect("a highlight");
    let part = mark.part.expect("the keyframe part is marked, not a node");
    assert!(part.x <= x && x <= part.x + part.width && part.y <= y && y <= part.y + part.height, "{part:?}");
    app.click(x, y);
    let chosen = app.inspector.selected_part().expect("a part is selected").to_string();
    assert!(chosen.contains("/key:"), "{chosen}");
    assert!(app.actions.is_empty(), "the pick went to the app");
    // the tree shows parts in their own style, and the crumb names the part
    assert!(!app.texts("ins-part").is_empty());
    assert!(app.texts("ins-crumb").iter().any(|c| c.contains("key#")), "{:?}", app.texts("ins-crumb"));
    // Props lists the key's properties, the editable ones as fields
    app.click_part("ins-tab", Some("Props"));
    let keys = app.texts("ins-key");
    for name in ["time", "ease-in", "ease-out"] {
        assert!(keys.iter().any(|k| k == name), "{keys:?}");
    }
    assert_eq!(app.inspector.take_warnings(), Vec::<String>::new());
}
