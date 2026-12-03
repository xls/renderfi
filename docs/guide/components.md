# Components

A component is a piece of UI that you design one time in markup. Then you use it by name as many times as you want: `<avatar initial="A" size={40}/>`.
Behavior stays in the app (actions), in native code that you attach, or in a `<script>` section that a script host of the app runs.

There are two kinds. Each kind is a `<component>` element with the same `name`, `props`, `actions` and slots.

| | **component** (the default) | **scoped component** (`scoped`) |
|---|---|---|
| like | a function component of React | an HTML custom element with a shadow root |
| a node of its own | no: a use is the nodes of its template | yes: the host, a node type (`card`) |
| the page's CSS inside | yes, all of it | no: only inherited properties, variables and `::part()` |
| `<style scoped>`, `:host`, `part=` | no | yes |
| props | the caller's expressions | properties of the host node |
| from code | markup: `ui.load_markup("<avatar .../>")` | a node: `ui.add`, `ui.set` |
| `base=` (a native widget with a template), a `Composite`, `state=`, a `<script>` | no (they need a node) | yes |
| use it for | parts of a ported web or React app, and parts whose look the page's CSS gives | widgets with a look of their own that the page must not break, and libraries |

Step by step: [How to make a reusable component in markup](howto-markup-component.md). To choose between a component and a widget in code: [Choose](howto-choose-widget-kind.md).

## Define and use

```html
<box class="people" style="flex-direction: row; gap: 8; padding: 8">
  <style>
    .people .avatar { align-items: center; justify-content: center; border-radius: 99; background-color: #2f333b }
    .people > :first-child { border-width: 2; border-color: #e0a040 }
  </style>
  <component name="avatar" props="initial size:int=40">
    <box class="avatar" style={"width: " + size + "; height: " + size}>
      <text class="avatar-initial">{initial}</text>
    </box>
  </component>
  <avatar initial="A"/>
  <avatar initial="G" size={56}/>
</box>
```

- `<component name="avatar">` defines the component. Its name has lowercase letters, digits and `-`. It cannot be the name of an element.
- **A use makes no node.** The nodes of the template replace `<avatar initial="A"/>`. The tree above is `box.people > box.avatar > text`, two times. There is no `avatar` node.
- **The page's CSS styles the inside.** Each selector sees the same tree as for written-out markup: `.people .avatar` matches, and `.people > :first-child` is the box of the first avatar.
- `props` are the attributes of a use. `{initial}` reads one in the template, in text and in `attr={...}`.
- The top of the template can have one element, more than one, or none (only a `<show>`, only a `<slot>`). All of them go into the parent of the use, in order.

