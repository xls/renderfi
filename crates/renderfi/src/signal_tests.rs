//! Tests of signals: what a write costs (exact counters), computed
//! signals, bindings in markup, two-way bindings, `<show>`, lists, state
//! of components, handlers, watches, and a random test that compares the
//! flush with a UI built from nothing.

use crate::{Input, Modifiers, NodeId, PointerButton, Row, SignalStats, Ui, Value, Watch, atoms};
use std::sync::{Arc, Mutex};

fn load(ui: &mut Ui, markup: &str) -> NodeId {
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{}", e.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")));
    ui.set_root(root).unwrap();
    root
}

fn text(ui: &Ui, id: &str) -> String {
    let n = ui.find(id).unwrap_or_else(|| panic!("no node #{id}"));
    ui.get(n, "text").unwrap().as_str().unwrap_or("").to_string()
}

fn class(ui: &Ui, id: &str) -> String {
    ui.get(ui.find(id).unwrap(), "class").unwrap().as_str().unwrap_or("").to_string()
}

fn click(ui: &mut Ui, id: &str) -> Vec<crate::Action> {
    ui.update(400.0, 300.0);
    let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

/// The counters since `before`.
fn since(ui: &Ui, before: SignalStats) -> (u64, u64, u64, u64) {
    let s = ui.signal_stats();
    (s.flushes - before.flushes, s.evaluations - before.evaluations, s.property_sets - before.property_sets, s.watch_calls - before.watch_calls)
}

// ---- what a write costs ----------------------------------------------------------

#[test]
fn an_idle_update_does_nothing() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{count * 2}</text><text id="b" text={name}/></box>"#);
    ui.set_data("count", 2);
    ui.set_data("name", "Ada");
    ui.update(400.0, 300.0);
    let before = ui.signal_stats();
    for _ in 0..5 {
        ui.update(400.0, 300.0);
    }
    assert_eq!(since(&ui, before), (0, 0, 0, 0), "an idle frame runs no flush, no expression, no property set");
}

#[test]
fn a_ui_with_no_signals_has_an_empty_table() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, "<box><text>Hello</text></box>");
    ui.update(400.0, 300.0);
    assert_eq!(ui.signal_stats(), SignalStats::default());
}

#[test]
fn a_write_costs_its_readers() {
    let mut ui = Ui::with_threads(1);
    // 3 readers of `a`, 50 readers of `b`
    let mut m = String::from("<box>");
    for _ in 0..3 {
        m.push_str("<text text={a}/>");
    }
    for _ in 0..50 {
        m.push_str("<text>{b + 1}</text>");
    }
    m.push_str("</box>");
    load(&mut ui, &m);
    ui.set_data("a", "x");
    ui.set_data("b", 1);
    ui.flush_signals();
    let before = ui.signal_stats();
    ui.set_data("a", "y");
    ui.flush_signals();
    assert_eq!(since(&ui, before), (1, 0, 3, 0), "3 plain readers: 3 property sets, no expression");
    let before = ui.signal_stats();
    ui.set_data("b", 2);
    ui.flush_signals();
    assert_eq!(since(&ui, before), (1, 50, 50, 0), "50 expressions: each runs once");
}

#[test]
fn an_equal_write_does_nothing() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{count}</text></box>"#);
    ui.set_data("count", 2);
    ui.flush_signals();
    let before = ui.signal_stats();
    ui.set_data("count", 2);
    assert!(!ui.flush_signals());
    assert_eq!(since(&ui, before), (0, 0, 0, 0));
}

#[test]
fn many_writes_in_a_frame_set_the_property_once() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{count}</text></box>"#);
    ui.flush_signals();
    let before = ui.signal_stats();
    for i in 0..100 {
        ui.set_data("count", i);
    }
    ui.flush_signals();
    assert_eq!(since(&ui, before), (1, 1, 1, 0));
    assert_eq!(text(&ui, "a"), "99");
}

#[test]
fn a_diamond_of_computed_signals_runs_each_once() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("a", 1);
    ui.set_computed("left", "a + 1").unwrap();
    ui.set_computed("right", "a * 10").unwrap();
    ui.set_computed("both", "left + right").unwrap();
    load(&mut ui, r#"<box><text id="t">{both}</text></box>"#);
    ui.flush_signals();
    assert_eq!(text(&ui, "t"), "12");
    let before = ui.signal_stats();
    ui.set_data("a", 2);
    ui.flush_signals();
    // left, right, both and the text: 4 expressions, each once, with inputs that agree
    assert_eq!(since(&ui, before), (1, 4, 1, 0));
    assert_eq!(text(&ui, "t"), "23");
}

#[test]
fn a_computed_signal_runs_only_when_it_is_read_and_stale() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("price", 5);
    ui.set_data("qty", 2);
    ui.set_computed("total", "price * qty").unwrap();
    let before = ui.signal_stats();
    // nobody reads it: writes do not run it
    ui.set_data("qty", 3);
    ui.flush_signals();
    ui.set_data("qty", 4);
    ui.flush_signals();
    assert_eq!(ui.signal_stats().evaluations - before.evaluations, 0);
    // a read computes it, once
    assert_eq!(ui.data("total"), Some(&Value::Int(20)));
    assert_eq!(ui.data("total"), Some(&Value::Int(20)));
    assert_eq!(ui.signal_stats().evaluations - before.evaluations, 1);
    // a read between a write and the flush is true
    ui.set_data("price", 10);
    assert_eq!(ui.data("total"), Some(&Value::Int(40)), "no flush is needed for a true read");
    // also through a second computed signal, and through the rows of a list
    ui.set_computed("double", "total * 2").unwrap();
    ui.set_computed("open", "len(todos) - count(todos, \"done\")").unwrap();
    ui.set_list("todos", vec![Row::new("a").with("done", false), Row::new("b").with("done", false)]);
    assert_eq!((ui.data("double"), ui.data("open")), (Some(&Value::Int(80)), Some(&Value::Int(2))));
    ui.set_data("qty", 1);
    ui.set_data("todos.a.done", true);
    assert_eq!((ui.data("double"), ui.data("open")), (Some(&Value::Int(20)), Some(&Value::Int(1))));
}

