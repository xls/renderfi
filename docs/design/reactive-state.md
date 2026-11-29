# Reactive state: signals in the core

Status: **built** (2026-11-29). The decisions on the open questions are in part 9, and what was built differently is in part 10. The guide page is [../guide/state.md](../guide/state.md).

## The question and the answer

React and SwiftUI make a UI follow its state. A value changes, and the parts of the UI that show it change too. How do they do it?

- **React** runs JavaScript. A state change runs the component's render function again. React compares the new tree with the old one (a virtual DOM diff) and changes the DOM where they differ.
- **SwiftUI** runs Swift. `@State` and `@Observable` record which views read which values. A change runs the `body` of those views again, and SwiftUI compares the results.
- **SolidJS, Svelte 5, Vue, Preact signals** do it with no new render: a *signal* is a value that knows who reads it. A write goes straight to the readers.

So the mechanism is not the language. It is a **runtime** that stores values, knows who reads them, and sends changes to the readers. renderfi already has the first half of this: `{path}` bindings and `ui.set_data` (DESIGN.md §2.4.1). This document makes it whole:

- **Signals live in the core.** Every language uses the same signals through the C API: Rust, C, C++, Python, Swift, AngelScript, and later Lua and JavaScript hosts.
- **Markup reads them** with small, pure expressions that the core evaluates. No script runs.
- **Derived values are expressions.** A value that follows from other values is written as an expression or a computed signal. The core finds what it reads, caches it, and computes it again only when it is read and stale. There are no dependency lists and nothing to wrap by hand.
- **Code does outside work in watches**: a watch runs code when a signal changed, for work outside the UI (save a file, send a request). It is rare.
- **Each language gets sugar** (a typed handle, a property wrapper, a descriptor), all on the same few C functions.

What stays as it is: **actions**. Input goes in, named actions come out, the app decides. Signals are state; actions are events.

## 1. Signals in the core

### What a signal is

A signal is a named value stored in the `Ui`. Its name is a data path, as today: `count`, `user.name`, `todos`.

| kind | example | what it holds |
|---|---|---|
| scalar | `count`, `form.agree` | a `Value`: bool, int, float, color, length |
| string | `user.name` | UTF-8 text |
| list | `todos` | keyed rows (as `set_list` today); `todos.<key>.<field>` are its fields |
| record | `user` | nothing of its own: `user.name`, `user.age` are signals under the prefix |
| computed | `total` | an expression over other signals, evaluated when read |

A record is only a path prefix. Writing a record writes its fields in one step. A watch on `user.*` hears every field.

Every path gets a **signal id** the first time it is used: an index into a table, interned once. Bindings, expressions and typed handles keep the id, so a hot write does not hash the path.

Each signal keeps:

- its value (or, for a computed, its expression, its cached value and a dirty flag);
- its **dependents**: a small list of `Dep` entries;
- its parent signal (for prefix watches) and its rank (for computeds).

A dependent is one of:

| dependent | made by | what a change does |
|---|---|---|
| property | `attr={path}`, `ui.bind`, `rfBindProperty` | sets the property, through the normal `set` path |
| expression | `attr={a + b}`, text `{count} items` | marks the expression dirty |
| computed | `ui.computed("total", "...")` | marks the computed dirty, and its dependents |
| repeat | `<repeat each={todos}>` | builds, removes and moves rows by key (as today) |
| show | `<show when={expr}>` | builds or removes its children |
| CSS variable | `--progress={upload.pct}` | sets the custom property on the node: CSS reads it with `var()` |
| widget | a native widget reads a signal in a callback | repaints the widget (or lays it out again) |
| watch | `ui.watch`, `rfCreateWatch` | queues a change for the app's code |

### Writes are batched per frame

