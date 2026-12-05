# Rich text editing (`contenteditable`)

Give a node `contenteditable="true"` and the text inside it can be edited in place, as rich text: the caret, the selection with the mouse and the keys, typing, the input method, the formatting keys, lists, undo and the clipboard all work. This is the ground that the rich text editors of the web (Lexical, Slate, TipTap and ProseMirror) build on, so a port of such an editor maps onto it.

renderfi keeps a **model** of the content: a list of blocks (paragraphs, headings h1 to h6, quotes, items of bullet and numbered lists), each with styled text (bold, italic, underline, strike, inline code, links, and the value styles: text color, highlight, font size and font). The **nodes** inside the editable node are made from the model: a `p` or `h2` per block, `ul` and `li` for lists, `strong`, `em`, `u`, `s`, `code` and `a` spans for styles, and a `span` with a `style` for the value styles. So CSS styles the content like any other markup. An edit changes only the nodes of the blocks it changed: typing lays out one paragraph again, also in a document of a thousand paragraphs.

## The markup

```rust
// from: crates/renderfi/examples/guide_rich.rs#rich-markup
const EDITOR: &str = r##"
<box class="app">
  <style>
    .toolbar button.on { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
    .doc { display: block; min-height: 120; padding: 10 14; border-width: 1; border-color: var(--rf-line); border-radius: 6; background-color: var(--rf-field) }
    .doc:focus-visible { border-color: var(--rf-accent) }
    .doc .rf-h2 { color: var(--rf-accent) }
  </style>
  <box class="row toolbar">
    <button id="bold" on-click="fmt.bold"><text>Bold</text></button>
    <button id="italic" on-click="fmt.italic"><text>Italic</text></button>
    <button id="h2" on-click="fmt.h2"><text>Heading</text></button>
    <button id="list" on-click="fmt.list"><text>List</text></button>
  </box>
  <box id="doc" class="doc" contenteditable="true" markup={bind note.body} on-input="doc.input" on-selectionchange="doc.moved">
  </box>
</box>"##;
```

- `contenteditable="true"` (or empty) edits rich text; `contenteditable="plaintext-only"` edits plain text (no styles; a paste takes the text only). `false`, or no attribute, is not editable.
- The content is read from the nodes inside the editable node when it shows up, or from its `markup` property when that is set.
- `markup={bind path}` binds the content to a signal in both directions: the signal holds the content as markup (`<h2>Notes</h2><p>Write <strong>here</strong>.</p>`); when the app writes the signal, the content follows (and the undo history starts over).
- `on-input` sends an `input` action after each edit, `on-beforeinput` a `beforeinput` action before it (the payload of both is the inputType, such as `insertText`), and `on-selectionchange` a `selectionchange` action when the selection moves.
- The editable node takes the focus with a click or Tab, and gets `:focus-visible` like a text field. While its content is empty it matches `:placeholder-shown`, so a `::before` with `content: attr(data-placeholder)` shows a placeholder.
- `spellcheck` is kept, for the app and for tools. renderfi has no spell checker.

With the HTML preset the blocks are the HTML elements. Without it the core types stand in, with classes that a stylesheet can style: `text` for a paragraph (`rf-h1` to `rf-h6` for headings), `box` with `rf-quote`, `rf-ul`, `rf-ol` and `rf-li`, the `b`, `i` and `code` spans, and spans with `rf-u`, `rf-s` and `rf-a`. A small stylesheet in a layer gives them a look; any rule of the app wins over it. Give the editable node `display: block` (or a column) when the HTML preset is off.

```rust
// from: crates/renderfi/examples/guide_rich.rs#rich-start
    // the content comes from a signal and goes back to it after each edit
    ui.set_data("note.body", "<h2>Notes</h2><p>Write <strong>here</strong>.</p>");
```

## Keys and the mouse

