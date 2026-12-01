//! A composite widget registered from outside the crate has the life of
//! the built-in ones: parts built once, sync on change, actions, keys,
//! popups, focus, the frame hook and destroy.

use renderfi::{Action, Error, Input, Key, Kind, Modifiers, NodeId, Ui, Value};
use rf_widgets::tree::{add, add_type, children, number, part, prop};
use rf_widgets::{Composite, CompositeCx, ListSpec, Widgets};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

mod common;
use common::{H, Test, W, WidgetTest};

/// How often the hooks ran.
#[derive(Default)]
struct Calls {
    build: AtomicUsize,
    sync: AtomicUsize,
    frame: AtomicUsize,
    /// Nodes given to the last frame hook.
    nodes: AtomicUsize,
}

/// `<counter value="3">`: a number and a "+" part. A click on "+" or the
/// Up key adds one. A click on the number opens a popup with a reset part;
/// Down opens a list of the counter's `option` children.
struct Counter {
    calls: Arc<Calls>,
}

fn value(ui: &Ui, node: NodeId) -> f64 {
    number(ui, node, ui.context().intern("value"))
}

impl Counter {
    fn set(&self, cx: &mut CompositeCx, v: f64) -> Result<(), Error> {
        cx.ui.set(cx.node(), "value", v)?;
        self.sync(cx.ui, cx.node())?;
        cx.changed();
        Ok(())
    }
}

impl Composite for Counter {
    fn build(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        self.calls.build.fetch_add(1, Ordering::Relaxed);
        add(ui, node, 0, "counter-text", "")?;
        add(ui, node, 1, "counter-more", "")?;
        Ok(())
    }

