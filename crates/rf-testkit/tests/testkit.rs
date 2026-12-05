//! Tests of the test driver itself: locators, actions, waiting, checks,
//! screenshots, goldens and replay.

use renderfi::{Key, Modifiers, PointerButton, Value};
use rf_testkit::{Golden, Recorder, TestApp, css, id, role, text, text_contains};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

const SIZE: (f32, f32) = (400.0, 360.0);

fn markup() -> String {
    let items: String = (0..20).map(|i| format!("<text class=\"item\" on-click=\"item.{i}\" style=\"height: 20\">Item {i}</text>")).collect();
    format!(
        r##"
<box id="root" style="flex-direction: column; padding: 10; gap: 6; align-items: flex-start; background-color: #202020; color: #e0e0e0">
  <style>
    .btn {{ padding: 2 10; background-color: #383b42 }}
    .btn:hover {{ background-color: #556677 }}
    .toast {{ padding: 4; background-color: #335533; transition: opacity 200ms linear }}
    .toast.out {{ opacity: 0 }}
    .gone {{ display: none }}
  </style>
  <menu-bar>
    <menu id="file" title="File">
      <menu-item on-click="file.save" shortcut="Ctrl+S">Save</menu-item>
      <menu-item on-click="file.off" disabled>Off</menu-item>
    </menu>
  </menu-bar>
  <box class="row" style="flex-direction: row; gap: 4">
    <box class="btn" id="ok" on-click="ok" on-double-click="ok.twice" on-press="ok.press">OK</box>
    <box class="btn" id="off" on-click="off" disabled>Off</box>
    <box class="btn gone" id="ghost" on-click="ghost">Ghost</box>
    <box style="width: 60; height: 20">
      <box class="btn" id="under" on-click="under" style="width: 60; height: 20">Under</box>
      <box id="cover" on-click="cover" style="position: absolute; left: 0; top: 0; width: 60; height: 20"/>
    </box>
  </box>
  <input id="name" on-change="name" style="width: 160"/>
  <checkbox id="snap" on-change="snap">Snap</checkbox>
  <number-field id="count" value="1" step="1" precision="0" min="0" max="99" on-change="count" style="width: 100"/>
  <box id="handle" on-drag="handle.drag" style="width: 40; height: 20; background-color: #884444"/>
  <box id="list" style="height: 60; width: 200; overflow: scroll; flex-direction: column">{items}</box>
  <box id="toast" class="toast">Saved</box>
</box>"##
    )
}

fn app() -> TestApp {
    TestApp::markup(&markup(), SIZE)
}

/// The panic message of `f`.
fn failure(f: impl FnOnce()) -> String {
    let e = catch_unwind(AssertUnwindSafe(f)).expect_err("it should fail");
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rf-testkit").join(name)
}

// ---- locators ----------------------------------------------------------------------

/// `text()` matches the text as written too, like Playwright's `getByText`
/// (the DOM text): a button with `text-transform: uppercase` is found by
/// what the markup says and by what the screen shows.
#[test]
fn text_finds_the_written_and_the_shown_text() {
    let app = TestApp::markup(r#"<box><box id="b" style="text-transform: uppercase" on-click="go">Sign up free</box></box>"#, (300.0, 100.0));
    let want = app.node(&css("#b > text"));
    assert_eq!(app.node(&text("Sign up free")), want);
    assert_eq!(app.node(&text("SIGN UP FREE")), want);
    assert_eq!(app.node(&text_contains("Sign up")), want);
    assert_eq!(app.text(&id("b")), "SIGN UP FREE", "the text of an element is what it shows");
    assert_eq!(app.count(&text("sign up free")), 0);
}

/// Bound text in inline elements reads, whatever holds them: a block, a
/// span, a flex or grid container, a `<show>`, and a text node inside an
/// inline element.
#[test]
fn bound_text_in_an_inline_element_reads() {
    let page = r#"<link rel="preset" href="html" bindings><html><body>
        <div id="a"><i>Accuracy</i><b>{v}</b></div>
        <div id="b"><b>static</b></div>
        <p id="c">{v}</p>
        <div id="d"><b><text>{v}</text></b></div>
        <div id="e"><span><i>Accuracy</i><b>{v}</b></span></div>
        <header id="g"><show when={on}><div style="display: grid; grid-template-columns: 1fr 1fr"><span><i>Accuracy</i><b>{v}</b></span><span><i>Calls</i><b>{v}</b></span></div></show></header>
        <div id="f" style="display: flex"><span><i>Accuracy</i><b>{v}</b></span></div>
    </body></html>"#;
    let mut app = TestApp::markup(page, (300.0, 200.0));
    app.ui.set_data("v", "");
    app.ui.set_data("on", true);
    app.frame();
    app.advance(0.1);
    // the value comes after the first frame, as an answer of an API does
    app.ui.set_data("v", "63%");
    app.frame();
    // (two inline elements straight in a block share one line, as on the
    // web: with no space between them in the source, a browser shows
    // "Accuracy63%" and its innerText and textContent are that too; the
    // two spans in the grid of #g are two items, so two texts)
    let got: Vec<(&str, String)> = ["#a", "#a b", "#b", "#c", "#d", "#d b", "#e", "#f", "#f span", "#g"].into_iter().map(|s| (s, app.text(&css(s)))).collect();
    let want = [("#a", "Accuracy63%"), ("#a b", "63%"), ("#b", "static"), ("#c", "63%"), ("#d", "63%"), ("#d b", "63%"), ("#e", "Accuracy63%"), ("#f", "Accuracy63%"), ("#f span", "Accuracy63%"), ("#g", "Accuracy63% Calls63%")];
    assert_eq!(got, want.map(|(s, t)| (s, t.to_string())));
}

/// A bound `style` that turns to "" clears the style it set (React sets
/// the whole style again).
#[test]
fn a_style_binding_that_turns_empty_clears_the_style() {
    let page = r#"<link rel="preset" href="html" bindings><html><body>
      <div id="a" style={off ? "display: none" : ""}>empty after</div>
      <div id="b" style={off ? "display: none" : "display: block"}>a value after</div>
    </body></html>"#;
    let mut app = TestApp::markup(page, (300.0, 200.0));
    app.ui.set_data("off", true);
    app.frame();
    app.expect(css("#a")).hidden();
    app.ui.set_data("off", false);
    app.frame();
    app.expect(css("#b")).visible();
    app.expect(css("#a")).visible();
}

/// An inline element (`b`, `span`, `a`) has the text it holds, also when
/// its words are pieces of an anonymous text: in a button (a flex row),
/// alone in a block, among other text, bound to data and with a
/// `text-transform`.
#[test]
fn an_inline_element_has_its_own_text() {
    let page = r#"<link rel="preset" href="html" bindings><html><body>
      <button on-click="pick"><b class="rank">{rank}</b> <span class="name">Ada</span></button>
      <div class="top"><span class="title">Seasons</span></div>
      <p>Before <a class="more" href="x">read more</a> after <em class="up" style="text-transform: uppercase">loud</em></p>
    </body></html>"#;
    let mut app = TestApp::markup(page, (400.0, 300.0));
    app.ui.set_data("rank", "#41");
    app.frame();
    app.expect(css(".rank")).text("#41");
    app.expect(css(".name")).text("Ada");
    app.expect(css(".title")).text("Seasons");
    app.expect(css(".more")).text("read more");
    app.expect(css(".up")).text("LOUD");
    assert_eq!(app.ui.written_text_content(app.node(&css(".up"))), "loud");
    app.expect(css("button")).text("#41 Ada");
    // (the space between them shows: a button's text and spans flow in one line)
    let (rank, name) = (app.rect(&css(".rank")), app.rect(&css(".name")));
    assert!(name.x - (rank.x + rank.width) > 2.0, "no space between {rank:?} and {name:?}");
    app.expect(css("p")).text("Before read more after LOUD");
    app.expect(css("button")).accessible("button", "#41 Ada");
}

#[test]
fn locators_find_by_css_role_text_and_id() {
    let app = app();
    assert_eq!(app.count(&css(".btn")), 4);
    assert_eq!(app.count(&css(".btn").visible()), 3, "the .gone one is hidden");
    assert_eq!(app.count(&css(".btn").enabled()), 3);
    assert_eq!(app.node(&role("button").name("OK")), app.node(&id("ok")));
    assert_eq!(app.text(&css(".item").nth(3)), "Item 3");
    assert_eq!(app.text(&css(".item").last()), "Item 19");
    assert_eq!(app.count(&text_contains("Item 1")), 11);
    assert_eq!(app.node(&text("OK")), app.node(&css("#ok > text")));
    // chained: inside the row only
    assert_eq!(app.count(&css(".row").find(text_contains("O"))), 2);
    assert_eq!(app.count(&text("Under").within(css("#list"))), 0);
    assert_eq!(app.count(&css(".btn").has_text("Und")), 1);
    assert_eq!(css(".row").nth(1).find(role("button").name("OK")).to_string(), r#"css(".row").nth(1) >> role("button").name("OK")"#);
}

#[test]
fn a_locator_is_resolved_again_after_the_tree_changes() {
    let mut app = app();
    let items = css("#list > text");
    assert_eq!(app.count(&items), 20);
    let list = app.node(&id("list"));
    app.ui.add_text(list, "Item 20", "height: 20").unwrap();
    app.frame();
    assert_eq!(app.count(&items), 21);
    assert_eq!(app.text(&items.clone().last()), "Item 20");
}

#[test]
fn not_one_element_is_a_clear_failure() {
    let app = app();
    let msg = failure(|| _ = app.node(&css(".nothing")));
    assert!(msg.contains("css(\".nothing\"): found nothing") && msg.contains("#root"), "{msg}");
    let msg = failure(|| _ = app.node(&css(".btn")));
    assert!(msg.contains("found 4 elements, want one") && msg.contains("#off"), "{msg}");
}

// ---- pointer -------------------------------------------------------------------------

#[test]
fn clicks_send_the_actions_of_the_element() {
    let mut app = app();
    assert_eq!(app.click(id("ok")).names(), ["ok.press/press", "ok/click"]);
    app.expect_action("ok");
    // a second click at once on the same spot is not a double-click
    assert!(!app.click(id("ok")).has("ok.twice"));
    assert!(app.double_click(id("ok")).has("ok.twice"));
    let a = app.right_click(id("ok"));
    assert_eq!(a.expect_event("ok.press", "press").button, PointerButton::Secondary);
    let a = app.click_with(id("ok"), PointerButton::Primary, Modifiers { shift: true, ..Modifiers::default() });
    assert!(a.expect("ok").mods.shift);
    assert_eq!(app.take_log().len(), 12);
}

#[test]
fn a_user_cannot_click_disabled_hidden_or_covered_elements() {
    let mut app = app();
    let msg = failure(|| _ = app.click(id("off")));
    assert!(msg.contains("click id(\"off\"): the element is disabled") && msg.contains("> ") && msg.contains("#off"), "{msg}");
    let msg = failure(|| _ = app.click(id("ghost")));
    assert!(msg.contains("hidden: display: none on box #ghost"), "{msg}");
    let msg = failure(|| _ = app.click(id("under")));
    assert!(msg.contains("hits box #cover"), "{msg}");
    // a point is not checked
    let c = app.center(&id("cover"));
    assert!(app.click(c).has("cover"));
}

#[test]
fn hover_changes_the_computed_style() {
    let mut app = app();
    app.expect(id("ok")).computed("background-color", "#383b42");
    app.hover(id("ok"));
    app.expect(id("ok")).computed("background-color", "#556677").computed("padding", "2 10");
    assert_eq!(app.computed(&id("ok"), "color"), Value::Color(0xFFE0_E0E0), "inherited");
    let msg = failure(|| _ = app.expect(id("ok")).computed("background-color", "red"));
    assert!(msg.contains("background-color is #556677ff, want #ff0000ff"), "{msg}");
}

#[test]
fn offsets_drags_and_the_wheel() {
    let mut app = app();
    let r = app.rect(&id("handle"));
    let a = app.drag_by(id("handle").offset(5.0, 5.0), 30.0, 0.0);
    assert_eq!(a.names().first().map(String::as_str), Some("handle.drag/drag-start"));
    let end = a.expect_event("handle.drag", "drag-end");
    assert_eq!((end.x, end.dx), (r.x + 35.0, 30.0));
    // the wheel scrolls the list under the pointer
    let list = app.node(&id("list"));
    app.wheel(id("list"), 0.0, 40.0);
    assert_eq!(app.ui.scroll_offset(list), (0.0, 40.0));
}

#[test]
fn elements_out_of_view_are_scrolled_into_view() {
    let mut app = app();
    assert!(!app.is_visible(&text("Item 15")));
    app.expect(text("Item 15")).hidden();
    assert!(app.click(text("Item 15")).has("item.15"));
    app.expect(text("Item 15")).visible();
    let list = app.node(&id("list"));
    assert!(app.ui.scroll_offset(list).1 > 0.0);
}

// ---- keyboard and widgets ------------------------------------------------------------

#[test]
fn fill_type_and_keys() {
    let mut app = app();
    app.fill(id("name"), "Cube");
    app.expect(id("name")).value("Cube").focused();
    app.type_text(" 2");
    app.expect(id("name")).value("Cube 2");
    app.press("Ctrl+a");
    app.press("Backspace");
    app.expect(id("name")).value("");
    // a number-field: click to type, Enter to take it
    app.fill(id("count"), "5");
    let a = app.press("Enter");
    a.expect_event("count", "change");
    app.expect(id("count")).value("5");
    // Tab moves the focus on
    app.focus(&id("name"));
    app.tab();
    app.expect(id("snap")).focused();
    app.key(Key::Char(' '));
    app.expect(id("snap")).checked();
    app.shift_tab();
    app.expect(id("name")).focused();
}

#[test]
fn menus_open_and_choose() {
    let mut app = app();
    app.expect(role("menuitem").name_contains("Save")).hidden();
    app.click(role("menuitem").name("File"));
    app.expect(role("menuitem").name("Save Ctrl+S")).visible().enabled();
    app.expect(role("menuitem").name("Off")).disabled();
    app.click(role("menuitem").name_contains("Save"));
    app.expect_action("file.save");
    app.expect(role("menuitem").name_contains("Save")).hidden();
    // the shortcut does the same
    app.press("Ctrl+S").expect("file.save");
    app.click(css("#snap"));
    app.expect(css("#snap")).checked().accessible("checkbox", "Snap");
    app.expect_action("snap");
}

// ---- waiting -------------------------------------------------------------------------

#[test]
fn wait_for_and_settle_move_the_fake_clock() {
    let mut app = app();
    let toast = id("toast");
    app.ui.add_class(app.node(&toast), "out").unwrap();
    let took = app.wait_for(|a| a.computed(&toast, "opacity") == Value::Float(0.0));
    assert!((0.15..0.3).contains(&took), "{took}");
    // settle: until the transition back has ended
    app.ui.remove_class(app.node(&toast), "out").unwrap();
    let took = app.settle();
    assert!((0.15..0.3).contains(&took), "{took}");
    app.expect(&toast).visible().text("Saved");
    assert_eq!(app.settle(), 0.0, "nothing moves");
    app.set_timeout(0.1);
    let msg = failure(|| _ = app.wait_for_count(&css(".toast"), 2));
    assert!(msg.contains("wait_for css(\".toast\") to find 2: not true after 0.1"), "{msg}");
}

#[test]
fn a_tooltip_shows_after_settle() {
    let mut app = TestApp::markup(r#"<box style="padding: 20"><button id="b" tooltip="Help text" style="width: 50; height: 20"/></box>"#, SIZE);
    app.hover(id("b"));
    app.expect(role("tooltip")).hidden();
    let took = app.settle();
    assert!(took >= rf_widgets::TOOLTIP_DELAY, "{took}");
    app.expect(role("tooltip")).visible().text("Help text");
}

#[test]
fn wait_for_an_image_that_loads_on_another_thread() {
    let mut app = TestApp::markup(r#"<box><image id="pic" src="pic" style="width: 20; height: 20"/></box>"#, SIZE);
    let path = scratch("pic.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    renderfi::Surface::new(4, 3).save(&path).unwrap();
    app.ui.load_image_file_async("pic", &path);
    app.wait_for(|a| a.ui.image_size("pic").is_some());
    assert_eq!(app.ui.image_size("pic"), Some((4, 3)));
}

// ---- pictures and goldens ------------------------------------------------------------

#[test]
fn screenshots_compare_with_hash_goldens() {
    let mut app = app();
    let golden = Golden::new(scratch("golden"), scratch("out"));
    let s = app.screenshot_of(&id("ok"));
    let r = app.rect(&id("ok"));
    assert_eq!((s.width() as f32, s.height() as f32), (r.width.round(), r.height.round()));
    // store a golden by hand (RF_BLESS would do the same), then compare
    std::fs::create_dir_all(scratch("golden")).unwrap();
    std::fs::write(scratch("golden/ok.hash"), format!("{:016x}\n", s.hash())).unwrap();
    app.expect_golden_of(&id("ok"), &golden, "ok");
    app.hover(id("ok"));
    let msg = failure(|| app.expect_golden_of(&id("ok"), &golden, "ok"));
    assert!(msg.contains("golden ok: hash: the pixels changed") && msg.contains("RF_BLESS"), "{msg}");
    assert!(scratch("out/ok.png").exists());
    let msg = failure(|| golden.check("missing").text("txt", "x").finish());
    assert!(msg.contains("txt: differs from line 1"), "{msg}");
}

// ---- accessibility and replay ---------------------------------------------------------

#[test]
fn the_accessibility_tree_can_be_checked() {
    let app = TestApp::markup(r#"<box style="padding: 4"><checkbox id="c" checked>Snap</checkbox></box>"#, (200.0, 100.0));
    app.expect_accessibility("group [0 0 200x100]\n  checkbox \"Snap\" [4 4 50.46875x20] checked (click)\n");
    let msg = failure(|| app.expect_accessibility("group [0 0 200x100]\n  checkbox \"Snap\" unchecked\n"));
    assert!(msg.contains("differs from line 2"), "{msg}");
}

#[test]
fn a_recorded_script_replays() {
    let mut live = app();
    let mut rec = Recorder::new();
    let (x, y) = live.center(&id("ok"));
    for e in [
        renderfi::Input::PointerMove { x, y },
        renderfi::Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() },
        renderfi::Input::PointerUp { x, y, button: PointerButton::Primary },
    ] {
        rec.record(live.now(), &e);
        live.send(e);
        live.advance(0.05);
    }
    let script = rec.script();
    assert!(script.starts_with(&format!("move {x} {y}\nwait 0.050\ndown {x} {y} primary\n")), "{script}");
    let mut replayed = app();
    assert_eq!(replayed.replay(&script).names(), ["ok.press/press", "ok/click"]);
}
