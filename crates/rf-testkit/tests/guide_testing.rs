//! The code of docs/guide/testing.md. Each region is shown in the guide
//! (crates/renderfi/tests/guide.rs checks that they are the same).

use renderfi::{Action, Ui};
use rf_testkit::{Driver, Golden, TestApp, Tolerance, css, id, role, text};
use std::path::PathBuf;

// region: first
const FORM: &str = r##"
<box style="flex-direction: column; gap: 8; padding: 12; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .btn { padding: 4 12; background-color: #383b42; border-radius: 4 }
    .btn:hover { background-color: #454953 }
  </style>
  <input id="name" placeholder="Name" on-change="name.changed" style="width: 200"/>
  <checkbox id="agree" on-change="agree">I agree</checkbox>
  <box class="btn" on-click="form.send">Send</box>
</box>"##;

#[test]
fn the_form_sends() {
    // the markup with the widgets, in a 400 x 200 window, the clock at 0
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    app.fill(id("name"), "Ada");
    app.click(role("checkbox").name("I agree"));
    app.expect(id("agree")).checked();
    app.click(text("Send"));
    app.expect_action("form.send");
    app.expect(id("name")).value("Ada");
}
// endregion

#[test]
fn locators() {
    let app = TestApp::markup(FORM, (400.0, 200.0));
    // region: locators
    let send = css(".btn").has_text("Send"); // a CSS selector, then a filter
    let agree = role("checkbox").name("I agree"); // role and accessible name
    let label = text("I agree").within(id("agree")); // a text inside an element
    let first = css("box > *").first(); // nth(i), first(), last()
    let shown = css(".btn").visible().enabled(); // only what a user can use
    // nothing is looked up yet: a locator finds its elements each time it is used
    assert_eq!(app.count(&send), 1);
    assert_eq!(app.node(&agree), app.node(&id("agree")));
    assert_eq!(app.text(&label), "I agree");
    assert_eq!(app.node(&first), app.node(&id("name")));
    assert_eq!(app.count(&shown), 1);
    // endregion
}

#[test]
fn actions() {
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    // region: actions
    app.click(id("name")); // also double_click, right_click, hover
    app.type_text("Grace"); // one character at a time
    app.press("Ctrl+A"); // a key with modifiers
    app.press("Backspace");
    app.tab(); // the focus moves to the checkbox
    app.press("Space");
    app.expect(id("agree")).checked().focused();
    app.click((300.0, 150.0)); // a point works too, without checks
    let actions = app.click(css(".btn")); // the actions of this step
    assert_eq!(actions.names(), ["form.send/click"]);
    // endregion
}

#[test]
fn clear_failures() {
    let mut app = TestApp::markup(r#"<box><box id="off" on-click="x" disabled style="width: 50; height: 20"/></box>"#, (200.0, 100.0));
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| _ = app.click(id("off")))).unwrap_err();
    let msg = failure.downcast_ref::<String>().unwrap();
    // region: failure
    // click id("off"): the element is disabled
    //   box [0 0 200x100]
    // >   box #off [0 0 50x20] disabled
    // endregion
    assert!(msg.starts_with("click id(\"off\"): the element is disabled\n  box [0 0 200x100]\n>   box #off [0 0 50x20] disabled"), "{msg}");
}

#[test]
fn waiting() {
    let mut app = TestApp::markup(
        r#"<box style="padding: 10"><box id="toast" style="padding: 4; transition: opacity 300ms linear">Saved</box></box>"#,
        (300.0, 100.0),
    );
    let toast = id("toast");
    // region: waiting
    app.ui.set(app.node(&toast), "opacity", 0.0).unwrap(); // starts a 300 ms fade
    let took = app.wait_for(|app| app.computed(&toast, "opacity") == 0.0.into());
    assert!(took >= 0.3); // seconds on the fake clock; no real waiting
    app.ui.set(app.node(&toast), "opacity", 1.0).unwrap();
    app.settle(); // runs until nothing moves any more
    // endregion
    app.expect(&toast).computed("opacity", "1");
}

#[test]
fn assertions() {
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    // region: assertions
    let send = css(".btn");
    app.expect(&send).visible().enabled().text("Send").computed("background-color", "#383b42");
    app.hover(&send);
    app.expect(&send).computed("background-color", "#454953");
    app.expect(css("checkbox")).count(1).unchecked().accessible("checkbox", "I agree");
    app.expect(role("button").name("Delete")).hidden(); // there is none
    app.expect_no_problems(); // no CSS warnings, no failed changes
    // endregion
}

fn out() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("guide-testing")
}

#[test]
fn goldens() {
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    let (golden_dir, out_dir) = (out().join("golden"), out().join("out"));
    std::fs::create_dir_all(&golden_dir).unwrap();
    app.screenshot().write_png(&golden_dir.join("form.png")).unwrap();
    app.screenshot_of(&css("checkbox")).write_png(&golden_dir.join("agree.png")).unwrap();
    app.screenshot().write_png(&golden_dir.join("form-exact.png")).unwrap();
    std::fs::write(golden_dir.join("form-exact.txt"), app.ui.dump_tree()).unwrap();
    std::fs::write(golden_dir.join("form-exact.hash"), format!("{:016x}\n", app.screenshot().hash())).unwrap();
    // region: goldens
    let golden = Golden::new(golden_dir, out_dir); // stored files, and where failures go
    app.expect_screenshot(&golden, "form", Tolerance::new(8, 20)); // form.png
    app.expect_screenshot_of(&css("checkbox"), &golden, "agree", Tolerance::EXACT);
    app.expect_golden(&golden, "form-exact"); // form-exact.txt (the tree) and .hash (the pixels)
    // endregion
}

// region: driver
/// The app's own state and logic: what it does with its actions.
#[derive(Default)]
struct Counter {
    count: i32,
}

impl Driver for Counter {
    fn handle(&mut self, ui: &mut Ui, action: &Action) {
        if &*action.name == "add" {
            self.count += 1;
            ui.set_data("count", self.count.to_string());
        }
    }
}

#[test]
fn the_counter_counts() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(r#"<box style="padding: 8; gap: 8"><text id="n" text={count}>0</text><box on-click="add">Add</box></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let mut app = TestApp::new(ui, Counter::default(), (200.0, 80.0));
    app.click(text("Add"));
    app.click(text("Add"));
    assert_eq!(app.app.count, 2);
    app.expect(id("n")).text("2");
}
// endregion

#[test]
fn replay() {
    // region: replay
    let script = "move 50 37\ndown 50 37 primary\nup 50 37 primary\nwait 0.5\n";
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    app.replay(script).expect("agree");
    app.expect(id("agree")).checked();
    // endregion
}
