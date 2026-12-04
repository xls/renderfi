//! A value set after a widget was built shows.
//!
//! Two tests, both through `Ui::set` and through the protocol
//! (`DOM.setAttributeValue`, `Renderfi.setProperty`), with the frames an
//! app's loop runs after a change and no other input:
//!
//! - **the sweep** builds every element type the palette offers, sets
//!   each of the type's own properties, and asks whether what is shown
//!   changed (the pixels, or what a screen reader gets). A property that
//!   cannot show on an empty element by itself is in [`BEHAVIOUR`] or
//!   [`NEEDS_CONTENT`] with the reason; a property that is in neither and
//!   shows nothing fails the test.
//! - **the cases** give the properties that need content their content: a
//!   menu with items (closed, and while it is open), a select with
//!   options, a slider with a value.

use renderfi::{Input, Modifiers, NodeId, PointerButton, Ui, Value};
use rf_inspect::{Agent, Json};
use rf_widgets::Widgets;

const W: f32 = 420.0;
const H: f32 = 320.0;

/// Properties that change what input does, not what is shown.
const BEHAVIOUR: &[(&str, &str)] = &[
    ("cursor", "the pointer's shape is not in the picture"),
    ("focusable", "it decides where Tab stops"),
    ("loading", "it decides when the image file is fetched (lazy), not how it looks"),
    ("pointer-events", "it decides what a click hits"),
    ("tooltip", "it shows after the pointer rests on the widget"),
    ("tooltip-key", "it shows after the pointer rests on the widget"),
    ("validate", "validity shows after the user changed the value"),
    ("required", "validity shows after the user changed the value"),
    ("pattern", "validity shows after the user changed the value"),
    ("min-length", "validity shows after the user changed the value"),
    ("max-length", "it limits what can be typed"),
    ("cols", "it widens a textarea only when nothing else gives its width (here its column stretches it)"),
    ("readonly", "it stops typing into the field"),
    ("text-args", "it fills {placeholders}, and the text has none"),
    ("size-text", "it widens a box only when the box takes its width from its text"),
    ("group", "it joins buttons so that one is checked"),
    ("name", "it joins radios so that one is checked"),
    ("delay", "the time before a search is sent"),
    ("speed", "how fast a drag changes the number"),
    ("restrict", "it limits what can be typed"),
    ("multiple", "how many sections may be open: it counts at the next click"),
    ("tab-inserts", "what the Tab key does"),
    ("autofilled", "it shows only through an :autofill rule of the page, and the default look has none"),
    ("read-only", "typing is refused"),
    ("readonly", "typing is refused; the text still selects"),
    ("user-select", "it decides what the mouse selects"),
    ("use-tabs", "what the Tab key inserts"),
    ("tab-size", "the width of tabs, and the text has none"),
    ("multi-cursor-modifier", "the key for more carets"),
    ("completion-triggers", "the characters that open the completion list"),
    ("cancel", "which button Escape presses"),
    ("resizes", "which node a splitter's drag resizes"),
    ("invert", "the direction of a splitter's drag"),
    ("axis", "the direction of a splitter's drag"),
    ("focus-host", "it gives the widget :focus and :focus-visible while a part has the focus, and the default look has no rule for it"),
    ("week-start", "the calendar shows it when it is open"),
    ("week-numbers", "the calendar shows it when it is open"),
    ("today", "the calendar shows it when it is open"),
    ("role", "a closed dialog is not in what a screen reader gets"),
    ("default", "it matches :default (checked at first, as in HTML); no built-in rule styles :default, as browsers have none"),
];