#[test]
fn a_computed_signal_that_reads_itself_is_a_warning() {
    let mut ui = Ui::with_threads(1);
    ui.set_computed("a", "b + 1").unwrap();
    ui.set_computed("b", "a + 1").unwrap();
    load(&mut ui, r#"<box><text id="t">{a}</text></box>"#);
    ui.flush_signals();
    assert!(ui.take_warnings().iter().any(|w| w.contains("reads itself")), "a loop of computed signals is reported");
    assert!(ui.set_computed("c", "1 +").unwrap_err().contains("ends too early"));
    // a computed signal cannot be written
    ui.set_data("a", 5);
    assert!(ui.take_warnings().iter().any(|w| w.contains("is computed from")));
}

// ---- bindings in markup -------------------------------------------------------------

#[test]
fn expressions_in_attributes_and_text() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box width="400">
          <text id="a">Hello {user.name}, you have {inbox.count} new mails.</text>
          <text id="b" class={done ? "task done" : "task"}>x</text>
          <text id="c" class={["row", done && "done", inbox.count > 5 && "many"]}>x</text>
          <box id="d" style="flex-shrink: 0" width={clamp(pct, 0, 100) + "px"}/>
          <text id="e">a &#123;literal&#125; brace</text>
          <text id="f">{inbox.count > 0 ? inbox.count + " open" : "All done"}</text>
        </box>"#,
    );
    ui.set_data("user.name", "Ada");
    ui.set_data("inbox.count", 7);
    ui.set_data("done", true);
    ui.set_data("pct", 150);
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "Hello Ada, you have 7 new mails.");
    assert_eq!(class(&ui, "b"), "task done");
    assert_eq!(class(&ui, "c"), "row done many");
    assert_eq!(text(&ui, "e"), "a {literal} brace");
    assert_eq!(text(&ui, "f"), "7 open");
    assert_eq!(ui.layout(ui.find("d").unwrap()).unwrap().rect.width, 100.0);
    ui.set_data("done", false);
    ui.set_data("inbox.count", 0);
    ui.update(400.0, 300.0);
    assert_eq!(class(&ui, "b"), "task");
    assert_eq!(class(&ui, "c"), "row");
    assert_eq!(text(&ui, "f"), "All done");
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
}

#[test]
fn custom_properties_on_a_node_and_bound_to_signals() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(r#"<component name="meter-bar" scoped props="level:int=0"><style scoped>.fill { height: 4; width: var(--w); flex-shrink: 0 }</style><box class="fill" --w="{level}px"/></component>"#).unwrap();
    load(
        &mut ui,
        r#"<box width="400" style="flex-direction: column">
          <style>
            .bar { height: 8; width: calc(var(--level) * 1px); flex-shrink: 0 }
            .fill { height: 4; width: var(--w); flex-shrink: 0 }
            .inner { height: 4; width: var(--gap, 5px); flex-shrink: 0 }
          </style>
          <box id="a" class="bar" --level={clamp(upload.pct, 0, 100)}/>
          <box id="b" class="bar" style={"--level: " + upload.pct / 2 + "; height: 6"}/>
          <box id="c" style="--gap: 30px; flex-direction: column"><box><box id="inner" class="inner"/></box></box>
          <box id="d" --gap="12px" style="flex-direction: column"><box id="inner2" class="inner"/></box>
          <meter-bar id="m" level="70"/>
        </box>"#,
    );
    let width = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect.width;
    ui.set_data("upload.pct", 40);
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, "a"), 40.0);
    assert_eq!(width(&ui, "b"), 20.0);
    assert_eq!(ui.layout(ui.find("b").unwrap()).unwrap().rect.height, 6.0);
    // the subtree inherits a custom property of a node's own style
    assert_eq!(width(&ui, "inner"), 30.0);
    assert_eq!(width(&ui, "inner2"), 12.0);
    assert_eq!(ui.css_var(ui.find("inner").unwrap(), "--gap"), Some("30px"));
    // in a component template, from a prop
    let fill = find_class(&ui, ui.find("m").unwrap(), "fill");
    assert_eq!(ui.layout(fill).unwrap().rect.width, 70.0);
    ui.set(ui.find("m").unwrap(), "level", 90).unwrap();
    // a write restyles the node and what is below it, and nothing else
    ui.set_data("upload.pct", 250);
    let c = ui.find("c").unwrap();
    ui.set_css_var(c, "--gap", Some("44px")).unwrap();
    let stats = ui.update(400.0, 300.0);
    assert_eq!(width(&ui, "a"), 100.0);
    assert_eq!(width(&ui, "b"), 125.0);
    assert_eq!(width(&ui, "inner"), 44.0);
    assert_eq!(ui.layout(fill).unwrap().rect.width, 90.0);
    assert!(stats.styled <= 8, "only the nodes with a new value and their subtrees are styled again: {}", stats.styled);
    // taken away: the fallback of var() shows
    ui.set_css_var(c, "--gap", None).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, "inner"), 5.0);
    assert!(ui.set_css_var(c, "gap", Some("1px")).is_err());
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    // no node has a custom property of its own: nothing is kept
    let mut plain = Ui::with_threads(1);
    load(&mut plain, "<box><text>Hello</text></box>");
    plain.update(400.0, 300.0);
    assert!(plain.frame.own_vars(plain.ctx.root().unwrap()).is_empty());
}

