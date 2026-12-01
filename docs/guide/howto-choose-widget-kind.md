# How to choose: component, composite or native widget

**Goal**: pick the kind of widget that does the job at the lowest cost. This page is the one place for the choice: the skill `add-custom-widget` and [widgets.md](widgets.md#markup-composite-or-native) point here.

## Choose

Start at the top. Go down only when the row above cannot do it.

| kind | use it when | how | cost | how-to |
|---|---|---|---|---|
| markup and CSS | the look is boxes and text, and the app or CSS (`:hover`, `:checked`, transitions) does the rest | markup, a stylesheet | nothing extra | [Style a widget](howto-style-a-widget.md) |
| markup component | the same boxes and text in many places, with props, slots, a scoped style, parts and actions | `<component name=".." scoped props=".." actions="..">` | nothing extra | [Make a reusable component](howto-markup-component.md) |
| node type with defaults | a new name with properties, a default look and a default handler | `ctx.add_type(name, base, doc, defaults, props)` (C: `rfRegisterType`) | nothing extra | [Your own widget types](widgets.md#your-own-widget-types) |
| composite widget | a control made of a few styled parts with its own keys, drags or popup: a stepper, a rating, a tag field, a date picker. Its parts are nodes, so `::part()` and screen readers see them | `impl rf_widgets::Composite`, `widgets.attach_composite` | a few nodes; code runs on input and on change | [Composite widgets](widgets.md#composite-widgets) |
| native widget | the content is too much or too free for nodes: thousands of items, curves, a ring, a text engine, a graph, a plot | `ui.register_native(name, base, props, defaults, factory)` (C: `rfRegisterType` with `RfNativeWidgetInfo`) | one node; you measure, paint and describe it. The engine still does the rules of nodes for it | [Make a CSS-aware native widget](howto-css-aware-native-widget.md) |
| add-in | a tool around the app, not a control in it: an overlay, a panel, a window of its own | `impl rf_app::AddIn`, `rf_app::add_in(&mut ui, tool)` | one branch per event and frame | [Add-ins of your own](inspecting.md#add-ins-of-your-own) |

A composite widget may hold native widgets, and a native widget may have child nodes. A widget to share with other apps goes in a crate or a plugin: see [Ship a widget as a plugin](howto-plugin-repository.md).

## Questions that decide

- **Must a skin restyle a piece with any CSS property?** Then the piece is a node: markup, a component or a composite. A native widget gives its pieces CSS variables instead.
- **Are there more than a few hundred pieces, or curves?** A native widget paints only what shows.
- **Does it need its own keys or a popup?** A composite widget (rf-widgets makes popups as nodes in the top layer).
- **Is it from a React or web app?** A React component of boxes and text is a markup component; one that draws on a canvas is a native widget. See [porting-from-the-web.md](porting-from-the-web.md).

## Check it works

Whatever the kind: load it headless with no warnings (`ui.take_warnings()`), test it with rf-testkit ([testing.md](testing.md)), and give every native widget type the checklist test (`check_native_widgets`).

## Common mistakes

- **A native widget for a few boxes.** It costs you measure, paint, input and accessibility, and skins can only reach it through variables.
- **A component for a million rows.** Use a virtual list or a native widget ([virtual-lists.md](virtual-lists.md)).
- **Logic in the UI.** Every kind sends actions; the app decides.