    fn sync(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        self.calls.sync.fetch_add(1, Ordering::Relaxed);
        let text = part(ui, node, 0)?;
        ui.set(text, "text", format!("{}", value(ui, node)))
    }

    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        match (&*a.name, a.event) {
            ("widget:counter-more", "click") => self.set(cx, value(cx.ui, cx.node()) + 1.0),
            ("widget:counter-open", "click") => {
                let popup = cx.open_popup("counter-popup", "dialog")?;
                cx.ui.add(Some(popup), "counter-reset", "")?;
                Ok(())
            }
            ("widget:counter-reset", "click") => {
                cx.close_popup();
                self.set(cx, 0.0)
            }
            _ => Ok(()),
        }
    }

    fn key(&mut self, cx: &mut CompositeCx, key: &Key, _mods: Modifiers) -> Result<bool, Error> {
        match key {
            // in the popup: Enter resets
            Key::Enter if cx.popup().is_some() => {
                cx.close_popup();
                self.set(cx, 0.0)?;
            }
            Key::Up => self.set(cx, value(cx.ui, cx.node()) + 1.0)?,
            Key::Down => {
                let sources: Vec<NodeId> = children(cx.ui, cx.node())[2..].to_vec();
                cx.open_list(ListSpec { sources: &sources, class: "counter-list", role: "listbox", item_role: "option", current: None, keep_focus: false })?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn picked(&mut self, cx: &mut CompositeCx, source: NodeId) -> Result<(), Error> {
        let v: f64 = cx.ui.get(source, "text").ok().and_then(|v| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0);
        self.set(cx, v)
    }

    fn wants_key(&self, _ui: &Ui, _node: NodeId, key: &Key, _mods: Modifiers) -> bool {
        *key == Key::Char('r')
    }

    fn frame(&mut self, _ui: &mut Ui, _widgets: &mut Widgets, nodes: &[NodeId]) -> bool {
        self.calls.frame.fetch_add(1, Ordering::Relaxed);
        self.calls.nodes.store(nodes.len(), Ordering::Relaxed);
        false
    }
}

const PAGE: &str = r#"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <counter id="a" value="3" on-change="a.changed" tooltip="Count"><option>10</option><option>20</option></counter>
  <counter id="b" value="7"/>
  <button id="other" on-click="other" style="width: 50; height: 20"/>
</box>"#;

fn setup() -> (Test, Arc<Calls>) {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    let calls = Arc::new(Calls::default());
    let row = [("flex-direction", "row"), ("focusable", "true")];
    w.register_composite(&mut ui, "counter", "box", vec![prop("value", Kind::Float, 0.0, "The count.")], &row, Counter { calls: calls.clone() }).unwrap();
    let ctx = ui.context_mut();
    add_type(ctx, "counter-text", "text", "", &[("on-click", "widget:counter-open"), ("width", "40"), ("height", "20")], vec![]).unwrap();
    add_type(ctx, "counter-more", "box", "", &[("on-click", "widget:counter-more"), ("width", "20"), ("height", "20")], vec![]).unwrap();
    add_type(ctx, "counter-reset", "box", "", &[("on-click", "widget:counter-reset"), ("width", "60"), ("height", "20")], vec![]).unwrap();
    let root = ui.load_markup(PAGE).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    let mut t = rf_testkit::TestApp::new(ui, w, (W, H));
    let warnings = t.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    (t, calls)
}

fn region_at(t: &Test, id: &str, i: usize) -> (f32, f32) {
    t.center_of(part(&t.ui, t.by_id(id), i).unwrap())
}

fn text(t: &Test, id: &str) -> String {
    let n = part(&t.ui, t.by_id(id), 0).unwrap();
    t.ui.get(n, "text").unwrap().as_str().unwrap().to_string()
}

#[test]
fn parts_are_built_once_and_follow_the_properties() {
    let (mut t, calls) = setup();
    assert_eq!(calls.build.load(Ordering::Relaxed), 2);
    assert_eq!((text(&t, "a").as_str(), text(&t, "b").as_str()), ("3", "7"));
    // the parts come before the children from markup
    assert_eq!(children(&t.ui, t.by_id("a")).len(), 4);
    // a property set from code (or a binding) shows at the next frame
    let b = t.by_id("b");
    t.ui.set(b, "value", 9.0).unwrap();
    t.update();
    assert_eq!(text(&t, "b"), "9");
    // or at once with Widgets::sync
    t.ui.set(b, "value", 11.0).unwrap();
    t.app.sync(&mut t.ui, b).unwrap();
    assert_eq!(text(&t, "b"), "11");
    // nothing was built again, also not by a second Widgets on the same UI
    let mut w2 = Widgets::new(&mut t.ui).unwrap();
    w2.register_composite(&mut t.ui, "counter", "box", vec![prop("value", Kind::Float, 0.0, "")], &[("flex-direction", "row")], Counter { calls: calls.clone() }).unwrap();
    w2.frame(&mut t.ui);
    assert_eq!(calls.build.load(Ordering::Relaxed), 2);
    assert_eq!(children(&t.ui, b).len(), 2);
}

#[test]
fn idle_frames_do_no_sync() {
    let (mut t, calls) = setup();
    let (syncs, frames) = (calls.sync.load(Ordering::Relaxed), calls.frame.load(Ordering::Relaxed));
    for _ in 0..5 {
        t.ui.update(W, H);
        assert!(!t.app.frame(&mut t.ui));
    }
    assert_eq!(calls.sync.load(Ordering::Relaxed), syncs, "nothing changed: no sync");
    // the frame hook runs once per frame per type, with all nodes
    assert_eq!(calls.frame.load(Ordering::Relaxed), frames + 5);
    assert_eq!(calls.nodes.load(Ordering::Relaxed), 2);
}

#[test]
fn actions_of_parts_reach_the_widget_and_changes_reach_the_app() {
    let (mut t, _) = setup();
    let at = region_at(&t, "a", 1);
    let actions = t.click(at);
    assert_eq!(Test::names(&actions), ["a.changed/change"], "only the app's action comes out");
    assert_eq!(actions[0].node, t.by_id("a"));
    assert_eq!(value(&t.ui, t.by_id("a")), 4.0);
    assert_eq!(text(&t, "a"), "4");
    // b has no on-change: it changes, the app hears nothing
    let at = region_at(&t, "b", 1);
    assert!(t.click(at).is_empty());
    assert_eq!(value(&t.ui, t.by_id("b")), 8.0);
    // other nodes work as before
    let at = t.at("other");
    assert_eq!(Test::names(&t.click(at)), ["other/click"]);
}

#[test]
fn keys_go_to_the_focused_widget() {
    let (mut t, _) = setup();
    let a = t.by_id("a");
    t.ui.focus(Some(a));
    assert_eq!(Test::names(&t.key(Key::Up)), ["a.changed/change"]);
    assert_eq!(value(&t.ui, a), 4.0);
    // a key the widget does not use goes on
    assert!(t.key(Key::Left).is_empty());
    assert_eq!(value(&t.ui, a), 4.0);
    // the app asks before it uses a key as a shortcut
    assert!(t.app.wants_key(&t.ui, &Key::Char('r'), Modifiers::default()));
    assert!(!t.app.wants_key(&t.ui, &Key::Char('x'), Modifiers::default()));
    t.ui.focus(Some(t.by_id("other")));
    assert!(!t.app.wants_key(&t.ui, &Key::Char('r'), Modifiers::default()));
}

#[test]
fn a_popup_of_its_own_takes_the_focus_and_gives_it_back() {
    let (mut t, _) = setup();
    let a = t.by_id("a");
    let open = region_at(&t, "a", 0);
    t.click(open);
    let popup = t.popup().expect("the popup is open");
    assert_eq!(t.app.popup_of(a), Some(popup));
    assert!(t.ui.has_class(a, "open"));
    assert_eq!(t.ui.focused(), Some(popup));
    // placed under the widget
    assert!(t.rect_of(popup).y >= t.rect_of(a).y + t.rect_of(a).height - 0.5);
    // an action of a node in the popup goes to the owner
    let reset = children(&t.ui, popup)[0];
    let at = t.center_of(reset);
    assert_eq!(Test::names(&t.click(at)), ["a.changed/change"]);
    assert_eq!(value(&t.ui, a), 0.0);
    assert_eq!(t.popup(), None);
    assert_eq!(t.ui.focused(), Some(a), "the focus is back on the owner");
    assert!(!t.ui.has_class(a, "open"));

    // keys in the popup go to the owner too
    t.ui.set(a, "value", 5.0).unwrap();
    t.click(open);
    assert!(t.popup().is_some());
    t.key(Key::Enter);
    assert_eq!((value(&t.ui, a), t.popup()), (0.0, None));

    // Escape and a press outside close it; a press on the owner does not open it again
    t.click(open);
    t.key(Key::Escape);
    assert_eq!(t.popup(), None);
    t.click(open);
    assert!(t.popup().is_some());
    t.click(open);
    assert_eq!(t.popup(), None, "the click that closed it does not open it again");
    t.click(open);
    assert!(t.popup().is_some());
    let out = t.outside();
    t.click(out);
    assert_eq!(t.popup(), None);
}

#[test]
fn a_popup_list_reports_the_chosen_row() {
    let (mut t, _) = setup();
    let a = t.by_id("a");
    t.ui.focus(Some(a));
    t.key(Key::Down);
    assert_eq!(t.row_texts(), ["10", "20"]);
    // the list's own keys work: Down, Down, Enter chooses the second row
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["a.changed/change"]);
    assert_eq!(value(&t.ui, a), 20.0);
    assert_eq!((t.popup(), t.ui.focused()), (None, Some(a)));
    // and a click on a row
    t.key(Key::Down);
    let row = t.rows()[0];
    let at = t.center_of(row);
    t.click(at);
    assert_eq!(value(&t.ui, a), 10.0);
}

#[test]
fn tooltips_work_like_on_built_in_widgets() {
    let (mut t, _) = setup();
    let at = region_at(&t, "a", 1);
    t.input(Input::PointerMove { x: at.0, y: at.1 });
    assert!(t.app.wake_at().is_some());
    t.ui.set_time(rf_widgets::TOOLTIP_DELAY + 0.1);
    t.update();
    let tip = t.app.tooltip_node().expect("the tooltip shows");
    let label = children(&t.ui, tip)[0];
    assert_eq!(t.ui.get(label, "text"), Ok(Value::from("Count")));
}

#[test]
fn destroyed_widgets_are_forgotten() {
    let (mut t, calls) = setup();
    let a = t.by_id("a");
    let open = region_at(&t, "a", 0);
    t.click(open);
    assert!(t.popup().is_some());
    t.ui.destroy(a).unwrap();
    t.update();
    assert_eq!(t.popup(), None, "the popup of a destroyed widget closes");
    assert_eq!(calls.nodes.load(Ordering::Relaxed), 1);
    // a new widget made later is built at the next frame
    let root = t.by_id("root");
    let c = t.ui.add(Some(root), "counter", "").unwrap();
    t.ui.set(c, "value", 2.0).unwrap();
    t.update();
    assert_eq!(calls.build.load(Ordering::Relaxed), 3);
    assert_eq!(t.ui.get(part(&t.ui, c, 0).unwrap(), "text"), Ok(Value::from("2")));
    assert_eq!(calls.nodes.load(Ordering::Relaxed), 2);
}

// ---- a markup component with composite behavior ------------------------------------

/// The code of `<stepper>`: its look is a markup component, `+` adds one.
struct Stepper;

impl Composite for Stepper {
    fn build(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        unreachable!("the template makes the parts")
    }
    fn sync(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        Ok(()) // the template's bindings show the props
    }
    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        if &*a.name == "widget:stepper-plus" && a.event == "click" {
            let v = value(cx.ui, cx.node());
            cx.ui.set(cx.node(), "value", v + 1.0)?;
            cx.changed();
        }
        Ok(())
    }
}