/// Properties that show only with content the empty element does not
/// have: (type or `*`, property or `*`, what it needs).
const NEEDS_CONTENT: &[(&str, &str, &str)] = &[
    ("*", "src", "an image or drawing the app registered under that name"),
    ("svg", "icon", "an icon of the skin with that name"),
    ("*", "placeholder", "(image, svg) a picture that is still loading"),
    ("image", "fit", "a picture"),
    ("show", "when", "children to show or hide"),
    ("image", "playing", "an animated picture"),
    ("*", "value", "a choice with that value (the cases test select, radio-group and segmented)"),
    ("progress", "low", "a value and an optimum: low, high and optimum give the fill the colour of the region the value is in (a meter)"),
    ("progress", "high", "a value and an optimum (see low)"),
    ("progress", "optimum", "a value above 0: the fill shows the colour of its region"),
    ("*", "min", "a value the range changes the place of (the cases test slider); a number-field's range counts at the user's next change"),
    ("*", "max", "a value the range changes the place of (the cases test slider and progress)"),
    ("*", "step", "it counts at the user's next change"),
    ("*", "password", "text to hide (the cases test input)"),
    ("textarea", "text-key", "(a text area shows its own text, not a language's)"),
    ("dock-max", "label", "no language on show (its label-key rf.dock.maximize wins, the widgets' tables have it)"),
    ("textarea", "overflow", "more text than fits"),
    ("menu-item", "*", "an open menu (the cases)"),
    ("option", "*", "a select around it (the cases)"),
    ("dialog", "*", "an open dialog"),
    ("dialog-button", "*", "an open dialog"),
    ("drawer", "*", "an open drawer (crates/rf-widgets/tests/drawer.rs tests each property)"),
    ("grid-template", "*", "a data grid with rows"),
    ("data-grid", "*", "a model with rows"),
    ("tree-view", "*", "a model with rows"),
    ("tree-column", "*", "a tree with rows"),
    ("tree-template", "*", "a tree-view with rows (it is never shown itself)"),
    ("property-grid", "*", "a schema"),
    ("code-editor", "*", "text"),
    ("time-ruler", "*", "a size and a range (it is laid out by the timeline)"),
    ("tab", "*", "a tabs widget around it"),
    ("tabs", "*", "tabs"),
    ("combo-box", "filter", "an open list"),
    ("toolbar", "orientation", "buttons"),
    ("crumb", "*", "breadcrumbs around it"),
    ("search-field", "*", "typed text"),
    ("accordion", "*", "sections"),
    ("carousel", "*", "slides (crates/rf-widgets/tests/carousel.rs tests each property)"),
    ("dock-area", "*", "a live dock around it (crates/rf-widgets/tests/dock.rs tests the dock)"),
    ("dock-panel", "*", "a live dock around it"),
    ("dock-split", "*", "a live dock around it"),
    ("backdrop", "top-layer", "a node inside it: a backdrop is transparent, and the top layer changes only what is drawn over it"),
    ("toast", "gesture-axis", "a swipe (crates/rf-widgets/tests/toasts.rs tests the swipe of each placement)"),
    ("toast-stack", "placement", "toasts made by Widgets::show_toast (crates/rf-widgets/tests/toasts.rs tests each placement)"),
];

/// Types whose picture changes by itself (an animation, the clock).
const MOVING: &[&str] = &["spinner", "time-picker"];

struct Stage {
    ui: Ui,
    widgets: Widgets,
    agent: Agent,
    node: NodeId,
}

impl Stage {
    /// A UI with `markup` in it, as an app has it after its first frames.
    /// The node under test is the one with the id `x`, else the first.
    fn new(markup: &str) -> Option<Stage> {
        let mut ui = Ui::with_threads(1);
        ui.set_mode(renderfi::Mode::Debug);
        ui.set_time(0.0);
        ui.load_default_fonts();
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
        ui.set_language_text("en", "k.one = Translated one\nk.two = Translated two");
        let root = ui.load_markup(&format!("<box id=\"stage\" style=\"width: {W}; height: {H}; color: #ffffff; background-color: #202020; padding: 20; align-items: flex-start\">{markup}</box>")).ok()?;
        ui.set_root(root).unwrap();
        let widgets = Widgets::new(&mut ui).ok()?;
        let node = ui.find("x").or_else(|| ui.context().node(root)?.children.first().copied())?;
        let mut stage = Stage { ui, widgets, agent: Agent::new("props"), node };
        stage.frames();
        Some(stage)
    }

    /// The turns of an app's loop after a change, with no input.
    fn frames(&mut self) {
        for _ in 0..3 {
            self.ui.update(W, H);
            self.widgets.frame(&mut self.ui);
            self.ui.set_time(self.ui.now() + 0.5);
        }
        self.ui.update(W, H);
    }

    /// What is shown: the pixels, and the UI as a screen reader gets it.
    fn shown(&mut self) -> (Vec<u32>, String) {
        self.frames();
        let pixels = self.ui.render(W as u32, H as u32, 1.0).pixels().0.to_vec();
        let snapshot = self.agent.call(&mut self.ui, "Renderfi.snapshot", &Json::obj([("all", true.into())])).map(|j| j.get("snapshot").as_str().unwrap_or_default().to_string()).unwrap_or_default();
        (pixels, snapshot)
    }

