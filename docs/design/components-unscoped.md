# Components with no node of their own (unscoped components)

Status: **approved** (2026-12-01). **Phase 1 is built**: part 15 says what works and what was built differently from parts 3 to 5. The decisions are in part 14. The code of the phases that are not built is a sketch: names can change in the build.

## Summary

**The problem.** A port of a React app (litty-native-app: 70 `.rfml` files, 111 `<include>`s) uses no `<component>` at all. Two reasons. A renderfi component scopes its styles like a shadow root, but the web app's global CSS styles everything from outside (`.lb-face .avatar`, `.ans-tap > :not(.peek)`). And an `<include>` takes no parameters. So the port copies markup: the avatar's root is written 44 times in 16 files.

**The answer.** A second kind of component, made like a React component:

- **It has no node of its own.** An instance puts the nodes of its template into the tree, in the place where it is used. There is no host node and no wrapper. The tree is the same as if the markup were written out, so page CSS and every selector (`>`, `+`, `~`, `:first-child`, `:has()`) work with no new code in the cascade.
- **Props are expressions of the caller.** `<avatar src={item.avatar} size={40}/>` gives the template the caller's expressions, with the caller's scope (the caller's `item` in a `<repeat>`). A prop that is a constant costs nothing. A prop that is a path is read directly. Nothing runs while nothing changes.
- **Slots are templates with the caller's scope.** So a `<slot>` can be inside a `<show>` or a `<repeat>` of the component.
- **Actions, two-way binding and state** work as in today's components: `on-pick={"ct.pick:" + item.id}`, `value={bind form.name}`, `state="open:bool=false"`.

**The recommended decisions:**

| # | decision |
|---|---|
| 1 | One element, `<component>`. **The default becomes the new kind** (no node, no style scope). Today's kind gets the word `scoped`: `<component name="card" scoped>`. |
| 2 | An instance is built at the use site by the normal markup builder, with an **environment** (the props, the slots, the caller's scope). It is not a copy of text and not a node. |
| 3 | The boundary is a small **instance record** beside the tree (about 100 bytes, planned), not a node. The inspector, test locators, warnings and hot reload read it. |
| 4 | From code, an instance has a handle of its own (`Instance` in Rust, `RfInstance` in C). Markup text works too, with no new API: `ui.load_markup("<avatar size={40}/>")`. |
| 5 | A component can be defined in code as a **function that runs once per instance** and makes nodes and bindings (the SolidJS model, not React's render again and diff). |
| 6 | TypeScript: components stay markup (a `.rfml` file, or a tagged template in a `.ts` file). Types of props come from the definition: inferred for a component defined in TypeScript, a generated `components.d.ts` for `.rfml` files. No JSX in this plan. |

**Measured** (part 10): one hidden wrapper node per instance (the cost of a `<show>`) adds 3 300 bytes and 23 % to the first update. Today's scoped component adds 1 100 bytes per instance over the written-out markup. The new kind is planned to add about 100 bytes and no node.

**Build plan** (part 12): phase 1 is markup only and gives the port its biggest win (the avatar, the mood face, the call tile, the shelf spine, the sheet frame). Then state and tools, then the Rust and C API, then scripts.

**Decisions** (part 14): the user approved all five recommendations: the default kind, the folder rule, the hidden `item`, no JSX, and the names.

---

## 1. What the port needs

The facts are from `../litty-native-app/ui`, counted on 2026-12-01. The port grows, so the numbers move a little from day to day.

| fact | number |
|---|---|
| markup files | 70 (6 311 lines, 695 KB) |
| `<include>` | 111, of which 33 are `mood-parts.rfml` (the inside of a face) and 6 are `screens/call-tile.rfml` |
| `<component>` | 0 |
| the avatar's root (`class="avatar"`) written out | 44 times in 16 files |
| the mood face (`<svg class="mood ..."><include src="mood-parts.rfml"/></svg>`) written out | 33 times in 21 files |
| the icon (`<svg class="icon icon-X" src=... aria-hidden width height/>`) written out | 507 times in 59 files |
| the shelf spine | twice in `ui/screens/play.rfml`, lines 65 and 66: the same line but for `--l` and `--r` |
| the sheet frame (`sheet-backdrop` and its classes) | in 26 files |

Why the port does not use today's `<component>`:

1. **The styles are global on the web.** The app's CSS reaches into every part from outside: `.lb-face .avatar`, `.ans-tap > :not(.peek)`, `.screen-scroll :has(.empty-wrap--page)`, `html:has(.sheet-backdrop)`. A renderfi component stops page rules at its edge, like a shadow root. The port keeps the web's CSS files unchanged, so a scoped component would mean moving hundreds of rules.
2. **An include takes no parameters.** `screens/call-tile.rfml` reads `item.picture`, `item.question` and 20 more fields. It works only inside a `<repeat>` whose rows have exactly these fields. The avatar is used with different sizes and different field names, so it cannot be an include. It is copied, and Rust code writes whole style strings for it (`item.innerStyle`, `item.initStyle`).

The port's list for a new kind of component, and where this design answers it:

| need | answer | part |
|---|---|---|
| page CSS reaches inside; selectors see through it | no node of its own: the tree is the written-out tree | 3.1, 4.4 |
| props as expressions in the caller's scope, also in a `<repeat>`; a whole row as a prop | props are the caller's expressions; kinds `record` and `list` take a path | 3.3, 4.2 |
| `class` and `style` go to the component's root | attributes that are no props go to the root element | 3.4 |
| named slots and a default slot with the caller's scope | slots are templates that keep the caller's scope | 3.5, 4.3 |
| actions named by the caller, with arguments | `on-pick={"ct.pick:" + item.id}`, sent inside with `@pick` | 3.6 |
| two-way binding through a prop | props of kind `bind` | 3.7 |
| local state | `state=`, as today | 3.8 |
| `show` and `repeat` inside that read props | they are built with the instance's environment | 3.9 |
| warnings with the use site; the load-time check covers templates | the instance record keeps the use site | 3.11, 4.8 |
| no cost against copied markup; no wrapper nodes | same nodes, same build path | 4.2, 10 |
| one definition per file, used by name | `<link rel="component">` works today; a folder rule is proposed | 3.10 |

## 2. Two kinds of component

| | **component** (new, the default) | **scoped component** (today's kind, `scoped`) |
|---|---|---|
| like | a React function component | an HTML custom element with a shadow root |
| a node of its own | no | yes: the host, a node type (`card`) |
| page CSS inside | yes, all of it | no: only inherited properties, variables and `::part()` |
| `<style scoped>`, `:host`, `part=` | no (a load error says to add `scoped`) | yes |
| selectors from outside | see the template's nodes as plain nodes | see the host (`card`, `card.wide`) |
| props | the caller's expressions, with the caller's scope | properties of the host node |
| from code | an instance handle | a node: `ui.add`, `ui.set` |
| `base=` (a native widget with a template), a `Composite` | no: these need a node | yes |
| use it for | parts of a ported web or React app; parts whose look the page's CSS gives | widgets with a look of their own that the page must not break; libraries; native components |

### One element or two?

**Recommended: one element, `<component>`, and the word `scoped` for today's kind.**

Reasons:

- The two kinds share nearly everything a writer sees: `name`, `props`, `state`, `actions`, slots, `{prop}` in the template, `@action`. One syntax to learn, one table in the guide.
- They share the ways to load: `ui.load_components`, `<link rel="component">`, files that reload, bundles, URLs. And they share the list for tools (`ui.components()`, reflection, the inspector's palette, completion).
- To change the kind of a component is one word, not a rewrite.
- The other choice, a second element (`<fragment>`, `<define>`, `<template>`), gives two names for what is 90 % the same thing, and an agent must choose a name before it knows the difference.

Why the default changes: the purpose of renderfi is to port web and React apps. A React component has no node and no style scope. So the kind that a port needs most gets the short form. Nothing is released, so the existing files get the word `scoped` in one mechanical change (the guide examples, `templates/app`, `examples/components`, the tests).

Mistakes are caught when the markup loads, with a text that says what to do:

- `<style scoped>`, `:host`, `part=`, `base=` or a default property (`role="group"`) in a component without `scoped`: "add `scoped` to `<component name="card">`, or put the attribute on the root element of the template".
- A CSS rule with the name of an unscoped component as a type (`avatar { ... }`): "`avatar` is a component with no node of its own: style the class of its root".
- `ui.add(parent, "avatar")` or `rfCreateNode` with an unscoped name: "use `ui.instantiate` (`rfCreateInstance`)".

## 3. Markup

### 3.1 Define and use

```html
<!-- ui/parts/avatar.rfml -->
<component name="avatar" props="src='' initial='' size:int=40 ring:color=transparent">
  <div class="avatar" style={"width: " + size + "px; height: " + size + "px; overflow: visible"}>
    <show when={src != ""}><img class="avatar-pic" alt="" src={src}></show>
    <show when={src == ""}>
      <div class="avatar-inner"><span class="avatar-initials" style={"font-size: " + round(size * 0.42) + "px"}>{initial}</span></div>
    </show>
    <div class="avatar-ring" style={"border-color: " + ring}></div>
  </div>
</component>
```

```html
<!-- a screen -->
<repeat each={lb.rows}>
  <span class="lb-face"><avatar src={item.avatar} initial={item.initial} size={40}/></span>
</repeat>
```

What is in the tree for one row: `span.lb-face > div.avatar > ...`. There is no `avatar` node. So `.lb-face .avatar { ... }` of the web's CSS matches, and so does `.lb-face > :first-child`.

The rules of the name and of `props`, `state`, `actions` and `doc` are the ones of today ([components.md](../guide/components.md)). A `<component>` without `scoped` takes no other attribute: it has no node that could have a `role` or a `class`.

### 3.2 A template with any number of roots

The template may have one root element, several, or none (only a `<show>`, only a `<slot>`). All of them go into the parent of the use site, in order, at the place of the use. This is a React fragment. A `<show>` or a `<repeat>` at the root follows the rule of today: with no class, id or style it has no box and selectors do not see it.

### 3.3 Props

A prop at the use site is one of:

| written | what the template gets | cost |
|---|---|---|
| `size="40"`, `size={40}`, no attribute (the default) | a constant | none: the template's expressions are folded with it when the instance is built. `{"width: " + size + "px"}` becomes a plain attribute with no binding |
| `src={item.avatar}`, `name={user.name}` | the path, in the caller's scope | the template's binding reads that signal directly. No copy and no signal in between |
| `label={count > 99 ? "99+" : count}` | the expression, in the caller's scope | read by one binding: it is put into that binding's expression. Read by several: one computed signal of the instance, computed once per change |
| `user={item}`, `user={session.user}` (kind `record`) | a path whose fields the template reads: `{user.name}` | as a path |
| `faces={item.faces}` (kind `list`) | the path of a list, for `<repeat each={faces}>`, `len(faces)` | as a path |
| `value={bind form.name}` (kind `bind`) | a path, read and written | as a path |

- The kinds of today stay: `string`, `int`, `float`, `bool`, `color`, `length`, `edges`, `enum(a|b)`, `bind`. New: `record` and `list`. A constant is checked against its kind when the markup loads. The value of an expression is converted when it is read, as for a bound property today.
- Inside the template a prop name hides a signal with the same first name, as in today's components.
- **The caller's names are not visible inside.** The template sees its props, its state, its own `item` (inside its own `<repeat>`) and the global signals. It does not see the `item` of the caller: pass the row (`<call-tile call={item}/>`). This is the rule of every language with functions, and it keeps a component correct wherever it is used. An `item` outside a `<repeat>` of the template is a load error that says so. (Decision 3.)
- The caller's expression keeps its own scope. A component with a `<repeat>` inside does not capture the `item` of a prop: `<avatar src={item.avatar}/>` reads the caller's row also inside a `<repeat>` of the avatar.

### 3.4 `class`, `style` and other attributes

Attributes at the use site that are no props, no `on-<action>` and no `slot` go to the **root element** of the template, as React components pass `className` and `...rest`:

- `class` is added to the root's classes.
- `style` is put after the root's style, so the caller wins.
- Any other attribute (`id`, `aria-label`, `data-*`, `on-click`, `inert`) is set on the root; the caller wins.

```html
<avatar class="avatar--me" style="margin-left: 4px" aria-label={item.name} src={item.avatar}/>
```

- With one root element this needs nothing in the template.
- With several root elements the template marks one with the attribute `root`. With no mark, extra attributes are a warning at the use site.
- When the root is another component, the attributes go on to that component's root.
- `class`, `style`, `id`, `slot` and `root` cannot be prop names.
- An attribute that is no prop and no property of the root's type is a load warning ("`sise` is not a prop of avatar and not a property of div"): a typed check for a mistyped prop.

The port's list also named another reading: "no host box unless it has a class", the rule of `<show>` and `<repeat>`. This design does not take it. A class on a React component goes to the root element, and a box that appears with a class would change `>` and `:first-child` for the page's CSS.

### 3.5 Slots

```html
<component name="sheet-frame" props="sheet:record tall:bool=false">
  <div class={["sheet-backdrop", sheet.entered && "sheet-backdrop--entered", sheet.leaving && "sheet-backdrop--leaving"]} data-tall={tall ? "" : null}>
    <div class="sheet">
      <show when={slots.head}><div class="sheet-head"><slot name="head"/></div></show>
      <slot/>
    </div>
  </div>
</component>

<sheet-frame sheet={sheet.comments} tall>
  <text slot="head">{cm.count} comments</text>
  <repeat each={cm.rows}><comment-row row={item}/></repeat>
</sheet-frame>
```

- `<slot/>`, `<slot name="x"/>` and the fallback inside a `<slot>` are as today. A child goes to the slot its `slot` attribute names.
- The content of a slot is **the caller's markup with the caller's scope**: its expressions read the caller's `item`, props and state, not the component's.
- The content is a template. It is built where the `<slot>` stands, when that place is built. So a `<slot>` can be inside a `<show>` (built while true) and inside a `<repeat>` (built once per row). Today's components move finished nodes into a slot; that cannot do either.
- `{slots.head}` is true when the caller gave content for that slot. It is a constant of the instance.
- There is no slot node, as today.

### 3.6 Actions

```html
<component name="answer-row" props="answer:record" actions="pick">
  <button class="ans-tap" on-click="@pick"><span class="ans-word">{answer.text}</span><span class="peek">{answer.share}</span></button>
</component>

<repeat each={ct.answers}>
  <answer-row answer={item} on-pick={"ct.pick:" + item.id}/>
</repeat>
```

- `actions="pick"` gives the use site the attribute `on-pick`. It takes what every `on-*` attribute takes: a name (`on-pick="ct.pick"`), an expression that gives the name (`on-pick={"ct.pick:" + item.id}`), or a handler that writes a signal (`on-pick={sheet.open = false}`). All of it is the caller's, with the caller's scope.
- Inside, `on-click="@pick"` sends it, as today. An `@` action that the caller did not give is dropped.
- The action comes out with the node that has the handler (the button), because there is no host node. The app knows the row from the name, as the port does today (`ct.pick:7`). `ui.instance_of(a.node)` gives the instance.
- A component passes an action on to a component inside it: `<answer-row on-pick="@pick"/>`.
- Later, not in the first phases: `on-click={@pick(option.id)}`, which puts a value of the component into the action's `payload`.

### 3.7 Two-way binding

```html
<component name="field" props="label value:bind kind='text'">
  <label class="field"><span class="field-label">{label}</span><input type={kind} text={bind value}></label>
</component>

<field label="Name" value={bind form.name}/>
```

`{bind value}` inside is a two-way binding to the caller's path (`form.name`, or `todos.<key>.title` when the caller wrote `{bind item.title}`). A handler can write it: `on-click={value = ""}`. A bind prop that the caller does not give is a signal of the instance, as today.

### 3.8 State

`state="open:bool=false"` is state that the instance owns, as today: read as `{open}`, written by `on-click={open = !open}` or `{bind open}`. It is the signal `#<instance id>.<name>`. It lives as long as the instance: a row of a `<repeat>` that stays keeps it. Code reads and writes it with `ui.state(instance, "open")` and `ui.set_state`.

### 3.9 `show`, `repeat`, `include` and components inside

All of them work inside the template, with no special rule: the template is built by the normal markup builder. (Today's scoped components cannot hold a `<repeat>` or an `<include>`.)

- `<show when={size > 32}>` and `<repeat each={faces}>` read props.
- A component can use other components.
- A component can use **itself** inside a `<show>` or a `<repeat>` (a comment with its replies, a tree). The depth limit of today (32) stops a loop.

### 3.10 Where definitions come from

Everything of today works for both kinds: `ui.load_components(src)`, `ui.load_components_file(path)`, a `<component>` at the top of a page, `<link rel="component" href="parts/avatar.rfml"/>`, bundles, URLs, and reload when a file in a folder changes.

For a port with 20 components, one line per file in each screen is noise. Decided (decision 2; phase 2, or phase 1 if it is cheap): a **folder rule**.

```html
<link rel="components" href="parts/"/>   <!-- once, in the shell -->
```

When the builder meets a tag that is no type and no component, it looks for `parts/<tag>.rfml` and defines it. The file is read when the first screen uses it. Then a screen has no import lines and reads like JSX. One component per file, and the file name is the component's name.

A file from a URL that has not arrived: the use site builds nothing, keeps its place, and is built when the file arrives (as a waiting `<include>` does today).

### 3.11 Errors and warnings

- **When a definition loads**: every expression of the template is parsed and checked once, also inside a `<show>` that is false and a `<repeat>` with no rows (the check of today, `expr_load_tests.rs`). Names are checked: a prop or state that does not exist in a handler, an `item` outside a `<repeat>`, a field of a prop that is no `record`. The error has the file and line of the definition.
- **When a use site loads**: an attribute that is no prop and no property of the root, a constant of the wrong kind, a `bind` prop without `bind`, a `record` or `list` prop that is missing or is no path, a child for a slot that does not exist. The error has the file and line of the use.
- **While the app runs**: a warning about a node of an instance (a value a property cannot take, an image that is missing) names both places: `... in <avatar> (parts/avatar.rfml:4), used at screens/leaders.rfml:85`. With components in components it names each use up to the page.

## 4. How it works

### 4.1 An instance is a build with an environment

Today the markup builder walks a document and makes nodes. While it builds a row of a `<repeat>` it knows what `item` stands for (`DataStore::scope`, one optional path). A `<show>` and a `<repeat>` keep their children as a `Template` and build them later with that scope.

The design makes this scope a small chain:

```
Scope {
    item: Option<path>,          // the row, as today
    instance: Option<Arc<Env>>,  // the instance being built, if any
}
Env {
    def: Arc<Def>,               // the component
    args: [Arg],                 // per prop: a constant, or the caller's parsed expression with the caller's Scope
    slots: [Template + the caller's Scope],
    site: (file, line),          // the use site
    outer: Option<InstanceId>,
    id: InstanceId,
}
```

When the builder meets `<avatar ...>` it does not make a node. It makes an `Env` from the attributes and the children, then builds the template of `avatar` into **the same parent**, with a scope whose `instance` is that `Env`. When it meets `<slot/>` in the template, it builds the slot's template into the current parent with the **caller's** scope. A `<show>` or `<repeat>` inside the template keeps the scope with its template (it keeps `item` today), so what it builds later still has the right environment.

So an instance is not a copy of text (which would let names clash), and not a node. It is the normal build with one more name table.

A definition is parsed once into a document, as today. A use site inside a `<repeat>` stays one element of the repeat's template and is built for each row.

### 4.2 Props and the cost model

An expression of the template is compiled when its node is built (bindings are made per node today too). A name is looked up in this order: the component's own `item`, the props and state of the instance, the global signals. For a prop:

- **A constant** is put into the expression as a constant. An expression with only constants is computed once, and the property is set as a plain value. No binding exists.
- **A path** is resolved in the caller's scope (`item.avatar` becomes `lb.rows.<key>.avatar`) and the binding reads that signal. This is exactly the binding that the written-out markup has.
- **Another expression** read by one binding: its steps are put into the binding's expression (as `Expr::template` joins the pieces of a text today). Its signals become the binding's signals.
- **Another expression** read by several bindings, or one that would pass the step limit of an expression (256): one computed signal of the instance (`#<instance id>.<prop>`). A computed signal is computed when it is read and stale, never else.

What follows:

- **Idle costs nothing.** An instance has no work per frame. Nothing walks instances.
- **A change costs what reads it.** A write of `lb.rows.k7.avatar` runs the bindings that read that signal, as for written-out markup. No prop is copied and no instance is told.
- **Building costs the written-out markup** plus one `Env` per instance (one allocation). The first version builds from the parsed document, as a row of a `<repeat>` is built today. Today's scoped components build faster than written-out markup (13 ms against 20 to 27 ms for 5 000 avatars, part 10) because they copy prepared nodes. The same can be done here later for the parts of a template that read no props (phase 5).
- **Node count**: the same as written-out markup, always. A test keeps this (part 8).

### 4.3 Slots keep the caller's scope

The children of the use site are not built when the use site is built. They are kept as templates in the `Env`, each with the scope of the caller at that moment (the caller's `item`, the caller's `Env`). The `<slot>` builds them. So `{item.title}` in slot content is the caller's row, also when the slot stands inside a `<repeat>` of the component.

Slot content that is never built (a slot in a `<show>` that is false) costs nothing but its parsed markup, which the page's document holds anyway.

### 4.4 Selectors cross the boundary because there is none

The cascade, the selector matcher and the invalidation do not change. The nodes are plain nodes with plain parents. `:first-child`, `:nth-child()`, `>`, `+`, `~` and `:has()` see what they would see for written-out markup, by construction and not by a rule that could have gaps.

### 4.5 The instance record: what marks the boundary

A record per instance lives beside the tree:

```
InstanceRecord { def, site, outer, env, roots: the top nodes it made, state signals }
```

- A side table maps the **top nodes** of an instance, and the top nodes of slot content, to the record they belong to. `ui.instance_of(node)` walks up from the node to the first marked node. Tools pay for the walk; frames do not.
- `Node` gets no new field. (`Node::host` stays what it is: the host of a scoped component. It is null for these nodes, so the cascade treats them as page nodes.)
- The record goes when its first node is destroyed (a row that goes, a `<show>` that turns false, `ui.destroy`). An instance with no node of its own goes with its parent. Its state signals are dropped then.
- An instance id is taken from the counter of node ids, so `#<id>.<name>` stays one form for the state of both kinds, and a stale id is an error, never another instance.
- The planned size is about 100 bytes per instance (the `Env` with two props, the record, one table entry). It is to be measured in phase 1 with the test of part 10.

### 4.6 `repeat` rows, keys, `set_list`, virtual lists

- A use site inside a `<repeat>` is built with each row and destroyed with it. `set_list` matches rows by key as today: a row that stays keeps its nodes, so its instances and their state stay.
- A `<repeat>` inside a template is a plain repeat. Its `each` is a prop of kind `list` (or a global path). Its rows are keyed as today.
- A virtual list builds and destroys rows as they come into view. The state of an instance in a row that was destroyed is lost, as the state of any node of that row is today. `keep-rows` keeps it longer.
- Template cells of a data grid (`rfDataGridSetColumnTemplate`) and skin parts (`<part>-skin`) need a node per cell or part. They stay scoped components.

### 4.7 Hot reload

A components file that changes is defined again, as today. For each instance of it: the nodes it made are destroyed and the template is built again at the same place, with the same `Env` (the same props and slot templates) and the same instance id. So the state of the instance stays. The nodes inside are new, and so are the nodes of its slot content.

A file with errors keeps the old definition and warns, as today.

### 4.8 The load-time check

The check that runs once when markup loads (`b2c5ace3`) covers definitions and use sites as in 3.11. The parsed expressions of a template are kept in the definition and used for every instance; nothing is parsed per instance.

## 5. The Rust API

### 5.1 Define

Markup stays the first way: `ui.load_components(src)` and `ui.load_components_file(path)`, for both kinds.

New: a component whose template is code. One function, one info struct:

```rust
ui.define_component(&ComponentInfo {
    name: "avatar",
    props: "src='' initial='' size:int=40",   // the text of the props attribute
    state: "",
    actions: "pick",
    slots: "badge",                            // the names; "" is the default slot
    body: ComponentBody::Build(Box::new(avatar)),   // or ComponentBody::Markup(text)
    ..Default::default()
})?;

/// Runs once for each instance. It makes nodes and bindings; it does not run again.
fn avatar(cx: &mut ComponentCx) -> Result<(), Error> {
    let root = cx.add(None, "div")?;                 // None: at the place of the instance
    cx.ui().add_class(root, "avatar")?;
    cx.bind(root, "style", r#""width: " + size + "px; height: " + size + "px""#)?;
    let pic = cx.add(Some(root), "img")?;
    cx.bind(pic, "src", "src")?;                     // an expression over props, state and signals, as in a template
    cx.bind(pic, "on-click", "@pick")?;              // the caller's action
    cx.slot(Some(root), "badge")?;                   // the caller's content for this slot goes here
    Ok(())
}
```

- The function is the template, written as code. `cx.bind` takes what a template writes between braces, so props keep the cost model of part 4.2: constants are folded, paths are read directly.
- **It runs once per instance** (the SolidJS model). renderfi has no render-again-and-diff for components, and this design adds none: a change goes from a signal to its readers.
- For structure that depends on a prop, the function reads the value: `cx.value("size")`. That marks the instance: when this prop changes, the instance is built again in place (as a hot reload does; its state stays). This is correct and simple, and its cost is clear. Most components need only `cx.bind` and a `<show>`.
- `ComponentBody::Markup(text)` is `load_components` for one component with the name and props given as data. It is there so that a binding can define a component without building a `<component ...>` string.
- `scoped: true` in the info makes today's kind (the host node is then `cx.host()`).

### 5.2 Instantiate, update, find

```rust
let avatar: Instance = ui.instantiate(&InstanceInfo {
    component: "avatar",
    parent,
    index: None,                                  // None: the last child
    class: "avatar--me",
    style: "",
    args: &[
        Arg::value("size", 40),                   // a value that code can change later
        Arg::binding("src", "user.avatar"),       // what markup writes between braces: a path, an expression, "bind path"
        Arg::binding("on-pick", "\"profile.open:\" + user.id"),
        Arg::value("on-pick", "profile.open"),    // or a plain action name
        Arg::slot_markup("badge", "<span class=\"dot\"/>"),
        Arg::slot_nodes("", &[node_a, node_b]),   // nodes made in code, moved in
    ],
})?;

ui.set_args(avatar, &[Arg::value("size", 48)])?;   // update props
ui.instance_nodes(avatar);                          // the top nodes: Vec<NodeId>
ui.instance_of(node);                               // the innermost instance that made a node: Option<Instance>
ui.instance_info(avatar);                           // component, use site (file, line), the outer instance
ui.state(avatar, "open"); ui.set_state(avatar, "open", true);
ui.destroy_instance(avatar)?;                       // destroys its nodes
```

- **A value arg is a signal of the instance** (`#<id>.size`), so `set_args` can change it and only its readers follow. This is the one place where code pays more than markup: one signal per value arg of an instance that code made. Markup constants stay constants.
- A binding arg from code has the global scope (no `item`).
- `Arg::slot_nodes` puts finished nodes at the place of the slot once. A slot inside a `<show>` or `<repeat>` of the component needs `slot_markup` (a template); nodes there are a warning.
- **Markup text needs none of this**: `ui.load_markup("<avatar src={user.avatar} size={40}/>")` makes an instance from any language today's API reaches. `instantiate` is for typed values, for nodes as slot content, and for the handle.

### 5.3 Native widgets, composites and the builder

| kind | what it is | has a node | page CSS inside | use it for |
|---|---|---|---|---|
| component (new) | a template (markup or a function) built in place | no | yes | reuse of markup; ported React components |
| scoped component | a node type with a template | yes | no | widgets with a look of their own; libraries |
| native component (`scoped base="meter"`) | a native widget with a template over it | yes | no | drawing and input in code, labels in markup |
| composite (`Widgets::attach_composite`) | code for a scoped component type: popups, keys, `widget:` actions | yes | no | built-in style widgets |
| native widget (`register_native`, `rfRegisterType`) | a node that measures, paints and takes input itself | yes | it is one node | heavy or free drawing |

- A component of the new kind can **contain** all the others. It cannot **be** one: paint, measure, input and a `Composite` belong to a node.
- `Ui::build` (the `Builder`: describe the children, call again, changed parts are patched) is a different tool: it rebuilds from data in code. A function component does not use it for its own body, because its nodes are a range among siblings, not all children of a parent. A function component can call `ui.build` on a node it made.

## 6. The C API

The spec gets one handle, two enums, four structs, one callback and nine functions (`feature=components`). All bindings (C++, Python, Swift, AngelScript, QuickJS) get them from rf-gen. The sketch, in the spec's syntax:

```
handle RfInstance u64 own=weak "An instance of a component with no node of its own. 0 is no instance."

enum RfComponentArgKind int32_t "What one argument of an instance is."
  RF_COMPONENT_ARG_KIND_VALUE 0        "value: the value of a prop (code can change it later), or the name of an action for on-<action>."
  RF_COMPONENT_ARG_KIND_BINDING 1      "value: a string, what markup writes between the braces: a path, an expression, 'bind path', or for on-<action> a handler."
  RF_COMPONENT_ARG_KIND_SLOT_MARKUP 2  "value: a string of markup, the content of the slot `name` ('' is the default slot)."
  RF_COMPONENT_ARG_KIND_SLOT_NODES 3   "pNodes: detached nodes, moved to the place of the slot."
end

struct RfComponentArg stype=RF_STRUCTURE_TYPE_COMPONENT_ARG "One prop, action or slot of an instance."
  RfStructureType sType ""
  const void* pNext ""
  RfComponentArgKind kind ""
  const char* name "The prop, 'on-<action>', or the slot."
  size_t nameLength ""
  RfValue value ""
  const RfNode* pNodes len=nodeCount nullable ""
  uint32_t nodeCount ""
end

struct RfInstanceCreateInfo stype=RF_STRUCTURE_TYPE_INSTANCE_CREATE_INFO "Parameters for rfCreateInstance."
  RfStructureType sType ""
  const void* pNext ""
  const char* component "The name of the component."
  size_t componentLength ""
  RfNode parent "The node that gets the instance's nodes."
  RfBool32 hasInsertIndex ""
  uint32_t insertIndex ""
  const char* classes nullable "Added to the classes of the root element."
  size_t classesLength ""
  const char* style nullable "Put after the style of the root element."
  size_t styleLength ""
  const RfComponentArg* pArgs len=argCount nullable ""
  uint32_t argCount ""
end

fn rfCreateInstance   -> RfResult thread=owner  (context, const RfInstanceCreateInfo*, out RfInstance*)
fn rfSetInstanceArgs  -> RfResult thread=owner  (context, RfInstance, const RfComponentArg* pArgs, argCount)
fn rfDestroyInstance  -> RfResult thread=owner  (context, RfInstance)
fn rfGetInstanceInfo  -> RfResult thread=owner read  (context, RfInstance, out RfInstanceInfo*)   # component (RfTypeId), outer, parent, file, line, column, nodeCount
fn rfGetInstanceNodes -> RfResult thread=owner read  (context, RfInstance, inout count, out RfNode*)  # two-call idiom
fn rfGetNodeInstance  -> RfResult thread=owner read empty  (context, RfNode, out RfInstance*)     # RF_EMPTY: no component made this node

enum RfComponentBodyKind int32_t
  RF_COMPONENT_BODY_KIND_MARKUP 0    "markup: the template as text."
  RF_COMPONENT_BODY_KIND_CALLBACK 1  "build: a function that makes the nodes of each instance."
end

struct RfComponentInfo stype=RF_STRUCTURE_TYPE_COMPONENT_INFO "Parameters for rfDefineComponent."
  ... name, props, state, actions, slots (texts as in markup), doc, RfBool32 scoped,
  RfComponentBodyKind bodyKind, const char* markup, RfComponentBuildFn build, void* userData
end

callback RfComponentBuildFn -> RfResult thread=owner reenter=limited "Make the nodes of one instance. Called once per instance."
  in void* userData
  in const RfComponentBuildInfo* pInfo   # instance, parent, insertIndex
end

fn rfDefineComponent  -> RfResult thread=owner  (context, const RfComponentInfo*, out RfTypeId*)
fn rfBuildSlot        -> RfResult thread=owner  (context, RfInstance, name, parent, hasInsertIndex, insertIndex)  # inside the build callback
fn rfGetInstanceArg   -> RfResult thread=owner empty  (context, RfInstance, name, out RfValue*)   # inside the build callback: the instance is built again when it changes
```

How it follows the rules of the API:

- **One function and an info struct with enums.** There is one `rfCreateInstance` with a list of `RfComponentArg`, not `rfSetInstanceProp`, `rfBindInstanceProp`, `rfSetInstanceSlot`, `rfSetInstanceAction`. `rfSetInstanceArgs` takes the same struct.
- **No new ways for what exists.** Inside a build callback the host makes nodes with `rfCreateNode` (parent and index from `RfComponentBuildInfo`) and bindings with `rfBindProperty`. While the callback runs, `rfBindProperty` on a node of the instance can read the instance's props and state by name. State is a signal: `rfWriteSignals` and `rfGetSignal` with the path `#<instance id in hex>.<name>`, as for scoped components.
- **Reflection stays one list.** A component of the new kind is in the type registry with a mark that it has no nodes. So `rfEnumerateComponents`, `rfGetTypeInfo`, `rfGetPropertyInfo` and `rfGetEventInfo` list its props and actions for tools, and `docs/api.json` needs no second shape. `RfTypeInfo` says which kind it is.
- `rfLoadComponents` and `rfLoadComponentsFile` stay the way to load markup files, for both kinds.
- Error texts say what to do (`rfGetLastError`): "avatar has no prop 'sise'; its props are src, initial, size, ring".

`rfCreateInstance` is `thread=owner` at first. A queued form (`thread=any`, in a transaction) can follow when a host needs it.

C, the same avatar:

```c
RfComponentArg args[] = {
    { .sType = RF_STRUCTURE_TYPE_COMPONENT_ARG, .kind = RF_COMPONENT_ARG_KIND_VALUE, .name = "size", .nameLength = 4,
      .value = { .type = RF_VALUE_TYPE_INT, .integer = 40 } },
    { .sType = RF_STRUCTURE_TYPE_COMPONENT_ARG, .kind = RF_COMPONENT_ARG_KIND_BINDING, .name = "src", .nameLength = 3,
      .value = { .type = RF_VALUE_TYPE_STRING, .string = "user.avatar", .stringLength = 11 } },
    { .sType = RF_STRUCTURE_TYPE_COMPONENT_ARG, .kind = RF_COMPONENT_ARG_KIND_VALUE, .name = "on-pick", .nameLength = 7,
      .value = { .type = RF_VALUE_TYPE_STRING, .string = "profile.open", .stringLength = 12 } },
};
RfInstanceCreateInfo info = { .sType = RF_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .component = "avatar", .componentLength = 6,
                              .parent = row, .pArgs = args, .argCount = 3 };
RfInstance avatar;
rfCreateInstance(ui, &info, &avatar);

args[0].value.integer = 48;
rfSetInstanceArgs(ui, avatar, args, 1);   /* only the readers of size follow */
```

The bindings fill `sType` and the lengths, as for every struct.

## 7. Scripts

### 7.1 The rule stays: logic in script, frames native

A script never runs in a frame. This design keeps that: a template's expressions are evaluated natively. A component that is a script function (7.3) runs once per instance, when it is built, not per frame and not per change.

### 7.2 TypeScript: components are markup

The recommended way for a port: **one `.rfml` file per React component**, and the TypeScript of the component (its handlers, its fetches) in a `<script type="text/typescript">` section of that file or in a `.ts` file. The template's expression language is a strict subset of JavaScript, so `{count > 99 ? "99+" : count}` moves over from JSX unchanged.

```html
<!-- ui/parts/like-button.rfml -->
<component name="like-button" props="post:record" state="busy:bool=false" actions="liked">
  <script type="text/typescript">
    async function like(self: rf.Instance, a: rf.Action): Promise<void> {
      self.state.busy = true;
      await fetch("/api/like/" + self.arg("post.id"), { method: "POST" });
      self.state.busy = false;
      self.send("liked");                       // the caller's on-liked
    }
  </script>
  <button class={["like", post.liked && "like--on"]} disabled={busy} on-click="like">{post.likes}</button>
</component>
```

- One script for all instances, as today. A function gets the instance (`rf.Instance`; for a scoped component it gets the host node, as today). `RfScriptCallFn` gets the instance handle beside the node.
- `self.state.<name>` reads and writes the state of the instance (the signal `#<id>.<name>`). `self.arg(path)` reads what a prop shows now. `self.send(name)` sends an action of the component. These are a few lines of host glue on `rfGetSignal`, `rfWriteSignals` and the functions of part 6.

From script code, the generated binding has the functions of part 6:

```typescript
const avatar = ui.createInstance({
    component: "avatar",
    parent: row,
    args: { size: 40, src: rf.bind("user.avatar"), onPick: "profile.open" },
});
avatar.setArgs({ size: 48 });
```

(The binding turns the object into the list of `RfComponentArg`: a plain value is `VALUE`, `rf.bind(text)` is `BINDING`, `rf.markup(text)` and an array of nodes are slots, `onPick` is `on-pick`.)

### 7.3 A component defined in TypeScript

For a component that lives with its logic in one `.ts` file, the host has a helper (in `examples/quickjs`, not in the core):

```typescript
// ui/parts/avatar.ts
export const Avatar = rf.component("avatar", {
    props: { src: "", initial: "", size: 40 },      // the defaults give the kinds: string, string, int
    actions: ["pick"],
    template: rf.rfml`
      <div class="avatar" style={"width: " + size + "px; height: " + size + "px"}>
        <show when={src != ""}><img alt="" src={src} on-click="@pick"></show>
        <show when={src == ""}><span class="avatar-initials">{initial}</span></show>
      </div>`,
});

// somewhere else: checked by tsc
Avatar.create(row, { size: 48, src: rf.bind("user.avatar"), onPick: "profile.open" });
```

- `rf.component` calls `rfDefineComponent` with the markup body. `rf.rfml` is a tag that returns the text (an editor can color it).
- The template is still markup, evaluated natively. The object of props gives TypeScript the type of `Avatar.create`'s arguments, with no generated file.
- A function body is possible too (`build(cx) { ... }` instead of `template`), on `RF_COMPONENT_BODY_KIND_CALLBACK`. Then script runs once for each instance: fine for a dialog, wrong for 5 000 rows. The guide will say so.

### 7.4 Type checking of props

| where the component is defined | how TypeScript knows its props |
|---|---|
| in a `.ts` file with `rf.component` | inferred from the `props` object |
| in a `.rfml` file | a generated `components.d.ts` |

The generator reads the definitions through reflection (the props with their kinds, the actions, the slots) and writes:

```typescript
declare namespace rf {
    interface Components {
        "avatar": { src?: Arg<string>; initial?: Arg<string>; size?: Arg<number>; ring?: Arg<string>; onPick?: Action; class?: string; style?: string };
        "call-tile": { call: Arg<Record>; onOpen?: Action };
    }
}
```

`ui.createInstance` is typed on it: `createInstance<K extends keyof rf.Components>(info: { component: K; args: rf.Components[K]; ... })`. The generator is a mode of the host (`rf_qjs_host --components-dts ui/ > components.d.ts`), next to the `renderfi.d.ts` that rf-gen writes. A `record` or `list` prop is required (it has no empty value). The other props are optional: a prop without a default is empty, as today.

Markup itself is checked for every language, not by `tsc`: the load-time check (3.11) and rf-lsp report an unknown prop, a wrong kind and a missing `record` or `list` prop at the use site in a `.rfml` file, and complete the props of a component.

### 7.5 JSX

Not in this plan. Reasons:

- The stripper of the host erases types; it does not transform syntax. JSX needs a transform.
- JSX expressions are JavaScript. To keep them, script would run for every instance and every change, against the rule of 7.1. To make them native, a compiler would have to turn JavaScript into the expression language, which works only for a subset; a port would hit the edge of that subset all the time.
- The work of a port is the same without it: the JSX of a React component becomes a `.rfml` template once (the port-web-app skill does this today), and the expressions stay as they are.

If it is wanted later: the stripper can turn JSX into calls that build nodes once, inside a function component (the SolidJS way). (Decision 4: not planned.)

### 7.6 AngelScript

AngelScript gets the same functions from rf-gen, and script sections in components work as for TypeScript:

```angelscript
// in <component name="live-counter" state="count:int=0" props="step:int=1">
void inc(Instance self, Action a) {
    int n = int(self.getState("count").integer);
    self.setState("count", Value(int64(n + int(self.getArg("step").integer))));
}
```

```angelscript
InstanceCreateInfo info;
info.component = "avatar";
info.parent = row;
info.args.insertLast(ComponentArg("size", Value(int64(40))));
info.args.insertLast(ComponentArg("src", bindingArg("user.avatar")));
Instance avatar = ui.createInstance(info);
```

The exact shape follows the emitter's rules (`emit_angelscript.rs`); the add-script-language skill gets a line on instances.

### 7.7 The live editor (`--live`)

`examples/scripting/live_editor.h` loads a components file with `rfLoadComponentsFile` and applies the script with `rfReloadScript`. Both stay.

- A change of the script: `rfReloadScript`, as today. The state of each instance is in its state signals, so the counters keep their counts.
- A change of the template (another program saves the file): the component is defined again and each instance is built again in place (4.7). The instance handles and the state stay.
- The demo files (`examples/quickjs/live/counter.rfml`, `examples/angelscript/live/counter.rfml`) keep their count in props of the host node today. As components of the new kind they keep it in `state=`. One of the two demos should move, so that both kinds are shown and tested live.

## 8. Tools and tests

| tool | what changes |
|---|---|
| **inspector** (rf-inspect, rf-inspector) | The tree shows an instance as a row that groups its nodes: `‹avatar› screens/leaders.rfml:85`. It is a row of the view, not a node. Choosing it shows the props (what the caller wrote, and the value now), the state, the slots, and links to the definition and the use site. The path of the chosen node shows the chain of components. The protocol gets the instance of a node and an `Instance.get` call. "Save as component" writes the new kind by default. |
| **rf-testkit** | A locator `component("avatar")`: the root nodes of the instances. It chains like the others: `component("call-tile").has_text("Who wins?")`, `css(".scl-go").within(component("call-tile"))`. (CSS cannot name a component with no node.) |
| **template equivalence test** (`template_equivalence_tests.rs`) | The twin page gets one more way to write a subtree: as a component. The generator takes a random subtree, makes a definition of it (values become props, a child subtree becomes a slot, a list becomes a `list` prop), and uses it, also inside `<repeat>` rows and `<show>`s, with a `<repeat>` inside the component whose rows read a prop of the caller's row. After each random change the boxes and styles are compared with the written-out page, as today. A new check: the node counts are equal. This test is written **before** the feature is used in the port: it is the guard for the scope rules of part 4. |
| **load-time check** (`expr_load_tests.rs`) | Cases for definitions and use sites (3.11). |
| **rf-lsp, rf-complete** | Component names as tags, props as attributes with their kinds, go to definition, the use-site checks. |
| **speed and memory** | The test of part 10 becomes a kept test: written-out against component, with budgets (the same node count, build time within a few percent, bytes per instance). |
| **the guide tests** | New examples in `components.md` and `howto-markup-component.md` come from real files, as today. |

## 9. Migration of the port, and what the guide and skills will say

### 9.1 The avatar

Today, one of 44 (`ui/screens/leaders.rfml`, line 85; the styles are shortened here):

```html
<span class="lb-face"><span class="ig-face ig-face--bare"><div class="avatar" style="width: 40px; height: 40px; overflow: visible">
  <show when={item.hasAvatar}><img alt="" src={item.avatar} style="position: absolute; left: 2px; top: 2px; ..."></show>
  <show when={!item.hasAvatar}><div class="avatar-inner" style="position: absolute; inset: 2.5px; ...; font-size: max(var(--t-xs), 20px); z-index: 1"><span class="avatar-initials" style="font-size: max(var(--t-xs), 17px)">{item.initial}</span></div></show>
  <div class="avatar-ring" style="border-color: transparent; z-index: 2"></div>
</div></span></span>
```

The same block stands at lines 33 (48 px) and 147 (34 px), and in 15 more files with other sizes and field names. In `comments.rfml` and `people.rfml` Rust code writes the style strings into the rows (`item.faceStyle`, `item.initStyle`, `item.initText`), because the markup has no way to compute them from a size.

After (the definition is in 3.1, with the full styles of the web's `Avatar.tsx`):

```html
<span class="lb-face"><span class="ig-face ig-face--bare"><avatar src={item.avatar} initial={item.initial} size={40}/></span></span>
```

- The tree is the same, so `.lb-face .avatar` and the rest of the web's CSS still match.
- The sizes that depend on `size` (20 px and 17 px for 40; 24 and 20 for 48; 17 and 14 for 34; 32 and 27 for 64) are `size / 2` and `round(size * 0.42)` in one place, as in the React component.
- The Rust code that builds style strings for rows goes away: the rows carry `avatar` and `initial`.

### 9.2 The shelf spine

Today (`ui/screens/play.rfml`, lines 65 and 66), two lines that differ in one letter:

```html
<span class="eshelf-spine eshelf-spine--l" on-click={item.go}><span class="eshelf-spine-in"><span class="eshelf-spine-name" style={"font-size: " + item.nameSize}>{item.name}</span><text> </text><show when={item.tag != ""}><span class="eshelf-spine-tag">{item.tag}</span></show></span></span>
<span class="eshelf-spine eshelf-spine--r" on-click={item.go}><span class="eshelf-spine-in">... the same ...</span></span>
```

After:

```html
<!-- ui/parts/shelf-spine.rfml -->
<component name="shelf-spine" props="book:record side:enum(l|r)" actions="go">
  <span class={"eshelf-spine eshelf-spine--" + side} on-click="@go"><span class="eshelf-spine-in">
    <span class="eshelf-spine-name" style={"font-size: " + book.nameSize}>{book.name}</span><text> </text>
    <show when={book.tag != ""}><span class="eshelf-spine-tag">{book.tag}</span></show>
  </span></span>
</component>

<!-- play.rfml -->
<shelf-spine book={item} side="l" on-go={item.go}/>
<shelf-spine book={item} side="r" on-go={item.go}/>
```

`side` is a constant, so the `class` of each spine is a plain attribute, as today.

### 9.3 The others

| today | after |
|---|---|
| `<repeat each={cl.left}><include src="screens/call-tile.rfml"/></repeat>` (6 places; the file reads `item.*`) | `<repeat each={cl.left}><call-tile call={item}/></repeat>`; the file reads `call.*` and says so in `props="call:record"` |
| `<svg class="mood mood--bubble mood--waiting" viewBox="0 0 640 638" width="96" height="95.7" overflow="visible" aria-hidden="true"><include src="mood-parts.rfml"/></svg>` (33 places) | `<mood name="waiting" size={96}/>` |
| `<svg class="icon icon-Users" src="icons/users.svg" aria-hidden="true" width="12" height="12"/>` (507 places) | `<icon name="users" size={12}/>`, if the port wants it: it is one node either way |
| the sheet frame with its `entered` and `leaving` classes (26 files) | `<sheet-frame sheet={sheet.comments} tall>...</sheet-frame>` (3.5) |
| AnswerRow, EpisodeCard, BigCountdown, PosterFrame, CardFoot | one file each in `ui/parts/`, with the props of the React component |

`<include>` stays for what it is good at: a screen split into files (`shell.rfml` includes the screens).

Node counts on the Play screen, counted in the markup (`ui/screens/play.rfml` with its includes put in place): 905 elements, of which 133 `<show>` and 17 `<repeat>`. With components of the new kind the count is the same 905, by construction: no use site makes a node. (This is a count of the markup, not of a running app.)

### 9.4 The guide and the skills

- **`docs/guide/components.md`**: starts with the new kind (define, use, props, attributes to the root, slots, actions, state), then "Scoped components" with what is there today. One table like part 2 at the top.
- **`howto-markup-component.md`**: the steps for the new kind; the scoped style, parts and `:host` move to a second how-to ("a component with a style of its own").
- **`howto-choose-widget-kind.md`** and the **add-custom-widget** skill: the table of part 5.3. First question: "Does the page's CSS style its inside?" Yes: a component. No, it brings its own look: a scoped component.
- **port-web-app skill** (`SKILL.md` step 6, `mapping.md`, `react-state.md`):

| web | renderfi |
|---|---|
| a React component (global CSS, Tailwind, CSS files, styled by class names) | a `<component>`: the default. Keep the web's CSS as it is |
| `props` | `props=`; an object prop is `record`, an array prop is `list` |
| `className`, `style`, `...rest` on the root | nothing to write: they go to the root |
| `children`, a prop that holds JSX | `<slot/>`, `<slot name="..">` |
| `{cond && <X/>}` around children | `<show when={slots.x}>` |
| a callback prop (`onPick`) | `actions="pick"`, `on-pick=...`, `@pick` |
| `value` and `onChange` as a pair | a `bind` prop |
| `useState` in one component | `state=` |
| a component that renders itself (a tree) | the component uses itself inside a `<repeat>` or `<show>` |
| a web component with a shadow root | a `scoped` component |
| CSS modules, styled-components (class names that are unique per component) | a `<component>` with the generated or prefixed class names in the page's CSS. Use `scoped` only when the short names must stay and would clash |

The rule the skill has today, "rules that reach inside a component move into its `<style scoped>`", goes away for ported components. That rule is what made the port avoid components.

## 10. Measurements

One measurement was made for this document, with a scratch test (not committed): the avatar of the port (a box with an inner box, a text and a ring) in a row with a name, 5 000 times, with page CSS that uses `>`, `+`, `:first-child` and `:has()`. Release build, one thread, Linux x86-64, the second of two runs.

| written as | nodes | load | first update | idle frame | bytes per row |
|---|---|---|---|---|---|
| the markup written out | 30 001 | 19.7 ms | 67.2 ms | 0.0003 ms | 5 633 |
| today's scoped component (the host is the avatar's box) | 30 001 | 12.8 ms | 70.0 ms | 0.0003 ms | 6 766 |
| written out, each avatar inside a bare `<show when={on}>` | 35 001 | 65.5 ms | 82.8 ms | 0.0003 ms | 8 985 |
| written out as the rows of one `<repeat>` | 30 002 | 1.9 ms | 73.0 ms (builds the rows) | 0.0003 ms | 5 619 |
| the rows of a `<repeat>`, each with a scoped component | 30 002 | 1.8 ms | 84.2 ms (builds the rows) | 0.0003 ms | 6 598 |

What it says:

- **The target for the new kind is the first row** (and the fourth, in a `<repeat>`): the same nodes, the same times, the bytes plus one small record. This is to be shown with the same test in phase 1.
- **A hidden wrapper node costs much.** The third row is the cost of one node per instance that selectors do not see: 1 more node, 3 350 more bytes and a first update that is 23 % slower. (A `<show>` also keeps a template, so a wrapper made only for components would cost less than this, but not nothing: each such node has a style and a place in every tree walk.) This is why the design has no host node, not even a hidden one.
- **Today's scoped component adds no node when its host is the root box**, but 1 100 bytes per instance (its record: the node list, the prop values, the slot lists), and 4 % to 15 % on the first update. It builds faster from markup (12.8 ms against 19.7 ms) because it copies prepared nodes. So scoped components are not slow. The port cannot use them for another reason: the style scope.
- **Idle is free everywhere**, and stays so: the design adds no work per frame.

The counts of part 1 and of 9.3 come from the port's files (a script that counts tags and matches).

## 11. Choices not taken

| choice | why not |
|---|---|
| **A hidden host node** (like a `<show>`: `display: contents`, selectors do not see it). The handle would be a node, `ui.set(node, "size", 48)` would work, and the C API would need nothing new. | One more node per instance (part 10), against the port's "no wrapper nodes". Selectors that count children need the "seen children" path for every parent of an instance. And a node type whose properties are props brings back "the caller's expression is copied into a property", one more step on every change. |
| **Expand the text** (an `<include>` with parameters: replace names in the markup when the document loads). | Names clash: a prop expression with `item` would be captured by a `<repeat>` inside the component. No instance exists for state, for tools, for hot reload in place. |
| **Parameters for `<include>`** (`<include src=... size={40}/>`). | It gives props and nothing else: no slots, no actions, no state, no name, no check of the props. Then it would grow into a component by another name. |
| **A flag on today's component that turns the style scope off** (keep the host node, let page rules in). | The host is still a node of the type `avatar`: `.lb-face > .avatar` works only when the host carries the class, the HTML preset's rules for `div` do not apply to it, and a template with two roots or none cannot be written. It helps some cases, and the port would still hit the rest. |
| **Render again and diff** (React's model) for function components. | renderfi has no virtual tree by decision ([reactive-state.md](reactive-state.md)): changes go from a signal to its readers. A function that runs once and binds keeps that. |
| **A second element name** for the new kind. | Part 2. |

## 12. Build plan

Each phase ends with its tests green and its guide text written.

**Phase 1: markup (the port's biggest win).**

1. `scoped` on today's kind; the default becomes the new kind. Change the existing component files, examples, templates and tests (mechanical). Load errors that point from one kind to the other.
2. The scope chain (4.1): `Scope { item, instance }` in the builder, kept by `<show>`, `<repeat>` and slot templates.
3. Props (constants, paths, expressions; `record`, `list`, `bind`), with the folding and the computed-signal rule of 4.2.
4. Attributes to the root (3.4). Slots as templates, `slots.<name>` (3.5). Actions with `@name` (3.6).
5. `<show>`, `<repeat>`, `<include>` and components inside a template; a component that uses itself.
6. The instance record with the use site (4.5), used by warnings (3.11). The load-time check for definitions and use sites.
7. Tests: the equivalence test with components and equal node counts (written first), the load-check cases, the measurement of part 10 as a kept test.
8. The guide (`components.md`) and the port-web-app skill.

Then the port can replace the avatar, the mood face, the call tile, the spines and the sheet frame.

**Phase 2: state and tools.** `state=`; `ui.instance_of`, `instance_nodes`, `instance_info`; hot reload in place; the inspector's instance rows; the rf-testkit locator; rf-lsp and completion; the folder rule (if question 2 says yes); components from a URL.

**Phase 3: the code API.** `ui.instantiate`, `set_args`, `destroy_instance`; `define_component` with a function body; the spec entries of part 6 and rf-gen, so C, C++, Python and Swift have them; `c-and-bindings.md` and `howto-ui-without-markup.md`.

**Phase 4: scripts.** Script sections in components of the new kind (the instance handle in `RfScriptCallFn`); `rf.component`, `rf.rfml` and the `components.d.ts` generator in the QuickJS host; the AngelScript sample; one live demo moved to the new kind; `typescript.md` and the add-script-language skill.

**Phase 5: later, when measured need shows.** Prepared nodes for the parts of a template that read no props (build faster than written-out markup, as scoped components do); `@pick(value)` with a payload; slots with arguments (a React render prop: `<slot row={item}/>`); JSX.

## 13. Risks

| risk | what limits it |
|---|---|
| **Scope mistakes** (the wrong `item` in a slot, in a nested `<repeat>`, in a `<show>` built later). This is the hard part of the build. | The random equivalence test compares every case with the written-out page. It is written before the port uses the feature. |
| **Two kinds confuse writers and agents.** | One element, one table, and load errors that name the other kind and say what to change. The port skill gives one default. |
| **The default flip** breaks every existing `<component>` file. | Nothing is released. One mechanical change, and the load errors find what was missed. |
| **Global CSS reaches inside**, so class names can clash and a page rule can break a component. | This is what the port asked for, and what the web does. A component that must be safe from the page is `scoped`. |
| **No host node means no node handle for the instance.** Code that wants "the avatar node" gets the root element; `a.node` of an action is the inner node. | `ui.instance_of(node)`, and the convention the port has already: the row's key in the action name. |
| **A prop expression read many times** is computed many times. | The computed-signal rule (4.2). The speed test has a case for it. |
| **Attributes that go to the root** surprise with several roots, or hide a mistyped prop. | The `root` mark, and the load warning for an attribute that is neither a prop nor a property of the root. |
| **Hot reload in place** without a host must find the instance's nodes. | The record keeps the top nodes. If a case is too hard, the page that uses the component is built again (the reload of a markup file today). |
| **Function components in script** run script for each instance. | The guide says: markup bodies for rows, function bodies for single things. The bench of the hosts gets a case. |
| **Core size.** | The new kind is in the `components` feature. Most of it replaces special cases of today's kind (slots that move nodes, no `<repeat>` inside) with the normal builder. The helpers for TypeScript are in the host, not in the core. |

## 14. Decisions

The user approved the design on 2026-12-01, with these answers to the open questions:

1. **The default kind.** `<component>` is the new kind (no node, no style scope). Today's kind is `<component scoped>`.
2. **How a screen finds its components.** `<link rel="component" href="parts/avatar.rfml"/>` stays, and the folder rule `<link rel="components" href="parts/"/>` is added (a tag that is not known is looked up as `parts/<tag>.rfml`). It is in phase 2, or in phase 1 if it is cheap.
3. **The caller's `item` inside a component.** Not visible. A row goes in as a prop (`<call-tile call={item}/>`).
4. **JSX.** None. A React component becomes a `.rfml` file, or an `rf.rfml` tagged template in a `.ts` file.
5. **Names.** They stay: `Instance` / `RfInstance`, `instantiate` / `rfCreateInstance`, `Arg` / `RfComponentArg`.

## 15. Phase 1 as built

Phase 1 is built (2026-12-01). The guide page is [../guide/components.md](../guide/components.md). The code is `crates/renderfi/src/open_component.rs` and `crates/renderfi/src/assets/refs.rs`.

### What works

- `<component>` with no node of its own is the default kind, and `scoped` is the word for the other kind. Each kind points to the other in its errors.
- Props: constants, paths, expressions, and the kinds `record`, `list` and `bind`.
- `class`, `style` and other attributes go to the root. The mark `root` names the root of a template with more than one top element.
- Slots: default, named, fallback, `{slots.name}`, in a `<show>` and in a `<repeat>` of the template.
- Actions: `@name`, with a name, an expression or a handler of the caller, also passed on through components.
- `<show>`, `<repeat>`, `<include>` and components in a template. A component can use itself in a `<show>` or a `<repeat>`.
- The folder rule `<link rel="components" href="parts/"/>`.
- Errors of the load for a definition and for a use. A problem in a component names each use around it. `ui.component_uses(node)` gives the same chain.

### What was built differently

**The document gets the content of a use. The build of the nodes does not.**

Part 4.1 planned a build with an environment. Part 11 gave a reason against a copy of text: names clash. The build showed a stronger reason for the document. The HTML preset reads the document to make lines, text pieces and spaces. With the uses in place, the document is the written-out document. Thus each code path gives what written-out markup gives, with no rule for components in it. The step is the one that puts `<include>` files in place.

The names do not clash, for these reasons:

- The step knows the grammar of expressions. It replaces a prop only at the position of a name. It does not touch a text in quotes, and it does not touch the key of an option.
- An expression of the caller goes in brackets. A constant goes in as a literal. A path goes in as a path.
- A row of the caller has the number of its `<repeat>`. In a `<repeat>` of the template, `item$1` is the row of the repeat one step out. The scope of a row keeps the rows around it for such names.

**The record of a use is small.** It is one entry for each top node of a use: the component, the file and the position of the use, and the use around it. There is no `Env` at run time and no instance id. State needs an id: that is phase 2.

**The load makes plain attributes of constants.** It computes each expression that has only constants. A `<show>` with a constant condition is not a node. The computed signal for an expression that more than one binding reads is not built: each reader contains the expression.

**Spaces in HTML.** `<icon/>` can be inline or a block, and the parser cannot know which. Thus it leaves the spaces at the edges of each element that is not an HTML element (`ParseOptions::defer_flow`). With the uses in place, `rf_markup::finish_flow` collapses them. Then texts side by side become one text, as the parser makes them.

**A component that uses itself** stays in the document as a use. The template of the `<show>` or `<repeat>` around it puts it in place at its build, one step each time, and keeps the result.

**Hot reload.** A change of a components file builds the pages from files again. The reload in place of one use is phase 2.

### Not in phase 1

- `state=` and a `<script>` section
- a `bind` prop that the use does not give
- the handle and the function component for code (phase 3)
- the rows of the inspector and the locator of rf-testkit (phase 2)
- a warning for a CSS rule that names a component with no node as a type

### Measured

The kept test is `crates/renderfi/tests/component_cost.rs`: the avatar 5 000 times, written out and as a component, in the markup and in the rows of a list.

| written as | nodes | bindings | load | first update (two runs) | idle frame | bytes for each row |
|---|---|---|---|---|---|---|
| written out | 30 001 | 0 | 23.1 ms | 48.5 and 54.5 ms | 0.0002 ms | 5 729 |
| component | 30 001 | 0 | 35.6 ms | 51.6 and 57.4 ms | 0.0002 ms | 5 834 |
| written out, in the rows of a list | 30 002 | 5 000 | 1.8 ms | 64.2 and 63.9 ms | 0.0002 ms | 5 715 |
| component, in the rows of a list | 30 002 | 5 000 | 1.9 ms | 79.0 and 59.6 ms | 0.0003 ms | 5 730 |

- The node counts and the binding counts are equal. The test checks them.
- A use in the rows of a list costs 15 bytes more than written-out markup, and no time: the template of the list gets the content of the use one time.
- A use that the markup has 5 000 times costs 105 bytes more: the note of the use. The budget of the test is 128 bytes.
- Such a use also costs 2.5 microseconds more at the load.
- The times of the first update change from run to run more than the two ways differ.
- An idle frame does no work for a use.

The random test `component_equivalence_tests.rs` takes parts of random HTML pages out into components. It compares the boxes, the styles and the node counts with the written-out page after each change of the lists, conditions and values. The avatar and the shelf spine of the port are cases of it.