#[test]
fn markup_errors_name_the_place_and_the_fix() {
    let mut ui = Ui::with_threads(1);
    let err = |ui: &mut Ui, m: &str| ui.load_markup(m).unwrap_err().iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n");
    assert!(err(&mut ui, "<box><text>a { b</text></box>").contains("write &#123; for a brace as text"));
    assert!(err(&mut ui, "<box><text text={a +}/></box>").contains("text={a +}: the expression ends too early"));
    assert!(err(&mut ui, "<box><text text={lenn(a)}/></box>").contains("did you mean 'len'"));
    assert!(err(&mut ui, "<box><text text={item.x}/></box>").contains("item.* only works inside <repeat"));
    assert!(err(&mut ui, "<box><text>{a = 1}</text></box>").contains("only allowed in a handler"));
    assert!(err(&mut ui, "<box on-click={env.dark = true}/>").contains("read-only"));
    assert!(err(&mut ui, "<box><input text={bind a + 1}/></box>").contains("a two-way binding takes the path"));
}

#[test]
fn a_mistyped_path_gets_a_suggestion() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("user.name", "Ada");
    load(&mut ui, r#"<box><text id="a">{user.nmae}</text></box>"#);
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert_eq!(w, ["a binding reads the signal 'user.nmae', which has no value; did you mean 'user.name'?"]);
    // a value a property cannot take names the signal and the node
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><box id="b" opacity={alpha}/></box>"#);
    ui.set_data("alpha", "much");
    ui.update(400.0, 300.0);
    let w = ui.take_warnings().join("\n");
    assert!(w.contains("the signal 'alpha' could not set 'opacity' of <box>"), "{w}");
}

#[test]
fn env_signals_follow_the_ui() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{env.width > 500 ? "wide" : "narrow"} {env.dark ? "dark" : "light"}</text></box>"#);
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "narrow light");
    ui.update(800.0, 300.0);
    assert_eq!(text(&ui, "a"), "wide light");
    ui.set_system_color_scheme(crate::ColorScheme::Dark);
    ui.update(800.0, 300.0);
    assert_eq!(text(&ui, "a"), "wide dark");
    // they are read-only
    ui.set_data("env.width", 1);
    assert!(ui.take_warnings().iter().any(|w| w.contains("read-only")));
    // a name that is not there
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{env.widht}</text></box>"#);
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().iter().any(|w| w.contains("there is no signal 'env.widht'; did you mean 'env.width'?")));
}

#[test]
fn two_way_binding_of_an_input() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><input id="name" text={bind form.name} width="200" height="30"/><text id="echo">Hello {form.name}</text></box>"#);
    ui.set_data("form.name", "Ada");
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "name"), "Ada");
    // the user types: the signal follows before the actions come back
    click(&mut ui, "name");
    ui.input(Input::Text("!".into()));
    assert!(ui.data("form.name").and_then(|v| v.as_str()).is_some_and(|s| s.contains('!')), "{:?}", ui.data("form.name"));
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "echo"), format!("Hello {}", text(&ui, "name")));
    // code writes: the field follows
    ui.set_data("form.name", "Grace");
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "name"), "Grace");
    assert_eq!(text(&ui, "echo"), "Hello Grace");
}

#[test]
fn show_builds_and_removes_its_children() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box>
          <show when={user.loggedIn}><text id="in">Welcome back, {user.name}.</text></show>
          <show when={!user.loggedIn}><text id="out">Log in</text></show>
        </box>"#,
    );
    ui.update(400.0, 300.0);
    assert!(ui.find("in").is_none() && ui.find("out").is_some());
    let readers = ui.signal_stats().bindings;
    ui.set_data("user.name", "Ada");
    ui.set_data("user.loggedIn", true);
    ui.update(400.0, 300.0);
    assert!(ui.find("out").is_none());
    assert_eq!(text(&ui, "in"), "Welcome back, Ada.");
    assert_eq!(ui.signal_stats().bindings, readers + 1, "what is not built reads nothing");
    ui.set_data("user.loggedIn", false);
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    assert!(ui.find("in").is_none() && ui.find("out").is_some());
    assert_eq!(ui.signal_stats().bindings, readers);
    // a mistake inside a show that is not shown is found at load time
    assert!(ui.load_markup("<box><show when={x}><text text={a +}/></show></box>").is_err());
}