    /// Set a property one of the three ways. False: the value was refused.
    fn set(&mut self, way: &str, name: &str, value: &str) -> bool {
        match way {
            "Ui::set" => self.ui.set(self.node, name, value).is_ok(),
            method => self.agent.call(&mut self.ui, method, &Json::obj([("nodeId", self.node.0.into()), ("name", name.into()), ("value", value.into())])).is_ok(),
        }
    }

    /// A click in the middle of the node with this id, as a user does it.
    fn click(&mut self, id: &str) {
        let r = self.ui.box_model(self.ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).expect("laid out").border;
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        for input in [Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y, button: PointerButton::Primary }] {
            self.widgets.input(&mut self.ui, input);
        }
        self.frames();
    }
}

const WAYS: [&str; 3] = ["Ui::set", "DOM.setAttributeValue", "Renderfi.setProperty"];

/// Values to try for a property: one of them should show.
fn candidates(p: &Json) -> Vec<String> {
    let now = match p.get("value") {
        Json::Str(s) => s.clone(),
        Json::Null => String::new(),
        other => other.to_string(),
    };
    let name = p.get("name").as_str().unwrap_or("");
    let all: Vec<String> = match p.get("kind").as_str().unwrap_or("") {
        "bool" => vec![(now != "true").to_string()],
        "int" => ["1", "3", "40", "70"].map(String::from).to_vec(),
        "float" => ["1", "0.5", "40", "70"].map(String::from).to_vec(),
        "color" => vec!["#ff0000".into(), "#00ff00".into()],
        "length" => vec!["37".into(), "120".into()],
        "edges" => vec!["9".into()],
        "enum" => p.get("values").items().iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        // text: a language key for the -key properties, else words, a number, a date, a time, a color
        _ if name.ends_with("-key") => vec!["k.one".into(), "k.two".into()],
        _ => ["Zq Xy", "42", "2031-05-17", "07:45", "#ff0000", "one,two,three"].map(String::from).to_vec(),
    };
    all.into_iter().filter(|v| *v != now).collect()
}

fn listed(ty: &str, name: &str) -> bool {
    BEHAVIOUR.iter().any(|(n, _)| *n == name) || NEEDS_CONTENT.iter().any(|(t, n, _)| (*t == "*" || *t == ty) && (*n == "*" || *n == name))
}

#[test]
fn every_own_property_of_every_element_type_shows_when_it_is_set() {
    let palette = rf_editor::palette(&Stage::new("<box/>").expect("a stage").ui);
    let mut dead: Vec<String> = Vec::new();
    let mut checked = 0;
    for entry in palette.iter().filter(|e| e.group != "Components" && !MOVING.contains(&e.name.as_str())) {
        let Some(mut stage) = Stage::new(&entry.markup) else {
            dead.push(format!("{}: its palette markup does not build: {}", entry.name, entry.markup));
            continue;
        };
        let props = stage.agent.call(&mut stage.ui, "Renderfi.getProperties", &Json::obj([("nodeId", stage.node.0.into())])).unwrap();
        for p in props.get("properties").items() {
            let name = p.get("name").as_str().unwrap_or("").to_string();
            // the type's own properties (what every node has is the engine's: names, roles, behaviour)
            let own = p.get("declaredBy").as_str() != Some("node");
            let skip = !own || renderfi::STYLE_CATEGORIES.contains(&p.get("category").as_str().unwrap_or("")) || name.starts_with("on-") || p.get("flags").items().iter().any(|f| f.as_str() == Some("readOnly"));
            if skip || listed(&entry.name, &name) {
                continue;
            }
            checked += 1;
            let before = stage.shown();
            let was = stage.ui.context().lookup_atom(&name).and_then(|a| stage.ui.context().get_set(stage.node, a).cloned());
            for way in WAYS {
                let mut shows = false;
                for value in candidates(p) {
                    shows = stage.set(way, &name, &value) && stage.shown() != before;
                    // back to what it was, for the next value and the next property
                    let _ = stage.ui.set(stage.node, name.as_str(), was.clone().unwrap_or(Value::Null));
                    if shows {
                        break;
                    }
                }
                if !shows {
                    dead.push(format!("{}.{name} ({}) set with {way}", entry.name, p.get("kind").as_str().unwrap_or("")));
                    break;
                }
                if stage.shown() != before {
                    dead.push(format!("{}.{name}: taking the value away again does not bring the first picture back", entry.name));
                    stage = Stage::new(&entry.markup).expect("it built before");
                    break;
                }
            }
        }
    }
    println!("{checked} own properties of {} element types show when they are set", palette.len());
    assert!(checked > 20, "{checked}");
    assert!(dead.is_empty(), "{} properties show nothing after they are set (fix the widget, or list them with the reason):\n  {}", dead.len(), dead.join("\n  "));
}

