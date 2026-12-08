# Port a web app again when it changes

A web app changes often, and its port must follow. A port that is made again by hand after each redesign is slow, and it loses the fixes that the port made. This page shows how to port only what changed: a map from the web's files to the port's files, captures of the running web app, and the tool `rf-port`, which turns a capture into RFML and compares two captures.

The work for a new web version is then a short list: the web files that changed, the port files that follow them, and the elements, classes and texts that changed on each screen.

## What the port keeps

Three things, in the port's own repository:

1. **The port map**, `port-map.txt`. It says which port files follow which web files, and which commit of the web app the port follows now.
2. **The captures of that commit**, in a folder `captures/`: for each screen or component, the DOM that the browser rendered (`<name>.html`), its boxes (`<name>.txt`), how it was taken (`<name>.json`) and the picture (`<name>.png`). The text files are small; keep them in git. Keep the picture out of git if your repository has no pictures.
3. **The web's CSS files as they are** (see [Port a web app](../../.claude/skills/port-web-app/SKILL.md)): a change of a web CSS file is a copy, not a port.

A port map:

```text
# The port map: which port files follow which web files (rf-port changes).
web ../web
commit 3f2a9c1
captures captures

src/App.jsx                    ui/app.rfml src/app.rs @app
src/components/TaskItem.jsx    ui/parts/task-item.rfml @tasks
src/**/*.css                   ui/web/app.css
```

- `web` is the web app's folder (a git clone), from the map's folder.
- `commit` is the web commit that the port follows now.
- `captures` is the folder of the captures of that commit.
- Each other line is a web path, then the port files that follow it. `*` is any name and `**` any folders. A word `@name` names a capture of a screen that the web file draws: `captures/name.html`.

## The tools

| tool | what it does |
|---|---|
| `node tools/rf-port/capture.mjs <url> <out>/<name>` | Opens the running web app in headless Chromium and saves an element of the page: its DOM, its boxes, the stylesheets, a picture. It needs Node 22 or later and a Chromium or Chrome; no npm package. |
| `cargo run --release -p rf-port -- rfml <capture.html>` | Turns a capture into RFML of the HTML preset. With `--source` (the JSX or TSX files of the component), text values become bindings, lists `<repeat>`, conditions `<show>` and handlers actions. It writes a report of what it could not map, and what renderfi warns about when it loads the output. |
| `cargo run --release -p rf-port -- diff <old.html> <new.html>` | Compares two captures of the same component: elements added, removed and moved, classes, texts and attributes changed. |
| `cargo run --release -p rf-port -- changes port-map.txt` | Asks git what changed in the web app since the map's commit, and lists the port files and the captures to look at. |

`rf-port --help` lists every option. The commands are the same in PowerShell on Windows.

## Capture a screen or a component

Run the web app (its dev server, with its mock data if it has some), then:

```sh
node tools/rf-port/capture.mjs http://127.0.0.1:5173/ captures/tasks --select main.app
```

- `--select` picks the element to capture: a component's root, or `#root` for the whole page.
- `--size 412x839` and `--scale 1` are the window; use the port's window size and density.
- `--click <css>` presses an element first (a tab, a button that opens a drawer); `--wait <ms>` waits between presses.
- `--storage key=value` puts a key into `localStorage` before the page starts (a theme, a mock switch).
- `--dark`, `--mobile` and `--locale de-DE` set what the page reads from the browser.

