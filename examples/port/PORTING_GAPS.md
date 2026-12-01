# Porting gaps of the tasks example

The web app is `web/App.jsx` with `web/app.css`. The port is `tasks.rfml` and `crates/renderfi/examples/guide_port.rs`. This file follows the template of the skill `port-web-app`.

The port was not compared with a real browser. The expected values below come from the CSS rules. The actual values come from `ui.dump_tree()` and the picture `out/guide/port.png` at 520 x 360.

## Inventory

| item | port as | status |
|---|---|---|
| screen: the task list | one markup file with the HTML preset | done |
| component TaskItem | `<component name="task-item">` with no node of its own; `task` is a prop of kind `record` | done |
| state: tasks, draft | the signals `tasks` (a list) and `draft`; the count is an expression | done |
| `useEffect` that saves | a watch on the signals below `tasks` | done |
| `localStorage` "tasks" | text for `rf_net::Storage` (`to_text`, `from_text`) | done |
| CSS: variables, flex, `rem`, `color-mix()`, `transition`, `@media` | the web's file, as it is | done |
| CSS: rules that reach inside TaskItem | the web's file, as it is | done |

## Not a gap: rules from outside style the inside of a component

`.task label`, `.task.done .title` and `.remove` of `web/app.css` style the inside of `task-item`, as in the browser. The component has no node of its own: each row of the list is the `<li class="task">` of its template. (A `scoped` component stops rules from outside, like a shadow root. This port does not need one.)
