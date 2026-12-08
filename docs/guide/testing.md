# Testing your app

`rf-testkit` drives a renderfi app in tests the way a user drives it: it finds elements, clicks, types, drags, waits, and checks what the user would see. It is like Playwright, for renderfi.

Everything runs headless. No window opens, nothing touches the desktop, the mouse or the clipboard. Input events go straight to the `Ui`, the clock is fake, and pictures come from the CPU renderer, which gives the same pixels on every machine. Input that goes straight to the `Ui` skips the window's event path of the app: test the app's own loop as well, as [Through the window's event path](#through-the-windows-event-path) shows. A test of a whole form runs in a few milliseconds. Pictures need the CPU renderer, which is off in a default build: rf-testkit turns it on (its default feature `cpu-renderer`), so a crate that has rf-testkit in its `[dev-dependencies]` gets it in its tests.

```toml
[dev-dependencies]
rf-testkit = { path = "path/to/renderfi/crates/rf-testkit" }
```

## A first test

`TestApp::markup` loads markup with the widgets of `rf-widgets` into a window of a fixed size. Each action sends the events a user would make and then a frame, so the tree is always laid out.

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#first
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
```

The names in `on-click` and `on-change` come back as actions (see [the actions model](markup.md)). `expect_action` checks the actions of the last step; each action method also returns them.

## Finding elements

A **locator** says how to find elements. It is only a description: it finds its elements again each time it is used, so the same locator still works after a popup opens or a list scrolls and makes new rows.

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#locators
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
```

| locator | finds |
|---|---|
| `css(".row > text")` | nodes that match a selector list (the same matching as stylesheets, `:hover` and `:checked` included) |
| `role("button").name("Save")` | nodes by accessibility role and name, as `Ui::dump_accessibility` shows them; `name_contains` for a part |
| `text("Save")`, `text_contains("Sav")` | text nodes (and widget labels) by their translated text: as shown, or as written before `text-transform` (like Playwright's `getByText`) |
| `id("save")` | nodes by `id` |
| `node(n)` | one node you already have |

Narrow them down with `.nth(i)`, `.first()`, `.last()`, `.visible()`, `.enabled()`, `.has_text("...")`, and nest them with `outer.find(inner)` or `inner.within(outer)`. `.offset(x, y)` aims at a point from the element's top left corner instead of its centre.

When a locator must find one element (all actions and most checks), finding none or several fails and lists what there is.

## Actions

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#actions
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
```

- Pointer: `click`, `double_click`, `right_click`, `click_with(target, button, mods)`, `hover`, `mouse_down`, `mouse_up`, `move_to`, `drag(from, to)`, `drag_steps(from, to, steps)`, `drag_by(target, dx, dy)`, the same with a finger: `touch_drag_steps(from, to, steps)` and `touch_drag_by(target, dx, dy)`, `wheel(target, dx, dy)`, `leave`, and `drop_data(target, mime, bytes)` for a drop from another app.
- Keyboard: `press("Ctrl+Shift+Z")`, `key(Key::F(2))`, `key_with`, `key_down`, `key_up`, `type_text`, `fill(target, text)` (click, select all, replace), `focus`, `tab`, `shift_tab`, and `hold(mods)` for modifier keys held during pointer actions.
- Raw events: `send(Input::...)`.

A target is a locator or a point. Before an action on a locator, the test checks what a user would see: the element must be shown, not disabled (for clicks), and the point must hit it, not something on top of it. An element scrolled out of view is scrolled into view first. When a check fails, the message says why and shows the tree around the element, marked with `>`:

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#failure
    // click id("off"): the element is disabled
    //   box [0 0 200x100]
    // >   box #off [0 0 50x20] disabled
```

Two clicks on the same spot in a row are a double-click only with `double_click`: `click` moves the clock past the double-click time when it needs to.

## Waiting

The clock only moves when the test moves it. `advance(seconds)` and `tick()` (one frame, 1/60 s) move it by hand; `wait_for` moves it frame by frame until a condition is true, and `settle` until nothing changes any more: no transition runs, no image loads, no tooltip waits. Image decoding runs on real threads; while it runs, the waits give it real time and keep the clock still.

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#waiting
    app.ui.set(app.node(&toast), "opacity", 0.0).unwrap(); // starts a 300 ms fade
    let took = app.wait_for(|app| app.computed(&toast, "opacity") == 0.0.into());
    assert!(took >= 0.3); // seconds on the fake clock; no real waiting
    app.ui.set(app.node(&toast), "opacity", 1.0).unwrap();
    app.settle(); // runs until nothing moves any more
```

`wait_for_visible`, `wait_for_hidden` and `wait_for_count` wait for a locator. All waits fail after 5 seconds on the clock (`set_timeout` changes it) and show the tree.

## Checks

`expect(locator)` checks the state now and chains:

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#assertions
    let send = css(".btn");
    app.expect(&send).visible().enabled().text("Send").computed("background-color", "#383b42");
    app.hover(&send);
    app.expect(&send).computed("background-color", "#454953");
    app.expect(css("checkbox")).count(1).unchecked().accessible("checkbox", "I agree");
    app.expect(role("button").name("Delete")).hidden(); // there is none
    app.expect_no_problems(); // no CSS warnings, no failed changes
```

| check | passes when |
|---|---|
| `text(s)`, `text_contains(s)` | the text (trimmed) is or contains `s`: as shown, or as written before `text-transform` |
| `visible()`, `hidden()` | a user can see it (shown, size not 0, not clipped or scrolled away); `hidden` also passes when nothing is found. Like in browser tools, `opacity: 0` still counts as visible |
| `enabled()`, `disabled()` | not disabled itself or by a parent |
| `checked()`, `unchecked()` | checkboxes, toggles, checkable menu items |
| `value(s)` | a field's text, a slider's or number field's shown value |
| `count(n)` | the locator finds `n` elements |
| `computed(prop, value)` | the value of a CSS property after the stylesheets (`Ui::computed`), compared as typed values: `"#383b42"` matches `#383b42ff` |
| `focused()` | it, or a node inside it, has the focus |
| `accessible(role, name)` | its accessibility role and name |

`expect_accessibility(text)` compares the whole accessibility tree, `expect_no_problems()` fails on CSS warnings and failed changes. The getters behind the checks are public too: `text`, `value`, `count`, `computed`, `rect`, `center`, `is_visible`, `access`.

## Screenshots and goldens

`screenshot()` renders the window, `screenshot_of(locator)` cuts out one element, `save_screenshot(path)` writes the window (the format comes from the extension). A `Golden` is a directory of stored results and a directory for the actual output of failed tests. Goldens are text and a hash, never pictures: no PNG goes into the repository.

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#goldens
    let golden = Golden::new(golden_dir, out_dir); // stored files, and where failures go
    app.expect_golden(&golden, "form-exact"); // form-exact.txt (the tree) and .hash (the pixels)
    app.expect_golden_of(&css("checkbox"), &golden, "agree"); // agree.hash (the pixels of one element)
```

The tree is `Ui::dump_tree`: one line per node with its type, id, classes, box and properties. The elements inside an inline `<svg>` are not nodes, but they have lines too, under the svg node, marked with `~` (`~ circle .pupil [24 27 3x3]`): their tag, id, classes and box in page coordinates. See [drawing](drawing.md#svg).

On a difference the test fails, and the actual picture goes to the out directory (`out`, which is not in git) as `<name>.png`: look at it there. Run the tests with `RF_BLESS=1` to store the new output as the golden, after you looked at the difference. `golden.check(name).text(ext, s).hash(&surface).finish()` combines the outputs; the modeler golden tests in `crates/renderfi/tests/golden.rs` use it.

## Text contrast

`rf_testkit::low_contrast(&mut app.ui, Contrast::default())` lists every drawn text that is hard to read. It reads the display list of the last update: for each run of glyphs, the glyph color and the color behind its middle (every box drawn before it at that point, blended in order). It compares them with the contrast ratio of WCAG 2 and returns the ones under the minimum, with the text node there (or "text of a native widget") and the two colors. `Contrast::default()` asks for 4.5:1, and 3:1 for text of 24 pixels and more. Faded text (alpha under 0.6, as on a disabled control) and text under an opaque box drawn later (a dialog) are not checked. Call it after you bring the UI into a state: a hover, a press, the focus, an open popup. The skins test `every_text_is_readable_in_every_skin_and_state` (`crates/rf-widgets/tests/skins.rs`) does this for every control of the gallery.

**Native widgets.** `rf_testkit::check_native_widgets(&make, &cases)` runs every native widget type of a `Ui` through the rules the engine has for all widgets: the screen reader's name, Tab, the focus ring, `disabled`, `user-select`, copy, the cursor. It returns one text per broken rule. A crate with a native widget has this test: see [The checklist](native-widgets.md#the-checklist).

## Your app's own loop

A real app has more than the widgets: a dock, a timeline, and its own logic. Put them in a type that implements `Driver`, the parts of an app loop between input and the screen. Every method has a default; `handle` gets every action no part took, like your app's `match action.name`.

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#driver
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
```

`Widgets` and `Dock` are drivers already, and two drivers make one as a tuple: `TestApp<(Widgets, Dock)>`. The modeler's driver (`apps/modeler/tests/app/mod.rs`) adds the timeline; `apps/modeler/tests/smoke.rs` uses it to open a menu, type into a number field and drag a panel tab.

## Through the window's event path

`TestApp` and `Ui::input` give input to the UI and the actions to your code. A real app gets its input as platform events, through rf-app's `AppWindow` and the app's own loop. Some input comes only by that path: on iOS the system types into a field with an autofill name itself, and each key comes as `Event::Autofill`; a paste comes when the clipboard answers; a drag can end outside the window. A port shipped with a Continue button that stayed grey on an iPhone: its loop dropped the actions of that path, and its tests, which called the UI directly, could not see it.

So test each screen of an app the way it runs, too: the app's state and actions in a `WindowUi`, in an `AppWindow` on the headless platform, with the loop of the app's `main`, and input as platform events (`Platform::inject`). Nothing opens: the headless platform has a virtual display.

The UI and the app in one type, so the app takes its actions whatever path the input came by:

```rust
// from: crates/rf-app/tests/port_loop.rs#stage
/// The port's state and its actions: what the React component's handlers did.
#[derive(Default)]
struct SignIn {
    sent: Vec<String>,
}

impl SignIn {
    /// True: the action was the app's.
    fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        match &*a.name {
            "signin.typed" => {
                let email = ui.data("email").and_then(Value::as_str).unwrap_or("").to_string();
                ui.set_data("complete", email.contains('@') && email.contains('.'));
            }
            "signin.next" => self.sent.push(ui.data("email").and_then(Value::as_str).unwrap_or("").to_string()),
            _ => return false,
        }
        true
    }
}

/// The UI and the app in one: the window gives every input to `input`,
/// and the app takes its actions there, whatever path the input came by
/// (a key, a tap, a paste, the system's autofill).
struct Stage {
    ui: Ui,
    app: SignIn,
}

impl WindowUi for Stage {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        let actions = self.ui.input(input);
        actions.into_iter().filter(|a| !self.app.action(&mut self.ui, a)).collect()
    }
}
```

The window on the headless platform, and the turns of the loop:

```rust
// from: crates/rf-app/tests/port_loop.rs#open
    /// The same window as the app opens, on the headless platform: a
    /// virtual display (a frame every 8 ms) and a phone's size and scale.
    fn open() -> Phone {
        let mut ui = Ui::with_threads(1);
        ui.set_data("email", "");
        ui.set_data("complete", false);
        let root = ui.load_markup(MARKUP).unwrap();
        ui.set_root(root).unwrap();
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(FRAME);
        let desc = pf::WindowDesc { width: 393, height: 852, ..Default::default() };
        let options = AppOptions { render_thread: false, ..AppOptions::default() };
        let win = AppWindow::open_with(&mut platform, &desc, Stage { ui, app: SignIn::default() }, None, &options).unwrap();
        platform.inject(pf::Event::Resized { window: win.id(), width: 393, height: 852, scale: 3.0 });
        let mut phone = Phone { platform, win };
        phone.turns(3);
        phone
    }

    /// Turns of the app's loop, as its `main` runs them: the events of the
    /// platform to the window, then a draw, then the next display frame.
    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            for event in self.platform.wait_events(Some(Duration::ZERO)) {
                self.win.event(&event);
            }
            self.win.draw();
            self.platform.advance_clock(FRAME);
        }
    }
```

Input as the platform gives it: a tap is two `PointerButton` events at the element's place on the screen, and the system's autofill is `Event::Autofill` with the field's whole text:

```rust
// from: crates/rf-app/tests/port_loop.rs#tap
    /// A finger on the middle of an element: the platform's events, not `Ui::input`.
    fn tap(&mut self, id: &str) {
        let node = self.win.ui.ui.find(id).unwrap();
        let r = self.win.ui.ui.screen_rect(node).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let window = self.win.id();
        let mods = pf::Modifiers::default();
        self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: true, mods });
        self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed: false, mods });
        self.turns(2);
    }
```

```rust
// from: crates/rf-app/tests/port_loop.rs#autofill
    // On iOS the system's own field takes the keys of a field with an
    // autofill name: each key comes as the field's whole text.
    let window = phone.win.id();
    let field = phone.win.ui.ui.find("email").unwrap().0;
    let address = "ada@example.org";
    for i in 1..=address.len() {
        phone.platform.inject(pf::Event::Autofill { window, field, text: address[..i].into(), selection: Some((i, i)) });
        phone.turns(1);
    }
    assert!(phone.continue_on(), "Continue stays grey");
```

The other platform events (`Key`, `Text`, `Pointer` with touch, `Wheel`, `Clipboard`, `Lifecycle`) are injected the same way. `crates/rf-app/tests/autofill.rs` checks what the window tells the system in return (`Window::autofill_log`).

## Recording a test

`rf_testkit::Recorder` writes the input of a live app as a script, one event per line. The modeler records when started with `RF_RECORD=file`: `RF_RECORD=out/session.txt cargo run --release -p modeler`. A test plays the script back:

```rust
// from: crates/rf-testkit/tests/guide_testing.rs#replay
    let script = "move 50 37\ndown 50 37 primary\nup 50 37 primary\nwait 0.5\n";
    let mut app = TestApp::markup(FORM, (400.0, 200.0));
    app.replay(script).expect("agree");
    app.expect(id("agree")).checked();
```

The script has positions, not locators: it is a quick start for a test, best turned into locators by hand once it works.

## Web probes: the gaps that ports found

A port of a web app finds places where renderfi lays out a page in another way than Chromium. The port reduces each one to a small page, a probe. renderfi keeps these probes as a test, so that a later change that breaks one again fails in renderfi's own tests, not only in the port.

- The pages are in `crates/renderfi/tests/web_probes/`, one `.rfml` file each, with the HTML preset. A comment in the file says what Chromium gives.
- The table `PROBES` in `crates/renderfi/tests/web_probes.rs` has one entry per page: the file, the window size and the checks. A check is one line of text, like `#a w = 186`, `#b x = #a right`, `.ring screen = 8 8 184 184`, `top 80 60 = #pic`, `hit 150 50 = .scrim` (the node a press reaches), `pixel 118 15 = 0xffffff` (the color of a pixel of the CPU picture, for what only shows in paint) or `no warnings`. The top of the file lists them all.
- A number from Chromium goes in a check only when it does not depend on the font. The test uses renderfi's own fonts, so a width that comes from the words is a relation: "the same width as the div", "as many lines as the other paragraph".
- A probe whose gap is still open in renderfi is marked `.open("gap 77")`. Its differences are printed but do not fail the test. When it passes, the test says so: remove the mark then.
- All probes run in one process, in less than a second: `cargo test --release -p renderfi --test web_probes -- --nocapture`. `RF_PROBE=<part of a file name>` runs one probe and prints its tree.

To add a probe: copy the port's page into the folder, give it a name that says what it tests, take out the app's names, fonts and texts, give the boxes ids, and add one line to `PROBES`.
