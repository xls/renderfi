---
name: port-web-app
description: The procedure to port an HTML/CSS or React web app to a native renderfi app. Use when you are asked to port, convert or rewrite a web app, a web page or React components for renderfi, or to judge how much of a web app renderfi can do.
---

# Port a web app to renderfi

renderfi follows modern HTML and CSS. A port keeps the markup structure and most of the CSS. The state moves into signals that the markup reads and writes, and what is left of the JavaScript becomes actions and code in Rust (or C, C++, Python, Swift), or stays TypeScript in the QuickJS host (see "Keep the logic in TypeScript, or port it to Rust"). Legacy web features (tables layout, floats, quirks) are not there on purpose.

Read first: [start-here.md](../../../docs/guide/start-here.md) (each part of a web app and the crate or function that does it in renderfi), [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md), [state.md](../../../docs/guide/state.md) and the parity matrix [docs/parity.md](../../../docs/parity.md). The matrix is checked by a test, so its statuses are true for the code you have.

## The procedure

1. **Inventory.** Fill the lists of [inventory.md](inventory.md): screens, components, state, routes, network calls, storage, CSS features, browser APIs, libraries. Do it before you write code.
2. **Mark each item** `done`, `partial` or `missing` with the parity matrix. For a CSS feature that the matrix does not name, try it: load a small stylesheet and read `ui.take_warnings()`.
3. **Decide** with the user what to do about each `missing` item: a workaround, a smaller feature, or a gap that renderfi must close first. Write each one to `PORTING_GAPS.md` now (step 9).
4. **Make the project.** Path dependencies on the crates, `sh scripts/bootstrap.sh` once. See the skill `build-renderfi-app`.
5. **Port the markup, one screen at a time.** Capture the screen from the running web app (`node tools/rf-port/capture.mjs <url> captures/<name> --select <root>`) and let `rf-port rfml` write the first RFML from the capture and the component's JSX: the web's classes and structure, text values as bindings, lists as `<repeat>`, conditions as `<show>`, handlers as actions, and a report of what is left ([Port a web app again when it changes](../../../docs/guide/howto-port-by-diff.md)). Start a file by hand with the HTML preset: `<link rel="preset" href="html">` as the first line; write `<link rel="preset" href="html" bindings>` when the text holds bindings (`{user.name}`): without it a brace in the text is text, as in HTML. Keep the web's CSS file as it is and load it. Remove scripts. JSX expressions stay expressions: `{a ? b : c}`, `{list.length}`, `className={...}`.
6. **Port the components.** A React component is a markup `<component>` with no node of its own: this is the default kind. A use is replaced by the nodes of the template, and the web's CSS styles the inside as in the browser. The props are props (an object is a `record`, an array is a `list`). The callbacks are actions. The children are slots. `className` and `style` of a use go to the root element. Follow [Make a reusable component in markup](../../../docs/guide/howto-markup-component.md) and the table in [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md#components). Use one file for each component in a folder, and one `<link rel="components" href="parts/"/>`. Add `scoped` only in two cases. One is a web component with a shadow root. The other is a component that needs state of its own (`state=`) or a script. A component that draws on a canvas or an SVG it computes (a gauge, a chart, a knob) becomes a native widget that follows CSS: [Make a CSS-aware native widget](../../../docs/guide/howto-css-aware-native-widget.md). Not sure which: [Choose](../../../docs/guide/howto-choose-widget-kind.md).
7. **Port the state** with [react-state.md](react-state.md): every hook and what it becomes. State is in signals; derived values are expressions; only what happens to the state on an event is code (one `match` over the actions).
8. **Port the platform calls** with [mapping.md](mapping.md): `fetch` and axios to rf-net, `localStorage` to rf-net's `Storage`, WebSocket and EventSource to rf-net. Logic that stays TypeScript keeps `fetch` and `AbortController` (see below).
9. **Keep a port map** (`port-map.txt`: each web file and the port files that follow it, and the web commit the port follows) and the captures of that commit. A new web version is then ported by its changes, not again from the start: `rf-port changes` lists the changed files and the port files that follow them, `rf-port diff` of a new capture and the last one lists the edits. The steps: [port-by-diff.md](port-by-diff.md).
10. **Compare each screen with the browser** at the same size, turn on the part report and clear its notes ([widget-parts.md](widget-parts.md)), fix the differences, and record every gap in `PORTING_GAPS.md` with the template [PORTING_GAPS.template.md](PORTING_GAPS.template.md).

## Keep the logic in TypeScript, or port it to Rust

A React app's logic can stay TypeScript in the QuickJS host ([typescript.md](../../../docs/guide/typescript.md)): handlers, reducers, form logic and fetch calls run there once per event and are cheap. A React render model in an interpreter is not: do not run React or a virtual DOM in the host. The JSX is markup, a list is a `<repeat>`, derived values and per frame work stay native, heavy computation goes to Rust. The table and the steps: [typescript-logic.md](typescript-logic.md).