| keys | what they do |
|---|---|
| arrows, Home, End, PageUp, PageDown | move the caret by character, line and page; Ctrl (Alt on macOS) moves by word; Ctrl+Home and Ctrl+End go to the start and the end |
| Shift with a move | extends the selection, also over blocks |
| a click, a double click, a triple click | the caret, a word, a block; a drag extends by the same unit; Shift+click extends the selection |
| a drag of selected text | moves it (one undo step for each half: deleteByDrag and insertFromDrop) |
| Enter, Shift+Enter | a new block (after a heading: a paragraph), a line break in the block |
| Enter or Backspace in an empty list item or quote | a level out, then out of the list |
| Tab, Shift+Tab in a list | a level in, a level out |
| Backspace at the start of a block | a list item or a quote goes a level out; else the block joins the one before |
| Ctrl+B, I, U, E, Shift+X | bold, italic, underline, inline code, strike |
| Ctrl+K | takes a link away; on text without a link it is a `key` action for the app (to ask for the target) |
| Ctrl+Alt+1 to 6, Ctrl+Alt+0 | a heading, a paragraph |
| Ctrl+Shift+7, 8, B | a numbered list, a bullet list, a quote |
| Ctrl+Shift+L, E, R, J | align left, center, right, justify |
| Ctrl+C, X, V, Ctrl+Shift+V | copy, cut, paste with styles, paste as plain text |
| Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z | undo, redo |

On macOS, Cmd takes the place of Ctrl. In a block whose text runs right to left, Left moves on in the text and Right back.

## Commands and the toolbar

`Ui::text_edit` runs a command, like `execCommand` on the web (C: `rfTextEdit` with an `RfTextEditInfo`). `Ui::text_format` says what the selection has, for the state of a toolbar (C: `rfGetTextFormat`). A toolbar is made of normal buttons:

```rust
// from: crates/renderfi/examples/guide_rich.rs#rich-toolbar
/// A toolbar button: one command on the editable node. The button took the
/// focus, so the editor gets it back (web editors call `editor.focus()`).
pub fn on_action(ui: &mut Ui, a: &Action) {
    let doc = ui.find("doc");
    let (command, level) = match &*a.name {
        "fmt.bold" => (TextCommand::Bold, 0),
        "fmt.italic" => (TextCommand::Italic, 0),
        "fmt.h2" => (TextCommand::Heading, 2),
        "fmt.list" => (TextCommand::BulletList, 0),
        // the content or the selection changed: the toolbar follows
        "doc.input" | "doc.moved" => return sync_toolbar(ui),
        _ => return,
    };
    let _ = ui.text_edit(&TextEditInfo { node: doc, command, text: "", level });
    ui.focus(doc);
    sync_toolbar(ui);
}

/// The buttons show the styles at the selection (is it bold?).
pub fn sync_toolbar(ui: &mut Ui) {
    let Some(f) = ui.text_format(ui.find("doc")) else { return };
    for (id, on) in [("bold", f.marks.bold), ("italic", f.marks.italic), ("h2", f.block == BlockKind::Heading(2)), ("list", f.block == BlockKind::Bullet)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
}
```

The commands: insert text, a paragraph or a line break, delete back or forward, bold, italic, underline, strike, code, link (the target in `text`), text color, highlight, font size and font (the value in `text`), remove the styles, paragraph, heading (`level` 1 to 6), quote, bullet list, numbered list, indent, outdent, the four alignments, undo, redo, select all, copy, cut, paste, paste as plain text, and set the markup. Each one is one undo step and sends `beforeinput` and `input` like an edit by the user. With only a caret, bold (and the other styles) is for the next typed text.

## Colors, sizes and fonts

Four commands set a value on the selected text, like the Color, Highlight, FontSize and FontFamily extensions of TipTap. The value is CSS text in `TextEditInfo::text`:

| command | `text` | markup |
|---|---|---|
| `TextColor` | a color: `#e5534b`, `rgb(...)`, a name | `<span style="color: #e5534b">` |
| `Highlight` | a color | `<span style="background-color: #f5d90a">` |
| `FontSize` | `18px`, `12pt`, `1.5rem`, `large` | `<span style="font-size: 18px">` |
| `FontFamily` | a list: `Georgia, serif` | `<span style="font-family: Georgia, serif">` |

