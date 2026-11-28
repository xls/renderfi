//! Widgets inside a document that is not trusted (docs/security.md): the
//! actions the widgets make from the document's attributes (`on-change`
//! of a checkbox) go through the document's action allowlist, like the
//! actions the core makes.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Action, DocumentPolicy, DocumentSource, Input, Modifiers, NodeId, PayloadKind, PointerButton};

const PAGE: &str = r#"
<box id="root" style="width: 800; height: 600">
  <checkbox id="own" on-change="app.own">Own</checkbox>
  <box id="frame" style="position: absolute; left: 100; top: 100; width: 300; height: 200"/>
</box>"#;

const DOC: &str = r#"<box style="flex-direction: column; align-items: flex-start; gap: 10">
  <checkbox id="bad" on-change="account.delete">Bad</checkbox>
  <checkbox id="good" on-change="ok">Good</checkbox>
</box>"#;

fn click(t: &mut Test, node: NodeId) -> Vec<String> {
    let (x, y) = t.center_of(node);
    let mut got: Vec<Action> = t.input(Input::PointerMove { x, y });
    got.extend(t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
    got.extend(t.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    t.update();
    got.extend(t.app.take_actions());
    got.iter().map(|a| a.name.to_string()).collect()
}

#[test]
fn widget_actions_of_a_document_go_through_its_allowlist() {
    let mut t = Test::open(PAGE);
    let frame = t.by_id("frame");
    // the document may use checkboxes; the widgets' own actions and `ok` are let through
    let policy = DocumentPolicy::untrusted().allow_element("checkbox").allow_action("widget:*", PayloadKind::Any).allow_action("ok", PayloadKind::Any);
    t.ui.load_document(frame, DocumentSource::Markup { text: DOC, base: None }, &policy).unwrap();
    t.update();
    t.update();
    let (bad, good, own) = (t.ui.find_in_document(frame, "bad").unwrap(), t.ui.find_in_document(frame, "good").unwrap(), t.by_id("own"));

    // the harness works: the app's own checkbox sends its action, and so
    // does the document's checkbox with a listed action
    assert_eq!(click(&mut t, own), ["app.own"]);
    assert_eq!(click(&mut t, good), ["ok"]);
    assert_eq!(t.ui.get(good, "checked").unwrap(), renderfi::Value::Bool(true), "the checkbox itself works");

    let got = click(&mut t, bad);
    assert!(got.is_empty(), "these actions of the document reached the app: {got:?}");
    let blocked: Vec<String> = t.ui.take_blocked_actions().iter().map(|b| b.name.clone()).collect();
    assert_eq!(blocked, ["account.delete"]);
}
