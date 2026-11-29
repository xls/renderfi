# Editing layouts at run time

A renderfi app can be changed while it runs, with the mouse, in its own window: select an element, drag it to another place, resize it, add a widget from a palette, change an attribute. The **layout editor** does each change in the running UI and in the `.rfml` or `.css` file the element came from. You look at the diff, and you save.

It is part of the developer tools ([inspecting.md](inspecting.md)): the same host, the same panel, the same protocol. It is **off in a release build** and costs nothing there.

| You want | Do this |
|---|---|
| edit an app with the developer tools (`rf_app::tools::install`, or `RF_TOOLS=1`) | press **Ctrl+Shift+E** in the app (a debug build, or `RF_MODE=debug`) |
| a menu item for it | call `tools.set_editing(&mut ui, on)` (the modeler: View > Edit Layout) |
| start in editor mode, with the editor on | `RF_MODE=editor ./app` |
| edit from a script or an AI agent | `rf-inspect edit on`, then `rf-inspect edit ...` (a release build serves the protocol only when the app allows it: the modeler with `--inspect`, see [inspecting.md](inspecting.md)) |
| write the files | **Save all** in the Changes tab, or `rf-inspect edit save` |

## Editor mode

The modes are release, debug and editor (see [modes](markup.md#modes-debug-only-and-editor-only)). Code asks `ui.is_editor()` and `ui.is_debug()`, styles ask `@media (renderfi-mode: editor)`, markup has `editor-only` elements, and a native widget asks `cx.mode()`.

Edit Layout switches the running app to editor mode, and back to the mode it had. While it is on:

- the app keeps its input, as with a browser's developer tools: clicks, drags, the wheel and the keys in the app's window are the app's. The editor takes only what its own marks need: a press on a handle of the selected element, and the click that places a palette entry;
- you select an element with a pick (the arrow in the panel, or Ctrl+Shift+C, then a click in the app) or in the element tree;
- the app keeps running: its nodes stay the same nodes, with their ids and their state. The editor changes them in place and never builds the tree again.

Elements made from markup can be edited. A node that code made (the rows of a list widget, the parts inside a button) has no markup: a pick on it selects the element around it.

## With the pointer, in the app

| Do this | It does |
|---|---|
| Pick (the arrow, or Ctrl+Shift+C), then click | select the element under the pointer. The click does not reach the app, and the pick ends |
| drag a white handle | resize: the right edge, the bottom edge or the corner |
| drag a green handle | change the padding of that side |
| drag an orange handle | change the margin of that side |
| drag a purple handle | change the gap of a flex or grid container |
| Escape | end a drag, a pick, or the placing of a palette entry |

To move or copy an element, drag its row in the element tree (Ctrl+drag copies). The keys below work while the inspector's panel has the keyboard (click the panel first) and none of its text fields is edited. In the app's window the keys are the app's.

| Key | It does |
|---|---|
| Delete | delete the selection |
| Ctrl+D | a copy right after each selected element |
| Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | undo, redo |

What a resize writes depends on the parent's layout:

| The parent is | The width handle writes | The height handle writes |
|---|---|---|
| a flex row | `flex-basis` (or `flex-grow`, when the element grows) | `height` |
| a flex column | `width` | `flex-basis` (or `flex-grow`) |
| a grid, or anything else | `width` | `height` |

For one selected element the editor draws the box model: the margin as an orange band, the padding as a green band. For a flex or grid container it draws a frame around each item, and for a grid the lines of its tracks.

## The panel

The inspector's panel has an **Edit** button, and more parts while the editor is on.

- **The element tree.** A click selects (Shift or Ctrl adds). Drag a row onto another row: the top of the row puts it before, the bottom after, the middle into it. Ctrl+drag copies.
- **Props.** The file of the element, the buttons Delete, Duplicate, Unwrap and Wrap in Row, Column or Grid, the classes, and a field for every attribute of the element's type. The fields come from reflection: a checkbox for a bool, the words of an enum, a number with − and +, a color with its swatch, text for the rest. A green name is set on the element; × takes the attribute away.
- **Parts.** The parts of a native widget (a key of the timeline, a cell of a data grid; see [inspecting.md](inspecting.md#parts-of-native-widgets)) show in the tree in italics. Select one, and Props shows its properties: a change goes through the widget, and the app's undo has it. A part is not markup, so it cannot be dragged, wrapped, duplicated or deleted. The panel says so.
- **Classes.** Each class has a ×. Type a name into "add a class" and press Enter.
- **Extract to class.** Type a name: the element's `style` attribute becomes the rule `.name { ... }`, the element gets the class and loses the attribute. The rule goes to a stylesheet file when you save.
- **Styles.** As in the inspector. In editor mode the element's own style is written to its `style` attribute at once, and a rule's value is written to its stylesheet file when you save.
- **Palette.** Every element type that can be inserted, with its documentation: the app's markup components first, then the engine's elements, then the widgets. Click an entry, then click in the app where it goes. Or drag the entry into the app.
- **Lang.** The texts of the language keys in every loaded language (see [Translations](#translations)).
- **Changes.** The diff of every file that would be written (markup, CSS and language files), and the buttons Save all, Revert (back to the last save), Undo and Redo with the name of the step.

## What is written, and how

Every change of the tree is made twice: in the running nodes, and in the text of the file. Only the bytes of the change are touched. Comments, blank lines, the order of attributes and the quotes stay as you wrote them. A new element is indented like the elements beside it.

Before the change:

```html
<box id="page">
  <!-- the tools -->
  <box id="bar" class="bar" style="gap: 4; padding: 8">
    <text id="one">One</text>
    <text id='two' class="big">Two</text>
  </box>
  <box id="empty"/>
</box>
```

Move `#two` before `#one`, drop a new element at the end of the bar, drag `#one` into `#empty`, and the diff is:

```text
--- page.rfml
+++ page.rfml
@@ -2,7 +2,11 @@
   <!-- the tools -->
   <box id="bar" class="bar" style="gap: 4; padding: 8">
-    <text id="one">One</text>
     <text id='two' class="big">Two</text>
+    <box class="new">
+      <text>New</text>
+    </box>
   </box>
-  <box id="empty"/>
+  <box id="empty">
+    <text id="one">One</text>
+  </box>
 </box>
```

- **The right file.** An element from an `<include>` is changed in the included file. An element that moves from one file to another leaves the first and enters the second. A rule is changed in the stylesheet file it came from, also when the file came in through `<link>` or `@import`.
- **Save.** Save all writes every changed file. The app's tree is the edited tree already, so markup is not loaded again in the app that saved it. Stylesheets are loaded again by the hot reload ([assets.md](assets.md)), and so is everything in other running instances that watch the files.
- **Undo and redo** cover every operation of the editor: one step per operation, and one step for a whole drag of a handle. A deleted element stays alive outside the tree while an undo can bring it back.
- **New rules** (extract to class, a rule added in Styles) go to the CSS file that has the name of the markup file (`page.css` for `page.rfml`), else to the first CSS file that can be written. `rf-inspect edit save other.css` names another one.

## Translations

A text that comes from a language key (`text` with `text-key`, `label` with `label-key`, `title`, `tooltip`, `placeholder`) is not changed in the markup. If you change it, the key's text changes in the language on show, in its `.lang` file. Every node that uses the key shows the new text at once. Props says `editing translation 'menu.file' (en)`, and the Lang tab edits the other languages too.

The language file is one more file of the change set. It is in the Changes tab with its diff. Save all writes it, and Revert, Undo and Redo go through it like any other step. Typing in a field is one undo step.

Only the bytes of the value change. Comments, the order of the lines, the alignment of the `=` and all other lines stay as they are. A key that the file does not have gets a new line after the last key with the same prefix (`menu.view` after the `menu.*` lines). The new line is laid out like the line before it:

```text
--- lang/en.lang
+++ lang/en.lang
@@ -3,6 +3,7 @@
 menu.file = File
-menu.edit = Edit
+menu.edit = Edit…
+menu.view = View

 # tools
 tool.select   = Select
```

- **Edit only this node** (a button under the field in Props, or `thisNode` in the protocol) is the other choice. It removes the key attribute from that one element and writes the text into its markup, so only that node changes.
- **Placeholders.** For a text with `{count}`, you edit the template, not the text that shows. Props marks the placeholders, and warns when your text drops one that the markup passes in `text-args`.
- **A language from code** (`set_language_text`, a table from `include_str!`) has no file. Its changes are listed as `lang:<code>`. Save skips it and says why. Export writes the whole table as a `.lang` file. To edit the files themselves, load them with `ui.load_language_file` or `ui.add_language_file` ([themes-and-languages.md](themes-and-languages.md#language-files-and-more-than-one-language)).
- Outside editor mode, the same edits change only the running app. Nothing is written.

## Files that cannot be written

A file of a bundle, a file from a URL, and markup given as text in code have no file on disk to write. The editor says so: Props names the reason, Changes shows the diff with a field "export as a file", and a save lists the file as skipped. Type a path into the field and press Enter (or `rf-inspect edit export <file> <path>`): the file as the editor has it now is written there, and you copy it into your sources.

To edit an app's own files, run it on the folder instead of the bundle: `RF_ASSETS_DIR=examples/modeler cargo run -p modeler`.

An app that reads its markup itself and keeps node ids tells the `Ui` which file the text is from, so that the editor can write it back:

```text
let text = String::from_utf8(ui.read_asset("page.rfml").unwrap()).unwrap();
let root = ui.load_markup_as(&text, "page.rfml")?;    // like load_markup, and the nodes know their file
```

`load_markup_file` knows the file too.

## Save as component

Select an element, open Props, and type a name into "save as a component" (then, if you want, the attributes that stay settable per instance), and press Enter. The editor writes a new file `components/<name>.rfml` with `<component name="...">` ([components.md](components.md)), adds a `<link rel="component">` to the page, and puts an instance in the element's place.

- A container becomes the component itself (its type is the component's `base`), and what is inside it is the template. The attributes you named, and `id`, stay on the instance; the others become the component's defaults.
- An element that holds text becomes the template of a `box` component. The attributes you named become props: the template shows them (`class="{class}"`), the instance sets them.

```text
$ rf-inspect edit component '#bar' tool-bar class
ok: id=4294967401  file components/tool-bar.rfml
```

## From the command line

Every operation is a method of the inspection protocol, so a script or an AI agent edits the same way as the panel.

```sh
rf-inspect edit on                                  # the app goes into editor mode
rf-inspect edit move '#two' into '#bar' before '#one'
rf-inspect edit copy '#one' into '#empty'
rf-inspect edit insert '<text class="note">Note</text>' into '#bar'
rf-inspect edit attr '#one' class first             # no value: take the attribute away
rf-inspect edit style '#bar' gap 8                  # one property of the style attribute
rf-inspect edit wrap '#one' row                     # row, column, grid, or an element type
rf-inspect edit unwrap '#bar'
rf-inspect edit delete '.note'
rf-inspect edit class '#bar' roomy                  # the style attribute becomes the rule .roomy
rf-inspect edit component '#bar' tool-bar class
rf-inspect edit markup '#bar'                       # the element as its file has it now
rf-inspect lang set menu.file 'Files'               # a key's text in the language on show (--lang de: another one)
rf-inspect edit attr '#title' text 'Files'          # the same, when #title shows the key menu.file
rf-inspect edit palette                             # what can be inserted
rf-inspect edit diff                                # what a save would write
rf-inspect edit undo                                # and: redo, revert
rf-inspect edit save
rf-inspect edit off                                 # back to using the app
```

The methods behind them are in the [protocol's reference](inspecting.md#methods): `Editor.*`, `DOM.moveTo`, `DOM.copyTo`, `DOM.removeNode`, `DOM.insertMarkup`, `DOM.wrapNodes`, `DOM.unwrapNode` and `CSS.extractClass`. In editor mode `DOM.setAttributeValue`, `DOM.removeAttribute` and `CSS.setProperty` of a node's own style also write to the markup, and `Language.setTranslation` (and a set of a text with a language key) writes to the language file.

## From Rust

`rf-editor` is the engine of the editor. It has no UI of its own.

```text
let mut editor = rf_editor::Editor::new();                     // the app is in editor (or debug) mode
let new = editor.insert(&mut ui, parent, None, "<text>Two</text>")?;
editor.set_attribute(&mut ui, new, "class", Some("big"))?;
editor.set_style(&mut ui, parent, "gap", Some("8"))?;
editor.move_to(&mut ui, &[new], other, None, false)?;            // true: a copy
editor.set_translation(&mut ui, None, "menu.file", "Files")?;   // the language on show, and its file
editor.set_own_text(&mut ui, title, "text", "Files")?;          // only this node: its text-key goes
let (diffs, notes) = editor.diff(&ui);                          // per file: path, unified diff
let report = editor.save(&mut ui);                              // saved, skipped with the reason
editor.undo(&mut ui);
```

- `rf_editor::Canvas` is editing with the pointer: give it the window's input, and draw its marks with `ui.set_marks(canvas.marks(&editor, &ui))`.
- `rf_editor::handles(&ui, node)` and `handle_at` are the handles where they are drawn and hit.
- `rf_editor::palette(&ui)` is the palette from the type registry.
- `rf_app::tools::install` does all of it for an app; `rf_app::tools::set_editing(&mut ui, true)` starts it from code.

## What it costs

Nothing when it is off: the editor is made at the first `Editor.*` call, and the tools' event and frame hooks have one more branch. In release mode the parsers keep no source positions, so there is nothing to edit and nothing is stored.

In editor mode each operation parses the text of one file again and changes only the nodes it names: 0.3 ms for an attribute of the modeler's page, with the layout brought up to date. While the editor is on, each turn of the app's loop works out the handles and marks again: 0.06 ms for one selected element.

## Limits

- Only elements from markup can be edited. Nodes made in code, the inside of a widget and the inside of a component instance stand for the element that made them. To change a component's template, edit its file.
- Rows that a `<repeat>` or a list widget builds from a template are many nodes of one element: an edit changes the template's text and the one node you touched; the other rows follow at the next load.
- A data binding (`text={path}`) is shown, and cannot be set in the panel.
- Markup is not built again in the app that edits it, so an `editor-only` or `debug-only` element appears at the next start, not when you add the attribute.
- After a save, undo still goes back through markup changes. A CSS rule's value that was saved stays in the file.
- A rule of a stylesheet that the app gave as text in code has no file: the diff lists it under "not written".
- When another program changes a file that has unsaved changes in the editor, the changes of that file are dropped and the editor says so.
- In its own window the inspector cannot drag a palette entry into the app: click the entry, then click in the app.
- A language file is written as `key = text` lines: a text keeps no space at its start or end, and a line break is written as `\n`. Keys cannot be renamed or taken out from the panel; edit the file for that.
- Text between two elements that would run together when the element between them goes (`a <b/> c`) cannot be edited: the editor says so and changes nothing.

## Problems

- **`rf-inspect` finds no app.** A release build opens the protocol's socket only when the app says so in code (`Protocol::LocalOnlyInRelease`; the modeler and vterm: `--inspect`). The editor in the app's own window (Ctrl+Shift+E) does not need the socket.
- **"the app is not in editor mode".** Call `Editor.enable` (`rf-inspect edit on`), press Ctrl+Shift+E, or start with `RF_MODE=editor`.
- **Ctrl+Shift+E does nothing.** The app runs in release mode: start it with `RF_MODE=debug` or `RF_MODE=editor`. Or it has no tools: start it with `RF_TOOLS=1`, or add `rf_app::tools::install(&mut ui)`.
- **"was not made from markup".** The node was made in code, or the markup was loaded in release mode (no source positions). Select the element around it, or start the app in debug or editor mode.
- **Save skips a file.** It is in a bundle or was text in code: use the export, or run the app with `RF_ASSETS_DIR`.
- **The menu does not react in editor mode.** Clicks select. Ctrl+Shift+E or the panel's Edit button ends editing.