#[test]
fn lists_rows_and_list_functions() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box>
          <text id="sum">{count(todos, "done")} of {len(todos)} done, {sum(todos, "minutes")} min</text>
          <text id="none">{todos.length == 0 ? "Nothing to do" : ""}</text>
          <repeat id="list" each={todos}>
            <text class={item.done ? "task done" : "task"}>{item.title}</text>
          </repeat>
        </box>"#,
    );
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "none"), "Nothing to do");
    let row = |k: &str, title: &str, done: bool, min: i64| Row::new(k).with("title", title).with("done", done).with("minutes", min);
    ui.set_list("todos", vec![row("a", "Write", true, 10), row("b", "Test", false, 25)]);
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "sum"), "1 of 2 done, 35 min");
    assert_eq!(text(&ui, "none"), "");
    let list = ui.find("list").unwrap();
    let rows = ui.ctx.node(list).unwrap().children.clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(ui.get(rows[0], "text").unwrap().as_str(), Some("Write"));
    assert_eq!(ui.get(rows[1], "class").unwrap().as_str(), Some("task"));
    // one field of one row: the row and the sums follow, no row is built again
    let before = ui.signal_stats();
    ui.patch_row("todos", "b", vec![("done".into(), true.into())]);
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "sum"), "2 of 2 done, 35 min");
    assert_eq!(ui.get(rows[1], "class").unwrap().as_str(), Some("task done"));
    assert_eq!(ui.ctx.node(list).unwrap().children, rows);
    // the class of the row, the sum text, and the "none" text (it reads the rows too)
    assert_eq!(since(&ui, before), (1, 3, 3, 0));
    // a splice and a move
    ui.splice_list("todos", 0, 1, vec![row("c", "Ship", false, 5)]);
    ui.move_list_row("todos", 0, 1);
    ui.update(400.0, 300.0);
    assert_eq!(ui.list_keys("todos"), ["b", "c"]);
    let now = ui.ctx.node(list).unwrap().children.clone();
    assert_eq!(now[0], rows[1], "a kept row keeps its node");
    assert_eq!(text(&ui, "sum"), "1 of 2 done, 30 min");
    assert_eq!(ui.data("todos.a.title"), None, "the signals of a removed row are gone");
    ui.update(400.0, 300.0);
    assert!(!ui.data_paths().iter().any(|p| p.starts_with("todos.a.")), "{:?}", ui.data_paths());
}

// ---- components: props in expressions, state, bind props, handlers ----------------

const DISCLOSURE: &str = r#"
<component name="disclosure" scoped props="title" state="open:bool=false">
  <box id="head" class="head" width="100" height="20" on-click={open = !open}>
    <text class="mark">{open ? "v" : ">"}</text>
    <text class="title">{title}</text>
  </box>
  <show when={open}><slot/></show>
</component>
<component name="stepper" scoped props="value:bind step:int=1">
  <box class="minus" width="20" height="20" on-click={value = value - step}/>
  <text class="value">{value} (step {step})</text>
  <box class="plus" width="20" height="20" on-click={value = value + step}/>
</component>
"#;

fn find_class(ui: &Ui, root: NodeId, class: &str) -> NodeId {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if ui.get(n, "class").ok().and_then(|v| v.as_str().map(|c| c.split(' ').any(|x| x == class))).unwrap_or(false) {
            return n;
        }
        stack.extend(ui.ctx.node(n).unwrap().children.iter().rev());
    }
    panic!("no node with class {class}");
}

fn click_node(ui: &mut Ui, n: NodeId) -> Vec<crate::Action> {
    ui.update(400.0, 300.0);
    let r = ui.layout(n).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

#[test]
fn component_state_and_handlers() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(DISCLOSURE).unwrap();
    let root = load(&mut ui, r#"<box><disclosure id="d1" title="Advanced"><text id="body">Inside</text></disclosure><disclosure id="d2" title="More"/></box>"#);
    ui.update(400.0, 300.0);
    let (d1, d2) = (ui.find("d1").unwrap(), ui.find("d2").unwrap());
    let mark = |ui: &Ui, d: NodeId| ui.get(find_class(ui, d, "mark"), "text").unwrap().as_str().unwrap().to_string();
    assert_eq!(mark(&ui, d1), ">");
    assert_eq!(ui.state(d1, "open"), Some(&Value::Bool(false)));
    let body = ui.find("body").unwrap();
    assert!(ui.layout(body).is_none_or(|l| l.rect.height == 0.0), "the slot content is hidden while closed");
    // a click runs the handler: the state changes, and no action goes to the app
    let head = find_class(&ui, d1, "head");
    let actions = click_node(&mut ui, head);
    assert!(actions.iter().all(|a| a.event != "click"), "{actions:?}");
    ui.update(400.0, 300.0);
    assert_eq!(mark(&ui, d1), "v");
    assert_eq!(mark(&ui, d2), ">", "the state belongs to one instance");
    assert_eq!(ui.state(d1, "open"), Some(&Value::Bool(true)));
    assert!(ui.layout(body).unwrap().rect.height > 0.0);
    // code can set the state
    assert!(ui.set_state(d2, "open", true));
    ui.update(400.0, 300.0);
    assert_eq!(mark(&ui, d2), "v");
    // a destroyed instance takes its signals with it
    ui.destroy(d1).unwrap();
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    assert!(!ui.data_paths().iter().any(|p| p.starts_with(&format!("#{:x}.", d1.0))), "{:?}", ui.data_paths());
    let _ = root;
}

#[test]
fn bind_props_write_the_signal_of_the_outside() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(DISCLOSURE).unwrap();
    load(&mut ui, r#"<box><stepper id="s" value={bind settings.retries} step="5"/><text id="out">{settings.retries}</text></box>"#);
    ui.set_data("settings.retries", 10);
    ui.update(400.0, 300.0);
    let s = ui.find("s").unwrap();
    let value = |ui: &Ui| ui.get(find_class(ui, s, "value"), "text").unwrap().as_str().unwrap().to_string();
    assert_eq!(value(&ui), "10 (step 5)");
    let plus = find_class(&ui, s, "plus");
    click_node(&mut ui, plus);
    ui.update(400.0, 300.0);
    assert_eq!(ui.data("settings.retries"), Some(&Value::Int(15)));
    assert_eq!(value(&ui), "15 (step 5)");
    assert_eq!(text(&ui, "out"), "15");
    // a prop that an expression reads follows the prop
    ui.set(s, "step", 2).unwrap();
    let minus = find_class(&ui, s, "minus");
    click_node(&mut ui, minus);
    ui.update(400.0, 300.0);
    assert_eq!(value(&ui), "13 (step 2)");
    // a prop cannot be written by a handler
    let e = ui.load_components(r#"<component name="bad" scoped props="n:int=0"><box on-click={n = n + 1}/></component>"#).unwrap_err();
    assert!(e[0].message.contains("'n' is a prop"), "{}", e[0].message);
}

#[test]
fn a_handler_in_a_row_writes_the_row() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box>
          <repeat id="list" each={todos}>
            <box width="100" height="20" class={item.done ? "done" : "open"} on-click={item.done = !item.done}/>
          </repeat>
          <box id="add" width="100" height="20" on-click={clicks = clicks + 1}/>
          <text id="n">{clicks} clicks, {count(todos, "done")} done</text>
        </box>"#,
    );
    ui.set_list("todos", vec![Row::new("a").with("done", false), Row::new("b").with("done", false)]);
    ui.update(400.0, 300.0);
    let rows = ui.ctx.node(ui.find("list").unwrap()).unwrap().children.clone();
    click_node(&mut ui, rows[1]);
    click(&mut ui, "add");
    click(&mut ui, "add");
    ui.update(400.0, 300.0);
    assert_eq!(ui.data("todos.b.done"), Some(&Value::Bool(true)));
    assert_eq!(ui.data("todos.a.done"), Some(&Value::Bool(false)));
    assert_eq!(ui.get(rows[1], "class").unwrap().as_str(), Some("done"));
    assert_eq!(text(&ui, "n"), "2 clicks, 1 done");
}

