//! The HTML preset, element by element: what React output uses. One test
//! page per element or group (see the guide page "Porting from the web").

use crate::*;

fn load(src: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    (ui, root)
}

fn id(ui: &Ui, name: &str) -> NodeId {
    ui.find(name).unwrap_or_else(|| panic!("no #{name}"))
}

fn rect(ui: &Ui, name: &str) -> Rect {
    ui.layout(id(ui, name)).unwrap().rect
}

/// Without the widgets an svg with a size in a button keeps it, alone or
/// beside text (rf-widgets has the same test with its icon rule).
#[test]
fn an_svg_with_a_size_in_a_button_keeps_it() {
    let (ui, _) = load(
        r#"<link rel="preset" href="html">
<div style="font-size: 16px">
  <button style="display: flex; align-items: center; justify-content: center; width: 40px; height: 40px"><svg id="alone" viewBox="0 0 24 24" width="20" height="20"><path d="M4 12 L20 12" stroke="black"/></svg></button>
  <button style="font-size: 14px"><svg id="beside" viewBox="0 -960 960 960" width="15" height="15"><path d="M0 0 L960 0" stroke="black"/></svg> Save</button>
</div>"#,
    );
    for (name, side) in [("alone", 20.0), ("beside", 15.0)] {
        let r = rect(&ui, name);
        assert_eq!((r.width, r.height), (side, side), "{name}");
    }
}

fn type_name(ui: &Ui, node: NodeId) -> String {
    let n = ui.context().node(node).unwrap();
    ui.context().atom_name(ui.context().registry().get(n.ty).unwrap().name).unwrap().to_string()
}

fn kids(ui: &Ui, node: NodeId) -> Vec<String> {
    ui.context().node(node).unwrap().children.iter().map(|&c| type_name(ui, c)).collect()
}

fn click_at(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    ui.input(Input::PointerMove { x, y });
    let mut out = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    out.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    out
}