## A port, side by side

The web app (`examples/port/web/App.jsx`, with `examples/port/web/app.css`):

```jsx
// from: examples/port/web/App.jsx#web
import { useEffect, useState } from "react";
import "./app.css";

function TaskItem({ task, onToggle, onRemove }) {
  return (
    <li className={task.done ? "task done" : "task"}>
      <label>
        <input type="checkbox" checked={task.done} onChange={() => onToggle(task.id)} />
        <span className="title">{task.title}</span>
      </label>
      <button className="remove" aria-label="Remove" onClick={() => onRemove(task.id)}>×</button>
    </li>
  );
}

export default function App() {
  const [tasks, setTasks] = useState(() => JSON.parse(localStorage.getItem("tasks") ?? "[]"));
  const [draft, setDraft] = useState("");
  useEffect(() => localStorage.setItem("tasks", JSON.stringify(tasks)), [tasks]);

  const add = (e) => {
    e.preventDefault();
    if (!draft.trim()) return;
    setTasks([...tasks, { id: Date.now(), title: draft.trim(), done: false }]);
    setDraft("");
  };
  const toggle = (id) => setTasks(tasks.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));
  const remove = (id) => setTasks(tasks.filter((t) => t.id !== id));

  return (
    <div className="app">
      <h1>Tasks</h1>
      <form className="add" onSubmit={add}>
        <input type="text" placeholder="A new task" value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button>Add</button>
      </form>
      <ul className="tasks">
        {tasks.map((t) => (
          <TaskItem key={t.id} task={t} onToggle={toggle} onRemove={remove} />
        ))}
      </ul>
      <p className="count">{tasks.filter((t) => t.done).length} of {tasks.length} done</p>
    </div>
  );
}
```

The markup of the port is `examples/port/tasks.rfml`. `TaskItem` became a component, `tasks.map` became a `repeat` over the list signal `tasks`, the two `useState` became the signals `tasks` and `draft`, and the count at the bottom is an expression:

```html
<link rel="preset" href="html">
<body>
  <component name="task-item" props="task:record" actions="remove">
    <li class={task.done ? "task done" : "task"}>
      <label>
        <input type="checkbox" checked={bind task.done}>
        <span class="title">{task.title}</span>
      </label>
      <button class="remove" aria-label="Remove" on-click="@remove">×</button>
    </li>
  </component>
  <form class="add" on-submit="task.add">
    <input type="text" placeholder="A new task" text={bind draft}>
    <button>Add</button>
  </form>
  <ul class="tasks">
    <repeat each={tasks}><task-item task={item} on-remove={item.remove}/></repeat>
  </ul>
  <p class="count">{count(tasks, "done")} of {len(tasks)} done</p>
</body>
```

- `task` is a prop of kind `record`: the use gives the row (`task={item}`), and the template reads its fields. This is the object prop of the React component.
- `{bind task.done}` is a two-way binding to the field of the row. The checkbox needs no handler, and `onToggle` is gone.
- `onRemove` is an action of the component: the button sends `@remove`, and the use names it with `on-remove`.
- `className={task.done ? "task done" : "task"}` is the same expression. `tasks.filter((t) => t.done).length` is `count(tasks, "done")`.
- The field writes the signal `draft` (`setDraft` is gone). The app reads it in `task.add`.

The component has no node of its own: each row of the list is the `<li class="task">` of the template. Some rules of `app.css` style the inside of a task: `.task label`, `.task.done .title`, `.remove`. They work with no change, as in the browser. The gaps that this port found are in `examples/port/PORTING_GAPS.md`.

What is left for code, in Rust: the two things that happen to the list. The stylesheet is the web's file, not changed:

```rust
// from: crates/renderfi/examples/guide_port.rs#state
/// React's `useState` values are signals: `tasks` (a list) and `draft`. The
/// markup reads and writes them; the checkbox of a row writes the row's
/// `done` itself. What is left for code is what the event handlers of the
/// React component did to the list: add a task, remove a task.
#[derive(Default)]
pub struct Tasks {
    next_id: u32,
}

impl Tasks {
    /// A row of the list signal: the key is React's `key`.
    fn row(id: u32, title: &str, done: bool) -> Row {
        Row::new(id.to_string()).with("title", title).with("done", done).with("remove", format!("task.remove:{id}"))
    }

    /// The event handlers of the React components are one `match` over the
    /// actions that `ui.input` returns. True: it was an action of the tasks.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let (name, id) = a.name.split_once(':').unwrap_or((&a.name, ""));
        match name {
            "task.add" => {
                // the draft is a signal that the field writes (text={bind draft})
                let title = ui.data("draft").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if title.is_empty() {
                    return false;
                }
                self.next_id += 1;
                let end = ui.list_keys("tasks").len();
                ui.splice_list("tasks", end, 0, vec![Tasks::row(self.next_id, &title, false)]); // setTasks([...tasks, task])
                ui.set_data("draft", ""); // setDraft("")
            }
            "task.remove" => {
                let Some(at) = ui.list_keys("tasks").iter().position(|k| k == id) else { return false };
                ui.splice_list("tasks", at, 1, Vec::new()); // setTasks(tasks.filter(...))
            }
            _ => return false,
        }
        true
    }
}
```