// ---- watches -----------------------------------------------------------------------

#[test]
fn watches_run_once_per_frame_after_the_ui() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{form.name}</text></box>"#);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let w = ui
        .watch(Watch::path("form.name"), move |ui, change| {
            // the UI is up to date when the watch runs
            let shown = ui.get(ui.find("a").unwrap(), "text").unwrap();
            s.lock().unwrap().push(format!("{}={} shown={}", change.path, change.value.as_str().unwrap_or(""), shown.as_str().unwrap_or("")));
        })
        .unwrap();
    let before = ui.signal_stats();
    ui.set_data("form.name", "A");
    ui.set_data("form.name", "Ad");
    ui.set_data("form.name", "Ada");
    ui.update(400.0, 300.0);
    ui.update(400.0, 300.0);
    assert_eq!(*seen.lock().unwrap(), ["form.name=Ada shown=Ada"]);
    assert_eq!(ui.signal_stats().watch_calls - before.watch_calls, 1);
    ui.unwatch(w);
    ui.set_data("form.name", "Grace");
    ui.update(400.0, 300.0);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn prefix_and_expression_watches_and_the_queue() {
    let mut ui = Ui::with_threads(1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    ui.watch(Watch::prefix("form"), move |_, c| s.lock().unwrap().push(c.path.clone())).unwrap();
    let s = seen.clone();
    ui.watch(Watch::expr("cart.total > 100"), move |_, c| s.lock().unwrap().push(format!("big={:?}", c.value))).unwrap();
    let q = ui.watch_queued(Watch::path("cart.total")).unwrap();
    ui.set_data("form.name", "Ada");
    ui.set_data("form.agree", true);
    ui.set_data("formless", 1);
    ui.set_data("cart.total", 50);
    ui.flush_signals();
    let got = seen.lock().unwrap().clone();
    assert!(got.len() == 1 && got[0].starts_with("form."), "a prefix watch is told once per frame, and the expression did not change (false before and after): {got:?}");
    ui.set_data("cart.total", 150);
    ui.flush_signals();
    assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("big=Bool(true)"));
    // the queue has the changes of the watch with no callback
    let c = ui.next_signal_change().unwrap();
    assert_eq!((c.watch, c.path.as_str(), c.value), (q, "cart.total", Value::Int(50)));
    assert_eq!(ui.next_signal_change().unwrap().value, Value::Int(150));
    assert!(ui.next_signal_change().is_none());
    assert!(ui.watch(Watch::expr("1 +"), |_, _| {}).is_err());
}

#[test]
fn a_watch_that_writes_runs_another_round_and_a_loop_is_reported() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{saved}</text></box>"#);
    ui.watch(Watch::path("draft"), |ui, _| ui.set_data("saved", "yes")).unwrap();
    ui.set_data("draft", "x");
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "yes", "the write of the watch shows in the same frame");
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    // two watches that write each other's signal: a loop
    ui.watch(Watch::path("ping"), |ui, c| ui.set_data("pong", c.value.clone())).unwrap();
    ui.watch(Watch::path("pong"), |ui, c| {
        let n = match c.value {
            Value::Int(n) => n,
            _ => 0,
        };
        ui.set_data("ping", n + 1)
    })
    .unwrap();
    ui.set_data("ping", 1);
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().iter().any(|w| w.contains("watches wrote signals again and again")));
}

// ---- threads, handles, tools ---------------------------------------------------------

#[test]
fn writes_from_another_thread_are_one_step() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{a} {b}</text></box>"#);
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = woken.clone();
    ui.set_signal_waker(move || {
        w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let sender = ui.signal_sender();
    std::thread::spawn(move || {
        sender.write(vec![crate::SignalOp::Set("a".into(), 1.into()), crate::SignalOp::Set("b".into(), 2.into())]);
        sender.set_list("rows", vec![Row::new("k").with("x", 1)]);
    })
    .join()
    .unwrap();
    assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 2, "each write wakes the loop");
    assert!(ui.signals_pending());
    assert_eq!(ui.data("a"), None, "nothing is applied before the update");
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "1 2");
    assert_eq!(ui.list_keys("rows"), ["k"]);
    assert!(!ui.signals_pending());
}

