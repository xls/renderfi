# State: signals

The state of a UI is in **signals**. A signal is a value with a name: `count`, `user.name`, `todos`. Markup reads signals in braces, and the parts of the UI that read a signal change when it changes. Nothing else does: there is no virtual tree, no diff and no render function.

This page is the whole model. It is small:

| need | what to use |
|---|---|
| a value that the UI shows | a signal: `{user.name}` in markup, `ui.set_data("user.name", "Ada")` in code |
| a value that follows from other values | an expression in markup, or a computed signal |
| a field that the user edits | a two-way binding: `text={bind form.name}` |
| a part that is there or not | `<show when={...}>` |
| a list | a list signal and `<repeat each={todos}>` |
| state of one component | `state="open:bool=false"` |
| a small change on a click | a handler: `on-click={open = !open}` |
| something happened that the app must act on | an action: `on-click="file.save"` ([markup.md](markup.md#events-and-actions)) |
| work outside the UI when state changed (save, send) | a watch. It is rare |

Three rules keep it simple:

1. **No dependency lists.** An expression and a computed signal find what they read by themselves.
2. **No memo.** A derived value is an expression. It is kept, and it is computed again only when it is read and stale.
3. **No watch to sync state.** State that follows from other state is a derived value. A watch is only for work outside the UI.

## Reading and writing

```html
<box style="flex-direction: column; gap: 4">
  <text>Hello {user.name}, you have {inbox.count} new mails.</text>
  <text class={inbox.count > 0 ? "badge on" : "badge"}>{inbox.count > 99 ? "99+" : inbox.count}</text>
</box>
```

- **In an attribute**: `attr={expression}`. **In text**: braces inside the text, as in JSX. A brace that is text is written `&#123;` and `&#125;`.
- A plain path (`text={user.name}`) is the fast form: the property takes the value as it is, and no expression runs.
- A path is dotted names: letters, digits, `_` and `$`. A name starts with a letter.
- In a text, a value that is null, true or false shows as nothing (as in JSX). So `{cond && "text"}` shows the text or nothing. To show a bool, write `{String(env.visible)}` or `{env.visible ? "yes" : "no"}`.

Code writes signals by their path:

```rust
// from: crates/renderfi/examples/guide_state.rs#state-write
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
```

What a write does:

1. The value is stored **at once**. `ui.data(path)` reads it back in the next line.
2. An equal value does nothing more. Else the signal goes onto a dirty list, once.
3. The **flush** runs at the start of `ui.update`: each expression that reads a written signal runs once, the bound properties are set, lists build and remove rows, watches are called. `ui.flush_signals()` does the same without an update (tests use it).
4. Then styles, layout and painting touch only the nodes whose properties changed.

A value that a property cannot take is a warning (`ui.take_warnings()`) that names the signal and the node. The property goes back to its default when the signal loses its value.

## Expressions

The expression language is a **strict subset of JavaScript**: an expression that is valid here means the same in JavaScript. It has no loops, no functions of your own, and no access to nodes, files or the network. It is a value from values, like `calc()` in CSS.

| part | examples |
|---|---|
| values | `12`, `0.5`, `"done"`, `'done'`, `true`, `false`, `null` |
| paths | `count`, `user.name`, `item.title` |
| arithmetic | `+ - * / %`, a minus before a value. `7 / 2` is `3.5` |
| text | `+` joins when one side is a text: `count + " open"` |
| compare | `== != === !== < <= > >=` |
| logic | `&& \|\| !`, and `??` for "when it has no value" |
| choice | `a ? b : c` |
| class list | `["row", done && "done", big && "big"]`: the true items, joined with a space |
| length | `todos.length`, `user.name.length`, or `len(x)` |
| functions | the fixed set below |

| function | what it gives |
|---|---|
| `len(x)` | the number of rows of a list, or of characters of a text |
| `count(list, "field")` | the rows whose field is true |
| `sum(list, "field")` | the sum of a field over the rows |
| `min(list, "field")`, `max(list, "field")` | the smallest and the largest value of a field |
| `any(list, "field")`, `all(list, "field")` | is the field true in a row, in every row |
| `min(a, b, ...)`, `max(a, b, ...)`, `abs(x)`, `round(x)`, `floor(x)`, `ceil(x)`, `clamp(x, low, high)` | numbers |
| `fixed(x, digits)` | a number as text with that many decimals |
| `upper(text)`, `lower(text)`, `trim(text)`, `contains(text, part)` | text |
| `String(x)` | any value as text, as JavaScript does it: `"true"`, `"false"`, `"null"`, `"2.5"` |
| `plural(n)`, `plural(n, {one: "# item", other: "# items"})`, `plural(n, "item", "items")` | the plural form of n in the locale, the text of that form, or the first text when n is 1 |
| `formatNumber(x, {...})`, `formatDate(d, {...})`, `formatDateRange(a, b, {...})`, `relativeTime(v, "day", {...})`, `formatList(list, "field", {...})` | Intl's formats in `env.locale`, with Intl's options: [Locale formatting](locale-formatting.md) |

```html
<box style="flex-direction: column; gap: 4">
  <text>{count * 2}</text>
  <text>{todos.length > 0 ? todos.length + " open" : "All done"}</text>
  <text>{count(todos, "done")} of {len(todos)} done, {sum(todos, "minutes")} minutes</text>
  <box style="height: 6; background-color: #4a8cff" width={clamp(upload.done / upload.size * 100, 0, 100) + "%"}/>
  <button disabled={len(trim(form.name)) == 0 || form.saving}><text>Save</text></button>
</box>
```

- The result is converted like the text of an attribute: `pct + "%"` is a width.

### How a value becomes text

Where the value goes decides the rule. Text content follows JSX. Everything else follows JavaScript's `String(x)` and template strings.

| value | text content `<text>{x}</text>` (JSX) | `+` with a text, `String(x)`, a string attribute (JavaScript) |
|---|---|---|
| `true`, `false` | nothing | `"true"`, `"false"` |
| `null` (no value) | nothing | `"null"` |
| `""` | nothing | `""` |
| `0`, `-0` | `0` | `"0"` |
| `0.5`, `1e20` | `0.5`, `100000000000000000000` | the same |
| `1e21`, `1e-7` | `1e+21`, `1e-7` | the same (exponent form, as in JavaScript) |
| `0.1 + 0.2` | `0.30000000000000004` | the same |
| `NaN`, `Infinity` | `NaN`, `Infinity` | the same |
| a text | itself | itself |

More places:

| place | rule |
|---|---|
| class list `["a", x && "b", n]` | texts and numbers other than 0 stay; `true`, `false`, `null`, `""` and `0` are dropped, as `clsx` does. The rest is joined with a space |
| `style={x}` | a text is CSS; `null`, `true` and `false` mean no style (as in React). Each new text replaces the one before: a declaration it leaves out goes, and `""` clears them all |
| `--name={x}` | `null`, `true` and `false` take the custom property away; any other value is its text |
| `attr={x}` for a property that holds text | the value as `String(x)`: `true` is `"true"`. A property of another type takes the value as it is |
| `text-args` | plain text, read by the placeholder: [App kit](app-kit.md) |

There are no arrays or objects as values, so `[object Object]` and `a,b` do not come up. Only `formatNumber` and its kin take an options object.

To show a bool, use `String(x)` or a ternary: `{String(env.visible)}`, `{env.visible ? "visible" : "hidden"}`.
- A signal with no value is `null`. In arithmetic `null` is 0; `??` gives a value for it: `{count ?? 0}`.
- A value of a wrong type (`"abc" * 2`) gives `null` and one warning. It never stops the app. A division by zero gives `null` with no warning.
- An expression has at most 256 steps and makes at most 64 KB of text. A longer one does not load: compute that value in code.
- A list function walks the rows when the list changed. It runs only then, and only once per update.

An expression that does not parse is an error of the markup, with the place and the reason:

```html bad
<box><text text={count +}/><text>{lenn(todos)}</text><text>a { b</text></box>
```

```text
1:60: a '{' in text starts a binding like {user.name} and needs its '}'; write &#123; for a brace as text
```

## Derived values and computed signals

A value that follows from other values is written as an expression where it is shown. When code needs it, or many places do, give it a name: a **computed signal**.

```rust
// from: crates/renderfi/examples/guide_state.rs#state-derived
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
```

- A computed signal is read like any signal: `{cart.total}`, `ui.data("cart.total")`.
- It is **stale** from the moment one of its inputs is written, and it is computed when something reads it. When several computed signals read each other, each one runs once, with inputs that agree.
- It cannot be written. A computed signal that reads itself is a warning.

## Two-way binding

`{bind path}` ties an editable property to a signal in both directions. The signal sets the property; a change by the user writes the signal.

```html
<box style="flex-direction: column; gap: 6">
  <input text={bind form.name} placeholder="Your name"/>
  <checkbox checked={bind form.agree}>I agree</checkbox>
  <slider value={bind volume}/>
  <text>{len(trim(form.name)) == 0 ? "Type a name." : "Hello, " + trim(form.name)}</text>
</box>
```

- `bind` takes a path, not an expression.
- The signal is written **before** the `on-change` action comes back from `ui.input`. So the app's handler reads the new value with `ui.data(path)`.
- When the signal has no value yet, it starts with what the property shows.
- Any property can be bound two-way: the `text` of an input, `checked` of a checkbox, `value` of a slider or a select, a prop of a component.

## Parts that are there or not

`<show when={expression}>` builds its children while the expression is true and removes them while it is false. It adds no box of its own (`display: contents`).

```html
<box style="flex-direction: column; gap: 6">
  <show when={user.loggedIn}>
    <text>Welcome back, {user.name}.</text>
  </show>
  <show when={!user.loggedIn}>
    <button on-click="login"><text>Log in</text></button>
  </show>
</box>
```

- What is not built reads nothing and costs nothing.
- When the document loads, every part is checked once, also a show that is false and the template of a repeat with no rows. A mistake in an expression (`{a +}`, `&amp;&amp;` in an attribute, a function that does not exist) is then an error of the load, with its file, line and column. The parsed expressions are kept for when the part is built; it is not checked again.
- The children are built again each time, so state inside them starts again (as in React and SwiftUI). To keep it, hide the part with a class: `class={["panel", !open && "hidden"]}` and `.hidden { display: none }`.
- Inside a component template, the children of a `<show>` are made with the instance and are hidden while false, so a `<slot>` can be inside it.
- The children come in with their `@starting-style` and leave with their `:exiting` motion, as with Framer Motion's `AnimatePresence` (see [Exit motion](css.md#exit-motion-of-removed-nodes)). Rows of a `<repeat>` do the same.

## Lists

A list signal holds rows. A row has a **key**, unique in the list, and fields. `<repeat each={path}>` builds its children once per row; inside, `item.field` is the field of that row.

```html
<box style="flex-direction: column; gap: 4">
  <repeat each={todos} style="flex-direction: column; gap: 2">
    <box class={["row", item.done && "done"]} style="flex-direction: row; gap: 8">
      <checkbox checked={bind item.done}/>
      <text>{item.title}</text>
      <button on-click={item.remove}><text>Remove</text></button>
    </box>
  </repeat>
  <text>{count(todos, "done")} of {len(todos)} done</text>
</box>
```

| write | what changes |
|---|---|
| `ui.set_list(path, rows)` | the whole list. Rows are matched by key: a row that stays keeps its nodes and its state |
| `ui.splice_list(path, index, remove, rows)` | only the rows taken out and put in |
| `ui.move_list_row(path, from, to)` | one row moves |
| `ui.patch_row(path, key, fields)` | the fields named, of one row |
| `ui.set_data("todos.<key>.done", true)` | one field: the same signal that `item.done` reads |

- The fields of a row are signals of their own: `todos.<key>.<field>`. A change of one field runs the readers of that field, and the list functions over the list.
- A key follows the path rules (letters, digits, `_`, `-`). Use ids, not names.
- `on-click={item.remove}` binds the name of an action to a field (`"todo.remove:" + key`). The app gets that action. A list of any length can be virtual: only the rows in view have nodes ([virtual-lists.md](virtual-lists.md)).
- Sorting and filtering are not markup: set the list in the order to show, or use an [rf-store](data-store.md) query, whose views write list signals.

## Handlers that write a signal

An `on-*` attribute with one assignment in braces writes a signal. No action goes to the app.

```html
<box style="flex-direction: row; gap: 8; align-items: center">
  <button on-click={count = count - 1}><text>-</text></button>
  <text>{count ?? 0}</text>
  <button on-click={count = count + 1}><text>+</text></button>
  <button on-click={panel.open = !panel.open}><text>{panel.open ? "Hide" : "Show"}</text></button>
</box>
```

- No quotes around the braces: `on-click="{open = !open}"` is the name of an action, which does nothing, and `on-click={open == true}` gives `true` or `false` as the name of the action. Both are warnings when the document loads.
- It is one assignment: `path = expression`. For more than that, name an action (`on-click="file.save"`) and do the work in code.
- `on-click={item.action}` (no `=`) is a binding: the name of the action comes from a signal.
- A handler in a row can write the row: `on-click={item.done = !item.done}`.
- A handler of an animation or transition event reads the event as `event`, as an inline handler of the web does: `on-animationend={sheet.phase = event.animationName == "sheetIn" ? "entered" : null}` ([animation and transition events](css.md#animation-and-transition-events)).

## State of a component

A component has three kinds of names that its template reads: props, state and bind props. See [components.md](components.md) for the rest of components.

`state=` needs a scoped component (`<component name="..." scoped>`): the state belongs to the node of the instance. A component with no node of its own has props and bind props. For state, it reads and writes a signal of the page through a bind prop.

| in `<component>` | what it is | who writes it |
|---|---|---|
| `props="title count:int=0"` | a value from outside | the page: `title="..."`, `count={path}` |
| `state="open:bool=false"` | state that the instance owns. It starts at its default and lives as long as the instance | the template: `on-click={open = !open}`, `{bind open}`; code: `ui.set_state` |
| `props="value:bind"` | a signal of the outside, read and written through (SwiftUI's `@Binding`) | both: the page gives it with `value={bind path}` |

```rust
// from: crates/renderfi/examples/guide_state.rs#state-component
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
```

- A state is a string, an int, a float or a bool. Two instances have two states.
- A handler cannot write a prop: the instance gets it from outside. Make it a state or a bind prop.
- A bind prop that the page does not bind is a signal of the instance, so the component works alone.
- The state of an instance is the signal `#<node id in hex>.<name>`. Tools list it under that path.

## The environment

The core writes these signals. Use them in expressions; CSS media queries stay the way for styles. Only `env.language` and `env.locale` can be written (a handler, `set_data`): that is the app's choice of [the locale](locale-formatting.md#the-locale-of-the-ui), and `"system"` goes back to the system's.

| signal | value |
|---|---|
| `env.dark` | true when the color scheme is dark |
| `env.reduced_motion` | true when the user asked for less motion |
| `env.locale` | the locale of numbers and dates, like `"de-AT"` (the system's regional format, or the app's choice) |
| `env.language` | the code of the language table the UI shows, like `"de"`; `""` for none |
| `env.width`, `env.height` | the size of the UI in pixels |
| `env.visible` | true while the window can be seen (`document.visibilityState`); see [the app lifecycle](app-lifecycle.md) |
| `env.focused` | true while the window has the keyboard focus (`document.hasFocus()`) |
| `env.online` | true while the network can be reached (`navigator.onLine`) |

```html
<box>
  <text>{env.width > 600 ? "wide" : "narrow"} window, {env.dark ? "dark" : "light"} scheme</text>
</box>
```

### Media signals

A media signal is a signal the core keeps for a media query of the app's own: `ui.set_media_signal("phone", "(width < 600px)")` keeps `media.phone` true while the query holds. It is the web's `window.matchMedia` with its `change` event, and React's `useMediaQuery`: the markup reads `media.phone`, and a watch on it hears each change once. The query is tested only when the size or a setting changes. See [matchMedia and media signals](css.md#in-code-matchmedia-and-media-signals).

## Custom properties from signals

A CSS custom property on a node's own style is inherited by its subtree and read by `var()`, as on the web. Bind it to a signal with `--name={expression}` or in `style={...}`. Only the node and what is below it are styled again.

```html
<box style="flex-direction: column; gap: 6">
  <style>
    .meter { height: 8; background-color: #2a2e35 }
    .meter .fill { height: 8; width: calc(var(--level) * 1%); background-color: #4a8cff }
  </style>
  <box class="meter" --level={clamp(upload.pct, 0, 100)}><box class="fill"/></box>
  <box class="meter" style="--level: 40"><box class="fill"/></box>
</box>
```

In code: `ui.set_css_var(node, "--level", Some("40"))`.

## Watches: work outside the UI

A watch runs code when a signal changed: save a file, send a request, call a native API. It runs in the flush, once per frame at most for one signal, after the UI has followed the change. Most apps need a few watches; many need none.

```rust
// from: crates/renderfi/examples/guide_state.rs#state-watch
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
```

| watch | told when |
|---|---|
| `Watch::path("cart.count")` | that signal changed |
| `Watch::prefix("form")` | a signal below `form.` changed (once per frame) |
| `Watch::expr("cart.total > 100")` | the value of the expression is another one |

**Do not sync state with a watch.** A watch that writes a signal from another signal makes a copy that can be stale, and two such watches can loop (the flush stops after 16 rounds with a warning).

```text
wrong:  watch "cart.items"  ->  code writes "cart.total"
right:  computed signal "cart.total" = sum(cart.items, "price")
```

A watch may write a signal when that is the result of outside work (a request came back). The write shows in the same frame.

## Typed handles

A typed handle keeps the id of its signal, so a read or a write looks no path up. The `signals!` macro makes a struct of them.

```rust
// from: crates/renderfi/examples/guide_state.rs#state-typed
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
```

The C API and the other languages have the same model: see [signals in C and the bindings](c-and-bindings.md#signals).

## Threads

Other threads write signals through a `SignalSender`. The writes of one call are applied together at the start of the next update, so a frame never shows half of them. The app's loop is woken (rf-app sets the waker; your own loop sets it with `ui.set_signal_waker`).

```rust
// from: crates/renderfi/examples/guide_state.rs#state-thread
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
```

Reads and watches are for the UI thread only.

## Why did this not update?

Every tool shows the signals with their values and their readers: `ui.dump_signals()`, the Signals tab of the [inspector](inspecting.md), `Renderfi.getSignals` of the inspection protocol, `rfDumpSignals` in C.

```rust
// from: crates/renderfi/examples/guide_state.rs#state-dump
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
```

The inspector shows more ([inspecting.md](inspecting.md#data-bindings)): at the selected node each binding with its expression, its value, the signals it reads and its error; in the Signals tab the values to edit live, the nodes that read a signal marked in the app, how often a computed signal ran, and a change log of every write with its old and new value and its source (a handler with its line, Rust code, the C API, a two-way binding).

How to read it:

- The signal is **not in the list**: nothing wrote it and nothing reads it. Check the path in the code.
- It has **no value** and a reader: the markup reads a path that the code does not write (a typing mistake gives a warning with the nearest path).
- It has a value and **no readers**: the code writes a path that no markup reads.
- It has the value and the reader, and the picture is old: the app did not run an update after the write.

## A page with no code but one action

```rust
// from: crates/renderfi/examples/guide_state.rs#state-counter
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
```

The showcase has the same as a live demo: "State and signals" (`apps/showcase/assets/demos/app/state.rfml`).

## Documents that are not trusted

A document loaded with a policy ([assets.md](assets.md)) reads only the signal paths its policy lists (`allow_data`) and writes only the paths of `allow_write`, with `{bind path}` and with handlers. The default is: it writes nothing. A path outside the lists is an error when the document loads, and a handler is checked again when it runs. The expression language cannot run code, loop or make text without a limit.

## What it costs

| case | cost |
|---|---|
| a UI with no signals | empty tables |
| a frame with no write | one check (20 ns) |
| an equal write | one compare |
| a write | its readers: about 0.1 µs for a plain path, 0.15 µs for an expression |
| 100 writes of one signal in a frame | one flush of its readers |
| a computed signal that nothing reads | nothing |

The numbers are in [docs/perf-log.md](../perf-log.md) (`cargo run --release -p renderfi --example signal_bench`). The design, with the options that were not taken, is [docs/design/reactive-state.md](../design/reactive-state.md).

## From React and SwiftUI

| React | renderfi |
|---|---|
| `useState` in one component | `state=` of a component |
| `useState` shared, a store (Redux, Zustand, MobX) | signals by path, written by code |
| `useMemo`, `useCallback` | delete it. Write the expression, or a computed signal |
| a dependency array | nothing: expressions track what they read |
| `useEffect` that sets state from other state | delete it. Make that state a derived value |
| `useEffect` that does I/O | a watch, or the action that caused the change |
| `useInView`, `useMeasure`, a `ResizeObserver` in an effect | `in-view={bind path}`, `content-width={bind path}` ([observers](observers.md)) |
| `useReducer` | actions to app code, which writes signals |
| `useContext` | a shared path, or a bind prop; themes are CSS variables; the system is `env.*` |
| props | props |
| `{cond && <X/>}` | `<show when={cond}>` |
| `list.map(x => <Row key={x.id}/>)` | `<repeat each={list}>` with row keys |
| controlled `<input value onChange>` | `text={bind path}` |
| `className={clsx("row", done && "done")}` | `class={["row", done && "done"]}` |
| `style={{'--x': v}}` | `--x={v}` |

| SwiftUI | renderfi |
|---|---|
| `@State` | `state=` of a component, or a signal |
| `@Binding` | a prop of kind `bind`, `{bind path}` |
| `@Observable` class | signals below one path (Swift: a `SignalModel` with `@Signal` properties) |
| a computed property | an expression, or a computed signal |
| `@Environment` | `env.*`, or a shared path |
| `.onChange(of:)` | a derived value when it only sets state; a watch when it does outside work |
| `if` and `ForEach` in `body` | `<show>` and `<repeat>` |