fn click(ui: &mut Ui, name: &str) -> Vec<Action> {
    let r = rect(ui, name);
    click_at(ui, r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn key(ui: &mut Ui, key: Key) -> Vec<Action> {
    ui.input(Input::Key { key, pressed: true, mods: Modifiers::default() })
}

// ---- button ---------------------------------------------------------------------

const BUTTONS: &str = r#"<link rel="preset" href="html">
<div>
  <style>.btn { gap: 8px }</style>
  <button id="save" class="btn" on-click="save"><img id="icon" src="icon" width="16" height="16"> <span id="label">Save</span></button>
  <button id="plain" on-click="plain">Plain</button>
  <button id="deep" on-click="deep"><span><b>Deep</b> <i>nested</i></span> text</button>
  <p id="line">Press <button id="inline">here</button> to go on.</p>
</div>"#;

#[test]
fn a_button_holds_elements() {
    let (mut ui, _) = load(BUTTONS);
    let save = id(&ui, "save");
    assert_eq!(type_name(&ui, save), "button");
    // a box: the icon and the text are items of its row
    assert_eq!(kids(&ui, save), ["img", "anonymous-text"]);
    let (icon, label, button) = (rect(&ui, "icon"), ui.layout(ui.context().node(save).unwrap().children[1]).unwrap().rect, rect(&ui, "save"));
    assert!(label.x >= icon.x + icon.width + 8.0 - 0.01, "the gap of the button's row: {icon:?} {label:?}");
    assert!((icon.y + icon.height / 2.0 - (button.y + button.height / 2.0)).abs() < 1.0, "the content is centered: {icon:?} in {button:?}");
    // text only: one text child
    assert_eq!(kids(&ui, id(&ui, "plain")), ["text"]);
    // spans in spans and text: one text child that holds them
    assert_eq!(kids(&ui, id(&ui, "deep")), ["anonymous-text"]);
    // a click on the icon or on the text is a click on the button
    let a = click(&mut ui, "icon");
    assert!(a.iter().any(|a| &*a.name == "save" && a.node == save), "{a:?}");
    let a = click(&mut ui, "plain");
    assert!(a.iter().any(|a| &*a.name == "plain"), "{a:?}");
    // a button can take the focus; Enter clicks it
    assert!(ui.can_focus(save));
    ui.focus(Some(save));
    let a = key(&mut ui, Key::Enter);
    assert!(a.iter().any(|a| &*a.name == "save"), "{a:?}");
    // the button is named by the text inside it
    assert_eq!(ui.accessible_name(save), "Save");
    // a button in a line of text is a box in that line
    let line = id(&ui, "line");
    assert_eq!(kids(&ui, line), ["anonymous-span", "button", "anonymous-span"]);
    assert_eq!(ui.layout(line).unwrap().text.as_ref().unwrap().lines.len(), 1);
    assert!(ui.take_warnings().iter().all(|w| w.contains("no image named")));
}

/// A point on the letters of `piece` (a span or a link in a text): `k`
/// bytes after its start, in the middle of its line.
pub(crate) fn piece_point(ui: &Ui, piece: NodeId, k: usize) -> (f32, f32) {
    let mut t = piece;
    while ui.layout(t).unwrap().is_span {
        t = ui.context().node(t).unwrap().parent.unwrap();
    }
    let l = ui.layout(t).unwrap();
    let spans = l.spans();
    let i = spans.iter().position(|s| s.1 == piece).expect("a piece of the text");
    let start = if i == 0 { 0 } else { spans[i - 1].0 };
    let (x, top, h) = l.text.as_ref().unwrap().caret(start + k);
    (l.content.x + x + 1.5, l.content.y + top + h / 2.0)
}

fn press_at(ui: &mut Ui, (x, y): (f32, f32)) -> Vec<Action> {
    click_at(ui, x, y)
}

// ---- label ---------------------------------------------------------------------

const LABELS: &str = r#"<link rel="preset" href="html">
<form>
  <div><label id="l-name" for="name">Name</label> <input id="name"></div>
  <label id="l-mail">Email <input id="mail" type="email"></label>
  <div><label id="l-go" for="go">Start</label> <button id="go" on-click="go">Go</button></div>
  <label id="l-none">Nothing here</label>
</form>"#;

#[test]
fn a_label_works_and_names_its_control() {
    let (mut ui, _) = load(LABELS);
    let (name, mail, go) = (id(&ui, "name"), id(&ui, "mail"), id(&ui, "go"));
    // a click on the label focuses the field it is for (the label is a
    // piece of the line it shares with the field)
    let p = piece_point(&ui, id(&ui, "l-name"), 1);
    click_at(&mut ui, p.0, p.1);
    assert_eq!(ui.focused(), Some(name));
    // a label around a field: a click on its text focuses the field
    let text = ui.context().node(id(&ui, "l-mail")).unwrap().children[0];
    let p = piece_point(&ui, text, 1);
    click_at(&mut ui, p.0, p.1);
    assert_eq!(ui.focused(), Some(mail));
    // a label for a button clicks it
    let p = piece_point(&ui, id(&ui, "l-go"), 1);
    let a = click_at(&mut ui, p.0, p.1);
    assert!(a.iter().any(|a| &*a.name == "go" && a.node == go), "{a:?}");
    // a label for nothing does nothing
    let a = click(&mut ui, "l-none");
    assert!(a.is_empty(), "{a:?}");
    // screen readers hear the label as the name
    assert_eq!(ui.accessible_name(name), "Name");
    assert_eq!(ui.accessible_name(mail), "Email");
    assert_eq!(ui.accessible_name(go), "Start");
}

// ---- nested inline elements and links ------------------------------------------

const INLINE: &str = r#"<link rel="preset" href="html">
<div style="width: 220px">
  <style>
    .note b { color: red }
    a:hover { color: green }
  </style>
  <p id="deep" class="note">x <b id="b1">bold <i id="i1">both <u id="u1">all</u></i></b> y</p>
  <p id="wrap">Words before <a id="long" href="/docs" target="_blank">a link that is long enough to break</a> after.</p>
  <p id="inner">See <a id="a2" href="/x"><span id="s2">nested</span> <b id="b2">link</b></a>.</p>
  <p id="plain">No link <b id="b3">here</b>.</p>
</div>"#;

#[test]
fn inline_elements_nest_and_inherit() {
    let (ui, _) = load(INLINE);
    // the tree is the markup's
    assert_eq!(kids(&ui, id(&ui, "deep")), ["anonymous-span", "b", "anonymous-span"]);
    assert_eq!(kids(&ui, id(&ui, "b1")), ["anonymous-span", "i"]);
    assert_eq!(kids(&ui, id(&ui, "i1")), ["anonymous-span", "u"]);
    // the innermost piece has the look of every element around it, rules too
    let s = ui.layout(id(&ui, "u1")).unwrap().style.text;
    assert!(s.bold() && s.italic, "bold from <b>, italic from <i>");
    assert_eq!(s.color, 0xFFFF_0000, "'.note b' is red, and the color is inherited");
    // the text is one line of pieces in order
    let deep = ui.layout(id(&ui, "deep")).unwrap();
    assert_eq!(deep.text.as_ref().unwrap().lines.len(), 1);
    let text: Vec<NodeId> = deep.spans().iter().map(|s| s.1).collect();
    assert!(text.contains(&id(&ui, "u1")) && text.contains(&id(&ui, "b1")));
    // text without a link: the pointer finds the text node, not a piece
    let plain = id(&ui, "plain");
    let p = piece_point(&ui, id(&ui, "b3"), 1);
    assert_eq!(ui.hit_test(p.0, p.1), Some(plain));
}

#[test]
fn a_link_that_breaks_across_lines_is_one_link() {
    let (mut ui, _) = load(INLINE);
    let long = id(&ui, "long");
    let wrap = ui.layout(id(&ui, "wrap")).unwrap();
    assert!(wrap.text.as_ref().unwrap().lines.len() >= 2, "the link breaks");
    // its first and its last letters are on two lines; both are the link
    let len = ui.get(long, "text").unwrap().as_str().unwrap().len();
    let (first, last) = (piece_point(&ui, long, 0), piece_point(&ui, long, len - 2));
    assert!(last.1 > first.1 + 5.0, "{first:?} {last:?}");
    assert_eq!(ui.hit_test(first.0, first.1), Some(long));
    assert_eq!(ui.hit_test(last.0, last.1), Some(long));
    // a click on either piece sends the link's action
    for at in [first, last] {
        let a = press_at(&mut ui, at);
        assert!(a.iter().any(|a| &*a.name == "link" && a.node == long), "{a:?}");
    }
    // hover on the second line: the whole link is hovered
    ui.input(Input::PointerMove { x: last.0, y: last.1 });
    ui.update(600.0, 900.0);
    assert_eq!(ui.layout(long).unwrap().style.text.color, 0xFF00_8000, "a:hover");
    // the text before it is not the link
    let before = piece_point(&ui, ui.context().node(id(&ui, "wrap")).unwrap().children[0], 1);
    assert_eq!(ui.hit_test(before.0, before.1), Some(id(&ui, "wrap")));
    // a link takes the focus; Enter follows it
    assert!(ui.can_focus(long));
    ui.focus(Some(long));
    let a = key(&mut ui, Key::Enter);
    assert!(a.iter().any(|a| &*a.name == "link" && a.node == long), "{a:?}");
    // it is a link for screen readers, named by its text
    ui.update(600.0, 900.0);
    let dump = ui.dump_accessibility();
    assert!(dump.contains("link \"a link that is long enough to break\""), "{dump}");
}

#[test]
fn elements_inside_a_link_are_the_link() {
    let (mut ui, _) = load(INLINE);
    let (a2, b2) = (id(&ui, "a2"), id(&ui, "b2"));
    assert_eq!(kids(&ui, a2), ["span", "anonymous-span", "b"]);
    // the pointer is on the bold word; the action is the link's
    let p = piece_point(&ui, b2, 1);
    assert_eq!(ui.hit_test(p.0, p.1), Some(b2));
    let a = press_at(&mut ui, p);
    assert!(a.iter().any(|a| &*a.name == "link" && a.node == a2 && a.target == b2), "{a:?}");
    assert_eq!(ui.accessible_name(a2), "nested link");
    // a link's action has its href
    assert!(a.iter().any(|a| a.payload == Value::from("/x")), "{a:?}");
}

/// Is `name` shown (laid out with a size)?
fn shown(ui: &Ui, name: &str) -> bool {
    ui.layout(id(ui, name)).is_some_and(|l| l.style.layout.display != rf_layout::Display::None && l.rect.height > 0.0)
}

// ---- form elements (without rf-widgets) ------------------------------------------

const FORM: &str = r#"<link rel="preset" href="html">
<form id="f" on-submit="save">
  <fieldset id="fs">
    <legend id="lg">Account</legend>
    <label for="email">Email</label> <input id="email" name="email" type="email" required maxlength="40" value="a@b.c">
    <input id="age" name="age" type="number" min="1" max="120" step="1" value="30">
    <input id="day" name="day" type="date" value="2026-11-28">
    <input id="token" name="token" type="hidden" value="xyz">
    <input id="pic" name="pic" type="file" accept="image/*">
    <output id="out" name="total" for="age">30</output>
  </fieldset>
  <button id="ok">Save</button>
  <button id="rs" type="reset">Reset</button>
  <button id="other" type="button" on-click="other">Other</button>
</form>"#;

#[test]
fn form_elements_map_to_nodes() {
    let (mut ui, _) = load(FORM);
    let ty = |ui: &Ui, n: &str| type_name(ui, id(ui, n));
    assert_eq!([ty(&ui, "fs"), ty(&ui, "lg"), ty(&ui, "email"), ty(&ui, "age"), ty(&ui, "day")], ["fieldset", "legend", "input", "input", "input"]);
    assert_eq!([ty(&ui, "token"), ty(&ui, "pic"), ty(&ui, "out")], ["hidden-input", "file-input", "output"]);
    let email = id(&ui, "email");
    // the HTML names of the rules are the engine's
    assert_eq!(ui.get(email, "max-length").unwrap(), Value::Int(40));
    assert_eq!(ui.get(email, "required").unwrap(), Value::Bool(true));
    // (type=email has its own rule, no pattern: Ui::field_rule)
    assert_eq!(ui.get(email, "pattern").unwrap(), Value::from(""), "type=email");
    let age = id(&ui, "age");
    assert_eq!((ui.get(age, "min").unwrap(), ui.get(age, "step").unwrap(), ui.get(age, "text").unwrap()), (Value::from("1"), Value::from("1"), Value::from("30")));
    // a legend names its fieldset; a hidden input is not shown
    assert_eq!(ui.accessible_name(id(&ui, "fs")), "Account");
    assert!(!shown(&ui, "token"));
    assert!(shown(&ui, "pic") && shown(&ui, "out"));
    // without rf-widgets a date is a text field, and a warning names the widget
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("type=\"date\"") && w.contains("date-picker")), "{w:?}");
    // a click on the file input asks the app for a file dialog
    let a = click(&mut ui, "pic");
    assert!(a.iter().any(|a| &*a.name == "html:file"), "{a:?}");
}