A ported React component becomes this kind: see [porting from the web](porting-from-the-web.md#components) and the port-web-app skill.

## Props are the caller's expressions

A prop is what the place of the use wrote for it. The template reads it by name, in each [expression](state.md#expressions).

| written at the use | what the template gets | what it costs |
|---|---|---|
| `size="40"`, `size={40}`, nothing (the default) | a constant | nothing. The load computes each expression that has only constants. `{"width: " + size}` is then a plain attribute, with no binding |
| `name={user.name}`, `initial={item.initial}` | the path of a signal | the binding of the template reads that signal directly, as written-out markup does |
| `label={count > 99 ? "99+" : count}` | the expression | the expressions of the template that read it contain it |
| `user={item}`, `user={session.user}` (kind `record`) | a path whose fields the template reads: `{user.name}` | as a path |
| `rows={item.tags}` (kind `list`) | the path of a list: `<repeat each={rows}>`, `len(rows)` | as a path |
| `value={bind form.name}` (kind `bind`) | a signal to read and write | as a path |

```html
<box style="flex-direction: column; gap: 4">
  <component name="person-row" props="person:record tags:list rank:int=0 tone:enum(calm|loud)">
    <box class={["person", tone]} style="flex-direction: row; gap: 6">
      <text>{rank}. {person.name}</text>
      <repeat each={tags}><text class="tag">{item.label}</text></repeat>
    </box>
  </component>
  <repeat each={people}>
    <person-row person={item} tags={item.tags} rank={item.rank + 1} tone="loud"/>
  </repeat>
</box>
```

- Kinds: `string` (the default), `int`, `float`, `bool`, `color`, `length`, `edges`, `enum(a|b|c)`, `bind`, `record` and `list`.
- Write a default with `=`: `size:int=40`, `label='No name'`. Without a default a prop is empty, 0, false, or the first word of an enum.
- The load checks each constant: `size="big"` for an `int` is an error of the load.
- A use must give each `record` prop and each `list` prop, as a path.
- **The template does not see the names of the place that uses it.**
- The template sees its props and the signals of the page. In its own `<repeat>` elements it sees `item`.
- To read the row of a `<repeat>` around the use, the caller gives the row: `person={item}`.
- The caller's expression keeps its own rows. In the example, `rank={item.rank + 1}` is the row of `people`. This stays true inside the `<repeat each={tags}>` of the template.
- In a quoted attribute of the template, braces are plain text, as in all markup. Write `class={"row-" + tone}`, not `class="row-{tone}"`.
- `class`, `style`, `id`, `slot`, `root`, `item` and `slots` cannot be names of props.

## class, style and other attributes

Some attributes of a use are not a prop, not an `on-<action>` and not `slot`. They go to the **root element** of the template. A React component passes `className` and the other attributes to its root in the same way:

- `class` is added to the classes of the root.
- `style` comes after the style of the root, thus the caller wins. A style with no value adds nothing: the two are joined only if each of them has a value.
- Each other attribute (`id`, `aria-label`, `on-click`) is set on the root.

```html
<box style="flex-direction: row; gap: 6">
  <component name="chip" props="label">
    <box class="chip" style="padding: 2 8; border-radius: 99"><text>{label}</text></box>
  </component>
  <chip id="first" class="chosen" style="padding: 4 12" aria-label="The first chip" label="One"/>
  <chip class={["plain", user.vip && "gold"]} label="Two"/>
</box>
```

- With one element at the top of the template, that element is the root.
- With more than one, mark one: `<box class="body" root>`. Without a mark, an attribute that is not a prop is an error of the load.
- If the root is a use of a different component, the attributes go on to the root of that component.

## Children and slots

The children that you write in a use go to the `<slot/>` of the template. A child with `slot="name"` goes to `<slot name="name"/>`. If the use gives nothing for a slot, the content of the `<slot>` element shows.

```html
<box style="flex-direction: column; gap: 8">
  <component name="panel" props="heading">
    <box class="panel" style="flex-direction: column; gap: 4; padding: 8">
      <text style="font-weight: bold">{heading}</text>
      <slot><text>Nothing here yet.</text></slot>
      <show when={slots.buttons}>
        <box class="footer" style="flex-direction: row; gap: 4"><slot name="buttons"/></box>
      </show>
    </box>
  </component>
  <panel heading="Files">
    <repeat each={files}><text>{item.name}</text></repeat>
    <button slot="buttons" on-click="files.open"><text>Open</text></button>
  </panel>
  <panel heading="Empty"/>
</box>
```

- **The content of a slot is the caller's markup, with the caller's names.** `{item.name}` above is a row of `files`. It does not see the props of `panel`.
- The build puts the content at the position of the `<slot>`. A `<slot>` can be in a `<show>` of the template. Then the content is there while the condition is true.
- A `<slot>` can also be in a `<repeat>` of the template. Then the content is built one time for each row.
- If the use gave content for the slot `buttons`, `{slots.buttons}` is true. `slots.default` is the slot with no name.
- `{slots.buttons}` is a constant of the use: the second panel above has no footer box.
- There is no slot node.
- A child for a slot that the template does not have is an error of the load.

## Actions the caller names

A component says which actions it sends: `actions="pick"`. A use names the action, as for each `on-*` attribute. In the template, `@pick` is what the use wrote.

```html
<box style="flex-direction: column; gap: 4">
  <component name="answer-row" props="answer:record" actions="pick close">
    <box class="answer" style="flex-direction: row; gap: 6">
      <button on-click="@pick"><text>{answer.text}</text></button>
      <button on-click="@close"><text>x</text></button>
    </box>
  </component>
  <repeat each={answers}>
    <answer-row answer={item} on-pick={"quiz.pick:" + item.id} on-close={quiz.open = false}/>
  </repeat>
</box>
```

- `on-pick="quiz.pick"` is a name.
- `on-pick={"quiz.pick:" + item.id}` is an expression of the caller that gives the name. The id of the row is in it.
- `on-close={quiz.open = false}` is a handler that writes a signal. See [events and actions](markup.md#events-and-actions).
- An action that the use does not name sends nothing.
- The action comes out of the node that has the handler (the button). There is no host node. The app knows the row from the name.
- A component passes an action on to a component in its template: `<answer-row on-pick="@pick"/>`.

## Two-way binding through a prop

A prop of kind `bind` is a signal of the caller. The template reads it and writes it. `{bind value}` in the template is a two-way binding to it, and a handler can write it.

```html
<box style="flex-direction: column; gap: 6">
  <component name="field" props="label value:bind">
    <box class="field" style="flex-direction: row; gap: 6">
      <text>{label}</text>
      <input text={bind value}/>
      <button on-click={value = ""}><text>Clear</text></button>
    </box>
  </component>
  <field label="Name" value={bind form.name}/>
  <text>Hello, {form.name}</text>
</box>
```

In a row, `value={bind item.title}` is the field of that row.

## show, repeat and components inside

The template is plain markup. `<show>`, `<repeat>`, `<include>` and other components work in it, and they read the props.

A component can use **itself** in a `<show>` or in a `<repeat>`: a comment with its replies, a tree.

```html
<box style="flex-direction: column">
  <component name="branch" props="node:record">
    <box class="branch" style="flex-direction: column; padding-left: 12">
      <text>{node.title}</text>
      <repeat each={node.kids}><branch node={item}/></repeat>
    </box>
  </component>
  <repeat each={tree}><branch node={item}/></repeat>
</box>
```

The lists are `tree`, `tree.<key>.kids`, `tree.<key>.kids.<key>.kids` and so on: a list below a row.

Some `<show>` elements have a condition that is a constant of the use. Such a `<show>` is not a node: its content is there, or nothing is there.

## Files and folders

You define the two kinds in the same ways: see [Where components come from](#where-components-come-from). For a port with one file for each component there is also a **folder rule**:

```html
<box class="app">
  <link rel="components" href="parts/"/>
  <text>The components of the folder parts have a name from here on.</text>
</box>
```

Then the load looks up a tag that is not an element as `parts/<tag>.rfml`, one time. It defines the components of that file. Put the link in the first markup that the app loads. Then a screen has no line for each component: it reads like JSX.

- The file `parts/avatar.rfml` defines the component `avatar`. Use one file for each component.
- If the HTML preset is on, the parser reads a components file as HTML. A file that starts with `<link rel="preset" href="html">` is HTML too.
- A component with no node is a part of the pages that use it. A change of a components file in a watched folder thus builds the pages from files again.
- In an HTML page the spaces around a use collapse as around the content of the component. `Save <icon/> now` keeps a space on each side of an inline icon.
- A document that is not trusted ([security](../security.md)) does not use the components of the app: a tag of it is an element or an error.

## Mistakes and warnings

Mistakes are errors of the load. Each error has the file, the position, and a text that says what to do.

In a definition:

- an expression that does not parse (also in a `<show>` that is false)
- `item` outside a `<repeat>` of the template
- `@name` for an action that is not in `actions`
- a thing of the other kind: `<style scoped>`, `base=`, `state=`, a default such as `role="group"`

At a use:

- a constant of the wrong kind
- a `record` or `list` prop that is missing or is not a path
- a field of a prop that got a constant: `{user.name}` with `user="x"`
- an attribute that is not a prop, for a template with no root
- a child for a slot that is not there
- a component that uses itself outside a `<show>` and outside a `<repeat>`

A problem in a component names the use, through each component around it:

```text
could not set 'width' of <box>: ... (in <bar>, used at parts/panel.rfml:2:8, in <panel>, used at page.rfml:14:3)
```

In code, `ui.component_uses(node)` gives the same chain for a node, with the innermost use first. `ui.component_kind(name)` gives the kind. `ui.open_components()` gives the names of the components with no node.

```rust
// from: crates/renderfi/examples/guide_components.rs#open
/// A component without `scoped` has no node of its own: a use is the
/// markup of its template, in the place of the use. Props are the
/// caller's expressions, and the page's CSS styles the inside.
const AVATAR: &str = r##"
<component name="avatar" props="initial size:int=40" actions="pick">
  <box class="avatar" style={"width: " + size + "; height: " + size} on-click="@pick">
    <text class="avatar-initial">{initial}</text>
    <slot/>
  </box>
</component>"##;

pub fn avatars() -> (usize, Vec<String>, Option<ComponentKind>) {
    let mut ui = base_ui();
    ui.load_components(AVATAR).unwrap();
    ui.set_list("people", vec![Row::new("ada").with("initial", "A"), Row::new("grace").with("initial", "G")]);
    let root = ui
        .load_markup(
            r##"<box class="people" style="flex-direction: row; gap: 6">
                  <repeat each={people}>
                    <avatar class="round" initial={item.initial} size={32} on-pick={"people.open:" + item.initial}/>
                  </repeat>
                </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    assert!(ui.take_warnings().is_empty());
    // the tree is the markup written out: each row is the box of the template,
    // with the class of the use and the action the use named
    let rows = ui.select(".people > .avatar.round").unwrap();
    assert_eq!(ui.get(rows[1], "on-click").unwrap().as_str(), Some("people.open:G"));
    // which component made a node, and where the use is written
    let uses = ui.component_uses(rows[0]);
    (rows.len(), uses.iter().map(|u| u.component.clone()).collect(), ui.component_kind("avatar"))
}
```

## Not built yet

These parts are not built for a component with no node of its own. The design and the plan are in [docs/design/components-unscoped.md](../design/components-unscoped.md).

- `state=` and a `<script>` section. Keep the state in a signal of the page and give it as a `bind` prop, or make the component `scoped`.
- A handle for a use from code (`ui.instantiate`, `rfCreateInstance`), and a component that is a function. From code, use markup: `ui.load_markup("<avatar initial={user.initial}/>")` works in each language.
- A `bind` prop that the use does not give.
- The inspector shows the nodes of a use as plain nodes. `ui.component_uses` knows their source.

## Scoped components

A scoped component is a node type with a template, slots and a style scope, like an HTML custom element with a shadow root.

```html
<box style="flex-direction: row; gap: 8; padding: 8; align-items: flex-start">
  <component name="card" scoped props="title subtitle=''">
    <style scoped>
      :host { flex-direction: column; gap: 4; padding: 10; border-radius: 8; background-color: #2a2d34 }
      .title { font-weight: bold }
    </style>
    <text class="title">{title}</text>
    <text>{subtitle}</text>
    <slot/>
  </component>
  <card title="Mercury" subtitle="Closest to the Sun"/>
  <card title="Mars" subtitle="The red planet"><text>Fourth planet.</text></card>
</box>
```

- `<component name="card" scoped>` makes a new node type, `card`. Markup, CSS (`card { ... }`), `Ui::add`, the C API, reflection, the inspector, screen readers and [rf-testkit](testing.md) see it like each other type.
- `props` are the attributes of a card. `{title}` shows one in the template.
- The children that you write in `<card>...</card>` go to the `<slot/>`.
- `<style scoped>` styles only the inside of the component.

The other sections of this page are about scoped components. Two sections are for the two kinds: [Where components come from](#where-components-come-from) and [Names for packages](#names-for-packages).

### Defining a component

| attribute of `<component>` | meaning |
|---|---|
| `name` | The type name: lowercase letters, digits and `-`. It may not be a type that exists (except a component of the same name: that is a new definition). |
| `props` | The props, separated by spaces: `name`, `name:kind`, `name=default`, `name:kind=default`. A default with spaces is quoted: `label='No name'`. |
| `actions` | The actions it sends, separated by spaces: `actions="visit close"` gives the type `on-visit` and `on-close` properties. |
| `base` | The type it derives from. Default `box`. A native widget type makes a [native component](#behavior-in-code). |
| `doc` | The type's documentation, for tools. |
| anything else | A new default of a property of the base type: `role="group"`, `focusable`, `class="card"`, `on-click="card.open"`, `style="padding: 8"`. |

Prop kinds: `string` (the default), `int`, `float`, `bool`, `color`, `length`, `edges` and `enum(a|b|c)`. Without a default a prop is empty, 0, false, transparent, `auto`, or the first word of an enum.

```html
<box>
  <component name="task" scoped props="label done:bool count:int=0 tint:color=#4a8cff size:enum(small|large)=small" role="listitem">
    <text>{label} ({count})</text>
  </component>
  <task label="Write the docs" count="3" done/>
</box>
```

A prop with the name of a property the base type has already (`label`, `color`, `value` of a native type) is that property: the template shows it, and it keeps its own meaning.

### The template

Everything inside `<component>` but `<style>` is the template. It is built **once**, when the component is defined, into a list of prepared nodes. Each instance is a copy of that list: nothing is parsed or checked again.

`{name}` with the name of a prop shows the prop, in an attribute or in text, also inside a longer value:

```html
<box>
  <component name="file-row" scoped props="name size:int=0">
    <box class="row file-{name}"><text>{name} ({size} KB)</text></box>
  </component>
  <file-row name="report" size="12"/>
</box>
```

- In a quoted attribute value, a brace pair that does not name a prop is plain text. In text content and in `attr={...}`, braces are bindings as everywhere: a prop, a state, a [signal](state.md), or an expression over them (`{size > 1000 ? "big" : "small"}`).
- `attr={name}` works too. `attr={a.path}` that is not a prop is a [data binding](markup.md#data-binding), as everywhere.
- A component can have **state** of its own (`state="open:bool=false"`), props of kind **bind** that read and write a signal of the page (`props="value:bind"`), and handlers that write them (`on-click={open = !open}`). See [state of a component](state.md#state-of-a-component).
- `style="--gap: {gap}px"` and `--gap="{gap}px"` set a custom property on a node of the template from a prop.
- When a prop changes (from code, a data binding, the C API, a transaction), only the nodes that show it change, and the next frame lays out only those.
- Not inside a template yet: `<repeat>` and `<include>` (put them in a slot), and a component that uses itself.

### Slots

The children of a component node in markup (or appended in code) are its **light children**. They go to the slots of the template:

- `<slot/>` is the default slot: it takes the children without a `slot` attribute.
- `<slot name="actions"/>` takes the children with `slot="actions"`.
- What is inside a `<slot>` is its fallback: it shows while the slot is empty.
- A child whose slot does not exist is not shown.

```html
<box>
  <component name="panel" scoped props="heading">
    <text style="font-weight: bold">{heading}</text>
    <box class="body"><slot><text>Nothing here yet.</text></slot></box>
    <box class="footer" style="flex-direction: row"><slot name="buttons"/></box>
  </component>
  <panel heading="Files">
    <text>report.pdf</text>
    <button slot="buttons"><text>Open</text></button>
  </panel>
</box>
```

There is no slot node: the children take the slot's place in its parent, so the layout is the same as if they were written there. They stay the page's nodes: the page's CSS styles them, the page's actions and ids work as before, and `Ui::component_children(card)` lists them.

### Scoped style

A `<style scoped>` inside `<component>` applies to the component's own nodes only, and the page's rules do not reach them. So a component can use short class names (`.title`) without clashing with the page.

| selector | in | matches |
|---|---|---|
| `.title` | the component's scoped style | `.title` inside this component only |
| `:host` | the component's scoped style | the component node itself |
| `:host(.wide)` | the component's scoped style | the component node when it has class `wide` |
| `card` | any page sheet | the component node, from outside |
| `card::part(subtitle)` | any page sheet | the node inside a card that has `part="subtitle"` |

What reaches the inside from outside:

- **Inherited properties** (`color`, `font-size`, `font-family`, ...) and **CSS variables** set on the component node or above it. A theme reaches every component this way.
- **Parts**: nodes the template marks with `part="name"`, through `::part(name)`.

When rules from outside and from inside set the same property, the outside wins, as in browsers: a page rule for `card` beats `:host`, and `card::part(x)` beats the component's own rule for that node, whatever their specificity.

```html
<box id="page">
  <style>
    #page { color: #d8dbe0; --rf-accent: #e0a040 }
    card::part(subtitle) { color: #a0b4d0 }
    card.chosen { border-color: #e0a040 }
  </style>
  <component name="card" scoped props="title subtitle">
    <style scoped>
      :host { padding: 10; border-width: 1; border-color: #3a3f48 }
      .title { font-weight: bold; color: var(--rf-accent) }
      .sub { color: #8a909a }
    </style>
    <text class="title">{title}</text>
    <text class="sub" part="subtitle">{subtitle}</text>
  </component>
  <card class="chosen" title="Earth" subtitle="Home"/>
</box>
```

Plain `<style>` blocks inside `<component>` are not scoped: they apply to the whole UI.

Cost: scoping is a number per node (the instance whose template made it, `Node::host`) and a number per rule (the component's type id). The cascade compares two numbers; no selector is rewritten and nothing is copied per instance.

### Actions

A component says which actions it sends (`actions="visit"`). Inside the template, a handler written `@name` sends that action:

```html
<box>
  <component name="planet-row" scoped props="name" actions="visit">
    <text>{name}</text>
    <button on-click="@visit"><text>Visit</text></button>
  </component>
  <planet-row name="Mars" on-visit="planet.visit"/>
</box>
```

The click comes out of the component node: the action's name is the node's `on-visit` value (`planet.visit`) and its `node` is the component node, so one handler serves every row. A component inside a component can pass an action on: `<badge on-tap="@visit"/>` in the card's template. An `@` action whose instance has no value is dropped.

The actions are events of the type in reflection (`TypeInfo::events`, `rfGetEventInfo`).

## Where components come from

| where | how |
|---|---|
| a string in code | `ui.load_components(src)` (C: `rfLoadComponents`): one or more `<component>` elements. Returns the new types. |
| the same markup | a `<component>` anywhere in markup given to `load_markup` is defined before the rest is built, and does not count as the root. |
| a file | `ui.load_components_file("ui/card.rfml")` (C: `rfLoadComponentsFile`), or `<link rel="component" href="card.rfml"/>` in markup. |
| a bundle | the same paths, with a bundle as the [asset source](assets.md). |
| a URL | `<link rel="component" href="https://.../card.rfml" name="card"/>`: see below. |
| an included file | the `<component>` elements of an `<include>`d file are defined too. |
| a folder | `<link rel="components" href="parts/"/>`: a tag that is not an element is looked up as `parts/<tag>.rfml`. See [Files and folders](#files-and-folders). |

The example in [examples/components](../../examples/components) works this way: `main.rfml` links `badge.rfml` and `card.rfml`, and the card's template uses the badge. Run it with `cargo run --release -p renderfi --example components`, and edit `card.rfml` while an app shows it to see the cards change.

**From the network.** A file from a URL loads without blocking. Until it arrives, `card` is a plain box: nodes made from markup keep their attributes aside and show their children. When the file arrives, the type gets its props and template, and every such node becomes a real instance, with its attributes and children. The name comes from `name="..."`, else from the file name (`card.rfml` defines `card`).

**Hot reload.** A components file read from a folder (`DirAssets`, or `RF_ASSETS_DIR`) is watched. When it changes, its components are defined again and every instance is made again in place: the node ids of the instances stay, and so do their props and their light children. Only the nodes inside the instances are new. A file with errors keeps the old definition and warns with the file and line.

## Names for packages

A component name can start with a package name and a colon: `mylib:card`. Two packages can then both have a `card` without a clash. The package name follows the same rules as the name (lowercase letters, digits and `-`), and there is one colon, between the two.

```html
<component name="mylib:card" scoped props="title">
  <text class="title">{title}</text>
</component>
<box>
  <mylib:card title="Hello"/>
</box>
```

- In CSS, escape the colon, as on the web: `mylib\:card { padding: 8 }` (`mylib\3A card` works too). A plain `mylib:card` would be the type `mylib` with the pseudo-class `:card`.
- In code the name is written as it is: `ui.add(Some(parent), "mylib:card", "")`, `rfAdd(ui, parent, "mylib:card", "")`, and in queries and test selectors `ui.select("mylib\\:card")` (the CSS escape again).
- There is no import or alias yet: a markup file writes the full name.

### In code

```rust
// from: crates/renderfi/examples/guide_components.rs#define
/// A component is designed once, in markup, and then used by its name.
/// `load_components` registers the type: from here on `<card>` works in
/// markup, CSS, reflection, `Ui::add` and the C API.
const CARD: &str = r##"
<component name="card" scoped props="title subtitle='' moons:int=0" actions="visit" role="group">
  <style scoped>
    :host { flex-direction: column; gap: 4; padding: 10; border-radius: 8; width: 150; background-color: #2a2d34 }
    .title { font-weight: bold }
    .sub { color: #8a909a }
    .actions { flex-direction: row; gap: 4 }
  </style>
  <text class="title">{title}</text>
  <text class="sub" part="subtitle">{subtitle} · {moons} moons</text>
  <slot><text class="sub">No notes.</text></slot>
  <box class="actions">
    <slot name="actions"/>
    <button on-click="@visit"><text>Visit</text></button>
  </box>
</component>"##;

pub fn cards(ui: &mut Ui) -> Result<NodeId, Vec<renderfi::Diagnostic>> {
    ui.load_components(CARD)?;
    ui.load_markup(
        r##"<box style="flex-direction: row; gap: 10; padding: 10; align-items: flex-start">
              <card id="mercury" title="Mercury" subtitle="Closest to the Sun" on-visit="planet.visit"/>
              <card id="mars" title="Mars" subtitle="The red planet" moons="2" on-visit="planet.visit">
                <text>Olympus Mons is three times as high as Everest.</text>
                <button slot="actions" on-click="planet.photos"><text>Photos</text></button>
              </card>
            </box>"##,
    )
}
```

```rust
// from: crates/renderfi/examples/guide_components.rs#props
/// Props are properties of the instance. Setting one changes only the
/// nodes that show it, at once; the next update lays out only those.
pub fn rename(ui: &mut Ui, card: NodeId) -> String {
    ui.set(card, "title", "Mars, fourth planet").unwrap();
    ui.set(card, "moons", 2).unwrap(); // an int prop: "2" would work too
    let title = ui.select("#mars .title").unwrap()[0];
    ui.shown_text(title)
}
```

```rust
// from: crates/renderfi/examples/guide_components.rs#code
/// From code, `Ui::add` makes an instance with its template. A child
/// appended to it goes to the slot its `slot` property names.
pub fn from_code(ui: &mut Ui, parent: NodeId) -> Result<NodeId, Error> {
    let card = ui.add(Some(parent), "card", "")?;
    ui.set(card, "title", "Jupiter")?;
    let photos = ui.add(None, "button", "")?;
    ui.set(photos, "slot", "actions")?;
    ui.append_child(card, photos)?; // into <slot name="actions">
    Ok(card)
}
```

```rust
// from: crates/renderfi/examples/guide_components.rs#actions
/// `on-click="@visit"` inside the template comes out of the instance: the
/// action is the instance's `on-visit` value and its node is the instance.
/// One handler serves every card; the card says which one it was.
pub fn on_action(ui: &Ui, a: &Action) -> Option<String> {
    match (&*a.name, a.event) {
        ("planet.visit", "click") => Some(format!("visit {}", ui.get(a.node, "title").ok()?.as_str()?)),
        _ => None,
    }
}
```

More calls: `ui.component_type("card")`, `ui.components()`, `ui.component_host(node)` (the instance a node is inside of), `ui.component_part(card, "subtitle")`, `ui.component_children(card)`, `ui.component_file(ty)` and `ui.component_instance_count()`. Tests and tools find nodes inside components with selectors: `ui.select("card .title")` (tests are not scoped).

From C, a component's props are properties: `rfSetProperty`, `rfGetProperty`, `rfGetTypeInfo` and `rfGetPropertyInfo` work as for any type, and `rfEnumerateComponents` lists the component types.

### A script in a component

```html
<box>
  <component name="counter" scoped props="count:int=0">
    <script type="text/angelscript">
      void inc(Node self) {
          int n = int(self.get("count").integer);
          self.set("count", Value(int64(n + 1)));
      }
    </script>
    <text>{count}</text>
    <button on-click="inc"><text>Add</text></button>
  </component>
  <counter count="2"/>
</box>
```

A `<script type="...">` inside `<component>` is the script of the component. A script host of the app runs it ([scripting](scripting.md#script-sections-in-markup)). renderfi only keeps the text and says when to load, call and unload.

- **One script for all instances.** The script is loaded once, when the component is defined. Instances load nothing.
- **State is in the instance.** Each call gets the instance node. Keep the state of one instance in its props, as `count` above. The bindings of the template then follow by themselves.
- **Actions call functions.** `on-click="inc"` in the template calls the script function `inc` with the instance. If the script has no such function, the action goes to the app, like any action. `on-click="@visit"` still sends the component's own action to the page.
- **Loaded before the template.** The script is loaded before the template is built. So it can register a widget type that the template uses.
- **`src="ui/counter.as"`** takes the text from an asset file (a path from the asset root).
- **Defined again** (hot reload of the file): a script with the same text keeps running. A script with another text is reloaded, and the host keeps the state it can.

The live-script demo of the AngelScript host shows all of this ([scripting](scripting.md#the-live-script-demo)).

### Behavior in code

renderfi runs no code for a component. When a component needs code:

- **Actions** are the default: the app reacts to `on-visit` and sets props.
- **A script section**: a `<script>` inside the component, run by a script host of the app. See [A script in a component](#a-script-in-a-component).
- **A native component**: `<component name="labelled-meter" scoped base="meter">` on a type registered with `Ui::register_native` (C: `rfRegisterType` with an `RfNativeWidgetInfo`) is that native widget, with the template's nodes laid out and painted over its drawing. A script host does the same through the C API: register the native type, then define the component on it.
- **A composite**: [rf-widgets](widgets.md)' `Widgets::attach_composite(ui, ty, code)` gives a component type a `Composite`. The template makes the parts (so `Composite::build` is not called), `widget:` actions of the template go to the code, and it can open popups and take keys like the built-in widgets.

```rust
// from: crates/renderfi/examples/guide_components.rs#composite
/// A component's code: the template makes the parts, a `Composite` gives
/// the behavior (`rf_widgets::Widgets::attach_composite`). The template
/// sends `widget:` actions to it; the state is the props.
struct Stepper;

impl Composite for Stepper {
    fn build(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        Ok(()) // not called: the template makes the parts
    }
    fn sync(&self, _: &mut Ui, _: NodeId) -> Result<(), Error> {
        Ok(()) // the template's {value} shows the prop
    }
    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        if &*a.name == "widget:stepper-plus" && a.event == "click" {
            let v = cx.ui.get(cx.node(), "value")?.as_f32().unwrap_or(0.0);
            cx.ui.set(cx.node(), "value", v + 1.0)?;
            cx.changed(); // the instance's on-change action
        }
        Ok(())
    }
}

pub fn stepper_type(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), Error> {
    let types = ui
        .load_components(
            r#"<component name="stepper" scoped props="value:float=0" actions="change" role="spinbutton" style="flex-direction: row; gap: 4">
                 <text class="value">{value}</text>
                 <button on-click="widget:stepper-plus"><text>+</text></button>
               </component>"#,
        )
        .map_err(|_| Error::InvalidArgument("stepper markup"))?;
    widgets.attach_composite(ui, types[0], Stepper)
}
```

### Speed

Measured with `cargo test --release -p renderfi components_are_fast -- --ignored --nocapture` (one thread, the tree of the card has 5 nodes):

| | time |
|---|---|
| 10,000 cards from markup (`load_markup` of 10,000 `<item .../>`) | 15 ms |
| 10,000 trees written out in the same markup | 44 ms |
| 10,000 cards from code (`ui.add` and one `ui.set`) | 8 ms |
| 10,000 prop changes on one card (`ui.set`) | 2 ms |

Cards are faster than the same tree written out, because the template is parsed once and copied as prepared nodes.

### Limits

- `<repeat>` and `<include>` cannot be inside the template of a scoped component yet: pass them in a slot. (A component with no node can hold them.)
- A scoped component cannot derive from another component (`base` is a plain or native type), and cannot use itself.
- The `slot` of a light child is read when it is added: changing it later does not move the child.
- `!important` in scoped and outside rules follows the same order as normal rules (browsers turn the order round for `!important`).
- `:host` must start a selector (`:host .title` is fine, `.page :host` matches nothing).