- An empty `text` takes the style away. A value that does not parse changes nothing. A size relative to the parent (`em`, `%`) does not parse.
- `Highlight` with the color that all of the selection has already takes the highlight away (a toggle).
- With only a caret, the value is for the next typed text, as with bold.
- Runs of the same command on the same selection are one undo step: a color picker sends a color for each move, and one Ctrl+Z takes all of them back.
- `RemoveFormat` takes the value styles away too.
- `Ui::text_format` gives the value all the selection has in `marks.color`, `marks.background`, `marks.font_size` (hundredths of a pixel: 1800 is 18px) and `marks.font_family`. When the selection holds more than one value, the value is None and `mixed` says so: show the control as mixed then (a `color-picker` has the class `mixed` for it).
- A paste keeps the value styles from HTML: a `style` with `color`, `background-color` (or `background`), `font-size` and `font-family`, and `mark` and `font` elements. A plain paste does not.

C: `RF_TEXT_COMMAND_TEXT_COLOR`, `RF_TEXT_COMMAND_HIGHLIGHT`, `RF_TEXT_COMMAND_FONT_SIZE` and `RF_TEXT_COMMAND_FONT_FAMILY` with the value in `pText`. `rfGetTextFormat` gives `color`, `highlight` and `fontSize`, with the bits `RF_TEXT_MARK_COLOR_BIT` (and the others) in `marks` when all the selection has the value and in `mixed` when it differs.

## The Selection API

The selection has an anchor (where it started) and a focus (where the caret is). `Ui::editable_selection` gives both as a text node and a byte offset, like `window.getSelection()`, and as model positions (block, byte offset). The text node is the node of one block (`p`, `h1`, the text node of an `li`).

```rust
// from: crates/renderfi/examples/guide_rich.rs#rich-selection
/// The Selection API: select the last four bytes of a block's text node.
pub fn selection_api(ui: &mut Ui, doc: NodeId, block: NodeId) {
    let len = ui.editable_selection(Some(doc)).unwrap().focus.offset;
    ui.select_in_editable(doc, TextPoint { node: block, offset: len - 4 }, TextPoint { node: block, offset: len });
    assert_eq!(ui.selected_text().as_deref(), Some("More"));
}
```

- `select_in_editable(editable, anchor, focus)` is `setBaseAndExtent`; equal ends put only the caret there. A point may also name a span inside the block (its offset is then in the span's text).
- `extend_editable_selection` is `extend`, `collapse_editable_selection` is `collapseToStart` and `collapseToEnd`.
- `select_editable_pos` and `editable_pos` work with model positions.
- `editable_blocks`, `editable_block_nodes`, `editable_markup` and `editable_text` read the model, the node of each block, the markup and the plain text.

## beforeinput: cancel an edit

Every edit asks the editable node's beforeinput callback first. The callback gets the inputType of the Input Events spec (`insertText`, `deleteContentBackward`, `insertFromPaste`, `formatBold`, `historyUndo` ...), the inserted text, and the range the edit changes (the web's `getTargetRanges()`). It returns false to cancel the edit, as `preventDefault()` does. The `beforeinput` action of `on-beforeinput` comes after the fact and cannot cancel.

```rust
// from: crates/renderfi/examples/guide_rich.rs#rich-cancel
/// A beforeinput callback: it sees each edit first and can cancel it,
/// like `preventDefault()` in a `beforeinput` listener. This one keeps
/// the content to one paragraph.
pub fn one_paragraph(ui: &mut Ui, doc: NodeId) {
    // (b.data is the inserted text, b.target the range the edit changes)
    ui.set_before_input(doc, Some(Box::new(|b| b.input_type != EditInputType::InsertParagraph)));
}
```

C: `rfSetBeforeInputCallback` with an `RfBeforeInputFn`.

## The clipboard, drag and drop, the input method

- Copy gives the host two forms: the plain text (one line per block) and the markup as `text/html`. A paste takes the HTML when there is some, so styles, lists and headings come along, also from browsers and word processors (what renderfi does not know is read as text or left out). Ctrl+Shift+V and `contenteditable="plaintext-only"` take the text only. Tests use the fake clipboard: `take_clipboard_requests` gives what was copied, `paste` gives the answer.
- Text dropped from another app goes in where it is dropped (`insertFromDrop`).
- An input method's composition shows at the caret, underlined, as part of the block; the model gets the text when the input method commits it (`insertCompositionText`), and also when the node loses the focus, a press moves the caret or the input method finishes (`Input::ImeFinish`): the composition is never dropped. `Ui::ime_area` gives the place for the candidate window.