The capture holds the page still, so that two captures of the same version are the same: see [Compare pictures without noise](#compare-pictures-without-noise).

## Port a component the first time

`rf-port rfml` reads the capture and the component's source:

```sh
cargo run --release -p rf-port -- rfml captures/tasks.html --source ../web/src/App.jsx --out ui/tasks.rfml
```

For this React component:

```jsx
// from: tools/rf-port/tests/fixtures/tasks/App.jsx#app
import { useState } from "react";
import "./app.css";

function TaskRow({ task, onToggle }) {
  return (
    <li className={task.done ? "task done" : "task"}>
      <label>
        <input type="checkbox" checked={task.done} onChange={() => onToggle(task.id)} />
        <span className="title">{task.title}</span>
      </label>
      {task.due && <small className="due">due {task.due}</small>}
    </li>
  );
}

export default function App() {
  const [tasks, setTasks] = useState([]);
  const [draft, setDraft] = useState("");
  const add = (e) => {
    e.preventDefault();
    setTasks([...tasks, { id: Date.now(), title: draft, done: false }]);
    setDraft("");
  };
  const toggle = (id) => setTasks(tasks.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));
  return (
    <main className="app">
      <header className="head">
        <h1>Tasks</h1>
        <p className="count">{tasks.filter((t) => t.done).length} of {tasks.length} done</p>
      </header>
      <form className="add" onSubmit={add}>
        <input type="text" placeholder="A new task" value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button>Add</button>
      </form>
      {tasks.length === 0 ? (
        <p className="empty">Nothing to do.</p>
      ) : (
        <ul className="tasks">
          {tasks.map((t) => <TaskRow key={t.id} task={t} onToggle={toggle} />)}
        </ul>
      )}
    </main>
  );
}
```

and a capture with three tasks, the output is:

```html
<!-- from: tools/rf-port/tests/fixtures/tasks/expected.rfml#port -->
<link rel="preset" href="html" bindings>
<main class="app">
  <header class="head">
    <h1>Tasks</h1>
    <p class="count">{count(tasks, "done")} of {tasks.length} done</p>
  </header>
  <form class="add" on-submit="add"><input type="text" placeholder="A new task" text={bind draft}><button>Add</button></form>
  <show when={tasks.length === 0}>
    <p class="empty">Nothing to do.</p>
  </show>
  <show when={!(tasks.length === 0)}>
    <ul class="tasks">
      <repeat each={tasks}>
        <li class={item.done ? "task done" : "task"}><label><input type="checkbox" checked={bind item.done}><span class="title">{item.title}</span></label><show when={!!item.due}><small class="due">due {item.due}</small></show></li>
      </repeat>
    </ul>
  </show>
</main>
```

What it did:

- **The structure, the classes and the attributes are the browser's.** The web's CSS applies with no change.
- **The three rows are one row of a `<repeat>`**, because the source has `tasks.map(...)`. The row's names (`t`, and `task` inside `TaskRow`) are `item`.
- **Text values are bindings**: `{item.title}`. `tasks.filter((t) => t.done).length` is `count(tasks, "done")`.
- **Conditions are `<show>`**. The empty state was not in the capture (the list had rows): it is built from the source.
- **The component `TaskRow` is put in place**, with its props replaced by what the use gave.
- **Fields are bound**: `value={draft}` with a handler that only writes it is `text={bind draft}`.
- **Handlers are actions**: `onSubmit={add}` is `on-submit="add"`. The app handles `add` in code.

Only white space that does not show is added: the children of a block are written one a line when they are blocks, or items of a flex or grid box (the capture's box file says each element's `display`). A line of text and inline elements stays as the browser had it.

The report lists what is left to do:

| note | what to do |
|---|---|
| `expression` | JavaScript that renderfi's expressions cannot read (a function of the app, `.map(...).join(...)`). A signal `todo_1` stands in its place: compute the value in code and write it to that signal, or rename the signal. |
| `component` | A component whose file was not given: its captured nodes are kept as they are. Give its file with `--source`, or keep them (icons). |
| `slot` | Nodes that a caller of the component gives (`children`): kept as captured, or a comment where the capture has none. |
| `source` | JSX that the capture does not have (a branch that was false, a list that was empty): built from the source. Check it on a capture that shows it. |
| `style` | A style computed in code: the captured value is kept. |
| `extra` | Captured elements that the JSX does not make (a portal, a script's element): kept as captured. |
| `index` | A list that reads the row's index: give the rows a field with it. |
| renderfi messages | What renderfi does not read when it loads the output: an element, an attribute or a CSS value. Load the web's CSS files with `--css` (the source files, not the capture's `.css`: a browser writes shorthands that use `var()` as empty longhands). |

With `--component task-row`, the output is a `<component>` with the props and actions of the function whose JSX matched the root (see [Make a reusable component in markup](howto-markup-component.md)). Without `--source`, the output is the capture as RFML, and the report names runs of equal elements that look like the rows of a list.

## Port a new web version

1. **List what changed.** Pull the web app, then:

   ```sh
   cargo run --release -p rf-port -- changes port-map.txt
   ```

   It prints the changed web files, under each the port files that follow it, the files that no line of the map names (new files: port them, then add a line), and the captures to take again.

2. **Take each capture again** into `out/`, with the same options as before (the capture's `.json` has them):

   ```sh
   node tools/rf-port/capture.mjs http://127.0.0.1:5173/settings out/settings --select .settings
   ```

3. **Compare the new capture with the last ported one**:

   ```sh
   cargo run --release -p rf-port -- diff captures/settings.html out/settings.html
   ```

   A redesign of a settings page gives:

   ```text
   ~ div.settings > section.group:nth(1) > h2.label.type-head  class +type-head  (and 1 more place like it)
   > div.settings > section.group:nth(2) > div.colours  moved to  div.settings > section.group:nth(1) > div.colours
   - div.settings > section.group:nth(2)  removed (5 elements)
   ~ div.settings > section.group:nth(2) > button.row.row--go  class +row--go
   + div.settings > section.group:nth(2) > button.row.row--go > span.row-sub  added (1 element)
         <span class="row-sub">A person on the team</span>
   ~ div.settings > p.fine.type-line  class +type-line
   + div.settings > section.group:nth(3)  added (5 elements)
         <section class="group"><h2 class="label type-head">Privacy</h2><button class="row row--go"><span class="row-label">Blocked people</span><span class="row-valu...
   2 added, 1 removed, 1 moved, 4 changed
   ```

   Each line is an edit of the port's RFML. The path names each element by its tag and classes, and the port has the web's classes, so the element is easy to find. `+` is an element to add (with its RFML as captured), `-` one to remove, `>` one to move, `~` a change of its classes, text or attributes. The path of a removed element counts the elements of the old capture; the other paths count the new one's. The same change in several rows of a list is one line. Rows of a list that only got more or fewer (data, not design) are compared by their first row. Changes of a text that are only digits (a count, a clock) are left out; `--numbers` shows them.

4. **Make the edits.** For an added element that holds values or lists, run `rf-port rfml` on the new capture with `--select` on that element and the changed source: its output has the bindings.

5. **Copy the changed CSS files** (the map's CSS lines).

6. **Port the changed logic.** `git diff <commit> -- <file>` in the web app shows the new state, effects and handlers of each changed component file.

7. **Compare again** with the browser: the pictures and the boxes of each screen (the next section).

8. **Move the port to the new version.** Copy the new captures from `out/` to `captures/`, then write the new commit into the map:

   ```sh
   cargo run --release -p rf-port -- changes port-map.txt --to 94e598a --write
   ```

## Compare pictures without noise

Two pictures of the same screen differ for reasons that are not a difference of the port. Remove them on both sides before you look for real ones.

| noise | in the browser (capture.mjs does it) | in the port |
|---|---|---|
| an animation caught in the middle | `prefers-reduced-motion: reduce`, and every animation is finished first (an endless one is cancelled) | `ui.set_reduced_motion(true)`, and the UI clock past the end of the animations: `still` below. Leave out an endless animation, or stop it in a `prefers-reduced-motion` rule as the web does |
| a picture or a font not loaded yet | waits until no request runs, every `<img>` is decoded (`img.decode()`) and the fonts are ready | waits until `ui.images_loading()` and `ui.assets_pending()` are 0 |
| dates and the clock ("2d left", "Today") | the page's clock starts at `--time` (2026-01-01T12:00:00Z), in `--zone` (UTC) and `--locale` (en-US) | the app reads the date from a clock it is given, and the test fixes it at the same time: `Clock` below |
| photos and emoji, scaled | each engine scales pictures with its own filter, and color emoji come from different fonts | compare the boxes (the `.txt` files), not the pixels, of pictures and emoji; use the same density on both sides (`--scale`) |
| the text caret, scroll bars | the caret is hidden; scroll bars are hidden | a field without the focus has no caret |
| fonts | the web's fonts | the same fonts as TTF or OTF (renderfi reads no WOFF2) |

The app's clock:

```rust
// from: crates/renderfi/examples/guide_port_still.rs#clock
/// The app's wall clock. The app reads dates from here and never from the
/// system, so a test can hold it at the time the browser's page had
/// (capture.mjs starts the page's clock at `--time`,
/// 2026-01-01T12:00:00Z unless it is given).
#[derive(Clone, Copy, Default)]
pub struct Clock {
    fixed: Option<Duration>,
}

impl Clock {
    /// A clock that stands at `since_1970`.
    pub fn fixed(since_1970: Duration) -> Clock {
        Clock { fixed: Some(since_1970) }
    }

    /// The time since 1970-01-01 00:00 UTC.
    pub fn now(&self) -> Duration {
        self.fixed.unwrap_or_else(renderfi::time::unix_time)
    }
}

/// 2026-01-01T12:00:00Z, the default `--time` of capture.mjs.
pub const CAPTURE_TIME: Duration = Duration::from_secs(1_767_268_800);
```

The still state before the picture:

```rust
// from: crates/renderfi/examples/guide_port_still.rs#still
/// Brings the UI to the still state of a capture: the UI clock held, every
/// picture and font loaded, every animation that ends at its end. (The
/// capture also runs with `prefers-reduced-motion: reduce`: give the UI the
/// same with `ui.set_reduced_motion(true)` before the first update.)
pub fn still(ui: &mut Ui, (width, height): (f32, f32)) {
    ui.set_time(0.0);
    ui.update(width, height);
    // pictures decode and files load on other threads
    let end = renderfi::time::Instant::now() + Duration::from_secs(10);
    while (ui.images_loading() > 0 || ui.assets_pending() > 0) && renderfi::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
        ui.update(width, height);
    }
    // the clock to the end of the last animation that ends (an endless
    // one cannot be finished: the capture cancels it, so it shows its
    // first frame there; leave it out of the comparison)
    let last = ui.animations().iter().filter_map(|a| a.iterations.map(|n| a.start + a.delay + a.duration * n)).fold(0.0, f64::max);
    ui.set_time(last.max(0.0) + 0.001);
    ui.update(width, height);
}
```

Then take the picture (`ui.render_to_image`) and the boxes (`ui.dump_tree()`) and compare them with the capture's `.png` and `.txt`: the same tag and class names, and boxes in the same CSS pixels.

## Test the port the way the app runs

Test each screen through the app's own window: rf-app's `AppWindow` on the headless platform, with input as platform events. A test that calls `Ui::input` (or `TestApp`) and gives the actions to the app itself does not go through the window's event path. One port shipped a bug that such tests could not see: on an iPhone, the system types into a field with an autofill name itself, and the app gets each key as a platform event (`Event::Autofill`). The port's loop dropped the actions of that path, and the Continue button stayed grey. A test of the window's path fails on that. See [Through the window's event path](testing.md#through-the-windows-event-path).

## Where the logic goes

Handlers that stay in TypeScript (the QuickJS host) are cheap: they run once per event. A React render model is not: do not run a virtual DOM or re-render whole components in the interpreter. Lists are `<repeat>` over list signals and per-frame work stays native. See [TypeScript: what not to port](typescript.md#what-not-to-port-to-the-interpreter).
