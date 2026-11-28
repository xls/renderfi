//! The shared layer, without any OS: what a screen reader asks for
//! (`rf_access::apply`) does what a keyboard user would do, and the
//! differences between two snapshots announce live regions. Runs on every
//! OS; no bus, no window.

use renderfi::{Action, Ui};
use rf_access::{AccessId, Change, Live, Request, Snapshot, apply, diff};
use rf_widgets::Widgets;

const W: f32 = 400.0;
const H: f32 = 600.0;

fn widgets_ui(markup: &str) -> (Ui, Widgets) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    let widgets = Widgets::new(&mut ui).unwrap();
    let mut t = (ui, widgets);
    frame(&mut t);
    t
}

fn frame((ui, widgets): &mut (Ui, Widgets)) {
    for _ in 0..4 {
        ui.update(W, H);
        if !widgets.frame(ui) {
            break;
        }
    }
    ui.render(W as u32, H as u32, 1.0);
}

/// Applies a request as the bridge does, gives the actions to the
/// widgets, and draws the next frame.
fn ask(t: &mut (Ui, Widgets), r: Request) -> Vec<Action> {
    let a = apply(&mut t.0, r);
    let out = t.1.handle_all(&mut t.0, a);
    frame(t);
    out
}

fn snap(ui: &Ui) -> Snapshot {
    Snapshot::capture(ui).expect("a tree")
}

fn find<'a>(s: &'a Snapshot, role: &str, name: &str) -> &'a rf_access::Item {
    s.items.iter().find(|i| i.role == role && i.name == name).unwrap_or_else(|| panic!("no {role} {name:?} in {:#?}", s.items.iter().map(|i| (&i.role, &i.name)).collect::<Vec<_>>()))
}

#[test]
fn steps_move_a_slider_like_the_arrow_keys() {
    let mut t = widgets_ui(r#"<box style="flex-direction: column"><slider id="rough" min="0" max="1" step="0.05" value="0.35" label="Roughness" style="width: 100"/></box>"#);
    let id = find(&snap(&t.0), "slider", "Roughness").id;
    ask(&mut t, Request::Step(id, true));
    let v = rf_widgets::slider::value(&t.0, t.0.find("rough").unwrap());
    assert!((v - 0.40).abs() < 1e-9, "one step up: {v}");
    ask(&mut t, Request::Step(id, false));
    ask(&mut t, Request::Step(id, false));
    let v = rf_widgets::slider::value(&t.0, t.0.find("rough").unwrap());
    assert!((v - 0.30).abs() < 1e-9, "two steps down: {v}");
    assert_eq!(snap(&t.0).focus, Some(id), "the slider took the focus");
}

#[test]
fn tree_items_open_and_close() {
    use rf_widgets::tree_view::TreeModel;
    let mut t = widgets_ui(r#"<box style="flex-direction: column"><tree-view id="tree" label="Layers" style="width: 380; height: 300" row-height="24"/></box>"#);
    let tree = t.0.find("tree").unwrap();
    let mut m = TreeModel::new();
    let group = m.add(None, "Group".to_string());
    m.add(Some(group), "Inside".to_string());
    m.add(None, "Alone".to_string());
    t.1.set_tree_model(&mut t.0, tree, m).unwrap();
    frame(&mut t);
    let s = snap(&t.0);
    let item = find(&s, "treeitem", "Group");
    assert_eq!(item.expanded, Some(false));
    let id: AccessId = item.id;
    assert!(!s.items.iter().any(|i| i.name == "Inside"));

    ask(&mut t, Request::Expand(id, true));
    let s = snap(&t.0);
    assert_eq!(find(&s, "treeitem", "Group").expanded, Some(true));
    assert!(s.items.iter().any(|i| i.name == "Inside"), "the child row shows");
    // asking again changes nothing
    ask(&mut t, Request::Expand(id, true));
    assert_eq!(find(&snap(&t.0), "treeitem", "Group").expanded, Some(true));

    ask(&mut t, Request::Expand(id, false));
    let s = snap(&t.0);
    assert_eq!(find(&s, "treeitem", "Group").expanded, Some(false));
    assert!(!s.items.iter().any(|i| i.name == "Inside"));
}

#[test]
fn scroll_into_view_shows_a_node() {
    let mut rows = String::new();
    for i in 0..40 {
        rows.push_str(&format!(r#"<box id="b{i}" on-click="b" style="height: 30"><text>Row {i}</text></box>"#));
    }
    let markup = format!(r#"<box style="flex-direction: column"><box id="list" style="overflow: scroll; height: 200; flex-direction: column">{rows}</box></box>"#);
    let mut t = widgets_ui(&markup);
    let id = find(&snap(&t.0), "button", "Row 30").id;
    assert_eq!(t.0.scroll_offset(t.0.find("list").unwrap()).1, 0.0);
    ask(&mut t, Request::ScrollIntoView(id));
    for _ in 0..60 {
        let now = t.0.now();
        t.0.set_time(now + 1.0 / 60.0);
        frame(&mut t);
    }
    let b = find(&snap(&t.0), "button", "Row 30").bounds;
    assert!(b.y >= 0.0 && b.y + b.height <= 200.0 + 0.5, "row 30 shows in the list: {b:?}");
}

#[test]
fn toasts_are_announced() {
    let mut t = widgets_ui(r#"<box style="flex-direction: column; width: 400; height: 600"><text>Hello</text></box>"#);
    let before = snap(&t.0);
    t.1.toast(&mut t.0, "File saved", rf_widgets::toast::ToastKind::Info, 0.0).unwrap();
    frame(&mut t);
    let after = snap(&t.0);
    let said: Vec<(String, Live)> = diff(&before, &after)
        .into_iter()
        .filter_map(|c| match c {
            Change::Announce { text, live, .. } => Some((text, live)),
            _ => None,
        })
        .collect();
    assert_eq!(said, [("File saved".to_string(), Live::Polite)]);
    // the same text again: nothing new to say
    assert!(!diff(&after, &snap(&t.0)).iter().any(|c| matches!(c, Change::Announce { .. })));

    // an error toast is an alert: it cuts in
    t.1.toast(&mut t.0, "Disk full", rf_widgets::toast::ToastKind::Error, 0.0).unwrap();
    frame(&mut t);
    let last = snap(&t.0);
    let said: Vec<(String, Live)> = diff(&after, &last)
        .into_iter()
        .filter_map(|c| match c {
            Change::Announce { text, live, .. } => Some((text, live)),
            _ => None,
        })
        .collect();
    assert_eq!(said, [("Disk full".to_string(), Live::Assertive)]);
}