#[test]
fn a_form_submits_its_data_and_resets() {
    let (mut ui, _) = load(FORM);
    let (f, email) = (id(&ui, "f"), id(&ui, "email"));
    let data = "email=a%40b.c&age=30&day=2026-11-28&token=xyz&pic=";
    assert_eq!(ui.form_data(f)[0], ("email".to_string(), "a@b.c".to_string()));
    // Enter in a field submits the form, with its data
    ui.focus(Some(email));
    let a = key(&mut ui, Key::Enter);
    assert!(a.iter().any(|a| &*a.name == "save" && a.event == "submit" && a.node == f && a.payload == Value::from(data)), "{a:?}");
    // so does a submit button (a button in a form is one)
    let a = click(&mut ui, "ok");
    assert!(a.iter().any(|a| &*a.name == "save" && a.payload == Value::from(data)), "{a:?}");
    // a type="button" button does not submit
    let a = click(&mut ui, "other");
    assert!(a.iter().any(|a| &*a.name == "other") && !a.iter().any(|a| a.event == "submit"), "{a:?}");
    // a reset puts the first values back
    ui.set(email, "text", "changed").unwrap();
    let a = click(&mut ui, "rs");
    assert!(a.iter().any(|a| &*a.name == "reset" && a.event == "reset" && a.node == f), "{a:?}");
    assert_eq!(ui.get(email, "text").unwrap(), Value::from("a@b.c"));
    // the preset checks the rules itself: no warning
    assert!(!ui.take_warnings().iter().any(|w| w.contains("without checking")));
}

