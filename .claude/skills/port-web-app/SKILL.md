---
name: port-web-app
description: The procedure to port an HTML/CSS or React web app to a native renderfi app. Use when you are asked to port, convert or rewrite a web app, a web page or React components for renderfi, or to judge how much of a web app renderfi can do.
---

# Port a web app to renderfi

renderfi follows modern HTML and CSS. A port keeps the markup structure and most of the CSS, and it replaces JavaScript with actions and code in Rust (or C, C++, Python, Swift). Legacy web features (tables layout, floats, quirks) are not there on purpose.

Read first: [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md) and the parity matrix [docs/parity.md](../../../docs/parity.md). The matrix is checked by a test, so its statuses are true for the code you have.

## The procedure

1. **Inventory.** Fill the lists of [inventory.md](inventory.md): screens, components, state, routes, network calls, storage, CSS features, browser APIs, libraries. Do it before you write code.
2. **Mark each item** `done`, `partial` or `missing` with the parity matrix. For a CSS feature that the matrix does not name, try it: load a small stylesheet and read `ui.take_warnings()`.
3. **Decide** with the user what to do about each `missing` item: a workaround, a smaller feature, or a gap that renderfi must close first. Write each one to `PORTING_GAPS.md` now (step 9).
4. **Make the project.** Path dependencies on the crates, `sh scripts/bootstrap.sh` once. See the skill `build-renderfi-app`.
5. **Port the markup, one screen at a time.** Start with the HTML preset: `<link rel="preset" href="html">` as the first line. Keep the web's CSS file as it is and load it. Remove scripts. Turn each handler into an action.
6. **Port the components.** A React component that only shows props is a markup `<component>`. Its props are props, its callbacks are actions, its children are slots.
7. **Port the state and the logic.** `useState` and stores are fields of your own struct. A render is `show`: it sets data and lists. Handlers are one `match` over the actions.
8. **Port the platform calls** with [mapping.md](mapping.md): `fetch` and axios to rf-net, `localStorage` to rf-net's `Storage`, WebSocket and EventSource to rf-net.
9. **Compare each screen with the browser** at the same size, fix the differences, and record every gap in `PORTING_GAPS.md` with the template [PORTING_GAPS.template.md](PORTING_GAPS.template.md).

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

The markup of the port is `examples/port/tasks.rfml`. `TaskItem` became a component, `tasks.map` became a `repeat`, and the handlers became action names:

```html
<link rel="preset" href="html">
<body>
  <component name="task-item" props="key title done:bool=false" actions="remove" role="listitem">
    <style scoped>
      label { flex: 1; display: flex; align-items: center; gap: 0.5rem }
      :host(.done) .title { text-decoration: line-through; color: var(--muted, #6b7385) }
    </style>
    <label>
      <input type="checkbox" checked={done} on-change="task.toggle">
      <span class="title">{title}</span>
    </label>
    <button class="remove" aria-label="Remove" on-click="@remove">×</button>
  </component>
  <repeat class="tasks" role="list" each={tasks}>
    <task-item class={item.class} title={item.title} done={item.done} key={item.id} on-remove={item.remove}/>
  </repeat>
</body>
```

`onRemove` is an action of the component: the button sends `@remove`, and it comes out as the instance's `on-remove`. The checkbox sends its own action, `task.toggle`, and the app finds the task through the instance (`ui.component_host`) and its prop `key`. The `on-change` of a widget cannot be an `@name` action yet: the name comes out as it is written.

A rule from outside stops at a component, as at a shadow root on the web. So the rules of `app.css` that style the inside of a task (`.task label`, `.task.done .title`) are the component's scoped style, with `:host(.done)` for the state. The gaps that this port found are in `examples/port/PORTING_GAPS.md`.

The state and the handlers, in Rust. The stylesheet is the web's file, not changed:

