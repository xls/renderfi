//! State with signals, by example (docs/guide/state.md).
//!
//!   cargo run --release -p renderfi --example guide_state   # -> out/guide/state.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::{Row, SignalOp, Ui, Value, Watch, signals};
use std::sync::{Arc, Mutex};

pub fn main() {
    write_and_read();
    derived_values();
    watch_for_outside_work();
    media_signals();
    typed_handles();
    component_state();
    from_another_thread();
    who_reads_what();
    counter_app();
}

// region: state-write
/// A signal is a value with a name. Markup reads it in braces; code writes it.
pub fn write_and_read() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: column">
                  <text id="hello">Hello {user.name}, you have {inbox.count} new mails.</text>
                  <text id="state" class={inbox.count > 0 ? "badge on" : "badge"}>{inbox.count > 99 ? "99+" : inbox.count}</text>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let text = |ui: &Ui, id: &str| ui.get(ui.find(id).unwrap(), "text").unwrap().as_str().unwrap().to_string();

    // a write stores the value at once
    ui.set_data("user.name", "Ada");
    ui.set_data("inbox.count", 3);
    assert_eq!(ui.data("inbox.count"), Some(&Value::Int(3)));
    // the readers follow at the next update: only the two texts and the class
    ui.update(400.0, 200.0);
    assert_eq!(text(&ui, "hello"), "Hello Ada, you have 3 new mails.");
    assert_eq!(ui.get(ui.find("state").unwrap(), "class").unwrap().as_str(), Some("badge on"));

    // an equal value does nothing; 100 writes before an update set the text once
    let before = ui.signal_stats();
    ui.set_data("user.name", "Ada");
    for n in 0..100 {
        ui.set_data("inbox.count", n);
    }
    ui.update(400.0, 200.0);
    let after = ui.signal_stats();
    assert_eq!(after.flushes - before.flushes, 1);
    assert_eq!(after.property_sets - before.property_sets, 3); // two texts and one class
    assert_eq!(text(&ui, "state"), "99");

    // a frame with no write does no work for signals
    let idle = ui.signal_stats();
    ui.update(400.0, 200.0);
    assert_eq!(ui.signal_stats(), idle);
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: state-derived
/// A value that follows from other values is an expression. In markup it is
/// written where it is shown. When code or several places need it, give it
/// a name: a computed signal. Both find what they read by themselves.
pub fn derived_values() {
    let mut ui = Ui::new();
    let root = ui.load_markup(r#"<box><text id="total">Total: {cart.total} ({count(cart.items, "gift")} gifts)</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("cart.items", vec![Row::new("a").with("price", 12.5).with("gift", true), Row::new("b").with("price", 7.5).with("gift", false)]);
    ui.set_data("cart.discount", 5);
    ui.set_computed("cart.total", r#"max(sum(cart.items, "price") - cart.discount, 0)"#).unwrap();

    // a read is always true: the computed signal is computed when it is read and stale
    assert_eq!(ui.data("cart.total"), Some(&Value::Int(15)));
    ui.set_data("cart.discount", 8);
    assert_eq!(ui.data("cart.total"), Some(&Value::Int(12)));
    // nobody read it between these two writes: it was not computed for them
    let before = ui.signal_stats().evaluations;
    ui.set_data("cart.discount", 1);
    ui.set_data("cart.discount", 2);
    assert_eq!(ui.signal_stats().evaluations, before);

    ui.update(400.0, 200.0);
    let total = ui.find("total").unwrap();
    assert_eq!(ui.get(total, "text").unwrap().as_str(), Some("Total: 18 (1 gifts)"));
    // an expression that does not parse says where and why
    let problem = ui.set_computed("cart.tax", "cart.total *").unwrap_err();
    assert_eq!(problem, "computed signal 'cart.tax': {cart.total *}: the expression ends too early (at character 13)");
}
// endregion

// region: state-watch
/// A watch runs code when a signal changed: for work outside the UI. Here
/// it saves a draft. It runs once per frame at most, after the UI followed.
pub fn watch_for_outside_work() {
    let mut ui = Ui::new();
    let saved: Arc<Mutex<Vec<String>>> = Arc::default();
    let disk = saved.clone();
    let watch = ui.watch(Watch::path("draft.text"), move |_ui, change| disk.lock().unwrap().push(change.value.as_str().unwrap_or("").to_string())).unwrap();
    for text in ["H", "He", "Hel", "Hello"] {
        ui.set_data("draft.text", text);
    }
    ui.update(400.0, 200.0);
    assert_eq!(*saved.lock().unwrap(), ["Hello"]); // one save, with the last value
    ui.unwatch(watch);

    // Do not use a watch to keep state in step with other state:
    //   ui.watch(Watch::path("draft.text"), |ui, c| ui.set_data("draft.empty", c.value.as_str() == Some("")));
    // That value follows from the text, so it is an expression:
    ui.set_computed("draft.empty", "len(trim(draft.text)) == 0").unwrap();
    assert_eq!(ui.data("draft.empty"), Some(&Value::Bool(false)));
}
// endregion

// region: state-media
/// A phone layout and a desktop layout from one markup, like
/// `window.matchMedia` and React's `useMediaQuery`. A media signal is
/// true while its query holds; the markup reads it, and a watch on it
/// hears each change. Nothing is tested while the size and the settings
/// stay the same.
pub fn media_signals() {
    let mut ui = Ui::new();
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    ui.set_media_signal("touch", "(pointer: coarse)").unwrap();
    let root = ui
        .load_markup(
            r#"<box class="app">
              <show when={media.phone}><box id="tabs" class="bottom-tabs"/></show>
              <show when={!media.phone}><box id="side" class="side-bar"/></show>
              <box class={media.touch ? "toolbar big" : "toolbar"}/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(1200.0, 800.0);
    assert!(ui.find("side").is_some() && ui.find("tabs").is_none());

    // the change event: a watch on the signal, told once per change
    let watch = ui.watch_queued(Watch::path("media.phone")).unwrap();
    ui.update(400.0, 800.0); // the window gets narrow
    assert!(ui.find("tabs").is_some());
    assert_eq!(ui.data("media.phone"), Some(&Value::Bool(true)));
    assert!(ui.next_signal_change().is_some_and(|c| c.value == Value::Bool(true)));

    // a query tested once, in code: the web's matchMedia(q).matches
    let wide = ui.match_media("(min-width: 1000px) and (hover: hover)").unwrap();
    assert!(!wide.matches(&ui));
    // a query that does not parse says where and what there is
    let error = ui.match_media("(widht < 600px)").unwrap_err();
    assert!(error.message.contains("widht"));
    ui.unwatch(watch);
}
// endregion

// region: state-typed
signals! {
    /// The signals of a sign-up form, as typed fields.
    pub struct Form at "form" {
        name: String = String::new(),
        agree: bool = false,
        tries: i64 = 3,
    }
}

/// A typed handle keeps the id of its signal: a read or a write looks no path up.
pub fn typed_handles() {
    let mut ui = Ui::new();
    let form = Form::new(&mut ui); // form.name is the signal "form.name"
    form.name.set(&mut ui, "Ada".into());
    form.tries.update(&mut ui, |n| *n -= 1);
    assert!(!form.agree.get(&ui));
    assert_eq!(ui.data("form.tries"), Some(&Value::Int(2)));

    let count = ui.signal::<i64>("count", 0); // one handle; a signal that has a value keeps it
    count.set(&mut ui, 3);
    assert_eq!(count.get(&ui), 3);
}
// endregion

// region: state-component
/// A component with state of its own (`open`), and one that reads and
/// writes a signal of the outside through a prop of kind `bind` (`value`).
pub const COMPONENTS: &str = r##"
<component name="disclosure" scoped props="title" state="open:bool=false">
  <box class="head" on-click={open = !open}>
    <text class="mark">{open ? "▾" : "▸"}</text>
    <text>{title}</text>
  </box>
  <show when={open}><slot/></show>
</component>

<component name="stepper" scoped props="value:bind step:int=1">
  <button class="minus" on-click={value = value - step}><text>-</text></button>
  <text class="value">{value}</text>
  <button class="plus" on-click={value = value + step}><text>+</text></button>
</component>"##;

pub const SETTINGS: &str = r##"
<box class="app">
  <disclosure id="advanced" title="Advanced">
    <stepper id="retries" value={bind settings.retries} step="5"/>
  </disclosure>
  <text id="summary">Retries: {settings.retries}</text>
</box>"##;

pub fn component_state() {
    let mut ui = common::base_ui();
    ui.load_components(COMPONENTS).unwrap();
    ui.set_data("settings.retries", 10);
    let mut h = Harness::new(ui, SETTINGS, (360.0, 200.0));
    let advanced = h.ui.find("advanced").unwrap();
    assert_eq!(h.ui.state(advanced, "open"), Some(&Value::Bool(false)));

    // a click on the head runs the handler: no action comes to the app
    let head = h.ui.select("#advanced .head").unwrap()[0];
    let at = h.center_of(head);
    let actions = h.click_at(at, renderfi::PointerButton::Primary);
    assert!(actions.iter().all(|a| a.event != "click"));
    h.frame();
    assert_eq!(h.ui.state(advanced, "open"), Some(&Value::Bool(true)));

    // the stepper writes the signal that the page gave it
    let plus = h.ui.select("#retries .plus").unwrap()[0];
    let at = h.center_of(plus);
    h.click_at(at, renderfi::PointerButton::Primary);
    h.frame();
    assert_eq!(h.ui.data("settings.retries"), Some(&Value::Int(15)));
    let summary = h.ui.find("summary").unwrap();
    assert_eq!(h.ui.get(summary, "text").unwrap().as_str(), Some("Retries: 15"));

    // code can read and set the state of an instance
    assert!(h.ui.set_state(advanced, "open", false));
    h.frame();
    h.no_problems("components with state");
}
// endregion

// region: state-thread
/// A worker thread writes signals through a sender. The writes of one call
/// are one step: the next update applies them together.
pub fn from_another_thread() {
    let mut ui = Ui::new();
    let sender = ui.signal_sender(); // Clone + Send
    std::thread::spawn(move || {
        sender.write(vec![SignalOp::Set("job.done".into(), 40.into()), SignalOp::Set("job.total".into(), 200.into())]);
        sender.set("job.status", "loading");
    })
    .join()
    .unwrap();
    assert!(ui.signals_pending()); // the app's loop runs a frame for it
    assert_eq!(ui.data("job.done"), None); // nothing is applied before the update
    ui.update(400.0, 200.0);
    assert_eq!(ui.data("job.status").and_then(|v| v.as_str()), Some("loading"));
}
// endregion

// region: state-dump
/// Why did this not update? The dump lists every signal with its value and
/// who reads it.
pub fn who_reads_what() {
    let mut ui = Ui::new();
    ui.set_data("cart.price", 10);
    ui.set_data("cart.qty", 2);
    ui.set_computed("cart.total", "cart.price * cart.qty").unwrap();
    let root = ui.load_markup(r#"<box><text id="total">Total: {cart.total}</text><text id="name" text={user.nmae}/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("user.name", "Ada");
    ui.update(400.0, 200.0);
    let dump = "signals: 5
cart.price = 10
  <- computed cart.total
cart.qty = 2
  <- computed cart.total
cart.total = 20 computed {cart.price * cart.qty}
  <- text of <text #total> {Total: {cart.total}}
user.name = \"Ada\"
  (no readers)
user.nmae (no value)
  <- text of <text #name>
";
    assert_eq!(ui.dump_signals(), dump);
    // a path that is nearly the name of a signal with a value is a warning
    assert_eq!(ui.take_warnings(), ["a binding reads the signal 'user.nmae', which has no value; did you mean 'user.name'?"]);
}
// endregion

// region: state-counter
/// A page whose state is all in signals. The only code of the app is `add`.
pub const COUNTER: &str = r##"
<box class="app">
  <box class="card">
    <box class="row">
      <button id="minus" class="btn" on-click={count = count - 1}><text>-</text></button>
      <text id="count" class="title">{count ?? 0}</text>
      <button id="plus" class="btn primary" on-click={count = count + 1}><text>+</text></button>
      <text class="muted">{count > 9 ? "many" : plural(count, "click", "clicks")}</text>
    </box>
    <box class="row">
      <input id="draft" class="field grow" text={bind draft} placeholder="A new task"/>
      <button id="add" class="btn" on-click="add" disabled={len(trim(draft)) == 0}><text>Add</text></button>
    </box>
    <repeat each={todos} style="flex-direction: column; gap: 4">
      <box class={["row", item.done && "done"]}>
        <checkbox checked={bind item.done}/>
        <text>{item.title}</text>
      </box>
    </repeat>
    <text id="summary" class="muted">{count(todos, "done")} of {len(todos)} done</text>
    <show when={len(todos) > 0 && all(todos, "done")}>
      <text id="all-done">All done.</text>
    </show>
  </box>
</box>"##;

pub fn counter_app() {
    let mut h = Harness::new(common::base_ui(), COUNTER, (420.0, 260.0));
    h.ui.set_list("todos", vec![Row::new("1").with("title", "Write").with("done", true), Row::new("2").with("title", "Test").with("done", false)]);
    h.frame();
    let text = |h: &Harness, id: &str| h.ui.get(h.ui.find(id).unwrap(), "text").unwrap().as_str().unwrap().to_string();

    h.click("plus");
    h.click("plus");
    h.frame();
    assert_eq!(text(&h, "count"), "2");

    // the checkbox writes the row's signal; the sums and the show element follow
    let boxes = h.ui.select("checkbox").unwrap();
    let at = h.center_of(boxes[1]);
    h.click_at(at, renderfi::PointerButton::Primary);
    h.frame();
    assert_eq!(text(&h, "summary"), "2 of 2 done");
    assert!(h.ui.find("all-done").is_some());

    // the field writes the draft; the app's action reads the signal and adds a row
    h.type_into("draft", "Ship");
    for a in h.click("add") {
        if &*a.name == "add" {
            let title = h.ui.data("draft").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let end = h.ui.list_keys("todos").len();
            h.ui.splice_list("todos", end, 0, vec![Row::new("3").with("title", title).with("done", false)]);
            h.ui.set_data("draft", "");
        }
    }
    h.frame();
    assert_eq!(text(&h, "summary"), "2 of 3 done");
    assert!(h.ui.find("all-done").is_none());
    h.no_problems("the counter page");
    h.png("state");
}
// endregion
