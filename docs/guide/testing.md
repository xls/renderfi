# Testing your app

renderfi has two test drivers. Both run headless. No window opens. Nothing touches the desktop, the mouse or the clipboard. The clock is fake. Pictures come from the CPU renderer, which gives the same pixels on every machine.

| driver | what it runs | use it for |
|---|---|---|
| `rf_app::testing::AppDriver` | the app as `main` runs it: its `WindowUi` in an `AppWindow` on the headless platform, with the events of a phone or a desktop | **an app**. This is the default. Bugs between the system and the `Ui` show here: autofill, paste, the keyboard on the screen, the safe area, touch, the app's life, background work |
| `rf_testkit::TestApp` | a `Ui` alone. Input goes straight to it | markup, widgets and components. A test of a whole form takes a few milliseconds |

`TestApp` skips `AppWindow::event`. When a bug is in that path, a test with `TestApp` passes and the phone fails. Some examples:

- an action that only the window makes: an iOS key from the system's own text field, or a paste from the clipboard;
- a pan that a scroller does not take from a finger;
- a field that moves twice for the keyboard.
 Test an app with `AppDriver`.

```toml
[dev-dependencies]
rf-app = { path = "path/to/renderfi/crates/rf-app", features = ["test-driver", "cpu-renderer"] }
rf-testkit = { path = "path/to/renderfi/crates/rf-testkit" }
```

Pictures need the CPU renderer. A default build does not have it. rf-testkit turns it on (its default feature `cpu-renderer`). rf-app's feature of the same name gives it to the app's window.

## Test the app as a phone runs it

`AppDriver::open(device, make)` opens the app on a device. `make` builds what the window shows, as the app's `main` does. It gets the platform, for the waker. Then the test taps, types and waits as a person does:

```rust
// from: crates/rf-app/tests/guide_driver.rs#phone
const SIGN_IN: &str = r#"<link rel="preset" href="html">
<form on-submit="signin.send">
  <input id="email" type="email" autocomplete="username" text={bind email}>
  <button id="go">Continue</button>
</form>"#;

/// What the app's `main` builds: the UI (and its waker, assets, state).
fn sign_in(_platform: &mut rf_platform::Platform) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_data("email", "");
    let root = ui.load_markup(SIGN_IN).unwrap();
    ui.set_root(root).unwrap();
    ui
}

#[test]
fn the_email_step_on_an_iphone() {
    // an iPhone: 393 x 852 at 3x, the safe area, touch, the keyboard on the screen
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    phone.tap(id("email"));
    assert!(phone.keyboard_shown());
    // iOS sends each key from its own hidden field, as Event::Autofill
    phone.type_text("ada@example.com");
    assert_eq!(phone.ui().data("email").and_then(|v| v.as_str().map(str::to_string)).as_deref(), Some("ada@example.com"));
    phone.tap(id("go"));
    // what AppWindow::event returned: what the app's loop must handle
    phone.expect_action("signin.send");
}
```

The devices:

| device | window | what else |
|---|---|---|
| `Device::iphone()` | 393 x 852 at scale 3, 120 Hz | The safe area of the Dynamic Island and the home bar. Touch. A keyboard of 336 points that slides in. The keys of a field that the system can fill in come as `Event::Autofill` from the system's hidden text field, as on iOS. The rubber band. |
| `Device::android()` | 412 x 915 at scale 2.625, 60 Hz | The status bar and the gesture bar. Touch. A keyboard of 296 dp. The keyboard composes each word (`ImePreedit`, then `Text`). |
| `Device::desktop()` | 1024 x 768 at scale 1, 60 Hz | A mouse and a hardware keyboard. |

`.with_size(w, h)` changes the size. The fields of `Device` are public, for a device of your own.

What a test can do:

- **Touch and the mouse.** `tap` uses a finger on a touch device, else the mouse. Also `click`, `long_press(target, seconds)` and `wheel`. `pan(target, (dx, dy), seconds)` moves the finger every display frame, rests, then lifts: no fling. `flick(target, (dx, dy), speed)` lifts the finger while it moves: a fling. A target is a locator of rf-testkit (`id`, `css`, `role`, `text`) or a point. The checks of `TestApp` run first: the element is shown, enabled and not covered.
- **Keys.** `type_text` sends keys as the device does. `press("Ctrl+A")` presses a key. `autofill(&field, text)` is the system that fills a field in: a saved login, a code from a message. `paste(text)` goes through the window's clipboard. That clipboard is the pretend one of the headless platform.
- **The window.** While a field is edited, the keyboard on the screen is up (`keyboard_shown`, `env(keyboard-inset-*)`). Then it goes. Also `set_safe_area`, `resize`, `to_background` and `to_foreground` (`env.visible`), `set_online(false)` (`env.online`), `set_window_focus` (`env.focused`).
- **The app's loop.** `on_turn(|app, platform| ...)` is what `main` does in each turn after the events, for example to take the answers of workers. `on_action(|app, action| ...)` is what `main` does with an action that `AppWindow::event` returned. `actions()` and `expect_action(name)` show those actions. So a test also sees what a loop that forgot them lost.
- **Reading.** `ui()`, `app()`, `node(&loc)`, `count`, `is_visible`, `rect` (on the screen), `field_text`, and all of the `Ui`.

## Waiting on the test clock

One test clock drives the display, the UI clock, the frame clock, the date (`rf_util::time::unix_time`) and the app's background work. Nothing sleeps. The loop turns for the same reasons as a real loop: an event, the end of its timeout, a call of its waker.