#[test]
fn typed_handles_and_the_macro() {
    crate::signals! {
        struct Form at "form" {
            name: String = String::new(),
            agree: bool = false,
            tries: i64 = 3,
        }
    }
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a">{form.name} {form.tries}</text></box>"#);
    let form = Form::new(&mut ui);
    form.name.set(&mut ui, "Ada".into());
    form.tries.update(&mut ui, |n| *n += 1);
    assert!(!form.agree.get(&ui));
    assert_eq!(form.tries.get(&ui), 4);
    assert_eq!(form.name.path(&ui), "form.name");
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "Ada 4");
    let count = ui.signal::<i64>("count", 0);
    count.set(&mut ui, 3);
    count.update(&mut ui, |n| *n += 1);
    assert_eq!(count.get(&ui), 4);
    // a signal that has a value keeps it
    assert_eq!(ui.signal::<i64>("count", 99).get(&ui), 4);
}

#[test]
fn the_dump_shows_values_and_readers() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("cart.price", 10);
    ui.set_data("cart.qty", 2);
    ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
    load(&mut ui, r#"<box><text id="total">Total: {cart.total}</text><text id="q" text={cart.qty}/><repeat each={rows}><text text={item.x}/></repeat></box>"#);
    ui.set_list("rows", vec![Row::new("a").with("x", "1"), Row::new("b").with("x", "2")]);
    ui.set_data("unused", "x");
    ui.update(400.0, 300.0);
    let dump = ui.dump_signals();
    let want = "signals: 7
cart.price = 10
  <- computed cart.total
cart.qty = 2
  <- computed cart.total
  <- text of <text #q>
cart.total = 20 computed {cart.price * cart.qty}
  <- text of <text #total> {Total: {cart.total}}
rows: list of 2 rows
unused = \"x\"
  (no readers)
(2 fields of rows are not listed)
";
    assert_eq!(dump, want);
}

// ---- the flush against a UI built from nothing --------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const RANDOM_MARKUP: &str = r#"<box>
  <text>{a} and {b}: {sum2}</text>
  <text class={[f && "f", big && "big", s]}>x</text>
  <text text={s}/>
  <text>{count(rows, "on")} of {len(rows)} / {total} / {rows.length > 2 ? "many" : "few"}</text>
  <text text={total}/>
  <show when={f && !g}>
    <text>{d * 2}</text>
    <show when={big}><text>{s + a}</text></show>
  </show>
  <show when={any(rows, "on")}><text>{max(rows, "n") ?? "none"}</text></show>
  <repeat each={rows}>
    <text class={item.on ? "on" : "off"}>{item.n} {a}</text>
    <show when={item.on}><text>{item.n + c}</text></show>
  </repeat>
</box>"#;

/// The state of the random test, kept outside the UI.
#[derive(Clone, Default)]
struct Model {
    ints: [i64; 4],
    flags: [bool; 2],
    s: &'static str,
    rows: Vec<(String, i64, bool)>,
}

fn define_computed(ui: &mut Ui) {
    ui.set_computed("sum2", "a + b").unwrap();
    ui.set_computed("big", "sum2 > 10 || f").unwrap();
    ui.set_computed("total", "sum(rows, \"n\") + c").unwrap();
}

fn rows_of(m: &Model) -> Vec<Row> {
    m.rows.iter().map(|(k, n, on)| Row::new(k.as_str()).with("n", *n).with("on", *on)).collect()
}

/// A UI made from nothing that shows the model.
fn fresh(m: &Model) -> Ui {
    let mut ui = Ui::with_threads(1);
    define_computed(&mut ui);
    for (name, v) in ["a", "b", "c", "d"].iter().zip(m.ints) {
        ui.set_data(name, v);
    }
    ui.set_data("f", m.flags[0]);
    ui.set_data("g", m.flags[1]);
    ui.set_data("s", m.s);
    ui.set_list("rows", rows_of(m));
    load(&mut ui, RANDOM_MARKUP);
    ui.flush_signals();
    ui
}

/// The tree as text: each node's type and the properties set on it.
fn picture(ui: &Ui) -> String {
    fn walk(ui: &Ui, n: NodeId, depth: usize, out: &mut String) {
        let node = ui.ctx.node(n).unwrap();
        let ty = ui.ctx.type_info(n).and_then(|t| ui.ctx.atom_name(t.name)).unwrap_or_default();
        out.push_str(&"  ".repeat(depth));
        out.push_str(&ty);
        for (a, v) in &node.props {
            if *a == atoms::ON_CLICK {
                continue;
            }
            out.push_str(&format!(" {}={v:?}", ui.ctx.atom_name(*a).unwrap_or_default()));
        }
        out.push('\n');
        for &c in &node.children {
            walk(ui, c, depth + 1, out);
        }
    }
    let mut out = String::new();
    walk(ui, ui.ctx.root().unwrap(), 0, &mut out);
    out
}

