# Components

A component is a piece of UI you design once in markup and then use by name, as many times as you want: `<card title="Mars">...</card>`.
It is the markup way to make a widget. It is like an HTML custom element with a template, slots and a shadow root. Behavior stays in the app (actions), in native code you attach, or in a `<script>` section that a script host of the app runs.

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

- `<component name="card" scoped>` makes a new node type, `card`. Markup, CSS (`card { ... }`), `Ui::add`, the C API, reflection, the inspector, screen readers and [rf-testkit](testing.md) see it like any other type.
- `props` are the attributes of a card. `{title}` shows one inside the template.
- The children written inside `<card>...</card>` go where `<slot/>` is.
- `<style scoped>` styles the inside of the component only.

Step by step, with states, parts and actions: [How to make a reusable component in markup](howto-markup-component.md).

## Defining a component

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

## The template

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

## Slots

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

## Scoped style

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
    #page { color: #d8dbe0; --accent: #e0a040 }
    card::part(subtitle) { color: #a0b4d0 }
    card.chosen { border-color: #e0a040 }
  </style>
  <component name="card" scoped props="title subtitle">
    <style scoped>
      :host { padding: 10; border-width: 1; border-color: #3a3f48 }
      .title { font-weight: bold; color: var(--accent) }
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

## Actions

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

## In code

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

## A script in a component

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

## Behavior in code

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

## Speed

Measured with `cargo test --release -p renderfi components_are_fast -- --ignored --nocapture` (one thread, the tree of the card has 5 nodes):

| | time |
|---|---|
| 10,000 cards from markup (`load_markup` of 10,000 `<item .../>`) | 15 ms |
| 10,000 trees written out in the same markup | 44 ms |
| 10,000 cards from code (`ui.add` and one `ui.set`) | 8 ms |
| 10,000 prop changes on one card (`ui.set`) | 2 ms |

Cards are faster than the same tree written out, because the template is parsed once and copied as prepared nodes.

## Limits

- `<repeat>` and `<include>` cannot be inside a template yet: pass them in a slot.
- A component cannot derive from another component (`base` is a plain or native type), and cannot use itself.
- The `slot` of a light child is read when it is added: changing it later does not move the child.
- `!important` in scoped and outside rules follows the same order as normal rules (browsers turn the order round for `!important`).
- `:host` must start a selector (`:host .title` is fine, `.page :host` matches nothing).