#[test]
fn a_markup_component_gets_composite_behavior() {
    let mut ui = Ui::with_threads(1);
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    let types = ui
        .load_components(
            r#"<component name="stepper" scoped props="value:float=0 label" actions="change" role="spinbutton" style="flex-direction: row">
                 <text class="label">{label}</text>
                 <text class="value" part="value" style="width: 40">{value}</text>
                 <box class="plus" on-click="widget:stepper-plus" style="width: 20; height: 20"/>
               </component>"#,
        )
        .unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    w.attach_composite(&mut ui, types[0], Stepper).unwrap();
    let root = ui.load_markup(r#"<box><stepper id="s" label="Copies" value="2" on-change="copies.changed"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut t = rf_testkit::TestApp::new(ui, w, (W, H));
    t.expect_no_problems();
    // rf-testkit finds the component by type, role and the parts inside it
    assert_eq!(t.text(&rf_testkit::css("stepper .value")), "2");
    assert_eq!(t.count(&rf_testkit::role("spinbutton")), 1);
    let plus = t.node(&rf_testkit::css("stepper .plus"));
    let actions = t.click(t.center_of(plus));
    assert_eq!(Test::names(&actions), ["copies.changed/change"]);
    assert_eq!(actions[0].node, t.by_id("s"));
    assert_eq!(t.text(&rf_testkit::css("stepper .value")), "3");
}