const MENU: &str = "<menu-bar><menu id=\"m\" title=\"Menu\"><menu-item id=\"x\" on-click=\"one\">One</menu-item><menu-item on-click=\"two\">Two</menu-item></menu></menu-bar>";
const SELECT: &str = "<select id=\"s\" value=\"a\"><option id=\"x\" value=\"a\">Alpha</option><option value=\"b\">Beta</option></select>";

/// One property with the content it needs: the markup (the node under
/// test has the id `x`), the property, the value, and the id of a node to
/// click so that the property's place shows (a menu to open).
const CASES: &[(&str, &str, &str, Option<&str>)] = &[
    // a menu's items show in its popup
    (MENU, "text", "Changed", Some("m")),
    (MENU, "text-key", "k.one", Some("m")),
    (MENU, "shortcut", "Ctrl+K", Some("m")),
    (MENU, "checked", "true", Some("m")),
    (MENU, "disabled", "true", Some("m")),
    // the chosen option's text is the select's text; the list shows every option
    (SELECT, "text", "Changed", None),
    (SELECT, "text", "Changed", Some("s")),
    (SELECT, "disabled", "true", Some("s")),
    ("<select id=\"x\" value=\"a\"><option value=\"a\">Alpha</option><option value=\"b\">Beta</option></select>", "value", "b", None),
    ("<radio-group id=\"x\" value=\"a\"><radio value=\"a\">A</radio><radio value=\"b\">B</radio></radio-group>", "value", "b", None),
    ("<segmented id=\"x\" value=\"a\"><segment value=\"a\">A</segment><segment value=\"b\">B</segment></segmented>", "value", "b", None),
    // ranges, with a value they change
    ("<slider id=\"x\" value=\"50\" style=\"width: 200\"/>", "max", "200", None),
    ("<slider id=\"x\" value=\"50\" style=\"width: 200\"/>", "min", "40", None),
    ("<progress id=\"x\" value=\"50\"/>", "max", "200", None),
    // text fields
    ("<input id=\"x\" text=\"secret\"/>", "password", "true", None),
    ("<input id=\"x\"/>", "placeholder", "Type here", None),
    ("<input id=\"x\" text=\"abc\"/>", "text", "A longer text", None),
    ("<textarea id=\"x\" text=\"abc\"/>", "text", "Two\nlines", None),
    // labels of widgets that copy their text into a part
    ("<checkbox id=\"x\">Old</checkbox>", "text", "New label", None),
    ("<toggle id=\"x\">Old</toggle>", "text", "New label", None),
    ("<radio id=\"x\">Old</radio>", "text", "New label", None),
    ("<menu-bar><menu id=\"x\" title=\"Old\"/></menu-bar>", "title", "New title", None),
    ("<menu-bar><menu id=\"x\" title=\"Old\"/></menu-bar>", "title-key", "k.one", None),
];

#[test]
fn a_property_that_needs_content_shows_when_it_is_set() {
    let mut dead: Vec<String> = Vec::new();
    for &(markup, name, value, open) in CASES {
        for way in WAYS {
            let what = format!("{name}={value:?} with {way} in {markup}");
            // set while its place is closed, then look (open it when it has to be opened)
            let look = |stage: &mut Stage| {
                if let Some(id) = open {
                    stage.click(id);
                }
                stage.shown()
            };
            let mut plain = Stage::new(markup).unwrap_or_else(|| panic!("{markup} does not build"));
            let before = look(&mut plain);
            let mut stage = Stage::new(markup).expect("it built before");
            assert!(stage.set(way, name, value), "{what}: the value is refused");
            if look(&mut stage) == before {
                dead.push(what.clone());
            }
            // set while its place is open: the open popup follows
            if open.is_some() {
                assert!(plain.set(way, name, value));
                if plain.shown() == before {
                    dead.push(format!("{what}, while it is open"));
                }
            }
        }
    }
    assert!(dead.is_empty(), "{} changes do not show:\n  {}", dead.len(), dead.join("\n  "));
}
