# Porting gaps of the tasks example

The web app is `web/App.jsx` with `web/app.css`. The port is `tasks.rfml` and `crates/renderfi/examples/guide_port.rs`. This file follows the template of the skill `port-web-app`.

The port was not compared with a real browser. The expected values below come from the CSS rules. The actual values come from `ui.dump_tree()` and the picture `out/guide/port.png` at 520 x 360.

## Inventory

| item | port as | status |
|---|---|---|
| screen: the task list | one markup file with the HTML preset | done |
| component TaskItem | `<component name="task-item">`; `done` is a prop of kind `bind` | done, with the note below |
| state: tasks, draft | the signals `tasks` (a list) and `draft`; the count is an expression | done |
| `useEffect` that saves | a watch on the signals below `tasks` | done |
| `localStorage` "tasks" | text for `rf_net::Storage` (`to_text`, `from_text`) | done |
| CSS: variables, flex, `rem`, `color-mix()`, `transition`, `@media` | the web's file, as it is | done |
| CSS: rules that reach inside TaskItem | moved to the component's scoped style | done (by design) |

## A widget's on-change cannot be an action of its component

- Where: TaskItem, the checkbox
- Parity matrix: no row
- Status in renderfi: missing
- What happens: `on-change="@toggle"` on a checkbox inside a component template gives the app an action with the name `@toggle` and the checkbox as its node. A click handler (`on-click="@remove"` on a button) is routed to the instance as it should be.
- Workaround in the port: none is needed any more. The checkbox is bound two-way to the row's signal (`checked={bind done}`, where `done` is a prop of kind `bind`), so there is no toggle action. The gap is still there for a widget whose change must be an action of its component.
- What the user loses: nothing

Minimal example:

```text
<box>
  <component name="pick" actions="toggle">
    <checkbox on-change="@toggle">Pick</checkbox>
  </component>
  <pick on-toggle="picked"/>
</box>

Expected: a click on the checkbox gives the action "picked" with the instance as its node.
Actual: the action's name is "@toggle" and its node is the checkbox.
```

## The background of body does not fill the window

- Where: `body { background-color: var(--bg) }` in `web/app.css`
- Parity matrix: no row
- Status in renderfi: partial
- What happens: the background is drawn in the box of `body` only. In the picture the window is white above and below the body (y 0 to 32 and 302 to 360). A browser paints the background of `body` over the whole page.
- Workaround in the port: none. A port can set the color on `html` too, or give the root `min-height: 100%`.
- What the user loses: the page color at the top and the bottom of the window

Minimal example:

```text
<link rel="preset" href="html">
<html><body style="background-color: #f6f7f9"><div style="margin: 32px; height: 100px">x</div></body></html>

Expected (browser): the whole window is #f6f7f9.
Actual (renderfi): only the body's box, from y 32 to y 132.
```

## A checkbox of the preset has the widget's default look

- Where: TaskItem, `<input type="checkbox">`
- Parity matrix: part 1, "resize, appearance, accent-color, color-scheme"
- Status in renderfi: partial
- What happens: the checkbox is the `checkbox` widget with the default (dark) look: a dark box of 14 x 14 on the light page, and the check mark is hard to see. A browser shows its own light control with a blue check.
- Workaround in the port: none. A port styles the parts (`check-box`, `.check-mark`) or sets a light skin (`skin::set_scheme(&mut ui, Scheme::Light)`).
- What the user loses: the checked state is hard to see

## Not a gap: rules from outside stop at a component

`.task label`, `.task.done .title` and `.remove` of `web/app.css` did not style the inside of `task-item`. That is the rule of components (scoped both ways, like a shadow root). The port has these rules as the component's `<style scoped>`, with `:host(.done)` for the state.