1. **A write** stores the new value at once, so a read on the same thread sees it. If the value is equal to the old one, nothing more happens. Otherwise the signal goes onto the frame's dirty list (once).
2. **The flush** runs at the start of `Ui::update` (and `rfUpdate`), after the queued writes of other threads:
   - it walks the dirty list and marks dependents;
   - it evaluates dirty computeds and expressions in rank order, each one once (no glitches: a "diamond" of computeds is evaluated once, with consistent inputs);
   - it sets properties, CSS variables, rows of repeats, children of `<show>`;
   - it hands the changes to the watches (part 3). If watches write signals, the flush runs again, up to 16 rounds; then a warning names the loop.
3. **The pipeline** then runs as today: the set properties are in `Tree::changed`, so styles, layout, places and the display list touch only those nodes (DESIGN.md §2.5.1).

There is no virtual tree and no diff. A write of one signal costs its dependents. Writing the same signal 100 times in a frame sets its properties once.

A computed that is read between two flushes (`ui.data("total")`) is evaluated on demand when it is dirty. So reads are always true.

### How it relates to `set_data`, `set_list` and `bind`

Signals **are** the data store of today, made complete. Nothing is shipped, so the API changes freely.

| today | with signals |
|---|---|
| `ui.set_data(path, v)` | stays, as the untyped write of a signal. Bound properties change at the next flush, not at once. A value a property cannot take becomes a warning (`ui.take_warnings`) with the node and the path, not a return value. |
| `ui.set_list(path, rows)` | stays: a list signal, matched by key. `splice_list`, `move_list_row` and a new `patch_row` change parts of it. |
| `ui.data(path)` | stays; also reads computeds. |
| `ui.bind(node, prop, path)` | takes a `Binding`: a path, an expression or a two-way path. |
| `ui.data_sender()` | stays (`SignalSender`), with transactions. |
| `rfSetData`, `rfSetList`, `rfBind` | replaced by `rfWriteSignals` and `rfBindProperty` (part 4). |

### rf-store live queries as signal sources

`rf-store` stays an optional crate; the core does not know it. Its views already turn a live query's diffs into `splice_list` and `move_list_row`. With signals they write signals:

- `ListView` (C: `rfBindStoreQuery` with `RF_STORE_VIEW_LIST`) keeps the list signal `todos` in step with a query. An insert is a splice of one row, an update a patch of the changed fields. Only dependents of what changed run.
- `todos.length` follows the query's length, so `{todos.length == 0 ? "Nothing to do" : ""}` needs no code.
- New: `RecordView` (C: `RF_STORE_VIEW_RECORD`) keeps one record in a record signal (`selected.title`, `selected.done`), for a detail panel.
- The store's `Store::apply` still runs once per frame, before `Ui::update`, so a frame never shows half a transaction.

Any other source works the same way: a network socket, a timer, a game. It writes signals; the UI follows.

## 2. Markup

### Reading signals

`{path}` stays as it is, and stays the fast path: a plain path makes a property dependent, with no evaluator.

```html
<text text={user.name} color={user.color}/>
```

Braces in **text content** become bindings too, as in JSX:

```html
<text>Hello {user.name}, you have {inbox.length} new mails.</text>
```

The text compiles to one string expression. A literal brace is written `&#123;`. (Today braces in text content are plain text outside component templates; this is a change, see the decisions in part 9.)

### Small computed expressions

Inside braces, a small expression language, close to JavaScript:

