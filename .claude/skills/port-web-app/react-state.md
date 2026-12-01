# React state in renderfi

The model is in [state.md](../../../docs/guide/state.md). This page maps React to it.

## Hook by hook

| React | renderfi | note |
|---|---|---|
| `useState` in one component | a signal of the page (`panel.open`), given to the component as a `bind` prop; or `state="open:bool=false"` on a `scoped` component | written by `on-click={open = !open}` or `{bind open}` |
| `useState` that several components read, a store (Redux, Zustand, MobX) | a signal path: `cart.items`, `user.name` | code writes it with `ui.set_data` and `ui.set_list`; markup reads it in braces |
| `useMemo`, `useCallback` | **delete it** | write the expression in markup, or name it with `ui.set_computed("cart.total", "...")`. It is kept and tracked by the core |
| a dependency array (`[a, b]`) | **nothing** | expressions and computed signals find what they read |
| `useEffect` that sets state from other state | **delete it**: that state is a derived value | an expression or a computed signal. Never a watch that copies values |
| `useEffect` that does I/O (fetch, save, a timer, a native API) | a watch (`ui.watch`), or do it in the action that caused the change | a watch runs once per frame at most, after the UI followed |
| `useEffect` on mount | code after the markup is loaded | |
| `useReducer` | the app's code for an action, which writes signals | |
| `useContext` | a shared signal path, or a prop of kind `bind`; the theme is CSS variables; the system is `env.dark`, `env.width`, `env.locale` | |
| `useMediaQuery(q)`, `useIsMobile()`, `window.matchMedia(q)` with a `change` listener | a media signal: `ui.set_media_signal("phone", "(width < 600px)")` once at the start; markup reads `media.phone` | no state and no listener in code: renderfi tests the query only when the size or a setting changes. A watch on `media.phone` is the `change` event. A query that only changes styles stays `@media` in CSS |
| props | props | `props="title count:int=0"` |
| a prop with its setter (`value` and `onChange`) | a prop of kind `bind`: `props="value:bind"`, given with `value={bind path}` | |
| `useRef` to a DOM node | `ui.find(id)` | |
| `{cond && <X/>}`, `{cond ? <A/> : <B/>}` | `<show when={cond}>`, two `<show>` | |
| `list.map(x => <Row key={x.id}/>)` | `<repeat each={list}>`; the row key is React's `key` | |
| `{list.length}`, `list.filter(x => x.done).length`, a sum | `{len(list)}`, `{count(list, "done")}`, `{sum(list, "price")}` | also `min`, `max`, `any`, `all` |
| `className={clsx("row", done && "done")}` | `class={["row", done && "done"]}` | |
| `style={{'--x': v}}` | `--x={v}` | the subtree inherits it; `var(--x)` reads it |
| controlled `<input value={v} onChange={...}>` | `text={bind v}` (`checked={bind v}`, `value={bind v}`) | the signal is written before the action comes |

The expression language is a strict subset of JavaScript, so most JSX expressions move over as they are. What it does not have: function calls of your own, `.map`, template strings (join with `+`), optional chaining (a missing signal is `null` already). Compute such a value in code and write it to a signal.

When something does not update, read `ui.dump_signals()`: it lists every signal with its value and who reads it.

## An effect that saves

`useEffect(() => localStorage.setItem(...), [tasks])` is work outside the UI, so it is a watch. It hears every signal below `tasks`, with no list of dependencies, once per frame:

```rust
// from: crates/renderfi/examples/guide_port.rs#storage
impl Tasks {
    /// `JSON.stringify(tasks)` for `localStorage.setItem("tasks", ..)`: the
    /// list signal as text.
    pub fn to_text(ui: &Ui) -> String {
        let field = |key: &str, name: &str| ui.data(&format!("tasks.{key}.{name}")).cloned().unwrap_or_default();
        ui.list_keys("tasks").iter().map(|k| format!("{k}\t{}\t{}\n", field(k, "done") == true.into(), field(k, "title").as_str().unwrap_or(""))).collect()
    }

    /// The other way, for the text of `Storage::get_item` at the start: it
    /// fills the list signal.
    pub fn from_text(ui: &mut Ui, text: &str) -> Tasks {
        let mut out = Tasks::default();
        let mut rows = Vec::new();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(done), Some(title)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(id) = id.parse() else { continue };
            out.next_id = out.next_id.max(id);
            rows.push(Tasks::row(id, title, done == "true"));
        }
        ui.set_list("tasks", rows);
        out
    }

    /// React's `useEffect(() => localStorage.setItem(...), [tasks])` is a
    /// watch: work outside the UI that runs when the state changed, once per
    /// frame. `save` gets the text (an app gives it to rf-net's
    /// `Storage::set_item`). There is no list of dependencies: the watch
    /// hears every signal below `tasks`.
    pub fn save_on_change(ui: &mut Ui, mut save: impl FnMut(String) + Send + 'static) {
        ui.watch(Watch::prefix("tasks"), move |ui, _| save(Tasks::to_text(ui))).expect("a path");
    }
}
```