The `useEffect` that saves to `localStorage` is a watch: see [react-state.md](react-state.md#an-effect-that-saves).

Run the port (it is also a test of the guide):

```sh
cargo run --release -p renderfi --example guide_port     # writes out/guide/port.png
cargo test --release -p renderfi --test guide example_port
```

```powershell
scripts\bootstrap.ps1
cargo run --release -p renderfi --example guide_port
```

## Compare with the browser

1. Pick a window size, and use the same size on both sides. renderfi sizes are logical pixels, like CSS pixels.
2. Capture the web app in headless Chromium at that size: `node tools/rf-port/capture.mjs <url> captures/<name> --select <root> --size 412x839`. It writes the picture, the DOM and every box, and holds the page still. Hold the port still the same way: the noise (animations, picture decodes, the clock, scaled photos and emoji) and its fixes are in [port-by-diff.md](port-by-diff.md#compare-without-noise).
3. Render the port with `ui.render_to_image(path, &ImageOptions::new(w, h))`, or `app.save_screenshot(path)` in an `rf-testkit` test. No window is needed.
4. Look at both pictures. Then compare the numbers: `ui.dump_tree()` gives every box, and `getBoundingClientRect()` gives the same on the web.
5. Fix the port's CSS for each difference. When the cause is a feature that renderfi does not have, write a gap.

Common causes of a difference are listed in "What is different from a browser" of [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md#what-is-different-from-a-browser): the font (`sans`, not a browser's serif), text in text nodes, `z-index` on positioned nodes.

## Rules

- **Read the warnings.** `ui.take_warnings()` after the first update names every CSS property, value and attribute that was skipped. A port with warnings is not done.
- **Keep page rules out of widget parts.** renderfi has no wall around the inner parts of a control: `body * { padding: 0 }` or `:hover { ... }` reach the `date-input` of a date field. A port is not done while the part report (`ui.set_part_reach_report(true)`, `RF_PART_REPORT=1`) has notes. What reaches parts, the fixes and the checklist: [widget-parts.md](widget-parts.md).
- **Do not hide a gap.** When a feature is missing, do not fake it without a note. Write it to `PORTING_GAPS.md`: what, the workaround you used, a minimal example. These files are how renderfi learns what to build next.
- **No legacy.** Replace floats and table tricks with Flex and Grid. Do not ask for legacy features.
- **The input is the built HTML and CSS**, or JSX that you read as HTML: `className` is `class`, `htmlFor` is `for`, `style={{...}}` is CSS text.
- **Animation ends are events, not timers.** `onAnimationEnd` is `on-animationend`, `onTransitionEnd` is `on-transitionend` (with the start, iteration, run and cancel events too). A sheet that unmounts after its exit animation writes its state in `on-animationend={...}`: see [animation and transition events](../../../docs/guide/css.md#animation-and-transition-events).
- **Keep the CSS file.** Load the web's stylesheet as it is and fix only what the warnings name. Then a later change of the web app is easy to port again. A component with no node of its own (the default) needs no change of the CSS: the page's rules style its inside. Only a `scoped` component needs its rules in its `<style scoped>`.
- **The page's variables are its own.** renderfi's widgets read only `--rf-*` variables, so the web's `--accent`, `--bg` or `--text` tokens (in any form, also triples for `rgb(var(--accent))`) do not change a control. To give the controls the page's colors, use `accent-color` as on the web, or map a token: `:root { --rf-accent: rgb(var(--accent)) }`. See "The names of the theme variables" in [skinning.md](../../../docs/guide/skinning.md#the-names-of-the-theme-variables).
- **Test each screen headless** (the skill `test-and-debug`). Do not open windows to check your work.
- **Test through the window, not only the UI.** `TestApp` and `Ui::input` skip the window's event path. Run each screen's tests also as the app runs: the app in a `WindowUi`, in rf-app's `AppWindow` on the headless platform, with the loop of `main` and input as platform events (`Platform::inject`: a tap, `Event::Text`, `Event::Autofill`). A port shipped a Continue button that stayed grey on an iPhone because its loop dropped the actions of the system's autofill path, which its UI-level tests never took. See [Through the window's event path](../../../docs/guide/testing.md#through-the-windows-event-path).