#[test]
fn random_writes_match_a_ui_built_from_nothing() {
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => vec![1, 2, 3, 4, 5],
    };
    let cases = rf_util::env::number("RF_CASES").unwrap_or(400) as usize;
    const WORDS: [&str; 4] = ["", "red", "blue", "x y"];
    for seed in seeds {
        let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let mut m = Model::default();
        let mut ui = fresh(&m);
        let mut next_key = 0;
        for step in 0..cases {
            // 1 to 4 writes, then a flush
            for _ in 0..1 + rng.below(4) {
                match rng.below(12) {
                    0..=3 => {
                        let i = rng.below(4);
                        m.ints[i] = rng.below(9) as i64 - 2;
                        ui.set_data(["a", "b", "c", "d"][i], m.ints[i]);
                    }
                    4 | 5 => {
                        let i = rng.below(2);
                        m.flags[i] = rng.below(2) == 0;
                        ui.set_data(["f", "g"][i], m.flags[i]);
                    }
                    6 => {
                        m.s = WORDS[rng.below(4)];
                        ui.set_data("s", m.s);
                    }
                    7 => {
                        // a new list: some rows kept, some new, another order
                        let mut rows: Vec<(String, i64, bool)> = m.rows.iter().filter(|_| rng.below(3) != 0).cloned().collect();
                        for _ in 0..rng.below(3) {
                            next_key += 1;
                            rows.push((format!("k{next_key}"), rng.below(9) as i64, rng.below(2) == 0));
                        }
                        if rows.len() > 1 && rng.below(2) == 0 {
                            let i = rng.below(rows.len());
                            let r = rows.remove(i);
                            rows.insert(rng.below(rows.len() + 1), r);
                        }
                        m.rows = rows;
                        ui.set_list("rows", rows_of(&m));
                    }
                    8 => {
                        // a splice
                        let at = rng.below(m.rows.len() + 1);
                        let remove = rng.below(3).min(m.rows.len() - at);
                        next_key += 1;
                        let new = vec![(format!("k{next_key}"), rng.below(9) as i64, rng.below(2) == 0)];
                        let added: Vec<Row> = new.iter().map(|(k, n, on)| Row::new(k.as_str()).with("n", *n).with("on", *on)).collect();
                        m.rows.splice(at..at + remove, new);
                        ui.splice_list("rows", at, remove, added);
                    }
                    9 if m.rows.len() > 1 => {
                        let from = rng.below(m.rows.len());
                        let r = m.rows.remove(from);
                        let to = rng.below(m.rows.len() + 1);
                        m.rows.insert(to, r);
                        ui.move_list_row("rows", from, to);
                    }
                    10 | 11 if !m.rows.is_empty() => {
                        let i = rng.below(m.rows.len());
                        if rng.below(2) == 0 {
                            m.rows[i].1 = rng.below(9) as i64;
                            ui.patch_row("rows", &m.rows[i].0.clone(), vec![("n".into(), m.rows[i].1.into())]);
                        } else {
                            m.rows[i].2 = !m.rows[i].2;
                            ui.set_data(&format!("rows.{}.on", m.rows[i].0), m.rows[i].2);
                        }
                    }
                    _ => {}
                }
            }
            if rng.below(3) == 0 {
                ui.update(400.0, 300.0);
            } else {
                ui.flush_signals();
            }
            let want = picture(&fresh(&m));
            let got = picture(&ui);
            assert_eq!(got, want, "seed {seed}, step {step}: the flush and a UI built from nothing differ (run with RF_SEED={seed})");
        }
        assert_eq!(ui.take_warnings(), Vec::<String>::new(), "seed {seed}");
    }
}

#[test]
fn bools_and_null_in_text_attributes_style_and_classes() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box width="400" style="flex-direction: column">
          <text id="t">[{flag.visible}][{String(flag.visible)}][{n}][{ratio}]</text>
          <text id="s" text={"on:" + flag.visible + ":" + gone}/>
          <box id="b" class={["row", flag.visible, flag.hidden && "x", count]} style={flag.hidden && "height: 9"}/>
          <box id="v" --w={flag.hidden}/>
        </box>"#,
    );
    ui.set_data("flag.visible", true);
    ui.set_data("flag.hidden", false);
    ui.set_data("n", 0);
    ui.set_data("ratio", 0.0000001);
    ui.set_data("count", 2);
    ui.update(400.0, 300.0);
    // text content follows JSX: true, false and null are nothing
    assert_eq!(text(&ui, "t"), "[][true][0][1e-7]");
    // a joined text follows a template string: String(x)
    assert_eq!(text(&ui, "s"), "on:true:null");
    // a class list drops true, false, null and 0
    assert_eq!(class(&ui, "b"), "row 2");
    // a style that is false is no style, a custom property that is false is taken away
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    assert_eq!(ui.css_var(ui.find("v").unwrap(), "--w"), None);
}