/// As in a browser: a form with a wrong field is not submitted; the field
/// gets the focus and shows :user-invalid. `novalidate` submits anyway.
#[test]
fn a_form_with_a_wrong_field_is_not_submitted() {
    let page = |novalidate: &str| format!(r#"<link rel="preset" href="html"><form id="f" on-submit="go" {novalidate}><input id="a" name="a"><input id="r" name="r" required><button id="b">Go</button></form>"#);
    let (mut ui, _) = load(&page(""));
    let r = id(&ui, "r");
    assert!(ui.matches(r, ":invalid").unwrap() && !ui.matches(r, ":user-invalid").unwrap());
    let a = click(&mut ui, "b");
    assert!(!a.iter().any(|a| a.event == "submit"), "{a:?}");
    ui.update(600.0, 900.0);
    assert_eq!(ui.focused(), Some(r), "the wrong field has the focus");
    assert!(ui.matches(r, ":user-invalid").unwrap());
    ui.set(r, "text", "x").unwrap();
    ui.update(600.0, 900.0);
    assert!(ui.matches(r, ":valid").unwrap() && !ui.matches(r, ":user-invalid").unwrap());
    let a = click(&mut ui, "b");
    assert!(a.iter().any(|a| &*a.name == "go" && a.event == "submit"), "{a:?}");
    let (mut ui, _) = load(&page("novalidate"));
    let a = click(&mut ui, "b");
    assert!(a.iter().any(|a| &*a.name == "go" && a.event == "submit"), "novalidate: {a:?}");
}

/// As in a browser: the first wrong field of a stopped submit shows a
/// bubble under it with its message (Chromium's words). The bubble goes
/// when the field changes, when it loses the focus, and after 5 seconds.
#[test]
fn a_stopped_submit_shows_the_message_in_a_bubble() {
    let (mut ui, _) = load(r#"<link rel="preset" href="html"><body style="margin: 0"><form id="f" on-submit="go"><input id="a" name="a"><input id="r" name="r" required><input id="e" type="email" value="ab"><input id="p" pattern="[0-9]+" title="Digits only." value="x"><button id="b">Go</button></form></body>"#);
    ui.set_time(0.0);
    let bubble = |ui: &Ui| ui.select("validation-bubble").unwrap();
    let submit = |ui: &mut Ui| {
        let a = click(ui, "b");
        assert!(!a.iter().any(|a| a.event == "submit"), "{a:?}");
        ui.update(600.0, 900.0);
        let b = bubble(ui);
        assert_eq!(b.len(), 1, "one bubble");
        (b[0], ui.get(b[0], "text").unwrap().as_str().unwrap_or("").to_string())
    };
    assert!(bubble(&ui).is_empty());
    let (b, text) = submit(&mut ui);
    assert_eq!(text, "Please fill out this field.");
    assert_eq!(ui.access_role(b).as_deref(), Some("alert"));
    // under the field, at its left
    let (f, r) = (ui.screen_rect(id(&ui, "r")).unwrap(), ui.screen_rect(b).unwrap());
    assert_eq!((r.x, r.y), (f.x.round(), (f.y + f.height + 4.0).round()));
    assert!(r.width > 50.0 && r.height > 10.0, "{r:?}");
    // the user types in the field: it goes
    ui.input(Input::Text("x".into()));
    ui.update(600.0, 900.0);
    assert!(bubble(&ui).is_empty());
    // the email field is next: the message says what is wrong
    let (_, text) = submit(&mut ui);
    assert_eq!(text, "Please include an '@' in the email address. 'ab' is missing an '@'.");
    assert_eq!(ui.focused(), Some(id(&ui, "e")));
    // the focus goes to another field: it goes
    ui.focus(Some(id(&ui, "a")));
    ui.update(600.0, 900.0);
    assert!(bubble(&ui).is_empty());
    // after 5 seconds it goes by itself (the app is told when)
    let e = id(&ui, "e");
    ui.set(e, "text", "a@b.co").unwrap();
    ui.update(600.0, 900.0);
    let (_, text) = submit(&mut ui);
    assert_eq!(text, "Please match the requested format.\nDigits only.");
    assert!(ui.next_frame_in().is_some_and(|t| t > 4.9 && t <= 5.0), "{:?}", ui.next_frame_in());
    ui.set_time(5.0);
    ui.update(600.0, 900.0);
    assert!(bubble(&ui).is_empty());
    assert_eq!(ui.next_frame_in(), None);
}

/// The web's setCustomValidity: the app's message makes a field
/// :invalid whatever its value, stops a submit with the message in the
/// bubble, and an empty message clears it.
#[test]
fn a_custom_validity_message_stops_the_submit() {
    use crate::validity::CustomValidity;
    let (mut ui, _) = load(r#"<link rel="preset" href="html"><body style="margin: 0"><form id="f" on-submit="go"><input id="u" name="u" value="ada"><p id="t">text</p><button id="b">Go</button></form></body>"#);
    let u = id(&ui, "u");
    assert!(ui.matches(u, ":valid").unwrap());
    assert!(ui.set_custom_validity(u, &CustomValidity { message: "That name is taken." }));
    assert_eq!(ui.custom_validity(u), "That name is taken.");
    ui.update(600.0, 900.0);
    assert!(ui.matches(u, ":invalid").unwrap() && !ui.matches(u, ":user-invalid").unwrap());
    // a submit stops at the field: the focus and the bubble with the app's message
    let a = click(&mut ui, "b");
    assert!(!a.iter().any(|a| a.event == "submit"), "{a:?}");
    ui.update(600.0, 900.0);
    assert_eq!(ui.focused(), Some(u));
    assert!(ui.matches(u, ":user-invalid").unwrap());
    let bubble = ui.select("validation-bubble").unwrap();
    assert_eq!(bubble.len(), 1);
    assert_eq!(ui.get(bubble[0], "text").unwrap().as_str(), Some("That name is taken."));
    // a new value does not clear it, as in a browser
    ui.set(u, "text", "grace").unwrap();
    ui.update(600.0, 900.0);
    assert!(ui.matches(u, ":user-invalid").unwrap());
    // an empty message does: the submit goes through
    assert!(ui.set_custom_validity(u, &CustomValidity { message: "" }));
    ui.update(600.0, 900.0);
    assert!(ui.matches(u, ":user-valid").unwrap());
    let a = click(&mut ui, "b");
    assert!(a.iter().any(|a| &*a.name == "go" && a.event == "submit"), "{a:?}");
    // only a field of the page takes a message
    let t = id(&ui, "t");
    assert!(!ui.set_custom_validity(t, &CustomValidity { message: "x" }));
}

/// Gap 603: a form whose empty fields have a pattern (the page's, or
/// the one of `type="email"`) submits with no warning: an empty field
/// that is not required is valid, as in a browser. (The Litty port's
/// email step.)
#[test]
fn an_empty_field_with_a_pattern_is_valid() {
    let page = |field: &str| {
        format!(
            r#"<link rel="preset" href="html">
<body style="margin: 0; font: 16px/24px sans-serif">
<form id="f" on-submit="go">
  {field}
  <button id="b">Go</button>
</form>
</body>"#
        )
    };
    for field in [
        r#"<input id="email" type="email" autocomplete="username">"#,
        r#"<input id="email" type="url">"#,
        r#"<input id="email" type="text" pattern="[0-9]+">"#,
        r#"<input id="email" type="email" pattern=".+@example\.com">"#,
    ] {
        let (mut ui, _) = load(&page(field));
        ui.take_warnings();
        ui.focus(Some(id(&ui, "email")));
        let a = key(&mut ui, Key::Enter);
        assert!(a.iter().any(|a| &*a.name == "go" && a.event == "submit"), "{field}: {a:?}");
        assert_eq!(ui.take_warnings(), Vec::<String>::new(), "{field}");
    }
}

// ---- details, dialog, picture, media, inline svg -----------------------------------

const INTERACTIVE: &str = r#"<link rel="preset" href="html">
<div>
  <details id="d" on-toggle="tog"><summary id="s">More</summary><p id="body">Hidden text</p></details>
  <details id="d2" open><summary>Open</summary><p id="body2">Shown</p></details>
  <dialog id="dlg" open modal on-close="closed"><p>Hi</p><button id="in-dlg">OK</button></dialog>
  <picture><source srcset="a.avif" type="image/avif"><source srcset="b.webp 1x, b2.webp 2x" type="image/webp"><img id="pimg" src="c.jpg" alt="x"></picture>
  <video id="v" poster="poster.png" controls></video>
  <svg id="icon" viewBox="0 0 24 24" width="24" height="24" fill="none"><path d="M2 2 L22 22" stroke="black" stroke-width="2"/></svg>
</div>"#;

#[test]
fn details_open_and_close() {
    let (mut ui, _) = load(INTERACTIVE);
    let d = id(&ui, "d");
    assert!(!shown(&ui, "body") && shown(&ui, "body2"));
    ui.set(id(&ui, "dlg"), "open", false).unwrap(); // (the modal dialog would take the clicks)
    ui.update(600.0, 900.0);
    let a = click(&mut ui, "s");
    assert!(a.iter().any(|a| &*a.name == "tog" && a.event == "toggle" && a.node == d && a.payload == Value::Bool(true)), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(shown(&ui, "body"));
    let a = click(&mut ui, "s");
    assert!(a.iter().any(|a| a.payload == Value::Bool(false)), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(!shown(&ui, "body"));
}

/// A closed `details` hides its content whatever display the page gives
/// it, as in a browser (there the content is in a slot that is hidden).
/// The guard against hidden work (hidden_work_tests.rs) found it: rows
/// with `display: flex` showed in a closed `details`.
#[test]
fn a_closed_details_hides_content_with_a_display_of_its_own() {
    let (mut ui, _) = load(
        r#"<link rel="preset" href="html">
<div><style>.row { display: flex } .grid { display: grid }</style>
  <details id="d"><summary id="s">More</summary><div class="row" id="row">A row</div><div class="grid" id="grid">A grid</div></details>
</div>"#,
    );
    assert!(!shown(&ui, "row") && !shown(&ui, "grid"), "the content of a closed details shows");
    ui.set(id(&ui, "d"), "open", true).unwrap();
    ui.update(600.0, 900.0);
    assert!(shown(&ui, "row") && shown(&ui, "grid"));
    assert!(rect(&ui, "row").height > 0.0);
}

#[test]
fn a_modal_dialog_is_a_focus_scope_that_escape_closes() {
    let (mut ui, _) = load(INTERACTIVE);
    let dlg = id(&ui, "dlg");
    assert!(shown(&ui, "dlg"));
    assert_eq!(ui.modal_scope(), Some(dlg));
    let a = key(&mut ui, Key::Escape);
    assert!(a.iter().any(|a| &*a.name == "closed" && a.event == "close"), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(!shown(&ui, "dlg"));
    assert_eq!(ui.modal_scope(), None);
}

/// As a browser's showModal() dialog: a press outside a modal dialog does
/// not close it; `closedby="any"` closes it on a press outside too, and
/// `closedby="none"` not even on Escape.
#[test]
fn a_modal_dialog_closes_on_a_press_outside_only_with_closedby_any() {
    let page = |closedby: &str| format!(r#"<link rel="preset" href="html"><div><p>Page</p><dialog id="dlg" open modal {closedby} on-close="closed"><p>Hi</p></dialog></div>"#);
    let (mut ui, _) = load(&page(""));
    let a = click_at(&mut ui, 5.0, 880.0);
    assert!(!a.iter().any(|a| a.event == "close"), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(shown(&ui, "dlg"), "a press outside does not close a modal dialog");
    let (mut ui, _) = load(&page(r#"closedby="any""#));
    let a = click_at(&mut ui, 5.0, 880.0);
    assert!(a.iter().any(|a| &*a.name == "closed" && a.event == "close"), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(!shown(&ui, "dlg"));
    let (mut ui, _) = load(&page(r#"closedby="none""#));
    let a = key(&mut ui, Key::Escape);
    assert!(!a.iter().any(|a| a.event == "close"), "{a:?}");
    ui.update(600.0, 900.0);
    assert!(shown(&ui, "dlg"), "closedby=none: Escape does not close it");
}

#[test]
fn picture_video_and_inline_svg() {
    let (mut ui, _) = load(INTERACTIVE);
    // the first source of a known type
    assert_eq!(ui.get(id(&ui, "pimg"), "src").unwrap(), Value::from("b.webp"));
    // a video is a placeholder with its poster, and a warning says so
    let v = id(&ui, "v");
    assert_eq!(kids(&ui, v), ["img"]);
    assert!(ui.take_warnings().iter().any(|w| w.contains("<video> is a placeholder")));
    // inline svg: the markup is the picture; no children
    let icon = id(&ui, "icon");
    assert!(kids(&ui, icon).is_empty());
    assert!(ui.get(icon, "src").unwrap().as_str().unwrap().starts_with("inline-svg:"));
    assert_eq!(rect(&ui, "icon").width, 24.0);
}

// ---- global attributes -------------------------------------------------------

const ATTRS: &str = r#"<link rel="preset" href="html">
<div id="top" data-page="home">
  <style>
    [data-state="open"] { color: red }
    [aria-expanded="true"] { color: blue }
  </style>
  <p id="p1" data-state="open" title="Tip" aria-label="Para" foo="1">text</p>
  <button id="b" aria-expanded="true" aria-describedby="hint">B</button>
  <p id="hint">Hint</p>
  <div id="hid" hidden>gone</div>
  <div id="ah" aria-hidden="true"><button id="hb">Hidden button</button></div>
  <div id="t0" tabindex="0">focus me</div>
  <button id="tm" tabindex="-1">no tab</button>
  <input id="ro" readonly value="fixed">
  <input id="af" autofocus>
  <div id="r" role="presentation">x</div>
  <div id="live" aria-live="polite">msg</div>
  <button id="dis" aria-disabled="true">D</button>
  <img src="i" loading="lazy" alt="pic">
</div>"#;

#[test]
fn global_attributes() {
    let (mut ui, top) = load(ATTRS);
    ui.update(600.0, 900.0); // (autofocus: after the first update)
    // data-* and aria-* are kept, readable and seen by selectors
    assert_eq!(ui.get(top, "data-page").unwrap(), Value::from("home"));
    let p1 = id(&ui, "p1");
    assert_eq!(ui.layout(p1).unwrap().style.text.color, 0xFFFF_0000);
    assert_eq!(ui.layout(id(&ui, "b")).unwrap().style.text.color, 0xFF00_00FF);
    ui.set(p1, "data-state", "closed").unwrap();
    ui.update(600.0, 900.0);
    assert_ne!(ui.layout(p1).unwrap().style.text.color, 0xFFFF_0000, "a selector sees the change");
    // title, aria-label, aria-describedby, aria-expanded
    assert_eq!(ui.get(p1, "title").unwrap(), Value::from("Tip"));
    assert_eq!(ui.accessible_name(p1), "Para");
    let dump = ui.dump_accessibility();
    assert!(dump.contains("description=\"Hint\"") && dump.contains("expanded"), "{dump}");
    // aria-hidden leaves the subtree out; aria-disabled is a disabled node for screen readers
    assert!(!dump.contains("Hidden button"), "{dump}");
    assert!(dump.contains("button \"D\"") && dump.lines().any(|l| l.contains("\"D\"") && l.contains("disabled")), "{dump}");
    // hidden, tabindex, role, aria-live
    assert!(!shown(&ui, "hid"));
    assert!(ui.can_focus(id(&ui, "t0")) && !ui.can_focus(id(&ui, "tm")));
    let role = |ui: &Ui, n: &str| match ui.get(id(ui, n), "role").unwrap() {
        Value::Atom(a) => ui.context().atom_name(a).unwrap().to_string(),
        v => format!("{v:?}"),
    };
    assert_eq!((role(&ui, "r"), role(&ui, "live")), ("none".to_string(), "status".to_string()));
    // autofocus
    assert_eq!(ui.focused(), Some(id(&ui, "af")));
    // readonly: typing changes nothing
    let ro = id(&ui, "ro");
    ui.focus(Some(ro));
    ui.input(Input::Text("x".into()));
    assert_eq!(ui.get(ro, "text").unwrap(), Value::from("fixed"));
    // an attribute the engine does not know is a warning, not an error
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("'foo'")), "{w:?}");
    assert!(!w.iter().any(|w| w.contains("loading")), "{w:?}");
}

/// The `aria-*` attributes work in plain markup too, not only with the
/// HTML preset: `aria-label` names the node as `label` does.
#[test]
fn aria_attributes_work_without_the_html_preset() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box>
  <box id="save" role="button" aria-label="Save"/>
  <box id="same" role="button" label="Save"/>
  <box id="gone" aria-hidden="true"><text>Hidden words</text></box>
</box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let save = ui.find("save").unwrap();
    assert_eq!(ui.accessible_name(save), "Save");
    assert_eq!(ui.accessible_name(save), ui.accessible_name(ui.find("same").unwrap()));
    // the attribute is kept as written too, for `[aria-label]` rules
    assert_eq!(ui.get(save, "aria-label").unwrap(), Value::from("Save"));
    assert!(!ui.dump_accessibility().contains("Hidden words"));
}

/// `width` and `height` of an svg with `src` and of an `<img>` are hints,
/// as on the web: a rule of the page wins over them (a React port drew
/// 64 x 63.8 where Chromium drew the 40 x 40 of a `:focus-within` rule).
/// With one side only, the picture keeps its aspect.
#[test]
fn size_attributes_of_pictures_are_hints() {
    let mut ui = Ui::with_threads(1);
    ui.add_svg("mood", r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"><rect width="64" height="32"/></svg>"#).unwrap();
    ui.set_image("photo.png", 40, 20, vec![0xFFFF_0000; 800]);
    let src = r#"<link rel="preset" href="html">
<div style="display: flex; align-items: flex-start">
  <style>
    .small .mood { width: 40px; height: 40px; margin-bottom: 4px }
    .small .photo { width: 10px; height: 10px }
  </style>
  <div id="wrap" style="display: flex; align-items: flex-start">
    <svg id="mood" class="mood" src="mood" width="64" height="63.8"/>
    <img id="photo" class="photo" src="photo.png" width="80" height="30"/>
  </div>
  <svg id="one" src="mood" width="32"/>
  <img id="half" src="photo.png" height="10"/>
</div>"#;
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    let size = |ui: &Ui, name: &str| {
        let r = rect(ui, name);
        (r.width, r.height)
    };
    // no rule: the attributes are the size
    assert_eq!(size(&ui, "mood"), (64.0, 63.8));
    assert_eq!(size(&ui, "photo"), (80.0, 30.0));
    // one side: the aspect of the picture
    assert_eq!(size(&ui, "one"), (32.0, 16.0));
    assert_eq!(size(&ui, "half"), (20.0, 10.0));
    // a rule of the page wins, all of it
    ui.set(id(&ui, "wrap"), "class", "small").unwrap();
    ui.update(600.0, 900.0);
    assert_eq!(size(&ui, "mood"), (40.0, 40.0));
    assert_eq!(rect(&ui, "photo").y, 0.0);
    assert_eq!(size(&ui, "photo"), (10.0, 10.0));
    let wrap = rect(&ui, "wrap");
    assert_eq!(wrap.height, 44.0, "the margin of the rule applies too");
}

/// The size hints of an inline svg stay when a rule sets its flex
/// properties: `flex: none` makes the basis `auto`, which is the width
/// (here the hint), as in Chromium (26 x 26, not the default 16 x 16).
#[test]
fn size_hints_stay_under_flex_none() {
    let (ui, _) = load(
        r#"<link rel="preset" href="html">
<div style="display: flex; flex-direction: column; align-items: flex-start">
  <style>.qm-tile svg { flex: none }</style>
  <div class="qm-tile" style="display: flex; flex-direction: column">
    <svg id="icon" width="26" height="26" viewBox="0 -960 960 960" class="icon"><path d="M0 0H960V-960H0Z"/></svg>
  </div>
  <div class="qm-tile" style="display: flex">
    <svg id="row" width="26" height="26" viewBox="0 -960 960 960"><path d="M0 0H960V-960H0Z"/></svg>
  </div>
</div>"#,
    );
    for name in ["icon", "row"] {
        let r = rect(&ui, name);
        assert_eq!((r.width, r.height), (26.0, 26.0), "{name}");
    }
}

/// The text a field shows (dots for a password).
fn shown_text(ui: &Ui, name: &str) -> String {
    ui.frame.laid_text(&ui.ctx, id(ui, name), ui.languages.active_table())
}

fn load_with_signals(src: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("pw", "Secret12");
    ui.set_data("shown", false);
    ui.set_data("kind", "password");
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui
}

/// `type` from a binding (React: `type={shown ? "text" : "password"}`)
/// works like a written type, and follows the value in both directions.
#[test]
fn a_bound_input_type_follows_its_value() {
    let mut ui = load_with_signals(
        r#"<link rel="preset" href="html">
<body>
  <input id="a" type="password" value="Secret12">
  <input id="b" type={shown ? "text" : "password"} text={bind pw}>
  <input id="c" type={kind} text={bind pw}>
  <input id="d" type="text" text={bind pw}>
  <input id="e" password={!shown} text={bind pw}>
</body>"#,
    );
    let dots = "\u{2022}".repeat(8);
    let shown = |ui: &Ui| ["a", "b", "c", "d", "e"].map(|n| shown_text(ui, n) == dots);
    assert_eq!(shown(&ui), [true, true, true, false, true]);
    assert_eq!(shown_text(&ui, "d"), "Secret12");
    // shown: the text in clear; hidden again: dots
    ui.set_data("shown", true);
    ui.update(300.0, 300.0);
    assert_eq!(shown(&ui), [true, false, true, false, false]);
    ui.set_data("shown", false);
    ui.update(300.0, 300.0);
    assert_eq!(shown(&ui), [true, true, true, false, true]);
    // another text type: no dots, and the type's rule (no pattern: an
    // address needs an `@`)
    ui.set_data("kind", "email");
    ui.update(300.0, 300.0);
    assert!(!ui.is_password(id(&ui, "c")));
    assert_eq!(ui.get(id(&ui, "c"), "pattern").unwrap(), Value::from(""));
    assert!(ui.matches(id(&ui, "c"), ":invalid").unwrap());
    ui.set_data("kind", "password");
    ui.update(300.0, 300.0);
    assert!(ui.is_password(id(&ui, "c")));
    assert_eq!(ui.get(id(&ui, "c"), "pattern").unwrap(), Value::from(""));
    assert!(ui.take_warnings().is_empty());
    // a type a text field cannot become: a warning, and the field stays a password field
    ui.set_data("kind", "checkbox");
    ui.update(300.0, 300.0);
    assert!(ui.is_password(id(&ui, "c")));
    assert!(ui.take_warnings().iter().any(|w| w.contains("type=\"checkbox\"") && w.contains("stays a text field")));
    // Ui::set does the same
    let d = id(&ui, "d");
    ui.set(d, "type", "password").unwrap();
    ui.update(300.0, 300.0);
    assert_eq!(shown_text(&ui, "d"), dots);
    ui.set(d, "type", "text").unwrap();
    ui.update(300.0, 300.0);
    assert_eq!(shown_text(&ui, "d"), "Secret12");
}

/// The text of a password field never shows in the tools: the
/// accessibility tree, the tree dump, the signals, the bindings of a
/// node, the change log.
#[test]
fn a_password_shows_in_no_tool() {
    let mut ui = load_with_signals(
        r#"<link rel="preset" href="html">
<body>
  <input id="a" type="password" value="Secret12">
  <input id="b" type={shown ? "text" : "password"} text={bind pw}>
  <input id="c" type={kind} text={bind pw}>
  <input id="e" text={bind pw} password={!shown}>
</body>"#,
    );
    ui.set_signal_log(Some(0));
    ui.set_data("pw", "Hunter22");
    ui.update(300.0, 300.0);
    for name in ["a", "b", "c", "e"] {
        assert!(ui.is_password(id(&ui, name)), "{name}");
        let text = ui.context().get_set(id(&ui, name), atoms::TEXT).unwrap().clone();
        assert!(ui.shown_value(id(&ui, name), atoms::TEXT, &text).as_str().unwrap().chars().all(|c| c == '\u{2022}'));
        for b in ui.node_bindings(id(&ui, name)) {
            assert!(!format!("{:?}", b.value).contains("Hunter"), "{name}: {b:?}");
        }
    }
    let secret = |s: &str| s.contains("Secret12") || s.contains("Hunter22");
    assert!(!secret(&ui.dump_tree()), "{}", ui.dump_tree());
    assert!(!secret(&ui.dump_accessibility()), "{}", ui.dump_accessibility());
    assert!(!secret(&ui.dump_signals()), "{}", ui.dump_signals());
    let log: Vec<String> = ui.signal_log(0).map(|w| format!("{:?} {:?}", w.old, w.new)).collect();
    assert!(!log.is_empty() && !log.iter().any(|l| secret(l)), "{log:?}");
}

/// A boolean on an attribute is what React renders: on `aria-*` and
/// `data-*` the text "true" or "false" (`aria-selected={true}` gives
/// `aria-selected="true"`), so `[aria-selected="true"]` matches; HTML's
/// boolean attributes are there when true and gone when false
/// (`[disabled]` matches only a disabled button). Written and bound values
/// match alike, and a bound value that changes styles the node again.
#[test]
fn a_bound_boolean_matches_attribute_selectors_as_on_the_web() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("on", true);
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<style>
  *, *::before, *::after { box-sizing: border-box }
  .t { display: block; width: 10px; height: 10px }
  .t[aria-selected="true"] { width: 21px }
  .t[aria-selected="false"] { width: 22px }
  .t[data-active="true"] { width: 31px }
  .t[data-active="false"] { width: 32px }
  .t[data-open=""] { width: 41px }
  .t[disabled] { width: 51px }
  .t[open] { width: 71px }
  .t[required] { width: 81px }
  .t[readonly] { width: 91px }
  .t[hidden] { display: block; width: 111px }
</style>
<body>
  <div id="as" class="t" aria-selected="true"></div>
  <div id="asf" class="t" aria-selected="false"></div>
  <div id="ab" class="t" aria-selected={on}></div>
  <div id="ds" class="t" data-active="true"></div>
  <div id="db" class="t" data-active={on}></div>
  <div id="flag" class="t" data-open></div>
  <button id="bs" class="t" disabled>b</button>
  <button id="bb" class="t" disabled={on}>b</button>
  <details id="os" class="t" open><summary>s</summary>x</details>
  <details id="ob" class="t" open={on}><summary>s</summary>x</details>
  <input id="rs" class="t" required>
  <input id="rb" class="t" required={on}>
  <input id="ros" class="t" readonly>
  <input id="rob" class="t" readonly={on}>
  <button id="bn" class="t">b</button>
  <details id="on" class="t"><summary>s</summary>x</details>
  <input id="rn" class="t">
  <div id="hs" class="t" hidden></div>
  <div id="hb" class="t" hidden={on}></div>
</body>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    let w = |ui: &Ui, name: &str| ui.layout(id(ui, name)).unwrap().rect.width;
    let on = [("as", 21.0), ("asf", 22.0), ("ab", 21.0), ("ds", 31.0), ("db", 31.0), ("flag", 41.0), ("bs", 51.0), ("bb", 51.0), ("os", 71.0), ("ob", 71.0), ("rs", 81.0), ("rb", 81.0), ("ros", 91.0), ("rob", 91.0), ("hs", 111.0), ("hb", 111.0)];
    for (name, want) in on {
        assert_eq!(w(&ui, name), want, "#{name} when true");
    }
    assert_eq!(ui.context().get_set(id(&ui, "ab"), ui.context().lookup_atom("aria-selected").unwrap()), Some(&Value::from("true")));
    // false: "false" on aria-* and data-*, gone on the boolean attributes
    ui.set_data("on", false);
    ui.update(600.0, 900.0);
    for (name, want) in [("ab", 22.0), ("db", 32.0)] {
        assert_eq!(w(&ui, name), want, "#{name} when false");
    }
    // (as wide as the element with nothing written: a button and a field
    // have padding and a border on top of the 10 px)
    for (name, like) in [("bb", "bn"), ("ob", "on"), ("rb", "rn"), ("rob", "rn")] {
        assert_eq!(w(&ui, name), w(&ui, like), "#{name} when false");
    }
    assert!(ui.layout(id(&ui, "hb")).is_none_or(|l| l.rect.width != 111.0), "#hb when false");
    assert_eq!(ui.context().get_set(id(&ui, "db"), ui.context().lookup_atom("data-active").unwrap()), Some(&Value::from("false")));
    // and back
    ui.set_data("on", true);
    ui.update(600.0, 900.0);
    for (name, want) in [("ab", 21.0), ("db", 31.0), ("bb", 51.0), ("ob", 71.0), ("rb", 81.0), ("rob", 91.0), ("hb", 111.0)] {
        assert_eq!(w(&ui, name), want, "#{name} when true again");
    }
}

// :focus-visible follows the last input, and a modal scope picks its focus.
const MODAL_PAGE: &str = r#"<link rel="preset" href="html">
<style>
  button, input, .panel { border-width: 0 }
  button:focus-visible, input:focus-visible, .panel:focus-visible { border-width: 3 }
  .closed { display: none }
</style>
<div>
  <button id="open">Open</button>
  <button id="other">Other</button>
  <input id="field">
  <div id="dlg" class="closed" role="dialog" aria-modal="true">
    <div id="panel" class="panel" tabindex="-1" style="padding: 4px">
      <button id="close">Close</button>
      <button id="ok">OK</button>
    </div>
  </div>
</div>"#;

fn ring(ui: &mut Ui, name: &str) -> bool {
    ui.update(600.0, 900.0);
    ui.layout(id(ui, name)).unwrap().style.paint.border_width == 3.0
}

fn open_dialog(ui: &mut Ui) {
    let d = id(ui, "dlg");
    ui.remove_class(d, "closed").unwrap();
    ui.update(600.0, 900.0);
}

fn press(ui: &mut Ui, name: &str) {
    let r = ui.layout(id(ui, name)).unwrap().rect;
    ui.input(Input::PointerDown { x: r.x + 2.0, y: r.y + 2.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerUp { x: r.x + 2.0, y: r.y + 2.0, button: PointerButton::Primary });
}

fn tap_key(ui: &mut Ui, key: Key) {
    ui.input(Input::Key { key, pressed: true, mods: Modifiers::default() });
}

#[test]
fn a_modal_after_a_click_shows_no_ring_and_prefers_the_panel() {
    let (mut ui, _) = load(MODAL_PAGE);
    press(&mut ui, "open");
    open_dialog(&mut ui);
    // the panel (tabindex -1) has the focus, not the first button, and no ring
    assert_eq!(ui.focused(), Some(id(&ui, "panel")));
    assert!(!ring(&mut ui, "panel") && !ring(&mut ui, "close"));
    // Tab goes on to the first button, with a ring
    tap_key(&mut ui, Key::Tab);
    assert_eq!(ui.focused(), Some(id(&ui, "close")));
    assert!(ring(&mut ui, "close"));
}

#[test]
fn a_modal_after_a_key_shows_the_ring() {
    let (mut ui, _) = load(MODAL_PAGE);
    tap_key(&mut ui, Key::Tab);
    open_dialog(&mut ui);
    assert_eq!(ui.focused(), Some(id(&ui, "panel")));
    assert!(ring(&mut ui, "panel"));
}

#[test]
fn a_modal_without_a_panel_focuses_the_first_button_and_autofocus_wins() {
    let plain = MODAL_PAGE.replace(" tabindex=\"-1\"", "");
    let (mut ui, _) = load(&plain);
    press(&mut ui, "open");
    open_dialog(&mut ui);
    assert_eq!(ui.focused(), Some(id(&ui, "close")));
    assert!(!ring(&mut ui, "close"));
    let auto = MODAL_PAGE.replace("<button id=\"ok\">", "<button id=\"ok\" autofocus>");
    let (mut ui, _) = load(&auto);
    press(&mut ui, "open");
    open_dialog(&mut ui);
    assert_eq!(ui.focused(), Some(id(&ui, "ok")));
}

#[test]
fn focus_from_code_follows_the_last_input() {
    let (mut ui, _) = load(MODAL_PAGE);
    // a click on a text field shows the ring
    press(&mut ui, "field");
    assert!(ring(&mut ui, "field"));
    // a click on a button does not; focus from code after it does not either
    press(&mut ui, "other");
    assert!(!ring(&mut ui, "other"));
    let o = id(&ui, "open");
    ui.focus(Some(o));
    assert!(!ring(&mut ui, "open"));
    // after a key it does
    tap_key(&mut ui, Key::Char('x'));
    let o = id(&ui, "other");
    ui.focus(Some(o));
    assert!(ring(&mut ui, "other"));
}

/// `rows` and `cols` of a textarea are its size when CSS gives none, as
/// in Chromium: rows line heights, cols times the width of a character
/// plus the room of a classic scroll bar (15 px; thin 10 px; none without
/// a scroll bar). CSS wins; HTML's default is 2 rows of 20 characters.
#[test]
fn textarea_rows_and_cols_are_its_size() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("n", 3);
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<body style="margin: 0; padding: 10px; font: 16px sans-serif">
  <textarea id="t6" rows="6" style="width: 300px"></textarea>
  <textarea id="t2" style="width: 300px"></textarea>
  <textarea id="plain"></textarea>
  <textarea id="one" rows="1" cols="40"></textarea>
  <textarea id="e" style="font: 20px monospace; line-height: 30px; padding: 0; border: 0" rows="3" cols="10"></textarea>
  <textarea id="hidden" style="font: 20px monospace; line-height: 30px; padding: 0; border: 0; overflow: hidden" rows="3" cols="10"></textarea>
  <textarea id="thin" style="font: 20px monospace; line-height: 30px; padding: 0; border: 0; scrollbar-width: thin" rows="3" cols="10"></textarea>
  <textarea id="css" style="width: 100px; height: 50px" rows="9" cols="50"></textarea>
  <textarea id="bound" style="font: 20px monospace; line-height: 30px; padding: 0; border: 0" rows={n} cols={n * 2}></textarea>
</body>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(800.0, 900.0);
    assert!(ui.take_warnings().is_empty(), "rows and cols are known");
    let r = |n: &str| rect(&ui, n);
    // (Chromium: a content box with 2 px padding and a 1 px border)
    assert_eq!(r("t6").width, 306.0);
    // six lines are four lines taller than two
    let line = (r("t2").height - 6.0) / 2.0;
    assert!(line > 10.0, "a line of 13.33 px text: {line}");
    assert!((r("t6").height - r("t2").height - 4.0 * line).abs() < 0.01, "{:?} {:?}", r("t6"), r("t2"));
    assert!((r("one").height - (line + 6.0)).abs() < 0.01);
    assert_eq!(r("plain").height, r("t2").height);
    // cols: 20 by default, here 40: twice the characters, the same scroll bar
    let ch = (r("one").width - r("plain").width) / 20.0;
    assert!((r("plain").width - (20.0 * ch + 15.0 + 6.0)).abs() < 0.01, "{:?} ch {ch}", r("plain"));
    // a fixed line height: Chromium's numbers (135 x 90 with a 12 px monospace character)
    let ch20 = (r("e").width - 15.0) / 10.0;
    assert_eq!(ch20, ch20.round(), "a whole pixel per character");
    assert_eq!(r("e").height, 90.0);
    assert_eq!(r("hidden").width, r("e").width - 15.0);
    assert_eq!(r("thin").width, r("e").width - 5.0);
    assert_eq!((r("css").width, r("css").height), (106.0, 56.0));
    // bound: rows={n} cols={n * 2}
    assert_eq!((r("bound").width, r("bound").height), (6.0 * ch20 + 15.0, 90.0));
    ui.set_data("n", 5);
    ui.update(800.0, 900.0);
    let r = |n: &str| rect(&ui, n);
    assert_eq!((r("bound").width, r("bound").height), (10.0 * ch20 + 15.0, 150.0));
}

/// A bound `maxlength` is the same limit as a written one, and typing
/// stops at it, as in a browser (text set by code is not cut). The web
/// input attributes for soft keyboards give no warning.
#[test]
fn maxlength_written_or_bound_stops_typing() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("short", true);
    ui.set_data("name", "");
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html">
<body>
  <input id="i" maxlength="4">
  <input id="i2" maxlength={short ? "4" : "12"} minlength={short ? 2 : 3}>
  <input id="v" value={bind name} maxlength="3">
  <textarea id="t" maxlength={short ? "4" : "12"}></textarea>
  <input id="hints" autocapitalize="none" autocorrect="off" autocomplete="one-time-code" inputmode="numeric" enterkeyhint="next" spellcheck="false" writingsuggestions="false" virtualkeyboardpolicy="manual" dirname="dir">
  <input id="bound-hints" autocapitalize={short ? "none" : "words"} autocorrect={short ? "off" : "on"} spellcheck={short}>
</body>"#,
        )
        .unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
    for n in ["i", "i2", "t"] {
        assert_eq!(ui.get(id(&ui, n), "max-length").unwrap(), Value::Int(4), "{n}");
    }
    assert_eq!(ui.get(id(&ui, "i2"), "min-length").unwrap(), Value::Int(2));
    assert_eq!(ui.get(id(&ui, "hints"), "autocapitalize").unwrap(), Value::from("none"));
    let typed = |ui: &mut Ui, n: &str, s: &str| {
        let f = id(ui, n);
        ui.start_edit(f);
        // (the caret at the end)
        let end = ui.get(f, "text").ok().and_then(|t| t.as_str().map(str::len)).unwrap_or(0);
        ui.select_text(f, end, end);
        for c in s.chars() {
            ui.insert_text(&c.to_string());
        }
        ui.update(600.0, 400.0);
        ui.get(f, "text").unwrap()
    };
    assert_eq!(typed(&mut ui, "i", "123456"), Value::from("1234"));
    assert_eq!(typed(&mut ui, "i2", "123456"), Value::from("1234"));
    // a paste is cut at the limit, and a selection makes room
    let f = id(&ui, "t");
    ui.start_edit(f);
    ui.insert_text("ab\ncdef");
    ui.update(600.0, 400.0);
    assert_eq!(ui.get(f, "text").unwrap(), Value::from("ab\nc"));
    ui.select_text(f, 0, 2);
    ui.insert_text("xyz");
    ui.update(600.0, 400.0);
    assert_eq!(ui.get(f, "text").unwrap(), Value::from("xy\nc"));
    // the bound limit follows its signal
    ui.set_data("short", false);
    ui.update(600.0, 400.0);
    assert_eq!(typed(&mut ui, "i2", "56789"), Value::from("123456789"));
    // value={bind name} is the text, both ways; code may set a longer text
    assert_eq!(typed(&mut ui, "v", "abcd"), Value::from("abc"));
    assert_eq!(ui.data("name"), Some(&Value::from("abc")));
    ui.set_data("name", "longer");
    ui.update(600.0, 400.0);
    assert_eq!(ui.get(id(&ui, "v"), "text").unwrap(), Value::from("longer"));
    assert_eq!(typed(&mut ui, "v", "x"), Value::from("longer"));
}