```rust
// from: crates/renderfi/examples/guide_port.rs#state
/// React's `useState` values are fields of a plain struct. The UI holds no
/// state of the app: it shows what `show` gives it.
#[derive(Default)]
pub struct Tasks {
    tasks: Vec<Task>,
    next_id: u32,
}

pub struct Task {
    id: u32,
    title: String,
    done: bool,
}

impl Tasks {
    /// What a React render does: show the state. Rows are matched by key
    /// (React's `key`), so only the rows and properties that changed are touched.
    pub fn show(&self, ui: &mut Ui) {
        let rows = self.tasks.iter().map(|t| {
            Row::new(t.id.to_string())
                .with("title", t.title.as_str())
                .with("done", t.done)
                .with("class", if t.done { "task done" } else { "task" })
                .with("id", t.id.to_string())
                .with("remove", format!("task.remove:{}", t.id))
        });
        ui.set_list("tasks", rows.collect());
        let done = self.tasks.iter().filter(|t| t.done).count();
        ui.set_data("count", format!("{done} of {} done", self.tasks.len()));
    }

    /// The event handlers of the React components are one `match` over the
    /// actions that `ui.input` returns. True: the state changed.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let (name, id) = a.name.split_once(':').unwrap_or((&a.name, ""));
        // a row's action has the id in its name; the checkbox is inside the
        // component, so its task is the instance's `key`
        let key = || ui.component_host(a.node).and_then(|host| ui.get(host, "key").ok()).and_then(|v| v.as_str().map(str::to_string));
        let id: u32 = if id.is_empty() { key().unwrap_or_default().parse().unwrap_or(0) } else { id.parse().unwrap_or(0) };
        match name {
            "task.add" => {
                let Some(draft) = ui.find("draft") else { return false };
                let title = ui.get(draft, "text").ok().and_then(|v| v.as_str().map(|s| s.trim().to_string())).unwrap_or_default();
                if title.is_empty() {
                    return false;
                }
                self.next_id += 1;
                self.tasks.push(Task { id: self.next_id, title, done: false });
                ui.set(draft, "text", "").ok(); // setDraft("")
            }
            "task.toggle" => self.tasks.iter_mut().filter(|t| t.id == id).for_each(|t| t.done = !t.done),
            "task.remove" => self.tasks.retain(|t| t.id != id),
            _ => return false,
        }
        self.show(ui);
        true
    }
}
```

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
2. Take a screenshot of the web app with a headless browser at that size.
3. Render the port with `ui.render_to_image(path, &ImageOptions::new(w, h))`, or `app.save_screenshot(path)` in an `rf-testkit` test. No window is needed.
4. Look at both pictures. Then compare the numbers: `ui.dump_tree()` gives every box, and `getBoundingClientRect()` gives the same on the web.
5. Fix the port's CSS for each difference. When the cause is a feature that renderfi does not have, write a gap.

Common causes of a difference are listed in "What is different from a browser" of [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md#what-is-different-from-a-browser): the font (`sans`, not a browser's serif), `box-sizing: border-box`, text in text nodes, `z-index` on positioned nodes.

## Rules

- **Read the warnings.** `ui.take_warnings()` after the first update names every CSS property, value and attribute that was skipped. A port with warnings is not done.
- **Do not hide a gap.** When a feature is missing, do not fake it without a note. Write it to `PORTING_GAPS.md`: what, the workaround you used, a minimal example. These files are how renderfi learns what to build next.
- **No legacy.** Replace floats and table tricks with Flex and Grid. Do not ask for legacy features.
- **The input is the built HTML and CSS**, or JSX that you read as HTML: `className` is `class`, `htmlFor` is `for`, `style={{...}}` is CSS text.
- **Keep the CSS file.** Load the web's stylesheet as it is and fix only what the warnings name. Then a later change of the web app is easy to port again. Rules that reach inside a component move into its `<style scoped>`.
- **Test each screen headless** (the skill `test-and-debug`). Do not open windows to check your work.