## Accessibility

The editable node is a multiline `textbox` for screen readers. Its value is the plain text, and its caret is in characters of that text, so a screen reader reads the changes.

## What it costs

An app with no editable node pays nothing per frame. An edit changes the nodes of the blocks it changed: typing sets the text (or the spans) of one block, so one paragraph is laid out again; Enter adds one node. A list is made again as a whole when its structure changes (an item added, moved in or out). The `markup` property is written after each edit; for a document over 64 KB without a binding it is written when it is read (`Ui::get`) and when the focus leaves.

## Limits

- The content is a list of blocks with styled text. Other nodes inside an editable node (an image, a table, a widget) are not kept: the content is read as text and blocks. Code blocks (`pre`) are read as paragraphs.
- There are no spell checking, no collaborative editing, and no plugins of the model: a port keeps its own model in the app (see the porting notes) when it needs more.
- Numbered lists without the HTML preset show a dash as the marker (there are no CSS counters).

## Porting a rich text editor of the web

| web | renderfi |
|---|---|
| `<div contenteditable>` | `contenteditable="true"` on a box (with the HTML preset: on a `div`) |
| `contenteditable="plaintext-only"` | the same |
| `document.execCommand('bold')` | `ui.text_edit(&TextEditInfo { command: TextCommand::Bold, .. })` |
| `execCommand('foreColor', false, c)`, `'hiliteColor'`, `'fontName'` | `TextCommand::TextColor`, `Highlight`, `FontFamily` with the value in `text` |
| `document.queryCommandState('bold')` | `ui.text_format(None).marks.bold` |
| `beforeinput` with `preventDefault()` | `ui.set_before_input(node, Some(callback))`, returning false |
| `input` event | `on-input` (payload: the inputType) |
| `selectionchange` | `on-selectionchange` |
| `window.getSelection()`, `anchorNode`, `focusOffset` | `ui.editable_selection(None)` |
| `selection.setBaseAndExtent`, `extend`, `collapseToEnd` | `select_in_editable`, `extend_editable_selection`, `collapse_editable_selection` |
| `element.innerHTML` | the `markup` property, `editable_markup` |
| `element.innerText` | `editable_text` |

What ports directly and what needs adapting:

- **TipTap and ProseMirror**: the schema of StarterKit (paragraph, heading, blockquote, bullet and ordered lists, bold, italic, strike, code, link) and the Color, Highlight, FontSize and FontFamily extensions are the model of renderfi, and the keys are the same. `setColor`, `toggleHighlight`, `setFontSize` and `setFontFamily` are the commands of the same names; their `unset` forms are the command with an empty `text`. A toolbar of `editor.chain().focus().toggleBold().run()` calls becomes `text_edit` calls followed by `ui.focus(...)`. `editor.getHTML()` is `editable_markup`, `setContent` the `markup` property or `TextCommand::SetMarkup`. Extensions with node views (images, mentions, tables) need adapting: the model holds no other nodes.
- **Lexical**: the commands (`FORMAT_TEXT_COMMAND`, `INSERT_UNORDERED_LIST_COMMAND`, `UNDO_COMMAND`) map onto `TextCommand`; `$getSelection()` and `$isRangeSelection` onto `editable_selection`; update listeners onto `on-input`. Lexical's own node classes and decorators need adapting.
- **Slate**: Slate handles `beforeinput` itself and keeps its own model. Port it in one of two ways: use renderfi's model and commands (most apps), or cancel every edit in the beforeinput callback, apply it to the Slate-like model of the app, and write the result back with `markup`. The second way keeps custom elements but loses the cost of only one paragraph per edit.
- Read the editors' HTML output with `markup`: renderfi reads `p`, `h1` to `h6`, `blockquote`, `ul`, `ol`, `li`, `strong`/`b`, `em`/`i`, `u`, `s`/`del`, `code`, `a href`, `mark`, `font`, `br`, and the `text-align`, `font-weight`, `color`, `background-color`, `font-size` and `font-family` of a `style`.
