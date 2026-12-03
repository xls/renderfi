# How to make a reusable component in markup

**Goal**: a piece of UI that you design one time in markup and use by name many times. No code.

There are two kinds of component. Choose first:

| the question | the kind |
|---|---|
| Does the CSS of the page style the inside? Is it a part of a ported web or React app? | a component with no node of its own: [the short way](#the-short-way-a-component-with-no-node-of-its-own) |
| Does it bring its own look, which the page must not break? Does it need state, a script, or a native widget below it? | a scoped component: [the steps](#steps-for-a-scoped-component) |

The reference is [components.md](components.md).

## The short way: a component with no node of its own

A use of this kind makes no node. The nodes of the template take the place of the use, and the CSS of the page styles them.

```html
<box class="team" style="flex-direction: column; gap: 6; padding: 8">
  <style>
    .team .member { flex-direction: row; gap: 8; align-items: center; padding: 4 8; border-radius: 6 }
    .team .member.lead { background-color: #2f333b }
    .team .member > .role { color: #8a909a }
  </style>
  <component name="member" props="who:record lead:bool" actions="open">
    <box class={["member", lead && "lead"]} on-click="@open">
      <text class="name">{who.name}</text>
      <text class="role">{who.role}</text>
      <slot/>
    </box>
  </component>
  <repeat each={team}>
    <member who={item} lead={item.lead} on-open={"team.open:" + item.id}>
      <show when={item.away}><text class="away">away</text></show>
    </member>
  </repeat>
</box>
```

1. **Write the template as the markup that you want in the page.** Give its root a class. The page's CSS styles it: `.team .member`.
2. **Name what changes as props**: `props="who:record lead:bool"`. A `record` prop takes a row or a path, and the template reads its fields: `{who.name}`.
3. **Give the row to the use**: `who={item}`. The template does not see the `item` of the place that uses it.
4. **Name the actions**: `actions="open"`, sent in the template with `on-click="@open"`. The use names the action for the app: `on-open={"team.open:" + item.id}`.
5. **Put `<slot/>`** at the position of the children of a use. Their expressions are the caller's: `{item.away}` above is the row of `team`.
6. **Load it before the markup that uses it**: at the top of the page, with `ui.load_components`, or from a folder with `<link rel="components" href="parts/"/>`.

Check it: load the page headless, and make sure that `ui.take_warnings()` is empty. A mistake in a definition or in a use is an error of the load that says what to do.

## Steps for a scoped component

**Goal**: a component with props, slots, a scoped style, states that CSS can see, actions for the app, and a look that themes reach.

The example is `<setting-card>` of the app template (`templates/app/assets/components.rfml`), used in `templates/app/assets/ui.rfml`. State inside a component is in [state.md](state.md#state-of-a-component).

### 1. Write the component

```html
<!-- from: templates/app/assets/components.rfml#setting-card -->
<component name="setting-card" scoped props="title hint=''" actions="reset" role="group">
  <style scoped>
    :host { flex-direction: column; align-items: center; gap: 8; padding: 12; width: 170;
            border-radius: 10; border-width: 1; border-color: var(--rf-line, #3a3f48);
            background-color: var(--card, #22252b) }
    .head { flex-direction: row; align-self: stretch; align-items: center; gap: 6 }
    .title { flex-grow: 1; font-weight: bold }
    .reset { padding: 2 8; border-radius: 4; background-color: var(--rf-field, #2f333b) }
    .hint { color: var(--rf-muted, #8a909a); font-size: 11 }
  </style>
  <box class="head">
    <text class="title" part="title">{title}</text>
    <button class="reset" part="reset" on-click="@reset"><text>Reset</text></button>
  </box>
  <slot><text class="hint">Nothing to set.</text></slot>
  <text class="hint" part="hint">{hint}</text>
</component>
```

- `name` makes a new node type: `<setting-card>` in markup, `setting-card` in CSS and in `ui.add`.
- `props` are its attributes. `{title}` shows one in text or in an attribute. Give a default with `=` (`hint=''`) and a kind with `:` (`count:int=0`).
- `<slot/>` takes the children written inside `<setting-card>...</setting-card>`. What is inside the slot shows while it is empty.
- `<style scoped>` styles only the inside. `:host` is the component node itself. Read colors from theme variables with fallbacks (`var(--card, #22252b)`), so the dark and the light side reach it.
- `part="title"` names a node that page CSS may style: `setting-card::part(title)`.
- `actions="reset"` gives the type an `on-reset` property. `on-click="@reset"` inside sends it.
- Other attributes (`role="group"`) are defaults of the base type.

### 2. Load it before the markup that uses it

```rust
// from: templates/app/src/lib.rs#build
/// Make the UI: the widgets, the app's own types, its style and its page.
/// Types come first: markup that uses a type needs it.
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    // rf-widgets: the widget types (button ...), their look and their behaviour.
    // `attach` puts the behaviour into the UI: `ui.input` and `ui.update` run it.
    let widgets = rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    dial::register(&mut ui); // a native widget of this app
    ui.load_components(COMPONENTS).expect("components.rfml"); // markup components
    ui.set_stylesheet("app", STYLE).expect("ui.css");
    let root = ui.load_markup(PAGE).expect("ui.rfml");
    ui.set_root(root).expect("root");
    widgets.attach(&mut ui);
    ui
}
```

`ui.load_components` takes the source; `ui.load_components_file` a file, which then reloads while you edit it. A `<component>` at the top of a page works too.

### 3. Use it, and handle its actions

```html
<!-- from: templates/app/assets/ui.rfml#page -->
<box id="app" class="app">
  <text class="heading">Sound</text>
  <box class="cards">
    <setting-card id="volume-card" title="Volume" hint="Arrows, wheel or drag" on-reset="volume.reset">
      <dial id="volume" value="0.6" label="Volume" on-change="volume.change"/>
    </setting-card>
    <setting-card id="bass-card" title="Bass" hint="Over 80% is loud" on-reset="bass.reset">
      <dial id="bass" class="big" value="0.3" label="Bass" on-change="bass.change"/>
    </setting-card>
    <setting-card title="Treble" hint="Not in this model">
      <dial id="treble" value="0.5" label="Treble" disabled/>
    </setting-card>
  </box>
  <button id="theme" class="theme" on-click="theme.toggle"><text>Light or dark</text></button>
</box>
```

The action comes out of the component node: its name is the node's `on-reset` value (`volume.reset`), and `a.node` is the card. One handler serves every card.

```rust
// from: templates/app/src/lib.rs#actions
/// What the app does with an action. The UI never calls the app: input
/// goes in, actions come out, and this code decides.
pub fn action(ui: &mut Ui, a: &Action) {
    match &*a.name {
        "volume.change" => changed(ui, a, "volume-card"),
        "bass.change" => changed(ui, a, "bass-card"),
        "volume.reset" => reset(ui, "volume", 0.6),
        "bass.reset" => reset(ui, "bass", 0.3),
        "theme.toggle" => {
            if let Some(root) = ui.find("app") {
                let light = !ui.has_class(root, "light");
                let _ = ui.set_class(root, "light", light);
            }
        }
        _ => {}
    }
}

/// A dial changed: state for CSS, a class on the dial and a custom state
/// (`:state(changed)`) on its card.
fn changed(ui: &mut Ui, a: &Action, card: &str) {
    let value = a.payload.as_f32().unwrap_or(0.0);
    let _ = ui.set_class(a.node, "warn", value > 0.8);
    if let Some(card) = ui.find(card) {
        let _ = ui.set_custom_state(card, "changed", true);
    }
}

fn reset(ui: &mut Ui, id: &str, value: f64) {
    let Some(dial) = ui.find(id) else { return };
    let _ = ui.set(dial, "value", value); // the dial glides back; no action comes out
    let _ = ui.set_class(dial, "warn", false);
    if let Some(card) = ui.find(&format!("{id}-card")) {
        let _ = ui.set_custom_state(card, "changed", false);
    }
}
```

### 4. States for CSS

Show state with CSS, not with code that changes styles:

| state | set it with | CSS |
|---|---|---|
| a custom state | `ui.set_custom_state(card, "changed", true)`, or `states="changed"` in markup | `setting-card:state(changed)` |
| a class | `ui.set_class(node, "warn", true)` | `.warn`, `:host(.warn)` inside |
| state the component owns | `state="open:bool=false"` and `on-click={open = !open}` | `{open ? .. : ..}` in the template |
| pointer, focus, disabled | the engine | `:hover`, `:focus-visible`, `:disabled` |

```css
/* from: templates/app/assets/ui.css#card-parts */
/* The component's parts and states, from outside. */
setting-card::part(hint) { color: var(--rf-muted) }
setting-card:state(changed) { border-color: var(--rf-accent) }
```

## Check it works

- Load the page headless and read the warnings: `ui.take_warnings()` must be empty (the test `pictures` of `templates/app/tests/app.rs` does it).
- Click the part and read the action: `rf-testkit` finds nodes by role and text ([testing.md](testing.md)).
- Look at it in both sides of the theme: the test writes `templates/app/out/my-app-dark.png` and `my-app-light.png`.

## Common mistakes

- **Using a type before it is defined.** Register native types and load components before the markup that uses them.
- **Page CSS for the inside.** Page rules do not reach the nodes of a scoped component. Use `::part(name)`, variables, or inherited properties (`color`, `font-*`). If the page's CSS must style the inside, leave out `scoped`.
- **Fixed colors in the scoped style.** Use `var(--name, fallback)`, so a theme and the light side reach the component.
- **Code that sets styles for a state.** Set a class or a custom state; let CSS do the look.
- **A component for heavy content.** Thousands of items or free drawing want a [native widget](howto-css-aware-native-widget.md). See [Choose](howto-choose-widget-kind.md).
- **`<repeat>` in the template of a scoped component.** It is not supported there yet: put it in a slot. (A component with no node can hold a `<repeat>`.)
- **`item` in the template of a component with no node.** The template does not see the row of the place that uses it. Give the row as a prop: `props="who:record"` and `who={item}`.