- `run(seconds)` and `run_frames(n)` move the clock.
- `wait_until(cond, budget)` moves the clock step by step until `cond` is true. A step is a display frame, a background job that is due, or the loop's timeout. It returns how long that took on the clock. After `budget` on the clock it fails and says what was still busy.
- `settle(budget)` waits until nothing moves: no animation, no picture or file that loads, no background work, no timer of the loop. It is strict.
- `settle_within(horizon, budget)` is the same, but it leaves out timers of the loop that are further away than `horizon`. Use it for an app with a timer that always waits, for example a clock on the screen that ticks each second, or a poll of a server. `settle` never ends for such an app. Pick a horizon shorter than the timer's period and longer than the short waits of the UI (a tooltip, a long press): 0.5 s for a timer of a second. `busy()` and `busy_within(horizon)` say what still moves.

**Background work runs on the test clock.** The test's thread gives work to worker threads. While a driver lives, that work waits on the test clock (`rf_util::background::Hold`). At its time, it runs on the test's own thread. This is true for rf-net's requests, `rf_util::promise::spawn_blocking`, renderfi's loads over HTTP and rf-store's saves. `set_latency(d)` sets how long each job takes. The default latency is 0: a held job runs at the next poll of the loop, so its pending state does not show. A test that checks a pending state (a spinner, a grey button) calls `set_latency` first:

```rust
// from: crates/rf-app/tests/guide_driver.rs#pending
    // the default latency is 0: held work runs at the next poll of the loop
    let mut fast = spawn_blocking(&CancelToken::new(), |_| 42);
    phone.run_frames(1);
    assert_eq!(fast.try_take(), Some(Ok(42))); // done: its pending state was never seen
    // to see a pending state (a spinner, a grey button), give the work a time first
    phone.set_latency(Duration::from_millis(300));
    let mut slow = spawn_blocking(&CancelToken::new(), |_| 42);
    phone.run(0.2);
    assert!(slow.try_take().is_none()); // still pending at 0.2 s
    phone.run(0.1);
    assert_eq!(slow.try_take(), Some(Ok(42)));
```

So a test never reads a value before its fetch came, or a file before its save. It gives the same result on a fast machine and under load. Work that an app starts with `std::thread::spawn` is not held. Give it to a pool or to `spawn_blocking`.

```rust
// from: crates/rf-app/tests/guide_driver.rs#clock
/// The app: a value that comes over rf-net after a tap.
struct Scores {
    ui: Ui,
    client: rf_net::Client,
    exec: rf_net::UiExecutor<String>,
}

impl WindowUi for Scores {
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

#[test]
fn the_score_comes_after_its_request() {
    let server = rf_net::MockTransport::new();
    server.on("GET", "/score", |_| rf_net::MockResponse::text("42"));
    let mut phone = AppDriver::open(Device::android(), |platform| {
        let waker = platform.waker();
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="flex-direction: column"><box id="load" on-click="load" style="height: 48"/><text>{score}</text></box>"#).unwrap();
        ui.set_root(root).unwrap();
        Scores { ui, client: rf_net::Client::with_transport(server.clone()), exec: rf_net::UiExecutor::new(move || waker.wake()) }
    });
    // what the app's loop does with an action, and in every turn
    phone.on_action(|app, a| {
        if &*a.name == "load" {
            let fetch = app.client.get("https://example.com/score");
            app.exec.spawn(async move { fetch.await.map(|r| r.text()).unwrap_or_default() });
        }
    });
    phone.on_turn(|app, _platform| {
        for score in app.exec.run() {
            app.ui.set_data("score", score);
        }
    });
    phone.set_latency(Duration::from_millis(300)); // each request takes 300 ms on the test clock
    phone.tap(id("load"));
    assert_eq!(phone.ui().data("score"), None); // not yet: no race, the request waits for the clock
    phone.wait_until(|p| p.ui().data("score").is_some(), Duration::from_secs(2));
    phone.settle(Duration::from_secs(2)); // nothing moves, loads or waits any more
}
```

Picture decodes still run on real threads. While one runs, the waits keep the clock still and give it real time. `Background::Threads` (`AppDriver::open_with`) lets the work run on threads, for a test of the threads themselves. Use one driver per test thread.

`RF_DRIVER_LOG=1` prints why the loop turns: the events, a wake-up, a timer.

## Pictures that are the same in every run

`still(&Still)` gives a picture that is the same at any time of a run. `save_still(path, &Still)` writes it as a PNG. `Still` is the one option for this:

- `date`: the date on the screen, in seconds since 1970.
- `animations`: finished (`Animations::Finished`) or at a time (`Animations::At(seconds)`).
- `loaded`: wait for every picture decode and every font and file.

Use it to compare with the browser and for goldens.

```rust
// from: crates/rf-app/tests/guide_driver.rs#still
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    // the same date, animations and loads in every run; the browser's shot uses the same date
    let still = Still { date: 1_748_857_260, animations: Animations::Finished, loaded: true };
    let picture = phone.save_still(dir.join("sign-in.png"), &still);
    assert_eq!((picture.width, picture.height), (393 * 3, 852 * 3));
```

## Widgets and markup alone: TestApp

`rf-testkit`'s `TestApp` drives a `Ui` the way a user drives it. It finds elements, clicks, types, drags, waits, and checks what the user sees. It is like Playwright, for renderfi. Input events go straight to the `Ui`.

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

To test the loop itself, as `main` runs it on a phone or a desktop, use `AppDriver`: see [Test the app as a phone runs it](#test-the-app-as-a-phone-runs-it). Its `on_turn` and `on_action` take the work of the loop. In a `TestApp`, the parts of the loop are a `Driver`.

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