/// A bound `style` replaces the style it set before, as in React: an empty
/// text clears it, and a declaration that the new text leaves out goes
/// (also a shorthand's longhands, a custom property and an `!important`
/// one). The sheets' values show again.
#[test]
fn a_bound_style_replaces_the_one_before() {
    let mut ui = Ui::with_threads(1);
    load(
        &mut ui,
        r#"<box width="400" style="flex-direction: column">
          <style>.sheet { height: 20; flex-shrink: 0 }</style>
          <box id="a" class="sheet" style={off ? "display: none" : ""}/>
          <box id="b" class="sheet" style={off ? "display: none; padding: 3px; --w: 5px; height: 7 !important" : "display: flex"}/>
        </box>"#,
    );
    ui.set_data("off", true);
    ui.update(400.0, 300.0);
    let l = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().clone();
    assert_eq!(l(&ui, "a").style.layout.display, rf_layout::Display::None);
    assert_eq!(l(&ui, "b").style.layout.display, rf_layout::Display::None);
    ui.set_data("off", false);
    ui.update(400.0, 300.0);
    assert_ne!(l(&ui, "a").style.layout.display, rf_layout::Display::None, "an empty style clears it");
    assert_eq!(l(&ui, "a").rect.height, 20.0);
    let b = l(&ui, "b");
    assert_eq!((b.style.layout.display, b.rect.height, b.style.layout.padding.left), (rf_layout::Display::Flex, 20.0, rf_layout::Dimension::Px(0.0)), "the declarations left out go");
    assert_eq!(ui.css_var(ui.find("b").unwrap(), "--w"), None);
    // and back
    ui.set_data("off", true);
    ui.update(400.0, 300.0);
    assert_eq!(l(&ui, "a").style.layout.display, rf_layout::Display::None);
    assert_eq!((l(&ui, "b").style.layout.display, ui.css_var(ui.find("b").unwrap(), "--w")), (rf_layout::Display::None, Some("5px")));
}

/// A list in a row (React: `projects.map(p => p.tasks.map(...))`): the
/// inner `<repeat each={item.tasks}>` shows the list signal of that row,
/// `projects.<key>.tasks`, and follows its writes.
#[test]
fn a_repeat_in_a_row_shows_the_list_of_that_row() {
    let mut ui = Ui::new();
    ui.set_list("projects", vec![Row::new("a").with("name", "Alpha"), Row::new("b").with("name", "Beta")]);
    ui.set_list("projects.a.tasks", vec![Row::new("t1").with("title", "Plan"), Row::new("t2").with("title", "Build")]);
    ui.set_list("projects.b.tasks", vec![Row::new("t3").with("title", "Ship")]);
    load(
        &mut ui,
        r#"<box style="flex-direction: column">
             <repeat each={projects} style="flex-direction: column">
               <box class="project" style="flex-direction: column">
                 <text>{item.name}</text>
                 <repeat each={item.tasks} style="flex-direction: column"><text class="task">{item.title}</text></repeat>
               </box>
             </repeat>
           </box>"#,
    );
    ui.update(400.0, 300.0);
    let tasks = |ui: &Ui| ui.select(".task").unwrap().iter().map(|&n| ui.get(n, "text").unwrap().as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(tasks(&ui), ["Plan", "Build", "Ship"]);
    ui.splice_list("projects.b.tasks", 1, 0, vec![Row::new("t4").with("title", "Tell")]);
    ui.update(400.0, 300.0);
    assert_eq!(tasks(&ui), ["Plan", "Build", "Ship", "Tell"]);
}

/// The table of names finds every signal when paths share a hash, also
/// after some of them went and came again (the test makes the hash
/// narrow: four values for all paths).
#[test]
fn names_with_the_same_hash_are_told_apart() {
    let mut ui = Ui::with_threads(1);
    ui.signals.ids.narrow = true;
    let row = |i: usize| Row::new(format!("k{i}")).with("a", Value::Int(i as i64)).with("b", format!("b{i}"));
    ui.set_list("rows", (0..40).map(row).collect());
    let check = |ui: &Ui, there: &dyn Fn(usize) -> bool| {
        for i in 0..40 {
            let (a, b) = (ui.data(&format!("rows.k{i}.a")).cloned(), ui.data(&format!("rows.k{i}.b")).cloned());
            match there(i) {
                true => assert_eq!((a, b), (Some(Value::Int(i as i64)), Some(Value::from(format!("b{i}")))), "row {i}"),
                false => assert_eq!((a, b), (None, None), "row {i} is gone"),
            }
        }
    };
    check(&ui, &|_| true);
    assert_eq!(ui.data("rows.k40.a"), None);
    // every third row goes: the names after each in the table are still found
    ui.set_list("rows", (0..40).filter(|i| i % 3 != 0).map(row).collect());
    ui.update(100.0, 100.0);
    check(&ui, &|i| i % 3 != 0);
    assert_eq!(ui.data_paths().iter().filter(|p| p.starts_with("rows.k")).count(), 2 * 26);
    // and they come again
    ui.set_list("rows", (0..40).map(row).collect());
    ui.update(100.0, 100.0);
    check(&ui, &|_| true);
    assert_eq!(ui.signal_stats().signals, ui.data_paths().len());
}

/// `forget_data` takes away a scope and every path below it. The signals
/// that nothing reads are freed at the next flush; the ones a node still
/// reads stay (with no value), and computed signals stay.
#[test]
fn forget_data_frees_a_scope() {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, r#"<box><text id="a" text={w.s1.label}/></box>"#);
    for (p, v) in [("w.s0.size", "1"), ("w.s0.name", "x"), ("w.s1.label", "Ada"), ("w", "top"), ("wide.k", "other")] {
        ui.set_data(p, v);
    }
    ui.set_computed("w.total", "1 + 1").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(text(&ui, "a"), "Ada");
    ui.forget_data("w");
    ui.update(400.0, 300.0);
    let paths = ui.data_paths();
    assert!(!paths.iter().any(|p| p.starts_with("w.s0") || p == "w"), "{paths:?}");
    assert_eq!(ui.data("wide.k"), Some(&Value::from("other")), "a path that only starts with the same letters stays");
    assert_eq!(ui.data("w.s1.label"), None);
    assert!(paths.iter().any(|p| p == "w.s1.label"), "a node still reads it");
    assert!(paths.iter().any(|p| p == "w.total"), "computed signals stay");
    assert_eq!(text(&ui, "a"), "");
    assert_eq!(ui.signal_stats().signals, paths.len());
}