| part | examples |
|---|---|
| literals | `12`, `0.5`, `"done"`, `'done'`, `true`, `false`, `null` |
| paths | `count`, `user.name`, `item.title`, `todos.length` |
| arithmetic | `+ - * / %`, unary `-` |
| compare | `== != < <= > >=` |
| logic | `&& \|\| ! ??` |
| choice | `a ? b : c` |
| text | `+` joins when one side is a string |
| calls of built-ins | `len(x)`, `min`, `max`, `abs`, `round`, `floor`, `ceil`, `clamp(x, lo, hi)`, `fixed(x, digits)`, `upper`, `lower`, `trim`, `contains(s, part)`, `plural(n, "item", "items")`, `t("key")` (the language of the UI), `fmt_number`, `fmt_date` (the app kit's locale rules) |

```html
<text>{count * 2}</text>
<text class={item.done ? "task done" : "task"}>{item.title}</text>
<text>{todos.length > 0 ? todos.length + " open" : "All done"}</text>
<box width={clamp(upload.done / upload.size * 100, 0, 100) + "%"}/>
<button disabled={!form.name || form.saving}><text>Save</text></button>
```

There are no loops, no user functions, no lambdas, no assignment (except the one form below), no access to nodes, files or the network. It is like `calc()`: a value from values.

**The evaluator** (`renderfi/src/expr.rs`):

- An expression is parsed once, when the markup loads, into a flat list of steps (a small stack machine). Parse errors are load errors with line and column, like every markup error.
- Each expression lists the signals it reads. They are its dependencies; nothing is found at run time.
- Values are `Value`s. `+` on a string joins; a number in a string context is formatted the way attributes are. A wrong type gives `null` and a warning once per expression, never a panic.
- Limits: at most 256 steps per expression, at most 64 KB per string result. An expression that breaks a limit does not load.
- The result is converted like attribute text, so `width={pct + "%"}` is a length.

**Security.** The evaluator cannot run code, loop or allocate without bound, so it is safe in sandboxed documents (`Ui::load_document`). A sandboxed document reads only the paths its `DocumentPolicy.dataPaths` lists (as today) and writes only the paths of a new `writePaths` list (empty: no writes). A path outside the lists is a load error.

### Two-way binding of inputs

```html
<input value={bind form.name}/>
<checkbox checked={bind form.agree}/>
<slider value={bind volume}/>
<select value={bind filter}/>
```

- `bind` takes a plain path, not an expression.
- The signal sets the property, as a one-way binding.
- When the **user** changes the value (typing, a click, a drag), the core writes the signal first, then sends the `on-change` action as before. The write that comes back to the same property is skipped (equal value).
- Which property is the edited one comes from reflection: a property marked `edit` in the type (the `text` of an input, `checked` of a checkbox, `value` of a slider). Native widgets and components mark theirs the same way.

### Conditionals and lists

```html
<show when={user.loggedIn}>
  <text>Welcome back, {user.name}.</text>
</show>
<show when={!user.loggedIn}>
  <button on-click="login"><text>Log in</text></button>
</show>

<repeat each={todos}>
  <todo-row title={item.title} done={bind item.done}/>
</repeat>
```

- `<show when={expr}>` builds its children while the expression is true and destroys them while it is false. With `keep` it hides them instead (`display: none`), so they keep their state.
- `<repeat each={path}>` is unchanged: a list signal, rows matched by key, virtual with `row-height`.
- Filtering and sorting are not markup. They are a computed list made by code, or an rf-store query.
- For "this or that", the `hidden` property with an expression is often enough: `hidden={!open}`.

### Component props and local state

Props are signals scoped to the instance. A template reads them by name, in expressions too. When a prop changes, only the nodes that use it change (as today).

New: `state=` declares **local state**, with the same syntax as `props`. State is like a prop that is not an attribute: the instance owns it, it starts at its default, and it lives as long as the instance (a kept row of a repeat keeps it).

New: the prop kind `bind` takes a path from the outside, read and written through. It is SwiftUI's `@Binding`.

New: **one assignment** as a handler: `on-click={open = !open}`. It is the same evaluator, plus one `=` to a state, a `bind` prop or a writable path. No sequence, no loop. The assignment runs, and no action goes to the app. This covers most local UI state of React apps (an open menu, a chosen tab, a counter) with no code.

```html
<component name="disclosure" props="title" state="open:bool=false">
  <style scoped>.head { flex-direction: row; gap: 6 }</style>
  <box class="head" on-click={open = !open}>
    <text>{open ? "▾" : "▸"}</text>
    <text>{title}</text>
  </box>
  <show when={open}><slot/></show>
</component>

<component name="stepper" props="value:bind step:int=1">
  <button on-click={value = value - step}><text>-</text></button>
  <text>{value}</text>
  <button on-click={value = value + step}><text>+</text></button>
</component>

<disclosure title="Advanced">
  <stepper value={bind settings.retries}/>
</disclosure>
```

Code reaches an instance's state with `ui.state(instance, "open")` and `ui.set_state(...)` (C: the path `#<node>.open`, see part 4).

## 3. Watches: work outside the UI

A **watch** tells code that a signal (or a prefix, or an expression) changed, so the code can do work **outside** the UI: save a file, send a request, call a native API. Watches are rare. Most apps need a few; many need none.

A watch is **not** the way to keep state in step with other state. State that follows from other state is a derived value: an expression in markup or a computed signal.

```text
wrong:  watch "cart.items"  ->  code writes "cart.total"      (a copy that can be stale, one frame late, and can loop)
right:  computed "cart.total" = sum(cart.items, "price")      (always true, computed only when read and stale)
```

A watch never has a dependency list. A path watch names one signal; an expression watch tracks what the expression reads by itself.

- A watch is called **once per frame** at most, in the flush, after all dependents are up to date and before styles and layout. It gets the path, the new value and the kind of change (set, row inserted, removed, moved, patched).
- Inside the call, all owner-thread functions work, `rfUpdate` excepted. A write inside the call is applied in the next round of the same flush, so it shows in the same frame.
- Watches belong to the current owner (`rfCreateOwner`), so a plugin's watches go away with the plugin.
- Two ways to get the changes, chosen in the info struct: a callback, or a queue that the app reads with `rfNextSignalChange` (the same pattern as actions). Script hosts that dislike callbacks use the queue.

Kinds of watch:

| kind | example | called when |
|---|---|---|
| path | `cart.count` | that signal changed |
| prefix | `form` | any signal under `form.` changed (one call per frame, with every changed path) |
| expression | `cart.total > 100` | the expression's value changed |

**Actions stay.** A click on "Save" is an action: an event with a name, sent to the app. A typed name is a signal: state. A rule of thumb for ports:

- Something happened (a click, a submit, a key, a drag): an **action**.
- Something *is* (a text, a flag, a list, a selection): a **signal**.
- A value that follows from other values (a total, a label, "is the form valid"): a **derived value** (an expression or a computed), never a watch.
- Work outside the UI that must run when state changes (save a draft, fetch on a new filter): a **watch**.

## 4. The APIs

### C

One function per verb, an info struct with an enum, and the spec's binding marks. Six functions; `rfSetData`, `rfSetList` and `rfBind` go.

```text
enum RfSignalOp int32_t "What one RfSignalWrite does."
  RF_SIGNAL_OP_SET 0 "Set path to value (scalar or string). A NULL value removes it."
  RF_SIGNAL_OP_SET_RECORD 1 "Set the fields of the record at path (pFields); other fields stay."
  RF_SIGNAL_OP_SET_LIST 2 "Replace the list at path with pRows, matched by key."
  RF_SIGNAL_OP_SPLICE_LIST 3 "At index: remove removeCount rows, insert pRows."
  RF_SIGNAL_OP_MOVE_ROW 4 "Move the row at index to toIndex."
  RF_SIGNAL_OP_PATCH_ROW 5 "Set fields (pFields) of the row with key (value.string)."
  RF_SIGNAL_OP_DEFINE_COMPUTED 6 "Make path a computed signal of the expression in value.string."
end

struct RfSignalWrite stype=RF_STRUCTURE_TYPE_SIGNAL_WRITE "One write of rfWriteSignals."
  RfStructureType sType ""
  const void* pNext ""
  RfSignalOp op ""
  const char* path ""
  size_t pathLength ""
  RfValue value ""
  const RfField* pFields len=fieldCount optional ""
  uint32_t fieldCount ""
  const RfRow* pRows len=rowCount optional ""
  uint32_t rowCount ""
  uint32_t index ""
  uint32_t removeCount ""
  uint32_t toIndex ""
end

fn rfWriteSignals -> RfResult thread=any "Apply writes as one transaction. Dependents change at the next rfUpdate. Off the owner thread the writes are queued (RF_QUEUED) and applied in order at the next rfUpdate."
fn rfGetSignal -> RfResult thread=owner read empty "Read a signal or a computed (path), or 'list.length'. String data: life=change."
fn rfBindProperty -> RfResult thread=owner "Bind a node property (RfBindInfo: node, property, kind PATH | EXPRESSION | TWO_WAY, text)."
fn rfCreateWatch -> RfResult thread=owner "Watch a path, a prefix or an expression (RfWatchInfo). out RfWatch* destroy=rfDestroyWatch."
fn rfDestroyWatch -> RfResult thread=owner ""
fn rfNextSignalChange -> RfResult thread=owner empty "Take the oldest change of a queued watch. out RfSignalChange* life=next."

handle RfWatch own=caller destroy=rfDestroyWatch
callback RfWatchFn -> void thread=owner reenter=limited "Changes of one frame. Every owner function works but rfUpdate (RF_ERROR_BUSY)."
```

`RfWatchInfo` holds the kind (`RF_WATCH_KIND_PATH`, `_PREFIX`, `_EXPRESSION`), the text, and an optional `RfWatchFn` with `userData`; without a callback, changes queue for `rfNextSignalChange`. Inside a native widget callback, `rfGetSignal` also makes the widget a dependent (repaint on change).

```c
/* the state of a sign-up form, from C */
RfSignalWrite w[2] = {
    { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET,
      .path = "form.name", .pathLength = 9,
      .value = { .type = RF_VALUE_TYPE_STRING, .string = "Ada", .stringLength = 3 } },
    { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_DEFINE_COMPUTED,
      .path = "form.valid", .pathLength = 10,
      .value = { .type = RF_VALUE_TYPE_STRING, .string = "len(trim(form.name)) > 0 && form.agree",
                 .stringLength = 38 } },
};
rfWriteSignals(ui, w, 2);

static void on_name(void* user, const RfSignalChange* c) {
    save_draft(c->value.string, c->value.stringLength); /* once per frame at most */
}
RfWatchInfo wi = { .sType = RF_STRUCTURE_TYPE_WATCH_INFO, .kind = RF_WATCH_KIND_PATH,
                   .text = "form.name", .textLength = 9, .callback = on_name };
RfWatch watch;
rfCreateWatch(ui, &wi, &watch);
```

The generated bindings fill `sType`, `pNext` and the lengths, so the C++, Python and Swift forms are one line each.

### Rust

```rust
// a typed handle: the signal id and a generation, Copy, no hashing on use
let count: Signal<i64> = ui.signal("count", 0);
count.set(&mut ui, 3);
count.update(&mut ui, |n| *n += 1);
assert_eq!(count.get(&ui), 4);

ui.set_data("user.name", "Ada"); // untyped, by path
ui.computed("cart.total", "cart.price * cart.qty")?; // readable as {cart.total}

// a watch: a closure, called in the flush, once per frame at most
let w = ui.watch(Watch::path("form.name"), |ui, change| save_draft(change.value.as_str()));
ui.unwatch(w);
```

A declarative macro (no proc macro, no crates.io) makes a typed record:

```rust
signals! {
    pub struct Form at "form" {
        name: String = String::new(),
        agree: bool = false,
    }
}
let form = Form::new(&mut ui); // form.name: Signal<String>, form.agree: Signal<bool>
form.name.set(&mut ui, "Ada".into());
```

### Per-language sugar

Every binding builds its sugar on `rfWriteSignals`, `rfGetSignal` and `rfCreateWatch`. The emitter makes it from the spec, with a small hand-written part where the language needs one.

**Swift**: a property wrapper and an `@Observable`-like model.

```swift
final class SignUp: SignalModel {
    @Signal("form.name") var name = ""
    @Signal("form.agree") var agree = false
}
let model = SignUp(ui)
model.name = "Ada"                         // one write
model.onChange(\.name) { draft.save($0) }  // a watch; the closure runs on the owner thread
```

**C++**: `rf::Signal<int64_t> count{ui, "count", 0}; count = 3; count += 1; int64_t n = count;` and `auto w = ui.watch("count", [](const rf::SignalChange& c) { ... });` (`w` is move-only and unwatches in its destructor).

**Python**: descriptors on a model class, and a decorator for watches.

```python
class SignUp(rf.Model):
    name = rf.signal("form.name", "")
    agree = rf.signal("form.agree", False)

m = SignUp(ui)
m.name = "Ada"

@m.watch("form.name")
def save(change): draft.save(change.value)
```

**AngelScript**: `ui.data.set("count", Value(3))`, `ui.data.signal("count")`, and generated classes `IntSignal`, `StringSignal`, `BoolSignal` with `get()`, `set()` and `opAssign`. A watch takes a script function (`funcdef`).

**Later hosts**: Lua makes a state table whose metatable writes signals (`state.count = state.count + 1`). JavaScript (QuickJS) uses a `Proxy` (`state.count++`) and can run `useState`-shaped helpers on top, so React-like code reads naturally.

## 5. Threads

- The signal table belongs to the owner thread (the UI thread).
- Other threads write with `rfWriteSignals` (`thread=any`) or `SignalSender` (`Clone + Send`). Writes are queued and applied **in order, one call as one transaction**, at the start of the next `rfUpdate`, before the flush. A frame never shows half a write.
- `rfWakeApp` (or the platform waker) wakes a sleeping loop after a write from a thread, as today.
- Reads are owner-thread only. A snapshot for other threads is the general item "reads from other threads through a frame snapshot" in the roadmap.
- Watches run on the owner thread only.
- rf-store's `Writer` stays as it is: its transactions apply in `Store::apply`, and its views write signals on the owner thread.

## 6. Performance

Targets:

| target | how it is met |
|---|---|
| Zero cost when unused | No signals: empty tables. The flush starts with one check of an empty dirty list. Plain `{path}` bindings use no evaluator. |
| A write touching N dependents costs O(N) | Dependents are a list per signal. A typed handle skips the path hash. Each computed is evaluated once per flush. |
| No per-frame cost when nothing changed | Nothing polls. A frame with no writes runs no expression and no watch. |
| Equal writes are free | A write compares with the old value and stops there. |
| Many writes, one frame | A signal written 100 times is flushed once. |

**Culling of unseen nodes.** What is not built has no dependents: rows of a virtual repeat out of view and the children of a false `<show>` cost nothing. A property in a hidden subtree (`display: none`) is still set (it is a store and a dirty bit), so `ui.get` stays true, and the pipeline skips its layout and paint as today. An expression whose only dependents are in hidden subtrees is evaluated lazily when they show again: this is a later step, done only if a bench shows the need.

**Tests.**

- Counters in `ui.signal_stats()`: writes, flushes, evaluations, property sets, watch calls. Tests assert exact numbers: an idle `update` does 0 evaluations; a write with N dependents does N property sets; a diamond of computeds evaluates each once; an equal write does nothing.
- A random test like `incremental_tests.rs`: random signals, computeds, bindings, repeats, shows and writes go to two UIs, one flushing incrementally and one evaluating everything from nothing each frame. Every property must be equal.
- A bench (`signal_bench`): 100,000 bindings, one write to a signal with 1, 100 and 10,000 dependents. The time must follow the dependents, not the total. Numbers go to `docs/perf-log.md`.
- Fuzz the expression parser and evaluator (limits, types, deep nesting), as the sandbox's fuzz test does.

## 7. From React and SwiftUI

For the `port-web-app` skill:

| React | renderfi |
|---|---|
| `useState` in one component | `state=` of a component, written by `{x = ...}` or `bind` |
| `useState` shared by many components | a signal path (`cart.items`) |
| `useReducer` | actions to app code, which writes signals (the reducer is code) |
| `useMemo`, `useCallback` | delete it. Write the expression in markup, or a computed signal. It is cached and tracked by the core |
| `useEffect` that sets state from other state | delete it. Make that state a derived value (an expression or a computed) |
| `useEffect` that does I/O (fetch, save, a timer, a native API) | a watch on the signal, or the action that caused the change |
| a dependency array (`[a, b]`) | nothing. Expressions and computeds track what they read |
| `useEffect` on mount and unmount | `ready` of a script section, or the destroy callback |
| `useContext` | a shared path, or a prop of kind `bind`; themes are CSS variables |
| props | component props (signals) |
| `{cond && <X/>}`, ternaries in JSX | `<show when={cond}>`, `{a ? b : c}` |
| `list.map(x => <Row key={x.id}/>)` | `<repeat each={list}>` with row keys |
| controlled `<input value onChange>` | `value={bind path}` |
| Redux, Zustand, MobX stores | signals by path, written by code; or rf-store for records |
| `useRef` | a node id or a field in code |

| SwiftUI | renderfi |
|---|---|
| `@State` | `state=` of a component, or a signal |
| `@Binding` | prop kind `bind`, `{bind path}` |
| `@Observable` class, `@Bindable` | a `SignalModel` with `@Signal` properties |
| `@Environment` | a shared path (for example `env.locale`), or CSS variables |
| `.onChange(of:)` | a derived value when it only sets state; a watch when it does outside work |
| `if` and `ForEach` in `body` | `<show>` and `<repeat>` |

## 8. Alternatives considered

| option | verdict |
|---|---|
| **Fine-grained signals** (this design) | **Chosen.** A change costs its readers. It fits the retained tree and the incremental pipeline. It needs no language in the core. |
| Component re-render with a virtual DOM diff (React) | Rejected. A change costs the size of the component, and a render function needs a language in the core. renderfi's tree is already retained. |
| Dirty checking of all bindings each frame (old Angular) | Rejected: a per-frame cost when nothing changed. |
| **Expressions in markup** (small, pure) | **Chosen.** Ports of React code are full of `{a ? b : c}` and `{items.length}`. Without them every such value is app code in every language. |
| No expressions: code computes every derived value (today) | Possible, safe and simple, but ports grow and each language repeats the work. Kept as the way for anything an expression cannot say. |
| A general script language in markup (Vue, Svelte) | Rejected: the core has no script language, by decision. Script sections stay with their hosts. |
| Writes that apply at once (today's `set_data`) | Rejected for dependents: a value written many times sets its properties many times, and computeds can see half-updated inputs. The value itself is stored at once. |
| Signals as objects owned by code (SolidJS `createSignal`) | Paths are kept: markup names them, every language and tool sees the same names, the inspector can list them. Typed handles give code the speed of an object. |

## 9. Decisions

The open questions of the first draft are decided (2026-11-29). The text above is read with these decisions; where they differ, the decision wins.

1. **Braces in text content are bindings**: `<text>Hello {name}</text>`, as in JSX. A literal brace is `&#123;` (and `&#125;`). Existing text with literal braces is migrated.
2. **One-line assignment handlers**: `on-click={open = !open}` is allowed. In a sandboxed document it writes only the paths of `writePaths`.
3. **List aggregates are in the first version**: `len(list)`, `count(list, "field")` (rows where the field is truthy), `sum(list, "field")`, `min(list, "field")`, `max(list, "field")`, `any(list, "field")`, `all(list, "field")`. The set of built-ins is small and fixed. An aggregate is O(rows) when the list changes, and is not evaluated at other times.
4. **Errors of bound properties are warnings.** The warning names the signal path and the node. When the path has no value, it suggests the nearest path that exists (`rf_util::suggest`, by edit distance).
5. **Built-in read-only signals**: `env.dark`, `env.reduced_motion`, `env.locale`, `env.width`, `env.height`. The core writes them; a write by an app or by markup is an error.
6. **Watches are callbacks in every binding.** The queue (`rfNextSignalChange`) is only how C and polling hosts get the changes of the same watch: a watch with no callback queues them.
7. **No `class:` syntax.** Expressions in `class` cover it, also with the array form of React helpers: `class={["row", done && "done"]}`. Falsy items are dropped, the others are joined with a space.
8. **The name is "signal".** `set_data` and `set_list` stay as the short untyped writes.

More rules, from the same review:

- **No dependency lists, anywhere.** Every derived value tracks what it reads by itself (as Solid, Svelte 5 runes and Vue computeds do). No API takes a list of dependencies.
- **No memo concept.** A derived value is an expression or a computed signal. It is cached, and computed again only when it is read and stale. There is nothing to wrap by hand.
- **No watch to sync state.** State that depends on other state is a derived value, never a watch that copies values. Watches are only for work outside the UI (I/O, the network, a file, a native API). The docs call them rare, and show the wrong pattern and the right one.
- **The expression language is a strict subset of JavaScript.** Every expression that is valid here means the same in JavaScript (with the built-ins as functions). So the calls `len`, `count` and the others are functions, and there is no `bind` or other new operator inside an expression (`{bind path}` is a form of the attribute, not an expression).
- **Tools show signals.** The tree text dump, the inspector and rf-inspect list the signals, their values and their readers (who depends on what), so a person or an agent can see why something did or did not update.
- **One concept per need.** There is no second way to do the same thing, unless it is the web's way.

## 10. What was built differently

- `Ui::set_computed(path, expression)`, not `ui.computed`: `Ui::computed` is the computed style of a node.
- `ui.bind(node, prop, text)` takes the text that markup writes between the braces (a path, an expression, `bind path`), not a `Binding` enum. The C function `rfBindProperty` takes the same text.
- `rfCreateWatch` takes the callback and its user data as parameters (not in `RfWatchInfo`), so every binding generator makes the closure form from the marks. `rfDumpSignals` was added.
- A computed signal is stale from the write (not from the flush), so a read between a write and an update is true without a flush.
- The built-in functions are a fixed set with no `t`, `fmt_number` and `fmt_date`: texts of a language are `text-key` with `text-args`, which have the formats.
- `<show>` has no `keep`: to keep the state of a part, hide it with a class. Inside a component template a `<show>` hides its children (they are part of the prototype), so a slot can be inside it.
- An `on-*` attribute with `path = value` in braces is a handler; any other value in braces binds the name of the action (`on-click={item.open}`), as before.
- CSS variable bindings are `--name={expression}` on the node's own style. For this, a node's own style can hold custom properties (`style="--x: 3px"`, `Ui::set_css_var`), inherited like the web.
- Widget pools that show another row in the same nodes use `Ui::set_data_now`, which sets plain bindings at once and gives back the errors.
- Not built: a native widget as a reader of a signal by reading it in a callback (a widget binds a property); `RF_STORE_VIEW_RECORD` is built, `todos.length` is `len(todos)` or `todos.length` in an expression.

## Steps to build it

1. Signal table, ids, dependents, the flush in `update`; `set_data`, `set_list`, `bind` on top; stats; the random test.
2. The expression parser and evaluator; expressions in attributes and text; computeds; sandbox limits and the fuzz test.
3. `bind` two-way, `<show>`, CSS variable bindings, component `state=`, prop kind `bind`, assignment handlers.
4. Watches; the C API in the spec; rf-gen sugar for C++, Python, Swift, AngelScript; rf-store `RecordView`.
5. Guide pages (markup.md, components.md, a new page on state), the `port-web-app` skill, the bench and `docs/perf-log.md`.
